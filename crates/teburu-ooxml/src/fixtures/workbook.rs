//! High-level deterministic SpreadsheetML package fixture builder.
//!
//! The builder generates minimal, well-formed `.xlsx`/`.xlsm`/`.xltx`/`.xltm`
//! packages (transitional or strict) with modeled and opaque features:
//! shared/rich strings, rich inline strings, normal/shared/array/data-table/
//! dynamic formulas, tables with totals/calculated columns, defined names,
//! external links, hidden/very-hidden/chart/dialog/macro sheets, comments,
//! drawing/chart skeletons, pivot skeletons, data validation/conditional
//! formatting, hyperlinks, merged cells, auto-filters, connections/query
//! tables, customXml, metadata skeletons, `vbaProject.bin` raw bytes,
//! signature markers, unknown `extLst` extensions, opaque parts, and odd ZIP
//! metadata/ZIP64 options.
//!
//! Placeholder/opaque parts (VML comments drawing, chart/drawing XML, pivot
//! definitions, connections, customXml wrapper, signature XML, metadata) are
//! deliberately skeletal: they are structurally valid XML with the expected
//! relationships/content types so preservation and capability tests can assert
//! raw byte retention, not full Excel feature behavior.

mod build;
mod parts;
mod sheet;
mod worksheet;

use parts::{
    render_chart_skeleton, render_comments, render_connections, render_content_types,
    render_custom_xml_props, render_drawing_skeleton, render_external_link,
    render_metadata_skeleton, render_pivot_cache_definition, render_pivot_cache_records,
    render_pivot_table, render_query_table, render_rich_runs_xml, render_shared_strings,
    render_signature_origin, render_signature_skeleton, render_styles_skeleton, render_table,
    render_vml_skeleton, render_workbook,
};
use worksheet::render_sheet;

use std::collections::{BTreeMap, BTreeSet};

use teburu_core::{CalcMode, CellAddr, CellValue, PartName, RangeRef, SheetKind, SheetVisibility};

use crate::detect::{
    NAMESPACE_SPREADSHEETML_STRICT, NAMESPACE_SPREADSHEETML_TRANSITIONAL, NamespaceFlavor,
    OoxmlWorkbookKind,
};
use crate::error::{OoxmlError, OoxmlResult};
use crate::fixtures::zip::{
    DEFAULT_DOS_DATE, DEFAULT_DOS_TIME, FixtureCompression, ZipFixtureEntry, ZipPackageBuilder,
};

const REL_NS_TRANSITIONAL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL_NS_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const PACKAGE_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const CT_RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";
const CT_XML: &str = "application/xml";
const CT_WORKSHEET: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const CT_CHARTSHEET: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.chartsheet+xml";
const CT_DIALOGSHEET: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.dialogsheet+xml";
const CT_MACROSHEET: &str = "application/vnd.ms-excel.macrosheet+xml";
const CT_SHARED_STRINGS: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml";
const CT_STYLES: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml";
const CT_TABLE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml";
const CT_COMMENTS: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml";
const CT_VML: &str = "application/vnd.openxmlformats-officedocument.vmlDrawing";
const CT_DRAWING: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";
const CT_CHART: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
const CT_EXTERNAL_LINK: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.externalLink+xml";
const CT_PIVOT_TABLE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml";
const CT_PIVOT_CACHE_DEFINITION: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
const CT_PIVOT_CACHE_RECORDS: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml";
const CT_CONNECTIONS: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.connections+xml";
const CT_QUERY_TABLE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.queryTable+xml";
const CT_METADATA: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml";
const CT_VBA: &str = "application/vnd.ms-office.vbaProject";
const CT_VBA_SIGNATURE: &str = "application/vnd.ms-office.vbaProjectSignature";
const CT_IRM_PROTECTION: &str = "application/vnd.ms-office.irm-protection";
const CT_CUSTOM_XML_PROPS: &str =
    "application/vnd.openxmlformats-officedocument.customXmlProperties+xml";
const CT_SIGNATURE_ORIGIN: &str = "application/vnd.openxmlformats-package.digital-signature-origin";
const CT_SIGNATURE_XML: &str =
    "application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml";
const RELS_TYPE_OFFICE_DOCUMENT: &str = "officeDocument";
const SIG_ORIGIN_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/origin";
const SIG_SIGNATURE_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/signature";

fn xml_escape_text(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn xml_escape_attr(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn needs_space_preserve(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_whitespace)
        || text.chars().next_back().is_some_and(char::is_whitespace)
        || text.contains(['\n', '\r', '\t'])
}

fn format_xml_number(value: f64) -> OoxmlResult<String> {
    if !value.is_finite() {
        return Err(OoxmlError::InvalidCellValue {
            detail: "fixture numeric value must be finite".to_owned(),
        });
    }
    if value == 0.0 {
        Ok("0".to_owned())
    } else {
        Ok(value.to_string())
    }
}

fn parse_addr(addr: &str) -> OoxmlResult<CellAddr> {
    CellAddr::parse_a1(addr).map_err(|error| OoxmlError::InvalidWorksheet {
        part: "<fixture>".to_owned(),
        detail: format!("invalid fixture cell address {addr:?}: {error}"),
    })
}

/// One styled rich-text run used by shared or inline rich strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichTextRun {
    /// Run text.
    pub text: String,
    /// Bold flag (`<b/>`).
    pub bold: bool,
    /// Italic flag (`<i/>`).
    pub italic: bool,
}

impl RichTextRun {
    /// Creates a plain run.
    #[must_use]
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bold: false,
            italic: false,
        }
    }

    /// Creates a bold run.
    #[must_use]
    pub fn bold(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bold: true,
            italic: false,
        }
    }

    /// Creates an italic run.
    #[must_use]
    pub fn italic(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bold: false,
            italic: true,
        }
    }

    /// Creates a run with explicit bold/italic flags.
    #[must_use]
    pub fn styled(text: impl Into<String>, bold: bool, italic: bool) -> Self {
        Self {
            text: text.into(),
            bold,
            italic,
        }
    }
}

/// Shared-string table entry fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharedStringFixture {
    /// Plain `<si><t>...</t></si>` string.
    Plain(String),
    /// Rich-text `<si><r>...</r></si>` runs.
    Rich(Vec<RichTextRun>),
    /// Plain text with a phonetic `<rPh>` guide run (ignored by import text
    /// resolution but preserved raw in the package).
    Phonetic {
        /// Display text.
        text: String,
        /// Phonetic guide text.
        phonetic: String,
    },
}

/// Defined-name fixture (workbook- or sheet-scoped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedNameFixture {
    /// Name text.
    pub name: String,
    /// Owning sheet index, or `None` for workbook scope.
    pub scope_sheet_index: Option<usize>,
    /// Raw `refers_to` text.
    pub refers_to: String,
    /// Hidden attribute.
    pub hidden: bool,
    /// Optional comment attribute.
    pub comment: Option<String>,
}

impl DefinedNameFixture {
    /// Creates a workbook-scoped defined name.
    #[must_use]
    pub fn workbook(name: impl Into<String>, refers_to: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            scope_sheet_index: None,
            refers_to: refers_to.into(),
            hidden: false,
            comment: None,
        }
    }

    /// Creates a sheet-scoped defined name.
    #[must_use]
    pub fn sheet(
        scope_sheet_index: usize,
        name: impl Into<String>,
        refers_to: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            scope_sheet_index: Some(scope_sheet_index),
            refers_to: refers_to.into(),
            hidden: false,
            comment: None,
        }
    }

    /// Sets the hidden flag.
    #[must_use]
    pub const fn with_hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Sets the comment attribute.
    #[must_use]
    pub fn with_comment(mut self, comment: impl Into<String>) -> Self {
        self.comment = Some(comment.into());
        self
    }
}

/// One table column fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumnFixture {
    /// Column id.
    pub id: u32,
    /// Column name.
    pub name: String,
    /// Totals-row aggregation function, if any.
    pub totals_row_function: Option<String>,
    /// Totals-row label, if any.
    pub totals_row_label: Option<String>,
    /// Calculated-column formula text, if any.
    pub calculated_column_formula: Option<String>,
}

impl TableColumnFixture {
    /// Creates a column fixture.
    #[must_use]
    pub fn new(id: u32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            totals_row_function: None,
            totals_row_label: None,
            calculated_column_formula: None,
        }
    }

    /// Sets the totals-row function.
    #[must_use]
    pub fn with_totals_function(mut self, function: impl Into<String>) -> Self {
        self.totals_row_function = Some(function.into());
        self
    }

    /// Sets the totals-row label.
    #[must_use]
    pub fn with_totals_label(mut self, label: impl Into<String>) -> Self {
        self.totals_row_label = Some(label.into());
        self
    }

    /// Sets the calculated-column formula text.
    #[must_use]
    pub fn with_calculated_formula(mut self, formula: impl Into<String>) -> Self {
        self.calculated_column_formula = Some(formula.into());
        self
    }
}

/// Table (`ListObject`) fixture attached to a sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableFixture {
    /// Table id.
    pub id: u32,
    /// Table name (`name` and `displayName`).
    pub name: String,
    /// Table reference in A1 notation.
    pub reference: String,
    /// Header-row count (0 or 1).
    pub header_row_count: u32,
    /// Totals-row count (0 or 1).
    pub totals_row_count: u32,
    /// Columns in order.
    pub columns: Vec<TableColumnFixture>,
}

impl TableFixture {
    /// Creates a table fixture with one header row and no totals row.
    #[must_use]
    pub fn new(id: u32, name: impl Into<String>, reference: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            reference: reference.into(),
            header_row_count: 1,
            totals_row_count: 0,
            columns: Vec::new(),
        }
    }

    /// Sets whether a header row is present.
    #[must_use]
    pub const fn with_header_row(mut self, present: bool) -> Self {
        self.header_row_count = if present { 1 } else { 0 };
        self
    }

    /// Sets whether a totals row is present.
    #[must_use]
    pub const fn with_totals_row(mut self, present: bool) -> Self {
        self.totals_row_count = if present { 1 } else { 0 };
        self
    }

    /// Appends a column.
    #[must_use]
    pub fn with_column(mut self, column: TableColumnFixture) -> Self {
        self.columns.push(column);
        self
    }
}

/// Data-validation fixture rendered inside `<dataValidations>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataValidationFixture {
    /// Target cell range (`sqref`).
    pub sqref: String,
    /// Validation type (for example `list` or `whole`).
    pub validation_type: String,
    /// Comparison operator for value validations, if any.
    pub operator: Option<String>,
    /// First formula expression.
    pub formula1: String,
    /// Whether blank cells are allowed.
    pub allow_blank: bool,
}

impl DataValidationFixture {
    /// Creates a list validation fixture.
    #[must_use]
    pub fn list(sqref: impl Into<String>, formula1: impl Into<String>) -> Self {
        Self {
            sqref: sqref.into(),
            validation_type: "list".to_owned(),
            operator: None,
            formula1: formula1.into(),
            allow_blank: true,
        }
    }
}

/// Conditional-formatting fixture rendered as a `<conditionalFormatting>` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionalFormattingFixture {
    /// Target cell range (`sqref`).
    pub sqref: String,
    /// Rule type (`cellIs`, `expression`, etc.).
    pub rule_type: String,
    /// Comparison operator for `cellIs` rules.
    pub operator: Option<String>,
    /// Rule formula text.
    pub formula: String,
    /// Rule priority (1-based).
    pub priority: u32,
    /// Optional differential style id (`dxfId`).
    pub dxf_id: Option<u32>,
}

impl ConditionalFormattingFixture {
    /// Creates a `cellIs` conditional-formatting fixture.
    #[must_use]
    pub fn cell_is(
        sqref: impl Into<String>,
        operator: impl Into<String>,
        formula: impl Into<String>,
        priority: u32,
    ) -> Self {
        Self {
            sqref: sqref.into(),
            rule_type: "cellIs".to_owned(),
            operator: Some(operator.into()),
            formula: formula.into(),
            priority,
            dxf_id: Some(0),
        }
    }
}

/// Calculation-settings fixture rendered into workbook `calcPr`/`date1904`.
#[derive(Debug, Clone, PartialEq)]
pub struct CalcSettingsFixture {
    /// Calculation mode.
    pub mode: CalcMode,
    /// Iterative calculation enabled.
    pub iterate: bool,
    /// Iteration count.
    pub iterate_count: u32,
    /// Iteration maximum change.
    pub iterate_delta: f64,
    /// Full recalculation on load flag.
    pub full_calc_on_load: bool,
    /// Use the 1904 date system.
    pub date_1904: bool,
}

impl Default for CalcSettingsFixture {
    fn default() -> Self {
        Self {
            mode: CalcMode::Automatic,
            iterate: false,
            iterate_count: 100,
            iterate_delta: 0.001,
            full_calc_on_load: false,
            date_1904: false,
        }
    }
}

#[derive(Debug, Clone)]
enum FormulaFixtureKind {
    Normal,
    Shared {
        index: u32,
        ref_range: Option<String>,
    },
    Array {
        ref_range: Option<String>,
    },
    DataTable {
        ref_range: Option<String>,
        two_dimensional: bool,
        row_input: bool,
    },
    Dynamic {
        ref_range: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct FormulaFixture {
    raw_text: String,
    kind: FormulaFixtureKind,
    cached: Option<CellValue>,
}

#[derive(Debug, Clone)]
enum CellContentFixture {
    Value(CellValue),
    SharedString(usize),
    InlineRich(Vec<RichTextRun>),
    Formula(FormulaFixture),
}

#[derive(Debug, Clone)]
struct CellFixture {
    content: CellContentFixture,
    style_index: Option<u32>,
    metadata_cm: Option<u32>,
    metadata_vm: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CommentFixture {
    addr: String,
    author: String,
    text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HyperlinkFixture {
    addr: String,
    target: String,
}

/// Builder for one sheet inside [`WorkbookFixtureBuilder`].
#[derive(Debug, Clone)]
pub struct SheetFixtureBuilder {
    name: String,
    kind: SheetKind,
    visibility: SheetVisibility,
    cells: BTreeMap<CellAddr, CellFixture>,
    comments: Vec<CommentFixture>,
    drawing_chart: bool,
    tables: Vec<TableFixture>,
    data_validations: Vec<DataValidationFixture>,
    conditional_formattings: Vec<ConditionalFormattingFixture>,
    hyperlinks: Vec<HyperlinkFixture>,
    merged_cells: Vec<String>,
    auto_filter: Option<String>,
    pivot_tables: Vec<String>,
    query_tables: Vec<String>,
    ext_lst: Option<String>,
}

#[derive(Debug, Clone)]
struct OpaquePartFixture {
    name: String,
    content_type: String,
    payload: Vec<u8>,
}

/// Deterministic synthetic OOXML package builder.
#[derive(Debug, Clone)]
pub struct WorkbookFixtureBuilder {
    kind: OoxmlWorkbookKind,
    flavor: NamespaceFlavor,
    sheets: Vec<SheetFixtureBuilder>,
    shared_strings: Vec<SharedStringFixture>,
    defined_names: Vec<DefinedNameFixture>,
    external_links: Vec<(String, Vec<String>)>,
    calc: CalcSettingsFixture,
    workbook_ext_lst: Option<String>,
    include_styles: bool,
    include_metadata: bool,
    vba_project: Option<Vec<u8>>,
    vba_project_signature: Option<Vec<u8>>,
    include_irm_protection: bool,
    signature_marker: bool,
    custom_xml: Option<String>,
    include_connections: bool,
    opaque_parts: Vec<OpaquePartFixture>,
    overrides: BTreeMap<String, Vec<u8>>,
    zip_dos_date: u16,
    zip_dos_time: u16,
    zip_archive_comment: Option<String>,
    zip_entry_comment: Option<String>,
    zip_extra_fields: Vec<(u16, Vec<u8>)>,
    zip64: bool,
    zip_stored: bool,
    zip_directories: Vec<String>,
}

impl WorkbookFixtureBuilder {
    /// Creates a minimal builder with one visible worksheet named `Sheet1`.
    #[must_use]
    pub fn new(kind: OoxmlWorkbookKind, flavor: NamespaceFlavor) -> Self {
        Self {
            kind,
            flavor,
            sheets: vec![SheetFixtureBuilder::new(
                "Sheet1",
                SheetKind::Worksheet,
                SheetVisibility::Visible,
            )],
            shared_strings: Vec::new(),
            defined_names: Vec::new(),
            external_links: Vec::new(),
            calc: CalcSettingsFixture::default(),
            workbook_ext_lst: None,
            include_styles: false,
            include_metadata: false,
            vba_project: None,
            vba_project_signature: None,
            include_irm_protection: false,
            signature_marker: false,
            custom_xml: None,
            include_connections: false,
            opaque_parts: Vec::new(),
            overrides: BTreeMap::new(),
            zip_dos_date: DEFAULT_DOS_DATE,
            zip_dos_time: DEFAULT_DOS_TIME,
            zip_archive_comment: None,
            zip_entry_comment: None,
            zip_extra_fields: Vec::new(),
            zip64: false,
            zip_stored: false,
            zip_directories: Vec::new(),
        }
    }

    /// Returns the workbook flavor.
    #[must_use]
    pub const fn kind(&self) -> OoxmlWorkbookKind {
        self.kind
    }

    /// Returns the requested namespace flavor.
    #[must_use]
    pub const fn flavor(&self) -> NamespaceFlavor {
        self.flavor
    }

    /// Returns the number of sheets.
    #[must_use]
    pub fn sheet_count(&self) -> usize {
        self.sheets.len()
    }

    /// Returns mutable access to a sheet by index.
    pub fn sheet_mut(&mut self, index: usize) -> Option<&mut SheetFixtureBuilder> {
        self.sheets.get_mut(index)
    }

    /// Returns mutable access to the first sheet matching `name`
    /// case-insensitively.
    pub fn sheet_by_name_mut(&mut self, name: &str) -> Option<&mut SheetFixtureBuilder> {
        self.sheets
            .iter_mut()
            .find(|sheet| sheet.name.eq_ignore_ascii_case(name))
    }

    /// Adds a sheet and returns its zero-based index.
    pub fn add_sheet(
        &mut self,
        name: impl Into<String>,
        kind: SheetKind,
        visibility: SheetVisibility,
    ) -> usize {
        let index = self.sheets.len();
        self.sheets
            .push(SheetFixtureBuilder::new(name, kind, visibility));
        index
    }

    /// Adds a visible worksheet and returns its zero-based index.
    pub fn add_worksheet(&mut self, name: impl Into<String>) -> usize {
        self.add_sheet(name, SheetKind::Worksheet, SheetVisibility::Visible)
    }

    /// Appends a shared-string fixture and returns its zero-based index.
    pub fn add_shared_string_fixture(&mut self, fixture: SharedStringFixture) -> usize {
        let index = self.shared_strings.len();
        self.shared_strings.push(fixture);
        index
    }

    /// Appends a plain shared string and returns its index.
    pub fn add_shared_string(&mut self, text: impl Into<String>) -> usize {
        self.add_shared_string_fixture(SharedStringFixture::Plain(text.into()))
    }

    /// Appends a rich shared string and returns its index.
    pub fn add_rich_shared_string(&mut self, runs: &[RichTextRun]) -> usize {
        self.add_shared_string_fixture(SharedStringFixture::Rich(runs.to_vec()))
    }

    /// Appends a shared string with a phonetic `<rPh>` run and returns its index.
    pub fn add_phonetic_shared_string(
        &mut self,
        text: impl Into<String>,
        phonetic: impl Into<String>,
    ) -> usize {
        self.add_shared_string_fixture(SharedStringFixture::Phonetic {
            text: text.into(),
            phonetic: phonetic.into(),
        })
    }

    /// Appends a defined-name fixture.
    pub fn add_defined_name(&mut self, defined_name: DefinedNameFixture) {
        self.defined_names.push(defined_name);
    }

    /// Appends an external link fixture and returns its 1-based index.
    pub fn add_external_link(&mut self, target: &str, sheet_names: &[&str]) -> usize {
        self.external_links.push((
            target.to_owned(),
            sheet_names.iter().map(|s| (*s).to_owned()).collect(),
        ));
        self.external_links.len()
    }

    /// Replaces calculation/date-system fixtures.
    pub fn set_calc_settings(&mut self, calc: CalcSettingsFixture) {
        self.calc = calc;
    }

    /// Sets the raw inner XML of the workbook `<extLst>` element.
    pub fn set_workbook_ext_lst(&mut self, inner_xml: &str) {
        self.workbook_ext_lst = Some(inner_xml.to_owned());
    }

    /// Convenience wrapper appending an unknown workbook `<ext uri="...">`.
    pub fn add_workbook_extension(&mut self, uri: &str, body_xml: &str) {
        let entry = format!(r#"<ext uri="{}">{}</ext>"#, xml_escape_attr(uri), body_xml);
        match &mut self.workbook_ext_lst {
            Some(existing) => existing.push_str(&entry),
            None => self.workbook_ext_lst = Some(entry),
        }
    }

    /// Includes a minimal `xl/styles.xml` part and workbook relationship.
    pub fn enable_styles(&mut self) {
        self.include_styles = true;
    }

    /// Includes an `xl/metadata.xml` skeleton and workbook relationship for
    /// dynamic-array/metadata cell fixtures.
    pub fn enable_metadata_skeleton(&mut self) {
        self.include_metadata = true;
    }

    /// Adds a raw `xl/vbaProject.bin` part (bytes are never rewritten by the
    /// OOXML layer).
    pub fn set_vba_project(&mut self, bytes: impl Into<Vec<u8>>) {
        self.vba_project = Some(bytes.into());
    }

    /// Adds a sibling `xl/vbaProjectSignature.bin` part and workbook
    /// relationship marking the VBA project as signed/protected at the OOXML
    /// level (the raw `vbaProject.bin` bytes are never modified).
    pub fn enable_vba_project_signature_marker(&mut self, bytes: impl Into<Vec<u8>>) {
        self.vba_project_signature = Some(bytes.into());
    }

    /// Adds an IRM/rights-management protection marker part. The package
    /// remains structurally parseable/pass-through-only; edits are refused by
    /// default.
    pub fn enable_irm_protection_marker(&mut self) {
        self.include_irm_protection = true;
    }

    /// Adds synthetic `_xmlsignatures/*` parts and relationships marking the
    /// package as digitally signed.
    pub fn enable_signature_marker(&mut self) {
        self.signature_marker = true;
    }

    /// Adds a `customXml/item1.xml` part with generated properties/rels.
    /// `xml` is the complete XML payload for `customXml/item1.xml`.
    pub fn set_custom_xml(&mut self, xml: &str) {
        self.custom_xml = Some(xml.to_owned());
    }

    /// Includes an `xl/connections.xml` part and workbook relationship.
    pub fn enable_connections(&mut self) {
        self.include_connections = true;
    }

    /// Adds an extra opaque part with an explicit content-type override.
    pub fn add_opaque_part(
        &mut self,
        name: impl Into<String>,
        content_type: impl Into<String>,
        payload: impl Into<Vec<u8>>,
    ) {
        self.opaque_parts.push(OpaquePartFixture {
            name: name.into(),
            content_type: content_type.into(),
            payload: payload.into(),
        });
    }

    /// Replaces the payload of a generated part at build time (or corrupts
    /// `[Content_Types].xml`/relationships for adversarial fixtures). Unknown
    /// target names fail the build with [`OoxmlError::PartNotFound`].
    pub fn override_part(&mut self, name: impl Into<String>, payload: impl Into<Vec<u8>>) {
        self.overrides.insert(name.into(), payload.into());
    }

    /// Sets the DOS timestamp applied to all generated ZIP entries.
    pub const fn set_zip_dos_time(&mut self, dos_date: u16, dos_time: u16) {
        self.zip_dos_date = dos_date;
        self.zip_dos_time = dos_time;
    }

    /// Sets the ZIP archive comment.
    pub fn set_zip_archive_comment(&mut self, comment: impl Into<String>) {
        self.zip_archive_comment = Some(comment.into());
    }

    /// Sets a per-entry UTF-8 comment applied to all generated ZIP entries.
    pub fn set_zip_entry_comment(&mut self, comment: impl Into<String>) {
        self.zip_entry_comment = Some(comment.into());
    }

    /// Adds an extra field applied to all generated ZIP entries.
    pub fn add_zip_extra_field(&mut self, header_id: u16, data: impl Into<Vec<u8>>) {
        self.zip_extra_fields.push((header_id, data.into()));
    }

    /// Enables ZIP64 fields for all generated ZIP entries.
    pub const fn set_zip64(&mut self, zip64: bool) {
        self.zip64 = zip64;
    }

    /// Forces all generated entries to use Stored compression.
    pub const fn set_zip_stored(&mut self, stored: bool) {
        self.zip_stored = stored;
    }

    /// Adds a ZIP directory entry (for odd ZIP metadata fixtures).
    pub fn add_zip_directory(&mut self, name: impl Into<String>) {
        self.zip_directories.push(name.into());
    }

    fn effective_flavor(&self) -> NamespaceFlavor {
        match self.flavor {
            NamespaceFlavor::Strict => NamespaceFlavor::Strict,
            NamespaceFlavor::Transitional | NamespaceFlavor::Unknown => {
                NamespaceFlavor::Transitional
            }
        }
    }
}

fn sheet_kind_parts(kind: SheetKind) -> (&'static str, &'static str) {
    match kind {
        SheetKind::Worksheet => ("worksheets", "worksheet"),
        SheetKind::ChartSheet => ("chartsheets", "chartsheet"),
        SheetKind::DialogSheet => ("dialogsheets", "dialogsheet"),
        SheetKind::MacroSheet => ("macrosheets", "macrosheet"),
    }
}

fn rels_part_name(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((directory, file_name)) => format!("{directory}/_rels/{file_name}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

const RELS_MARKER: &str = "\u{0}rels";
const CT_WORKBOOK_MARKER: &str = "\u{0}workbook";
const CONTENT_TYPES_MARKER: &str = "\u{0}content-types";

struct RenderedPart {
    name: String,
    payload: Vec<u8>,
    content_type: String,
}

impl RenderedPart {
    fn new(
        name: impl Into<String>,
        payload: impl Into<Vec<u8>>,
        content_type: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            payload: payload.into(),
            content_type: content_type.into(),
        }
    }
}

#[derive(Default)]
struct RelsBuilder {
    items: Vec<(String, String, String, bool)>,
}

impl RelsBuilder {
    fn add(&mut self, rel_type: &str, target: &str, external: bool) -> String {
        let id = format!("rId{}", self.items.len() + 1);
        self.items
            .push((id.clone(), rel_type.to_owned(), target.to_owned(), external));
        id
    }

    fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    fn render(&self) -> String {
        let mut out = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_NS}">"#
        );
        for (id, rel_type, target, external) in &self.items {
            out.push_str(&format!(
                r#"<Relationship Id="{}" Type="{}" Target="{}""#,
                xml_escape_attr(id),
                xml_escape_attr(rel_type),
                xml_escape_attr(target)
            ));
            if *external {
                out.push_str(r#" TargetMode="External""#);
            }
            out.push_str("/>");
        }
        out.push_str("</Relationships>");
        out
    }
}

#[derive(Default)]
struct SheetFeatureRelIds {
    table_rel_ids: Vec<String>,
    hyperlink_rel_ids: Vec<String>,
    comments_rel_id: Option<String>,
    legacy_drawing_rel_id: Option<String>,
    drawing_rel_id: Option<String>,
    pivot_rel_ids: Vec<String>,
    query_table_rel_ids: Vec<String>,
}
