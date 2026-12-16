use super::{
    BinaryOp, BoundExpr, BoundExprKind, CallTarget, CellAddr, CellRef, ExcelError, RangeRef,
    Reference, Value,
};

pub(super) fn is_reference_like_root(expr: &BoundExpr) -> bool {
    match &expr.kind {
        BoundExprKind::Reference(_)
        | BoundExprKind::StructuredReference(_)
        | BoundExprKind::Name(_)
        | BoundExprKind::Spill { .. }
        | BoundExprKind::ImplicitIntersection(_) => true,
        BoundExprKind::Binary { op, .. } => {
            matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union)
        }
        BoundExprKind::Call { target, .. } => match target {
            CallTarget::Function(symbol) => {
                let canonical = crate::functions::canonical_function_name(&symbol.canonical_name);
                crate::functions::is_dynamic_function(&canonical)
            }
            CallTarget::Local(_) | CallTarget::Expression => false,
        },
        _ => false,
    }
}

pub(super) fn apply_reference_operator(op: BinaryOp, left: Value, right: Value) -> Value {
    if let Value::Error(error) = left {
        return Value::Error(error);
    }
    if let Value::Error(error) = right {
        return Value::Error(error);
    }
    let (Value::Reference(left_reference), Value::Reference(right_reference)) = (left, right)
    else {
        return Value::Error(ExcelError::Value);
    };
    match op {
        BinaryOp::Range => {
            let (Some(left_area), Some(right_area)) =
                (left_reference.single_area(), right_reference.single_area())
            else {
                return Value::Error(ExcelError::Value);
            };
            if left_area.sheet_id != right_area.sheet_id {
                return Value::Error(ExcelError::Ref);
            }
            let ltop = left_area.top_left();
            let lbottom = left_area.bottom_right();
            let rtop = right_area.top_left();
            let rbottom = right_area.bottom_right();
            let top_row = ltop.row().min(rtop.row());
            let top_col = ltop.col().min(rtop.col());
            let bottom_row = lbottom.row().max(rbottom.row());
            let bottom_col = lbottom.col().max(rbottom.col());
            let (Some(top_left), Some(bottom_right)) = (
                CellAddr::new(top_row, top_col).ok(),
                CellAddr::new(bottom_row, bottom_col).ok(),
            ) else {
                return Value::Error(ExcelError::Ref);
            };
            match RangeRef::cells(CellRef::new(top_left), CellRef::new(bottom_right)) {
                Ok(bounds) => Value::Reference(Reference::single(
                    left_area.sheet_id.clone(),
                    left_area.sheet_name.clone(),
                    bounds,
                )),
                Err(_) => Value::Error(ExcelError::Ref),
            }
        }
        BinaryOp::Intersect => {
            let mut areas = Vec::new();
            for left_area in left_reference.areas() {
                for right_area in right_reference.areas() {
                    if left_area.sheet_id != right_area.sheet_id {
                        continue;
                    }
                    let ltop = left_area.top_left();
                    let lbottom = left_area.bottom_right();
                    let rtop = right_area.top_left();
                    let rbottom = right_area.bottom_right();
                    let top_row = ltop.row().max(rtop.row());
                    let top_col = ltop.col().max(rtop.col());
                    let bottom_row = lbottom.row().min(rbottom.row());
                    let bottom_col = lbottom.col().min(rbottom.col());
                    if top_row > bottom_row || top_col > bottom_col {
                        continue;
                    }
                    let (Some(top_left), Some(bottom_right)) = (
                        CellAddr::new(top_row, top_col).ok(),
                        CellAddr::new(bottom_row, bottom_col).ok(),
                    ) else {
                        continue;
                    };
                    if let Ok(bounds) =
                        RangeRef::cells(CellRef::new(top_left), CellRef::new(bottom_right))
                    {
                        areas.push(crate::value::Area::new(
                            left_area.sheet_id.clone(),
                            left_area.sheet_name.clone(),
                            bounds,
                        ));
                    }
                }
            }
            if areas.is_empty() {
                Value::Error(ExcelError::Null)
            } else {
                Value::Reference(Reference::from_areas(areas))
            }
        }
        BinaryOp::Union => {
            let mut areas = left_reference.areas().to_vec();
            for area in right_reference.areas() {
                if !areas.contains(area) {
                    areas.push(area.clone());
                }
            }
            if areas.is_empty() {
                Value::Error(ExcelError::Ref)
            } else {
                Value::Reference(Reference::from_areas(areas))
            }
        }
        _ => Value::Error(ExcelError::Value),
    }
}
