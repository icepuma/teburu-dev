//! VBA file statements and functions mapped to the sandboxed VFS capability.
//!
//! All file operations go through the capability bridge (never ambient OS
//! filesystem access). Open files are buffered inside the interpreter and
//! flushed through VFS `Write` capability requests on `Close`/`Reset`, which
//! keeps replay of suspended runs deterministic and makes mutations explicit
//! file effects. Errors map to catchable VBA file error numbers; an
//! unconfigured VFS capability yields the typed
//! `vba.capability.file_unavailable` diagnostic.

use crate::ast::{FileMode, FileStmt, PrintSeparator};
use crate::bridge::{DirIteration, OpenVbaFile};
use crate::capability::{CapabilityResult, VfsOperation, VfsResult};
use crate::interpreter::{Frame, Interpreter, RuntimeError};
use crate::lexer::Span;
use crate::value::{Value, error_number};

/// Maps a VFS denial diagnostic code to a catchable VBA error number.
#[must_use]
pub fn vfs_code_vba_number(code: &str) -> Option<i32> {
    Some(match code {
        "vba.vfs.invalid_path" => 52,
        "vba.vfs.mount_not_found" | "vba.vfs.not_found" => 53,
        "vba.vfs.already_exists" => 58,
        "vba.vfs.not_a_file" | "vba.vfs.not_a_directory" => 54,
        "vba.vfs.read_only" | "vba.vfs.protected_path" => 70,
        "vba.vfs.file_too_large" | "vba.vfs.quota_exceeded" => 61,
        "vba.vfs.too_many_files" => 67,
        "vba.vfs.directory_not_empty" => 75,
        _ => return None,
    })
}

pub(crate) fn vfs_failure_for(code: &str, detail: &str, feature: &str) -> RuntimeError {
    vfs_failure(code, detail, feature)
}

fn vfs_failure(code: &str, detail: &str, feature: &str) -> RuntimeError {
    if let Some(number) = vfs_code_vba_number(code) {
        return RuntimeError::vba(number, detail.to_string());
    }
    if code == "vba.capability.timeout" {
        return RuntimeError::Unsupported {
            code: "vba.capability.timeout",
            feature: feature.to_string(),
            detail: detail.to_string(),
        };
    }
    RuntimeError::Unsupported {
        code: "vba.capability.file_unavailable",
        feature: feature.to_string(),
        detail: format!("{code}: {detail}"),
    }
}

impl Interpreter {
    pub(crate) fn vfs_call(
        &mut self,
        operation: VfsOperation,
        feature: &str,
    ) -> Result<VfsResult, RuntimeError> {
        match self.bridge_vfs(operation)? {
            CapabilityResult::Vfs(result) => Ok(result),
            CapabilityResult::Denied { code, detail } => Err(vfs_failure(&code, &detail, feature)),
            CapabilityResult::Timeout { detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.timeout",
                feature: feature.to_string(),
                detail,
            }),
            CapabilityResult::Failed { detail } => Err(RuntimeError::Unsupported {
                code: "vba.vfs.failed",
                feature: feature.to_string(),
                detail,
            }),
            CapabilityResult::Cancelled => Err(RuntimeError::Unsupported {
                code: "vba.capability.cancelled",
                feature: feature.to_string(),
                detail: "file operation was cancelled".to_string(),
            }),
            _ => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: feature.to_string(),
                detail: "host returned a non-VFS capability result".to_string(),
            }),
        }
    }

    fn open_file_handle(&self, number: u16, feature: &str) -> Result<&OpenVbaFile, RuntimeError> {
        self.open_files
            .get(&number)
            .ok_or_else(|| RuntimeError::vba(52, format!("{feature}: file #{number} is not open")))
    }

    fn open_file_handle_mut(
        &mut self,
        number: u16,
        feature: &str,
    ) -> Result<&mut OpenVbaFile, RuntimeError> {
        self.open_files
            .get_mut(&number)
            .ok_or_else(|| RuntimeError::vba(52, format!("{feature}: file #{number} is not open")))
    }

    fn flush_file(&mut self, number: u16) -> Result<(), RuntimeError> {
        let Some(handle) = self.open_files.get(&number).cloned() else {
            return Err(RuntimeError::vba(
                52,
                format!("Close: file #{number} is not open"),
            ));
        };
        if handle.dirty {
            let result = self.vfs_call(
                VfsOperation::Write {
                    path: handle.path.clone(),
                    data: handle.content.clone(),
                },
                "Close",
            )?;
            if !matches!(result, VfsResult::Written(_)) {
                return Err(RuntimeError::vba(57, "device I/O error flushing file"));
            }
        }
        self.open_files.remove(&number);
        Ok(())
    }

    /// Executes a structured VFS file statement.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn execute_file_statement(
        &mut self,
        frame: &mut Frame,
        statement: &FileStmt,
        span: Span,
    ) -> Result<(), RuntimeError> {
        let _ = span;
        match statement {
            FileStmt::Open {
                path,
                mode,
                access,
                lock,
                number,
                record_len,
            } => {
                let path = self.eval_path(frame, path, "Open")?;
                let number = self.eval_file_number(frame, number, "Open")?;
                if self.open_files.contains_key(&number) {
                    return Err(RuntimeError::vba(
                        55,
                        format!("file #{number} is already open"),
                    ));
                }
                if let Some(access) = access {
                    let mode_writable = !matches!(mode, FileMode::Input);
                    let wants_write = !matches!(access, crate::ast::FileAccess::Read);
                    if matches!(mode, FileMode::Input) && wants_write {
                        return Err(RuntimeError::vba(
                            54,
                            "Access Write is invalid for For Input",
                        ));
                    }
                    if mode_writable && matches!(access, crate::ast::FileAccess::Read) {
                        return Err(RuntimeError::vba(
                            54,
                            "Access Read is invalid for output/append modes",
                        ));
                    }
                }
                if lock.is_some() {
                    // Locks are advisory inside the sandboxed VFS; recorded
                    // clauses are accepted without granting OS sharing rights.
                }
                let rec_len = match record_len {
                    Some(expr) => {
                        let value = self.eval_expr(frame, expr)?;
                        let len = value
                            .to_rounded_i64(1, 65_536)
                            .map_err(|_| RuntimeError::vba(5, "invalid record length"))?;
                        len as usize
                    }
                    None => {
                        if matches!(mode, FileMode::Random) {
                            128
                        } else {
                            0
                        }
                    }
                };
                let content = match mode {
                    FileMode::Input => {
                        match self.vfs_call(VfsOperation::Read { path: path.clone() }, "Open")? {
                            VfsResult::Data(data) => data,
                            _ => Vec::new(),
                        }
                    }
                    FileMode::Output => {
                        // Probe capability availability/path validity eagerly.
                        let _ =
                            self.vfs_call(VfsOperation::Exists { path: path.clone() }, "Open")?;
                        Vec::new()
                    }
                    FileMode::Append => {
                        match self.vfs_call(VfsOperation::Exists { path: path.clone() }, "Open")? {
                            VfsResult::Exists(true) => match self
                                .vfs_call(VfsOperation::Read { path: path.clone() }, "Open")?
                            {
                                VfsResult::Data(data) => data,
                                _ => Vec::new(),
                            },
                            _ => Vec::new(),
                        }
                    }
                    FileMode::Binary => {
                        match self.vfs_call(VfsOperation::Exists { path: path.clone() }, "Open")? {
                            VfsResult::Exists(true) => match self
                                .vfs_call(VfsOperation::Read { path: path.clone() }, "Open")?
                            {
                                VfsResult::Data(data) => data,
                                _ => Vec::new(),
                            },
                            _ => Vec::new(),
                        }
                    }
                    FileMode::Random => {
                        match self.vfs_call(VfsOperation::Exists { path: path.clone() }, "Open")? {
                            VfsResult::Exists(true) => match self
                                .vfs_call(VfsOperation::Read { path: path.clone() }, "Open")?
                            {
                                VfsResult::Data(data) => data,
                                _ => Vec::new(),
                            },
                            _ => Vec::new(),
                        }
                    }
                };
                let position = if matches!(mode, FileMode::Append) {
                    content.len()
                } else {
                    0
                };
                self.open_files.insert(
                    number,
                    OpenVbaFile {
                        path,
                        mode: *mode,
                        number,
                        content,
                        position,
                        record_len: rec_len,
                        dirty: false,
                    },
                );
                Ok(())
            }
            FileStmt::Close { numbers } => {
                if numbers.is_empty() {
                    let open: Vec<u16> = self.open_files.keys().copied().collect();
                    for number in open {
                        self.flush_file(number)?;
                    }
                    return Ok(());
                }
                for expr in numbers {
                    let number = self.eval_file_number(frame, expr, "Close")?;
                    self.flush_file(number)?;
                }
                Ok(())
            }
            FileStmt::Print { number, items } => {
                let number = self.eval_file_number(frame, number, "Print #")?;
                let mut line = String::new();
                let mut trailing_semicolon = false;
                for item in items {
                    if let Some(expr) = &item.expr {
                        let value = self.eval_expr(frame, expr)?;
                        let text = print_text(&value)?;
                        if !matches!(value, Value::Empty | Value::Null | Value::Missing)
                            && matches!(
                                value,
                                Value::Byte(_)
                                    | Value::Integer(_)
                                    | Value::Long(_)
                                    | Value::LongLong(_)
                                    | Value::LongPtr(_)
                                    | Value::Single(_)
                                    | Value::Double(_)
                                    | Value::Currency(_)
                                    | Value::Decimal(_)
                            )
                            && !text.starts_with('-')
                        {
                            line.push(' ');
                        }
                        line.push_str(&text);
                    }
                    match item.separator {
                        PrintSeparator::None => {
                            trailing_semicolon = false;
                        }
                        PrintSeparator::Semicolon => {
                            trailing_semicolon = true;
                        }
                        PrintSeparator::Comma => {
                            let column = line.chars().count() % 14;
                            let pad = 14 - column;
                            for _ in 0..pad {
                                line.push(' ');
                            }
                            trailing_semicolon = true;
                        }
                    }
                }
                if !trailing_semicolon {
                    line.push_str("\r\n");
                }
                let handle = self.open_file_handle_mut(number, "Print #")?;
                if handle.mode == FileMode::Input {
                    return Err(RuntimeError::vba(54, "Print # on a file opened For Input"));
                }
                if handle.mode == FileMode::Random {
                    return Err(RuntimeError::vba(54, "Print # is invalid For Random"));
                }
                handle.content.extend_from_slice(line.as_bytes());
                if handle.mode == FileMode::Append && handle.position < handle.content.len() {
                    handle.position = handle.content.len();
                }
                handle.dirty = true;
                self.check_string(&line)?;
                Ok(())
            }
            FileStmt::Write { number, items } => {
                let number = self.eval_file_number(frame, number, "Write #")?;
                let mut line = String::new();
                for (index, expr) in items.iter().enumerate() {
                    if index > 0 {
                        line.push(',');
                    }
                    let value = self.eval_expr(frame, expr)?;
                    line.push_str(&write_text(&value)?);
                }
                line.push_str("\r\n");
                let handle = self.open_file_handle_mut(number, "Write #")?;
                if handle.mode == FileMode::Input || handle.mode == FileMode::Random {
                    return Err(RuntimeError::vba(
                        54,
                        "Write # is invalid for this file mode",
                    ));
                }
                handle.content.extend_from_slice(line.as_bytes());
                handle.dirty = true;
                self.check_string(&line)?;
                Ok(())
            }
            FileStmt::Input { number, targets } => {
                let number = self.eval_file_number(frame, number, "Input #")?;
                for target in targets {
                    let value = {
                        let handle = self.open_file_handle_mut(number, "Input #")?;
                        if handle.mode != FileMode::Input {
                            return Err(RuntimeError::vba(54, "Input # requires For Input"));
                        }
                        next_input_token(&mut handle.position, &handle.content)?
                    };
                    self.assign_target(frame, target, value, false)?;
                }
                Ok(())
            }
            FileStmt::LineInput { number, target } => {
                let number = self.eval_file_number(frame, number, "Line Input #")?;
                let line = {
                    let handle = self.open_file_handle_mut(number, "Line Input #")?;
                    if handle.mode != FileMode::Input {
                        return Err(RuntimeError::vba(54, "Line Input # requires For Input"));
                    }
                    next_line(&mut handle.position, &handle.content)
                };
                self.assign_target(frame, target, Value::String(line), false)
            }
            FileStmt::Get {
                number,
                record,
                target,
            } => {
                let number = self.eval_file_number(frame, number, "Get #")?;
                let record = match record {
                    Some(expr) => Some(self.eval_file_number(frame, expr, "Get #")?),
                    None => None,
                };
                let bytes = {
                    let handle = self.open_file_handle_mut(number, "Get #")?;
                    if !matches!(handle.mode, FileMode::Binary | FileMode::Random) {
                        return Err(RuntimeError::vba(
                            54,
                            "Get # requires Binary or Random mode",
                        ));
                    }
                    if let Some(record) = record {
                        let unit = if handle.mode == FileMode::Random {
                            handle.record_len.max(1)
                        } else {
                            1
                        };
                        let offset = (record.saturating_sub(1) as usize).saturating_mul(unit);
                        handle.position = offset.min(handle.content.len());
                    }
                    let count = if handle.record_len > 0 {
                        handle
                            .record_len
                            .min(handle.content.len().saturating_sub(handle.position))
                    } else {
                        handle.content.len().saturating_sub(handle.position)
                    };
                    let end = handle.position + count;
                    let bytes = handle.content[handle.position..end].to_vec();
                    handle.position = end;
                    bytes
                };
                let text = String::from_utf8_lossy(&bytes).into_owned();
                self.assign_target(frame, target, Value::String(text), false)
            }
            FileStmt::Put {
                number,
                record,
                value,
            } => {
                let number = self.eval_file_number(frame, number, "Put #")?;
                let record = match record {
                    Some(expr) => Some(self.eval_file_number(frame, expr, "Put #")?),
                    None => None,
                };
                let value = self.eval_expr(frame, value)?;
                let bytes = value_to_bytes(&value)?;
                let handle = self.open_file_handle_mut(number, "Put #")?;
                if !matches!(handle.mode, FileMode::Binary | FileMode::Random) {
                    return Err(RuntimeError::vba(
                        54,
                        "Put # requires Binary or Random mode",
                    ));
                }
                if let Some(record) = record {
                    let unit = if handle.mode == FileMode::Random {
                        handle.record_len.max(1)
                    } else {
                        1
                    };
                    let offset = (record.saturating_sub(1) as usize).saturating_mul(unit);
                    handle.position = offset;
                }
                let end = handle.position + bytes.len();
                if end > handle.content.len() {
                    handle.content.resize(end, 0);
                }
                handle.content[handle.position..end].copy_from_slice(&bytes);
                handle.position = end;
                handle.dirty = true;
                Ok(())
            }
            FileStmt::Seek { number, position } => {
                let number = self.eval_file_number(frame, number, "Seek")?;
                let position = self.eval_file_number(frame, position, "Seek")?;
                let handle = self.open_file_handle_mut(number, "Seek")?;
                let offset = (position.saturating_sub(1) as usize).min(handle.content.len());
                if handle.mode == FileMode::Append {
                    handle.position = handle.content.len();
                } else {
                    handle.position = offset;
                }
                Ok(())
            }
            FileStmt::Kill { path } => {
                let path = self.eval_path(frame, path, "Kill")?;
                let result = self.vfs_call(VfsOperation::Remove { path: path.clone() }, "Kill")?;
                match result {
                    VfsResult::Ok => Ok(()),
                    _ => Err(RuntimeError::vba(
                        53,
                        format!("Kill could not remove '{path}'"),
                    )),
                }
            }
            FileStmt::MkDir { path } => {
                let path = self.eval_path(frame, path, "MkDir")?;
                let result =
                    self.vfs_call(VfsOperation::CreateDir { path: path.clone() }, "MkDir")?;
                match result {
                    VfsResult::Ok => Ok(()),
                    _ => Err(RuntimeError::vba(
                        76,
                        format!("MkDir could not create '{path}'"),
                    )),
                }
            }
            FileStmt::RmDir { path } => {
                let path = self.eval_path(frame, path, "RmDir")?;
                let result =
                    self.vfs_call(VfsOperation::RemoveDir { path: path.clone() }, "RmDir")?;
                match result {
                    VfsResult::Ok => Ok(()),
                    _ => Err(RuntimeError::vba(
                        76,
                        format!("RmDir could not remove '{path}'"),
                    )),
                }
            }
            FileStmt::ChDir { path } => {
                let path = self.eval_path(frame, path, "ChDir")?;
                let result = self.vfs_call(VfsOperation::ChDir { path: path.clone() }, "ChDir")?;
                match result {
                    VfsResult::Ok => Ok(()),
                    _ => Err(RuntimeError::vba(76, format!("ChDir failed for '{path}'"))),
                }
            }
            FileStmt::ChDrive { drive } => {
                let value = self.eval_expr(frame, drive)?;
                let text = value.to_vba_string().map_err(RuntimeError::from)?;
                let trimmed = text.trim().trim_end_matches(':');
                if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("c") {
                    Ok(())
                } else {
                    Err(RuntimeError::vba(
                        68,
                        format!("device '{text}' is unavailable in the sandbox"),
                    ))
                }
            }
            FileStmt::FileCopy {
                source,
                destination,
            } => {
                let source = self.eval_path(frame, source, "FileCopy")?;
                let destination = self.eval_path(frame, destination, "FileCopy")?;
                let data = match self.vfs_call(
                    VfsOperation::Read {
                        path: source.clone(),
                    },
                    "FileCopy",
                )? {
                    VfsResult::Data(data) => data,
                    _ => {
                        return Err(RuntimeError::vba(
                            53,
                            format!("FileCopy source '{source}' not found"),
                        ));
                    }
                };
                if matches!(
                    self.vfs_call(
                        VfsOperation::Exists {
                            path: destination.clone(),
                        },
                        "FileCopy",
                    )?,
                    VfsResult::Exists(true)
                ) {
                    return Err(RuntimeError::vba(
                        58,
                        format!("FileCopy destination '{destination}' already exists"),
                    ));
                }
                let result = self.vfs_call(
                    VfsOperation::Write {
                        path: destination.clone(),
                        data,
                    },
                    "FileCopy",
                )?;
                match result {
                    VfsResult::Written(_) => Ok(()),
                    _ => Err(RuntimeError::vba(57, "FileCopy write did not complete")),
                }
            }
            FileStmt::Name { old_path, new_path } => {
                let old_path = self.eval_path(frame, old_path, "Name")?;
                let new_path = self.eval_path(frame, new_path, "Name")?;
                let data = match self.vfs_call(
                    VfsOperation::Read {
                        path: old_path.clone(),
                    },
                    "Name",
                )? {
                    VfsResult::Data(data) => data,
                    _ => {
                        return Err(RuntimeError::vba(
                            53,
                            format!("Name source '{old_path}' not found"),
                        ));
                    }
                };
                if matches!(
                    self.vfs_call(
                        VfsOperation::Exists {
                            path: new_path.clone(),
                        },
                        "Name",
                    )?,
                    VfsResult::Exists(true)
                ) {
                    return Err(RuntimeError::vba(
                        58,
                        format!("Name destination '{new_path}' already exists"),
                    ));
                }
                let written = self.vfs_call(
                    VfsOperation::Write {
                        path: new_path.clone(),
                        data,
                    },
                    "Name",
                )?;
                if !matches!(written, VfsResult::Written(_)) {
                    return Err(RuntimeError::vba(57, "Name write did not complete"));
                }
                let removed = self.vfs_call(VfsOperation::Remove { path: old_path }, "Name")?;
                if !matches!(removed, VfsResult::Ok) {
                    return Err(RuntimeError::vba(57, "Name remove did not complete"));
                }
                Ok(())
            }
            FileStmt::Reset => {
                let open: Vec<u16> = self.open_files.keys().copied().collect();
                for number in open {
                    self.flush_file(number)?;
                }
                self.dir_iter = None;
                Ok(())
            }
            FileStmt::Unsupported { operation, detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.file_statement_unsupported",
                feature: operation.clone(),
                detail: detail.clone(),
            }),
        }
    }

    fn eval_path(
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

    fn eval_file_number(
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
                    VfsResult::Metadata { is_dir, .. } => {
                        Ok(Value::Long(if is_dir { 16 } else { 0 }))
                    }
                    _ => Err(RuntimeError::vba(57, "GetAttr failed")),
                }
            }
            "setattr" => Err(RuntimeError::Unsupported {
                code: "vba.capability.file_attributes_unsupported",
                feature: original.to_string(),
                detail: "SetAttr (file attributes) is not supported by the sandboxed VFS"
                    .to_string(),
            }),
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
        if attributes & 16 != 0 {
            return Err(RuntimeError::Unsupported {
                code: "vba.capability.file_attributes_unsupported",
                feature: "Dir(attributes)".to_string(),
                detail: "directory attribute filtering is not supported by the VFS bridge"
                    .to_string(),
            });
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
                let matched: Vec<String> = entries
                    .into_iter()
                    .filter(|name| wildcard_match(&file_pattern, name))
                    .collect();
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

fn wildcard_match(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let name: Vec<char> = name.to_ascii_lowercase().chars().collect();
    let (mut p, mut n) = (0usize, 0usize);
    let (mut star_p, mut star_n) = (None, 0usize);
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star_p = Some(p);
            star_n = n;
            p += 1;
        } else if let Some(star) = star_p {
            p = star + 1;
            star_n += 1;
            n = star_n;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

fn print_text(value: &Value) -> Result<String, RuntimeError> {
    match value {
        Value::Empty | Value::Null | Value::Missing => Ok(String::new()),
        Value::Bool(true) => Ok("True".to_string()),
        Value::Bool(false) => Ok("False".to_string()),
        Value::String(text) => Ok(text.clone()),
        other => other.to_vba_string().map_err(RuntimeError::from),
    }
}

fn write_text(value: &Value) -> Result<String, RuntimeError> {
    match value {
        Value::Empty | Value::Null | Value::Missing => Ok(String::new()),
        Value::Bool(true) => Ok("#TRUE#".to_string()),
        Value::Bool(false) => Ok("#FALSE#".to_string()),
        Value::String(text) => Ok(format!("\"{}\"", text.replace('"', "\"\""))),
        Value::Date(serial) => Ok(format_date_write(*serial)),
        other => other.to_vba_string().map_err(RuntimeError::from),
    }
}

fn next_line(position: &mut usize, content: &[u8]) -> String {
    if *position >= content.len() {
        return String::new();
    }
    let start = *position;
    let mut index = start;
    while index < content.len() && content[index] != b'\r' && content[index] != b'\n' {
        index += 1;
    }
    let line = String::from_utf8_lossy(&content[start..index]).into_owned();
    if index < content.len() {
        if content[index] == b'\r' && content.get(index + 1) == Some(&b'\n') {
            index += 2;
        } else {
            index += 1;
        }
    }
    *position = index;
    line
}

fn next_input_token(position: &mut usize, content: &[u8]) -> Result<Value, RuntimeError> {
    // Skip whitespace and commas between fields.
    while *position < content.len()
        && matches!(content[*position], b' ' | b'\t' | b',' | b'\r' | b'\n')
    {
        *position += 1;
    }
    if *position >= content.len() {
        return Err(RuntimeError::vba(62, "Input past end of file"));
    }
    if content[*position] == b'"' {
        *position += 1;
        let mut bytes = Vec::new();
        while *position < content.len() {
            if content[*position] == b'"' {
                if content.get(*position + 1) == Some(&b'"') {
                    bytes.push(b'"');
                    *position += 2;
                } else {
                    *position += 1;
                    break;
                }
            } else {
                bytes.push(content[*position]);
                *position += 1;
            }
        }
        return Ok(Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    }
    let start = *position;
    while *position < content.len() && !matches!(content[*position], b',' | b'\r' | b'\n') {
        *position += 1;
    }
    let raw = String::from_utf8_lossy(&content[start..*position])
        .trim()
        .to_string();
    if raw.is_empty() {
        return Err(RuntimeError::vba(62, "Input past end of file"));
    }
    if raw.eq_ignore_ascii_case("true") {
        return Ok(Value::Bool(true));
    }
    if raw.eq_ignore_ascii_case("false") {
        return Ok(Value::Bool(false));
    }
    if raw.starts_with('#') && raw.ends_with('#') && raw.len() >= 2 {
        let inner = &raw[1..raw.len() - 1];
        if let Some(serial) = crate::datetime::parse_date_text(inner)
            .or_else(|| crate::datetime::parse_time_fraction(inner))
        {
            return Ok(Value::Date(serial));
        }
    }
    if let Ok(number) = raw.parse::<f64>()
        && number.is_finite()
    {
        return Ok(Value::Double(number));
    }
    Ok(Value::String(raw))
}

fn format_date_write(serial: f64) -> String {
    let Some(parts) = crate::datetime::parts_from_serial(serial) else {
        return format!("#{serial}#");
    };
    let has_time = parts.hour != 0 || parts.minute != 0 || parts.second != 0;
    if has_time {
        format!(
            "#{}/{}/{} {}:{:02}:{:02}#",
            parts.month, parts.day, parts.year, parts.hour, parts.minute, parts.second
        )
    } else {
        format!("#{}/{}/{}#", parts.month, parts.day, parts.year)
    }
}

fn value_to_bytes(value: &Value) -> Result<Vec<u8>, RuntimeError> {
    match value {
        Value::String(text) => Ok(text.as_bytes().to_vec()),
        Value::Byte(byte) => Ok(vec![*byte]),
        Value::Integer(number) => Ok(number.to_le_bytes().to_vec()),
        Value::Long(number) => Ok(number.to_le_bytes().to_vec()),
        Value::LongLong(number) | Value::LongPtr(number) => Ok(number.to_le_bytes().to_vec()),
        Value::Single(number) => Ok(number.to_le_bytes().to_vec()),
        Value::Double(number) => Ok(number.to_le_bytes().to_vec()),
        Value::Bool(flag) => Ok(vec![u8::from(*flag)]),
        Value::Empty => Ok(Vec::new()),
        other => Err(RuntimeError::vba(
            error_number::TYPE_MISMATCH,
            format!("Put # cannot serialize {}", other.type_name()),
        )),
    }
}
