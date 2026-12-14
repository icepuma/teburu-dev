//! Relative/absolute A1 reference translation for shared formulas and moved
//! formulas.
//!
//! Translation shifts relative coordinates by `(row_delta, col_delta)` while
//! preserving `$` absolute flags and qualifiers:
//!
//! - cell refs, ranges (their endpoints independently), whole-column and
//!   whole-row refs are shifted respecting each endpoint's `$` flag;
//! - 3D and external references shift their contained A1 coordinates while
//!   preserving sheet/workbook qualifiers;
//! - defined names, sheet-qualified names, function names, and structured
//!   table references are unchanged (Excel table structured references refer
//!   by table/column identity and re-evaluate relative to the current row, not
//!   by textual A1 offset);
//! - text/literals/operators/spans are preserved;
//! - coordinates that leave Excel's grid (`1..=1_048_576` rows,
//!   `1..=16_384` columns) are reported as typed errors/diagnostics and are
//!   never clamped.
//!
//! [`translate_formula`] translates formula text through parse → translate AST
//! → canonical print. [`expand_shared_formula`] applies the same operation to
//! expand a shared-formula master at a member cell position. Bound-IR
//! translation ([`translate_bound_formula`]) shifts resolved reference
//! geometry while preserving resolution metadata and spans.

use teburu_core::address::{
    CellAddr, CellRef as CoreCellRef, ColumnRef as CoreColumnRef, MAX_COLS, MAX_ROWS, RangeRef,
    RowRef as CoreRowRef,
};
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation};
use teburu_formula::{ArrayConstant, Expr, ExprKind, Span, print_expr};

use crate::binder::{DIAG_FORMULA_PARSE, spill_anchor};
use crate::ir::{BoundArray, BoundExpr, BoundExprKind, BoundFormula, BoundReference, LocalBinding};

/// Stable diagnostic code for a reference translation failure.
pub const DIAG_TRANSLATE_ERROR: &str = "TB-CALC-TRANSLATE-ERROR";

/// Category of a reference translation failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TranslationErrorKind {
    /// A shifted row fell outside `1..=1_048_576`.
    RowOutOfBounds {
        /// Computed row value (may be zero or larger than Excel's maximum).
        row: i64,
    },
    /// A shifted column fell outside `1..=16_384`.
    ColumnOutOfBounds {
        /// Computed column value (may be zero or larger than Excel's maximum).
        col: i64,
    },
    /// Adding a delta overflowed 64-bit coordinate arithmetic.
    DeltaOverflow,
}

impl TranslationErrorKind {
    /// Returns a stable machine-readable category code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::RowOutOfBounds { .. } => "translation.row_out_of_bounds",
            Self::ColumnOutOfBounds { .. } => "translation.column_out_of_bounds",
            Self::DeltaOverflow => "translation.delta_overflow",
        }
    }
}

/// Typed reference translation error carrying the offending source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationError {
    /// Error category and computed coordinate when applicable.
    pub kind: TranslationErrorKind,
    /// Source span of the reference node that failed translation.
    pub span: Span,
    /// Human-readable explanation.
    pub message: String,
}

impl TranslationError {
    fn new(kind: TranslationErrorKind, span: Span, message: impl Into<String>) -> Self {
        Self {
            kind,
            span,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for TranslationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} at {}: {}",
            self.kind.code(),
            self.span,
            self.message
        )
    }
}

impl std::error::Error for TranslationError {}

/// Status of a formula/BoundFormula translation request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TranslateStatus {
    /// Translation succeeded.
    Translated,
    /// Parse or reference translation failed.
    Failed,
}

/// A successfully translated formula.
#[derive(Debug, Clone, PartialEq)]
pub struct TranslatedFormula {
    /// Translated AST (original source spans preserved).
    pub expr: Expr,
    /// Canonical formula text without a leading `=`.
    pub canonical: String,
    /// Canonical formula text with a leading `=`.
    pub with_equals: String,
}

/// Result of translating formula text.
#[derive(Debug, Clone, PartialEq)]
pub struct TranslateResult {
    /// Translation status.
    pub status: TranslateStatus,
    /// Translated AST/text when successful.
    pub translated: Option<TranslatedFormula>,
    /// Deterministic sorted/deduplicated diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

impl TranslateResult {
    /// Returns whether translation succeeded.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.status == TranslateStatus::Translated
    }
}

/// Result of translating a bound formula.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundTranslateResult {
    /// Translation status.
    pub status: TranslateStatus,
    /// Translated bound formula when successful.
    pub translated: Option<BoundFormula>,
    /// Deterministic sorted/deduplicated diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

fn shift_coordinate(
    original: u32,
    absolute: bool,
    delta: i64,
    max: u32,
    span: Span,
    is_row: bool,
) -> Result<u32, TranslationError> {
    let value = i64::from(original);
    if absolute {
        if value < 1 || value > i64::from(max) {
            let kind = if is_row {
                TranslationErrorKind::RowOutOfBounds { row: value }
            } else {
                TranslationErrorKind::ColumnOutOfBounds { col: value }
            };
            return Err(TranslationError::new(
                kind,
                span,
                format!(
                    "{} {value} is outside worksheet bounds 1..={max}",
                    if is_row { "row" } else { "column" }
                ),
            ));
        }
        return Ok(original);
    }
    let Some(shifted) = value.checked_add(delta) else {
        return Err(TranslationError::new(
            TranslationErrorKind::DeltaOverflow,
            span,
            "reference translation delta overflowed 64-bit arithmetic",
        ));
    };
    if shifted < 1 || shifted > i64::from(max) {
        let kind = if is_row {
            TranslationErrorKind::RowOutOfBounds { row: shifted }
        } else {
            TranslationErrorKind::ColumnOutOfBounds { col: shifted }
        };
        return Err(TranslationError::new(
            kind,
            span,
            format!(
                "{} {shifted} is outside worksheet bounds 1..={max}",
                if is_row { "row" } else { "column" }
            ),
        ));
    }
    u32::try_from(shifted).map_err(|_| {
        TranslationError::new(
            TranslationErrorKind::DeltaOverflow,
            span,
            "translated coordinate does not fit in u32",
        )
    })
}

fn shift_ast_expr(expr: &Expr, row_delta: i64, col_delta: i64) -> Result<Expr, TranslationError> {
    let span = expr.span;
    let kind = match &expr.kind {
        ExprKind::Number(value) => ExprKind::Number(*value),
        ExprKind::Text(value) => ExprKind::Text(value.clone()),
        ExprKind::Boolean(value) => ExprKind::Boolean(*value),
        ExprKind::Error(literal) => ExprKind::Error(*literal),
        ExprKind::CellRef(cell) => {
            let col = shift_coordinate(cell.col, cell.col_abs, col_delta, MAX_COLS, span, false)?;
            let row = shift_coordinate(cell.row, cell.row_abs, row_delta, MAX_ROWS, span, true)?;
            ExprKind::CellRef(teburu_formula::CellRef {
                qualifier: cell.qualifier.clone(),
                col,
                row,
                col_abs: cell.col_abs,
                row_abs: cell.row_abs,
            })
        }
        ExprKind::ColumnRef(column) => {
            let col = shift_coordinate(column.col, column.abs, col_delta, MAX_COLS, span, false)?;
            ExprKind::ColumnRef(teburu_formula::ColumnRef {
                qualifier: column.qualifier.clone(),
                col,
                abs: column.abs,
            })
        }
        ExprKind::RowRef(row) => {
            let row_value = shift_coordinate(row.row, row.abs, row_delta, MAX_ROWS, span, true)?;
            ExprKind::RowRef(teburu_formula::RowRef {
                qualifier: row.qualifier.clone(),
                row: row_value,
                abs: row.abs,
            })
        }
        ExprKind::Name(_) => expr.kind.clone(),
        ExprKind::StructuredRef(_) => expr.kind.clone(),
        ExprKind::Unary { op, operand } => ExprKind::Unary {
            op: *op,
            operand: Box::new(shift_ast_expr(operand, row_delta, col_delta)?),
        },
        ExprKind::Binary { op, left, right } => ExprKind::Binary {
            op: *op,
            left: Box::new(shift_ast_expr(left, row_delta, col_delta)?),
            right: Box::new(shift_ast_expr(right, row_delta, col_delta)?),
        },
        ExprKind::Percent(operand) => {
            ExprKind::Percent(Box::new(shift_ast_expr(operand, row_delta, col_delta)?))
        }
        ExprKind::Call { callee, args } => {
            let callee = shift_ast_expr(callee, row_delta, col_delta)?;
            let mut shifted_args = Vec::with_capacity(args.len());
            for arg in args {
                shifted_args.push(shift_ast_expr(arg, row_delta, col_delta)?);
            }
            ExprKind::Call {
                callee: Box::new(callee),
                args: shifted_args,
            }
        }
        ExprKind::Array(array) => {
            let mut rows = Vec::with_capacity(array.rows.len());
            for row in &array.rows {
                let mut shifted_row = Vec::with_capacity(row.len());
                for item in row {
                    shifted_row.push(shift_ast_expr(item, row_delta, col_delta)?);
                }
                rows.push(shifted_row);
            }
            ExprKind::Array(ArrayConstant { rows })
        }
        ExprKind::Missing => ExprKind::Missing,
        ExprKind::Spill(operand) => {
            ExprKind::Spill(Box::new(shift_ast_expr(operand, row_delta, col_delta)?))
        }
        ExprKind::ImplicitIntersection(operand) => {
            ExprKind::ImplicitIntersection(Box::new(shift_ast_expr(operand, row_delta, col_delta)?))
        }
    };
    Ok(Expr::new(kind, span))
}

/// Translates an AST by `(row_delta, col_delta)` respecting `$` absolute flags.
///
/// Returns the first [`TranslationError`] on out-of-bounds/overflow; never
/// panics on arbitrary ASTs.
pub fn translate_ast(
    expr: &Expr,
    row_delta: i64,
    col_delta: i64,
) -> Result<Expr, TranslationError> {
    shift_ast_expr(expr, row_delta, col_delta)
}

fn diagnostic_for_translation_error(error: &TranslationError) -> Diagnostic {
    let start = u32::try_from(error.span.start).unwrap_or(u32::MAX);
    let end = u32::try_from(error.span.end).unwrap_or(u32::MAX);
    Diagnostic::error(
        DIAG_TRANSLATE_ERROR,
        DiagnosticCategory::Formula,
        format!("reference translation failed: {}", error.message),
        DiagnosticLocation::formula_span(None, None, start, end),
    )
    .with_note(error.kind.code())
}

/// Translates formula text using default parser limits.
///
/// Returns a [`TranslateResult`] carrying either the translated AST/canonical
/// text or deterministic diagnostics for parse and out-of-bounds failures.
#[must_use]
pub fn translate_formula(raw: &str, row_delta: i64, col_delta: i64) -> TranslateResult {
    translate_formula_with_limits(
        raw,
        row_delta,
        col_delta,
        &teburu_formula::Limits::default(),
    )
}

/// Translates formula text using explicit parser limits.
#[must_use]
pub fn translate_formula_with_limits(
    raw: &str,
    row_delta: i64,
    col_delta: i64,
    limits: &teburu_formula::Limits,
) -> TranslateResult {
    let formula = match teburu_formula::parse_formula_with_limits(raw, limits) {
        Ok(formula) => formula,
        Err(error) => {
            let start = u32::try_from(error.span.start).unwrap_or(u32::MAX);
            let end = u32::try_from(error.span.end).unwrap_or(u32::MAX);
            let diagnostic = Diagnostic::error(
                DIAG_FORMULA_PARSE,
                DiagnosticCategory::Formula,
                format!("formula could not be parsed: {}", error.message),
                DiagnosticLocation::formula_span(None, None, start, end),
            )
            .with_note(error.code());
            return TranslateResult {
                status: TranslateStatus::Failed,
                translated: None,
                diagnostics: vec![diagnostic],
            };
        }
    };
    match shift_ast_expr(formula.expr(), row_delta, col_delta) {
        Ok(expr) => {
            let canonical = print_expr(&expr);
            let with_equals = format!("={canonical}");
            TranslateResult {
                status: TranslateStatus::Translated,
                translated: Some(TranslatedFormula {
                    expr,
                    canonical,
                    with_equals,
                }),
                diagnostics: Vec::new(),
            }
        }
        Err(error) => TranslateResult {
            status: TranslateStatus::Failed,
            translated: None,
            diagnostics: vec![diagnostic_for_translation_error(&error)],
        },
    }
}

/// Expands a shared-formula master expression at a member cell position.
///
/// The offset is `member - master` in rows/columns. Parse/translation failures
/// are returned cleanly in the [`TranslateResult`] diagnostics.
#[must_use]
pub fn expand_shared_formula(
    master_raw: &str,
    master: CellAddr,
    member: CellAddr,
) -> TranslateResult {
    let row_delta = i64::from(member.row()) - i64::from(master.row());
    let col_delta = i64::from(member.col()) - i64::from(master.col());
    translate_formula(master_raw, row_delta, col_delta)
}

fn shift_range_ref(
    range: RangeRef,
    row_delta: i64,
    col_delta: i64,
    span: Span,
) -> Result<RangeRef, TranslationError> {
    match range {
        RangeRef::Cells { start, end } => {
            let mut start_new = shift_core_cell(start, row_delta, col_delta, span)?;
            let mut end_new = shift_core_cell(end, row_delta, col_delta, span)?;
            if start_new.addr() > end_new.addr() {
                std::mem::swap(&mut start_new, &mut end_new);
            }
            Ok(RangeRef::Cells {
                start: start_new,
                end: end_new,
            })
        }
        RangeRef::WholeColumns { start, end } => {
            let mut start_new = shift_core_column(start, col_delta, span)?;
            let mut end_new = shift_core_column(end, col_delta, span)?;
            if start_new.col() > end_new.col() {
                std::mem::swap(&mut start_new, &mut end_new);
            }
            Ok(RangeRef::WholeColumns {
                start: start_new,
                end: end_new,
            })
        }
        RangeRef::WholeRows { start, end } => {
            let mut start_new = shift_core_row(start, row_delta, span)?;
            let mut end_new = shift_core_row(end, row_delta, span)?;
            if start_new.row() > end_new.row() {
                std::mem::swap(&mut start_new, &mut end_new);
            }
            Ok(RangeRef::WholeRows {
                start: start_new,
                end: end_new,
            })
        }
    }
}

fn shift_core_cell(
    cell: CoreCellRef,
    row_delta: i64,
    col_delta: i64,
    span: Span,
) -> Result<CoreCellRef, TranslationError> {
    let addr = cell.addr();
    let col = shift_coordinate(
        addr.col(),
        cell.col_absolute(),
        col_delta,
        MAX_COLS,
        span,
        false,
    )?;
    let row = shift_coordinate(
        addr.row(),
        cell.row_absolute(),
        row_delta,
        MAX_ROWS,
        span,
        true,
    )?;
    let shifted = CellAddr::new(row, col).map_err(|_| {
        TranslationError::new(
            TranslationErrorKind::DeltaOverflow,
            span,
            "translated cell coordinate is outside worksheet bounds",
        )
    })?;
    Ok(CoreCellRef::with_absolute(
        shifted,
        cell.col_absolute(),
        cell.row_absolute(),
    ))
}

fn shift_core_column(
    column: CoreColumnRef,
    col_delta: i64,
    span: Span,
) -> Result<CoreColumnRef, TranslationError> {
    let col = shift_coordinate(
        column.col(),
        column.absolute(),
        col_delta,
        MAX_COLS,
        span,
        false,
    )?;
    CoreColumnRef::with_absolute(col, column.absolute()).map_err(|_| {
        TranslationError::new(
            TranslationErrorKind::ColumnOutOfBounds {
                col: i64::from(col),
            },
            span,
            "translated column is outside worksheet bounds",
        )
    })
}

fn shift_core_row(
    row: CoreRowRef,
    row_delta: i64,
    span: Span,
) -> Result<CoreRowRef, TranslationError> {
    let shifted = shift_coordinate(row.row(), row.absolute(), row_delta, MAX_ROWS, span, true)?;
    CoreRowRef::with_absolute(shifted, row.absolute()).map_err(|_| {
        TranslationError::new(
            TranslationErrorKind::RowOutOfBounds {
                row: i64::from(shifted),
            },
            span,
            "translated row is outside worksheet bounds",
        )
    })
}

fn shift_bound_reference(
    reference: &BoundReference,
    row_delta: i64,
    col_delta: i64,
    span: Span,
) -> Result<BoundReference, TranslationError> {
    let bounds = shift_range_ref(reference.bounds, row_delta, col_delta, span)?;
    Ok(BoundReference {
        form: reference.form,
        bounds,
        resolution: reference.resolution.clone(),
    })
}

fn shift_bound_expr(
    expr: &BoundExpr,
    row_delta: i64,
    col_delta: i64,
) -> Result<BoundExpr, TranslationError> {
    let span = expr.span;
    let kind = match &expr.kind {
        BoundExprKind::Number(value) => BoundExprKind::Number(*value),
        BoundExprKind::Text(value) => BoundExprKind::Text(value.clone()),
        BoundExprKind::Boolean(value) => BoundExprKind::Boolean(*value),
        BoundExprKind::Error(error) => BoundExprKind::Error(*error),
        BoundExprKind::Reference(reference) => BoundExprKind::Reference(shift_bound_reference(
            reference, row_delta, col_delta, span,
        )?),
        BoundExprKind::Name(name) => BoundExprKind::Name(name.clone()),
        BoundExprKind::StructuredReference(structured) => {
            BoundExprKind::StructuredReference(structured.clone())
        }
        BoundExprKind::LocalRef(local) => BoundExprKind::LocalRef(local.clone()),
        BoundExprKind::Unary { op, operand } => BoundExprKind::Unary {
            op: *op,
            operand: Box::new(shift_bound_expr(operand, row_delta, col_delta)?),
        },
        BoundExprKind::Binary { op, left, right } => BoundExprKind::Binary {
            op: *op,
            left: Box::new(shift_bound_expr(left, row_delta, col_delta)?),
            right: Box::new(shift_bound_expr(right, row_delta, col_delta)?),
        },
        BoundExprKind::Percent(operand) => {
            BoundExprKind::Percent(Box::new(shift_bound_expr(operand, row_delta, col_delta)?))
        }
        BoundExprKind::Call {
            callee,
            target,
            args,
        } => {
            let callee = match callee {
                Some(callee) => Some(Box::new(shift_bound_expr(callee, row_delta, col_delta)?)),
                None => None,
            };
            let mut shifted_args = Vec::with_capacity(args.len());
            for arg in args {
                shifted_args.push(shift_bound_expr(arg, row_delta, col_delta)?);
            }
            BoundExprKind::Call {
                callee,
                target: target.clone(),
                args: shifted_args,
            }
        }
        BoundExprKind::Array(array) => {
            let mut rows = Vec::with_capacity(array.rows.len());
            for row in &array.rows {
                let mut shifted_row = Vec::with_capacity(row.len());
                for item in row {
                    shifted_row.push(shift_bound_expr(item, row_delta, col_delta)?);
                }
                rows.push(shifted_row);
            }
            BoundExprKind::Array(BoundArray { rows })
        }
        BoundExprKind::Missing => BoundExprKind::Missing,
        BoundExprKind::Spill {
            operand,
            anchor: _,
            valid,
            reason,
        } => {
            let shifted_operand = shift_bound_expr(operand, row_delta, col_delta)?;
            match spill_anchor(&shifted_operand) {
                Ok(shifted_anchor) => BoundExprKind::Spill {
                    operand: Box::new(shifted_operand),
                    anchor: Some(shifted_anchor),
                    valid: true,
                    reason: None,
                },
                Err(_) if !*valid => BoundExprKind::Spill {
                    operand: Box::new(shifted_operand),
                    anchor: None,
                    valid: false,
                    reason: reason
                        .clone()
                        .or_else(|| Some("invalid spill operand".to_owned())),
                },
                Err(reason) => BoundExprKind::Spill {
                    operand: Box::new(shifted_operand),
                    anchor: None,
                    valid: false,
                    reason: Some(reason),
                },
            }
        }
        BoundExprKind::ImplicitIntersection(operand) => BoundExprKind::ImplicitIntersection(
            Box::new(shift_bound_expr(operand, row_delta, col_delta)?),
        ),
        BoundExprKind::Let { bindings, body } => {
            let mut shifted_bindings = Vec::with_capacity(bindings.len());
            for binding in bindings {
                shifted_bindings.push(LocalBinding {
                    id: binding.id,
                    name: binding.name.clone(),
                    normalized_name: binding.normalized_name.clone(),
                    value: Box::new(shift_bound_expr(&binding.value, row_delta, col_delta)?),
                    span: binding.span,
                });
            }
            BoundExprKind::Let {
                bindings: shifted_bindings,
                body: Box::new(shift_bound_expr(body, row_delta, col_delta)?),
            }
        }
        BoundExprKind::Lambda { params, body } => BoundExprKind::Lambda {
            params: params.clone(),
            body: Box::new(shift_bound_expr(body, row_delta, col_delta)?),
        },
    };
    Ok(BoundExpr::new(kind, span))
}

/// Translates a bound expression by `(row_delta, col_delta)`.
///
/// Reference geometry is shifted respecting stored `$` flags; names, locals,
/// and structured references are unchanged; spill anchors are recomputed from
/// the shifted operand.
pub fn translate_bound_expr(
    expr: &BoundExpr,
    row_delta: i64,
    col_delta: i64,
) -> Result<BoundExpr, TranslationError> {
    shift_bound_expr(expr, row_delta, col_delta)
}

/// Translates a bound formula's reference geometry by `(row_delta, col_delta)`.
///
/// The formula's raw text, anchor, and context metadata are preserved as-is;
/// only the bound root expression is shifted. Use [`translate_formula`] when
/// updated formula text is required.
#[must_use]
pub fn translate_bound_formula(
    bound: &BoundFormula,
    row_delta: i64,
    col_delta: i64,
) -> BoundTranslateResult {
    match shift_bound_expr(&bound.root, row_delta, col_delta) {
        Ok(root) => {
            let mut translated = bound.clone();
            translated.root = root;
            BoundTranslateResult {
                status: TranslateStatus::Translated,
                translated: Some(translated),
                diagnostics: Vec::new(),
            }
        }
        Err(error) => {
            let start = u32::try_from(error.span.start).unwrap_or(u32::MAX);
            let end = u32::try_from(error.span.end).unwrap_or(u32::MAX);
            let diagnostic = Diagnostic::error(
                DIAG_TRANSLATE_ERROR,
                DiagnosticCategory::Formula,
                format!("reference translation failed: {}", error.message),
                DiagnosticLocation::formula_span(
                    Some(bound.sheet_name.clone()),
                    bound.anchor,
                    start,
                    end,
                ),
            )
            .with_note(error.kind.code());
            BoundTranslateResult {
                status: TranslateStatus::Failed,
                translated: None,
                diagnostics: vec![diagnostic],
            }
        }
    }
}
