//! Session-local locks on buffered VBA handles. No OS locks are acquired.

use super::{Expr, FileMode, Frame, Interpreter, OpenVbaFile, RuntimeError};

impl OpenVbaFile {
    pub(super) fn same_path(&self, path: &str) -> bool {
        fn parts(path: &str) -> impl Iterator<Item = &str> {
            path.split(['/', '\\'])
                .filter(|part| !part.is_empty() && *part != ".")
        }
        parts(&self.path).eq(parts(path))
    }

    fn overlaps(&self, first: u64, last: u64) -> bool {
        self.locks
            .range(..=last)
            .next_back()
            .is_some_and(|(_, end)| *end >= first)
    }
}

impl Interpreter {
    fn lock_index(&mut self, frame: &mut Frame, expr: &Expr) -> Result<u64, RuntimeError> {
        self.eval_expr(frame, expr)?
            .to_rounded_i64(1, i128::from(i32::MAX))
            .map(|n| n as u64)
            .map_err(|_| RuntimeError::vba(5, "Invalid lock position"))
    }

    pub(super) fn lock_file(
        &mut self,
        frame: &mut Frame,
        number: &Expr,
        start: Option<&Expr>,
        end: Option<&Expr>,
        unlock: bool,
    ) -> Result<(), RuntimeError> {
        let number = self.eval_file_number(frame, number, "Lock")?;
        let first = start
            .map(|expr| self.lock_index(frame, expr))
            .transpose()?
            .unwrap_or(1);
        let last = end
            .map(|expr| self.lock_index(frame, expr))
            .transpose()?
            .unwrap_or(first);
        if last < first {
            return Err(RuntimeError::vba(5, "Reversed lock range"));
        }
        let handle = self.open_file_handle(number, "Lock")?;
        let (low, high) = match handle.mode {
            _ if start.is_none() && end.is_none() => (0, u64::MAX),
            FileMode::Random => {
                let unit = handle.record_len as u64;
                ((first - 1) * unit, last * unit - 1)
            }
            FileMode::Binary => (first - 1, last - 1),
            _ => (0, u64::MAX),
        };
        if unlock {
            if handle.locks.get(&low) != Some(&high) {
                return Err(RuntimeError::vba(70, "No matching lock"));
            }
            self.open_file_handle_mut(number, "Unlock")?
                .locks
                .remove(&low);
        } else {
            if self
                .open_files
                .values()
                .any(|other| other.same_path(&handle.path) && other.overlaps(low, high))
            {
                return Err(RuntimeError::vba(70, "File region already locked"));
            }
            self.check_array_cells(handle.locks.len() + 1)?;
            self.open_file_handle_mut(number, "Lock")?
                .locks
                .insert(low, high);
        }
        Ok(())
    }
}

impl Interpreter {
    pub(super) fn check_region(
        &self,
        number: u16,
        first: usize,
        len: usize,
    ) -> Result<(), RuntimeError> {
        let handle = self.open_file_handle(number, "File access")?;
        let last = first.saturating_add(len).saturating_sub(1);
        if len > 0
            && self.open_files.values().any(|other| {
                other.number != number
                    && other.same_path(&handle.path)
                    && other.overlaps(first as u64, last as u64)
            })
        {
            return Err(RuntimeError::vba(
                70,
                "File region locked by another handle",
            ));
        }
        Ok(())
    }
}

impl OpenVbaFile {
    pub(super) fn record_offset(&self, record: Option<u16>) -> usize {
        let unit = if self.mode == FileMode::Random {
            self.record_len
        } else {
            1
        };
        record.map_or(self.position, |r| usize::from(r - 1).saturating_mul(unit))
    }
}
