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

impl CalcSettingsFixture {
    /// Creates default calculation settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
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

impl CellFixture {
    fn value(value: CellValue) -> Self {
        Self {
            content: CellContentFixture::Value(value),
            style_index: None,
            metadata_cm: None,
            metadata_vm: None,
        }
    }

    fn is_renderable(&self) -> bool {
        !matches!(&self.content, CellContentFixture::Value(CellValue::Empty))
            || self.style_index.is_some()
            || self.metadata_cm.is_some()
            || self.metadata_vm.is_some()
    }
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

impl SheetFixtureBuilder {
    fn new(name: impl Into<String>, kind: SheetKind, visibility: SheetVisibility) -> Self {
        Self {
            name: name.into(),
            kind,
            visibility,
            cells: BTreeMap::new(),
            comments: Vec::new(),
            drawing_chart: false,
            tables: Vec::new(),
            data_validations: Vec::new(),
            conditional_formattings: Vec::new(),
            hyperlinks: Vec::new(),
            merged_cells: Vec::new(),
            auto_filter: None,
            pivot_tables: Vec::new(),
            query_tables: Vec::new(),
            ext_lst: None,
        }
    }

    /// Returns the sheet name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the sheet kind.
    #[must_use]
    pub const fn kind(&self) -> SheetKind {
        self.kind
    }

    /// Returns the sheet visibility.
    #[must_use]
    pub const fn visibility(&self) -> SheetVisibility {
        self.visibility
    }

    fn cell_mut_or_create(&mut self, addr: CellAddr) -> &mut CellFixture {
        self.cells
            .entry(addr)
            .or_insert_with(|| CellFixture::value(CellValue::Empty))
    }

    /// Sets a scalar cell value (`CellValue::Empty` clears the stored cell).
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_value(&mut self, addr: &str, value: CellValue) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        if value.is_empty() {
            self.cells.remove(&addr);
        } else {
            self.cells.insert(addr, CellFixture::value(value));
        }
        Ok(())
    }

    /// Sets the style index (`s` attribute) on a cell, creating a styled blank
    /// cell if necessary.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_style_index(&mut self, addr: &str, style_index: Option<u32>) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cell_mut_or_create(addr).style_index = style_index;
        Ok(())
    }

    /// Sets cell metadata attributes `cm` and `vm`.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_cell_metadata(
        &mut self,
        addr: &str,
        cm: Option<u32>,
        vm: Option<u32>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        let cell = self.cell_mut_or_create(addr);
        cell.metadata_cm = cm;
        cell.metadata_vm = vm;
        Ok(())
    }

    /// Sets a normal formula cell without a cached value.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_formula(&mut self, addr: &str, formula: impl Into<String>) -> OoxmlResult<()> {
        self.set_formula_cached(addr, formula, None)
    }

    /// Sets a normal formula cell with an optional cached result.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_formula_cached(
        &mut self,
        addr: &str,
        formula: impl Into<String>,
        cached: Option<CellValue>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::Normal,
                    cached,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a shared-string cell referencing `shared_index` in the workbook
    /// shared-strings table.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_shared_string(&mut self, addr: &str, shared_index: usize) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::SharedString(shared_index),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a rich inline string cell.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_inline_rich_string(&mut self, addr: &str, runs: &[RichTextRun]) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::InlineRich(runs.to_vec()),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a shared-formula master cell (`t="shared"` with `ref`, `si`, and
    /// formula text).
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_shared_formula_master(
        &mut self,
        addr: &str,
        shared_index: u32,
        ref_range: &str,
        formula: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::Shared {
                        index: shared_index,
                        ref_range: Some(ref_range.to_owned()),
                    },
                    cached: None,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a shared-formula member cell (`t="shared"` with `si` and optional
    /// cached value).
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_shared_formula_member(
        &mut self,
        addr: &str,
        shared_index: u32,
        cached: Option<CellValue>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: String::new(),
                    kind: FormulaFixtureKind::Shared {
                        index: shared_index,
                        ref_range: None,
                    },
                    cached,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a legacy array formula cell (`t="array"` with `ref`).
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_array_formula(
        &mut self,
        addr: &str,
        ref_range: &str,
        formula: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::Array {
                        ref_range: Some(ref_range.to_owned()),
                    },
                    cached: None,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a data-table formula cell (`t="dataTable"`).
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_data_table_formula(
        &mut self,
        addr: &str,
        ref_range: &str,
        two_dimensional: bool,
        row_input: bool,
        formula: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::DataTable {
                        ref_range: Some(ref_range.to_owned()),
                        two_dimensional,
                        row_input,
                    },
                    cached: None,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a dynamic-array formula cell (`t="dynamic"` with `ref`).
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_dynamic_array_formula(
        &mut self,
        addr: &str,
        ref_range: &str,
        formula: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::Dynamic {
                        ref_range: Some(ref_range.to_owned()),
                    },
                    cached: None,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Adds a legacy cell comment; the build generates a comments part and VML
    /// legacy-drawing skeleton.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn add_comment(
        &mut self,
        addr: &str,
        author: impl Into<String>,
        text: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?.to_string();
        self.comments.push(CommentFixture {
            addr,
            author: author.into(),
            text: text.into(),
        });
        Ok(())
    }

    /// Enables a drawing + chart skeleton for this sheet.
    pub fn enable_drawing_chart(&mut self) {
        self.drawing_chart = true;
    }

    /// Appends a table fixture.
    pub fn add_table(&mut self, table: TableFixture) {
        self.tables.push(table);
    }

    /// Appends a data-validation fixture.
    pub fn add_data_validation(&mut self, validation: DataValidationFixture) {
        self.data_validations.push(validation);
    }

    /// Appends a list data-validation fixture.
    pub fn add_list_data_validation(&mut self, sqref: &str, formula1: &str) {
        self.data_validations
            .push(DataValidationFixture::list(sqref, formula1));
    }

    /// Appends a conditional-formatting fixture.
    pub fn add_conditional_formatting(&mut self, formatting: ConditionalFormattingFixture) {
        self.conditional_formattings.push(formatting);
    }

    /// Adds an external hyperlink at `addr` targeting `target`.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn add_hyperlink(&mut self, addr: &str, target: &str) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?.to_string();
        self.hyperlinks.push(HyperlinkFixture {
            addr,
            target: target.to_owned(),
        });
        Ok(())
    }

    /// Sets merged cell ranges (for example `["A1:B1", "C2:D3"]`).
    pub fn set_merged_cells(&mut self, ranges: &[&str]) {
        self.merged_cells = ranges.iter().map(|range| (*range).to_owned()).collect();
    }

    /// Appends one merged cell range.
    pub fn add_merged_cell(&mut self, range: &str) {
        self.merged_cells.push(range.to_owned());
    }

    /// Sets the worksheet auto-filter reference range.
    pub fn set_auto_filter(&mut self, range: &str) {
        self.auto_filter = Some(range.to_owned());
    }

    /// Adds a pivot-table skeleton (and its pivot-cache parts) for this sheet.
    pub fn add_pivot_table(&mut self, name: &str) {
        self.pivot_tables.push(name.to_owned());
    }

    /// Adds a query-table skeleton linked to the workbook connections part.
    pub fn add_query_table(&mut self, name: &str) {
        self.query_tables.push(name.to_owned());
    }

    /// Sets the raw inner XML of the worksheet `<extLst>` element. The caller
    /// supplies one or more `<ext>` child elements.
    pub fn set_ext_lst(&mut self, inner_xml: &str) {
        self.ext_lst = Some(inner_xml.to_owned());
    }

    /// Convenience wrapper appending an unknown `<ext uri="...">body</ext>`
    /// child to the worksheet `extLst`.
    pub fn add_extension(&mut self, uri: &str, body_xml: &str) {
        let entry = format!(r#"<ext uri="{}">{}</ext>"#, xml_escape_attr(uri), body_xml);
        match &mut self.ext_lst {
            Some(existing) => existing.push_str(&entry),
            None => self.ext_lst = Some(entry),
        }
    }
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

    /// Builds the deterministic archive bytes.
    ///
    /// # Errors
    ///
    /// Returns typed errors for invalid sheet/address/relationship state,
    /// duplicate generated part names, invalid shared-string references,
    /// unknown part overrides, or ZIP writer failures.
    pub fn build(&self) -> OoxmlResult<Vec<u8>> {
        if self.sheets.is_empty() {
            return Err(OoxmlError::InvalidWorkbook {
                part: "xl/workbook.xml".to_owned(),
                detail: "fixture workbook must contain at least one sheet".to_owned(),
            });
        }
        let flavor = self.effective_flavor();
        let ns = match flavor {
            NamespaceFlavor::Strict => NAMESPACE_SPREADSHEETML_STRICT,
            _ => NAMESPACE_SPREADSHEETML_TRANSITIONAL,
        };
        let rel_ns = match flavor {
            NamespaceFlavor::Strict => REL_NS_STRICT,
            _ => REL_NS_TRANSITIONAL,
        };

        let mut workbook_rels = RelsBuilder::default();
        let mut sheet_workbook_rel_ids = Vec::with_capacity(self.sheets.len());
        for (index, sheet) in self.sheets.iter().enumerate() {
            let (directory, rel_suffix) = sheet_kind_parts(sheet.kind);
            let target = format!("{directory}/sheet{}.xml", index + 1);
            let rel_id = workbook_rels.add(&format!("{rel_ns}/{rel_suffix}"), &target, false);
            sheet_workbook_rel_ids.push(rel_id);
        }

        let mut body_parts: Vec<RenderedPart> = Vec::new();
        let mut next_drawing = 1usize;
        let mut next_pivot = 1usize;
        let mut next_query = 1usize;
        let mut pivot_caches: Vec<(u32, String)> = Vec::new();

        for (sheet_index, sheet) in self.sheets.iter().enumerate() {
            let (directory, sheet_ct) = match sheet.kind {
                SheetKind::Worksheet => ("worksheets", CT_WORKSHEET),
                SheetKind::ChartSheet => ("chartsheets", CT_CHARTSHEET),
                SheetKind::DialogSheet => ("dialogsheets", CT_DIALOGSHEET),
                SheetKind::MacroSheet => ("macrosheets", CT_MACROSHEET),
            };
            let sheet_part_name = format!("xl/{directory}/sheet{}.xml", sheet_index + 1);
            let mut sheet_rels = RelsBuilder::default();
            let mut ids = SheetFeatureRelIds::default();
            let mut local_parts: Vec<RenderedPart> = Vec::new();

            for table in &sheet.tables {
                let table_part = format!("xl/tables/table{}.xml", table.id);
                let rel_id = sheet_rels.add(
                    &format!("{rel_ns}/table"),
                    &format!("../tables/table{}.xml", table.id),
                    false,
                );
                ids.table_rel_ids.push(rel_id);
                local_parts.push(RenderedPart::new(
                    table_part,
                    render_table(table, ns)?,
                    CT_TABLE,
                ));
            }

            for hyperlink in &sheet.hyperlinks {
                let rel_id =
                    sheet_rels.add(&format!("{rel_ns}/hyperlink"), &hyperlink.target, true);
                ids.hyperlink_rel_ids.push(rel_id);
            }

            if !sheet.comments.is_empty() {
                let n = sheet_index + 1;
                ids.comments_rel_id = Some(sheet_rels.add(
                    &format!("{rel_ns}/comments"),
                    &format!("../comments{n}.xml"),
                    false,
                ));
                ids.legacy_drawing_rel_id = Some(sheet_rels.add(
                    &format!("{rel_ns}/vmlDrawing"),
                    &format!("../drawings/vmlDrawing{n}.vml"),
                    false,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/comments{n}.xml"),
                    render_comments(&sheet.comments, ns),
                    CT_COMMENTS,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/drawings/vmlDrawing{n}.vml"),
                    render_vml_skeleton(),
                    CT_VML,
                ));
            }

            if sheet.drawing_chart {
                let n = next_drawing;
                next_drawing += 1;
                ids.drawing_rel_id = Some(sheet_rels.add(
                    &format!("{rel_ns}/drawing"),
                    &format!("../drawings/drawing{n}.xml"),
                    false,
                ));
                let mut drawing_rels = RelsBuilder::default();
                drawing_rels.add(
                    &format!("{rel_ns}/chart"),
                    &format!("../charts/chart{n}.xml"),
                    false,
                );
                local_parts.push(RenderedPart::new(
                    format!("xl/drawings/drawing{n}.xml"),
                    render_drawing_skeleton(n),
                    CT_DRAWING,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/drawings/_rels/drawing{n}.xml.rels"),
                    drawing_rels.render(),
                    RELS_MARKER,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/charts/chart{n}.xml"),
                    render_chart_skeleton(n, rel_ns),
                    CT_CHART,
                ));
            }

            for pivot_name in &sheet.pivot_tables {
                let n = next_pivot;
                next_pivot += 1;
                ids.pivot_rel_ids.push(sheet_rels.add(
                    &format!("{rel_ns}/pivotTable"),
                    &format!("../pivotTables/pivotTable{n}.xml"),
                    false,
                ));
                let workbook_rel_id = workbook_rels.add(
                    &format!("{rel_ns}/pivotCacheDefinition"),
                    &format!("pivotCache/pivotCacheDefinition{n}.xml"),
                    false,
                );
                pivot_caches.push((u32::try_from(n).unwrap_or(u32::MAX), workbook_rel_id));
                let mut pivot_table_rels = RelsBuilder::default();
                pivot_table_rels.add(
                    &format!("{rel_ns}/pivotCacheDefinition"),
                    &format!("../pivotCache/pivotCacheDefinition{n}.xml"),
                    false,
                );
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotTables/pivotTable{n}.xml"),
                    render_pivot_table(pivot_name, n, &sheet.name, ns),
                    CT_PIVOT_TABLE,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotTables/_rels/pivotTable{n}.xml.rels"),
                    pivot_table_rels.render(),
                    RELS_MARKER,
                ));
                let mut cache_rels = RelsBuilder::default();
                cache_rels.add(
                    &format!("{rel_ns}/pivotCacheRecords"),
                    &format!("pivotCacheRecords{n}.xml"),
                    false,
                );
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotCache/pivotCacheDefinition{n}.xml"),
                    render_pivot_cache_definition(&sheet.name, ns, rel_ns),
                    CT_PIVOT_CACHE_DEFINITION,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotCache/_rels/pivotCacheDefinition{n}.xml.rels"),
                    cache_rels.render(),
                    RELS_MARKER,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotCache/pivotCacheRecords{n}.xml"),
                    render_pivot_cache_records(ns, rel_ns),
                    CT_PIVOT_CACHE_RECORDS,
                ));
            }

            for query_name in &sheet.query_tables {
                let n = next_query;
                next_query += 1;
                ids.query_table_rel_ids.push(sheet_rels.add(
                    &format!("{rel_ns}/queryTable"),
                    &format!("../queryTables/queryTable{n}.xml"),
                    false,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/queryTables/queryTable{n}.xml"),
                    render_query_table(query_name, ns),
                    CT_QUERY_TABLE,
                ));
            }

            let sheet_xml = render_sheet(sheet, ns, rel_ns, &ids, self.shared_strings.len())?;
            body_parts.push(RenderedPart::new(
                sheet_part_name.clone(),
                sheet_xml,
                sheet_ct,
            ));
            if !sheet_rels.is_empty() {
                body_parts.push(RenderedPart::new(
                    rels_part_name(&sheet_part_name),
                    sheet_rels.render(),
                    RELS_MARKER,
                ));
            }
            body_parts.extend(local_parts);
        }

        if !self.shared_strings.is_empty() {
            workbook_rels.add(
                &format!("{rel_ns}/sharedStrings"),
                "sharedStrings.xml",
                false,
            );
            let shared_count: usize = self
                .sheets
                .iter()
                .map(|sheet| {
                    sheet
                        .cells
                        .values()
                        .filter(|cell| matches!(cell.content, CellContentFixture::SharedString(_)))
                        .count()
                })
                .sum();
            body_parts.push(RenderedPart::new(
                "xl/sharedStrings.xml",
                render_shared_strings(&self.shared_strings, shared_count, ns),
                CT_SHARED_STRINGS,
            ));
        }
        if self.include_styles {
            workbook_rels.add(&format!("{rel_ns}/styles"), "styles.xml", false);
            body_parts.push(RenderedPart::new(
                "xl/styles.xml",
                render_styles_skeleton(ns),
                CT_STYLES,
            ));
        }
        if self.include_metadata {
            workbook_rels.add(&format!("{rel_ns}/sheetMetadata"), "metadata.xml", false);
            body_parts.push(RenderedPart::new(
                "xl/metadata.xml",
                render_metadata_skeleton(ns),
                CT_METADATA,
            ));
        }

        let mut external_reference_rel_ids = Vec::new();
        for (index, (target, sheet_names)) in self.external_links.iter().enumerate() {
            let n = index + 1;
            let rel_id = workbook_rels.add(
                &format!("{rel_ns}/externalLink"),
                &format!("externalLinks/externalLink{n}.xml"),
                false,
            );
            external_reference_rel_ids.push(rel_id);
            let mut link_rels = RelsBuilder::default();
            link_rels.add(&format!("{rel_ns}/externalLinkPath"), target, true);
            body_parts.push(RenderedPart::new(
                format!("xl/externalLinks/externalLink{n}.xml"),
                render_external_link(sheet_names, ns, rel_ns),
                CT_EXTERNAL_LINK,
            ));
            body_parts.push(RenderedPart::new(
                format!("xl/externalLinks/_rels/externalLink{n}.xml.rels"),
                link_rels.render(),
                RELS_MARKER,
            ));
        }

        let needs_connections = self.include_connections
            || self
                .sheets
                .iter()
                .any(|sheet| !sheet.query_tables.is_empty());
        if needs_connections {
            workbook_rels.add(&format!("{rel_ns}/connections"), "connections.xml", false);
            body_parts.push(RenderedPart::new(
                "xl/connections.xml",
                render_connections(ns),
                CT_CONNECTIONS,
            ));
        }

        if let Some(vba_project) = &self.vba_project {
            workbook_rels.add(&format!("{rel_ns}/vbaProject"), "vbaProject.bin", false);
            body_parts.push(RenderedPart::new(
                "xl/vbaProject.bin",
                vba_project.clone(),
                CT_VBA,
            ));
        }
        if let Some(signature) = &self.vba_project_signature {
            workbook_rels.add(
                &format!("{rel_ns}/vbaProjectSignature"),
                "vbaProjectSignature.bin",
                false,
            );
            body_parts.push(RenderedPart::new(
                "xl/vbaProjectSignature.bin",
                signature.clone(),
                CT_VBA_SIGNATURE,
            ));
        }
        if self.include_irm_protection {
            body_parts.push(RenderedPart::new(
                "xl/irmProtection.xml",
                br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><irmProtection xmlns="urn:teburu:irm" marker="rights-management"/>"#.to_vec(),
                CT_IRM_PROTECTION,
            ));
        }

        let mut root_rels = RelsBuilder::default();
        root_rels.add(
            &format!("{rel_ns}/{RELS_TYPE_OFFICE_DOCUMENT}"),
            "xl/workbook.xml",
            false,
        );
        if let Some(custom_xml) = &self.custom_xml {
            root_rels.add(&format!("{rel_ns}/customXml"), "customXml/item1.xml", false);
            body_parts.push(RenderedPart::new(
                "customXml/item1.xml",
                custom_xml.as_bytes().to_vec(),
                CT_XML,
            ));
            body_parts.push(RenderedPart::new(
                "customXml/itemProps1.xml",
                render_custom_xml_props(),
                CT_CUSTOM_XML_PROPS,
            ));
            let mut custom_rels = RelsBuilder::default();
            custom_rels.add(&format!("{rel_ns}/customXmlProps"), "itemProps1.xml", false);
            body_parts.push(RenderedPart::new(
                "customXml/_rels/item1.xml.rels",
                custom_rels.render(),
                RELS_MARKER,
            ));
        }
        if self.signature_marker {
            root_rels.add(SIG_ORIGIN_REL_TYPE, "_xmlsignatures/origin.sigs", false);
            body_parts.push(RenderedPart::new(
                "_xmlsignatures/origin.sigs",
                render_signature_origin(),
                CT_SIGNATURE_ORIGIN,
            ));
            let mut signature_rels = RelsBuilder::default();
            signature_rels.add(SIG_SIGNATURE_REL_TYPE, "sig1.xml", false);
            body_parts.push(RenderedPart::new(
                "_xmlsignatures/_rels/origin.sigs.rels",
                signature_rels.render(),
                RELS_MARKER,
            ));
            body_parts.push(RenderedPart::new(
                "_xmlsignatures/sig1.xml",
                render_signature_skeleton(),
                CT_SIGNATURE_XML,
            ));
        }

        for opaque in &self.opaque_parts {
            PartName::new(opaque.name.clone()).map_err(|error| OoxmlError::InvalidPartName {
                name: opaque.name.clone(),
                detail: error.to_string(),
            })?;
            body_parts.push(RenderedPart::new(
                opaque.name.clone(),
                opaque.payload.clone(),
                opaque.content_type.clone(),
            ));
        }

        let workbook_xml = render_workbook(
            self,
            ns,
            rel_ns,
            &sheet_workbook_rel_ids,
            &external_reference_rel_ids,
            &pivot_caches,
        )?;

        let mut ordered_parts = vec![
            RenderedPart::new(
                "xl/workbook.xml",
                workbook_xml.into_bytes(),
                CT_WORKBOOK_MARKER,
            ),
            RenderedPart::new(
                "xl/_rels/workbook.xml.rels",
                workbook_rels.render(),
                RELS_MARKER,
            ),
        ];
        ordered_parts.extend(body_parts);

        let mut seen_names: BTreeSet<String> = BTreeSet::new();
        for part in &ordered_parts {
            if !seen_names.insert(part.name.clone()) {
                return Err(OoxmlError::DuplicatePart {
                    name: part.name.clone(),
                });
            }
        }

        let content_types = render_content_types(&ordered_parts, self.kind);
        let mut final_parts = Vec::with_capacity(ordered_parts.len() + 2);
        final_parts.push(RenderedPart::new(
            "[Content_Types].xml",
            content_types.into_bytes(),
            CONTENT_TYPES_MARKER,
        ));
        final_parts.push(RenderedPart::new(
            "_rels/.rels",
            root_rels.render(),
            RELS_MARKER,
        ));
        final_parts.extend(ordered_parts);

        for (name, payload) in &self.overrides {
            let Some(part) = final_parts.iter_mut().find(|part| &part.name == name) else {
                return Err(OoxmlError::PartNotFound { name: name.clone() });
            };
            part.payload = payload.clone();
        }

        let mut zip = ZipPackageBuilder::new();
        zip.default_dos_time(self.zip_dos_date, self.zip_dos_time);
        zip.zip64(self.zip64);
        zip.default_compression(if self.zip_stored {
            FixtureCompression::Stored
        } else {
            FixtureCompression::Deflated
        });
        if let Some(comment) = &self.zip_archive_comment {
            zip.archive_comment(comment.clone());
        }
        for directory in &self.zip_directories {
            zip.add_directory(directory.clone());
        }
        for part in final_parts {
            let compression = if self.zip_stored {
                FixtureCompression::Stored
            } else {
                FixtureCompression::Deflated
            };
            zip.add_fixture_entry(ZipFixtureEntry {
                name: part.name,
                payload: part.payload,
                compression,
                dos_date: self.zip_dos_date,
                dos_time: self.zip_dos_time,
                comment: self.zip_entry_comment.clone(),
                extra: self.zip_extra_fields.clone(),
                zip64: self.zip64,
            });
        }
        zip.build()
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

fn render_content_types(parts: &[RenderedPart], kind: OoxmlWorkbookKind) -> String {
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{CONTENT_TYPES_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="xml" ContentType="{CT_XML}"/>"#
    );
    for part in parts {
        let content_type = match part.content_type.as_str() {
            CT_WORKBOOK_MARKER => kind.content_type(),
            RELS_MARKER | CONTENT_TYPES_MARKER => continue,
            other => other,
        };
        out.push_str(&format!(
            r#"<Override PartName="{}" ContentType="{}"/>"#,
            xml_escape_attr(&format!("/{}", part.name)),
            xml_escape_attr(content_type)
        ));
    }
    out.push_str("</Types>");
    out
}

fn render_workbook(
    builder: &WorkbookFixtureBuilder,
    ns: &str,
    rel_ns: &str,
    sheet_rel_ids: &[String],
    external_rel_ids: &[String],
    pivot_caches: &[(u32, String)],
) -> OoxmlResult<String> {
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{ns}" xmlns:r="{rel_ns}""#
    );
    if builder.effective_flavor() == NamespaceFlavor::Strict {
        out.push_str(r#" conformance="strict""#);
    }
    out.push('>');
    if builder.calc.date_1904 {
        out.push_str(r#"<workbookPr date1904="1"/>"#);
    }
    out.push_str("<sheets>");
    for (index, sheet) in builder.sheets.iter().enumerate() {
        out.push_str(&format!(
            r#"<sheet name="{}" sheetId="{}""#,
            xml_escape_attr(&sheet.name),
            index + 1
        ));
        match sheet.visibility {
            SheetVisibility::Visible => {}
            SheetVisibility::Hidden => out.push_str(r#" state="hidden""#),
            SheetVisibility::VeryHidden => out.push_str(r#" state="veryHidden""#),
        }
        out.push_str(&format!(
            r#" r:id="{}"/>"#,
            xml_escape_attr(sheet_rel_ids.get(index).map(String::as_str).unwrap_or(""))
        ));
    }
    out.push_str("</sheets>");
    if !external_rel_ids.is_empty() {
        out.push_str("<externalReferences>");
        for rel_id in external_rel_ids {
            out.push_str(&format!(
                r#"<externalReference r:id="{}"/>"#,
                xml_escape_attr(rel_id)
            ));
        }
        out.push_str("</externalReferences>");
    }
    if !builder.defined_names.is_empty() {
        out.push_str("<definedNames>");
        for defined in &builder.defined_names {
            out.push_str(&format!(
                r#"<definedName name="{}""#,
                xml_escape_attr(&defined.name)
            ));
            if let Some(sheet_index) = defined.scope_sheet_index {
                if sheet_index >= builder.sheets.len() {
                    return Err(OoxmlError::InvalidWorkbook {
                        part: "xl/workbook.xml".to_owned(),
                        detail: format!(
                            "defined name {:?} localSheetId {sheet_index} is out of range",
                            defined.name
                        ),
                    });
                }
                out.push_str(&format!(r#" localSheetId="{sheet_index}""#));
            }
            if defined.hidden {
                out.push_str(r#" hidden="1""#);
            }
            if let Some(comment) = &defined.comment {
                out.push_str(&format!(r#" comment="{}""#, xml_escape_attr(comment)));
            }
            out.push('>');
            out.push_str(&xml_escape_text(&defined.refers_to));
            out.push_str("</definedName>");
        }
        out.push_str("</definedNames>");
    }
    let default_calc = CalcSettingsFixture::default();
    let calc = &builder.calc;
    let has_calc_attrs = calc.mode != default_calc.mode
        || calc.iterate
        || calc.iterate_count != default_calc.iterate_count
        || calc.iterate_delta != default_calc.iterate_delta
        || calc.full_calc_on_load;
    if has_calc_attrs {
        out.push_str(r#"<calcPr calcId="191029""#);
        match calc.mode {
            CalcMode::Automatic => {}
            CalcMode::Manual => out.push_str(r#" calcMode="manual""#),
            CalcMode::AutomaticExceptTables => out.push_str(r#" calcMode="autoNoTable""#),
        }
        if calc.iterate {
            out.push_str(r#" iterate="1""#);
        }
        if calc.iterate_count != default_calc.iterate_count {
            out.push_str(&format!(r#" iterateCount="{}""#, calc.iterate_count));
        }
        if calc.iterate_delta != default_calc.iterate_delta {
            out.push_str(&format!(r#" iterateDelta="{}""#, calc.iterate_delta));
        }
        if calc.full_calc_on_load {
            out.push_str(r#" fullCalcOnLoad="1""#);
        }
        out.push_str("/>");
    }
    if !pivot_caches.is_empty() {
        out.push_str("<pivotCaches>");
        for (cache_id, rel_id) in pivot_caches {
            out.push_str(&format!(
                r#"<pivotCache cacheId="{cache_id}" r:id="{}"/>"#,
                xml_escape_attr(rel_id)
            ));
        }
        out.push_str("</pivotCaches>");
    }
    if let Some(ext_lst) = &builder.workbook_ext_lst {
        out.push_str("<extLst>");
        out.push_str(ext_lst);
        out.push_str("</extLst>");
    }
    out.push_str("</workbook>");
    Ok(out)
}

fn render_shared_strings(
    entries: &[SharedStringFixture],
    shared_cell_count: usize,
    ns: &str,
) -> Vec<u8> {
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="{ns}" count="{shared_cell_count}" uniqueCount="{}">"#,
        entries.len()
    );
    for entry in entries {
        match entry {
            SharedStringFixture::Plain(text) => {
                out.push_str("<si>");
                let preserve = if needs_space_preserve(text) {
                    r#" xml:space="preserve""#
                } else {
                    ""
                };
                out.push_str(&format!("<t{preserve}>{}</t>", xml_escape_text(text)));
                out.push_str("</si>");
            }
            SharedStringFixture::Rich(runs) => {
                out.push_str("<si>");
                for run in runs {
                    out.push_str("<r>");
                    if run.bold || run.italic {
                        out.push_str("<rPr>");
                        if run.bold {
                            out.push_str("<b/>");
                        }
                        if run.italic {
                            out.push_str("<i/>");
                        }
                        out.push_str("</rPr>");
                    }
                    let preserve = if needs_space_preserve(&run.text) {
                        r#" xml:space="preserve""#
                    } else {
                        ""
                    };
                    out.push_str(&format!("<t{preserve}>{}</t>", xml_escape_text(&run.text)));
                    out.push_str("</r>");
                }
                out.push_str("</si>");
            }
            SharedStringFixture::Phonetic { text, phonetic } => {
                let preserve = if needs_space_preserve(text) {
                    r#" xml:space="preserve""#
                } else {
                    ""
                };
                out.push_str("<si>");
                out.push_str(&format!(
                    "<t{preserve}>{}</t><rPh sb=\"0\" eb=\"1\"><t>{}</t></rPh>",
                    xml_escape_text(text),
                    xml_escape_text(phonetic)
                ));
                out.push_str("</si>");
            }
        }
    }
    out.push_str("</sst>");
    out.into_bytes()
}

fn render_rich_runs_xml(runs: &[RichTextRun]) -> String {
    let mut out = String::new();
    for run in runs {
        out.push_str("<r>");
        if run.bold || run.italic {
            out.push_str("<rPr>");
            if run.bold {
                out.push_str("<b/>");
            }
            if run.italic {
                out.push_str("<i/>");
            }
            out.push_str("</rPr>");
        }
        let preserve = if needs_space_preserve(&run.text) {
            r#" xml:space="preserve""#
        } else {
            ""
        };
        out.push_str(&format!("<t{preserve}>{}</t>", xml_escape_text(&run.text)));
        out.push_str("</r>");
    }
    out
}

fn render_sheet_xml(
    sheet: &SheetFixtureBuilder,
    ns: &str,
    rel_ns: &str,
    ids: &SheetFeatureRelIds,
    shared_strings_len: usize,
) -> OoxmlResult<String> {
    let root_name = match sheet.kind {
        SheetKind::Worksheet => "worksheet",
        SheetKind::ChartSheet => "chartsheet",
        SheetKind::DialogSheet => "dialogsheet",
        SheetKind::MacroSheet => "macrosheet",
    };
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><{root_name} xmlns="{ns}" xmlns:r="{rel_ns}">"#
    );
    if sheet.kind == SheetKind::Worksheet || sheet.kind == SheetKind::MacroSheet {
        let renderable_cells: Vec<(&CellAddr, &CellFixture)> = sheet
            .cells
            .iter()
            .filter(|(_, cell)| cell.is_renderable())
            .collect();
        if let Some((first_addr, _)) = renderable_cells.first()
            && let Some((last_addr, _)) = renderable_cells.last()
        {
            let min_row = renderable_cells
                .iter()
                .map(|(addr, _)| addr.row())
                .min()
                .unwrap_or(1);
            let max_row = renderable_cells
                .iter()
                .map(|(addr, _)| addr.row())
                .max()
                .unwrap_or(1);
            let min_col = renderable_cells
                .iter()
                .map(|(addr, _)| addr.col())
                .min()
                .unwrap_or(1);
            let max_col = renderable_cells
                .iter()
                .map(|(addr, _)| addr.col())
                .max()
                .unwrap_or(1);
            let _ = (first_addr, last_addr);
            let top_left = CellAddr::new(min_row, min_col).unwrap_or(**first_addr);
            let bottom_right = CellAddr::new(max_row, max_col).unwrap_or(**last_addr);
            let reference = if top_left == bottom_right {
                top_left.to_string()
            } else {
                format!("{top_left}:{bottom_right}")
            };
            out.push_str(&format!(
                r#"<dimension ref="{}"/>"#,
                xml_escape_attr(&reference)
            ));
        }
        out.push_str(r#"<sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15"/>"#);
        out.push_str("<sheetData>");
        let mut rows: BTreeMap<u32, Vec<(&CellAddr, &CellFixture)>> = BTreeMap::new();
        for (addr, cell) in &renderable_cells {
            rows.entry(addr.row()).or_default().push((addr, cell));
        }
        for (row_number, mut cells) in rows {
            cells.sort_by_key(|(addr, _)| addr.col());
            out.push_str(&format!(r#"<row r="{row_number}">"#));
            for (addr, cell) in cells {
                out.push_str(&render_cell(addr, cell, shared_strings_len)?);
            }
            out.push_str("</row>");
        }
        out.push_str("</sheetData>");
        if let Some(auto_filter) = &sheet.auto_filter {
            out.push_str(&format!(
                r#"<autoFilter ref="{}"/>"#,
                xml_escape_attr(auto_filter)
            ));
        }
        if !sheet.merged_cells.is_empty() {
            out.push_str(&format!(
                r#"<mergeCells count="{}">"#,
                sheet.merged_cells.len()
            ));
            for range in &sheet.merged_cells {
                out.push_str(&format!(r#"<mergeCell ref="{}"/>"#, xml_escape_attr(range)));
            }
            out.push_str("</mergeCells>");
        }
        for formatting in &sheet.conditional_formattings {
            out.push_str(&format!(
                r#"<conditionalFormatting sqref="{}"><cfRule type="{}""#,
                xml_escape_attr(&formatting.sqref),
                xml_escape_attr(&formatting.rule_type)
            ));
            if let Some(dxf_id) = formatting.dxf_id {
                out.push_str(&format!(r#" dxfId="{dxf_id}""#));
            }
            out.push_str(&format!(r#" priority="{}""#, formatting.priority));
            if let Some(operator) = &formatting.operator {
                out.push_str(&format!(r#" operator="{}""#, xml_escape_attr(operator)));
            }
            if formatting.formula.is_empty() {
                out.push_str("/>");
            } else {
                out.push_str(&format!(
                    "><formula>{}</formula></cfRule>",
                    xml_escape_text(&formatting.formula)
                ));
            }
            out.push_str("</conditionalFormatting>");
        }
        if !sheet.data_validations.is_empty() {
            out.push_str(&format!(
                r#"<dataValidations count="{}">"#,
                sheet.data_validations.len()
            ));
            for validation in &sheet.data_validations {
                out.push_str(&format!(
                    r#"<dataValidation type="{}""#,
                    xml_escape_attr(&validation.validation_type)
                ));
                if let Some(operator) = &validation.operator {
                    out.push_str(&format!(r#" operator="{}""#, xml_escape_attr(operator)));
                }
                if validation.allow_blank {
                    out.push_str(r#" allowBlank="1""#);
                }
                out.push_str(&format!(
                    r#" sqref="{}"><formula1>{}</formula1></dataValidation>"#,
                    xml_escape_attr(&validation.sqref),
                    xml_escape_text(&validation.formula1)
                ));
            }
            out.push_str("</dataValidations>");
        }
        if !sheet.hyperlinks.is_empty() {
            out.push_str("<hyperlinks>");
            for (index, hyperlink) in sheet.hyperlinks.iter().enumerate() {
                let rel_id = ids
                    .hyperlink_rel_ids
                    .get(index)
                    .map(String::as_str)
                    .unwrap_or("");
                out.push_str(&format!(
                    r#"<hyperlink ref="{}" r:id="{}"/>"#,
                    xml_escape_attr(&hyperlink.addr),
                    xml_escape_attr(rel_id)
                ));
            }
            out.push_str("</hyperlinks>");
        }
        if let Some(rel_id) = &ids.drawing_rel_id {
            out.push_str(&format!(r#"<drawing r:id="{}"/>"#, xml_escape_attr(rel_id)));
        }
        if let Some(rel_id) = &ids.legacy_drawing_rel_id {
            out.push_str(&format!(
                r#"<legacyDrawing r:id="{}"/>"#,
                xml_escape_attr(rel_id)
            ));
        }
        if !ids.table_rel_ids.is_empty() {
            out.push_str(&format!(
                r#"<tableParts count="{}">"#,
                ids.table_rel_ids.len()
            ));
            for rel_id in &ids.table_rel_ids {
                out.push_str(&format!(
                    r#"<tablePart r:id="{}"/>"#,
                    xml_escape_attr(rel_id)
                ));
            }
            out.push_str("</tableParts>");
        }
        if let Some(ext_lst) = &sheet.ext_lst {
            out.push_str("<extLst>");
            out.push_str(ext_lst);
            out.push_str("</extLst>");
        }
    }
    let _ = (
        ids.comments_rel_id.as_ref(),
        &ids.pivot_rel_ids,
        &ids.query_table_rel_ids,
    );
    out.push_str(&format!("</{root_name}>"));
    Ok(out)
}

fn render_sheet(
    sheet: &SheetFixtureBuilder,
    ns: &str,
    rel_ns: &str,
    ids: &SheetFeatureRelIds,
    shared_strings_len: usize,
) -> OoxmlResult<String> {
    render_sheet_xml(sheet, ns, rel_ns, ids, shared_strings_len)
}

fn render_cell(
    addr: &CellAddr,
    cell: &CellFixture,
    shared_strings_len: usize,
) -> OoxmlResult<String> {
    let mut attrs = format!(r#" r="{addr}""#);
    if let Some(style) = cell.style_index {
        attrs.push_str(&format!(r#" s="{style}""#));
    }
    if let Some(cm) = cell.metadata_cm {
        attrs.push_str(&format!(r#" cm="{cm}""#));
    }
    if let Some(vm) = cell.metadata_vm {
        attrs.push_str(&format!(r#" vm="{vm}""#));
    }
    match &cell.content {
        CellContentFixture::Value(CellValue::Empty) => Ok(format!("<c{attrs}/>")),
        CellContentFixture::Value(CellValue::Number(number)) => Ok(format!(
            "<c{attrs}><v>{}</v></c>",
            format_xml_number(*number)?
        )),
        CellContentFixture::Value(CellValue::Text(text)) => {
            let preserve = if needs_space_preserve(text) {
                r#" xml:space="preserve""#
            } else {
                ""
            };
            Ok(format!(
                r#"<c{attrs} t="inlineStr"><is><t{preserve}>{}</t></is></c>"#,
                xml_escape_text(text)
            ))
        }
        CellContentFixture::Value(CellValue::Bool(value)) => Ok(format!(
            r#"<c{attrs} t="b"><v>{}</v></c>"#,
            if *value { "1" } else { "0" }
        )),
        CellContentFixture::Value(CellValue::Error(error)) => Ok(format!(
            r#"<c{attrs} t="e"><v>{}</v></c>"#,
            xml_escape_text(error.as_str())
        )),
        CellContentFixture::SharedString(index) => {
            if *index >= shared_strings_len {
                return Err(OoxmlError::InvalidSharedStrings {
                    part: "xl/sharedStrings.xml".to_owned(),
                    detail: format!(
                        "cell {addr} references shared string index {index}, but table has {shared_strings_len} entries"
                    ),
                });
            }
            Ok(format!(r#"<c{attrs} t="s"><v>{index}</v></c>"#))
        }
        CellContentFixture::InlineRich(runs) => Ok(format!(
            r#"<c{attrs} t="inlineStr"><is>{}</is></c>"#,
            render_rich_runs_xml(runs)
        )),
        CellContentFixture::Formula(formula) => {
            let cached_type = match &formula.cached {
                Some(CellValue::Text(_)) => Some("str"),
                Some(CellValue::Bool(_)) => Some("b"),
                Some(CellValue::Error(_)) => Some("e"),
                _ => None,
            };
            if let Some(cell_type) = cached_type {
                attrs.push_str(&format!(r#" t="{cell_type}""#));
            }
            let mut inner = String::new();
            match &formula.kind {
                FormulaFixtureKind::Normal => {
                    inner.push_str(&format!("<f>{}</f>", xml_escape_text(&formula.raw_text)));
                }
                FormulaFixtureKind::Shared { index, ref_range } => {
                    inner.push_str(r#"<f t="shared""#);
                    if let Some(ref_range) = ref_range {
                        inner.push_str(&format!(r#" ref="{}""#, xml_escape_attr(ref_range)));
                    }
                    inner.push_str(&format!(r#" si="{index}""#));
                    if formula.raw_text.is_empty() {
                        inner.push_str("/>");
                    } else {
                        inner.push_str(&format!(">{}</f>", xml_escape_text(&formula.raw_text)));
                    }
                }
                FormulaFixtureKind::Array { ref_range } => {
                    inner.push_str(r#"<f t="array""#);
                    if let Some(ref_range) = ref_range {
                        inner.push_str(&format!(r#" ref="{}""#, xml_escape_attr(ref_range)));
                    }
                    inner.push_str(&format!(">{}</f>", xml_escape_text(&formula.raw_text)));
                }
                FormulaFixtureKind::DataTable {
                    ref_range,
                    two_dimensional,
                    row_input,
                } => {
                    inner.push_str(r#"<f t="dataTable""#);
                    if let Some(ref_range) = ref_range {
                        inner.push_str(&format!(r#" ref="{}""#, xml_escape_attr(ref_range)));
                    }
                    if *two_dimensional {
                        inner.push_str(r#" dt2D="1""#);
                    }
                    if *row_input {
                        inner.push_str(r#" dtr="1""#);
                    }
                    if formula.raw_text.is_empty() {
                        inner.push_str("/>");
                    } else {
                        inner.push_str(&format!(">{}</f>", xml_escape_text(&formula.raw_text)));
                    }
                }
                FormulaFixtureKind::Dynamic { ref_range } => {
                    inner.push_str(r#"<f t="dynamic""#);
                    if let Some(ref_range) = ref_range {
                        inner.push_str(&format!(r#" ref="{}""#, xml_escape_attr(ref_range)));
                    }
                    inner.push_str(&format!(">{}</f>", xml_escape_text(&formula.raw_text)));
                }
            }
            if let Some(cached) = &formula.cached {
                match cached {
                    CellValue::Empty => {}
                    CellValue::Number(number) => {
                        inner.push_str(&format!("<v>{}</v>", format_xml_number(*number)?));
                    }
                    CellValue::Text(text) => {
                        inner.push_str(&format!("<v>{}</v>", xml_escape_text(text)));
                    }
                    CellValue::Bool(value) => {
                        inner.push_str(&format!("<v>{}</v>", if *value { "1" } else { "0" }));
                    }
                    CellValue::Error(error) => {
                        inner.push_str(&format!("<v>{}</v>", xml_escape_text(error.as_str())));
                    }
                }
            }
            Ok(format!("<c{attrs}>{inner}</c>"))
        }
    }
}

fn render_table(table: &TableFixture, ns: &str) -> OoxmlResult<String> {
    if table.columns.is_empty() {
        return Err(OoxmlError::InvalidTable {
            part: format!("xl/tables/table{}.xml", table.id),
            detail: "fixture table must have at least one column".to_owned(),
        });
    }
    // Reject invalid references early so fixture mistakes fail typed.
    if let Err(error) = RangeRef::parse_a1(&table.reference) {
        return Err(OoxmlError::InvalidTable {
            part: format!("xl/tables/table{}.xml", table.id),
            detail: format!("invalid table reference {:?}: {error}", table.reference),
        });
    }
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><table xmlns="{ns}" id="{}" name="{}" displayName="{}" ref="{}" headerRowCount="{}" totalsRowShown="{}" totalsRowCount="{}">"#,
        table.id,
        xml_escape_attr(&table.name),
        xml_escape_attr(&table.name),
        xml_escape_attr(&table.reference),
        table.header_row_count,
        if table.totals_row_count > 0 { "1" } else { "0" },
        table.totals_row_count
    );
    if table.header_row_count > 0 {
        out.push_str(&format!(
            r#"<autoFilter ref="{}"/>"#,
            xml_escape_attr(&table.reference)
        ));
    }
    out.push_str(&format!(
        r#"<tableColumns count="{}">"#,
        table.columns.len()
    ));
    for column in &table.columns {
        out.push_str(&format!(
            r#"<tableColumn id="{}" name="{}""#,
            column.id,
            xml_escape_attr(&column.name)
        ));
        if let Some(function) = &column.totals_row_function {
            out.push_str(&format!(
                r#" totalsRowFunction="{}""#,
                xml_escape_attr(function)
            ));
        }
        if let Some(label) = &column.totals_row_label {
            out.push_str(&format!(r#" totalsRowLabel="{}""#, xml_escape_attr(label)));
        }
        if let Some(formula) = &column.calculated_column_formula {
            out.push_str(&format!(
                "><calculatedColumnFormula>{}</calculatedColumnFormula></tableColumn>",
                xml_escape_text(formula)
            ));
        } else {
            out.push_str("/>");
        }
    }
    out.push_str("</tableColumns></table>");
    Ok(out)
}

fn render_comments(comments: &[CommentFixture], ns: &str) -> Vec<u8> {
    let mut authors: Vec<String> = Vec::new();
    for comment in comments {
        if !authors.contains(&comment.author) {
            authors.push(comment.author.clone());
        }
    }
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><comments xmlns="{ns}"><authors>"#
    );
    for author in &authors {
        out.push_str(&format!("<author>{}</author>", xml_escape_text(author)));
    }
    out.push_str("</authors><commentList>");
    for comment in comments {
        let author_id = authors
            .iter()
            .position(|author| author == &comment.author)
            .unwrap_or(0);
        out.push_str(&format!(
            r#"<comment ref="{}" authorId="{author_id}"><text><r><t xml:space="preserve">{}</t></r></text></comment>"#,
            xml_escape_attr(&comment.addr),
            xml_escape_text(&comment.text)
        ));
    }
    out.push_str("</commentList></comments>");
    out.into_bytes()
}

fn render_vml_skeleton() -> Vec<u8> {
    br##"<?xml version="1.0" encoding="UTF-8"?><xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel"><v:shape id="_x0000_s1025" type="#_x0000_t202" style="position:absolute;width:108pt;height:59pt;visibility:hidden"><v:textbox><div style="text-align:left"/></v:textbox><x:ClientData ObjectType="Note"><x:MoveWithCells/><x:SizeWithCells/><x:Row>0</x:Row><x:Column>0</x:Column></x:ClientData></v:shape></xml>"##.to_vec()
}

fn render_drawing_skeleton(n: usize) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><xdr:twoCellAnchor editAs="oneCell"><xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>0</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>8</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:graphicFrame macro=""><xdr:nvGraphicFramePr><xdr:cNvPr id="{n}" name="Chart {n}"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId1" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"#
    )
    .into_bytes()
}

fn render_chart_skeleton(n: usize, rel_ns: &str) -> Vec<u8> {
    let _ = n;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{rel_ns}"><c:chart><c:plotArea><c:layout/></c:plotArea></c:chart></c:chartSpace>"#
    )
    .into_bytes()
}

fn render_pivot_table(name: &str, n: usize, sheet_name: &str, ns: &str) -> Vec<u8> {
    let _ = sheet_name;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><pivotTableDefinition xmlns="{ns}" name="{}" cacheId="{n}" dataOnRows="1" applyNumberFormats="0" applyBorderFormats="0" applyFontFormats="0" applyPatternFormats="0" applyAlignmentFormats="0" applyWidthHeightFormats="1" updatedVersion="8" minRefreshableVersion="3" useAutoFormatting="1" itemPrintTitles="1" createdVersion="8" indent="0" outline="1" outlineData="1" multipleFieldFilters="0"><location ref="A3:B4" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/><pivotFields count="1"><pivotField axis="axisRow" showAll="0"><items count="1"><item x="0"/></items></pivotField></pivotFields><rowFields count="0"/><rowItems count="0"/><colFields count="0"/><colItems count="0"/><pivotTableStyleInfo name="PivotStyleLight16" showRowHeaders="1" showColHeaders="1" showRowStripes="0" showColStripes="0" showLastColumn="1"/></pivotTableDefinition>"#,
        xml_escape_attr(name)
    )
    .into_bytes()
}

fn render_pivot_cache_definition(sheet_name: &str, ns: &str, rel_ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><pivotCacheDefinition xmlns="{ns}" xmlns:r="{rel_ns}" r:id="rId1" invalid="1" saveData="1" refreshedBy="teburu-fixture" refreshedVersion="8" minRefreshableVersion="3" recordCount="0" createdVersion="8" refreshedDate="0"><cacheSource type="worksheet"><worksheetSource ref="A1:B4" sheet="{}"/></cacheSource><cacheFields count="1"><cacheField name="Col1" numFmtId="0"><sharedItems count="0"/></cacheField></cacheFields></pivotCacheDefinition>"#,
        xml_escape_attr(sheet_name)
    )
    .into_bytes()
}

fn render_pivot_cache_records(ns: &str, rel_ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><pivotCacheRecords xmlns="{ns}" xmlns:r="{rel_ns}" count="0"/>"#
    )
    .into_bytes()
}

fn render_query_table(name: &str, ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><queryTable xmlns="{ns}" name="{}" connectionId="1" autoFormatId="0" applyNumberFormats="0" applyBorderFormats="0" applyFontFormats="0" applyPatternFormats="0" applyAlignmentFormats="0" applyWidthHeightFormats="1"/>"#,
        xml_escape_attr(name)
    )
    .into_bytes()
}

fn render_connections(ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><connections xmlns="{ns}"><connection id="1" name="Connection1" type="5" refreshedVersion="8" background="1" saveData="1"><webPr url="https://example.invalid/teburu-fixture"/></connection></connections>"#
    )
    .into_bytes()
}

fn render_metadata_skeleton(ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><metadata xmlns="{ns}"><metadataTypes count="1"><metadataType name="XLDAPR" minSupportedVersion="120000" copy="1" pasteAll="1" pasteValues="1" merge="1" splitFirst="1" rowColShift="1" clearFormats="1" clearComments="1" assign="1" coerce="1" cellMeta="1"/></metadataTypes><futureMetadata name="XLDAPR" count="1"><bk><extLst><ext uri="{{bdbb8cdc-fa1e-496e-a857-3c3f30c029c3}}"><xda:dynamicArrayProperties xmlns:xda="http://schemas.microsoft.com/office/spreadsheetml/2017/dynamicarray" fDynamic="1" fCollapsed="0"/></ext></extLst></bk></futureMetadata><cellMetadata count="1"><bk><rc t="1" v="0"/></bk></cellMetadata></metadata>"#
    )
    .into_bytes()
}

fn render_styles_skeleton(ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="{ns}"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#
    )
    .into_bytes()
}

fn render_external_link(sheet_names: &[String], ns: &str, rel_ns: &str) -> Vec<u8> {
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><externalLink xmlns="{ns}" xmlns:r="{rel_ns}"><externalBook r:id="rId1"><sheetNames>"#
    );
    for sheet_name in sheet_names {
        out.push_str(&format!(
            r#"<sheetName val="{}"/>"#,
            xml_escape_attr(sheet_name)
        ));
    }
    out.push_str("</sheetNames></externalBook></externalLink>");
    out.into_bytes()
}

fn render_custom_xml_props() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID="{A1B2C3D4-E5F6-4789-ABCD-0123456789AB}"><ds:schemaRefs/></ds:datastoreItem>"#.to_vec()
}

fn render_signature_origin() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><ds:SignatureOrigin xmlns:ds="http://www.w3.org/2000/09/xmldsig#"/>"#.to_vec()
}

fn render_signature_skeleton() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><ds:Signature xmlns:ds="http://www.w3.org/2000/09/xmldsig#" Id="idPackageSignature"><ds:SignedInfo><ds:CanonicalizationMethod Algorithm="http://www.w3.org/TR/2001/REC-xml-c14n-20010315"/><ds:SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#rsa-sha256"/><ds:Reference URI=""><ds:DigestMethod Algorithm="http://www.w3.org/2001/04/xmlenc#sha256"/><ds:DigestValue>AAAA</ds:DigestValue></ds:Reference></ds:SignedInfo><ds:SignatureValue>AAAA</ds:SignatureValue></ds:Signature>"#.to_vec()
}
