use super::{
    CollectionEntry, ErrState, Frame, Interpreter, ObjectRef, ObjectSlot, RuntimeError, Span,
    Value, error_number, vba_error_description,
};

impl Interpreter {
    pub(super) fn err_object_call(
        &mut self,
        frame: &mut Frame,
        name: &str,
        args: &[crate::ast::Arg],
    ) -> Result<Value, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "clear" => {
                if !args.is_empty() {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.err = ErrState::default();
                Ok(Value::Empty)
            }
            "raise" => {
                let values = self.eval_builtin_args(frame, args)?;
                if values.is_empty() || values.len() > 5 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                let number =
                    values[0].to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
                let source = match values.get(1) {
                    Some(Value::Empty | Value::Missing) | None => None,
                    Some(value) => {
                        let text = value.to_vba_string()?;
                        if text.is_empty() { None } else { Some(text) }
                    }
                };
                let description = match values.get(2) {
                    Some(Value::Empty | Value::Missing) | None => None,
                    Some(value) => {
                        let text = value.to_vba_string()?;
                        if text.is_empty() { None } else { Some(text) }
                    }
                };
                if let Some(help_file) = values.get(3) {
                    self.err.help_file = help_file.to_vba_string()?;
                }
                if let Some(help_context) = values.get(4) {
                    self.err.help_context = help_context
                        .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))?
                        as i32;
                }
                Err(RuntimeError::Vba {
                    number,
                    description: description.unwrap_or_else(|| vba_error_description(number)),
                    source,
                })
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("Err object has no method '{name}'"),
            )),
        }
    }

    pub(super) fn collection_call(
        &mut self,
        frame: &mut Frame,
        id: usize,
        name: &str,
        args: &[crate::ast::Arg],
    ) -> Result<Value, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        let values = self.eval_builtin_args(frame, args)?;
        match lower.as_str() {
            "item" => {
                if values.len() != 1 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.collection_get(id, &values[0])
            }
            "add" => {
                if values.is_empty() || values.len() > 4 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.collection_add(id, &values)
            }
            "remove" => {
                if values.len() != 1 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                let position = self.collection_position(id, &values[0])?;
                let Some(ObjectSlot::Collection(collection)) = self.objects.get_mut(id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                collection.entries.remove(position);
                Ok(Value::Empty)
            }
            "count" => {
                if !values.is_empty() {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                let Some(ObjectSlot::Collection(collection)) = self.objects.get(id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                Ok(Value::Long(collection.entries.len() as i32))
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("Collection has no method '{name}'"),
            )),
        }
    }

    fn collection_position(&self, id: usize, key: &Value) -> Result<usize, RuntimeError> {
        let Some(ObjectSlot::Collection(collection)) = self.objects.get(id) else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        if let Value::String(text) = key {
            let lower = text.to_lowercase();
            collection
                .entries
                .iter()
                .position(|entry| {
                    entry
                        .key
                        .as_ref()
                        .is_some_and(|key| key.to_lowercase() == lower)
                })
                .ok_or_else(|| {
                    RuntimeError::vba(
                        error_number::SUBSCRIPT_OUT_OF_RANGE,
                        format!("Collection key '{text}' not found"),
                    )
                })
        } else {
            let index = key.to_rounded_i64(1, i128::from(i32::MAX))?;
            if index <= 0 || (index as usize) > collection.entries.len() {
                return Err(RuntimeError::vba_error(
                    error_number::SUBSCRIPT_OUT_OF_RANGE,
                ));
            }
            Ok(index as usize - 1)
        }
    }

    pub(super) fn collection_get(&self, id: usize, key: &Value) -> Result<Value, RuntimeError> {
        let position = self.collection_position(id, key)?;
        let Some(ObjectSlot::Collection(collection)) = self.objects.get(id) else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        Ok(collection.entries[position].item.clone())
    }

    fn collection_add(&mut self, id: usize, values: &[Value]) -> Result<Value, RuntimeError> {
        let item = values[0].clone();
        let key = match values.get(1) {
            Some(Value::Empty | Value::Missing) | None => None,
            Some(value) => {
                let text = value.to_vba_string()?;
                if text.is_empty() { None } else { Some(text) }
            }
        };
        if let Some(key) = &key
            && let Some(ObjectSlot::Collection(collection)) = self.objects.get(id)
            && collection.entries.iter().any(|entry| {
                entry
                    .key
                    .as_ref()
                    .is_some_and(|k| k.eq_ignore_ascii_case(key))
            })
        {
            return Err(RuntimeError::vba_error(error_number::COLLECTION_KEY_EXISTS));
        }
        let len = match self.objects.get(id) {
            Some(ObjectSlot::Collection(collection)) => collection.entries.len(),
            _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
        };
        let mut insert_at = len;
        if let Some(before) = values.get(2) {
            if !matches!(before, Value::Empty | Value::Missing) {
                insert_at = self.collection_position(id, before)?;
            }
        } else if let Some(after) = values.get(3)
            && !matches!(after, Value::Empty | Value::Missing)
        {
            insert_at = self.collection_position(id, after)? + 1;
        }
        if len >= self.limits.max_collection_items {
            return Err(RuntimeError::Unsupported {
                code: "vba.runtime.collection_limit_exceeded",
                feature: "Collection".to_string(),
                detail: format!(
                    "Collection exceeds limit {}",
                    self.limits.max_collection_items
                ),
            });
        }
        let Some(ObjectSlot::Collection(collection)) = self.objects.get_mut(id) else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        collection.entries.insert(
            insert_at.min(collection.entries.len()),
            CollectionEntry { key, item },
        );
        Ok(Value::Empty)
    }

    pub(super) fn apply_value_call(
        &mut self,
        frame: &mut Frame,
        value: &Value,
        args: &[crate::ast::Arg],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match value {
            Value::Array(array) => {
                let indices = self.eval_index_args(frame, args)?;
                let array_ref = array.borrow();
                Ok(array_ref.get(&indices)?)
            }
            Value::Object(Some(ObjectRef::Collection(id))) => {
                let values = self.eval_builtin_args(frame, args)?;
                if values.len() != 1 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.collection_get(*id, &values[0])
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let module_idx = match self.objects.get(*id) {
                    Some(ObjectSlot::Class(instance)) => instance.module_idx,
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                if let Some(getter) = self.default_property_getter(module_idx) {
                    let prepared = self.prepare_args(frame, args)?;
                    return self.invoke_procedure(getter, &prepared, Some(ObjectRef::Class(*id)));
                }
                let _ = span;
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    "object has no default property",
                ))
            }
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_host_object",
                feature: host.clone(),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let id = *id;
                let call_args = self.eval_call_args(frame, args)?;
                let _ = span;
                self.call_host_object_method(id, None, &call_args)
            }
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Error(_) => Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "error value cannot be called",
            )),
            _ => Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "value is not callable",
            )),
        }
    }
}
