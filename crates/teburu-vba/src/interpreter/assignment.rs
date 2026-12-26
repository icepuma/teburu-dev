use super::{
    Expr, ExprKind, Frame, Interpreter, ModuleKind, ObjectRef, ObjectSlot, PreparedArg, Rc,
    RuntimeError, Span, Value, VbaType, Visibility, convert_for_slot, error_number,
};

impl Interpreter {
    pub(crate) fn assign_target(
        &mut self,
        frame: &mut Frame,
        target: &Expr,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        // Every `Let` store passes here, so arrays and UDTs copy once.
        let value = self.own_value(value, 1)?;
        let _pin_value = self.memory.pin_value(&value);
        match &target.kind {
            ExprKind::Name { name, suffix } => self.assign_name(frame, name, *suffix, value, set),
            ExprKind::Member { object, name, bang } => {
                self.assign_member(frame, target, object, name, *bang, value, set)
            }
            ExprKind::WithMember { name, bang } => {
                self.assign_with_member(frame, target, name, *bang, value, set)
            }
            ExprKind::Call { callee, args } => self.assign_indexed(frame, callee, args, value, set),
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                "invalid assignment target",
            )),
        }
    }

    #[inline(never)]
    fn assign_name(
        &mut self,
        frame: &mut Frame,
        name: &str,
        suffix: Option<char>,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        super::bindings::with_ascii_lower(name, |lower| {
            let cell = self.resolve_variable_cell_lower(frame, name, lower, suffix, true)?;
            if set {
                self.check_class(self.declared_class(frame, lower), &value)?;
            }
            let stored = if let Some(ty) = frame.local_types.get(lower) {
                self.convert_assignment_value(value, ty, set)?
            } else {
                let ty = self.variable_type(frame, lower);
                self.convert_assignment_value(value, &ty, set)?
            };
            self.check_string_value(&stored)?;
            if !set {
                *cell.borrow_mut() = stored;
                return Ok(());
            }
            let old = cell.borrow().clone();
            if !frame.locals.contains_key(lower) {
                let owner = match frame.this_obj {
                    Some(ObjectRef::Class(id)) => Some(id),
                    _ => None,
                };
                self.update_event_sink_for_variable(owner, frame.module_idx, lower, &stored)?;
            }
            let changed_class = match &old {
                Value::Object(Some(old_ref @ ObjectRef::Class(_))) if !matches!(&stored, Value::Object(Some(new_ref)) if new_ref == old_ref) => {
                    Some(old_ref.clone())
                }
                _ => None,
            };
            *cell.borrow_mut() = stored;
            if let Some(old_ref) = changed_class {
                self.maybe_terminate_object(&old_ref, frame)?;
            }
            Ok(())
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature mirrors the member assignment expression"
    )]
    #[inline(never)]
    fn assign_member(
        &mut self,
        frame: &mut Frame,
        target: &Expr,
        object: &Expr,
        name: &str,
        bang: bool,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        if let Some(module_idx) = self.module_qualifier(frame, object) {
            match self.assign_module_member(frame, module_idx, name, value.clone(), set) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    if let Some(sheet) = self.sheet_for_module(module_idx) {
                        let worksheet = self
                            .model
                            .alloc(crate::object_model::HostObject::Worksheet { name: sheet });
                        let base = Value::Object(Some(ObjectRef::HostObject(worksheet)));
                        let pin = self.memory.pin_value(&base);
                        let result = self.assign_member_value(frame, &base, name, bang, value, set);
                        drop(pin);
                        self.model.release(worksheet);
                        return result;
                    }
                    return Err(error);
                }
            }
        }
        if self.receiver_class(frame, object).is_some_and(|ty| {
            self.program
                .modules
                .iter()
                .any(|m| m.interfaces.iter().any(|i| i == ty))
        }) {
            let base = self.eval_expr(frame, object)?;
            let _pin_base = self.memory.pin_value(&base);
            if let Some((index, this)) =
                self.interface_member(frame, object, &base, name, |group| {
                    if set { group.setter() } else { group.letter() }
                })?
            {
                return self.write_interface_property(frame, index, this, &[], value, target.span);
            }
            return self.assign_member_value(frame, &base, name, bang, value, set);
        }
        if !set && let Some(lvalue) = self.try_lvalue(frame, target)? {
            if value.is_object() {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    "object assignment requires Set",
                ));
            }
            let _ = bang;
            return lvalue.set(value);
        }
        let base = self.eval_expr(frame, object)?;
        let _pin_base = self.memory.pin_value(&base);
        self.assign_member_value(frame, &base, name, bang, value, set)
    }

    #[inline(never)]
    fn assign_with_member(
        &mut self,
        frame: &mut Frame,
        target: &Expr,
        name: &str,
        bang: bool,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        let base = frame
            .with_stack
            .last()
            .map(|(value, _)| (**value).clone())
            .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
        if let Some((index, this)) = self.interface_member(frame, target, &base, name, |group| {
            if set { group.setter() } else { group.letter() }
        })? {
            return self.write_interface_property(frame, index, this, &[], value, target.span);
        }
        self.assign_member_value(frame, &base, name, bang, value, set)
    }

    pub(super) fn convert_assignment_value(
        &self,
        value: Value,
        ty: &VbaType,
        set: bool,
    ) -> Result<Value, RuntimeError> {
        if set {
            match value {
                Value::Object(_) => {}
                _ => {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_REQUIRED,
                        "Set requires an object or Nothing",
                    ));
                }
            }
            match ty {
                VbaType::Object | VbaType::Variant | VbaType::Empty => Ok(value),
                _ => Err(RuntimeError::vba(
                    error_number::OBJECT_REQUIRED,
                    "target variable is not an object variable",
                )),
            }
        } else {
            if value.is_object() {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    "object assignment requires Set",
                ));
            }
            convert_for_slot(value, ty)
        }
    }

    fn assign_module_member(
        &mut self,
        frame: &Frame,
        module_idx: usize,
        name: &str,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        let lower = name.to_ascii_lowercase();
        let module = Rc::clone(&self.program.modules[module_idx]);
        let Some(global) = module
            .globals
            .iter()
            .find(|global| global.name_lower == lower)
        else {
            return Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("module '{}' has no variable '{}'", module.name, name),
            ));
        };
        if module_idx != frame.module_idx && global.visibility == Visibility::Private {
            return Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("variable '{}' is private to module '{}'", name, module.name),
            ));
        }
        if module.kind == ModuleKind::Class {
            return Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                "class field assignment requires an object instance",
            ));
        }
        let ty = if global.is_array {
            VbaType::Array(Box::new(global.ty.clone()))
        } else {
            global.ty.clone()
        };
        let Some(cell) = self
            .module_state
            .get(module_idx)
            .and_then(|state| state.vars.get(&lower))
            .cloned()
        else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let stored = self.convert_assignment_value(value, &ty, set)?;
        if set {
            self.update_event_sink_for_variable(None, module_idx, &lower, &stored)?;
        }
        *cell.borrow_mut() = stored.clone();
        Ok(())
    }

    fn assign_member_value(
        &mut self,
        frame: &mut Frame,
        object: &Value,
        name: &str,
        bang: bool,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        match object {
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let id = *id;
                let Some(mut object) = self.model.take_object(id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                let range_mutation = if matches!(
                    name.to_ascii_lowercase().as_str(),
                    "value" | "value2" | "formula" | "formula2"
                ) {
                    match &object {
                        crate::object_model::HostObject::Range(range) => {
                            Some((range.sheet.clone(), range.primary()))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                let prev = self.model.enter_dict_slot(id);
                let result =
                    crate::object_model::set_member(&mut self.model, &mut object, name, value)
                        .map_err(crate::object_model::ObjectError::into_runtime);
                self.model.leave_dict_slot(prev);
                self.model.put_object(id, object);
                let _ = (bang, set);
                result?;
                if let Some((sheet, range)) = range_mutation {
                    self.notify_sheet_change(&sheet, range)?;
                }
                Ok(())
            }
            Value::Object(Some(ObjectRef::Err)) => self.assign_err_member(name, &value, set),
            Value::Object(Some(ObjectRef::Collection(_))) => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                "Collection properties are read-only; use Add/Remove",
            )),
            Value::Object(Some(ObjectRef::Class(id))) => {
                self.assign_class_member(frame, *id, name, value, set)
            }
            Value::Udt(udt) => {
                let lower = name.to_ascii_lowercase();
                let ty = {
                    let borrowed = udt.borrow();
                    let Some(field) = borrowed.fields.get(&lower) else {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("UDT '{}' has no field '{}'", borrowed.type_name, name),
                        ));
                    };
                    field.field_type.clone()
                };
                let stored = self.convert_assignment_value(value, &ty, set)?;
                if let Some(field) = udt.borrow_mut().fields.get_mut(&lower) {
                    field.value = stored;
                }
                Ok(())
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                format!("value has no writable member '{name}'"),
            )),
        }
    }

    #[inline(never)]
    fn assign_class_member(
        &mut self,
        frame: &Frame,
        object_id: usize,
        name: &str,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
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
                let prepared = vec![PreparedArg {
                    name: None,
                    value: Some(value),
                    lvalue: None,
                    span: Span::new(0, 0, 1, 1, 1, 1),
                }];
                let _ =
                    self.invoke_procedure(index, &prepared, Some(ObjectRef::Class(object_id)))?;
                return Ok(());
            }
            if !set && group.getter().is_some() {
                return Err(RuntimeError::vba(
                    451,
                    format!("property '{name}' is read-only (Property Let not defined)"),
                ));
            }
            if set && group.getter().is_some() {
                return Err(RuntimeError::vba(
                    451,
                    format!("property '{name}' has no Property Set procedure"),
                ));
            }
        }
        let field = match self.objects.get(object_id) {
            Some(ObjectSlot::Class(instance)) => instance
                .fields
                .get(&lower)
                .map(|cell| {
                    (
                        Rc::clone(cell),
                        instance.field_types.get(&lower).cloned(),
                        instance.field_visibility.get(&lower).copied(),
                    )
                })
                .map(|(cell, ty, visibility)| {
                    let ty = ty.unwrap_or(VbaType::Variant);
                    let visibility = visibility.unwrap_or(Visibility::Private);
                    (cell, ty, visibility)
                }),
            _ => None,
        };
        if let Some((cell, ty, visibility)) = field {
            if !self.class_member_accessible(frame, module_idx, visibility, object_id) {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("field '{name}' is private"),
                ));
            }
            let old = cell.borrow().clone();
            let stored = self.convert_assignment_value(value, &ty, set)?;
            self.check_string_value(&stored)?;
            if set {
                self.update_event_sink_for_variable(Some(object_id), module_idx, &lower, &stored)?;
            }
            *cell.borrow_mut() = stored.clone();
            if set
                && let Value::Object(Some(old_ref @ ObjectRef::Class(_))) = &old
                && !matches!(&stored, Value::Object(Some(new_ref)) if new_ref == old_ref)
            {
                self.maybe_terminate_object(old_ref, frame)?;
            }
            return Ok(());
        }
        Err(RuntimeError::vba(
            error_number::OBJECT_UNSUPPORTED,
            format!("object has no writable member '{name}'"),
        ))
    }

    #[inline(never)]
    fn assign_err_member(
        &mut self,
        name: &str,
        value: &Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        if set {
            return Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                "cannot Set a property on Err",
            ));
        }
        match name.to_ascii_lowercase().as_str() {
            "number" => {
                self.err.number =
                    value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
                Ok(())
            }
            "description" => {
                self.err.description = value.to_vba_string()?;
                Ok(())
            }
            "source" => {
                self.err.source = value.to_vba_string()?;
                Ok(())
            }
            "helpfile" => {
                self.err.help_file = value.to_vba_string()?;
                Ok(())
            }
            "helpcontext" => {
                self.err.help_context =
                    value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
                Ok(())
            }
            "lastdllerror" => {
                self.err.last_dll_error =
                    value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
                Ok(())
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("Err has no writable property '{name}'"),
            )),
        }
    }
}
