//! Resolved/bound intermediate representation (IR) for Excel formulas.
//!
//! The IR is owned and deterministic, keeps source [`Span`]s for diagnostics,
//! and contains no runtime values or function implementations. It separates
//! syntax concerns (`teburu-formula` AST) from workbook-resolved targets:
//!
//! - references carry validated [`RangeRef`] geometry and a resolved sheet,
//!   3D sheet span, external workbook target, or unresolved reason;
//! - structured references carry resolved table/column metadata, including
//!   calculated-column formulas and totals-row metadata;
//! - names carry their workbook/sheet scope and a classified definition
//!   (range reference, constant/value, or opaque);
//! - functions carry explicit [`FunctionSymbol`]s (unknown functions stay
//!   representable as [`FunctionOrigin::Unresolved`]);
//! - `LET`/`LAMBDA` scopes use numeric [`LocalId`]s, so local references are
//!   explicitly distinct from defined names;
//! - missing arguments, spill `#`, implicit intersection `@`, literals,
//!   arrays, and operators are preserved.
//!
//! Binding failures that make a formula unevaluable (parse errors, empty text,
//! data tables) are classified as opaque by the binder and never produce a
//! [`BoundFormula`]. Resolved-syntax formulas with unknown names/functions,
//! unresolved references, or unresolved structured targets remain bound with
//! diagnostics; the future evaluator maps those nodes to `#NAME?`/`#REF!`
//! errors and still knows their static structure.

use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::ids::SheetId;
use teburu_core::workbook::DefinedNameScope;
use teburu_formula::{BinaryOp, ErrorLiteral, Span, StructuredReference, UnaryOp};

use crate::functions::FunctionOrigin;

/// Evaluation context for a bound formula.
///
/// Dynamic-array context enables spilling and explicit `@` implicit
/// intersection; legacy context models pre-dynamic-array implicit intersection.
/// The binder records the context but does not perform implicit-intersection
/// evaluation itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum FormulaContext {
    /// Modern Excel dynamic-array semantics (default).
    #[default]
    DynamicArray,
    /// Legacy/pre-dynamic-array formula semantics.
    Legacy,
}

impl FormulaContext {
    /// Returns the stable lowercase identifier for this context.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DynamicArray => "dynamic_array",
            Self::Legacy => "legacy",
        }
    }
}

impl std::fmt::Display for FormulaContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Numeric identity of a `LET` binding or `LAMBDA` parameter within one formula.
pub type LocalId = u32;

/// External workbook/link target referenced by a formula.
///
/// External targets are recorded but never followed implicitly during binding.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExternalTarget {
    /// Whether the qualifier matched a declared workbook external link.
    pub declared: bool,
    /// Declared 1-based external link index, when matched.
    pub link_index: Option<u32>,
    /// Declared link target path, or the case-folded qualifier for undeclared
    /// workbooks.
    pub target: String,
    /// Cached sheet names from the declared external link.
    pub sheet_names: Vec<String>,
}

impl ExternalTarget {
    /// Returns whether this target matched a declared workbook external link.
    #[must_use]
    pub const fn is_declared(&self) -> bool {
        self.declared
    }

    /// Returns a deterministic display label for diagnostics and dependencies.
    #[must_use]
    pub fn display_label(&self) -> String {
        if self.declared
            && let Some(index) = self.link_index
        {
            return format!("[{index}]{target}", target = self.target);
        }
        format!("[{}]", self.target)
    }
}

/// Resolved local workbook sheet scope for a reference.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SheetTarget {
    /// A single resolved worksheet/workbook sheet.
    Single {
        /// Stable sheet identifier.
        sheet_id: SheetId,
        /// Canonical sheet name.
        sheet_name: String,
    },
    /// A resolved inclusive 3D sheet span in workbook tab order.
    ThreeD {
        /// Stable identifier of the first sheet in the span.
        start_sheet_id: SheetId,
        /// Canonical name of the first sheet.
        start_sheet_name: String,
        /// Stable identifier of the last sheet in the span.
        end_sheet_id: SheetId,
        /// Canonical name of the last sheet.
        end_sheet_name: String,
        /// All sheet identifiers in the inclusive tab-order span.
        sheet_ids: Vec<SheetId>,
        /// All canonical sheet names in the inclusive tab-order span.
        sheet_names: Vec<String>,
    },
}

impl SheetTarget {
    /// Returns whether this target spans more than one sheet (3D form).
    #[must_use]
    pub const fn is_three_d(&self) -> bool {
        matches!(self, Self::ThreeD { .. })
    }

    /// Returns the resolved sheet identifiers covered by this target.
    #[must_use]
    pub fn sheet_ids(&self) -> Vec<SheetId> {
        match self {
            Self::Single { sheet_id, .. } => vec![sheet_id.clone()],
            Self::ThreeD { sheet_ids, .. } => sheet_ids.clone(),
        }
    }
}

/// High-level syntactic form of a bound reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferenceForm {
    /// Single cell.
    Cell,
    /// Multi-cell rectangle.
    Range,
    /// Whole-column reference or range.
    WholeColumns,
    /// Whole-row reference or range.
    WholeRows,
    /// 3D sheet-span reference.
    ThreeD,
    /// External workbook reference.
    External,
}

impl ReferenceForm {
    /// Returns the stable lowercase identifier for this form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cell => "cell",
            Self::Range => "range",
            Self::WholeColumns => "whole_columns",
            Self::WholeRows => "whole_rows",
            Self::ThreeD => "three_d",
            Self::External => "external",
        }
    }
}

impl std::fmt::Display for ReferenceForm {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Description of an unresolved reference target.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnresolvedReference {
    /// Human-readable reason the target could not be resolved.
    pub reason: String,
    /// Single sheet qualifier as written (case-folded when missing), if any.
    pub sheet: Option<String>,
    /// First sheet of a 3D qualifier as written, if any.
    pub start_sheet: Option<String>,
    /// Last sheet of a 3D qualifier as written, if any.
    pub end_sheet: Option<String>,
}

/// Resolution of a reference target against the workbook model.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferenceResolution {
    /// A local workbook sheet or 3D sheet span resolved to canonical sheets.
    Local(SheetTarget),
    /// An external workbook reference (statically identified, never followed).
    External {
        /// Typed external workbook target.
        target: ExternalTarget,
        /// Sheet qualifier text (`Sheet1` or `Sheet1:Sheet3`).
        sheets: String,
    },
    /// The target could not be resolved.
    Unresolved(UnresolvedReference),
}

/// A bound cell/range/whole-column/whole-row/3D/external reference.
///
/// `bounds` retains the `$` absolute flags from the formula source so shared
/// formula translation can respect them; target identity ignores those flags.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BoundReference {
    /// Syntactic form of the reference.
    pub form: ReferenceForm,
    /// Validated range geometry including `$` flags.
    pub bounds: RangeRef,
    /// Resolved sheet/3D/external target or unresolved reason.
    pub resolution: ReferenceResolution,
}

impl BoundReference {
    /// Returns whether the target resolved to a local workbook region.
    #[must_use]
    pub const fn is_resolved(&self) -> bool {
        matches!(self.resolution, ReferenceResolution::Local(_))
    }

    /// Returns whether the target is an external workbook reference.
    #[must_use]
    pub const fn is_external(&self) -> bool {
        matches!(self.resolution, ReferenceResolution::External { .. })
    }

    /// Returns whether the target is unresolved.
    #[must_use]
    pub const fn is_unresolved(&self) -> bool {
        matches!(self.resolution, ReferenceResolution::Unresolved(_))
    }

    /// Returns the underlying `$`-flag-bearing range geometry.
    #[must_use]
    pub const fn range(&self) -> RangeRef {
        self.bounds
    }
}

/// Resolved metadata for one table column covered by a structured reference.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BoundTableColumn {
    /// Model table-column id.
    pub id: u32,
    /// Canonical column name.
    pub name: String,
    /// Zero-based column position within the table.
    pub index: usize,
    /// Absolute worksheet column coordinate of this column.
    pub col: u32,
    /// Whether the column carries a calculated-column formula.
    pub has_calculated_formula: bool,
    /// Raw calculated-column formula text, when present.
    pub calculated_column_formula: Option<String>,
    /// Totals-row aggregation function metadata, when present.
    pub totals_row_function: Option<String>,
    /// Totals-row label metadata, when present.
    pub totals_row_label: Option<String>,
}

/// Resolution status of a structured reference.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StructuredStatus {
    /// Table, columns, special items, and anchor resolved to bounds.
    Resolved,
    /// The structured reference could not be resolved.
    Unresolved {
        /// Human-readable reason the structured reference failed to resolve.
        reason: String,
    },
}

/// A bound structured/table reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundStructuredReference {
    /// Parsed structured-reference syntax (table qualifier and specifier).
    pub reference: StructuredReference,
    /// Resolution status.
    pub status: StructuredStatus,
    /// Model table id when the table was found.
    pub table_id: Option<u32>,
    /// Canonical table name when the table was found.
    pub table_name: Option<String>,
    /// Owning sheet id when the table was found.
    pub sheet_id: Option<SheetId>,
    /// Owning sheet name when the table was found.
    pub sheet_name: Option<String>,
    /// Resolved rectangular bounds (without `$` flags) when resolved.
    pub bounds: Option<RangeRef>,
    /// Formula anchor row for this-row references.
    pub anchor_row: Option<u32>,
    /// Whether the specifier uses a this-row (`@`/`#This Row`) item.
    pub uses_this_row: bool,
    /// Metadata for the table columns covered by the reference.
    pub columns: Vec<BoundTableColumn>,
}

impl BoundStructuredReference {
    /// Returns whether the structured reference resolved.
    #[must_use]
    pub const fn is_resolved(&self) -> bool {
        matches!(self.status, StructuredStatus::Resolved)
    }
}

/// Target of a defined name's `refers_to` expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefinedNameTarget {
    /// A direct cell/range/whole-column/row/3D/external reference target.
    Reference(BoundReference),
    /// A structured/table reference target.
    Structured(BoundStructuredReference),
    /// An external workbook reference target.
    External {
        /// Typed external workbook target.
        target: ExternalTarget,
        /// Sheet qualifier text (`Sheet1` or `Sheet1:Sheet3`).
        sheets: String,
        /// Defined name text on the external workbook.
        name: String,
    },
}

/// Classified definition of a defined name's `refers_to` text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefinedNameDefinition {
    /// The name refers to one or more reference targets (possibly with dynamic
    /// reference functions such as `INDIRECT`/`OFFSET`).
    Reference {
        /// Direct resolved/unresolved reference targets in source order.
        targets: Vec<DefinedNameTarget>,
        /// Sorted dynamic reference function names used by the definition.
        dynamic_functions: Vec<String>,
    },
    /// The name evaluates to a constant or value-producing formula.
    Value {
        /// Reference targets used by the value formula (empty for constants).
        targets: Vec<DefinedNameTarget>,
        /// Sorted dynamic reference function names used by the definition.
        dynamic_functions: Vec<String>,
    },
    /// The `refers_to` text could not be parsed or resolved into a definition.
    Opaque {
        /// Stable machine-readable error code.
        code: String,
        /// Human-readable error message.
        message: String,
    },
}

/// Resolution of a defined-name or qualified-name expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameResolution {
    /// A workbook- or sheet-scoped defined name resolved in the model.
    Defined {
        /// Canonical defined name text from the model.
        name: String,
        /// Workbook or sheet scope.
        scope: DefinedNameScope,
        /// Canonical scoped sheet name for sheet-scoped names.
        scope_sheet_name: Option<String>,
        /// Whether the defined name is hidden.
        hidden: bool,
        /// Whether the defined name is a built-in name (for example `_xlnm.*`).
        builtin: bool,
        /// Raw `refers_to` text preserved verbatim.
        refers_to: String,
        /// Classified definition (reference vs value vs opaque).
        definition: DefinedNameDefinition,
    },
    /// A qualified reference to an external workbook name/target.
    External {
        /// Typed external workbook target.
        target: ExternalTarget,
        /// Sheet qualifier text.
        sheets: String,
        /// Name text as written.
        name: String,
    },
    /// The name could not be resolved.
    Unresolved {
        /// Name text as written.
        name: String,
        /// Sheet/scope qualifier that was searched, if any.
        sheet: Option<String>,
        /// Human-readable reason resolution failed.
        reason: String,
    },
}

/// A bound name expression (defined name or external/unresolved name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundName {
    /// Name text as written in the formula (prefixes preserved).
    pub raw: String,
    /// Resolution/scope result.
    pub resolution: NameResolution,
}

/// Reference to a `LET` local or `LAMBDA` parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRef {
    /// Numeric local identity within the bound formula.
    pub id: LocalId,
    /// Local/parameter name as written (prefixes preserved where present).
    pub name: String,
}

/// One sequential `LET` binding.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalBinding {
    /// Numeric local identity visible to later bindings and the body.
    pub id: LocalId,
    /// Local name as written in the binding position.
    pub name: String,
    /// Normalized case-folded local name with `_xlpm.` stripped.
    pub normalized_name: String,
    /// Bound value expression.
    pub value: Box<BoundExpr>,
    /// Source span of the binding name/value pair.
    pub span: Span,
}

/// One `LAMBDA` parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LambdaParam {
    /// Numeric local identity visible in the lambda body.
    pub id: LocalId,
    /// Parameter name as written.
    pub name: String,
    /// Normalized case-folded parameter name with `_xlpm.` stripped.
    pub normalized_name: String,
    /// Source span of the parameter.
    pub span: Span,
}

/// Explicit function symbol attached to a call node.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FunctionSymbol {
    /// Canonical prefix-stripped base name (aliases resolved where metadata
    /// provides them), uppercased.
    pub canonical_name: String,
    /// Raw callee spelling preserved for diagnostics/round-trip reporting.
    pub raw_name: String,
    /// Origin/capability classification.
    pub origin: FunctionOrigin,
}

/// Call target of a bound call expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallTarget {
    /// A worksheet/host/custom/VBA function symbol.
    Function(FunctionSymbol),
    /// A callable local value bound by `LET` or `LAMBDA`.
    Local(LocalRef),
    /// A callable expression, such as `LAMBDA(x,x+1)(2)`.
    Expression,
}

/// Bound array constant.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundArray {
    /// Rows of bound array elements.
    pub rows: Vec<Vec<BoundExpr>>,
}

/// A bound expression node with its source span.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundExpr {
    /// Bound expression payload.
    pub kind: BoundExprKind,
    /// Byte span in the source formula text.
    pub span: Span,
}

impl BoundExpr {
    /// Creates a bound expression node.
    #[must_use]
    pub fn new(kind: BoundExprKind, span: Span) -> Self {
        Self { kind, span }
    }

    /// Returns the source span of this node.
    #[must_use]
    pub const fn span(&self) -> Span {
        self.span
    }
}

/// Payload of a [`BoundExpr`].
#[derive(Debug, Clone, PartialEq)]
pub enum BoundExprKind {
    /// Finite numeric literal.
    Number(f64),
    /// Text literal (escapes decoded).
    Text(String),
    /// Boolean literal.
    Boolean(bool),
    /// Error literal written directly in the formula.
    Error(ErrorLiteral),
    /// Resolved/unresolved cell, range, whole-column/row, 3D, or external ref.
    Reference(BoundReference),
    /// Defined/external/unresolved name reference.
    Name(BoundName),
    /// Bound structured/table reference.
    StructuredReference(BoundStructuredReference),
    /// Reference to a `LET` local or `LAMBDA` parameter.
    LocalRef(LocalRef),
    /// Unary prefix `+`/`-`.
    Unary {
        /// Unary operator.
        op: UnaryOp,
        /// Operand expression.
        operand: Box<BoundExpr>,
    },
    /// Binary operator application.
    Binary {
        /// Binary operator.
        op: BinaryOp,
        /// Left operand.
        left: Box<BoundExpr>,
        /// Right operand.
        right: Box<BoundExpr>,
    },
    /// Postfix percent operator.
    Percent(Box<BoundExpr>),
    /// Function or callable-expression invocation.
    Call {
        /// Callee expression when the call target is an expression, otherwise
        /// `None` (function/local targets are stored in `target`).
        callee: Option<Box<BoundExpr>>,
        /// Explicit function symbol, local callable, or expression call.
        target: CallTarget,
        /// Bound argument expressions in source order (missing args preserved).
        args: Vec<BoundExpr>,
    },
    /// Array constant.
    Array(BoundArray),
    /// Omitted/missing argument placeholder.
    Missing,
    /// Postfix spill reference `#` with anchor validation metadata.
    Spill {
        /// Operand expression.
        operand: Box<BoundExpr>,
        /// Resolved single-cell anchor when the operand is a valid local cell
        /// reference.
        anchor: Option<CellAddr>,
        /// Whether the operand is a valid single-cell spill anchor.
        valid: bool,
        /// Reason validation failed, when `valid` is false.
        reason: Option<String>,
    },
    /// Prefix implicit intersection `@` marker.
    ImplicitIntersection(Box<BoundExpr>),
    /// `LET` special form with sequenced local bindings and body.
    Let {
        /// Sequential bindings (each value sees only earlier bindings).
        bindings: Vec<LocalBinding>,
        /// Body expression evaluated with all bindings in scope.
        body: Box<BoundExpr>,
    },
    /// `LAMBDA` special form with parameter locals and body.
    Lambda {
        /// Parameter locals in source order.
        params: Vec<LambdaParam>,
        /// Lambda body expression.
        body: Box<BoundExpr>,
    },
}

/// A fully bound formula with preserved raw text and binding context.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundFormula {
    /// Raw formula text exactly as supplied to the binder.
    pub raw: String,
    /// Sheet context used for unqualified references and resolution.
    pub sheet_id: SheetId,
    /// Canonical name of the sheet context.
    pub sheet_name: String,
    /// Formula cell anchor, when known (required for this-row structured refs).
    pub anchor: Option<CellAddr>,
    /// Dynamic-array vs legacy binding context.
    pub context: FormulaContext,
    /// Committed/array-formula anchor range, when known.
    pub array_formula_range: Option<RangeRef>,
    /// Dynamic-array spill range, when known.
    pub spill_range: Option<RangeRef>,
    /// Whether the formula contains an explicit `@` implicit-intersection node.
    pub uses_implicit_intersection: bool,
    /// Whether the formula contains a spill `#` node.
    pub uses_spill: bool,
    /// Bound root expression.
    pub root: BoundExpr,
}

impl BoundFormula {
    /// Extracts deterministic dependencies in [`crate::deps::DependencyMode::All`]
    /// mode.
    #[must_use]
    pub fn dependencies(&self) -> crate::deps::DependencySet {
        crate::deps::extract_dependencies(self)
    }

    /// Extracts deterministic dependencies in the requested mode.
    #[must_use]
    pub fn dependencies_with_mode(
        &self,
        mode: crate::deps::DependencyMode,
    ) -> crate::deps::DependencySet {
        crate::deps::extract_dependencies_with_mode(self, mode)
    }
}
