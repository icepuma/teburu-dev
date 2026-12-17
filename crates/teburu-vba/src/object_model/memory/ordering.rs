//! Filter and sort worksheet rows.

use super::{
    AutoFilterInfo, CellSnapshot, CellValue, HostError, MemoryWorkbook, RangeRef, SortKeySpec,
    compare_cell_values, ranges,
};

impl MemoryWorkbook {
    pub(super) fn apply_filter(
        &mut self,
        sheet: &str,
        filter: Option<&AutoFilterInfo>,
    ) -> Result<(), HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        if let Some(info) = filter {
            self.check_range(sheet, info.range)?;
            for criterion in &info.criteria {
                if criterion.field < 1 {
                    return Err(HostError::InvalidArgument(
                        "AutoFilter field must be >= 1".to_string(),
                    ));
                }
            }
            self.auto_filters.insert(name.clone(), info.clone());
            self.revision += 1;
            self.record_effect(
                "autofilter.set",
                format!("{name}!{}", info.range),
                format!("criteria={}", info.criteria.len()),
            );
        } else {
            self.memory_sheet_mut(&name)?.filtered_rows.clear();
            self.auto_filters.remove(&name);
            self.revision += 1;
            self.record_effect("autofilter.clear", name, "");
        }
        Ok(())
    }

    pub(super) fn sort_rows(
        &mut self,
        sheet: &str,
        range: RangeRef,
        keys: &[SortKeySpec],
        has_header: bool,
    ) -> Result<(), HostError> {
        self.check_range(sheet, range)?;
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        let merges = &self.sheets[index].merges;
        if !merges.is_empty() && ranges::coordinates(range).any(|key| merges.contains_key(&key)) {
            return Err(HostError::InvalidArgument(
                "Cannot sort merged cells".into(),
            ));
        }
        let sheet_name = self.sheets[index].name.clone();
        let rows = range.row_count() as usize;
        let cols = range.col_count() as usize;
        if keys.is_empty() {
            return Err(HostError::InvalidArgument(
                "sort requires at least one key".to_string(),
            ));
        }
        for key in keys {
            if key.column_offset as usize >= cols {
                return Err(HostError::InvalidArgument(format!(
                    "sort key column offset {} outside range width {cols}",
                    key.column_offset
                )));
            }
        }
        let start_row = range.top_left().row();
        let start_col = range.top_left().col();
        let header_rows = usize::from(has_header);
        if header_rows >= rows && rows > 0 && has_header {
            return Err(HostError::InvalidArgument(
                "sort range has no data rows below header".to_string(),
            ));
        }
        let mut matrix: Vec<Vec<CellSnapshot>> = Vec::with_capacity(rows);
        for row_offset in 0..rows {
            let mut row_cells = Vec::with_capacity(cols);
            for col_offset in 0..cols {
                let row = start_row + row_offset as u32;
                let col = start_col + col_offset as u32;
                let snapshot = self.sheets[index]
                    .cells
                    .remove(&(row, col))
                    .unwrap_or_else(|| CellSnapshot::value(CellValue::Empty));
                row_cells.push(snapshot);
            }
            matrix.push(row_cells);
        }
        let body = &mut matrix[header_rows..];
        body.sort_by(|left, right| {
            for key in keys {
                let col = key.column_offset as usize;
                let ordering =
                    compare_cell_values(&left[col].value, &right[col].value, key.match_case);
                let ordering = if key.ascending {
                    ordering
                } else {
                    ordering.reverse()
                };
                if ordering != std::cmp::Ordering::Equal {
                    return ordering;
                }
            }
            std::cmp::Ordering::Equal
        });
        for (row_offset, row_cells) in matrix.into_iter().enumerate() {
            for (col_offset, snapshot) in row_cells.into_iter().enumerate() {
                let row = start_row + row_offset as u32;
                let col = start_col + col_offset as u32;
                let key = (row, col);
                if !matches!(snapshot.value, CellValue::Empty) || snapshot.formula.is_some() {
                    self.sheets[index].cells.insert(key, snapshot);
                }
            }
        }
        self.revision += 1;
        self.record_effect(
            "range.sort",
            format!("{sheet_name}!{range}"),
            format!("keys={} header={has_header}", keys.len()),
        );
        Ok(())
    }
}
