//! Formula binder: resolves workbook symbols, references, names, tables, and
//! scoped locals into the bound IR.
//!
//! # Binding policy
//!
//! - **Opaque formulas** (empty text, parse failures, R1C1 notation, data-table
//!   formulas, unresolved shared-formula masters/translation) never produce a
//!   [`BoundFormula`]. They preserve the raw text in [`BindResult`], carry an
//!   explicit [`BindFailure`] plus a stable diagnostic, and callers should block
//!   recalculation rather than guess a value.
//! - **Bound formulas with diagnostics** still produce a [`BoundFormula`].
//!   Unknown names/functions, unresolved sheet/3D/structured references, and
//!   malformed LET/LAMBDA bindings stay representable as unresolved IR nodes;
//!   the later evaluator maps them to Excel errors (`#NAME?`, `#REF!`, ...).
//! - **Bounds policy**: parser-produced references are always within Excel's
//!   grid. Hand-constructed AST nodes with out-of-grid coordinates are never
//!   clamped; the binder reports `TB-CALC-REF-OUT-OF-BOUNDS` and emits a
//!   `#REF!` error node.
//! - **Scope precedence** for unqualified names is: LET/LAMBDA locals
//!   (innermost first, matching `_xlpm.`-prefixed names by their stripped
//!   case-folded base), then sheet-scoped defined names on the formula's sheet,
//!   then workbook-scoped defined names. Sheet-qualified names search the named
//!   sheet scope before the workbook scope. Table names are resolved only in
//!   structured references (or table-less structured references via the
//!   formula cell's containing table).
//! - **Function resolution**: LET/LAMBDA special forms and local callables are
//!   recognized first, then built-in metadata/baseline names, registered extra
//!   names (`FunctionOrigin::Custom`), then the optional [`FunctionResolver`]
//!   hook (host/custom/VBA UDFs). Unknown functions remain explicit unresolved
//!   symbols with `TB-CALC-FUNCTION-UNKNOWN`.
//! - **External workbooks** bind to typed [`ExternalTarget`]s and are never
//!   followed; undeclared qualifiers emit a warning.
//!
//! Diagnostics are sorted and deduplicated before being returned.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use teburu_core::address::{
    CellAddr, CellRef as CoreCellRef, ColumnRef as CoreColumnRef, RangeRef, RowRef as CoreRowRef,
};
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::document::WorkbookDocument;
use teburu_core::ids::SheetId;
use teburu_core::sheet::{FormulaKind, Sheet};
use teburu_core::workbook::{DefinedName, DefinedNameScope, ExternalLink, Table, Workbook};
use teburu_formula::{
    BinaryOp, CellRef as AstCellRef, ColumnRef as AstColumnRef, ErrorLiteral, Expr, ExprKind,
    Name as AstName, ParseErrorKind, ReferenceQualifier, RowRef as AstRowRef, SheetRange, Span,
    StructuredCompoundItem, StructuredKeyword, StructuredReference, StructuredSpecifier,
    parse_formula_with_limits, print_structured_reference,
};

use crate::functions::{
    FunctionOrigin, FunctionResolver, canonical_function_name, resolve_function_symbol,
};
use crate::ir::{
    BoundArray, BoundExpr, BoundExprKind, BoundFormula, BoundName, BoundReference,
    BoundStructuredReference, BoundTableColumn, CallTarget, DefinedNameDefinition,
    DefinedNameTarget, ExternalTarget, FormulaContext, FunctionSymbol, LambdaParam, LocalBinding,
    LocalId, LocalRef, NameResolution, ReferenceForm, ReferenceResolution, SheetTarget,
    StructuredStatus, UnresolvedReference,
};

/// Stable diagnostic code for an opaque/unevaluable formula (data table, shared
/// master missing, etc.).
pub const DIAG_FORMULA_OPAQUE: &str = "TB-CALC-FORMULA-OPAQUE";
/// Stable diagnostic code for a formula parse failure.
pub const DIAG_FORMULA_PARSE: &str = "TB-CALC-FORMULA-PARSE";
/// Stable diagnostic code for a data-table formula treated as opaque.
pub const DIAG_DATA_TABLE_OPAQUE: &str = "TB-CALC-DATA-TABLE-OPAQUE";
/// Stable diagnostic code for a missing or unparseable shared-formula master.
pub const DIAG_SHARED_MASTER_MISSING: &str = "TB-CALC-SHARED-MASTER-MISSING";
/// Stable diagnostic code for shared-formula translation failure.
pub const DIAG_SHARED_TRANSLATION: &str = "TB-CALC-SHARED-TRANSLATION";
/// Stable diagnostic code for an unknown or out-of-scope defined name/local.
pub const DIAG_NAME_UNKNOWN: &str = "TB-CALC-NAME-UNKNOWN";
/// Stable diagnostic code for duplicate/ambiguous defined names in one scope.
pub const DIAG_NAME_AMBIGUOUS: &str = "TB-CALC-NAME-AMBIGUOUS";
/// Stable diagnostic code for an opaque defined-name definition.
pub const DIAG_NAME_OPAQUE: &str = "TB-CALC-NAME-OPAQUE";
/// Stable diagnostic code for a defined-name target that failed to resolve.
pub const DIAG_NAME_TARGET_UNRESOLVED: &str = "TB-CALC-NAME-TARGET-UNRESOLVED";
/// Stable diagnostic code for an unknown worksheet/host function.
pub const DIAG_FUNCTION_UNKNOWN: &str = "TB-CALC-FUNCTION-UNKNOWN";
/// Stable diagnostic code for an unresolved sheet/3D reference.
pub const DIAG_REF_UNRESOLVED: &str = "TB-CALC-REF-UNRESOLVED";
/// Stable diagnostic code for an out-of-grid reference in hand-built AST input.
pub const DIAG_REF_OUT_OF_BOUNDS: &str = "TB-CALC-REF-OUT-OF-BOUNDS";
/// Stable diagnostic code for an unresolved structured/table reference.
pub const DIAG_STRUCTURED_UNRESOLVED: &str = "TB-CALC-STRUCTURED-UNRESOLVED";
/// Stable diagnostic code for an undeclared external workbook qualifier.
pub const DIAG_EXTERNAL_UNDECLARED: &str = "TB-CALC-EXTERNAL-UNDECLARED";
/// Stable diagnostic code for an invalid spill `#` reference.
pub const DIAG_SPILL_INVALID: &str = "TB-CALC-SPILL-INVALID";
/// Stable diagnostic code for a spill reference used in legacy context.
pub const DIAG_SPILL_LEGACY_CONTEXT: &str = "TB-CALC-SPILL-LEGACY-CONTEXT";
/// Stable diagnostic code for a malformed LET binding position.
pub const DIAG_LET_BINDING: &str = "TB-CALC-LET-BINDING";
/// Stable diagnostic code for invalid LET arity.
pub const DIAG_LET_ARITY: &str = "TB-CALC-LET-ARITY";
/// Stable diagnostic code for a malformed LAMBDA parameter.
pub const DIAG_LAMBDA_PARAM: &str = "TB-CALC-LAMBDA-PARAM";
/// Stable diagnostic code for invalid LAMBDA arity.
pub const DIAG_LAMBDA_ARITY: &str = "TB-CALC-LAMBDA-ARITY";
/// Stable diagnostic code for a sheet context id missing from the workbook.
pub const DIAG_SHEET_MISSING: &str = "TB-CALC-SHEET-MISSING";

/// Options/context controlling formula binding.
#[derive(Clone)]
pub struct BindOptions {
    /// Dynamic-array vs legacy evaluation context.
    pub formula_context: FormulaContext,
    /// Formula cell anchor used for this-row structured references and
    /// diagnostic locations.
    pub anchor: Option<CellAddr>,
    /// Array-formula anchor range, when the formula is a committed array
    /// formula or anchor.
    pub array_formula_range: Option<RangeRef>,
    /// Dynamic-array spill range, when the formula is a spill anchor.
    pub spill_range: Option<RangeRef>,
    /// Front-end parser limits.
    pub limits: teburu_formula::Limits,
    /// Additional host/custom function names recognized by the binder.
    /// Names are stored prefix-stripped and uppercased.
    pub extra_functions: BTreeSet<String>,
    /// Optional object-safe host/custom/VBA UDF resolver.
    pub function_resolver: Option<Arc<dyn FunctionResolver>>,
}

impl fmt::Debug for BindOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BindOptions")
            .field("formula_context", &self.formula_context)
            .field("anchor", &self.anchor)
            .field("array_formula_range", &self.array_formula_range)
            .field("spill_range", &self.spill_range)
            .field("limits", &self.limits)
            .field("extra_functions", &self.extra_functions)
            .field("function_resolver", &self.function_resolver.is_some())
            .finish()
    }
}

impl Default for BindOptions {
    fn default() -> Self {
        Self {
            formula_context: FormulaContext::DynamicArray,
            anchor: None,
            array_formula_range: None,
            spill_range: None,
            limits: teburu_formula::Limits::default(),
            extra_functions: BTreeSet::new(),
            function_resolver: None,
        }
    }
}

impl BindOptions {
    /// Creates default binding options (dynamic-array context).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the formula evaluation context.
    #[must_use]
    pub const fn with_formula_context(mut self, context: FormulaContext) -> Self {
        self.formula_context = context;
        self
    }

    /// Sets the formula cell anchor.
    #[must_use]
    pub const fn with_anchor(mut self, anchor: CellAddr) -> Self {
        self.anchor = Some(anchor);
        self
    }

    /// Sets the committed array-formula anchor range.
    #[must_use]
    pub const fn with_array_formula_range(mut self, range: RangeRef) -> Self {
        self.array_formula_range = Some(range);
        self
    }

    /// Sets the dynamic-array spill range.
    #[must_use]
    pub const fn with_spill_range(mut self, range: RangeRef) -> Self {
        self.spill_range = Some(range);
        self
    }

    /// Sets front-end parser limits.
    #[must_use]
    pub const fn with_limits(mut self, limits: teburu_formula::Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Registers one additional host/custom function name.
    #[must_use]
    pub fn with_extra_function(mut self, name: impl AsRef<str>) -> Self {
        self.extra_functions
            .insert(canonical_function_name(name.as_ref()));
        self
    }

    /// Registers multiple additional host/custom function names.
    #[must_use]
    pub fn with_extra_functions<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for name in names {
            self.extra_functions
                .insert(canonical_function_name(name.as_ref()));
        }
        self
    }

    /// Installs an object-safe function resolver for host/custom/VBA UDFs.
    #[must_use]
    pub fn with_function_resolver(mut self, resolver: Arc<dyn FunctionResolver>) -> Self {
        self.function_resolver = Some(resolver);
        self
    }
}

/// Overall classification of a bind operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BindStatus {
    /// Formula parsed and bound; unresolved nodes are diagnosable in the IR.
    Bound,
    /// Formula is opaque/backed off; recalculation should be blocked.
    Opaque,
}

impl BindStatus {
    /// Returns the stable lowercase identifier for this status.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bound => "bound",
            Self::Opaque => "opaque",
        }
    }
}

/// Machine-readable reason a formula could not be bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindFailure {
    /// The formula sheet id was not present in the workbook.
    SheetNotFound {
        /// Missing sheet id string.
        sheet_id: String,
    },
    /// Formula text was empty or whitespace-only.
    EmptyFormula,
    /// The parser rejected the formula text.
    Parse {
        /// Parser error category.
        kind: ParseErrorKind,
        /// Error byte span in the raw formula.
        span: Span,
        /// Human-readable parser message.
        message: String,
    },
    /// Data-table formulas are not supported by the formula binder.
    DataTableUnsupported,
    /// A shared-formula member could not locate a master formula.
    SharedFormulaMasterMissing {
        /// Shared formula index, when known.
        shared_index: Option<u32>,
    },
    /// A shared formula could not be translated to the member position.
    SharedFormulaTranslation {
        /// Human-readable translation failure detail.
        message: String,
    },
}

/// Result of binding one formula.
#[derive(Debug, Clone, PartialEq)]
pub struct BindResult {
    /// Raw formula text as supplied (preserved verbatim).
    pub raw_formula: String,
    /// Bound/opaque classification.
    pub status: BindStatus,
    /// Bound formula when parsing/binding produced usable IR.
    pub bound: Option<BoundFormula>,
    /// Deterministic sorted/deduplicated diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Machine-readable opaque failure classification, when opaque.
    pub failure: Option<BindFailure>,
}

impl BindResult {
    /// Returns whether the formula is opaque and blocks recalculation.
    #[must_use]
    pub const fn is_opaque(&self) -> bool {
        matches!(self.status, BindStatus::Opaque)
    }

    /// Returns whether any diagnostic has the given error level.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(teburu_core::Diagnostic::is_error)
    }

    /// Consumes the result and returns the bound formula, if any.
    #[must_use]
    pub fn into_bound(self) -> Option<BoundFormula> {
        self.bound
    }
}

/// One formula cell processed by [`bind_workbook`].
#[derive(Debug, Clone, PartialEq)]
pub struct BoundCellFormula {
    /// Owning sheet id.
    pub sheet_id: SheetId,
    /// Canonical sheet name.
    pub sheet_name: String,
    /// Formula cell address.
    pub address: CellAddr,
    /// Original core formula kind metadata.
    pub formula_kind: FormulaKind,
    /// Raw formula text stored on the cell (may be empty for shared members).
    pub raw_formula: String,
    /// Effective formula text that was bound (translated for shared members).
    pub effective_formula: String,
    /// Binding result for the effective text.
    pub result: BindResult,
}

/// Result of binding all formulas in a workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundWorkbook {
    /// Bound formula cells in deterministic sheet tab order and row-major cell
    /// order.
    pub formulas: Vec<BoundCellFormula>,
    /// Aggregate sorted/deduplicated diagnostics across all formulas.
    pub diagnostics: Vec<Diagnostic>,
}

impl BoundWorkbook {
    /// Returns the number of bound formula cells.
    #[must_use]
    pub fn len(&self) -> usize {
        self.formulas.len()
    }

    /// Returns whether the workbook contains no formula cells.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.formulas.is_empty()
    }

    /// Looks up a bound formula cell by sheet id and address.
    #[must_use]
    pub fn formula(&self, sheet_id: &SheetId, address: CellAddr) -> Option<&BoundCellFormula> {
        self.formulas
            .iter()
            .find(|entry| &entry.sheet_id == sheet_id && entry.address == address)
    }

    /// Iterates all successfully bound formulas.
    pub fn bound_formulas(&self) -> impl Iterator<Item = &BoundFormula> + '_ {
        self.formulas
            .iter()
            .filter_map(|entry| entry.result.bound.as_ref())
    }

    /// Returns whether any formula result is opaque.
    #[must_use]
    pub fn has_opaque(&self) -> bool {
        self.formulas
            .iter()
            .any(|entry| entry.result.status == BindStatus::Opaque)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum NameScopeKey {
    Workbook,
    Sheet(SheetId),
}

impl NameScopeKey {
    fn from_scope(scope: &DefinedNameScope) -> Self {
        match scope {
            DefinedNameScope::Workbook => Self::Workbook,
            DefinedNameScope::Sheet(sheet) => Self::Sheet(sheet.clone()),
        }
    }
}

#[derive(Debug, Clone)]
struct SheetMeta {
    id: SheetId,
    name: String,
    tab_index: usize,
}

pub(crate) struct ModelIndex<'a> {
    workbook: &'a Workbook,
    sheets: Vec<SheetMeta>,
    sheet_by_id: BTreeMap<SheetId, usize>,
    sheet_by_folded: BTreeMap<String, usize>,
    table_by_folded: BTreeMap<String, usize>,
    names_by_scope: BTreeMap<(NameScopeKey, String), Vec<usize>>,
}

enum NameLookup<'a> {
    Missing,
    Found(&'a DefinedName),
    Ambiguous,
}

impl<'a> ModelIndex<'a> {
    pub(crate) fn new(workbook: &'a Workbook) -> Self {
        let mut sheets = Vec::with_capacity(workbook.sheets().len());
        let mut sheet_by_id = BTreeMap::new();
        let mut sheet_by_folded = BTreeMap::new();
        for (tab_index, sheet) in workbook.sheets().iter().enumerate() {
            let meta = SheetMeta {
                id: sheet.id().clone(),
                name: sheet.name().as_str().to_owned(),
                tab_index,
            };
            sheet_by_id.insert(meta.id.clone(), tab_index);
            sheet_by_folded.insert(meta.name.to_lowercase(), tab_index);
            sheets.push(meta);
        }
        let mut table_by_folded = BTreeMap::new();
        for (index, table) in workbook.tables().iter().enumerate() {
            table_by_folded.insert(table.name().to_lowercase(), index);
        }
        let mut names_by_scope: BTreeMap<(NameScopeKey, String), Vec<usize>> = BTreeMap::new();
        for (index, defined) in workbook.defined_names().iter().enumerate() {
            let key = (
                NameScopeKey::from_scope(defined.scope()),
                defined.name().to_lowercase(),
            );
            names_by_scope.entry(key).or_default().push(index);
        }
        Self {
            workbook,
            sheets,
            sheet_by_id,
            sheet_by_folded,
            table_by_folded,
            names_by_scope,
        }
    }

    fn sheet_meta_by_id(&self, id: &SheetId) -> Option<&SheetMeta> {
        self.sheet_by_id
            .get(id)
            .and_then(|&index| self.sheets.get(index))
    }

    fn sheet_meta_by_name(&self, name: &str) -> Option<&SheetMeta> {
        self.sheet_by_folded
            .get(&name.to_lowercase())
            .and_then(|&index| self.sheets.get(index))
    }

    fn first_sheet(&self) -> Option<&SheetMeta> {
        self.sheets.first()
    }

    fn table_by_name(&self, name: &str) -> Option<&'a Table> {
        self.table_by_folded
            .get(&name.to_lowercase())
            .and_then(|&index| self.workbook.tables().get(index))
    }

    fn table_for_anchor(
        &self,
        sheet_id: &SheetId,
        anchor: CellAddr,
    ) -> Result<Option<&'a Table>, String> {
        let mut found: Option<&Table> = None;
        for table in self.workbook.tables() {
            if table.sheet() != sheet_id {
                continue;
            }
            let RangeRef::Cells { start, end } = table.reference() else {
                continue;
            };
            let top_left = start.addr();
            let bottom_right = end.addr();
            if anchor.row() >= top_left.row()
                && anchor.row() <= bottom_right.row()
                && anchor.col() >= top_left.col()
                && anchor.col() <= bottom_right.col()
            {
                if found.is_some() {
                    return Err("multiple tables contain the formula anchor".to_owned());
                }
                found = Some(table);
            }
        }
        Ok(found)
    }

    fn defined_name(&self, scope: &DefinedNameScope, name: &str) -> NameLookup<'a> {
        let key = (NameScopeKey::from_scope(scope), name.to_lowercase());
        match self.names_by_scope.get(&key) {
            None => NameLookup::Missing,
            Some(indices) if indices.len() == 1 => indices
                .first()
                .and_then(|&index| self.workbook.defined_names().get(index))
                .map_or(NameLookup::Missing, NameLookup::Found),
            Some(_) => NameLookup::Ambiguous,
        }
    }
}

fn basename_folded(text: &str) -> String {
    text.rsplit(['/', '\\'])
        .next()
        .unwrap_or(text)
        .to_lowercase()
}

fn resolve_external_target(workbook: &Workbook, qualifier: &str) -> ExternalTarget {
    let trimmed = qualifier.trim();
    if let Ok(index) = trimmed.parse::<u32>()
        && let Some(link) = workbook
            .external_links()
            .iter()
            .find(|link| link.index() == index)
    {
        return declared_external_target(link);
    }
    let folded = qualifier.to_lowercase();
    let base = basename_folded(qualifier);
    for link in workbook.external_links() {
        let target = link.book().target();
        let target_folded = target.to_lowercase();
        let target_base = basename_folded(target);
        if target_folded == folded || target_base == folded || target_base == base {
            return declared_external_target(link);
        }
    }
    ExternalTarget {
        declared: false,
        link_index: None,
        target: folded,
        sheet_names: Vec::new(),
    }
}

fn declared_external_target(link: &ExternalLink) -> ExternalTarget {
    ExternalTarget {
        declared: true,
        link_index: Some(link.index()),
        target: link.book().target().to_owned(),
        sheet_names: link.book().sheet_names().to_vec(),
    }
}

fn sheet_range_text(sheets: &SheetRange) -> String {
    match sheets {
        SheetRange::Single(sheet) => sheet.clone(),
        SheetRange::Range { first, last } => format!("{first}:{last}"),
    }
}

fn form_for_bounds(bounds: RangeRef, three_d: bool, external: bool) -> ReferenceForm {
    if external {
        return ReferenceForm::External;
    }
    if three_d {
        return ReferenceForm::ThreeD;
    }
    match bounds {
        RangeRef::WholeColumns { .. } => ReferenceForm::WholeColumns,
        RangeRef::WholeRows { .. } => ReferenceForm::WholeRows,
        RangeRef::Cells { start, end } => {
            if start.addr() == end.addr() {
                ReferenceForm::Cell
            } else {
                ReferenceForm::Range
            }
        }
    }
}

fn resolve_bound_reference(
    index: &ModelIndex<'_>,
    current: &SheetMeta,
    qualifier: Option<&ReferenceQualifier>,
    bounds: RangeRef,
) -> BoundReference {
    match qualifier {
        None => BoundReference {
            form: form_for_bounds(bounds, false, false),
            bounds,
            resolution: ReferenceResolution::Local(SheetTarget::Single {
                sheet_id: current.id.clone(),
                sheet_name: current.name.clone(),
            }),
        },
        Some(qualifier) => {
            if let Some(workbook_name) = qualifier.workbook.as_ref() {
                let target = resolve_external_target(index.workbook, workbook_name);
                return BoundReference {
                    form: ReferenceForm::External,
                    bounds,
                    resolution: ReferenceResolution::External {
                        target,
                        sheets: sheet_range_text(&qualifier.sheets),
                    },
                };
            }
            match &qualifier.sheets {
                SheetRange::Single(sheet_name) => {
                    if let Some(meta) = index.sheet_meta_by_name(sheet_name) {
                        BoundReference {
                            form: form_for_bounds(bounds, false, false),
                            bounds,
                            resolution: ReferenceResolution::Local(SheetTarget::Single {
                                sheet_id: meta.id.clone(),
                                sheet_name: meta.name.clone(),
                            }),
                        }
                    } else {
                        BoundReference {
                            form: form_for_bounds(bounds, false, false),
                            bounds,
                            resolution: ReferenceResolution::Unresolved(UnresolvedReference {
                                reason: format!("sheet '{sheet_name}' does not exist"),
                                sheet: Some(sheet_name.to_lowercase()),
                                start_sheet: None,
                                end_sheet: None,
                            }),
                        }
                    }
                }
                SheetRange::Range { first, last } => {
                    let start = index.sheet_meta_by_name(first);
                    let end = index.sheet_meta_by_name(last);
                    match (start, end) {
                        (Some(start), Some(end)) if start.tab_index <= end.tab_index => {
                            let sheet_metas = index
                                .sheets
                                .get(start.tab_index..=end.tab_index)
                                .unwrap_or(&[]);
                            let sheet_ids =
                                sheet_metas.iter().map(|meta| meta.id.clone()).collect();
                            let sheet_names =
                                sheet_metas.iter().map(|meta| meta.name.clone()).collect();
                            BoundReference {
                                form: ReferenceForm::ThreeD,
                                bounds,
                                resolution: ReferenceResolution::Local(SheetTarget::ThreeD {
                                    start_sheet_id: start.id.clone(),
                                    start_sheet_name: start.name.clone(),
                                    end_sheet_id: end.id.clone(),
                                    end_sheet_name: end.name.clone(),
                                    sheet_ids,
                                    sheet_names,
                                }),
                            }
                        }
                        (Some(_), Some(_)) => BoundReference {
                            form: ReferenceForm::ThreeD,
                            bounds,
                            resolution: ReferenceResolution::Unresolved(UnresolvedReference {
                                reason: "3D sheet range is reversed in workbook tab order"
                                    .to_owned(),
                                sheet: None,
                                start_sheet: Some(first.to_lowercase()),
                                end_sheet: Some(last.to_lowercase()),
                            }),
                        },
                        (start_meta, end_meta) => {
                            let reason = match (start_meta.is_some(), end_meta.is_some()) {
                                (false, false) => format!(
                                    "3D sheet range start '{first}' and end '{last}' do not exist"
                                ),
                                (false, true) => {
                                    format!("3D sheet range start '{first}' does not exist")
                                }
                                (true, false) => {
                                    format!("3D sheet range end '{last}' does not exist")
                                }
                                (true, true) => "invalid 3D sheet range".to_owned(),
                            };
                            BoundReference {
                                form: ReferenceForm::ThreeD,
                                bounds,
                                resolution: ReferenceResolution::Unresolved(UnresolvedReference {
                                    reason,
                                    sheet: None,
                                    start_sheet: Some(first.to_lowercase()),
                                    end_sheet: Some(last.to_lowercase()),
                                }),
                            }
                        }
                    }
                }
            }
        }
    }
}

enum SimpleOperand {
    Cell {
        qualifier: Option<ReferenceQualifier>,
        col: u32,
        row: u32,
        col_abs: bool,
        row_abs: bool,
    },
    Column {
        qualifier: Option<ReferenceQualifier>,
        col: u32,
        abs: bool,
    },
    Row {
        qualifier: Option<ReferenceQualifier>,
        row: u32,
        abs: bool,
    },
}

fn simple_operand(expr: &Expr) -> Option<SimpleOperand> {
    match &expr.kind {
        ExprKind::CellRef(cell) => Some(SimpleOperand::Cell {
            qualifier: cell.qualifier.clone(),
            col: cell.col,
            row: cell.row,
            col_abs: cell.col_abs,
            row_abs: cell.row_abs,
        }),
        ExprKind::ColumnRef(column) => Some(SimpleOperand::Column {
            qualifier: column.qualifier.clone(),
            col: column.col,
            abs: column.abs,
        }),
        ExprKind::RowRef(row) => Some(SimpleOperand::Row {
            qualifier: row.qualifier.clone(),
            row: row.row,
            abs: row.abs,
        }),
        _ => None,
    }
}

fn combine_qualifiers(
    left: Option<ReferenceQualifier>,
    right: Option<ReferenceQualifier>,
) -> Option<Option<ReferenceQualifier>> {
    match (left, right) {
        (None, None) => Some(None),
        (Some(qualifier), None) | (None, Some(qualifier)) => Some(Some(qualifier)),
        (Some(left), Some(right)) if left == right => Some(Some(left)),
        (Some(_), Some(_)) => None,
    }
}

fn build_simple_range_bounds(
    left: &SimpleOperand,
    right: &SimpleOperand,
) -> Option<Result<(Option<ReferenceQualifier>, RangeRef), String>> {
    match (left, right) {
        (
            SimpleOperand::Cell {
                qualifier: lq,
                col: lc,
                row: lr,
                col_abs: lca,
                row_abs: lra,
            },
            SimpleOperand::Cell {
                qualifier: rq,
                col: rc,
                row: rr,
                col_abs: rca,
                row_abs: rra,
            },
        ) => {
            let qualifier = combine_qualifiers(lq.clone(), rq.clone())?;
            let left_addr = match CellAddr::new(*lr, *lc) {
                Ok(addr) => addr,
                Err(error) => return Some(Err(format!("invalid range start: {error}"))),
            };
            let right_addr = match CellAddr::new(*rr, *rc) {
                Ok(addr) => addr,
                Err(error) => return Some(Err(format!("invalid range end: {error}"))),
            };
            let mut start = CoreCellRef::with_absolute(left_addr, *lca, *lra);
            let mut end = CoreCellRef::with_absolute(right_addr, *rca, *rra);
            if start.addr() > end.addr() {
                std::mem::swap(&mut start, &mut end);
            }
            match RangeRef::cells(start, end) {
                Ok(range) => Some(Ok((qualifier, range))),
                Err(error) => Some(Err(format!("invalid cell range: {error}"))),
            }
        }
        (
            SimpleOperand::Column {
                qualifier: lq,
                col: lc,
                abs: la,
            },
            SimpleOperand::Column {
                qualifier: rq,
                col: rc,
                abs: ra,
            },
        ) => {
            let qualifier = combine_qualifiers(lq.clone(), rq.clone())?;
            let mut start = match CoreColumnRef::with_absolute(*lc, *la) {
                Ok(column) => column,
                Err(error) => return Some(Err(format!("invalid column reference: {error}"))),
            };
            let mut end = match CoreColumnRef::with_absolute(*rc, *ra) {
                Ok(column) => column,
                Err(error) => return Some(Err(format!("invalid column reference: {error}"))),
            };
            if start.col() > end.col() {
                std::mem::swap(&mut start, &mut end);
            }
            match RangeRef::whole_columns(start, end) {
                Ok(range) => Some(Ok((qualifier, range))),
                Err(error) => Some(Err(format!("invalid column range: {error}"))),
            }
        }
        (
            SimpleOperand::Row {
                qualifier: lq,
                row: lr,
                abs: la,
            },
            SimpleOperand::Row {
                qualifier: rq,
                row: rr,
                abs: ra,
            },
        ) => {
            let qualifier = combine_qualifiers(lq.clone(), rq.clone())?;
            let mut start = match CoreRowRef::with_absolute(*lr, *la) {
                Ok(row) => row,
                Err(error) => return Some(Err(format!("invalid row reference: {error}"))),
            };
            let mut end = match CoreRowRef::with_absolute(*rr, *ra) {
                Ok(row) => row,
                Err(error) => return Some(Err(format!("invalid row reference: {error}"))),
            };
            if start.row() > end.row() {
                std::mem::swap(&mut start, &mut end);
            }
            match RangeRef::whole_rows(start, end) {
                Ok(range) => Some(Ok((qualifier, range))),
                Err(error) => Some(Err(format!("invalid row range: {error}"))),
            }
        }
        _ => None,
    }
}

fn simple_range_from_ast(
    index: &ModelIndex<'_>,
    current: &SheetMeta,
    left: &Expr,
    right: &Expr,
) -> Option<Result<BoundReference, String>> {
    let left_operand = simple_operand(left)?;
    let right_operand = simple_operand(right)?;
    match build_simple_range_bounds(&left_operand, &right_operand)? {
        Ok((qualifier, bounds)) => Some(Ok(resolve_bound_reference(
            index,
            current,
            qualifier.as_ref(),
            bounds,
        ))),
        Err(message) => Some(Err(message)),
    }
}

fn simple_reference_from_ast(
    index: &ModelIndex<'_>,
    current: &SheetMeta,
    expr: &Expr,
) -> Result<BoundReference, String> {
    match &expr.kind {
        ExprKind::CellRef(cell) => {
            let addr = CellAddr::new(cell.row, cell.col)
                .map_err(|error| format!("invalid cell reference: {error}"))?;
            let bounds =
                RangeRef::single(CoreCellRef::with_absolute(addr, cell.col_abs, cell.row_abs));
            Ok(resolve_bound_reference(
                index,
                current,
                cell.qualifier.as_ref(),
                bounds,
            ))
        }
        ExprKind::ColumnRef(column) => {
            let col = CoreColumnRef::with_absolute(column.col, column.abs)
                .map_err(|error| format!("invalid column reference: {error}"))?;
            let bounds = RangeRef::whole_columns(col, col)
                .map_err(|error| format!("invalid column range: {error}"))?;
            Ok(resolve_bound_reference(
                index,
                current,
                column.qualifier.as_ref(),
                bounds,
            ))
        }
        ExprKind::RowRef(row) => {
            let row_ref = CoreRowRef::with_absolute(row.row, row.abs)
                .map_err(|error| format!("invalid row reference: {error}"))?;
            let bounds = RangeRef::whole_rows(row_ref, row_ref)
                .map_err(|error| format!("invalid row range: {error}"))?;
            Ok(resolve_bound_reference(
                index,
                current,
                row.qualifier.as_ref(),
                bounds,
            ))
        }
        _ => Err("expression is not a simple cell/column/row reference".to_owned()),
    }
}

fn specifier_uses_this_row(specifier: &StructuredSpecifier) -> bool {
    match specifier {
        StructuredSpecifier::ThisRow(_) => true,
        StructuredSpecifier::Compound(items) => items.iter().any(|item| {
            matches!(
                item,
                StructuredCompoundItem::Keyword(StructuredKeyword::ThisRow)
            )
        }),
        StructuredSpecifier::Column(_) | StructuredSpecifier::Keyword(_) => false,
    }
}

struct TableGeometry<'a> {
    table: &'a Table,
    top: u32,
    bottom: u32,
    left: u32,
    right: u32,
    header_rows: u32,
    totals_rows: u32,
}

impl<'a> TableGeometry<'a> {
    fn new(table: &'a Table) -> Result<Self, String> {
        let RangeRef::Cells { start, end } = table.reference() else {
            return Err("table reference is not a cell rectangle".to_owned());
        };
        Ok(Self {
            table,
            top: start.addr().row(),
            bottom: end.addr().row(),
            left: start.addr().col(),
            right: end.addr().col(),
            header_rows: table.header_row_count(),
            totals_rows: table.totals_row_count(),
        })
    }

    fn data_interval(&self) -> Result<(u32, u32), String> {
        let start = self
            .top
            .checked_add(self.header_rows)
            .ok_or_else(|| "table row range overflows".to_owned())?;
        let end = self
            .bottom
            .checked_sub(self.totals_rows)
            .ok_or_else(|| "table has no data rows".to_owned())?;
        if start > end {
            return Err("table has no data rows".to_owned());
        }
        Ok((start, end))
    }

    fn keyword_interval(
        &self,
        keyword: StructuredKeyword,
        anchor: Option<CellAddr>,
    ) -> Result<(u32, u32), String> {
        match keyword {
            StructuredKeyword::All => Ok((self.top, self.bottom)),
            StructuredKeyword::Data => self.data_interval(),
            StructuredKeyword::Headers => {
                if self.header_rows > 0 {
                    Ok((self.top, self.top))
                } else {
                    Err("table has no header row".to_owned())
                }
            }
            StructuredKeyword::Totals => {
                if self.totals_rows > 0 {
                    Ok((self.bottom, self.bottom))
                } else {
                    Err("table has no totals row".to_owned())
                }
            }
            StructuredKeyword::ThisRow => {
                let Some(anchor) = anchor else {
                    return Err("this-row reference has no formula cell anchor".to_owned());
                };
                let row = anchor.row();
                if row < self.top || row > self.bottom {
                    return Err("this-row reference anchor is outside table".to_owned());
                }
                Ok((row, row))
            }
        }
    }

    fn column_coord(&self, name: &str) -> Result<u32, String> {
        let folded = name.to_lowercase();
        let index = self
            .table
            .columns()
            .iter()
            .position(|column| column.name().to_lowercase() == folded)
            .ok_or_else(|| format!("unknown structured column '{name}'"))?;
        let offset = u32::try_from(index).map_err(|_| "column index overflow".to_owned())?;
        let col = self
            .left
            .checked_add(offset)
            .ok_or_else(|| "structured column coordinate overflow".to_owned())?;
        if col > self.right {
            return Err("structured column is outside table".to_owned());
        }
        Ok(col)
    }
}

fn merge_intervals(mut intervals: Vec<(u32, u32)>, error: &str) -> Result<(u32, u32), String> {
    intervals.sort_unstable();
    let Some(&(first_start, first_end)) = intervals.first() else {
        return Err(error.to_owned());
    };
    let mut current_start = first_start;
    let mut current_end = first_end;
    for &(start, end) in intervals.iter().skip(1) {
        if start <= current_end.saturating_add(1) {
            current_end = current_end.max(end);
        } else {
            return Err(error.to_owned());
        }
    }
    if current_start > current_end {
        current_start = current_end;
    }
    Ok((current_start, current_end))
}

fn structured_bounds(
    geometry: &TableGeometry<'_>,
    specifier: &StructuredSpecifier,
    anchor: Option<CellAddr>,
) -> Result<RangeRef, String> {
    let (row_start, row_end, col_start, col_end) = match specifier {
        StructuredSpecifier::Column(column) => {
            let (start, end) = geometry.data_interval()?;
            let col = geometry.column_coord(&column.name)?;
            (start, end, col, col)
        }
        StructuredSpecifier::ThisRow(column) => {
            let (start, end) = geometry.keyword_interval(StructuredKeyword::ThisRow, anchor)?;
            let (left, right) = match column {
                Some(column) => {
                    let col = geometry.column_coord(&column.name)?;
                    (col, col)
                }
                None => (geometry.left, geometry.right),
            };
            (start, end, left, right)
        }
        StructuredSpecifier::Keyword(keyword) => {
            let (start, end) = geometry.keyword_interval(*keyword, anchor)?;
            (start, end, geometry.left, geometry.right)
        }
        StructuredSpecifier::Compound(items) => {
            let mut row_intervals = Vec::new();
            let mut col_intervals = Vec::new();
            for item in items {
                match item {
                    StructuredCompoundItem::Keyword(keyword) => {
                        row_intervals.push(geometry.keyword_interval(*keyword, anchor)?);
                    }
                    StructuredCompoundItem::Column(column) => {
                        let col = geometry.column_coord(&column.name)?;
                        col_intervals.push((col, col));
                    }
                    StructuredCompoundItem::ColumnRange { start, end } => {
                        let start_col = geometry.column_coord(&start.name)?;
                        let end_col = geometry.column_coord(&end.name)?;
                        if start_col > end_col {
                            return Err("inverted structured column range".to_owned());
                        }
                        col_intervals.push((start_col, end_col));
                    }
                }
            }
            if row_intervals.is_empty() {
                row_intervals.push(geometry.data_interval()?);
            }
            if col_intervals.is_empty() {
                col_intervals.push((geometry.left, geometry.right));
            }
            let (row_start, row_end) =
                merge_intervals(row_intervals, "discontiguous structured rows")?;
            let (col_start, col_end) =
                merge_intervals(col_intervals, "discontiguous structured columns")?;
            (row_start, row_end, col_start, col_end)
        }
    };
    let top_left =
        CellAddr::new(row_start, col_start).map_err(|_| "structured bounds outside worksheet")?;
    let bottom_right =
        CellAddr::new(row_end, col_end).map_err(|_| "structured bounds outside worksheet")?;
    RangeRef::cells(CoreCellRef::new(top_left), CoreCellRef::new(bottom_right))
        .map_err(|_| "structured bounds are inverted".to_owned())
}

fn resolve_structured_reference(
    index: &ModelIndex<'_>,
    current: &SheetMeta,
    anchor: Option<CellAddr>,
    reference: &StructuredReference,
) -> BoundStructuredReference {
    let uses_this_row = specifier_uses_this_row(&reference.specifier);
    let anchor_row = if uses_this_row {
        anchor.map(CellAddr::row)
    } else {
        None
    };
    let unresolved = |reason: String, table: Option<&Table>| {
        let sheet_meta = table.and_then(|table| index.sheet_meta_by_id(table.sheet()));
        BoundStructuredReference {
            reference: reference.clone(),
            status: StructuredStatus::Unresolved { reason },
            table_id: table.map(Table::id),
            table_name: table.map(|table| table.name().to_owned()),
            sheet_id: table.map(|table| table.sheet().clone()),
            sheet_name: sheet_meta.map(|meta| meta.name.clone()),
            bounds: None,
            anchor_row,
            uses_this_row,
            columns: Vec::new(),
        }
    };
    let table = if let Some(name) = reference.table.as_deref() {
        match index.table_by_name(name) {
            Some(table) => table,
            None => return unresolved(format!("table '{name}' not found"), None),
        }
    } else {
        let Some(anchor) = anchor else {
            return unresolved(
                "table-less structured reference requires a formula cell anchor".to_owned(),
                None,
            );
        };
        match index.table_for_anchor(&current.id, anchor) {
            Ok(Some(table)) => table,
            Ok(None) => {
                return unresolved("no table contains the formula cell anchor".to_owned(), None);
            }
            Err(reason) => return unresolved(reason, None),
        }
    };
    let geometry = match TableGeometry::new(table) {
        Ok(geometry) => geometry,
        Err(reason) => return unresolved(reason, Some(table)),
    };
    let bounds = match structured_bounds(&geometry, &reference.specifier, anchor) {
        Ok(bounds) => bounds,
        Err(reason) => return unresolved(reason, Some(table)),
    };
    let Some(sheet_meta) = index.sheet_meta_by_id(table.sheet()) else {
        return unresolved("table owning sheet not found".to_owned(), Some(table));
    };
    let RangeRef::Cells { start, end } = bounds else {
        return unresolved(
            "structured bounds are not a cell rectangle".to_owned(),
            Some(table),
        );
    };
    let col_start = start.addr().col();
    let col_end = end.addr().col();
    let mut columns = Vec::new();
    for (column_index, column) in table.columns().iter().enumerate() {
        let Ok(offset) = u32::try_from(column_index) else {
            continue;
        };
        let Some(col) = geometry.left.checked_add(offset) else {
            continue;
        };
        if col >= col_start && col <= col_end && col <= geometry.right {
            columns.push(BoundTableColumn {
                id: column.id(),
                name: column.name().to_owned(),
                index: column_index,
                col,
                has_calculated_formula: column.calculated_column_formula().is_some(),
                calculated_column_formula: column
                    .calculated_column_formula()
                    .map(|formula| formula.raw_text().to_owned()),
                totals_row_function: column.totals_row_function().map(str::to_owned),
                totals_row_label: column.totals_row_label().map(str::to_owned),
            });
        }
    }
    BoundStructuredReference {
        reference: reference.clone(),
        status: StructuredStatus::Resolved,
        table_id: Some(table.id()),
        table_name: Some(table.name().to_owned()),
        sheet_id: Some(sheet_meta.id.clone()),
        sheet_name: Some(sheet_meta.name.clone()),
        bounds: Some(bounds),
        anchor_row,
        uses_this_row,
        columns,
    }
}

fn normalize_local_name(text: &str) -> String {
    let lowered = text.to_lowercase();
    lowered
        .strip_prefix("_xlpm.")
        .unwrap_or(&lowered)
        .to_owned()
}

fn is_hidden_local_syntax(text: &str) -> bool {
    text.to_lowercase().starts_with("_xlpm.")
}

fn span_end_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

struct LocalInfo {
    id: LocalId,
    name: String,
    normalized: String,
}

struct DefinitionShape {
    is_reference: bool,
    targets: Vec<DefinedNameTarget>,
    dynamic_functions: BTreeSet<String>,
    opaque: Option<(String, String)>,
}

impl DefinitionShape {
    fn value() -> Self {
        Self {
            is_reference: false,
            targets: Vec::new(),
            dynamic_functions: BTreeSet::new(),
            opaque: None,
        }
    }

    fn opaque(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            is_reference: false,
            targets: Vec::new(),
            dynamic_functions: BTreeSet::new(),
            opaque: Some((code.into(), message.into())),
        }
    }

    fn merge_operands(operands: Vec<Self>) -> Self {
        let mut result = Self::value();
        for operand in operands {
            if let Some((code, message)) = operand.opaque {
                return Self::opaque(code, message);
            }
            result.targets.extend(operand.targets);
            result.dynamic_functions.extend(operand.dynamic_functions);
        }
        result
    }

    fn into_definition(self) -> DefinedNameDefinition {
        if let Some((code, message)) = self.opaque {
            return DefinedNameDefinition::Opaque { code, message };
        }
        let dynamic_functions = self.dynamic_functions.into_iter().collect::<Vec<_>>();
        if self.is_reference {
            DefinedNameDefinition::Reference {
                targets: self.targets,
                dynamic_functions,
            }
        } else {
            DefinedNameDefinition::Value {
                targets: self.targets,
                dynamic_functions,
            }
        }
    }
}

struct Binder<'a> {
    index: &'a ModelIndex<'a>,
    current: SheetMeta,
    anchor: Option<CellAddr>,
    options: &'a BindOptions,
    locals: Vec<LocalInfo>,
    next_local_id: LocalId,
    diagnostics: Vec<Diagnostic>,
    uses_implicit_intersection: bool,
    uses_spill: bool,
}

impl<'a> Binder<'a> {
    fn new(index: &'a ModelIndex<'a>, current: SheetMeta, options: &'a BindOptions) -> Self {
        Self {
            index,
            current,
            anchor: options.anchor,
            options,
            locals: Vec::new(),
            next_local_id: 0,
            diagnostics: Vec::new(),
            uses_implicit_intersection: false,
            uses_spill: false,
        }
    }

    fn push_diag(
        &mut self,
        code: &str,
        severity: Severity,
        message: impl Into<String>,
        span: Span,
    ) {
        let primary = DiagnosticLocation::formula_span(
            Some(self.current.name.clone()),
            self.anchor,
            span_end_u32(span.start),
            span_end_u32(span.end),
        );
        self.diagnostics.push(Diagnostic::new(
            code,
            severity,
            DiagnosticCategory::Formula,
            message,
            primary,
        ));
    }

    fn push_diag_with_note(
        &mut self,
        code: &str,
        severity: Severity,
        message: impl Into<String>,
        span: Span,
        note: impl Into<String>,
    ) {
        let primary = DiagnosticLocation::formula_span(
            Some(self.current.name.clone()),
            self.anchor,
            span_end_u32(span.start),
            span_end_u32(span.end),
        );
        self.diagnostics.push(
            Diagnostic::new(
                code,
                severity,
                DiagnosticCategory::Formula,
                message,
                primary,
            )
            .with_note(note),
        );
    }

    fn report_unresolved_reference(&mut self, reference: &BoundReference, span: Span) {
        match &reference.resolution {
            ReferenceResolution::Local(_) => {}
            ReferenceResolution::External { target, .. } => {
                if !target.declared {
                    self.push_diag(
                        DIAG_EXTERNAL_UNDECLARED,
                        Severity::Warning,
                        format!(
                            "external workbook {} does not match a declared workbook link",
                            target.display_label()
                        ),
                        span,
                    );
                }
            }
            ReferenceResolution::Unresolved(unresolved) => {
                self.push_diag_with_note(
                    DIAG_REF_UNRESOLVED,
                    Severity::Error,
                    format!("reference could not be resolved: {}", unresolved.reason),
                    span,
                    unresolved.reason.clone(),
                );
            }
        }
    }

    fn alloc_local(&mut self) -> LocalId {
        let id = self.next_local_id;
        self.next_local_id = self.next_local_id.saturating_add(1);
        id
    }

    fn lookup_local(&self, text: &str) -> Option<LocalInfo> {
        let normalized = normalize_local_name(text);
        self.locals
            .iter()
            .rev()
            .find(|local| local.normalized == normalized)
            .map(|local| LocalInfo {
                id: local.id,
                name: local.name.clone(),
                normalized: local.normalized.clone(),
            })
    }

    fn bind_reference_bounds(
        &mut self,
        qualifier: Option<&ReferenceQualifier>,
        bounds: RangeRef,
        span: Span,
    ) -> BoundReference {
        let reference = resolve_bound_reference(self.index, &self.current, qualifier, bounds);
        self.report_unresolved_reference(&reference, span);
        reference
    }

    fn bind_cell_ref(&mut self, cell: &AstCellRef, span: Span) -> BoundExpr {
        let addr = match CellAddr::new(cell.row, cell.col) {
            Ok(addr) => addr,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("cell reference is outside worksheet bounds: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let bounds = RangeRef::single(CoreCellRef::with_absolute(addr, cell.col_abs, cell.row_abs));
        let reference = self.bind_reference_bounds(cell.qualifier.as_ref(), bounds, span);
        BoundExpr::new(BoundExprKind::Reference(reference), span)
    }

    fn bind_column_ref(&mut self, column: &AstColumnRef, span: Span) -> BoundExpr {
        let col = match CoreColumnRef::with_absolute(column.col, column.abs) {
            Ok(col) => col,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("column reference is outside worksheet bounds: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let bounds = match RangeRef::whole_columns(col, col) {
            Ok(bounds) => bounds,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("invalid column range: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let reference = self.bind_reference_bounds(column.qualifier.as_ref(), bounds, span);
        BoundExpr::new(BoundExprKind::Reference(reference), span)
    }

    fn bind_row_ref(&mut self, row: &AstRowRef, span: Span) -> BoundExpr {
        let row_ref = match CoreRowRef::with_absolute(row.row, row.abs) {
            Ok(row_ref) => row_ref,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("row reference is outside worksheet bounds: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let bounds = match RangeRef::whole_rows(row_ref, row_ref) {
            Ok(bounds) => bounds,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("invalid row range: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let reference = self.bind_reference_bounds(row.qualifier.as_ref(), bounds, span);
        BoundExpr::new(BoundExprKind::Reference(reference), span)
    }

    fn try_bind_simple_range(
        &mut self,
        left: &Expr,
        right: &Expr,
        span: Span,
    ) -> Option<BoundExpr> {
        let result = simple_range_from_ast(self.index, &self.current, left, right)?;
        let bound = match result {
            Ok(reference) => {
                self.report_unresolved_reference(&reference, span);
                BoundExpr::new(BoundExprKind::Reference(reference), span)
            }
            Err(message) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("range reference is invalid: {message}"),
                    span,
                );
                BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span)
            }
        };
        Some(bound)
    }

    fn bind_expr(&mut self, expr: &Expr) -> BoundExpr {
        match &expr.kind {
            ExprKind::Number(value) => BoundExpr::new(BoundExprKind::Number(*value), expr.span),
            ExprKind::Text(value) => BoundExpr::new(BoundExprKind::Text(value.clone()), expr.span),
            ExprKind::Boolean(value) => BoundExpr::new(BoundExprKind::Boolean(*value), expr.span),
            ExprKind::Error(literal) => BoundExpr::new(BoundExprKind::Error(*literal), expr.span),
            ExprKind::CellRef(cell) => self.bind_cell_ref(cell, expr.span),
            ExprKind::ColumnRef(column) => self.bind_column_ref(column, expr.span),
            ExprKind::RowRef(row) => self.bind_row_ref(row, expr.span),
            ExprKind::Name(name) => self.bind_name_expr(name, expr.span),
            ExprKind::StructuredRef(reference) => self.bind_structured(reference, expr.span),
            ExprKind::Unary { op, operand } => {
                let operand = self.bind_expr(operand);
                BoundExpr::new(
                    BoundExprKind::Unary {
                        op: *op,
                        operand: Box::new(operand),
                    },
                    expr.span,
                )
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::Range
                    && let Some(bound) = self.try_bind_simple_range(left, right, expr.span)
                {
                    return bound;
                }
                let left = self.bind_expr(left);
                let right = self.bind_expr(right);
                BoundExpr::new(
                    BoundExprKind::Binary {
                        op: *op,
                        left: Box::new(left),
                        right: Box::new(right),
                    },
                    expr.span,
                )
            }
            ExprKind::Percent(operand) => {
                let operand = self.bind_expr(operand);
                BoundExpr::new(BoundExprKind::Percent(Box::new(operand)), expr.span)
            }
            ExprKind::Call { callee, args } => self.bind_call(callee, args, expr.span),
            ExprKind::Array(array) => {
                let rows = array
                    .rows
                    .iter()
                    .map(|row| row.iter().map(|item| self.bind_expr(item)).collect())
                    .collect();
                BoundExpr::new(BoundExprKind::Array(BoundArray { rows }), expr.span)
            }
            ExprKind::Missing => BoundExpr::new(BoundExprKind::Missing, expr.span),
            ExprKind::Spill(operand) => self.bind_spill(operand, expr.span),
            ExprKind::ImplicitIntersection(operand) => {
                self.uses_implicit_intersection = true;
                let operand = self.bind_expr(operand);
                BoundExpr::new(
                    BoundExprKind::ImplicitIntersection(Box::new(operand)),
                    expr.span,
                )
            }
        }
    }

    fn bind_spill(&mut self, operand: &Expr, span: Span) -> BoundExpr {
        self.uses_spill = true;
        let operand = self.bind_expr(operand);
        if self.options.formula_context == FormulaContext::Legacy {
            self.push_diag(
                DIAG_SPILL_LEGACY_CONTEXT,
                Severity::Warning,
                "spill reference '#' is used in a legacy formula context",
                span,
            );
        }
        match spill_anchor(&operand) {
            Ok(anchor) => BoundExpr::new(
                BoundExprKind::Spill {
                    operand: Box::new(operand),
                    anchor: Some(anchor),
                    valid: true,
                    reason: None,
                },
                span,
            ),
            Err(reason) => {
                self.push_diag_with_note(
                    DIAG_SPILL_INVALID,
                    Severity::Error,
                    format!("invalid spill reference: {reason}"),
                    span,
                    reason.clone(),
                );
                BoundExpr::new(
                    BoundExprKind::Spill {
                        operand: Box::new(operand),
                        anchor: None,
                        valid: false,
                        reason: Some(reason),
                    },
                    span,
                )
            }
        }
    }

    fn bind_structured(&mut self, reference: &StructuredReference, span: Span) -> BoundExpr {
        let resolved =
            resolve_structured_reference(self.index, &self.current, self.anchor, reference);
        if let StructuredStatus::Unresolved { reason } = &resolved.status {
            let printed = print_structured_reference(reference);
            self.push_diag_with_note(
                DIAG_STRUCTURED_UNRESOLVED,
                Severity::Error,
                format!("structured reference {printed} could not be resolved: {reason}"),
                span,
                reason.clone(),
            );
        }
        BoundExpr::new(BoundExprKind::StructuredReference(resolved), span)
    }

    fn bind_name_expr(&mut self, name: &AstName, span: Span) -> BoundExpr {
        if name.qualifier.is_none() {
            if let Some(local) = self.lookup_local(&name.text) {
                return BoundExpr::new(
                    BoundExprKind::LocalRef(LocalRef {
                        id: local.id,
                        name: name.text.clone(),
                    }),
                    span,
                );
            }
            if is_hidden_local_syntax(&name.text) {
                let reason = "hidden local name is not bound in this scope".to_owned();
                self.push_diag_with_note(
                    DIAG_NAME_UNKNOWN,
                    Severity::Error,
                    format!("name '{}' is not bound in this scope", name.text),
                    span,
                    reason.clone(),
                );
                return BoundExpr::new(
                    BoundExprKind::Name(BoundName {
                        raw: name.text.clone(),
                        resolution: NameResolution::Unresolved {
                            name: name.text.clone(),
                            sheet: Some(self.current.name.clone()),
                            reason,
                        },
                    }),
                    span,
                );
            }
        }
        let resolution = self.resolve_name_resolution(name, span);
        BoundExpr::new(
            BoundExprKind::Name(BoundName {
                raw: name.text.clone(),
                resolution,
            }),
            span,
        )
    }

    fn resolve_name_resolution(&mut self, name: &AstName, span: Span) -> NameResolution {
        if let Some(qualifier) = name.qualifier.as_ref() {
            if let Some(workbook_name) = qualifier.workbook.as_ref() {
                let target = resolve_external_target(self.index.workbook, workbook_name);
                if !target.declared {
                    self.push_diag(
                        DIAG_EXTERNAL_UNDECLARED,
                        Severity::Warning,
                        format!(
                            "external workbook {} does not match a declared workbook link",
                            target.display_label()
                        ),
                        span,
                    );
                }
                return NameResolution::External {
                    target,
                    sheets: sheet_range_text(&qualifier.sheets),
                    name: name.text.clone(),
                };
            }
            match &qualifier.sheets {
                SheetRange::Single(sheet_name) => {
                    let Some(meta) = self.index.sheet_meta_by_name(sheet_name).cloned() else {
                        let reason = format!("sheet '{sheet_name}' does not exist");
                        self.push_diag_with_note(
                            DIAG_REF_UNRESOLVED,
                            Severity::Error,
                            format!("name reference could not be resolved: {reason}"),
                            span,
                            reason.clone(),
                        );
                        return NameResolution::Unresolved {
                            name: name.text.clone(),
                            sheet: Some(sheet_name.to_lowercase()),
                            reason,
                        };
                    };
                    if let Some(resolution) =
                        self.resolve_name_in_sheet_scope(&meta, &name.text, span, Some(&meta.name))
                    {
                        return resolution;
                    } else {
                        let reason = format!(
                            "name '{}' is not defined on sheet '{}' or workbook scope",
                            name.text, meta.name
                        );
                        self.push_diag_with_note(
                            DIAG_NAME_UNKNOWN,
                            Severity::Error,
                            format!("unknown name '{}'", name.text),
                            span,
                            reason.clone(),
                        );
                        return NameResolution::Unresolved {
                            name: name.text.clone(),
                            sheet: Some(meta.name.clone()),
                            reason,
                        };
                    }
                }
                SheetRange::Range { first, last } => {
                    let reason = format!(
                        "3D-qualified defined name '{first}:{last}!{}' is not supported",
                        name.text
                    );
                    self.push_diag_with_note(
                        DIAG_REF_UNRESOLVED,
                        Severity::Error,
                        format!("name reference could not be resolved: {reason}"),
                        span,
                        reason.clone(),
                    );
                    return NameResolution::Unresolved {
                        name: name.text.clone(),
                        sheet: None,
                        reason,
                    };
                }
            }
        }
        let current = self.current.clone();
        let current_name = self.current.name.clone();
        if let Some(resolution) =
            self.resolve_name_in_sheet_scope(&current, &name.text, span, Some(&current_name))
        {
            resolution
        } else {
            let reason = format!(
                "name '{}' is not defined on sheet '{}' or workbook scope",
                name.text, self.current.name
            );
            self.push_diag_with_note(
                DIAG_NAME_UNKNOWN,
                Severity::Error,
                format!("unknown name '{}'", name.text),
                span,
                reason.clone(),
            );
            NameResolution::Unresolved {
                name: name.text.clone(),
                sheet: Some(self.current.name.clone()),
                reason,
            }
        }
    }

    fn resolve_name_in_sheet_scope(
        &mut self,
        context: &SheetMeta,
        name_text: &str,
        span: Span,
        sheet_label: Option<&str>,
    ) -> Option<NameResolution> {
        let sheet_scope = DefinedNameScope::Sheet(context.id.clone());
        let defined = match self.index.defined_name(&sheet_scope, name_text) {
            NameLookup::Found(defined) => defined,
            NameLookup::Ambiguous => {
                let reason = format!(
                    "defined name '{name_text}' is duplicated on sheet '{}'",
                    context.name
                );
                self.push_diag_with_note(
                    DIAG_NAME_AMBIGUOUS,
                    Severity::Error,
                    format!("ambiguous defined name '{name_text}'"),
                    span,
                    reason.clone(),
                );
                return Some(NameResolution::Unresolved {
                    name: name_text.to_owned(),
                    sheet: sheet_label.map(str::to_owned),
                    reason,
                });
            }
            NameLookup::Missing => {
                match self
                    .index
                    .defined_name(&DefinedNameScope::Workbook, name_text)
                {
                    NameLookup::Found(defined) => defined,
                    NameLookup::Ambiguous => {
                        let reason =
                            format!("workbook-scoped defined name '{name_text}' is duplicated");
                        self.push_diag_with_note(
                            DIAG_NAME_AMBIGUOUS,
                            Severity::Error,
                            format!("ambiguous defined name '{name_text}'"),
                            span,
                            reason.clone(),
                        );
                        return Some(NameResolution::Unresolved {
                            name: name_text.to_owned(),
                            sheet: sheet_label.map(str::to_owned),
                            reason,
                        });
                    }
                    NameLookup::Missing => return None,
                }
            }
        };
        let definition = self.classify_defined_name(defined);
        if let DefinedNameDefinition::Opaque { code, message } = &definition {
            self.push_diag_with_note(
                DIAG_NAME_OPAQUE,
                Severity::Error,
                format!("defined name '{}' has an opaque definition", defined.name()),
                span,
                format!("{code}: {message}"),
            );
        } else if let Some(reason) = definition_unresolved_reason(&definition) {
            self.push_diag_with_note(
                DIAG_NAME_TARGET_UNRESOLVED,
                Severity::Error,
                format!(
                    "defined name '{}' contains an unresolved target",
                    defined.name()
                ),
                span,
                reason,
            );
        }
        let scope_sheet_name = match defined.scope() {
            DefinedNameScope::Workbook => None,
            DefinedNameScope::Sheet(sheet_id) => self
                .index
                .sheet_meta_by_id(sheet_id)
                .map(|meta| meta.name.clone()),
        };
        Some(NameResolution::Defined {
            name: defined.name().to_owned(),
            scope: defined.scope().clone(),
            scope_sheet_name,
            hidden: defined.is_hidden(),
            builtin: defined.is_builtin(),
            refers_to: defined.refers_to().to_owned(),
            definition,
        })
    }

    fn classify_defined_name(&self, defined: &DefinedName) -> DefinedNameDefinition {
        let mut visited = BTreeSet::new();
        self.classify_defined_name_inner(defined, &mut visited, 0)
            .into_definition()
    }

    fn classify_defined_name_inner(
        &self,
        defined: &DefinedName,
        visited: &mut BTreeSet<(Option<SheetId>, String)>,
        depth: usize,
    ) -> DefinitionShape {
        if depth > 32 {
            return DefinitionShape::opaque("name.depth", "defined name chain is too deep");
        }
        let scope_key = match defined.scope() {
            DefinedNameScope::Workbook => None,
            DefinedNameScope::Sheet(sheet) => Some(sheet.clone()),
        };
        let key = (scope_key, defined.name().to_lowercase());
        if !visited.insert(key.clone()) {
            return DefinitionShape::opaque(
                "name.cycle",
                format!("defined name '{}' refers to itself", defined.name()),
            );
        }
        let context = match defined.scope() {
            DefinedNameScope::Sheet(sheet) => self.index.sheet_meta_by_id(sheet),
            DefinedNameScope::Workbook => self.index.first_sheet(),
        }
        .cloned();
        let result = match context {
            Some(context) => {
                match parse_formula_with_limits(defined.refers_to(), &self.options.limits) {
                    Ok(formula) => self.classify_expr(formula.expr(), &context, visited, depth + 1),
                    Err(error) => DefinitionShape::opaque(error.code(), error.message.clone()),
                }
            }
            None => DefinitionShape::opaque(
                "name.context_sheet_missing",
                "no sheet is available as defined-name context",
            ),
        };
        visited.remove(&key);
        result
    }

    fn classify_expr(
        &self,
        expr: &Expr,
        context: &SheetMeta,
        visited: &mut BTreeSet<(Option<SheetId>, String)>,
        depth: usize,
    ) -> DefinitionShape {
        match &expr.kind {
            ExprKind::CellRef(_) | ExprKind::ColumnRef(_) | ExprKind::RowRef(_) => {
                match simple_reference_from_ast(self.index, context, expr) {
                    Ok(reference) => {
                        let mut shape = DefinitionShape::value();
                        shape.is_reference = true;
                        shape.targets.push(DefinedNameTarget::Reference(reference));
                        shape
                    }
                    Err(message) => DefinitionShape::opaque("name.invalid_reference", message),
                }
            }
            ExprKind::StructuredRef(reference) => {
                let mut shape = DefinitionShape::value();
                shape.is_reference = true;
                shape
                    .targets
                    .push(DefinedNameTarget::Structured(resolve_structured_reference(
                        self.index, context, None, reference,
                    )));
                shape
            }
            ExprKind::Name(name) => self.classify_name_reference(name, context, visited, depth),
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::Range
                    && let Some(result) = simple_range_from_ast(self.index, context, left, right)
                {
                    return match result {
                        Ok(reference) => {
                            let mut shape = DefinitionShape::value();
                            shape.is_reference = true;
                            shape.targets.push(DefinedNameTarget::Reference(reference));
                            shape
                        }
                        Err(message) => DefinitionShape::opaque("name.invalid_reference", message),
                    };
                }
                let left_shape = self.classify_expr(left, context, visited, depth);
                let right_shape = self.classify_expr(right, context, visited, depth);
                let mut shape = DefinitionShape::merge_operands(vec![left_shape, right_shape]);
                shape.is_reference =
                    matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union);
                shape
            }
            ExprKind::Unary { operand, .. } | ExprKind::Percent(operand) => {
                let mut shape = self.classify_expr(operand, context, visited, depth);
                shape.is_reference = false;
                shape
            }
            ExprKind::Spill(operand) | ExprKind::ImplicitIntersection(operand) => {
                self.classify_expr(operand, context, visited, depth)
            }
            ExprKind::Call { callee, args } => {
                let mut dynamic = None;
                if let ExprKind::Name(name) = &callee.kind
                    && name.qualifier.is_none()
                {
                    let canonical = canonical_function_name(&name.text);
                    if canonical == "INDIRECT" || canonical == "OFFSET" {
                        dynamic = Some(canonical);
                    }
                }
                let mut operand_shapes = Vec::new();
                for arg in args {
                    operand_shapes.push(self.classify_expr(arg, context, visited, depth));
                }
                let mut shape = DefinitionShape::merge_operands(operand_shapes);
                if let Some(function) = dynamic {
                    shape.is_reference = true;
                    shape.dynamic_functions.insert(function);
                } else {
                    shape.is_reference = false;
                }
                shape
            }
            ExprKind::Array(array) => {
                let mut shapes = Vec::new();
                for row in &array.rows {
                    for item in row {
                        shapes.push(self.classify_expr(item, context, visited, depth));
                    }
                }
                let mut shape = DefinitionShape::merge_operands(shapes);
                shape.is_reference = false;
                shape
            }
            ExprKind::Number(_)
            | ExprKind::Text(_)
            | ExprKind::Boolean(_)
            | ExprKind::Error(_)
            | ExprKind::Missing => DefinitionShape::value(),
        }
    }

    fn classify_name_reference(
        &self,
        name: &AstName,
        context: &SheetMeta,
        visited: &mut BTreeSet<(Option<SheetId>, String)>,
        depth: usize,
    ) -> DefinitionShape {
        if let Some(qualifier) = name.qualifier.as_ref() {
            if let Some(workbook_name) = qualifier.workbook.as_ref() {
                let target = resolve_external_target(self.index.workbook, workbook_name);
                let mut shape = DefinitionShape::value();
                shape.is_reference = true;
                shape.targets.push(DefinedNameTarget::External {
                    target,
                    sheets: sheet_range_text(&qualifier.sheets),
                    name: name.text.clone(),
                });
                return shape;
            }
            match &qualifier.sheets {
                SheetRange::Single(sheet_name) => {
                    let Some(meta) = self.index.sheet_meta_by_name(sheet_name) else {
                        return DefinitionShape::opaque(
                            "reference.unresolved",
                            format!("sheet '{sheet_name}' does not exist"),
                        );
                    };
                    let sheet_scope = DefinedNameScope::Sheet(meta.id.clone());
                    match self.index.defined_name(&sheet_scope, &name.text) {
                        NameLookup::Found(defined) => {
                            return self.classify_defined_name_inner(defined, visited, depth);
                        }
                        NameLookup::Ambiguous => {
                            return DefinitionShape::opaque(
                                "name.ambiguous",
                                format!(
                                    "defined name '{}' is duplicated on sheet '{}'",
                                    name.text, meta.name
                                ),
                            );
                        }
                        NameLookup::Missing => {
                            return match self
                                .index
                                .defined_name(&DefinedNameScope::Workbook, &name.text)
                            {
                                NameLookup::Found(defined) => {
                                    self.classify_defined_name_inner(defined, visited, depth)
                                }
                                NameLookup::Ambiguous => DefinitionShape::opaque(
                                    "name.ambiguous",
                                    format!(
                                        "workbook-scoped defined name '{}' is duplicated",
                                        name.text
                                    ),
                                ),
                                NameLookup::Missing => DefinitionShape::opaque(
                                    "name.unknown",
                                    format!(
                                        "name '{}' is not defined on sheet '{}' or workbook scope",
                                        name.text, meta.name
                                    ),
                                ),
                            };
                        }
                    }
                }
                SheetRange::Range { first, last } => {
                    return DefinitionShape::opaque(
                        "name.unsupported_3d",
                        format!(
                            "3D-qualified defined name '{first}:{last}!{}' is not supported",
                            name.text
                        ),
                    );
                }
            }
        }
        let sheet_scope = DefinedNameScope::Sheet(context.id.clone());
        match self.index.defined_name(&sheet_scope, &name.text) {
            NameLookup::Found(defined) => {
                return self.classify_defined_name_inner(defined, visited, depth);
            }
            NameLookup::Ambiguous => {
                return DefinitionShape::opaque(
                    "name.ambiguous",
                    format!(
                        "defined name '{}' is duplicated on sheet '{}'",
                        name.text, context.name
                    ),
                );
            }
            NameLookup::Missing => {}
        }
        match self
            .index
            .defined_name(&DefinedNameScope::Workbook, &name.text)
        {
            NameLookup::Found(defined) => self.classify_defined_name_inner(defined, visited, depth),
            NameLookup::Ambiguous => DefinitionShape::opaque(
                "name.ambiguous",
                format!("workbook-scoped defined name '{}' is duplicated", name.text),
            ),
            NameLookup::Missing => DefinitionShape::opaque(
                "name.unknown",
                format!("name '{}' is not defined", name.text),
            ),
        }
    }

    fn bind_call(&mut self, callee: &Expr, args: &[Expr], span: Span) -> BoundExpr {
        if let ExprKind::Name(name) = &callee.kind
            && name.qualifier.is_none()
        {
            let raw_name = name.text.clone();
            if let Some(local) = self.lookup_local(&raw_name) {
                let args = args.iter().map(|arg| self.bind_expr(arg)).collect();
                return BoundExpr::new(
                    BoundExprKind::Call {
                        callee: None,
                        target: CallTarget::Local(LocalRef {
                            id: local.id,
                            name: raw_name,
                        }),
                        args,
                    },
                    span,
                );
            }
            let canonical = canonical_function_name(&raw_name);
            if canonical == "LET" {
                if args.len() >= 3 && args.len() % 2 == 1 {
                    return self.bind_let(args, span);
                }
                self.push_diag(
                    DIAG_LET_ARITY,
                    Severity::Error,
                    "LET requires name/value pairs followed by a calculation",
                    span,
                );
            } else if canonical == "LAMBDA" {
                if args.is_empty() {
                    self.push_diag(
                        DIAG_LAMBDA_ARITY,
                        Severity::Error,
                        "LAMBDA requires a calculation body",
                        span,
                    );
                } else {
                    return self.bind_lambda(args, span);
                }
            }
            let origin = resolve_function_symbol(
                &raw_name,
                &self.options.extra_functions,
                self.options.function_resolver.as_ref(),
            );
            if origin == FunctionOrigin::Unresolved {
                if self.name_is_defined(&raw_name) {
                    let bound_callee = self.bind_name_expr(name, callee.span);
                    let args = args.iter().map(|arg| self.bind_expr(arg)).collect();
                    return BoundExpr::new(
                        BoundExprKind::Call {
                            callee: Some(Box::new(bound_callee)),
                            target: CallTarget::Expression,
                            args,
                        },
                        span,
                    );
                }
                self.push_diag_with_note(
                    DIAG_FUNCTION_UNKNOWN,
                    Severity::Error,
                    format!("unknown function '{raw_name}'"),
                    callee.span,
                    "unknown functions remain unresolved and evaluate to #NAME?",
                );
            }
            let symbol = FunctionSymbol {
                canonical_name: canonical,
                raw_name,
                origin,
            };
            let args = args.iter().map(|arg| self.bind_expr(arg)).collect();
            return BoundExpr::new(
                BoundExprKind::Call {
                    callee: None,
                    target: CallTarget::Function(symbol),
                    args,
                },
                span,
            );
        }
        let bound_callee = self.bind_expr(callee);
        let args = args.iter().map(|arg| self.bind_expr(arg)).collect();
        BoundExpr::new(
            BoundExprKind::Call {
                callee: Some(Box::new(bound_callee)),
                target: CallTarget::Expression,
                args,
            },
            span,
        )
    }

    fn name_is_defined(&self, name_text: &str) -> bool {
        let sheet_scope = DefinedNameScope::Sheet(self.current.id.clone());
        if matches!(
            self.index.defined_name(&sheet_scope, name_text),
            NameLookup::Found(_) | NameLookup::Ambiguous
        ) {
            return true;
        }
        matches!(
            self.index
                .defined_name(&DefinedNameScope::Workbook, name_text),
            NameLookup::Found(_) | NameLookup::Ambiguous
        )
    }

    fn bind_let(&mut self, args: &[Expr], span: Span) -> BoundExpr {
        let start_locals = self.locals.len();
        let binding_count = (args.len() - 1) / 2;
        let mut bindings = Vec::with_capacity(binding_count);
        for binding_index in 0..binding_count {
            let name_expr = &args[binding_index * 2];
            let value_expr = &args[binding_index * 2 + 1];
            let value = self.bind_expr(value_expr);
            let (name_text, normalized) = match &name_expr.kind {
                ExprKind::Name(name) if name.qualifier.is_none() => {
                    (name.text.clone(), normalize_local_name(&name.text))
                }
                _ => {
                    self.push_diag(
                        DIAG_LET_BINDING,
                        Severity::Error,
                        "LET binding name must be an unqualified identifier",
                        name_expr.span,
                    );
                    (
                        format!("__invalid_let_binding_{binding_index}"),
                        format!("__invalid_let_binding_{binding_index}"),
                    )
                }
            };
            let id = self.alloc_local();
            bindings.push(LocalBinding {
                id,
                name: name_text.clone(),
                normalized_name: normalized.clone(),
                value: Box::new(value),
                span: name_expr.span.merge(value_expr.span),
            });
            self.locals.push(LocalInfo {
                id,
                name: name_text,
                normalized,
            });
        }
        let Some(body_expr) = args.last() else {
            self.locals.truncate(start_locals);
            return BoundExpr::new(BoundExprKind::Missing, span);
        };
        let body = self.bind_expr(body_expr);
        self.locals.truncate(start_locals);
        BoundExpr::new(
            BoundExprKind::Let {
                bindings,
                body: Box::new(body),
            },
            span,
        )
    }

    fn bind_lambda(&mut self, args: &[Expr], span: Span) -> BoundExpr {
        let start_locals = self.locals.len();
        let Some((body_expr, param_exprs)) = args.split_last() else {
            return BoundExpr::new(BoundExprKind::Missing, span);
        };
        let mut params = Vec::with_capacity(param_exprs.len());
        for param_expr in param_exprs {
            match &param_expr.kind {
                ExprKind::Name(name) if name.qualifier.is_none() => {
                    let name_text = name.text.clone();
                    let normalized = normalize_local_name(&name_text);
                    let id = self.alloc_local();
                    params.push(LambdaParam {
                        id,
                        name: name_text.clone(),
                        normalized_name: normalized.clone(),
                        span: param_expr.span,
                    });
                    self.locals.push(LocalInfo {
                        id,
                        name: name_text,
                        normalized,
                    });
                }
                _ => {
                    self.push_diag(
                        DIAG_LAMBDA_PARAM,
                        Severity::Error,
                        "LAMBDA parameter must be an unqualified identifier",
                        param_expr.span,
                    );
                }
            }
        }
        let body = self.bind_expr(body_expr);
        self.locals.truncate(start_locals);
        BoundExpr::new(
            BoundExprKind::Lambda {
                params,
                body: Box::new(body),
            },
            span,
        )
    }
}

pub(crate) fn spill_anchor(expr: &BoundExpr) -> Result<CellAddr, String> {
    match &expr.kind {
        BoundExprKind::Reference(reference) => match &reference.resolution {
            ReferenceResolution::Local(SheetTarget::Single { .. }) => match reference.bounds {
                RangeRef::Cells { start, end } if start.addr() == end.addr() => Ok(start.addr()),
                RangeRef::Cells { .. }
                | RangeRef::WholeColumns { .. }
                | RangeRef::WholeRows { .. } => {
                    Err("spill operator requires a single-cell anchor reference".to_owned())
                }
            },
            ReferenceResolution::Local(SheetTarget::ThreeD { .. }) => {
                Err("spill operator cannot target a 3D reference".to_owned())
            }
            ReferenceResolution::External { .. } => {
                Err("spill operator cannot target an external reference".to_owned())
            }
            ReferenceResolution::Unresolved(unresolved) => Err(format!(
                "spill anchor reference is unresolved: {}",
                unresolved.reason
            )),
        },
        BoundExprKind::StructuredReference(structured) => match structured.status {
            StructuredStatus::Resolved => match structured.bounds {
                Some(RangeRef::Cells { start, end }) if start.addr() == end.addr() => {
                    Ok(start.addr())
                }
                _ => Err("spill operator requires a single-cell anchor reference".to_owned()),
            },
            StructuredStatus::Unresolved { ref reason } => Err(format!(
                "spill anchor structured reference is unresolved: {reason}"
            )),
        },
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => {
                let targets = match definition {
                    DefinedNameDefinition::Reference { targets, .. }
                    | DefinedNameDefinition::Value { targets, .. } => targets,
                    DefinedNameDefinition::Opaque { code, message } => {
                        return Err(format!("spill anchor name is opaque ({code}: {message})"));
                    }
                };
                if targets.len() == 1
                    && let Some(DefinedNameTarget::Reference(reference)) = targets.first()
                {
                    return spill_anchor(&BoundExpr::new(
                        BoundExprKind::Reference(reference.clone()),
                        expr.span,
                    ));
                }
                Err("spill operator requires a single-cell anchor reference".to_owned())
            }
            NameResolution::External { .. } => {
                Err("spill operator cannot target an external name".to_owned())
            }
            NameResolution::Unresolved { reason, .. } => {
                Err(format!("spill anchor name is unresolved: {reason}"))
            }
        },
        _ => Err("spill operator requires a reference operand".to_owned()),
    }
}

fn definition_unresolved_reason(definition: &DefinedNameDefinition) -> Option<String> {
    let targets = match definition {
        DefinedNameDefinition::Reference { targets, .. }
        | DefinedNameDefinition::Value { targets, .. } => targets,
        DefinedNameDefinition::Opaque { .. } => return None,
    };
    for target in targets {
        match target {
            DefinedNameTarget::Reference(reference) => {
                if let ReferenceResolution::Unresolved(unresolved) = &reference.resolution {
                    return Some(unresolved.reason.clone());
                }
            }
            DefinedNameTarget::Structured(structured) => {
                if let StructuredStatus::Unresolved { reason } = &structured.status {
                    return Some(reason.clone());
                }
            }
            DefinedNameTarget::External { .. } => {}
        }
    }
    None
}

fn opaque_result(
    raw_formula: String,
    failure: BindFailure,
    diagnostics: Vec<Diagnostic>,
) -> BindResult {
    let mut diagnostics = diagnostics;
    diagnostics.sort();
    diagnostics.dedup();
    BindResult {
        raw_formula,
        status: BindStatus::Opaque,
        bound: None,
        diagnostics,
        failure: Some(failure),
    }
}

pub(crate) fn bind_formula_in_index(
    index: &ModelIndex<'_>,
    sheet_id: &SheetId,
    raw_formula: &str,
    options: &BindOptions,
) -> BindResult {
    bind_measured(index, sheet_id, raw_formula, options, None)
}

fn bind_measured(
    index: &ModelIndex<'_>,
    sheet_id: &SheetId,
    raw_formula: &str,
    options: &BindOptions,
    profile: Option<&mut crate::workbook_eval::Profiler<'_>>,
) -> BindResult {
    let Some(sheet_meta) = index.sheet_meta_by_id(sheet_id).cloned() else {
        let diagnostic = Diagnostic::error(
            DIAG_SHEET_MISSING,
            DiagnosticCategory::Formula,
            format!("sheet id {sheet_id} is not present in the workbook"),
            DiagnosticLocation::formula_span(
                None,
                options.anchor,
                0,
                span_end_u32(raw_formula.len()),
            ),
        );
        return opaque_result(
            raw_formula.to_owned(),
            BindFailure::SheetNotFound {
                sheet_id: sheet_id.as_str().to_owned(),
            },
            vec![diagnostic],
        );
    };
    if raw_formula.trim().is_empty() {
        let diagnostic = Diagnostic::error(
            DIAG_FORMULA_OPAQUE,
            DiagnosticCategory::Formula,
            "formula text is empty",
            DiagnosticLocation::formula_span(
                Some(sheet_meta.name.clone()),
                options.anchor,
                0,
                span_end_u32(raw_formula.len()),
            ),
        );
        return opaque_result(
            raw_formula.to_owned(),
            BindFailure::EmptyFormula,
            vec![diagnostic],
        );
    }
    let start = profile.as_ref().map_or(0., |p| (p.now)());
    let parsed = parse_formula_with_limits(raw_formula, &options.limits);
    if let Some(p) = profile {
        p.data.parse_ms += (p.now)() - start;
    }
    let formula = match parsed {
        Ok(formula) => formula,
        Err(error) => {
            let diagnostic = Diagnostic::error(
                DIAG_FORMULA_PARSE,
                DiagnosticCategory::Formula,
                format!("formula could not be parsed: {}", error.message),
                DiagnosticLocation::formula_span(
                    Some(sheet_meta.name.clone()),
                    options.anchor,
                    span_end_u32(error.span.start),
                    span_end_u32(error.span.end),
                ),
            )
            .with_note(error.code());
            return opaque_result(
                raw_formula.to_owned(),
                BindFailure::Parse {
                    kind: error.kind,
                    span: error.span,
                    message: error.message,
                },
                vec![diagnostic],
            );
        }
    };
    let mut binder = Binder::new(index, sheet_meta, options);
    let root = binder.bind_expr(formula.expr());
    let uses_implicit_intersection = binder.uses_implicit_intersection;
    let uses_spill = binder.uses_spill;
    let mut diagnostics = binder.diagnostics;
    diagnostics.sort();
    diagnostics.dedup();
    let bound = BoundFormula {
        raw: raw_formula.to_owned(),
        sheet_id: binder.current.id,
        sheet_name: binder.current.name,
        anchor: binder.anchor,
        context: options.formula_context,
        array_formula_range: options.array_formula_range,
        spill_range: options.spill_range,
        uses_implicit_intersection,
        uses_spill,
        root,
    };
    BindResult {
        raw_formula: raw_formula.to_owned(),
        status: BindStatus::Bound,
        bound: Some(bound),
        diagnostics,
        failure: None,
    }
}

/// Binds one formula using the formula's sheet context and options.
///
/// Never panics on arbitrary input; parse failures produce an opaque result
/// with span-carrying diagnostics while unknown names/references/functions stay
/// in the bound IR as diagnosable unresolved nodes.
#[must_use]
pub fn bind_formula(
    workbook: &Workbook,
    sheet_id: &SheetId,
    raw_formula: &str,
    options: &BindOptions,
) -> BindResult {
    let index = ModelIndex::new(workbook);
    bind_formula_in_index(&index, sheet_id, raw_formula, options)
}

/// Binds a pre-parsed AST (handy for tests and fuzzing hand-built ASTs).
///
/// The raw text is retained in the result; spans in diagnostics come from the
/// supplied AST nodes.
#[must_use]
pub fn bind_formula_ast(
    workbook: &Workbook,
    sheet_id: &SheetId,
    raw_formula: &str,
    root: &Expr,
    options: &BindOptions,
) -> BindResult {
    let index = ModelIndex::new(workbook);
    let Some(sheet_meta) = index.sheet_meta_by_id(sheet_id).cloned() else {
        let diagnostic = Diagnostic::error(
            DIAG_SHEET_MISSING,
            DiagnosticCategory::Formula,
            format!("sheet id {sheet_id} is not present in the workbook"),
            DiagnosticLocation::formula_span(
                None,
                options.anchor,
                0,
                span_end_u32(raw_formula.len()),
            ),
        );
        return opaque_result(
            raw_formula.to_owned(),
            BindFailure::SheetNotFound {
                sheet_id: sheet_id.as_str().to_owned(),
            },
            vec![diagnostic],
        );
    };
    let mut binder = Binder::new(&index, sheet_meta, options);
    let bound_root = binder.bind_expr(root);
    let uses_implicit_intersection = binder.uses_implicit_intersection;
    let uses_spill = binder.uses_spill;
    let mut diagnostics = binder.diagnostics;
    diagnostics.sort();
    diagnostics.dedup();
    let bound = BoundFormula {
        raw: raw_formula.to_owned(),
        sheet_id: binder.current.id,
        sheet_name: binder.current.name,
        anchor: binder.anchor,
        context: options.formula_context,
        array_formula_range: options.array_formula_range,
        spill_range: options.spill_range,
        uses_implicit_intersection,
        uses_spill,
        root: bound_root,
    };
    BindResult {
        raw_formula: raw_formula.to_owned(),
        status: BindStatus::Bound,
        bound: Some(bound),
        diagnostics,
        failure: None,
    }
}

// A missing master hint must not trigger a scan of the sheet for every member.
#[derive(Default)]
struct SharedMasters {
    addresses: Option<BTreeMap<u32, CellAddr>>,
    parsed: BTreeMap<CellAddr, Expr>,
}

impl SharedMasters {
    fn find(
        &mut self,
        sheet: &Sheet,
        index: u32,
        hint: Option<CellAddr>,
    ) -> Option<(CellAddr, String)> {
        let master = |addr| {
            let cell = sheet.data().get_compact(addr)?;
            let formula = cell.formula()?;
            (!formula.is_empty_text()
                && matches!(formula.kind(),FormulaKind::Shared{index:i,..} if i == index))
            .then(|| (addr, formula.raw_text().to_owned()))
        };
        if let Some(found) = hint.and_then(master) {
            return Some(found);
        }
        let addresses = self.addresses.get_or_insert_with(|| {
            let mut first = BTreeMap::new();
            for (addr, cell) in sheet.data().iter_compact() {
                if let Some(f) = cell.formula()
                    && !f.is_empty_text()
                    && let FormulaKind::Shared { index, .. } = f.kind()
                {
                    first.entry(index).or_insert(addr);
                }
            }
            first
        });
        addresses.get(&index).copied().and_then(master)
    }

    fn translate(
        &mut self,
        master: CellAddr,
        raw: &str,
        address: CellAddr,
        limits: &teburu_formula::Limits,
    ) -> Result<String, Vec<Diagnostic>> {
        let rows = i64::from(address.row()) - i64::from(master.row());
        let cols = i64::from(address.col()) - i64::from(master.col());
        if let std::collections::btree_map::Entry::Vacant(slot) = self.parsed.entry(master)
            && let Ok(parsed) = parse_formula_with_limits(raw, limits)
        {
            slot.insert(parsed.expr().clone());
        }
        if let Some(expr) = self.parsed.get(&master)
            && let Ok(shifted) = teburu_formula::translate_ast(expr, rows, cols)
        {
            return Ok(teburu_formula::print_expr(&shifted));
        }
        // Keep the original error spans and diagnostic codes for invalid input.
        Err(crate::translate::translate_formula_with_limits(raw, rows, cols, limits).diagnostics)
    }
}

/// Expands and binds a shared-formula member using explicit master text and
/// addresses.
///
/// The master formula is translated by the member-minus-master offset, then
/// bound with `options` updated to use the member cell anchor. Failure to
/// translate (out-of-bounds/parse error) returns an opaque result with
/// diagnostics instead of panicking.
#[must_use]
pub fn bind_shared_formula_member(
    workbook: &Workbook,
    sheet_id: &SheetId,
    member_addr: CellAddr,
    master_addr: CellAddr,
    master_raw: &str,
    options: &BindOptions,
) -> BindResult {
    let index = ModelIndex::new(workbook);
    let Some(sheet_meta) = index.sheet_meta_by_id(sheet_id).cloned() else {
        let diagnostic = Diagnostic::error(
            DIAG_SHEET_MISSING,
            DiagnosticCategory::Formula,
            format!("sheet id {sheet_id} is not present in the workbook"),
            DiagnosticLocation::formula_span(None, Some(member_addr), 0, 0),
        );
        return opaque_result(
            master_raw.to_owned(),
            BindFailure::SheetNotFound {
                sheet_id: sheet_id.as_str().to_owned(),
            },
            vec![diagnostic],
        );
    };
    if master_raw.trim().is_empty() {
        let diagnostic = Diagnostic::error(
            DIAG_SHARED_MASTER_MISSING,
            DiagnosticCategory::Formula,
            "shared formula master has no formula text",
            DiagnosticLocation::formula_span(
                Some(sheet_meta.name.clone()),
                Some(member_addr),
                0,
                0,
            ),
        );
        return opaque_result(
            String::new(),
            BindFailure::SharedFormulaMasterMissing { shared_index: None },
            vec![diagnostic],
        );
    }
    let row_delta = i64::from(member_addr.row()) - i64::from(master_addr.row());
    let col_delta = i64::from(member_addr.col()) - i64::from(master_addr.col());
    let translated = crate::translate::translate_formula_with_limits(
        master_raw,
        row_delta,
        col_delta,
        &options.limits,
    );
    let translated_diagnostics = translated.diagnostics.clone();
    if let Some(translated) = translated.translated {
        let mut member_options = options.clone();
        member_options.anchor = Some(member_addr);
        let mut result =
            bind_formula_in_index(&index, sheet_id, &translated.canonical, &member_options);
        if !translated_diagnostics.is_empty() {
            result.diagnostics.extend(translated_diagnostics);
            result.diagnostics.sort();
            result.diagnostics.dedup();
        }
        result
    } else {
        let mut diagnostics = translated.diagnostics;
        diagnostics.push(Diagnostic::error(
            DIAG_SHARED_TRANSLATION,
            DiagnosticCategory::Formula,
            "shared formula master could not be translated to the member cell",
            DiagnosticLocation::formula_span(
                Some(sheet_meta.name.clone()),
                Some(member_addr),
                0,
                span_end_u32(master_raw.len()),
            ),
        ));
        opaque_result(
            master_raw.to_owned(),
            BindFailure::SharedFormulaTranslation {
                message: "shared formula translation failed".to_owned(),
            },
            diagnostics,
        )
    }
}

/// Binds every formula cell in `workbook` in deterministic sheet tab order and
/// row-major cell order.
///
/// Shared-formula members with empty raw text are expanded from their master
/// formula using [`crate::translate::translate_formula_with_limits`]; missing
/// masters or translation failures become opaque results with diagnostics.
/// Data-table formulas are classified opaque.
#[must_use]
pub fn bind_workbook(workbook: &Workbook, options: &BindOptions) -> BoundWorkbook {
    bind_measured_workbook(workbook, options, None)
}

// Reuse the bound instructions of a neighbouring formula only when every
// changed byte belongs to a verified A1 row number. Equal widths preserve
// source spans. Sheet qualifiers, absolute flags and all other tokens must match.
fn instantiate(previous: &BoundCellFormula, raw: &str, address: CellAddr) -> Option<BindResult> {
    let old = &previous.raw_formula;
    if previous.formula_kind != FormulaKind::Normal
        || !previous.result.diagnostics.is_empty()
        || previous.result.bound.is_none()
        || old.len() != raw.len()
    {
        return None;
    }
    let mut result = previous.result.clone();
    let bound = result.bound.as_mut()?;
    if old != raw {
        let mut cursor = 0;
        patch_refs(&mut bound.root, old, raw, &mut cursor)?;
        if old.get(cursor..)? != raw.get(cursor..)? {
            return None;
        }
        raw.clone_into(&mut result.raw_formula);
        raw.clone_into(&mut bound.raw);
    }
    bound.anchor = Some(address);
    Some(result)
}

fn patch_refs(expr: &mut BoundExpr, old: &str, raw: &str, cursor: &mut usize) -> Option<()> {
    match &mut expr.kind {
        BoundExprKind::Reference(reference) => {
            let span = expr.span.start..expr.span.end;
            let source = old.get(span.clone())?;
            if source == raw.get(span.clone())? {
                return Some(());
            }
            let start = span.start + source.rfind('!').map_or(0, |i| i + 1);
            let before = old.get(start..span.end)?;
            let after = raw.get(start..span.end)?;
            if old.get(*cursor..start)? != raw.get(*cursor..start)?
                || !matches!(
                    reference.resolution,
                    ReferenceResolution::Local(SheetTarget::Single { .. })
                )
                || !matches!(reference.form, ReferenceForm::Cell | ReferenceForm::Range)
                || !before
                    .bytes()
                    .zip(after.bytes())
                    .all(|(a, b)| a == b || (a.is_ascii_digit() && b.is_ascii_digit()))
                || RangeRef::parse_a1(before).ok()? != reference.bounds
            {
                return None;
            }
            reference.bounds = RangeRef::parse_a1(after).ok()?;
            reference.form = form_for_bounds(reference.bounds, false, false);
            *cursor = span.end;
        }
        BoundExprKind::Binary { left, right, .. } => {
            patch_refs(left, old, raw, cursor)?;
            patch_refs(right, old, raw, cursor)?;
        }
        BoundExprKind::Unary { operand, .. } | BoundExprKind::Percent(operand) => {
            patch_refs(operand, old, raw, cursor)?;
        }
        BoundExprKind::Call {
            callee: None, args, ..
        } => {
            for arg in args {
                patch_refs(arg, old, raw, cursor)?;
            }
        }
        BoundExprKind::Number(_)
        | BoundExprKind::Boolean(_)
        | BoundExprKind::Text(_)
        | BoundExprKind::Missing => {}
        _ => return None,
    }
    Some(())
}

pub(crate) fn bind_measured_workbook(
    workbook: &Workbook,
    options: &BindOptions,
    mut profile: Option<&mut crate::workbook_eval::Profiler<'_>>,
) -> BoundWorkbook {
    let index = ModelIndex::new(workbook);
    let mut formulas: Vec<BoundCellFormula> = Vec::new();
    let mut all_diagnostics = Vec::new();
    let mut cell_options = options.clone();
    for sheet in workbook.sheets() {
        let sheet_id = sheet.id().clone();
        let sheet_name = sheet.name().as_str().to_owned();
        let mut masters = SharedMasters::default();
        let mut columns = BTreeMap::<u32, usize>::new();
        for (address, cell) in sheet.data().iter_compact() {
            let Some(formula) = cell.formula() else {
                continue;
            };
            let raw_formula = formula.raw_text().to_owned();
            let formula_kind = formula.kind();
            cell_options.anchor = Some(address);
            cell_options.formula_context = options.formula_context;
            cell_options.array_formula_range = options.array_formula_range;
            cell_options.spill_range = options.spill_range;
            let (effective_formula, result) = match formula_kind {
                FormulaKind::DataTable { .. } => {
                    let diagnostic = Diagnostic::error(
                        DIAG_DATA_TABLE_OPAQUE,
                        DiagnosticCategory::Formula,
                        "data-table formulas are unsupported by the formula binder",
                        DiagnosticLocation::formula_span(
                            Some(sheet_name.clone()),
                            Some(address),
                            0,
                            span_end_u32(raw_formula.len()),
                        ),
                    );
                    let result = opaque_result(
                        raw_formula.clone(),
                        BindFailure::DataTableUnsupported,
                        vec![diagnostic],
                    );
                    (raw_formula.clone(), result)
                }
                FormulaKind::Shared {
                    index: shared_index,
                    master,
                    ..
                } => {
                    if !formula.is_empty_text() {
                        let result =
                            bind_formula_in_index(&index, &sheet_id, &raw_formula, &cell_options);
                        (raw_formula.clone(), result)
                    } else if let Some((master_addr, master_raw)) =
                        masters.find(sheet, shared_index, master)
                    {
                        match masters.translate(master_addr, &master_raw, address, &options.limits)
                        {
                            Ok(canonical) => {
                                // Rebind canonical text for the member's own spans and row context.
                                let result = bind_formula_in_index(
                                    &index,
                                    &sheet_id,
                                    &canonical,
                                    &cell_options,
                                );
                                (canonical, result)
                            }
                            Err(mut diagnostics) => {
                                diagnostics.push(Diagnostic::error(
                                DIAG_SHARED_TRANSLATION,
                                DiagnosticCategory::Formula,
                                "shared formula master could not be translated to the member cell",
                                DiagnosticLocation::formula_span(
                                    Some(sheet_name.clone()),
                                    Some(address),
                                    0,
                                    span_end_u32(master_raw.len()),
                                ),
                            ));
                                let result = opaque_result(
                                    String::new(),
                                    BindFailure::SharedFormulaTranslation {
                                        message: "shared formula translation failed".to_owned(),
                                    },
                                    diagnostics,
                                );
                                (String::new(), result)
                            }
                        }
                    } else {
                        let diagnostic = Diagnostic::error(
                            DIAG_SHARED_MASTER_MISSING,
                            DiagnosticCategory::Formula,
                            format!(
                                "shared formula member has no master formula for shared index {shared_index}"
                            ),
                            DiagnosticLocation::formula_span(
                                Some(sheet_name.clone()),
                                Some(address),
                                0,
                                0,
                            ),
                        );
                        let result = opaque_result(
                            String::new(),
                            BindFailure::SharedFormulaMasterMissing {
                                shared_index: Some(shared_index),
                            },
                            vec![diagnostic],
                        );
                        (String::new(), result)
                    }
                }
                FormulaKind::Array { range } => {
                    cell_options.formula_context = FormulaContext::Legacy;
                    if let Some(range) = range {
                        cell_options.array_formula_range = Some(range);
                    }
                    let result =
                        bind_formula_in_index(&index, &sheet_id, &raw_formula, &cell_options);
                    (raw_formula.clone(), result)
                }
                FormulaKind::DynamicArray { range } => {
                    cell_options.formula_context = FormulaContext::DynamicArray;
                    if let Some(range) = range {
                        cell_options.spill_range = Some(range);
                    }
                    let result =
                        bind_formula_in_index(&index, &sheet_id, &raw_formula, &cell_options);
                    (raw_formula.clone(), result)
                }
                FormulaKind::Normal => {
                    // A table's current row and diagnostic locations depend on the anchor.
                    // Never reuse them, or skip a host resolver invocation.
                    let previous = columns.insert(address.col(), formulas.len());
                    let result = if options.function_resolver.is_none()
                        && index.table_by_folded.is_empty()
                        && !raw_formula.contains('[')
                        && let Some(prev) = previous
                            .and_then(|id| formulas.get(id))
                            .or_else(|| formulas.last().filter(|f| f.sheet_id == sheet_id))
                        && let Some(copy) = instantiate(prev, &raw_formula, address)
                    {
                        if let Some(p) = profile.as_mut() {
                            p.data.template_hits += 1;
                        }
                        copy
                    } else {
                        bind_measured(
                            &index,
                            &sheet_id,
                            &raw_formula,
                            &cell_options,
                            profile.as_deref_mut(),
                        )
                    };
                    (raw_formula.clone(), result)
                }
            };
            all_diagnostics.extend(result.diagnostics.iter().cloned());
            formulas.push(BoundCellFormula {
                sheet_id: sheet_id.clone(),
                sheet_name: sheet_name.clone(),
                address,
                formula_kind,
                raw_formula,
                effective_formula,
                result,
            });
        }
    }
    all_diagnostics.sort();
    all_diagnostics.dedup();
    BoundWorkbook {
        formulas,
        diagnostics: all_diagnostics,
    }
}

/// Binds every formula in a [`WorkbookDocument`]'s semantic workbook.
#[must_use]
pub fn bind_document(document: &WorkbookDocument, options: &BindOptions) -> BoundWorkbook {
    bind_workbook(document.workbook(), options)
}

#[cfg(test)]
mod tests {
    use super::{
        BindOptions, DIAG_NAME_AMBIGUOUS, ModelIndex, NameScopeKey, bind_formula_in_index,
    };
    use teburu_core::ids::{SheetId, WorkbookId};
    use teburu_core::sheet::{Sheet, SheetKind};
    use teburu_core::workbook::{DefinedName, DefinedNameScope, Workbook};

    #[test]
    fn duplicate_defined_name_in_one_scope_is_reported_as_ambiguous() {
        let workbook_id = WorkbookId::derive(&[b"duplicate-name-test"]);
        let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
        let mut workbook = Workbook::new(workbook_id);
        workbook
            .add_sheet(
                Sheet::from_name(sheet_id.clone(), "Sheet1", SheetKind::Worksheet)
                    .expect("sheet name"),
            )
            .expect("sheet added");
        workbook
            .add_defined_name(
                DefinedName::new("Rate", DefinedNameScope::Workbook, "=Sheet1!$A$1").expect("name"),
            )
            .expect("name added");
        let mut index = ModelIndex::new(&workbook);
        let key = (NameScopeKey::Workbook, "rate".to_owned());
        if let Some(entries) = index.names_by_scope.get_mut(&key)
            && let Some(&first) = entries.first()
        {
            entries.push(first);
        }
        let result = bind_formula_in_index(&index, &sheet_id, "=Rate", &BindOptions::default());
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == DIAG_NAME_AMBIGUOUS)
        );
        let bound = result.bound.expect("bound");
        match &bound.root.kind {
            crate::ir::BoundExprKind::Name(name) => match &name.resolution {
                crate::ir::NameResolution::Unresolved { reason, .. } => {
                    assert!(reason.contains("duplicated"));
                }
                other => panic!("expected unresolved name, found {other:?}"),
            },
            other => panic!("expected name expression, found {other:?}"),
        }
    }
}
