use super::{
    Expr, ExprKind, Frame, Interpreter, ObjectRef, ObjectSlot, PreparedArg, Rc, RuntimeError, Span,
    Value, VbaType, Visibility, error_number,
};

impl Interpreter {
    #[inline(never)]
    pub(super) fn assign_indexed(
        &mut self,
        frame: &mut Frame,
        callee: &Expr,
        args: &[crate::ast::Arg],
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        match &callee.kind {
            ExprKind::Name { name, .. } => {
                let lower = name.to_ascii_lowercase();
                let Some(cell) = self.find_variable_cell(frame, &lower) else {
                    if self.is_constant_name(frame, &lower)
                        || self.program.modules[frame.module_idx].options.explicit
                    {
                        return Err(RuntimeError::UndefinedName { name: name.clone() });
                    }
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        "invalid indexed assignment target",
                    ));
                };
                let array_ref = match &*cell.borrow() {
                    Value::Array(array) => Some(Rc::clone(array)),
                    _ => None,
                };
                let Some(array_ref) = array_ref else {
                    let cell_value = cell.borrow().clone();
                    let _pin_cell = self.memory.pin_value(&cell_value);
                    match cell_value {
                        Value::Object(Some(ObjectRef::Collection(_))) => {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                "Collection items are read-only; use Add/Remove",
                            ));
                        }
                        Value::Object(Some(ObjectRef::Class(id))) => {
                            let module_idx = match self.objects.get(id) {
                                Some(ObjectSlot::Class(instance)) => instance.module_idx,
                                _ => {
                                    return Err(RuntimeError::vba_error(
                                        error_number::OBJECT_REQUIRED,
                                    ));
                                }
                            };
                            if let Some(index) = self.default_property_accessor(module_idx, set) {
                                let proc = self.program.procedures[index].clone();
                                if !self.proc_accessible(frame, module_idx, proc.visibility, id) {
                                    return Err(RuntimeError::vba(
                                        error_number::OBJECT_UNSUPPORTED,
                                        "default property is private",
                                    ));
                                }
                                let mut prepared = self.prepare_args(frame, args)?;
                                prepared.push(PreparedArg {
                                    name: None,
                                    value: Some(value),
                                    lvalue: None,
                                    span: Span::new(0, 0, 1, 1, 1, 1),
                                });
                                let _ = self.invoke_procedure(
                                    index,
                                    &prepared,
                                    Some(ObjectRef::Class(id)),
                                )?;
                                return Ok(());
                            }
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                "object has no default property for indexed assignment",
                            ));
                        }
                        Value::Object(Some(ObjectRef::HostObject(_))) => {
                            let call_args = self.eval_call_args(frame, args)?;
                            return self.assign_host_default_indexed(
                                &cell_value,
                                &call_args,
                                value,
                                set,
                            );
                        }
                        _ => {}
                    }
                    return Err(RuntimeError::vba(
                        error_number::TYPE_MISMATCH,
                        "indexed assignment target is not an array",
                    ));
                };
                let indices = self.eval_index_args(frame, args)?;
                let base_type = array_ref.borrow().base_type.clone();
                let stored = if set {
                    if !value.is_object() {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_REQUIRED,
                            "Set requires an object value",
                        ));
                    }
                    match base_type {
                        VbaType::Object | VbaType::Variant => value,
                        _ => {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_REQUIRED,
                                "array element is not an object",
                            ));
                        }
                    }
                } else if value.is_object() {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        "object assignment requires Set",
                    ));
                } else if matches!(base_type, VbaType::Variant) {
                    value
                } else {
                    value.coerce_to(&base_type)?
                };
                self.check_string_value(&stored)?;
                array_ref.borrow_mut().set_raw(&indices, stored)?;
                Ok(())
            }
            ExprKind::Member { object, name, bang } => {
                if let Some(module_idx) = self.module_qualifier(frame, object) {
                    let lower = name.to_ascii_lowercase();
                    let module = Rc::clone(&self.program.modules[module_idx]);
                    let Some(global) = module
                        .globals
                        .iter()
                        .find(|global| global.name_lower == lower && global.is_array)
                    else {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("module '{}' has no array '{}'", module.name, name),
                        ));
                    };
                    if module_idx != frame.module_idx && global.visibility == Visibility::Private {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            "array is private",
                        ));
                    }
                    let Some(cell) = self
                        .module_state
                        .get(module_idx)
                        .and_then(|state| state.vars.get(&lower))
                        .cloned()
                    else {
                        return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                    };
                    let array_ref = match &*cell.borrow() {
                        Value::Array(array) => Rc::clone(array),
                        _ => {
                            return Err(RuntimeError::vba(
                                error_number::TYPE_MISMATCH,
                                "module member is not an array",
                            ));
                        }
                    };
                    let indices = self.eval_index_args(frame, args)?;
                    let converted = if matches!(array_ref.borrow().base_type, VbaType::Variant) {
                        value
                    } else {
                        let base_type = array_ref.borrow().base_type.clone();
                        value.coerce_to(&base_type)?
                    };
                    self.check_string_value(&converted)?;
                    array_ref.borrow_mut().set_raw(&indices, converted)?;
                    return Ok(());
                }
                let base = self.eval_expr(frame, object)?;
                let _pin_base = self.memory.pin_value(&base);
                if let Some((index, this)) =
                    self.interface_member(frame, object, &base, name, |group| {
                        if set { group.setter() } else { group.letter() }
                    })?
                {
                    return self.write_interface_property(
                        frame,
                        index,
                        this,
                        args,
                        value,
                        callee.span,
                    );
                }
                self.assign_value_member_indexed(frame, &base, name, *bang, args, value, set)
            }
            ExprKind::WithMember { name, bang } => {
                let base = frame
                    .with_stack
                    .last()
                    .map(|(value, _)| (**value).clone())
                    .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
                if let Some((index, this)) =
                    self.interface_member(frame, callee, &base, name, |group| {
                        if set { group.setter() } else { group.letter() }
                    })?
                {
                    return self.write_interface_property(
                        frame,
                        index,
                        this,
                        args,
                        value,
                        callee.span,
                    );
                }
                self.assign_value_member_indexed(frame, &base, name, *bang, args, value, set)
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                "invalid indexed assignment target",
            )),
        }
    }

    fn assign_host_default_indexed(
        &mut self,
        base: &Value,
        args: &[crate::object_model::CallArg],
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        let Some(id) = Self::host_object_from_value(base) else {
            return Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "indexed assignment target is not a host object".to_string(),
            ));
        };
        let Some(mut object) = self.model.take_object(id) else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let prev = self.model.enter_dict_slot(id);
        let result =
            crate::object_model::set_default_indexed(&mut self.model, &mut object, args, value)
                .map_err(crate::object_model::ObjectError::into_runtime);
        self.model.leave_dict_slot(prev);
        self.model.put_object(id, object);
        let _ = set;
        result
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature mirrors the underlying API/protocol shape"
    )]
    fn assign_value_member_indexed(
        &mut self,
        frame: &mut Frame,
        base: &Value,
        name: &str,
        _bang: bool,
        args: &[crate::ast::Arg],
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        match base {
            Value::Object(Some(ObjectRef::Class(id))) => {
                let object_id = *id;
                let module_idx = match self.objects.get(object_id) {
                    Some(ObjectSlot::Class(instance)) => instance.module_idx,
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                let lower = name.to_ascii_lowercase();
                let group = self.program.modules[module_idx]
                    .methods
                    .get(&lower)
                    .cloned();
                if let Some(group) = group {
                    let index = if set { group.setter() } else { group.letter() };
                    if let Some(index) = index {
                        let proc = self.program.procedures[index].clone();
                        if !self.proc_accessible(frame, module_idx, proc.visibility, object_id) {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("property '{name}' is private"),
                            ));
                        }
                        let mut prepared = self.prepare_args(frame, args)?;
                        prepared.push(PreparedArg {
                            name: None,
                            value: Some(value),
                            lvalue: None,
                            span: Span::new(0, 0, 1, 1, 1, 1),
                        });
                        let _ = self.invoke_procedure(
                            index,
                            &prepared,
                            Some(ObjectRef::Class(object_id)),
                        )?;
                        return Ok(());
                    }
                }
                // Field array element assignment.
                let field = match self.objects.get(object_id) {
                    Some(ObjectSlot::Class(instance)) => instance.fields.get(&lower).map(|cell| {
                        (
                            Rc::clone(cell),
                            instance
                                .field_visibility
                                .get(&lower)
                                .copied()
                                .unwrap_or(Visibility::Private),
                        )
                    }),
                    _ => None,
                };
                if let Some((cell, visibility)) = field {
                    if !self.class_member_accessible(frame, module_idx, visibility, object_id) {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("field '{name}' is private"),
                        ));
                    }
                    let array_ref = match &*cell.borrow() {
                        Value::Array(array) => Rc::clone(array),
                        _ => {
                            return Err(RuntimeError::vba(
                                error_number::TYPE_MISMATCH,
                                "field is not an array",
                            ));
                        }
                    };
                    let indices = self.eval_index_args(frame, args)?;
                    let base_type = array_ref.borrow().base_type.clone();
                    let stored = if set {
                        if !value.is_object() {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_REQUIRED,
                                "Set requires an object value",
                            ));
                        }
                        match base_type {
                            VbaType::Object | VbaType::Variant => value,
                            _ => {
                                return Err(RuntimeError::vba(
                                    error_number::OBJECT_REQUIRED,
                                    "array element is not an object",
                                ));
                            }
                        }
                    } else if matches!(base_type, VbaType::Variant) {
                        value
                    } else {
                        value.coerce_to(&base_type)?
                    };
                    array_ref.borrow_mut().set_raw(&indices, stored)?;
                    return Ok(());
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("object has no indexed property '{name}'"),
                ))
            }
            Value::Udt(udt) => {
                let lower = name.to_ascii_lowercase();
                let array_ref = {
                    let borrowed = udt.borrow();
                    let Some(field) = borrowed.fields.get(&lower) else {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("UDT has no field '{name}'"),
                        ));
                    };
                    match &field.value {
                        Value::Array(array) => Rc::clone(array),
                        _ => {
                            return Err(RuntimeError::vba(
                                error_number::TYPE_MISMATCH,
                                "UDT field is not an array",
                            ));
                        }
                    }
                };
                let indices = self.eval_index_args(frame, args)?;
                let base_type = array_ref.borrow().base_type.clone();
                let stored = if matches!(base_type, VbaType::Variant) {
                    value
                } else {
                    value.coerce_to(&base_type)?
                };
                array_ref.borrow_mut().set_raw(&indices, stored)?;
                Ok(())
            }
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                // Property-object default indexed assignment: `obj.Prop(args) = value`
                let id = *id;
                if name.eq_ignore_ascii_case("item")
                    && matches!(
                        self.model.object(id),
                        Some(crate::object_model::HostObject::Dictionary(_))
                    )
                {
                    let call_args = self.eval_call_args(frame, args)?;
                    return self.assign_host_default_indexed(base, &call_args, value, set);
                }
                let Some(base_object) = self.model.take_object(id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                let prev = self.model.enter_dict_slot(id);
                let prop_result =
                    crate::object_model::get_member(&mut self.model, &base_object, name)
                        .map_err(crate::object_model::ObjectError::into_runtime);
                self.model.leave_dict_slot(prev);
                self.model.put_object(id, base_object);
                let property = prop_result?;
                let _pin_prop = self.memory.pin_value(&property);
                let call_args = self.eval_call_args(frame, args)?;
                let _ = (name, _bang);
                self.assign_host_default_indexed(&property, &call_args, value, set)
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("value has no indexed member '{name}'"),
            )),
        }
    }
}
