//! Redirect references on the staged workbook, after the last slot write.
//! This visits each surviving formula once, including overlapping moves.
use super::{MemoryWorkbook, ObjectError, transfer, vba_error};
use teburu_core::{CellValue, RangeRef};

impl MemoryWorkbook {
    pub(super) fn redirect_references(
        &mut self,
        source: &str,
        area: RangeRef,
        target: &str,
        destination: RangeRef,
    ) -> Result<(), ObjectError> {
        let rewrite = |text: &mut String, before: &str, after: &str| {
            teburu_calc::translate::rewrite_moved_references(
                text,
                (before, after),
                (source, area),
                (target, destination.top_left()),
            )
            .map_err(|e| vba_error(1004, e.to_string()))
        };
        for sheet in &mut self.sheets {
            for (&key, cell) in &mut sheet.cells {
                let Some(formula) = &mut cell.formula else {
                    continue;
                };
                let moved = sheet.name == target && destination.contains(transfer::address(key)?);
                let before = if moved { source } else { &sheet.name };
                if rewrite(formula, before, &sheet.name)? || moved {
                    cell.value = CellValue::Empty;
                }
            }
        }
        for name in &mut self.names {
            let sheet = name.scope_sheet.as_ref().unwrap_or(&self.active_sheet);
            rewrite(&mut name.refers_to, sheet, sheet)?;
        }
        for table in &mut self.tables {
            for column in &mut table.columns {
                if let Some(text) = &mut column.calculated_formula {
                    rewrite(text, &table.sheet, &table.sheet)?;
                }
            }
        }
        for ((sheet, _), rule) in &mut self.validations {
            for text in std::iter::once(&mut rule.formula1).chain(&mut rule.formula2) {
                if text.starts_with('=') {
                    rewrite(text, sheet, sheet)?;
                }
            }
        }
        for ((sheet, _), rules) in &mut self.format_conditions {
            for rule in rules {
                for text in rule.formula1.iter_mut().chain(&mut rule.formula2) {
                    if text.starts_with('=') {
                        rewrite(text, sheet, sheet)?;
                    }
                }
            }
        }
        Ok(())
    }
}
