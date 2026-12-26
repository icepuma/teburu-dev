use super::{
    Expr, Frame, Interpreter, ObjectRef, ObjectSlot, ProcedureKind, Rc, RuntimeError, Span, Value,
    Visibility, error_number, select_procedure_from_group, stack,
};

impl Interpreter {
    pub(super) fn eval_call_args(
        &mut self,
        frame: &mut Frame,
        args: &[crate::ast::Arg],
    ) -> Result<Vec<crate::object_model::CallArg>, RuntimeError> {
        let prepared = self.prepare_args(frame, args)?;
        Ok(prepared
            .into_iter()
            .map(|arg| crate::object_model::CallArg {
                name: arg.name,
                value: arg.value,
            })
            .collect())
    }

    pub(super) fn host_object_from_value(value: &Value) -> Option<usize> {
        match value {
            Value::Object(Some(ObjectRef::HostObject(id))) => Some(*id),
            _ => None,
        }
    }

    pub(super) fn call_host_object_method(
        &mut self,
        id: usize,
        name: Option<&str>,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        let buffered = |this: &Self| this.model.object(id).map_or(0, super::memory::buffer_bytes);
        let before = buffered(self);
        let result = self.dispatch_host_object_method(id, name, args);
        self.memory.count(buffered(self).saturating_sub(before));
        result
    }

    fn dispatch_host_object_method(
        &mut self,
        id: usize,
        name: Option<&str>,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        let Some(slot_ref) = self.model.object(id) else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        // Dispatch re-entrant / stateless handlers without taking the slot out.
        match (slot_ref, name) {
            (crate::object_model::HostObject::Application, Some(method)) => {
                let lower = method.to_ascii_lowercase();
                if lower == "run" {
                    return self.call_application_run(args);
                }
                if lower == "getopenfilename" || lower == "getsaveasfilename" {
                    return self.call_application_picker(&lower, args);
                }
                if lower == "intersect" || lower == "union" {
                    return self.call_application_range_set(&lower, args);
                }
            }
            (crate::object_model::HostObject::Form { name: form }, Some(method))
                if method.eq_ignore_ascii_case("show") =>
            {
                let form_name = form.clone();
                return self.call_form_show(&form_name);
            }
            (crate::object_model::HostObject::ClipboardObject, Some(method)) => {
                return self.call_clipboard_method(method, args);
            }
            _ => {}
        }
        let Some(mut object) = self.model.take_object(id) else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let range_mutation: Option<(String, teburu_core::RangeRef)> = match (&object, name) {
            (crate::object_model::HostObject::Range(range), Some(method))
                if method.eq_ignore_ascii_case("clearcontents")
                    || method.eq_ignore_ascii_case("clear")
                    || method.eq_ignore_ascii_case("replace") =>
            {
                Some((range.sheet.clone(), range.primary()))
            }
            _ => None,
        };
        let calc_sheet: Option<String> = match (&object, name) {
            (crate::object_model::HostObject::Worksheet { name: sheet }, Some(method))
                if method.eq_ignore_ascii_case("calculate") =>
            {
                Some(sheet.clone())
            }
            (crate::object_model::HostObject::Application, Some(method))
                if method.eq_ignore_ascii_case("calculate")
                    || method.eq_ignore_ascii_case("calculatefull") =>
            {
                Some(self.model.active_sheet_name())
            }
            _ => None,
        };
        let prev = self.model.enter_dict_slot(id);
        let result = match (&object, name) {
            (crate::object_model::HostObject::FileSystemObject, Some(method)) => {
                let result = self.call_fso_method(&mut object, method, args);
                self.model.leave_dict_slot(prev);
                self.model.put_object(id, object);
                return result;
            }
            (crate::object_model::HostObject::TextStream(_), Some(method))
                if method.eq_ignore_ascii_case("close") =>
            {
                let result = self.call_text_stream_close(&mut object);
                self.model.leave_dict_slot(prev);
                self.model.put_object(id, object);
                return result;
            }
            (crate::object_model::HostObject::XmlHttp(_), Some(method))
                if method.eq_ignore_ascii_case("send") =>
            {
                let result = self.call_xmlhttp_send(&mut object, args);
                self.model.leave_dict_slot(prev);
                self.model.put_object(id, object);
                return result;
            }
            (crate::object_model::HostObject::AdoStream(_), Some(method))
                if method.eq_ignore_ascii_case("savetofile")
                    || method.eq_ignore_ascii_case("loadfromfile") =>
            {
                let result = self.call_ado_stream_file(&mut object, method, args);
                self.model.leave_dict_slot(prev);
                self.model.put_object(id, object);
                return result;
            }
            (crate::object_model::HostObject::Dictionary(_), Some(method))
                if method.eq_ignore_ascii_case("add") =>
            {
                let mut owned = args.to_vec();
                for arg in &mut owned {
                    if let Some(value) = arg.value.take() {
                        // `args` holds the second handle.
                        arg.value = match self.own_value(value, 2) {
                            Ok(owned_value) => Some(owned_value),
                            Err(error) => {
                                self.model.leave_dict_slot(prev);
                                self.model.put_object(id, object);
                                return Err(error);
                            }
                        };
                    }
                }
                crate::object_model::call_method(&mut self.model, &mut object, name, &owned)
            }
            (crate::object_model::HostObject::Dictionary(_), None) => {
                crate::object_model::call_method(&mut self.model, &mut object, None, args)
            }
            _ => crate::object_model::call_method(&mut self.model, &mut object, name, args),
        };
        self.model.leave_dict_slot(prev);
        self.model.put_object(id, object);
        let mapped = result.map_err(crate::object_model::ObjectError::into_runtime)?;
        if let Some((sheet, range)) = range_mutation
            && !matches!(mapped, Value::Bool(false))
        {
            self.notify_sheet_change(&sheet, range)?;
        }
        if let Some(sheet) = calc_sheet {
            self.notify_sheet_calculate(&sheet)?;
        }
        Ok(mapped)
    }

    pub(super) fn eval_host_name_call(
        &mut self,
        frame: &mut Frame,
        name: &str,
        lower: &str,
        args: &[crate::ast::Arg],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let _ = span;
        if !self.model.is_enabled() {
            return Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_host_object",
                feature: name.to_string(),
                detail: "host/application object model is disabled; call Interpreter::enable_object_model".to_string(),
            });
        }
        match lower {
            "range" => {
                let values = self.eval_builtin_args(frame, args)?;
                let Some(Value::String(reference)) = values.first() else {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "Range requires a reference string",
                    ));
                };
                let active = self.model.active_sheet_name();
                let areas = crate::object_model::parse_range_reference(&active, reference)
                    .map_err(crate::object_model::ObjectError::into_runtime)?;
                let mut sheet = active.clone();
                let mut ranges = Vec::new();
                for (area_sheet, range) in areas {
                    let resolved = self.model.resolve_sheet(&area_sheet).ok_or_else(|| {
                        RuntimeError::vba(1004, format!("worksheet '{area_sheet}' not found"))
                    })?;
                    if ranges.is_empty() {
                        sheet = resolved;
                    } else if resolved != sheet {
                        return Err(RuntimeError::vba(
                            1004,
                            "multi-sheet Range references are not supported".to_string(),
                        ));
                    }
                    ranges.push(range);
                }
                let object =
                    crate::object_model::HostObject::Range(crate::object_model::RangeObject {
                        sheet,
                        areas: ranges,
                        axis: crate::object_model::RangeAxis::None,
                    });
                let index = self.model.alloc(object);
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            }
            "cells" => {
                let values = self.eval_builtin_args(frame, args)?;
                if values.len() != 2 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "Cells requires row and column arguments".to_string(),
                    ));
                }
                let row = values[0]
                    .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
                    .map_err(RuntimeError::from)?;
                let col = values[1]
                    .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
                    .map_err(RuntimeError::from)?;
                let sheet = self.model.active_sheet_name();
                let call_args = [
                    crate::object_model::CallArg::positional(Value::Long(row as i32)),
                    crate::object_model::CallArg::positional(Value::Long(col as i32)),
                ];
                let worksheet = self
                    .model
                    .alloc(crate::object_model::HostObject::Worksheet { name: sheet });
                let pin = self
                    .memory
                    .pin_value(&Value::Object(Some(ObjectRef::HostObject(worksheet))));
                let result = self.call_host_object_method(worksheet, Some("cells"), &call_args);
                drop(pin);
                self.model.release(worksheet);
                result
            }
            "sheets" | "worksheets" | "workbooks" | "names" => {
                if args.is_empty() {
                    return self.allocate_builtin_object(lower).ok_or_else(|| {
                        RuntimeError::Unsupported {
                            code: "vba.runtime.unsupported_host_object",
                            feature: name.to_string(),
                            detail: "collection host object is unavailable".to_string(),
                        }
                    });
                }
                let call_args = self.eval_call_args(frame, args)?;
                let Some(value) = self.allocate_builtin_object(lower) else {
                    return Err(RuntimeError::Unsupported {
                        code: "vba.runtime.unsupported_host_object",
                        feature: name.to_string(),
                        detail: "collection host object is unavailable".to_string(),
                    });
                };
                let Some(id) = Self::host_object_from_value(&value) else {
                    return Ok(value);
                };
                let pin = self.memory.pin_value(&value);
                let result = self.call_host_object_method(id, None, &call_args);
                drop(pin);
                if !matches!(&result, Ok(Value::Object(Some(ObjectRef::HostObject(out)))) if *out == id)
                {
                    self.model.release(id);
                }
                result
            }
            "load" => {
                let values = self.eval_builtin_args(frame, args)?;
                let form_name = self.form_name_from_value(values.first())?;
                self.load_form(&form_name)?;
                Ok(Value::Empty)
            }
            "unload" => {
                let values = self.eval_builtin_args(frame, args)?;
                let form_name = self.form_name_from_value(values.first())?;
                self.unload_form(&form_name)?;
                Ok(Value::Empty)
            }
            _ => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_host_object",
                feature: name.to_string(),
                detail: "host object call is not supported".to_string(),
            }),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature mirrors the underlying API/protocol shape"
    )]
    #[inline(never)]
    pub(super) fn eval_member_call(
        &mut self,
        frame: &mut Frame,
        object_expr: &Expr,
        name: &str,
        bang: bool,
        args: &[crate::ast::Arg],
        span: Span,
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
        if let Some(module_idx) = self.module_qualifier(frame, object_expr) {
            let lower = name.to_ascii_lowercase();
            let module = Rc::clone(&self.program.modules[module_idx]);
            if let Some(group) = module.methods.get(&lower)
                && let Some(index) = select_procedure_from_group(group, allow_sub)
            {
                let proc = self.program.procedures[index].clone();
                if module_idx != frame.module_idx && proc.visibility == Visibility::Private {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!(
                            "procedure '{}' is private to module '{}'",
                            name, module.name
                        ),
                    ));
                }
                let this_obj = if module_idx == frame.module_idx {
                    frame.this_obj.clone()
                } else {
                    None
                };
                let prepared = self.prepare_args(frame, args)?;
                let result = self.invoke_procedure(index, &prepared, this_obj)?;
                self.check_string_value(&result)?;
                return Ok(result);
            }
            // Module-qualified array/variable call.
            if let Some(global) = module
                .globals
                .iter()
                .find(|global| global.name_lower == lower)
            {
                if module_idx != frame.module_idx && global.visibility == Visibility::Private {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("member '{}' is private to module '{}'", name, module.name),
                    ));
                }
                if let Some(cell) = self
                    .module_state
                    .get(module_idx)
                    .and_then(|state| state.vars.get(&lower))
                {
                    let value = cell.borrow().clone();
                    return self.apply_value_call(frame, &value, args, span);
                }
            }
            if let Some(q) = module.constants.get(&lower) {
                let value = q.0.clone();
                return self.apply_value_call(frame, &value, args, span);
            }
            if let Some(sheet) = self.sheet_for_module(module_idx) {
                let call_args = self.eval_call_args(frame, args)?;
                let worksheet = self
                    .model
                    .alloc(crate::object_model::HostObject::Worksheet { name: sheet });
                let pin = self
                    .memory
                    .pin_value(&Value::Object(Some(ObjectRef::HostObject(worksheet))));
                let result = self.call_host_object_method(worksheet, Some(name), &call_args);
                drop(pin);
                if !matches!(&result, Ok(Value::Object(Some(ObjectRef::HostObject(id)))) if *id == worksheet)
                {
                    self.model.release(worksheet);
                }
                return result;
            }
            return Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("module '{}' has no procedure '{}'", module.name, name),
            ));
        }
        let object_value = self.with_stack(stack::MEMBER_CALL, |this| {
            this.eval_expr(frame, object_expr)
        })?;
        let _pin_object = self.memory.pin_value(&object_value);
        if let Some((index, this)) =
            self.interface_member(frame, object_expr, &object_value, name, |group| {
                select_procedure_from_group(group, allow_sub)
            })?
        {
            let prepared = self.prepare_args(frame, args)?;
            return self.invoke_procedure(index, &prepared, Some(this));
        }
        self.eval_value_member_call(frame, &object_value, name, bang, args, span, allow_sub)
    }

    #[expect(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    pub(super) fn eval_value_member_call(
        &mut self,
        frame: &mut Frame,
        object: &Value,
        name: &str,
        bang: bool,
        args: &[crate::ast::Arg],
        span: Span,
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
        match object {
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let call_args = self.eval_call_args(frame, args)?;
                let _ = (bang, span, allow_sub);
                self.call_host_object_method(*id, Some(name), &call_args)
            }
            Value::Object(Some(ObjectRef::Err)) => self.err_object_call(frame, name, args),
            Value::Object(Some(ObjectRef::Collection(id))) => {
                self.collection_call(frame, *id, name, args)
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let object_ref = ObjectRef::Class(*id);
                let module_idx = match self.objects.get(*id) {
                    Some(ObjectSlot::Class(instance)) => instance.module_idx,
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                let lower = name.to_ascii_lowercase();
                if bang {
                    let field_value = match self.objects.get(*id) {
                        Some(ObjectSlot::Class(instance)) => instance
                            .fields
                            .get(&lower)
                            .map(|cell| cell.borrow().clone()),
                        _ => None,
                    };
                    if let Some(value) = field_value {
                        return self.apply_value_call(frame, &value, args, span);
                    }
                }
                let group = self.class_method_group_with_implements(module_idx, &lower);
                if let Some(group) = group {
                    let chosen = if allow_sub {
                        select_procedure_from_group(&group, true)
                    } else {
                        group.function().or_else(|| group.getter())
                    };
                    if let Some(index) = chosen {
                        let proc = self.program.procedures[index].clone();
                        if !self.proc_accessible(frame, module_idx, proc.visibility, *id) {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("member '{name}' is private"),
                            ));
                        }
                        if !allow_sub && proc.kind == ProcedureKind::Sub {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("Sub '{name}' cannot be used in an expression"),
                            ));
                        }
                        let prepared = self.prepare_args(frame, args)?;
                        let result = self.invoke_procedure(index, &prepared, Some(object_ref))?;
                        self.check_string_value(&result)?;
                        return Ok(result);
                    }
                }
                // Field holding array/collection/class default property.
                let field_value = match self.objects.get(*id) {
                    Some(ObjectSlot::Class(instance)) => {
                        let field = instance.fields.get(&lower).map(|cell| {
                            (
                                Rc::clone(cell),
                                instance
                                    .field_visibility
                                    .get(&lower)
                                    .copied()
                                    .unwrap_or(Visibility::Private),
                            )
                        });
                        if let Some((cell, visibility)) = field {
                            if !self.class_member_accessible(frame, module_idx, visibility, *id) {
                                return Err(RuntimeError::vba(
                                    error_number::OBJECT_UNSUPPORTED,
                                    format!("field '{name}' is private"),
                                ));
                            }
                            Some(self.read_binding(frame, &cell, &lower, Some(module_idx))?)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(value) = field_value {
                    return self.apply_value_call(frame, &value, args, span);
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("object has no method or property '{name}'"),
                ))
            }
            Value::Udt(udt) => {
                let field = udt
                    .borrow()
                    .fields
                    .get(&name.to_ascii_lowercase())
                    .map(|f| f.value.clone());
                if let Some(value) = field {
                    return self.apply_value_call(frame, &value, args, span);
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("UDT has no method '{name}'"),
                ))
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                format!("value has no method '{name}'"),
            )),
        }
    }
}
