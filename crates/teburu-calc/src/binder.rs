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

mod calls;
mod names;
mod ranges;
mod references;
mod shared;
mod structured;
mod workbook;

pub(crate) use calls::spill_anchor;
use ranges::{simple_range_from_ast, simple_reference_from_ast};
pub use shared::bind_shared_formula_member;
use structured::resolve_structured_reference;
pub(crate) use workbook::bind_measured_workbook;
pub use workbook::{bind_document, bind_workbook};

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

struct TableGeometry<'a> {
    table: &'a Table,
    top: u32,
    bottom: u32,
    left: u32,
    right: u32,
    header_rows: u32,
    totals_rows: u32,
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

#[cfg(test)]
mod tests;
