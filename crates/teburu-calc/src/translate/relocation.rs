//! Structural edits move the referenced cells, independent of the copy flags.
use teburu_core::{CellAddr, RangeRef};
use teburu_formula::{
    BinaryOp, CellRef, Expr, ExprKind, ParseError, ParseErrorKind, ReferenceQualifier, SheetRange,
    Span, parse_formula, print_expr,
};

/// Redirect A1 references to a moved rectangle. The formula sheet names are
/// the original and final locations of the formula itself. Return true if
/// the formula changed. Preserve absolute flags, literals and external links.
///
/// # Errors
/// Returns an error without changing the text if parsing fails or the move
/// cannot be represented by a single reference.
pub fn rewrite_moved_references(
    text: &mut String,
    formula_sheets: (&str, &str),
    source: (&str, RangeRef),
    destination: (&str, CellAddr),
) -> Result<bool, ParseError> {
    let mut expr = parse_formula(text)?.into_expr();
    let mut edit = Relocation {
        formula_sheets,
        source,
        destination,
        changed: false,
    };
    edit.visit(&mut expr)?;
    if edit.changed {
        let prefix = if text.trim_start().starts_with('=') {
            "="
        } else {
            ""
        };
        let updated = format!("{prefix}{}", print_expr(&expr));
        parse_formula(&updated)?;
        *text = updated;
    }
    Ok(edit.changed)
}

struct Relocation<'a> {
    formula_sheets: (&'a str, &'a str),
    source: (&'a str, RangeRef),
    destination: (&'a str, CellAddr),
    changed: bool,
}

fn unsupported(span: Span) -> ParseError {
    ParseError::new(
        ParseErrorKind::InvalidReference,
        "Cannot preserve reference during move",
        span,
    )
}

impl Relocation<'_> {
    fn visit(&mut self, expr: &mut Expr) -> Result<(), ParseError> {
        use ExprKind::*;
        match &mut expr.kind {
            CellRef(cell) => self.redirect(cell, None, expr.span)?,
            Binary {
                op: BinaryOp::Range,
                left,
                right,
            } => match (&mut left.kind, &mut right.kind) {
                (CellRef(a), CellRef(b)) => self.redirect(a, Some(b), expr.span)?,
                (ColumnRef(_), ColumnRef(_)) | (RowRef(_), RowRef(_))
                    if self.formula_sheets.0 == self.formula_sheets.1 => {}
                _ => return Err(unsupported(expr.span)),
            },
            Binary { left, right, .. } => {
                self.visit(left)?;
                self.visit(right)?;
            }
            Unary { operand, .. }
            | Percent(operand)
            | ImplicitIntersection(operand)
            | Spill(operand) => self.visit(operand)?,
            Call { callee, args } => {
                self.visit(callee)?;
                for arg in args {
                    self.visit(arg)?;
                }
            }
            Array(array) => {
                for item in array.rows.iter_mut().flatten() {
                    self.visit(item)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn redirect(
        &mut self,
        first: &mut CellRef,
        last: Option<&mut CellRef>,
        span: Span,
    ) -> Result<(), ParseError> {
        let (sheet, area) = self.source;
        let (target, start) = self.destination;
        let (before, after) = self.formula_sheets;
        // A single qualifier applies to both ends of Sheet!A1:B2.
        if last
            .as_ref()
            .is_some_and(|end| end.qualifier.is_some() && end.qualifier != first.qualifier)
        {
            return Err(unsupported(span));
        }
        let addr =
            |cell: &CellRef| CellAddr::new(cell.row, cell.col).map_err(|_| unsupported(span));
        let a = addr(first)?;
        let b = last.as_deref().map(addr).transpose()?.unwrap_or(a);
        let inside = area.contains(a) && area.contains(b);
        let overlaps = a.row().min(b.row()) <= area.bottom_right().row()
            && a.row().max(b.row()) >= area.top_left().row()
            && a.col().min(b.col()) <= area.bottom_right().col()
            && a.col().max(b.col()) >= area.top_left().col();
        let owner = match &first.qualifier {
            Some(q) if q.workbook.is_some() => return Ok(()),
            Some(q) => match &q.sheets {
                SheetRange::Single(name) => name.as_str(),
                SheetRange::Range { .. } if !overlaps => return Ok(()),
                SheetRange::Range { .. } => return Err(unsupported(span)),
            },
            None => before,
        };
        let local = owner.eq_ignore_ascii_case(sheet);
        // A cut through the middle of a range can split it even when
        // neither endpoint moves. Do not silently drop those dependencies.
        if local && overlaps && !inside {
            return Err(unsupported(span));
        }
        let moved = local && inside;
        let new_owner = if moved { target } else { owner };
        let qualify = if first.qualifier.is_some() {
            !owner.eq_ignore_ascii_case(new_owner)
        } else {
            !after.eq_ignore_ascii_case(new_owner)
        };
        if !moved && !qualify {
            return Ok(());
        }
        let qualifier = qualify.then(|| ReferenceQualifier::sheet(new_owner));
        for (i, cell) in std::iter::once(first).chain(last).enumerate() {
            if moved {
                cell.row = start.row() + (cell.row - area.top_left().row());
                cell.col = start.col() + (cell.col - area.top_left().col());
                addr(cell)?;
            }
            if qualify && (i == 0 || cell.qualifier.is_some()) {
                cell.qualifier = qualifier.clone();
            }
        }
        self.changed = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interior_overlap_cannot_silently_leave_a_split_range() {
        let mut formula = "=A2+SUM(A1:A3)".to_string();
        let result = rewrite_moved_references(
            &mut formula,
            ("Data", "Data"),
            ("Data", RangeRef::parse_a1("A2").unwrap()),
            ("Data", CellAddr::new(2, 4).unwrap()),
        );
        assert!(result.is_err());
        assert_eq!(formula, "=A2+SUM(A1:A3)");
    }
}
