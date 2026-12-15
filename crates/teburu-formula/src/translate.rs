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
//!   `1..=16_384` columns) are reported as typed errors and are never clamped.
//!
//! This module is the single implementation of A1 AST translation; the
//! calculation binder shares it for shared-formula expansion and formula
//! normalization in the OOXML emitter consumes the same primitives.

use crate::ast::{
    ArrayConstant, CellRef, ColumnRef, Expr, ExprKind, Formula, MAX_COLUMN, MAX_ROW, RowRef,
};
use crate::error::ParseError;
use crate::limits::Limits;
use crate::parser::parse_formula_with_limits;
use crate::printer::print_expr;
use crate::span::Span;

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
    /// Creates a translation error with category, source span, and message.
    #[must_use]
    pub fn new(kind: TranslationErrorKind, span: Span, message: impl Into<String>) -> Self {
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

/// Error returned when translating formula text fails at parse or shift time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslateFormulaError {
    /// The formula text could not be parsed.
    Parse(ParseError),
    /// A reference could not be shifted within worksheet bounds.
    Translate(TranslationError),
}

impl TranslateFormulaError {
    /// Returns the parse error, if this was a parse failure.
    #[must_use]
    pub const fn parse_error(&self) -> Option<&ParseError> {
        match self {
            Self::Parse(error) => Some(error),
            Self::Translate(_) => None,
        }
    }

    /// Returns the translation error, if this was a shift failure.
    #[must_use]
    pub const fn translation_error(&self) -> Option<&TranslationError> {
        match self {
            Self::Parse(_) => None,
            Self::Translate(error) => Some(error),
        }
    }

    /// Returns the stable machine-readable error category.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Parse(error) => error.code(),
            Self::Translate(error) => error.kind.code(),
        }
    }
}

impl std::fmt::Display for TranslateFormulaError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(error) => error.fmt(formatter),
            Self::Translate(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for TranslateFormulaError {}

impl From<ParseError> for TranslateFormulaError {
    fn from(error: ParseError) -> Self {
        Self::Parse(error)
    }
}

impl From<TranslationError> for TranslateFormulaError {
    fn from(error: TranslationError) -> Self {
        Self::Translate(error)
    }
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

/// Shifts one coordinate according to its absolute flag.
///
/// Shared by A1 AST translation and bound-reference translation so both paths
/// enforce identical bounds/overflow rules.
pub fn shift_coordinate(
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
            let col = shift_coordinate(cell.col, cell.col_abs, col_delta, MAX_COLUMN, span, false)?;
            let row = shift_coordinate(cell.row, cell.row_abs, row_delta, MAX_ROW, span, true)?;
            ExprKind::CellRef(CellRef {
                qualifier: cell.qualifier.clone(),
                col,
                row,
                col_abs: cell.col_abs,
                row_abs: cell.row_abs,
            })
        }
        ExprKind::ColumnRef(column) => {
            let col = shift_coordinate(column.col, column.abs, col_delta, MAX_COLUMN, span, false)?;
            ExprKind::ColumnRef(ColumnRef {
                qualifier: column.qualifier.clone(),
                col,
                abs: column.abs,
            })
        }
        ExprKind::RowRef(row) => {
            let row_value = shift_coordinate(row.row, row.abs, row_delta, MAX_ROW, span, true)?;
            ExprKind::RowRef(RowRef {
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

/// Translates formula text using default parser limits.
///
/// Returns the translated AST plus canonical text (without and with leading
/// `=`), or a typed parse/translation error.
pub fn translate_formula(
    raw: &str,
    row_delta: i64,
    col_delta: i64,
) -> Result<TranslatedFormula, TranslateFormulaError> {
    translate_formula_with_limits(raw, row_delta, col_delta, &Limits::default())
}

/// Translates formula text using explicit parser limits.
///
/// Returns the translated AST plus canonical text (without and with leading
/// `=`), or a typed parse/translation error.
pub fn translate_formula_with_limits(
    raw: &str,
    row_delta: i64,
    col_delta: i64,
    limits: &Limits,
) -> Result<TranslatedFormula, TranslateFormulaError> {
    let formula = parse_formula_with_limits(raw, limits)?;
    let expr = shift_ast_expr(formula.expr(), row_delta, col_delta)?;
    let canonical = print_expr(&expr);
    let with_equals = format!("={canonical}");
    Ok(TranslatedFormula {
        expr,
        canonical,
        with_equals,
    })
}

/// Expands a shared-formula master expression at a member cell position.
///
/// Coordinates are 1-based rows/columns. The offset is `member - master`.
pub fn expand_shared_formula(
    master_raw: &str,
    master_row: u32,
    master_col: u32,
    member_row: u32,
    member_col: u32,
) -> Result<TranslatedFormula, TranslateFormulaError> {
    expand_shared_formula_with_limits(
        master_raw,
        master_row,
        master_col,
        member_row,
        member_col,
        &Limits::default(),
    )
}

/// Expands a shared-formula master expression at a member cell position with
/// explicit parser limits.
pub fn expand_shared_formula_with_limits(
    master_raw: &str,
    master_row: u32,
    master_col: u32,
    member_row: u32,
    member_col: u32,
    limits: &Limits,
) -> Result<TranslatedFormula, TranslateFormulaError> {
    let row_delta = i64::from(member_row) - i64::from(master_row);
    let col_delta = i64::from(member_col) - i64::from(master_col);
    translate_formula_with_limits(master_raw, row_delta, col_delta, limits)
}

/// Returns the canonical formula text for `raw` after parsing, without a
/// leading `=`.
///
/// Leading `=` is accepted; canonical output applies shared metadata prefixes
/// (`_xlfn.`/`_xlws.`), minimal parentheses, and canonical escaping.
pub fn canonical_formula_text(raw: &str) -> Result<String, ParseError> {
    canonical_formula_text_with_limits(raw, &Limits::default())
}

/// Returns canonical formula text with explicit parser limits.
pub fn canonical_formula_text_with_limits(
    raw: &str,
    limits: &Limits,
) -> Result<String, ParseError> {
    let formula: Formula = parse_formula_with_limits(raw, limits)?;
    Ok(formula.to_string())
}
