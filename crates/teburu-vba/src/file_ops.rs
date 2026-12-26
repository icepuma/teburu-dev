//! VBA file statements and functions mapped to the sandboxed VFS capability.
//!
//! All file operations go through the capability bridge (never ambient OS
//! filesystem access). Open files are buffered inside the interpreter and
//! flushed through VFS `Write` capability requests on `Close`/`Reset`, which
//! keeps replay of suspended runs deterministic and makes mutations explicit
//! file effects. Errors map to catchable VBA file error numbers; an
//! unconfigured VFS capability yields the typed
//! `vba.capability.file_unavailable` diagnostic.

mod input;
mod locks;
mod paths;

use input::{next_input_token, next_line, print_text, value_to_bytes, wildcard_match, write_text};

use crate::ast::{Expr, FileMode, FileStmt, PrintItem, PrintSeparator};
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

    fn check_open_file_growth(&self, number: u16, new_len: usize) -> Result<(), RuntimeError> {
        let limit = self.limits.max_string_bytes;
        if new_len > limit {
            return Err(RuntimeError::StringLimitExceeded {
                bytes: new_len,
                limit,
            });
        }
        let mut total = new_len;
        for (&other_number, other) in &self.open_files {
            if other_number != number {
                total = total.checked_add(other.content.len()).ok_or(
                    RuntimeError::StringLimitExceeded {
                        bytes: usize::MAX,
                        limit,
                    },
                )?;
                if total > limit {
                    return Err(RuntimeError::StringLimitExceeded {
                        bytes: total,
                        limit,
                    });
                }
            }
        }
        Ok(())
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
    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    #[inline(never)]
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
                    FileMode::Append | FileMode::Binary | FileMode::Random => {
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
                self.check_open_file_growth(number, content.len())?;
                self.count_memory(content.len());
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
                        locks: Default::default(),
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
            FileStmt::Print { number, items } => self.print_file(frame, number, items),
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
                self.check_string(&line)?;
                self.check_region(number, 0, usize::MAX)?;
                let new_len = {
                    let handle = self.open_file_handle(number, "Write #")?;
                    if handle.mode == FileMode::Input || handle.mode == FileMode::Random {
                        return Err(RuntimeError::vba(
                            54,
                            "Write # is invalid for this file mode",
                        ));
                    }
                    handle.content.len().checked_add(line.len()).ok_or(
                        RuntimeError::StringLimitExceeded {
                            bytes: usize::MAX,
                            limit: self.limits.max_string_bytes,
                        },
                    )?
                };
                self.check_open_file_growth(number, new_len)?;
                let handle = self.open_file_handle_mut(number, "Write #")?;
                handle.content.extend_from_slice(line.as_bytes());
                handle.dirty = true;
                Ok(())
            }
            FileStmt::Input { number, targets } => {
                let number = self.eval_file_number(frame, number, "Input #")?;
                for target in targets {
                    let value = {
                        self.check_region(number, 0, usize::MAX)?;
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
                    self.check_region(number, 0, usize::MAX)?;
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
            } => self.get_record(frame, number, record.as_ref(), target),
            FileStmt::Put {
                number,
                record,
                value,
            } => self.put_record(frame, number, record.as_ref(), value),
            FileStmt::Lock {
                number,
                start,
                end,
                unlock,
            } => self.lock_file(frame, number, start.as_ref(), end.as_ref(), *unlock),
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
            } => self.copy_file(frame, source, destination),
            FileStmt::Name { old_path, new_path } => self.rename_file(frame, old_path, new_path),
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

    fn print_file(
        &mut self,
        frame: &mut Frame,
        number: &Expr,
        items: &[PrintItem],
    ) -> Result<(), RuntimeError> {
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
        self.check_string(&line)?;
        self.check_region(number, 0, usize::MAX)?;
        let new_len = {
            let handle = self.open_file_handle(number, "Print #")?;
            if handle.mode == FileMode::Input {
                return Err(RuntimeError::vba(54, "Print # on a file opened For Input"));
            }
            if handle.mode == FileMode::Random {
                return Err(RuntimeError::vba(54, "Print # is invalid For Random"));
            }
            handle.content.len().checked_add(line.len()).ok_or(
                RuntimeError::StringLimitExceeded {
                    bytes: usize::MAX,
                    limit: self.limits.max_string_bytes,
                },
            )?
        };
        self.check_open_file_growth(number, new_len)?;
        let handle = self.open_file_handle_mut(number, "Print #")?;
        handle.content.extend_from_slice(line.as_bytes());
        if handle.mode == FileMode::Append && handle.position < handle.content.len() {
            handle.position = handle.content.len();
        }
        handle.dirty = true;
        Ok(())
    }

    fn get_record(
        &mut self,
        frame: &mut Frame,
        number: &Expr,
        record: Option<&Expr>,
        target: &Expr,
    ) -> Result<(), RuntimeError> {
        let number = self.eval_file_number(frame, number, "Get #")?;
        let record = match record {
            Some(expr) => Some(self.eval_file_number(frame, expr, "Get #")?),
            None => None,
        };
        let bytes = {
            let handle = self.open_file_handle(number, "Get #")?;
            if !matches!(handle.mode, FileMode::Binary | FileMode::Random) {
                return Err(RuntimeError::vba(
                    54,
                    "Get # requires Binary or Random mode",
                ));
            }
            let offset = handle.record_offset(record).min(handle.content.len());
            let available = handle.content.len() - offset;
            let count = if handle.record_len == 0 {
                available
            } else {
                available.min(handle.record_len)
            };
            self.check_region(number, offset, count)?;
            let handle = self.open_file_handle_mut(number, "Get #")?;
            let end = offset + count;
            let bytes = handle.content[offset..end].to_vec();
            handle.position = end;
            bytes
        };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        self.assign_target(frame, target, Value::String(text), false)
    }

    fn put_record(
        &mut self,
        frame: &mut Frame,
        number: &Expr,
        record: Option<&Expr>,
        value: &Expr,
    ) -> Result<(), RuntimeError> {
        let number = self.eval_file_number(frame, number, "Put #")?;
        let record = match record {
            Some(expr) => Some(self.eval_file_number(frame, expr, "Put #")?),
            None => None,
        };
        let value = self.eval_expr(frame, value)?;
        let bytes = value_to_bytes(&value)?;
        let handle = self.open_file_handle(number, "Put #")?;
        if !matches!(handle.mode, FileMode::Binary | FileMode::Random) {
            return Err(RuntimeError::vba(
                54,
                "Put # requires Binary or Random mode",
            ));
        }
        let offset = handle.record_offset(record);
        self.check_region(number, offset, bytes.len())?;
        let current_len = handle.content.len();
        let end = offset
            .checked_add(bytes.len())
            .ok_or_else(|| RuntimeError::vba(6, "File offset overflow"))?;
        self.check_open_file_growth(number, end.max(current_len))?;
        let handle = self.open_file_handle_mut(number, "Put #")?;
        handle.position = offset;
        if end > handle.content.len() {
            handle.content.resize(end, 0);
        }
        handle.content[handle.position..end].copy_from_slice(&bytes);
        handle.position = end;
        handle.dirty = true;
        Ok(())
    }

    fn copy_file(
        &mut self,
        frame: &mut Frame,
        source: &Expr,
        destination: &Expr,
    ) -> Result<(), RuntimeError> {
        let source = self.eval_path(frame, source, "FileCopy")?;
        let destination = self.eval_path(frame, destination, "FileCopy")?;
        let VfsResult::Data(data) = self.vfs_call(
            VfsOperation::Read {
                path: source.clone(),
            },
            "FileCopy",
        )?
        else {
            return Err(RuntimeError::vba(
                53,
                format!("FileCopy source '{source}' not found"),
            ));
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

    fn rename_file(
        &mut self,
        frame: &mut Frame,
        old_path: &Expr,
        new_path: &Expr,
    ) -> Result<(), RuntimeError> {
        let old_path = self.eval_path(frame, old_path, "Name")?;
        let new_path = self.eval_path(frame, new_path, "Name")?;
        let VfsResult::Data(data) = self.vfs_call(
            VfsOperation::Read {
                path: old_path.clone(),
            },
            "Name",
        )?
        else {
            return Err(RuntimeError::vba(
                53,
                format!("Name source '{old_path}' not found"),
            ));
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
}
