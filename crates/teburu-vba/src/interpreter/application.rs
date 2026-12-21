use super::{
    Interpreter, ObjectRef, PreparedArg, Rc, RefCell, RuntimeError, Span, Value, VbaType,
    error_number, stack,
};

impl Interpreter {
    /// Creates a sandbox-safe host object through the allowlisted factory
    /// registry or a host-provided `HostObject` capability.
    pub(crate) fn create_host_object(
        &mut self,
        prog_id: &str,
        args: &[Value],
    ) -> Result<Value, RuntimeError> {
        use crate::object_model::{AdoStreamState, DictionaryState, HostObject, XmlHttpState};
        let lower = prog_id.trim().to_ascii_lowercase();
        let factory_allowed = self.allowed_factories.contains(&lower);
        let object = match (lower.as_str(), factory_allowed) {
            ("scripting.dictionary", true) => HostObject::Dictionary(DictionaryState::default()),
            ("scripting.filesystemobject", true) => HostObject::FileSystemObject,
            ("adodb.stream", true) => HostObject::AdoStream(AdoStreamState::default()),
            (
                "msxml2.xmlhttp"
                | "msxml2.xmlhttp.6.0"
                | "msxml2.serverxmlhttp"
                | "msxml2.serverxmlhttp.6.0"
                | "winhttp.winhttprequest"
                | "winhttp.winhttprequest.5.1",
                true,
            ) => HostObject::XmlHttp(XmlHttpState::new(prog_id)),
            (
                "teburu.clipboard" | "clipboard" | "new:{1c3b4210-f441-11ce-b9ea-00aa006b1a69}",
                true,
            ) => HostObject::ClipboardObject,
            _ => {
                // Host-registered external object capability.
                let arguments: Vec<String> = args
                    .iter()
                    .map(|value| value.to_vba_string().unwrap_or_default())
                    .collect();
                let policy = crate::capability::CapabilityPolicy::allow([prog_id]);
                let description = format!("host object factory '{prog_id}'");
                match self.bridge_capability(
                    crate::capability::CapabilityKind::HostObject(
                        crate::capability::HostObjectRequest {
                            prog_id: prog_id.to_string(),
                            arguments,
                        },
                    ),
                    policy,
                    &description,
                )? {
                    crate::capability::CapabilityResult::HostObject { handle, properties } => {
                        HostObject::External {
                            prog_id: prog_id.to_string(),
                            handle,
                            properties,
                        }
                    }
                    crate::capability::CapabilityResult::Denied { code, detail } => {
                        return Err(RuntimeError::Denied {
                            code: "vba.sandbox.createobject_blocked",
                            construct: format!("CreateObject(\"{prog_id}\")"),
                            detail: format!(
                                "ProgID '{prog_id}' is not in the sandbox host-object allowlist ({code}: {detail})"
                            ),
                        });
                    }
                    crate::capability::CapabilityResult::Timeout { detail } => {
                        return Err(RuntimeError::Unsupported {
                            code: "vba.capability.timeout",
                            feature: format!("CreateObject({prog_id})"),
                            detail,
                        });
                    }
                    crate::capability::CapabilityResult::Failed { detail } => {
                        return Err(RuntimeError::Unsupported {
                            code: "vba.capability.factory_failed",
                            feature: format!("CreateObject({prog_id})"),
                            detail,
                        });
                    }
                    _ => {
                        return Err(RuntimeError::Unsupported {
                            code: "vba.capability.reply_mismatch",
                            feature: format!("CreateObject({prog_id})"),
                            detail: "host returned a non-host-object capability result".to_string(),
                        });
                    }
                }
            }
        };
        let count = self.model.count_creation();
        if count > 1024 {
            return Err(RuntimeError::vba(
                error_number::OUT_OF_MEMORY,
                "host object creation limit exceeded",
            ));
        }
        let index = self.model.alloc(object);
        Ok(Value::Object(Some(ObjectRef::HostObject(index))))
    }

    #[inline(never)]
    pub(super) fn call_application_run(
        &mut self,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        use crate::object_model::CallArg;
        if args.is_empty() {
            return Err(RuntimeError::vba(
                error_number::WRONG_ARGUMENT_COUNT,
                "Application.Run requires a macro name",
            ));
        }
        let macro_name = match args[0].value.as_ref() {
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_vba_string().map_err(RuntimeError::from)?,
            None => {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    "Application.Run macro name is missing",
                ));
            }
        };
        let (qualifier, name) = match macro_name.split_once('.') {
            Some((module, name)) => (Some(module.trim_matches('\'')), name),
            None => (None, macro_name.as_str()),
        };
        let proc_index = self.program.find_run_procedure(qualifier, name)?;
        let prepared: Vec<PreparedArg> = args[1..]
            .iter()
            .map(|arg| PreparedArg {
                name: arg.name.clone(),
                value: Some(arg.value.clone().unwrap_or(Value::Missing)),
                lvalue: None,
                span: Span::new(0, 0, 1, 1, 1, 1),
            })
            .collect();
        let _ = CallArg::omitted;
        self.with_stack(stack::HOST_CALL, |this| {
            this.invoke_procedure(proc_index, &prepared, None)
        })
    }

    pub(super) fn call_application_picker(
        &mut self,
        lower: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        let mode = if lower == "getsaveasfilename" {
            crate::capability::FilePickerMode::Save
        } else {
            crate::capability::FilePickerMode::Open
        };
        let title = args
            .iter()
            .find(|arg| {
                arg.name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case("Title"))
            })
            .or_else(|| {
                if mode == crate::capability::FilePickerMode::Save {
                    args.get(1)
                } else {
                    args.get(2)
                }
            })
            .and_then(|arg| arg.value.as_ref())
            .map(|value| value.to_vba_string().unwrap_or_default())
            .unwrap_or_default();
        let multi_select = args
            .iter()
            .find(|arg| {
                arg.name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case("MultiSelect"))
            })
            .or_else(|| {
                if mode == crate::capability::FilePickerMode::Save {
                    None
                } else {
                    args.get(4)
                }
            })
            .and_then(|arg| arg.value.as_ref())
            .and_then(|value| value.to_bool().ok())
            .unwrap_or(false);
        let request = crate::capability::FilePickerRequest {
            mode,
            title,
            initial_dir: None,
            media_types: Vec::new(),
            multi_select,
            max_bytes: Some(8 * 1024 * 1024),
        };
        match self.bridge_file_picker(request)? {
            crate::capability::CapabilityResult::FilePicker(selected) => {
                if mode == crate::capability::FilePickerMode::Open && multi_select {
                    let values: Vec<Value> = selected.into_iter().map(Value::String).collect();
                    Ok(crate::value::VbaArray::from_elements(
                        values,
                        VbaType::Variant,
                    ))
                    .map(|array| Value::Array(Rc::new(RefCell::new(array))))
                } else if let Some(first) = selected.into_iter().next() {
                    Ok(Value::String(first))
                } else if mode == crate::capability::FilePickerMode::Open {
                    Ok(Value::Bool(false))
                } else {
                    Ok(Value::String(String::new()))
                }
            }
            crate::capability::CapabilityResult::Cancelled => {
                if mode == crate::capability::FilePickerMode::Open {
                    Ok(Value::Bool(false))
                } else {
                    Ok(Value::String(String::new()))
                }
            }
            crate::capability::CapabilityResult::Denied { code, detail } => {
                Err(RuntimeError::Denied {
                    code: "vba.capability.picker_denied",
                    construct: "Application file picker".to_string(),
                    detail: format!("{code}: {detail}"),
                })
            }
            crate::capability::CapabilityResult::Timeout { detail } => {
                Err(RuntimeError::Unsupported {
                    code: "vba.capability.timeout",
                    feature: "file picker".to_string(),
                    detail,
                })
            }
            crate::capability::CapabilityResult::Failed { detail } => {
                Err(RuntimeError::Unsupported {
                    code: "vba.capability.picker_failed",
                    feature: "file picker".to_string(),
                    detail,
                })
            }
            _ => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: "file picker".to_string(),
                detail: "host returned a non-picker capability result".to_string(),
            }),
        }
    }

    pub(super) fn call_application_range_set(
        &mut self,
        lower: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        use crate::object_model::{HostObject, RangeAxis, RangeObject};
        let mut ranges: Vec<(String, Vec<teburu_core::RangeRef>)> = Vec::new();
        for arg in args {
            let Some(id) = arg.value.as_ref().and_then(Self::host_object_from_value) else {
                return Err(RuntimeError::vba(
                    error_number::TYPE_MISMATCH,
                    format!("Application.{lower} arguments must be Range objects"),
                ));
            };
            match self.model.object(id).cloned() {
                Some(HostObject::Range(range)) => {
                    ranges.push((range.sheet.clone(), range.areas.clone()));
                }
                _ => {
                    return Err(RuntimeError::vba(
                        error_number::TYPE_MISMATCH,
                        format!("Application.{lower} arguments must be Range objects"),
                    ));
                }
            }
        }
        if ranges.len() < 2 {
            return Err(RuntimeError::vba(
                error_number::WRONG_ARGUMENT_COUNT,
                format!("Application.{lower} requires at least two ranges"),
            ));
        }
        let sheet = ranges[0].0.clone();
        if ranges.iter().any(|(candidate, _)| *candidate != sheet) {
            return Err(RuntimeError::vba(
                1004,
                "ranges on different worksheets cannot be combined".to_string(),
            ));
        }
        if lower == "union" {
            let areas: Vec<teburu_core::RangeRef> =
                ranges.into_iter().flat_map(|(_, areas)| areas).collect();
            let index = self.model.alloc(HostObject::Range(RangeObject {
                sheet,
                areas,
                axis: RangeAxis::None,
            }));
            return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
        }
        // Intersect: intersect primary areas sequentially.
        let mut current = ranges[0].1[0];
        for (_, areas) in &ranges[1..] {
            let other = areas[0];
            let top = current.top_left().row().max(other.top_left().row());
            let left = current.top_left().col().max(other.top_left().col());
            let bottom = current.bottom_right().row().min(other.bottom_right().row());
            let right = current.bottom_right().col().min(other.bottom_right().col());
            if top > bottom || left > right {
                return Ok(Value::Object(None));
            }
            let start = teburu_core::CellAddr::new(top, left)
                .map_err(|err| RuntimeError::vba(1004, err.to_string()))?;
            let end = teburu_core::CellAddr::new(bottom, right)
                .map_err(|err| RuntimeError::vba(1004, err.to_string()))?;
            current = teburu_core::RangeRef::from_addrs(start, end)
                .map_err(|err| RuntimeError::vba(1004, err.to_string()))?;
        }
        let index = self
            .model
            .alloc(HostObject::Range(RangeObject::new(&sheet, current)));
        Ok(Value::Object(Some(ObjectRef::HostObject(index))))
    }
}
