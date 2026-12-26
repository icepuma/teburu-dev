use super::{
    ErrState, Frame, Interpreter, ObjectRef, ObjectSlot, PreparedArg, Rc, RuntimeError, Span,
    Value, VbaType, Visibility, error_number,
};

impl Interpreter {
    /// Implements `CallByName(Object, ProcName, CallType [, Args...])`.
    pub(crate) fn builtin_call_by_name(&mut self, args: &[Value]) -> Result<Value, RuntimeError> {
        use crate::object_model::{CallArg, ObjectError};
        if args.len() < 3 {
            return Err(RuntimeError::vba(
                error_number::WRONG_ARGUMENT_COUNT,
                "CallByName requires Object, ProcName, and CallType",
            ));
        }
        let proc_name = match &args[1] {
            Value::String(text) => text.clone(),
            Value::Empty | Value::Missing => {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    "CallByName ProcName is missing",
                ));
            }
            other => other.to_vba_string()?,
        };
        let call_type = match &args[2] {
            Value::Empty | Value::Missing => {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    "CallByName CallType is missing",
                ));
            }
            other => other.to_rounded_i64(1, 8)?,
        };
        if !matches!(call_type, 1 | 2 | 4 | 8) {
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("CallByName CallType {call_type} is not vbMethod/vbGet/vbLet/vbSet"),
            ));
        }
        let extra = &args[3..];
        let lower = proc_name.to_ascii_lowercase();
        let map_object_error = |error: ObjectError| match error {
            ObjectError::Unsupported {
                code: "vba.object.unsupported_member",
                feature,
                detail,
            } => RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("{feature}: {detail}"),
            ),
            other => other.into_runtime(),
        };
        match &args[0] {
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{proc_name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let id = *id;
                if self.model.object(id).is_none() {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                }
                match call_type {
                    1 => {
                        let call_args: Vec<CallArg> = extra
                            .iter()
                            .map(|value| CallArg::positional(value.clone()))
                            .collect();
                        self.call_host_object_method(id, Some(&proc_name), &call_args)
                    }
                    2 => {
                        let Some(object) = self.model.take_object(id) else {
                            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                        };
                        let prev = self.model.enter_dict_slot(id);
                        let result =
                            crate::object_model::get_member(&mut self.model, &object, &lower)
                                .map_err(map_object_error);
                        self.model.leave_dict_slot(prev);
                        self.model.put_object(id, object);
                        result
                    }
                    4 | 8 => {
                        let Some(value) = extra.first() else {
                            return Err(RuntimeError::vba(
                                error_number::ARGUMENT_NOT_OPTIONAL,
                                format!("CallByName {proc_name} requires a value argument"),
                            ));
                        };
                        let value = self.own_value(value.clone(), 2)?;
                        let Some(mut object) = self.model.take_object(id) else {
                            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                        };
                        let range_mutation = match &object {
                            crate::object_model::HostObject::Range(range)
                                if matches!(
                                    lower.as_str(),
                                    "value" | "value2" | "formula" | "formula2"
                                ) =>
                            {
                                Some((range.sheet.clone(), range.primary()))
                            }
                            _ => None,
                        };
                        let prev = self.model.enter_dict_slot(id);
                        let result = crate::object_model::set_member(
                            &mut self.model,
                            &mut object,
                            &lower,
                            value,
                        )
                        .map_err(map_object_error);
                        self.model.leave_dict_slot(prev);
                        self.model.put_object(id, object);
                        result?;
                        if let Some((sheet, range)) = range_mutation {
                            self.notify_sheet_change(&sheet, range)?;
                        }
                        Ok(Value::Empty)
                    }
                    _ => Err(RuntimeError::vba_error(error_number::INVALID_CALL)),
                }
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let id = *id;
                let module_idx = match self.objects.get(id) {
                    Some(ObjectSlot::Class(instance)) => instance.module_idx,
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                let field_info = match self.objects.get(id) {
                    Some(ObjectSlot::Class(instance)) => instance.fields.get(&lower).map(|cell| {
                        (
                            Rc::clone(cell),
                            instance
                                .field_types
                                .get(&lower)
                                .cloned()
                                .unwrap_or(VbaType::Variant),
                            instance
                                .field_visibility
                                .get(&lower)
                                .copied()
                                .unwrap_or(Visibility::Private),
                        )
                    }),
                    _ => None,
                };
                let group = self.class_method_group_with_implements(module_idx, &lower);
                let make_prepared = |values: &[Value]| -> Vec<PreparedArg> {
                    values
                        .iter()
                        .map(|value| PreparedArg {
                            name: None,
                            value: Some(value.clone()),
                            lvalue: None,
                            span: Span::new(0, 0, 1, 1, 1, 1),
                        })
                        .collect()
                };
                match call_type {
                    2 => {
                        if extra.is_empty()
                            && let Some((cell, _, visibility)) = &field_info
                        {
                            if *visibility == Visibility::Private {
                                return Err(RuntimeError::vba(
                                    error_number::OBJECT_UNSUPPORTED,
                                    format!("member '{proc_name}' is private"),
                                ));
                            }
                            return Ok(cell.borrow().clone());
                        }
                        if let Some(group) = group {
                            let index = group.getter().or_else(|| group.function()).or_else(|| {
                                if extra.is_empty() {
                                    None
                                } else {
                                    group.getter().or_else(|| group.function())
                                }
                            });
                            if let Some(index) = index {
                                let proc = self.program.procedures[index].clone();
                                if proc.visibility == Visibility::Private {
                                    return Err(RuntimeError::vba(
                                        error_number::OBJECT_UNSUPPORTED,
                                        format!("member '{proc_name}' is private"),
                                    ));
                                }
                                return self.invoke_procedure(
                                    index,
                                    &make_prepared(extra),
                                    Some(ObjectRef::Class(id)),
                                );
                            }
                        }
                        if let Some((cell, _, visibility)) = &field_info {
                            if *visibility == Visibility::Private {
                                return Err(RuntimeError::vba(
                                    error_number::OBJECT_UNSUPPORTED,
                                    format!("member '{proc_name}' is private"),
                                ));
                            }
                            return self.apply_values_call(&cell.borrow().clone(), extra);
                        }
                        Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("object has no property or field '{proc_name}'"),
                        ))
                    }
                    1 => {
                        if let Some(group) = group {
                            let index = group
                                .function()
                                .or_else(|| group.sub())
                                .or_else(|| group.getter());
                            if let Some(index) = index {
                                let proc = self.program.procedures[index].clone();
                                if proc.visibility == Visibility::Private {
                                    return Err(RuntimeError::vba(
                                        error_number::OBJECT_UNSUPPORTED,
                                        format!("member '{proc_name}' is private"),
                                    ));
                                }
                                return self.invoke_procedure(
                                    index,
                                    &make_prepared(extra),
                                    Some(ObjectRef::Class(id)),
                                );
                            }
                        }
                        Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("object has no method '{proc_name}'"),
                        ))
                    }
                    4 | 8 => {
                        if let Some(group) = group {
                            let index = if call_type == 8 {
                                group.setter().or_else(|| group.letter())
                            } else {
                                group.letter().or_else(|| group.setter())
                            };
                            if let Some(index) = index {
                                let proc = self.program.procedures[index].clone();
                                if proc.visibility == Visibility::Private {
                                    return Err(RuntimeError::vba(
                                        error_number::OBJECT_UNSUPPORTED,
                                        format!("member '{proc_name}' is private"),
                                    ));
                                }
                                return self.invoke_procedure(
                                    index,
                                    &make_prepared(extra),
                                    Some(ObjectRef::Class(id)),
                                );
                            }
                        }
                        let Some((cell, ty, visibility)) = field_info else {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("object has no writable member '{proc_name}'"),
                            ));
                        };
                        if visibility == Visibility::Private {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("member '{proc_name}' is private"),
                            ));
                        }
                        let Some(value) = extra.first() else {
                            return Err(RuntimeError::vba(
                                error_number::ARGUMENT_NOT_OPTIONAL,
                                format!("CallByName {proc_name} requires a value argument"),
                            ));
                        };
                        // `args` holds the second handle.
                        let value = self.own_value(value.clone(), 2)?;
                        let stored = self.convert_assignment_value(value, &ty, call_type == 8)?;
                        *cell.borrow_mut() = stored.clone();
                        if call_type == 8 {
                            // Event sinks bind module-level variables only; class
                            // fields do not carry sink state.
                        }
                        Ok(Value::Empty)
                    }
                    _ => Err(RuntimeError::vba_error(error_number::INVALID_CALL)),
                }
            }
            Value::Object(Some(ObjectRef::Collection(id))) => {
                let id = *id;
                match call_type {
                    2 | 1 => match lower.as_str() {
                        "count" if extra.is_empty() => {
                            let Some(ObjectSlot::Collection(collection)) = self.objects.get(id)
                            else {
                                return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                            };
                            Ok(Value::Long(collection.len() as i32))
                        }
                        "item" => {
                            if extra.len() != 1 {
                                return Err(RuntimeError::vba_error(
                                    error_number::WRONG_ARGUMENT_COUNT,
                                ));
                            }
                            self.collection_get(id, &extra[0])
                        }
                        _ => Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("Collection has no member '{proc_name}'"),
                        )),
                    },
                    4 | 8 => Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("Collection member '{proc_name}' is not assignable"),
                    )),
                    _ => Err(RuntimeError::vba_error(error_number::INVALID_CALL)),
                }
            }
            Value::Object(Some(ObjectRef::Err)) => match (call_type, lower.as_str()) {
                (2, "number") => Ok(Value::Long(self.err.number)),
                (2, "description") => Ok(Value::String(self.err.description.clone())),
                (2, "source") => Ok(Value::String(self.err.source.clone())),
                (1, "clear") if extra.is_empty() => {
                    self.err = ErrState::default();
                    Ok(Value::Empty)
                }
                _ => Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("Err object has no callable member '{proc_name}'"),
                )),
            },
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                "CallByName requires an object",
            )),
        }
    }

    fn apply_values_call(&mut self, value: &Value, args: &[Value]) -> Result<Value, RuntimeError> {
        match value {
            Value::Array(array) => {
                let indices: Vec<i32> = args
                    .iter()
                    .map(|value| {
                        value
                            .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
                            .map(|number| number as i32)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(array.borrow().get(&indices)?)
            }
            Value::Object(Some(ObjectRef::Collection(id))) => {
                if args.len() != 1 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.collection_get(*id, &args[0])
            }
            _ => Err(RuntimeError::vba_error(error_number::OBJECT_UNSUPPORTED)),
        }
    }

    pub(super) fn dispatch_builtin(
        &mut self,
        frame: &Frame,
        original: &str,
        lower: &str,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let compare = self.compare_mode(frame);
        crate::stdlib::dispatch_builtin(self, original, lower, args, span, compare)
    }

    pub(crate) fn class_name(&self, id: usize) -> Option<String> {
        match self.objects.get(id) {
            Some(ObjectSlot::Class(instance)) => Some(instance.class_name.clone()),
            _ => None,
        }
    }

    pub(crate) fn reseed_rng(&mut self, seed: u64) {
        self.rng.reseed(seed);
    }

    pub(crate) fn rng_next_single(&mut self) -> f32 {
        self.rng.next_single()
    }

    pub(crate) fn rng_last(&self) -> f32 {
        self.rng.last()
    }

    pub(crate) fn rng_negative_seed(&mut self, value: f32) -> f32 {
        self.rng.negative_seed(value)
    }
}
