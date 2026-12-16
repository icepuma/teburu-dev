//! Manage workbook tables and scoped names.

use super::{CellValue, HostError, MemoryWorkbook, NameInfo, RangeRef, TableColumnInfo, TableInfo};

impl MemoryWorkbook {
    pub(super) fn create_table(
        &mut self,
        sheet: &str,
        name: &str,
        range: RangeRef,
        has_header: bool,
    ) -> Result<TableInfo, HostError> {
        self.check_range(sheet, range)?;
        let sheet_name = self.sheets[self.sheet_index(sheet).unwrap()].name.clone();
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.len() > 255 || trimmed.contains('\0') {
            return Err(HostError::InvalidArgument(
                "table name must be 1..=255 characters".to_string(),
            ));
        }
        if self
            .tables
            .iter()
            .any(|table| table.name.eq_ignore_ascii_case(trimmed))
        {
            return Err(HostError::InvalidArgument(format!(
                "table '{trimmed}' already exists"
            )));
        }
        let mut columns = Vec::new();
        let top = range.top_left();
        let cols = range.col_count();
        for offset in 0..cols {
            let column_name = if has_header {
                self.sheets[self.sheet_index(sheet).unwrap()]
                    .cells
                    .get(&(top.row(), top.col() + offset))
                    .map(|cell| match &cell.value {
                        CellValue::Text(text) => text.clone(),
                        CellValue::Number(number) => format!("{number}"),
                        CellValue::Bool(flag) => flag.to_string(),
                        _ => String::new(),
                    })
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or_else(|| format!("Column{}", offset + 1))
            } else {
                format!("Column{}", offset + 1)
            };
            columns.push(TableColumnInfo {
                name: column_name,
                index: offset as usize + 1,
                calculated_formula: None,
                totals_function: None,
            });
        }
        let info = TableInfo {
            name: trimmed.to_string(),
            sheet: sheet_name.clone(),
            range,
            has_header,
            has_totals: false,
            columns,
        };
        self.tables.push(info.clone());
        self.revision += 1;
        self.record_effect(
            "table.add",
            trimmed.to_string(),
            format!("{sheet_name}!{range} header={has_header}"),
        );
        Ok(info)
    }

    pub(super) fn replace_table(&mut self, table: &TableInfo) -> Result<(), HostError> {
        let Some(existing) = self
            .tables
            .iter_mut()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(&table.name))
        else {
            return Err(HostError::InvalidArgument(format!(
                "table '{}' not found",
                table.name
            )));
        };
        *existing = table.clone();
        self.revision += 1;
        self.record_effect(
            "table.update",
            table.name.clone(),
            format!("header={} totals={}", table.has_header, table.has_totals),
        );
        Ok(())
    }

    pub(super) fn change_table_name(
        &mut self,
        old_name: &str,
        new_name: &str,
    ) -> Result<(), HostError> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() || trimmed.len() > 255 || trimmed.contains('\0') {
            return Err(HostError::InvalidArgument(
                "table name must be 1..=255 characters".to_string(),
            ));
        }
        if self.tables.iter().any(|table| {
            table.name.eq_ignore_ascii_case(trimmed) && !table.name.eq_ignore_ascii_case(old_name)
        }) {
            return Err(HostError::InvalidArgument(format!(
                "table '{trimmed}' already exists"
            )));
        }
        let Some(table) = self
            .tables
            .iter_mut()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(old_name))
        else {
            return Err(HostError::InvalidArgument(format!(
                "table '{old_name}' not found"
            )));
        };
        table.name = trimmed.to_string();
        self.revision += 1;
        self.record_effect(
            "table.update",
            trimmed.to_string(),
            format!("renamed_from={old_name}"),
        );
        Ok(())
    }

    pub(super) fn remove_table(&mut self, name: &str) -> Result<(), HostError> {
        let before = self.tables.len();
        self.tables
            .retain(|table| !table.name.eq_ignore_ascii_case(name));
        if self.tables.len() == before {
            return Err(HostError::InvalidArgument(format!(
                "table '{name}' not found"
            )));
        }
        self.revision += 1;
        self.record_effect("table.delete", name.to_string(), "");
        Ok(())
    }

    pub(super) fn store_defined_name(
        &mut self,
        name: &str,
        refers_to: &str,
        scope_sheet: Option<&str>,
        hidden: bool,
    ) -> Result<(), HostError> {
        if name.trim().is_empty() || refers_to.trim().is_empty() {
            return Err(HostError::InvalidArgument(
                "name and RefersTo must be non-empty".to_string(),
            ));
        }
        let scope = match scope_sheet {
            Some(sheet) => Some(
                self.sheets[self
                    .sheet_index(sheet)
                    .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
                .name
                .clone(),
            ),
            None => None,
        };
        if let Some(record) = self
            .names
            .iter_mut()
            .find(|item| item.matches(name, scope.as_deref()))
        {
            record.refers_to = refers_to.to_owned();
            record.hidden = hidden;
        } else {
            self.names.push(NameInfo {
                name: name.to_string(),
                refers_to: refers_to.to_string(),
                scope_sheet: scope.clone(),
                hidden,
            });
        }
        self.revision += 1;
        self.record_effect(
            "name.define",
            name.to_string(),
            format!(
                "scope={} hidden={hidden} refers_to={refers_to}",
                scope.unwrap_or_default()
            ),
        );
        Ok(())
    }
}
