use super::{
    CallArg, ObjectError, ObjectModelState, Value, VbaArray, VbaType, XmlHttpState, arg_string,
    bind_args, error_number, method_unsupported, value_to_i64, value_to_string, value_truthy,
};

pub(super) fn get_xmlhttp_member(http: &XmlHttpState, lower: &str) -> Result<Value, ObjectError> {
    match lower {
        "readystate" => Ok(Value::Long(if http.status > 0 { 4 } else { 0 })),
        "status" => Ok(Value::Long(i32::from(http.status))),
        "statustext" => Ok(Value::String(if http.status == 0 {
            String::new()
        } else if http.status_text.is_empty() {
            default_status_text(http.status).to_string()
        } else {
            http.status_text.clone()
        })),
        "responsetext" => Ok(Value::String(
            String::from_utf8_lossy(&http.response_body).into_owned(),
        )),
        "responsebody" => Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
            VbaArray::from_elements(
                http.response_body
                    .iter()
                    .map(|byte| Value::Byte(*byte))
                    .collect(),
                VbaType::Byte,
            ),
        )))),
        "responsexml" => Err(ObjectError::unsupported(
            "XMLHTTP.responseXML",
            "XML DOM parsing is not modelled; use responseText",
        )),
        "timeout" => Ok(Value::Long(http.timeout_ms.unwrap_or(0) as i32)),
        _ => Err(method_unsupported("XMLHTTP", lower)),
    }
}

pub(super) fn set_xmlhttp_member(
    http: &mut XmlHttpState,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    match lower {
        "timeout" => {
            let timeout = value_to_i64(value)?;
            if timeout < 0 {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "Timeout must be non-negative".to_string(),
                });
            }
            http.timeout_ms = if timeout == 0 {
                None
            } else {
                Some(timeout as u64)
            };
            Ok(())
        }
        _ => Err(method_unsupported("XMLHTTP", lower)),
    }
}

fn default_status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "",
    }
}

pub(super) fn call_xmlhttp(
    _state: &mut ObjectModelState,
    http: &mut XmlHttpState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        Some("open") => {
            let bound = bind_args(
                "XMLHTTP.Open",
                &["Method", "Url", "Async", "User", "Password"],
                2,
                args,
            )?;
            let method = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Open requires Method".to_string(),
            })?)?;
            let url = value_to_string(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Open requires Url".to_string(),
            })?)?;
            if let Some(async_flag) = bound[2].as_ref() {
                let _ = value_truthy(async_flag)?;
                // Synchronous execution is emulated by suspending capability
                // requests; async flag is accepted for parity.
            }
            if bound[3].is_some() || bound[4].is_some() {
                return Err(ObjectError::Denied {
                    code: "vba.sandbox.credentials_blocked",
                    construct: "XMLHTTP.Open User/Password".to_string(),
                    detail: "embedded credentials are blocked by the sandbox; host transport manages auth".to_string(),
                });
            }
            http.method = method.to_ascii_uppercase();
            http.url = url;
            Ok(Value::Empty)
        }
        Some("setrequestheader") => {
            let bound = bind_args("XMLHTTP.setRequestHeader", &["Header", "Value"], 2, args)?;
            let header = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "setRequestHeader requires Header".to_string(),
            })?)?;
            let value = value_to_string(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "setRequestHeader requires Value".to_string(),
            })?)?;
            if http.headers.len() >= crate::capability::MAX_HTTP_HEADERS
                && !http
                    .headers
                    .keys()
                    .any(|existing| existing.eq_ignore_ascii_case(&header))
            {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "too many request headers".to_string(),
                });
            }
            http.headers.insert(header, value);
            Ok(Value::Empty)
        }
        Some("send") => {
            // Intercepted by the interpreter so the request can suspend.
            Err(ObjectError::Unsupported {
                code: "vba.object.xmlhttp_requires_interpreter",
                feature: "XMLHTTP.send".to_string(),
                detail: "XMLHTTP.send must be dispatched through the network capability bridge"
                    .to_string(),
            })
        }
        Some("abort") => {
            http.response_body.clear();
            http.status = 0;
            Ok(Value::Empty)
        }
        Some("getresponseheader") => {
            let header = arg_string(args, "getResponseHeader", &["Header"], 0)?;
            let value = http
                .response_headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&header))
                .map(|(_, value)| value.clone())
                .unwrap_or_default();
            Ok(Value::String(value))
        }
        Some("getallresponseheaders") => {
            let mut text = String::new();
            for (name, value) in &http.response_headers {
                text.push_str(name);
                text.push_str(": ");
                text.push_str(value);
                text.push_str("\r\n");
            }
            Ok(Value::String(text))
        }
        Some("waitforsponse" | "setoption") => Ok(Value::Empty),
        Some(other) => Err(method_unsupported("XMLHTTP", other)),
        None => Err(method_unsupported("XMLHTTP", "default")),
    }
}

pub(super) fn call_clipboard_object(
    _state: &mut ObjectModelState,
    name: Option<&str>,
    _args: &[CallArg],
) -> Result<Value, ObjectError> {
    // Clipboard capability calls are dispatched by the interpreter (they may
    // suspend on host response). Direct host-object dispatch is unsupported.
    Err(ObjectError::Unsupported {
        code: "vba.object.clipboard_requires_interpreter",
        feature: format!("Clipboard.{}", name.unwrap_or("default")),
        detail: "clipboard operations must be dispatched through the capability bridge".to_string(),
    })
}
