use super::{
    DirIteration, FileMode, Frame, Interpreter, RuntimeError, Value, VfsOperation, VfsResult,
    error_number, wildcard_match,
};

impl Interpreter {
    pub(super) fn eval_path(
        &mut self,
        frame: &mut Frame,
        expr: &crate::ast::Expr,
        feature: &str,
    ) -> Result<String, RuntimeError> {
        let value = self.eval_expr(frame, expr)?;
        match value {
            Value::Null => Err(RuntimeError::vba(
                error_number::INVALID_USE_OF_NULL,
                format!("{feature}: path is Null"),
            )),
            other => other.to_vba_string().map_err(RuntimeError::from),
        }
    }

    pub(super) fn eval_file_number(
        &mut self,
        frame: &mut Frame,
        expr: &crate::ast::Expr,
        feature: &str,
    ) -> Result<u16, RuntimeError> {
        let value = self.eval_expr(frame, expr)?;
        let number = value
            .to_rounded_i64(1, 511)
            .map_err(|_| RuntimeError::vba(52, format!("{feature}: invalid file number")))?;
        Ok(number as u16)
    }

    /// Implements VBA file-related builtin functions.
    pub(crate) fn file_builtin(
        &mut self,
        original: &str,
        lower: &str,
        args: &[Value],
    ) -> Result<Value, RuntimeError> {
        match lower {
            "dir" => self.builtin_dir(args),
            "filelen" => {
                if args.len() != 1 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "FileLen expects one argument",
                    ));
                }
                let path = args[0].to_vba_string().map_err(RuntimeError::from)?;
                match self.vfs_call(VfsOperation::Stat { path }, "FileLen")? {
                    VfsResult::Metadata { len, .. } => Ok(Value::Double(len as f64)),
                    _ => Err(RuntimeError::vba(57, "FileLen failed")),
                }
            }
            "filedatetime" => {
                if args.len() != 1 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "FileDateTime expects one argument",
                    ));
                }
                let path = args[0].to_vba_string().map_err(RuntimeError::from)?;
                match self.vfs_call(VfsOperation::Stat { path }, "FileDateTime")? {
                    VfsResult::Metadata { modified, .. } => Ok(Value::Date(modified)),
                    _ => Err(RuntimeError::vba(57, "FileDateTime failed")),
                }
            }
            "freefile" => {
                let range = match args.first() {
                    Some(value) => value
                        .to_rounded_i64(0, 1)
                        .map_err(|_| RuntimeError::vba(5, "FreeFile range must be 0 or 1"))?,
                    None => 0,
                };
                let bounds = if range == 1 { 256..=511 } else { 1..=255 };
                for candidate in bounds {
                    if !self.open_files.contains_key(&(candidate as u16)) {
                        return Ok(Value::Long(candidate));
                    }
                }
                Err(RuntimeError::vba(67, "Too many files"))
            }
            "eof" => {
                if args.len() != 1 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "EOF expects one argument",
                    ));
                }
                let number = args[0]
                    .to_rounded_i64(1, 511)
                    .map_err(|_| RuntimeError::vba(52, "invalid file number"))?;
                let handle = self.open_file_handle(number as u16, "EOF")?;
                Ok(Value::Bool(handle.position >= handle.content.len()))
            }
            "lof" => {
                if args.len() != 1 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "LOF expects one argument",
                    ));
                }
                let number = args[0]
                    .to_rounded_i64(1, 511)
                    .map_err(|_| RuntimeError::vba(52, "invalid file number"))?;
                let handle = self.open_file_handle(number as u16, "LOF")?;
                Ok(Value::Double(handle.content.len() as f64))
            }
            "fileattr" => {
                if args.len() != 2 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "FileAttr expects file number and return type",
                    ));
                }
                let number = args[0]
                    .to_rounded_i64(1, 511)
                    .map_err(|_| RuntimeError::vba(52, "invalid file number"))?;
                let return_type = args[1]
                    .to_rounded_i64(1, 2)
                    .map_err(|_| RuntimeError::vba(5, "FileAttr return type must be 1 or 2"))?;
                let handle = self.open_file_handle(number as u16, "FileAttr")?;
                if return_type == 2 {
                    return Err(RuntimeError::Unsupported {
                        code: "vba.capability.file_handle_unavailable",
                        feature: "FileAttr(return_type=2)".to_string(),
                        detail: "the sandboxed VFS has no OS file handle; use return_type 1 (mode)"
                            .to_string(),
                    });
                }
                let mode = match handle.mode {
                    FileMode::Input => 1,
                    FileMode::Output => 2,
                    FileMode::Random => 4,
                    FileMode::Append => 8,
                    FileMode::Binary => 16,
                };
                Ok(Value::Long(mode))
            }
            "loc" => {
                if args.len() != 1 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "Loc expects one argument",
                    ));
                }
                let number = args[0]
                    .to_rounded_i64(1, 511)
                    .map_err(|_| RuntimeError::vba(52, "invalid file number"))?;
                let handle = self.open_file_handle(number as u16, "Loc")?;
                let location = if handle.mode == FileMode::Random || handle.record_len > 0 {
                    let record_len = handle.record_len.max(1);
                    if handle.position == 0 {
                        0
                    } else {
                        ((handle.position - 1) / record_len + 1) as i64
                    }
                } else {
                    (handle.position / 128 + 1) as i64
                };
                Ok(Value::Long(i32::try_from(location).unwrap_or(i32::MAX)))
            }
            "seek" => {
                if args.len() != 1 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "Seek function expects one argument",
                    ));
                }
                let number = args[0]
                    .to_rounded_i64(1, 511)
                    .map_err(|_| RuntimeError::vba(52, "invalid file number"))?;
                let handle = self.open_file_handle(number as u16, "Seek")?;
                Ok(Value::Double((handle.position + 1) as f64))
            }
            "input" => {
                if args.len() != 2 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "Input function expects (count, filenumber)",
                    ));
                }
                let count = args[0]
                    .to_rounded_i64(0, 1_048_576)
                    .map_err(|_| RuntimeError::vba(5, "invalid Input count"))?
                    as usize;
                let number = args[1]
                    .to_rounded_i64(1, 511)
                    .map_err(|_| RuntimeError::vba(52, "invalid file number"))?;
                self.check_region(number as u16, 0, usize::MAX)?;
                let handle = self.open_file_handle_mut(number as u16, "Input")?;
                if handle.mode != FileMode::Input {
                    return Err(RuntimeError::vba(54, "Input requires For Input"));
                }
                let end = (handle.position + count).min(handle.content.len());
                let slice = handle.content[handle.position..end].to_vec();
                handle.position = end;
                Ok(Value::String(String::from_utf8_lossy(&slice).into_owned()))
            }
            "curdir" => {
                let _ = args;
                match self.vfs_call(VfsOperation::CurrentDir, "CurDir")? {
                    VfsResult::Path(path) => Ok(Value::String(path)),
                    VfsResult::Data(data) => {
                        Ok(Value::String(String::from_utf8_lossy(&data).into_owned()))
                    }
                    _ => Err(RuntimeError::vba(57, "CurDir failed")),
                }
            }
            "getattr" => {
                if args.len() != 1 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "GetAttr expects one argument",
                    ));
                }
                let path = args[0].to_vba_string().map_err(RuntimeError::from)?;
                match self.vfs_call(VfsOperation::Stat { path }, "GetAttr")? {
                    VfsResult::Metadata {
                        is_dir, attributes, ..
                    } => Ok(Value::Long(if is_dir { 16 } else { i32::from(attributes) })),
                    _ => Err(RuntimeError::vba(57, "GetAttr failed")),
                }
            }
            "setattr" => {
                let [path, mask] = args else {
                    return Err(RuntimeError::vba(
                        450,
                        "SetAttr expects a path and attributes",
                    ));
                };
                let path = path.to_vba_string().map_err(RuntimeError::from)?;
                let attributes = mask
                    .to_rounded_i64(0, 39)
                    .map_err(|_| RuntimeError::vba(5, "Invalid attributes"))?
                    as u8;
                if attributes & !39 != 0 {
                    return Err(RuntimeError::vba(5, "Invalid attributes"));
                }
                if self.open_files.values().any(|file| file.same_path(&path)) {
                    return Err(RuntimeError::vba(55, "File already open"));
                }
                match self.vfs_call(VfsOperation::SetAttributes { path, attributes }, "SetAttr")? {
                    VfsResult::Ok => Ok(Value::Empty),
                    _ => Err(RuntimeError::vba(57, "SetAttr failed")),
                }
            }
            "name" | "kill" | "mkdir" | "rmdir" | "chdir" | "chdrive" | "filecopy" | "reset" => {
                Err(RuntimeError::vba(
                    error_number::INVALID_CALL,
                    format!("{original} is a statement, not a function"),
                ))
            }
            _ => Err(RuntimeError::Unsupported {
                code: "vba.capability.file_unavailable",
                feature: original.to_string(),
                detail: "file function is not available".to_string(),
            }),
        }
    }

    fn builtin_dir(&mut self, args: &[Value]) -> Result<Value, RuntimeError> {
        if args.len() > 2 {
            return Err(RuntimeError::vba(
                error_number::WRONG_ARGUMENT_COUNT,
                "Dir expects 0 to 2 arguments",
            ));
        }
        let attributes = args
            .get(1)
            .map(|value| value.to_rounded_i64(0, 0xFFFF))
            .transpose()
            .map_err(|_| RuntimeError::vba(5, "invalid Dir attributes"))?
            .unwrap_or(0);
        if attributes & !55 != 0 {
            return Err(RuntimeError::vba(5, "Invalid Dir attributes"));
        }
        if let Some(first) = args.first() {
            let pattern = match first {
                Value::Empty => String::new(),
                other => other.to_vba_string().map_err(RuntimeError::from)?,
            };
            if !pattern.is_empty() {
                let normalized = pattern.replace('\\', "/");
                let (directory, file_pattern) = match normalized.rsplit_once('/') {
                    Some((directory, file)) => (
                        if directory.is_empty() {
                            ".".to_string()
                        } else {
                            directory.to_string()
                        },
                        file.to_string(),
                    ),
                    None => (".".to_string(), normalized),
                };
                let entries = match self.vfs_call(
                    VfsOperation::List {
                        path: directory.clone(),
                    },
                    "Dir",
                )? {
                    VfsResult::Listing(entries) => entries,
                    _ => Vec::new(),
                };
                let mut matched = Vec::new();
                for name in entries
                    .into_iter()
                    .filter(|name| wildcard_match(&file_pattern, name))
                {
                    let path = format!("{directory}/{name}");
                    let VfsResult::Metadata {
                        is_dir,
                        attributes: bits,
                        ..
                    } = self.vfs_call(VfsOperation::Stat { path }, "Dir")?
                    else {
                        return Err(RuntimeError::vba(57, "Dir metadata unavailable"));
                    };
                    if (!is_dir || attributes & 16 != 0) && i64::from(bits & 6) & !attributes == 0 {
                        matched.push(name);
                    }
                }
                let first_entry = matched.first().cloned();
                self.dir_iter = Some(DirIteration {
                    pattern: file_pattern,
                    entries: matched,
                    index: 1,
                });
                return match first_entry {
                    Some(name) => Ok(Value::String(name)),
                    None => Ok(Value::String(String::new())),
                };
            }
        }
        let Some(iteration) = self.dir_iter.as_mut() else {
            return Err(RuntimeError::vba(5, "Dir called without a pattern"));
        };
        if let Some(name) = iteration.entries.get(iteration.index).cloned() {
            iteration.index += 1;
            Ok(Value::String(name))
        } else {
            Ok(Value::String(String::new()))
        }
    }
}
