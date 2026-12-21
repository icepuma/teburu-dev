use super::{
    Interpreter, Rc, RefCell, RuntimeError, Value, VbaArray, VbaType, error_number, stack,
};

impl Interpreter {
    pub(super) fn form_name_from_value(
        &mut self,
        value: Option<&Value>,
    ) -> Result<String, RuntimeError> {
        let Some(value) = value else {
            return Err(RuntimeError::vba(
                error_number::ARGUMENT_NOT_OPTIONAL,
                "form name is required".to_string(),
            ));
        };
        if let Some(id) = Self::host_object_from_value(value)
            && let Some(crate::object_model::HostObject::Form { name }) = self.model.object(id)
        {
            return Ok(name.clone());
        }
        if let Value::String(text) = value {
            return Ok(text.clone());
        }
        Err(RuntimeError::vba(
            error_number::TYPE_MISMATCH,
            "expected a UserForm object".to_string(),
        ))
    }

    fn invoke_form_handler(&mut self, form: &str, handler: &str) -> Result<(), RuntimeError> {
        if let Ok(proc_index) = self.program.find_run_procedure(Some(form), handler) {
            self.with_stack(stack::HOST_CALL, |this| {
                this.invoke_procedure(proc_index, &[], None)
            })?;
        }
        Ok(())
    }

    pub(crate) fn load_form(&mut self, form: &str) -> Result<(), RuntimeError> {
        if self.model.form(form).is_none() {
            return Err(RuntimeError::vba(9, format!("UserForm '{form}' not found")));
        }
        let initialized = self
            .model
            .form_state(form)
            .is_some_and(|state| state.initialized);
        if !initialized {
            self.invoke_form_handler(form, "UserForm_Initialize")?;
            self.model.form_state_mut(form).initialized = true;
        }
        Ok(())
    }

    pub(crate) fn unload_form(&mut self, form: &str) -> Result<(), RuntimeError> {
        let initialized = self
            .model
            .form_state(form)
            .is_some_and(|state| state.initialized);
        if initialized {
            self.invoke_form_handler(form, "UserForm_Terminate")?;
        }
        let state = self.model.form_state_mut(form);
        state.initialized = false;
        state.visible = false;
        state.values.clear();
        Ok(())
    }

    pub(super) fn call_form_show(&mut self, form: &str) -> Result<Value, RuntimeError> {
        let Some(spec) = self.model.form_spec(form) else {
            return Err(RuntimeError::vba(9, format!("UserForm '{form}' not found")));
        };
        self.load_form(form)?;
        self.model.form_state_mut(form).visible = true;
        let response = self.bridge_form_show(form, spec)?;
        let (_, changed) =
            self.model
                .apply_form_response(form, &response)
                .map_err(|(code, message)| RuntimeError::Unsupported {
                    code,
                    feature: format!("UserForm.{form}"),
                    detail: message,
                })?;
        if !response.cancelled {
            for field in changed {
                self.invoke_form_handler(form, &format!("{field}_Change"))?;
            }
            self.invoke_form_handler(form, "UserForm_Click")?;
        }
        Ok(Value::Empty)
    }

    pub(super) fn call_clipboard_method(
        &mut self,
        method: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        use crate::capability::{CapabilityResult, ClipboardData, ClipboardOperation};
        let lower = method.to_ascii_lowercase();
        let result = match lower.as_str() {
            "gettext" | "getfromclipboard" => {
                self.bridge_clipboard(ClipboardOperation::ReadText)?
            }
            "settext" => {
                let text = match args.first().and_then(|arg| arg.value.as_ref()) {
                    Some(value) => value.to_vba_string().map_err(RuntimeError::from)?,
                    None => String::new(),
                };
                self.bridge_clipboard(ClipboardOperation::WriteText(text))?
            }
            "putinclipboard" => self.bridge_clipboard(ClipboardOperation::ReadText)?,
            "getdata" => self.bridge_clipboard(ClipboardOperation::ReadBytes)?,
            "setdata" => {
                let value = args.first().and_then(|arg| arg.value.as_ref());
                let bytes = match value {
                    Some(Value::String(text)) => text.as_bytes().to_vec(),
                    Some(Value::Array(_)) => crate::object_model::array_to_bytes(
                        args.first()
                            .and_then(|arg| arg.value.as_ref())
                            .unwrap_or(&Value::Empty),
                    )
                    .map_err(crate::object_model::ObjectError::into_runtime)?,
                    Some(other) => other
                        .to_vba_string()
                        .map_err(RuntimeError::from)?
                        .into_bytes(),
                    None => Vec::new(),
                };
                self.bridge_clipboard(ClipboardOperation::WriteBytes(bytes))?
            }
            "clear" => self.bridge_clipboard(ClipboardOperation::WriteText(String::new()))?,
            _ => {
                return Err(RuntimeError::Unsupported {
                    code: "vba.object.unsupported_member",
                    feature: format!("Clipboard.{method}"),
                    detail: "Clipboard method is not supported by the sandbox bridge".to_string(),
                });
            }
        };
        match result {
            CapabilityResult::Clipboard(ClipboardData { text, bytes }) => match lower.as_str() {
                "gettext" | "getfromclipboard" | "putinclipboard" => {
                    Ok(Value::String(text.unwrap_or_default()))
                }
                "getdata" => {
                    if let Some(bytes) = bytes {
                        let elements: Vec<Value> = bytes.into_iter().map(Value::Byte).collect();
                        Ok(Value::Array(Rc::new(RefCell::new(
                            VbaArray::from_elements(elements, VbaType::Byte),
                        ))))
                    } else {
                        Ok(Value::Empty)
                    }
                }
                _ => Ok(Value::Empty),
            },
            CapabilityResult::Denied { code, detail } => Err(RuntimeError::Denied {
                code: "vba.capability.clipboard_denied",
                construct: "Clipboard".to_string(),
                detail: format!("{code}: {detail}"),
            }),
            CapabilityResult::Timeout { detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.timeout",
                feature: "Clipboard".to_string(),
                detail,
            }),
            _ => Ok(Value::Empty),
        }
    }
}
