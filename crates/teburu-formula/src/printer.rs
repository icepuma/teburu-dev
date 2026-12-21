//! Canonical Excel formula printer.
//!
//! The printer emits invariant English formula syntax without a leading `=`.
//! It inserts the minimal parentheses required to preserve the AST given
//! Excel's precedence and left-associativity rules, applies canonical number,
//! string, error, sheet-quoting, and structured-reference escaping, and uses
//! shared function metadata for `_xlfn`/`_xlws`/`_xlpm` handling.

use crate::ast::{
    BinaryOp, CellRef, ColumnRef, Expr, ExprKind, Formula, Name, ReferenceQualifier, RowRef,
    SheetRange,
};
use crate::lexer::{TokenKind, lex};
use crate::metadata::function_display_name;
use crate::span::Span;
use crate::structured::write_structured_reference;

const PREC_COMPARISON: u8 = 10;
const PREC_CONCAT: u8 = 20;
const PREC_ADD: u8 = 30;
const PREC_MUL: u8 = 40;
const PREC_POW: u8 = 50;
const PREC_PERCENT: u8 = 60;
const PREC_UNARY: u8 = 70;
const PREC_UNION: u8 = 80;
const PREC_INTERSECT: u8 = 90;
const PREC_IMPLICIT: u8 = 95;
const PREC_RANGE: u8 = 100;
const PREC_SPILL: u8 = 110;
const PREC_ATOM: u8 = 120;

/// Prints a parsed formula in canonical form without a leading `=`.
#[must_use]
pub fn print_formula(formula: &Formula) -> String {
    print_expr(formula.expr())
}

/// Prints an expression in canonical Excel formula syntax.
#[must_use]
pub fn print_expr(expr: &Expr) -> String {
    let mut out = String::new();
    write_expr(expr, &mut out);
    out
}

/// Writes an expression's canonical spelling into `out`.
pub fn write_expr(expr: &Expr, out: &mut String) {
    match &expr.kind {
        ExprKind::Number(value) => out.push_str(&format_number(*value)),
        ExprKind::Text(value) => write_string(value, out),
        ExprKind::Boolean(value) => out.push_str(if *value { "TRUE" } else { "FALSE" }),
        ExprKind::Error(literal) => out.push_str(literal.as_str()),
        ExprKind::CellRef(cell) => write_cell_ref(cell, out),
        ExprKind::ColumnRef(column) => write_column_ref(column, out),
        ExprKind::RowRef(row) => write_row_ref(row, out),
        ExprKind::Name(name) => write_name(name, out),
        ExprKind::StructuredRef(reference) => write_structured_reference(reference, out),
        ExprKind::Unary { op, operand } => {
            out.push_str(op.as_str());
            write_operand(operand, PREC_UNARY, false, out);
        }
        ExprKind::Binary { .. } | ExprKind::Percent(_) => write_chain(expr, out),
        ExprKind::Call { callee, args } => {
            if let ExprKind::Name(name) = &callee.kind {
                if name.qualifier.is_none() {
                    out.push_str(&function_display_name(&name.text));
                } else {
                    write_expr(callee, out);
                }
            } else {
                write_expr(callee, out);
            }
            out.push('(');
            for (index, arg) in args.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                if !matches!(arg.kind, ExprKind::Missing) {
                    write_expr(arg, out);
                }
            }
            out.push(')');
        }
        ExprKind::Array(array) => {
            out.push('{');
            for (row_index, row) in array.rows.iter().enumerate() {
                if row_index > 0 {
                    out.push(';');
                }
                for (column_index, element) in row.iter().enumerate() {
                    if column_index > 0 {
                        out.push(',');
                    }
                    write_expr(element, out);
                }
            }
            out.push('}');
        }
        ExprKind::Missing => {}
        ExprKind::Spill(operand) => {
            write_operand(operand, PREC_SPILL, false, out);
            out.push('#');
        }
        ExprKind::ImplicitIntersection(operand) => {
            out.push('@');
            write_operand(operand, PREC_IMPLICIT, false, out);
        }
    }
}

fn expr_precedence(expr: &Expr) -> u8 {
    match &expr.kind {
        ExprKind::Binary { op, .. } => match op {
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Gt
            | BinaryOp::Le
            | BinaryOp::Ge => PREC_COMPARISON,
            BinaryOp::Concat => PREC_CONCAT,
            BinaryOp::Add | BinaryOp::Sub => PREC_ADD,
            BinaryOp::Mul | BinaryOp::Div => PREC_MUL,
            BinaryOp::Pow => PREC_POW,
            BinaryOp::Union => PREC_UNION,
            BinaryOp::Intersect => PREC_INTERSECT,
            BinaryOp::Range => PREC_RANGE,
        },
        ExprKind::Percent(_) => PREC_PERCENT,
        ExprKind::Unary { .. } => PREC_UNARY,
        ExprKind::ImplicitIntersection(_) => PREC_IMPLICIT,
        ExprKind::Spill(_) => PREC_SPILL,
        _ => PREC_ATOM,
    }
}

fn is_self_parenthesized(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Binary {
            op: BinaryOp::Union,
            ..
        }
    )
}

fn write_operand(expr: &Expr, min_precedence: u8, paren_if_equal: bool, out: &mut String) {
    if is_self_parenthesized(expr) {
        write_expr(expr, out);
        return;
    }
    let precedence = expr_precedence(expr);
    let needs_parentheses =
        precedence < min_precedence || (paren_if_equal && precedence == min_precedence);
    if needs_parentheses {
        out.push('(');
        write_expr(expr, out);
        out.push(')');
    } else {
        write_expr(expr, out);
    }
}

// Long operator chains nest on the left: follow that side in a loop.
fn write_chain(expr: &Expr, out: &mut String) {
    // Each entry is an operator node and whether it needs parentheses.
    let mut chain = Vec::new();
    let mut current = expr;
    let mut min_precedence = 0;
    loop {
        let parentheses =
            !is_self_parenthesized(current) && expr_precedence(current) < min_precedence;
        let operand = match &current.kind {
            ExprKind::Binary { left, .. } => left,
            ExprKind::Percent(operand) => operand,
            _ => {
                write_operand(current, min_precedence, false, out);
                break;
            }
        };
        if parentheses {
            out.push('(');
        }
        // The operands of a union are printed as they are.
        min_precedence = if is_self_parenthesized(current) {
            out.push('(');
            0
        } else {
            expr_precedence(current)
        };
        chain.push((current, parentheses));
        current = operand;
    }
    for (node, parentheses) in chain.into_iter().rev() {
        match &node.kind {
            ExprKind::Binary {
                op: BinaryOp::Union,
                right,
                ..
            } => {
                out.push(',');
                write_expr(right, out);
                out.push(')');
            }
            ExprKind::Binary { op, right, .. } => {
                out.push_str(op.as_str());
                write_operand(right, expr_precedence(node), true, out);
            }
            _ => out.push('%'),
        }
        if parentheses {
            out.push(')');
        }
    }
}

/// Formats a finite numeric literal in canonical round-tripping decimal form.
///
/// Non-finite values cannot be produced by the parser; if a caller constructs
/// one manually it is rendered as `#NUM!` to keep output tokenizable.
#[must_use]
pub fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "#NUM!".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let decimal = value.to_string();
    if decimal.len() <= 24 && !decimal.contains(['e', 'E']) {
        decimal
    } else {
        format!("{value:e}")
    }
}

fn write_string(value: &str, out: &mut String) {
    out.push('"');
    for ch in value.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
}

fn write_cell_ref(cell: &CellRef, out: &mut String) {
    if let Some(qualifier) = &cell.qualifier {
        write_qualifier(qualifier, out);
    }
    if cell.col_abs {
        out.push('$');
    }
    out.push_str(&column_letters(cell.col));
    if cell.row_abs {
        out.push('$');
    }
    out.push_str(&cell.row.to_string());
}

fn write_column_ref(column: &ColumnRef, out: &mut String) {
    if let Some(qualifier) = &column.qualifier {
        write_qualifier(qualifier, out);
    }
    if column.abs {
        out.push('$');
    }
    out.push_str(&column_letters(column.col));
}

fn write_row_ref(row: &RowRef, out: &mut String) {
    if let Some(qualifier) = &row.qualifier {
        write_qualifier(qualifier, out);
    }
    if row.abs {
        out.push('$');
    }
    out.push_str(&row.row.to_string());
}

fn write_name(name: &Name, out: &mut String) {
    if let Some(qualifier) = &name.qualifier {
        write_qualifier(qualifier, out);
    }
    out.push_str(&name.text);
}

fn column_letters(mut col: u32) -> String {
    let mut reversed = Vec::new();
    while col > 0 {
        col -= 1;
        let digit = u8::try_from(col % 26).unwrap_or(0) + b'A';
        reversed.push(digit);
        col /= 26;
    }
    if reversed.is_empty() {
        return String::from("A");
    }
    reversed.reverse();
    String::from_utf8(reversed).unwrap_or_else(|_| String::from("A"))
}

fn write_qualifier(qualifier: &ReferenceQualifier, out: &mut String) {
    let sheets_need_quote = match &qualifier.sheets {
        SheetRange::Single(sheet) => sheet_needs_quoting(sheet),
        SheetRange::Range { first, last } => {
            sheet_needs_quoting(first) || sheet_needs_quoting(last)
        }
    };
    let workbook_needs_quote = qualifier
        .workbook
        .as_deref()
        .is_some_and(workbook_needs_quoting);
    let quoted = sheets_need_quote || workbook_needs_quote;
    if quoted {
        out.push('\'');
        if let Some(workbook) = &qualifier.workbook {
            out.push('[');
            for ch in workbook.chars() {
                if ch == '\'' {
                    out.push('\'');
                }
                out.push(ch);
            }
            out.push(']');
        }
        match &qualifier.sheets {
            SheetRange::Single(sheet) => write_quoted_sheet_text(sheet, out),
            SheetRange::Range { first, last } => {
                write_quoted_sheet_text(first, out);
                out.push(':');
                write_quoted_sheet_text(last, out);
            }
        }
        out.push('\'');
    } else {
        if let Some(workbook) = &qualifier.workbook {
            out.push('[');
            out.push_str(workbook);
            out.push(']');
        }
        match &qualifier.sheets {
            SheetRange::Single(sheet) => out.push_str(sheet),
            SheetRange::Range { first, last } => {
                out.push_str(first);
                out.push(':');
                out.push_str(last);
            }
        }
    }
    out.push('!');
}

fn write_quoted_sheet_text(text: &str, out: &mut String) {
    for ch in text.chars() {
        if ch == '\'' {
            out.push('\'');
        }
        out.push(ch);
    }
}

fn sheet_needs_quoting(name: &str) -> bool {
    if name.is_empty() {
        return true;
    }
    match lex(name) {
        Ok(tokens) => {
            !(tokens.len() == 1
                && tokens[0].span == Span::new(0, name.len())
                && !tokens[0].leading_whitespace
                && matches!(&tokens[0].kind, TokenKind::Identifier(identifier) if identifier == name))
        }
        Err(_) => true,
    }
}

fn workbook_needs_quoting(name: &str) -> bool {
    if name.is_empty() {
        return true;
    }
    name.chars()
        .any(|ch| !(ch.is_alphanumeric() || matches!(ch, '.' | '_' | '-')))
}
