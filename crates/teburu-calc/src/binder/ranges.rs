use super::{
    BoundReference, CellAddr, CoreCellRef, CoreColumnRef, CoreRowRef, Expr, ExprKind, ModelIndex,
    RangeRef, ReferenceQualifier, SheetMeta, SimpleOperand, resolve_bound_reference,
};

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

pub(super) fn simple_range_from_ast(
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

pub(super) fn simple_reference_from_ast(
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
