use super::{Interpreter, ObjectRef, RuntimeError, Value, error_number};

impl Interpreter {
    pub(crate) fn http_fetch(
        &mut self,
        request: crate::capability::HttpRequest,
    ) -> Result<crate::capability::HttpResponse, RuntimeError> {
        let timeout_ms = request
            .timeout_ms
            .unwrap_or(crate::network::DEFAULT_TIMEOUT_MS);
        let policy = crate::capability::CapabilityPolicy {
            allowlist: Vec::new(),
            require_consent: false,
            max_bytes: Some(crate::network::DEFAULT_MAX_RESPONSE_BYTES),
            timeout_ms: Some(timeout_ms),
            allow_redirects: true,
            max_redirects: crate::network::DEFAULT_MAX_REDIRECTS,
        };
        let description = format!("{} {}", request.method, request.url);
        match self.bridge_capability(
            crate::capability::CapabilityKind::Http(request),
            policy,
            &description,
        )? {
            crate::capability::CapabilityResult::Http(response) => Ok(response),
            crate::capability::CapabilityResult::Denied { code, detail } => {
                Err(RuntimeError::Denied {
                    code: "vba.capability.http_denied",
                    construct: "HTTP request".to_string(),
                    detail: format!("{code}: {detail}"),
                })
            }
            crate::capability::CapabilityResult::Timeout { detail } => {
                Err(RuntimeError::Unsupported {
                    code: "vba.network.timeout",
                    feature: "HTTP request".to_string(),
                    detail,
                })
            }
            crate::capability::CapabilityResult::Failed { detail } => {
                Err(RuntimeError::Unsupported {
                    code: "vba.network.transport_failed",
                    feature: "HTTP request".to_string(),
                    detail,
                })
            }
            crate::capability::CapabilityResult::Cancelled => {
                Err(RuntimeError::vba(1004, "HTTP request was cancelled"))
            }
            _ => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: "HTTP request".to_string(),
                detail: "host returned a non-HTTP capability result".to_string(),
            }),
        }
    }

    fn vfs_call_for_host(
        &mut self,
        operation: crate::capability::VfsOperation,
    ) -> Result<crate::capability::VfsResult, RuntimeError> {
        self.vfs_call(operation, "FileSystemObject")
    }

    pub(super) fn call_text_stream_close(
        &mut self,
        object: &mut crate::object_model::HostObject,
    ) -> Result<Value, RuntimeError> {
        let crate::object_model::HostObject::TextStream(stream) = object else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        if stream.closed {
            return Ok(Value::Empty);
        }
        if stream.dirty && stream.mode != 1 {
            let result = self.vfs_call_for_host(crate::capability::VfsOperation::Write {
                path: stream.path.clone(),
                data: stream.content.clone(),
            })?;
            if !matches!(result, crate::capability::VfsResult::Written(_)) {
                return Err(RuntimeError::vba(57, "TextStream flush failed"));
            }
            stream.dirty = false;
        }
        stream.closed = true;
        Ok(Value::Empty)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    pub(super) fn call_fso_method(
        &mut self,
        object: &mut crate::object_model::HostObject,
        method: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        use crate::capability::{CapabilityResult, VfsOperation, VfsResult};
        use crate::object_model::{HostObject, TextStreamState};
        let lower = method.to_ascii_lowercase();
        let arg_string = |index: usize| -> Result<String, RuntimeError> {
            match args.get(index).and_then(|arg| arg.value.as_ref()) {
                Some(value) => value.to_vba_string().map_err(RuntimeError::from),
                None => Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    format!("FileSystemObject.{method} requires argument {}", index + 1),
                )),
            }
        };
        match lower.as_str() {
            "fileexists" | "folderexists" => {
                let path = arg_string(0)?;
                let want_dir = lower == "folderexists";
                match self.bridge_vfs(VfsOperation::Stat { path })? {
                    CapabilityResult::Vfs(VfsResult::Metadata { is_dir, .. }) => {
                        Ok(Value::Bool(is_dir == want_dir))
                    }
                    CapabilityResult::Denied { code, .. }
                        if code == "vba.vfs.not_found" || code == "vba.vfs.mount_not_found" =>
                    {
                        Ok(Value::Bool(false))
                    }
                    CapabilityResult::Denied { code, detail } => Err(
                        crate::file_ops::vfs_failure_for(&code, &detail, "FileSystemObject"),
                    ),
                    _ => Ok(Value::Bool(false)),
                }
            }
            "createfolder" => {
                let path = arg_string(0)?;
                let result = self.vfs_call_for_host(VfsOperation::CreateDir { path })?;
                if matches!(result, VfsResult::Ok) {
                    Ok(Value::Bool(true))
                } else {
                    Err(RuntimeError::vba(76, "CreateFolder failed"))
                }
            }
            "deletefile" => {
                let path = arg_string(0)?;
                let result = self.vfs_call_for_host(VfsOperation::Remove { path })?;
                if matches!(result, VfsResult::Ok) {
                    Ok(Value::Empty)
                } else {
                    Err(RuntimeError::vba(53, "DeleteFile failed"))
                }
            }
            "deletefolder" => {
                let path = arg_string(0)?;
                let result = self.vfs_call_for_host(VfsOperation::RemoveDir { path })?;
                if matches!(result, VfsResult::Ok) {
                    Ok(Value::Empty)
                } else {
                    Err(RuntimeError::vba(76, "DeleteFolder failed"))
                }
            }
            "copyfile" | "movefile" => {
                let source = arg_string(0)?;
                let destination = arg_string(1)?;
                let overwrite = args
                    .get(2)
                    .and_then(|arg| arg.value.as_ref())
                    .and_then(|value| value.to_bool().ok())
                    .unwrap_or(false);
                let VfsResult::Data(data) = self.vfs_call_for_host(VfsOperation::Read {
                    path: source.clone(),
                })?
                else {
                    return Err(RuntimeError::vba(
                        53,
                        format!("source '{source}' not found"),
                    ));
                };
                let exists = matches!(
                    self.vfs_call_for_host(VfsOperation::Exists {
                        path: destination.clone(),
                    })?,
                    VfsResult::Exists(true)
                );
                if exists && !overwrite {
                    return Err(RuntimeError::vba(
                        58,
                        format!("destination '{destination}' already exists"),
                    ));
                }
                let written = self.vfs_call_for_host(VfsOperation::Write {
                    path: destination.clone(),
                    data,
                })?;
                if !matches!(written, VfsResult::Written(_)) {
                    return Err(RuntimeError::vba(57, "FSO write failed"));
                }
                if lower == "movefile" {
                    let removed = self.vfs_call_for_host(VfsOperation::Remove { path: source })?;
                    if !matches!(removed, VfsResult::Ok) {
                        return Err(RuntimeError::vba(57, "FSO move remove failed"));
                    }
                }
                Ok(Value::Empty)
            }
            "buildpath" => {
                let base = arg_string(0)?;
                let name = arg_string(1)?;
                if name.is_empty() {
                    Ok(Value::String(base))
                } else if base.ends_with(['\\', '/']) {
                    Ok(Value::String(format!("{base}{name}")))
                } else {
                    Ok(Value::String(format!("{base}/{name}")))
                }
            }
            "getparentfoldername" => {
                let path = arg_string(0)?.replace('\\', "/");
                let trimmed = path.trim_end_matches('/');
                let parent = trimmed
                    .rsplit_once('/')
                    .map(|(parent, _)| parent.to_string())
                    .unwrap_or_default();
                Ok(Value::String(parent))
            }
            "getfilename" => {
                let path = arg_string(0)?.replace('\\', "/");
                let file = path
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .to_string();
                Ok(Value::String(file))
            }
            "getbasename" => {
                let full = arg_string(0)?.replace('\\', "/");
                let file = full.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                let base = match file.rsplit_once('.') {
                    Some((base, _)) => base,
                    None => file,
                };
                Ok(Value::String(base.to_string()))
            }
            "getextensionname" => {
                let full = arg_string(0)?.replace('\\', "/");
                let file = full.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                let ext = match file.rsplit_once('.') {
                    Some((_, ext)) => ext,
                    None => "",
                };
                Ok(Value::String(ext.to_string()))
            }
            "getabsolutepathname" => {
                let path = arg_string(0)?.replace('\\', "/");
                if path.contains('/') {
                    Ok(Value::String(path))
                } else {
                    let cwd = match self.vfs_call_for_host(VfsOperation::CurrentDir)? {
                        VfsResult::Path(cwd) => cwd,
                        _ => String::new(),
                    };
                    if path.is_empty() || path == "." {
                        Ok(Value::String(cwd))
                    } else if cwd.is_empty() {
                        Ok(Value::String(path))
                    } else {
                        Ok(Value::String(format!("{cwd}/{path}")))
                    }
                }
            }
            "getdrivename" => {
                let path = arg_string(0)?.replace('\\', "/");
                let first = path.split('/').next().unwrap_or("").to_string();
                Ok(Value::String(first))
            }
            "opentextfile" | "createtextfile" => {
                let path = arg_string(0)?;
                let (mode, create, dirty_initial) = if lower == "createtextfile" {
                    let overwrite = args
                        .get(1)
                        .and_then(|arg| arg.value.as_ref())
                        .and_then(|value| value.to_bool().ok())
                        .unwrap_or(true);
                    if !overwrite {
                        let exists = matches!(
                            self.vfs_call_for_host(VfsOperation::Exists { path: path.clone() })?,
                            VfsResult::Exists(true)
                        );
                        if exists {
                            return Err(RuntimeError::vba(58, "file already exists"));
                        }
                    }
                    (2i32, true, true)
                } else {
                    let iomode = args
                        .get(1)
                        .and_then(|arg| arg.value.as_ref())
                        .map(|value| value.to_rounded_i64(1, 8))
                        .transpose()
                        .map_err(|_| RuntimeError::vba(5, "invalid IOMode"))?
                        .unwrap_or(1) as i32;
                    let create = args
                        .get(2)
                        .and_then(|arg| arg.value.as_ref())
                        .and_then(|value| value.to_bool().ok())
                        .unwrap_or(false);
                    let dirty = matches!(iomode, 2 | 8);
                    (iomode, create, dirty)
                };
                let content = if mode == 1 || mode == 8 {
                    match self.bridge_vfs(VfsOperation::Read { path: path.clone() })? {
                        CapabilityResult::Vfs(VfsResult::Data(data)) => data,
                        CapabilityResult::Denied { code, .. }
                            if create && code == "vba.vfs.not_found" =>
                        {
                            Vec::new()
                        }
                        CapabilityResult::Denied { code, detail } => {
                            return Err(crate::file_ops::vfs_failure_for(
                                &code,
                                &detail,
                                "OpenTextFile",
                            ));
                        }
                        CapabilityResult::Timeout { detail } => {
                            return Err(RuntimeError::Unsupported {
                                code: "vba.capability.timeout",
                                feature: "OpenTextFile".to_string(),
                                detail,
                            });
                        }
                        CapabilityResult::Cancelled => {
                            return Err(RuntimeError::Unsupported {
                                code: "vba.capability.cancelled",
                                feature: "OpenTextFile".to_string(),
                                detail: "file operation was cancelled".to_string(),
                            });
                        }
                        CapabilityResult::Failed { detail } => {
                            return Err(RuntimeError::Unsupported {
                                code: "vba.vfs.failed",
                                feature: "OpenTextFile".to_string(),
                                detail,
                            });
                        }
                        _ => {
                            return Err(RuntimeError::Unsupported {
                                code: "vba.capability.reply_mismatch",
                                feature: "OpenTextFile".to_string(),
                                detail: "host returned a non-VFS capability result".to_string(),
                            });
                        }
                    }
                } else {
                    Vec::new()
                };
                if content.len() > crate::object_model::MAX_STREAM_BYTES {
                    return Err(RuntimeError::vba(
                        7,
                        "TextStream payload exceeds 1 MiB".to_string(),
                    ));
                }
                self.memory.count(content.len());
                let position = if mode == 8 { content.len() } else { 0 };
                let index = self.model.alloc(HostObject::TextStream(TextStreamState {
                    path,
                    content,
                    position,
                    mode,
                    dirty: dirty_initial,
                    closed: false,
                }));
                let _ = object;
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            }
            "driveexists" => {
                let _ = arg_string(0)?;
                // Virtual mounts are addressed by mount name, not drive
                // letters; drive-letter queries always report false.
                Ok(Value::Bool(false))
            }
            _ => Err(RuntimeError::Unsupported {
                code: "vba.object.fso_member_unsupported",
                feature: format!("FileSystemObject.{method}"),
                detail: "FileSystemObject member is not supported by the VFS-backed sandbox bridge"
                    .to_string(),
            }),
        }
    }

    pub(super) fn call_xmlhttp_send(
        &mut self,
        object: &mut crate::object_model::HostObject,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        let crate::object_model::HostObject::XmlHttp(http) = object else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let http = http.clone();
        if http.url.is_empty() {
            return Err(RuntimeError::vba(
                5,
                "XMLHTTP.Open must be called before Send".to_string(),
            ));
        }
        let body = match args.first().and_then(|arg| arg.value.as_ref()) {
            None | Some(Value::Empty | Value::Missing) => http.body.clone(),
            Some(Value::String(text)) => Some(text.as_bytes().to_vec()),
            Some(Value::Array(_)) => {
                let cells = crate::object_model::array_to_bytes(
                    args.first()
                        .and_then(|arg| arg.value.as_ref())
                        .unwrap_or(&Value::Empty),
                )
                .map_err(crate::object_model::ObjectError::into_runtime)?;
                Some(cells)
            }
            Some(other) => Some(
                other
                    .to_vba_string()
                    .map_err(RuntimeError::from)?
                    .into_bytes(),
            ),
        };
        let request = crate::capability::HttpRequest {
            method: http.method.clone(),
            url: http.url.clone(),
            headers: http.headers.clone(),
            body,
            timeout_ms: http.timeout_ms,
            follow_redirects: true,
        };
        let response = self.http_fetch(request)?;
        if let crate::object_model::HostObject::XmlHttp(http) = object {
            http.status = response.status;
            http.response_headers = response.headers;
            http.response_body = response.body;
            http.status_text.clear();
        }
        Ok(Value::Empty)
    }

    pub(super) fn call_ado_stream_file(
        &mut self,
        object: &mut crate::object_model::HostObject,
        method: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        let crate::object_model::HostObject::AdoStream(stream) = object else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let path = match args.first().and_then(|arg| arg.value.as_ref()) {
            Some(value) => value.to_vba_string().map_err(RuntimeError::from)?,
            None => {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    format!("ADODB.Stream.{method} requires a file name"),
                ));
            }
        };
        if method.eq_ignore_ascii_case("savetofile") {
            let data = stream.data.clone();
            let result = self.bridge_vfs(crate::capability::VfsOperation::Write {
                path: path.clone(),
                data,
            })?;
            match result {
                crate::capability::CapabilityResult::Vfs(
                    crate::capability::VfsResult::Written(_),
                ) => Ok(Value::Empty),
                crate::capability::CapabilityResult::Denied { code, detail } => {
                    Err(RuntimeError::Denied {
                        code: "vba.capability.vfs_denied",
                        construct: "ADODB.Stream.SaveToFile".to_string(),
                        detail: format!("{code}: {detail}"),
                    })
                }
                crate::capability::CapabilityResult::Timeout { detail } => {
                    Err(RuntimeError::Unsupported {
                        code: "vba.capability.timeout",
                        feature: "ADODB.Stream.SaveToFile".to_string(),
                        detail,
                    })
                }
                _ => Err(RuntimeError::Unsupported {
                    code: "vba.capability.vfs_unavailable",
                    feature: "ADODB.Stream.SaveToFile".to_string(),
                    detail: format!("VFS did not complete writing '{path}'"),
                }),
            }
        } else {
            let result =
                self.bridge_vfs(crate::capability::VfsOperation::Read { path: path.clone() })?;
            match result {
                crate::capability::CapabilityResult::Vfs(crate::capability::VfsResult::Data(
                    data,
                )) => {
                    if data.len() > crate::object_model::MAX_STREAM_BYTES {
                        return Err(RuntimeError::vba(
                            7,
                            "ADODB.Stream payload exceeds 1 MiB".to_string(),
                        ));
                    }
                    stream.data = data;
                    stream.position = 0;
                    Ok(Value::Empty)
                }
                crate::capability::CapabilityResult::Denied { code, detail } => {
                    Err(RuntimeError::Denied {
                        code: "vba.capability.vfs_denied",
                        construct: "ADODB.Stream.LoadFromFile".to_string(),
                        detail: format!("{code}: {detail}"),
                    })
                }
                _ => Err(RuntimeError::Unsupported {
                    code: "vba.capability.vfs_unavailable",
                    feature: "ADODB.Stream.LoadFromFile".to_string(),
                    detail: format!("VFS did not return data for '{path}'"),
                }),
            }
        }
    }
}
