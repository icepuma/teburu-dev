use super::{
    Expr, ExprKind, Frame, Interpreter, LValue, MethodGroup, ObjectRef, ObjectSlot, PreparedArg,
    Rc, RuntimeError, Value, VbaType, Visibility, error_number, is_pure_lvalue_expr,
    is_pure_member_base, stack,
};

impl Interpreter {
    pub(super) fn class_method_group_with_implements(
        &self,
        module_idx: usize,
        lower: &str,
    ) -> Option<MethodGroup> {
        if let Some(group) = self.program.modules[module_idx].methods.get(lower) {
            return Some(group.clone());
        }
        let module = &self.program.modules[module_idx];
        module
            .interfaces
            .iter()
            .find_map(|name| module.methods.get(&format!("{name}_{lower}")).cloned())
    }

    pub(super) fn default_property_getter(&self, module_idx: usize) -> Option<usize> {
        let module = &self.program.modules[module_idx];
        for indices in module.methods.values() {
            for index in &indices.property_get_indices {
                if let Some(proc) = self.program.procedures.get(*index)
                    && proc.is_default
                {
                    return Some(*index);
                }
            }
        }
        None
    }

    pub(super) fn default_property_accessor(&self, module_idx: usize, set: bool) -> Option<usize> {
        let module = &self.program.modules[module_idx];
        for (name_lower, indices) in &module.methods {
            let has_default_getter = indices.property_get_indices.iter().any(|index| {
                self.program
                    .procedures
                    .get(*index)
                    .is_some_and(|proc| proc.is_default)
            });
            if has_default_getter {
                let group = module.methods.get(name_lower)?;
                return if set { group.setter() } else { group.letter() };
            }
        }
        None
    }

    pub(super) fn class_member_accessible(
        &self,
        frame: &Frame,
        module_idx: usize,
        visibility: Visibility,
        object_id: usize,
    ) -> bool {
        if visibility != Visibility::Private {
            return true;
        }
        frame.module_idx == module_idx
            && matches!(&frame.this_obj, Some(ObjectRef::Class(id)) if *id == object_id)
    }

    pub(super) fn proc_accessible(
        &self,
        frame: &Frame,
        module_idx: usize,
        visibility: Visibility,
        object_id: usize,
    ) -> bool {
        self.class_member_accessible(frame, module_idx, visibility, object_id)
    }

    pub(super) fn try_lvalue(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
    ) -> Result<Option<LValue>, RuntimeError> {
        match &expr.kind {
            ExprKind::Name { name, .. } => {
                let lower = name.to_ascii_lowercase();
                if self.is_constant_name(frame, &lower) {
                    return Ok(None);
                }
                let Some(cell) = self.find_variable_cell(frame, &lower) else {
                    return Ok(None);
                };
                let ty = self.variable_type(frame, &lower);
                Ok(Some(LValue::Cell { cell, ty }))
            }
            ExprKind::Member { object, name, .. } => {
                if self.module_qualifier(frame, object).is_some() {
                    return Ok(None);
                }
                if !is_pure_member_base(object) {
                    return Ok(None);
                }
                let base = self.eval_expr(frame, object)?;
                self.member_lvalue(frame, &base, name)
            }
            ExprKind::WithMember { name, .. } => {
                let Some(base) = frame.with_stack.last().map(|(value, _)| (**value).clone()) else {
                    return Ok(None);
                };
                self.member_lvalue(frame, &base, name)
            }
            ExprKind::Call { callee, args } => match &callee.kind {
                ExprKind::Name { name, .. } => {
                    let lower = name.to_ascii_lowercase();
                    let Some(cell) = self.find_variable_cell(frame, &lower) else {
                        return Ok(None);
                    };
                    let array_ref = match &*cell.borrow() {
                        Value::Array(array) => Some(Rc::clone(array)),
                        _ => None,
                    };
                    let Some(array_ref) = array_ref else {
                        return Ok(None);
                    };
                    let indices = self.eval_index_args(frame, args)?;
                    let _ = array_ref.borrow().offset(&indices)?;
                    Ok(Some(LValue::ArrayElem {
                        array: array_ref,
                        indices,
                    }))
                }
                ExprKind::Member { object, name, .. } if is_pure_member_base(object) => {
                    let base = self.eval_expr(frame, object)?;
                    let Some(LValue::Cell { cell, ty }) = self.member_lvalue(frame, &base, name)?
                    else {
                        return Ok(None);
                    };
                    let array_ref = match &*cell.borrow() {
                        Value::Array(array) => Some(Rc::clone(array)),
                        _ => None,
                    };
                    let _ = ty;
                    let Some(array_ref) = array_ref else {
                        return Ok(None);
                    };
                    let indices = self.eval_index_args(frame, args)?;
                    let _ = array_ref.borrow().offset(&indices)?;
                    Ok(Some(LValue::ArrayElem {
                        array: array_ref,
                        indices,
                    }))
                }
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    fn member_lvalue(
        &mut self,
        frame: &Frame,
        base: &Value,
        name: &str,
    ) -> Result<Option<LValue>, RuntimeError> {
        match base {
            Value::Udt(udt) => {
                let lower = name.to_ascii_lowercase();
                let borrowed = udt.borrow();
                let Some(field) = borrowed.fields.get(&lower) else {
                    return Ok(None);
                };
                let ty = field.field_type.clone();
                drop(borrowed);
                Ok(Some(LValue::UdtField {
                    udt: Rc::clone(udt),
                    field_lower: lower,
                    ty,
                }))
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let lower = name.to_ascii_lowercase();
                let Some(ObjectSlot::Class(instance)) = self.objects.get(*id) else {
                    return Ok(None);
                };
                let Some(cell) = instance.fields.get(&lower) else {
                    return Ok(None);
                };
                let ty = instance
                    .field_types
                    .get(&lower)
                    .cloned()
                    .unwrap_or(VbaType::Variant);
                let visibility = instance
                    .field_visibility
                    .get(&lower)
                    .copied()
                    .unwrap_or(Visibility::Private);
                if !self.class_member_accessible(frame, instance.module_idx, visibility, *id) {
                    return Ok(None);
                }
                Ok(Some(LValue::Cell {
                    cell: Rc::clone(cell),
                    ty,
                }))
            }
            _ => Ok(None),
        }
    }

    pub(super) fn prepare_args(
        &mut self,
        frame: &mut Frame,
        args: &[crate::ast::Arg],
    ) -> Result<Vec<PreparedArg>, RuntimeError> {
        self.with_stack(stack::ARGUMENTS, |this| {
            let mut prepared = Vec::with_capacity(args.len());
            let mut pin = None;
            let multi = args.len() > 1;
            for arg in args {
                let Some(expr) = &arg.value else {
                    prepared.push(PreparedArg {
                        name: arg.name.clone(),
                        value: None,
                        lvalue: None,
                        span: arg.span,
                    });
                    continue;
                };
                let mut lvalue = None;
                if is_pure_lvalue_expr(expr) {
                    lvalue = this.try_lvalue(frame, expr)?;
                }
                if let Some(lvalue) = lvalue {
                    let value = match (&lvalue, &expr.kind) {
                        (LValue::Cell { cell, .. }, ExprKind::Name { name, .. }) => {
                            this.read_binding(frame, cell, &name.to_ascii_lowercase(), None)?
                        }
                        _ => lvalue.get()?,
                    };
                    if multi {
                        this.memory.pin_into(&mut pin, &value);
                    }
                    prepared.push(PreparedArg {
                        name: arg.name.clone(),
                        value: Some(value),
                        lvalue: Some(lvalue),
                        span: arg.span,
                    });
                } else {
                    let value = this.eval_expr(frame, expr)?;
                    if multi {
                        this.memory.pin_into(&mut pin, &value);
                    }
                    prepared.push(PreparedArg {
                        name: arg.name.clone(),
                        value: Some(value),
                        lvalue: None,
                        span: arg.span,
                    });
                }
            }
            Ok(prepared)
        })
    }

    pub(super) fn eval_index_args(
        &mut self,
        frame: &mut Frame,
        args: &[crate::ast::Arg],
    ) -> Result<Vec<i32>, RuntimeError> {
        self.with_stack(stack::ARGUMENTS, |this| {
            let mut indices = Vec::with_capacity(args.len());
            for arg in args {
                if arg.name.is_some() {
                    return Err(RuntimeError::vba_error(
                        error_number::NAMED_ARGUMENT_NOT_FOUND,
                    ));
                }
                let Some(expr) = &arg.value else {
                    return Err(RuntimeError::vba_error(error_number::INVALID_CALL));
                };
                let value = this.eval_expr(frame, expr)?;
                let index =
                    value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
                indices.push(index);
            }
            Ok(indices)
        })
    }
}
