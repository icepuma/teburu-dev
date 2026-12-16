//! Apply cell replacements, matrix writes and range clears.

use super::{
    CellAddr, CellSnapshot, CellValue, HostError, MAX_BRIDGE_RANGE_CELLS, MemoryWorkbook, RangeRef,
    check_size,
};

impl MemoryWorkbook {
    pub(super) fn replace_cells(
        &mut self,
        sheet: &str,
        changes: Vec<(CellAddr, CellSnapshot)>,
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.into()))?;
        check_size(changes.len() as u64)?;
        for (addr, _) in &changes {
            self.sheets[index].check_write(*addr)?;
        }
        let count = changes.len();
        let cells = &mut self.sheets[index].cells;
        for (addr, cell) in changes {
            let key = (addr.row(), addr.col());
            if cell.formula.is_none() && matches!(cell.value, CellValue::Empty) {
                cells.remove(&key);
            } else {
                cells.insert(key, cell);
            }
        }
        if count > 0 {
            self.revision += 1;
            self.record_effect("range.replace", sheet.to_owned(), count.to_string());
        }
        Ok(())
    }

    pub(super) fn write_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.sheets[index].check_matrix(start, values)?;
        for (row_offset, row) in values.iter().enumerate() {
            for (col_offset, value) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let key = (addr.row(), addr.col());
                if matches!(value, CellValue::Empty) {
                    self.sheets[index].cells.remove(&key);
                } else {
                    self.sheets[index].cells.insert(
                        key,
                        CellSnapshot {
                            value: value.clone(),
                            formula: None,
                        },
                    );
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    pub(super) fn write_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.sheets[index].check_matrix(start, formulas)?;
        for (row_offset, row) in formulas.iter().enumerate() {
            for (col_offset, formula) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let key = (addr.row(), addr.col());
                if formula.trim().is_empty() {
                    self.sheets[index].cells.remove(&key);
                } else {
                    let text = if formula.trim_start().starts_with('=') {
                        formula.trim().to_string()
                    } else {
                        format!("={}", formula.trim())
                    };
                    self.sheets[index].cells.insert(
                        key,
                        CellSnapshot {
                            value: CellValue::Empty,
                            formula: Some(text),
                        },
                    );
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    pub(super) fn erase_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        if range.cell_count() > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells: range.cell_count(),
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        let sheet_name = self.sheets[index].name.clone();
        for row in range.top_left().row()..=range.bottom_right().row() {
            for col in range.top_left().col()..=range.bottom_right().col() {
                self.sheets[index].cells.remove(&(row, col));
                if clear_formats {
                    self.sheets[index].protection.remove(&(row, col));
                    self.interiors.remove(&(sheet_name.clone(), row, col));
                    self.fonts.remove(&(sheet_name.clone(), row, col));
                    self.number_formats.remove(&(sheet_name.clone(), row, col));
                }
            }
        }
        if clear_formats {
            self.borders.retain(|(sheet, row, col, _), _| {
                sheet != &sheet_name
                    || *row < range.top_left().row()
                    || *row > range.bottom_right().row()
                    || *col < range.top_left().col()
                    || *col > range.bottom_right().col()
            });
        }
        self.revision += 1;
        Ok(())
    }
}
