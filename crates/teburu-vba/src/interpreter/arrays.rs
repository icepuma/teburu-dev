use super::{
    ArrayDim, Expr, ExprKind, Frame, Interpreter, PipeArray, ReDimDecl, RuntimeError, Span, Value,
    VbaArray, VbaType, error_number,
};

impl Interpreter {
    #[inline(never)]
    pub(super) fn execute_redim(
        &mut self,
        frame: &mut Frame,
        preserve: bool,
        decls: &[ReDimDecl],
        base: u8,
        _span: Span,
    ) -> Result<(), RuntimeError> {
        for decl in decls {
            let lower = decl.name.to_ascii_lowercase();
            let cell = self.resolve_variable_cell(frame, &decl.name, None, true)?;
            let mut new_bounds = Vec::with_capacity(decl.bounds.len());
            for bound in &decl.bounds {
                let lower_bound = match &bound.lower {
                    Some(expr) => {
                        let value = self.eval_expr(frame, expr)?;
                        value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32
                    }
                    None => i32::from(base),
                };
                let upper_value = self.eval_expr(frame, &bound.upper)?;
                let upper_bound =
                    upper_value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
                new_bounds.push(ArrayDim {
                    lower: lower_bound,
                    upper: upper_bound,
                });
            }
            // Array size limit check.
            let mut cells = 1usize;
            for dim in &new_bounds {
                if dim.upper < dim.lower {
                    return Err(RuntimeError::vba_error(
                        error_number::SUBSCRIPT_OUT_OF_RANGE,
                    ));
                }
                let dim_len = dim.checked_len().ok_or(RuntimeError::ArrayLimitExceeded {
                    cells: usize::MAX,
                    limit: self.limits.max_array_cells,
                })?;
                cells = cells
                    .checked_mul(dim_len)
                    .ok_or(RuntimeError::ArrayLimitExceeded {
                        cells: usize::MAX,
                        limit: self.limits.max_array_cells,
                    })?;
            }
            self.check_array_cells(cells)?;
            let is_fixed = frame.fixed_arrays.contains(&lower)
                || self.is_fixed_global(frame.module_idx, &lower);
            let current = cell.borrow().clone();
            match current {
                Value::Array(array_ref) => {
                    let base_type = array_ref.borrow().base_type.clone();
                    if array_ref.borrow().is_allocated() && is_fixed {
                        return Err(RuntimeError::vba_error(10));
                    }
                    if base_type != VbaType::Variant && false {
                        // no-op to keep clippy quiet about future type checks
                    }
                    let mut array = array_ref.borrow_mut();
                    if array.dims.is_empty() && preserve {
                        *array = VbaArray::new(new_bounds.clone(), array.base_type.clone())?;
                    } else {
                        array.redim(new_bounds.clone(), preserve, is_fixed)?;
                    }
                }
                Value::Empty => {
                    let ty = frame
                        .local_types
                        .get(&lower)
                        .cloned()
                        .unwrap_or(VbaType::Variant);
                    let base_type = match ty {
                        VbaType::Array(inner) => *inner,
                        VbaType::Variant => VbaType::Variant,
                        other => other,
                    };
                    let array = VbaArray::new(new_bounds, base_type)?;
                    *cell.borrow_mut() = array.pipe_array();
                }
                _ => {
                    return Err(RuntimeError::vba(
                        error_number::TYPE_MISMATCH,
                        format!("cannot ReDim '{}': not a dynamic array", decl.name),
                    ));
                }
            }
        }
        Ok(())
    }

    fn is_fixed_global(&self, module_idx: usize, lower: &str) -> bool {
        self.program.modules[module_idx]
            .globals
            .iter()
            .any(|global| {
                global.name_lower == lower && global.is_array && global.fixed_bounds.is_some()
            })
    }

    #[inline(never)]
    pub(super) fn execute_erase(
        &mut self,
        frame: &mut Frame,
        targets: &[Expr],
        _span: Span,
    ) -> Result<(), RuntimeError> {
        for target in targets {
            let ExprKind::Name { name, .. } = &target.kind else {
                return Err(RuntimeError::vba(
                    error_number::TYPE_MISMATCH,
                    "Erase requires array variable names",
                ));
            };
            let lower = name.to_ascii_lowercase();
            let cell = self.resolve_variable_cell(frame, name, None, true)?;
            let is_fixed = frame.fixed_arrays.contains(&lower)
                || self.is_fixed_global(frame.module_idx, &lower);
            let current = cell.borrow().clone();
            match current {
                Value::Array(array_ref) => {
                    array_ref.borrow_mut().erase(is_fixed);
                }
                Value::Empty => {}
                _ => {
                    return Err(RuntimeError::vba(
                        error_number::TYPE_MISMATCH,
                        format!("Erase target '{name}' is not an array"),
                    ));
                }
            }
        }
        Ok(())
    }
}
