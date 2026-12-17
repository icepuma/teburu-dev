use super::{
    Cell, CellAddr, CellSnapshot, CellValue, DefinedName, DefinedNameScope, Formula, HostError,
    MAX_BRIDGE_RANGE_CELLS, NameInfo, RangeRef, TableColumnInfo, TableInfo, WorkbookHost,
};

/// Workbook host backed by `teburu_core::Workbook` (no OOXML/package involved).
///
/// Edits mutate the sparse core model directly; structural edits are rejected.
#[derive(Debug, Clone)]
pub struct CoreWorkbookHost {
    workbook: teburu_core::Workbook,
    active_sheet: String,
    caption: Option<String>,
    revision: u64,
    enable_events: bool,
    calculation_mode: String,
}

impl CoreWorkbookHost {
    /// Wraps a core workbook.
    #[must_use]
    pub fn new(workbook: teburu_core::Workbook) -> Self {
        let active_sheet = workbook
            .sheets()
            .first()
            .map(|sheet| sheet.name().as_str().to_string())
            .unwrap_or_default();
        let calculation_mode = workbook.calc_settings().mode().as_str().to_string();
        Self {
            workbook,
            active_sheet,
            caption: None,
            revision: 0,
            enable_events: true,
            calculation_mode,
        }
    }

    /// Returns the underlying workbook.
    #[must_use]
    pub const fn workbook(&self) -> &teburu_core::Workbook {
        &self.workbook
    }

    /// Consumes the host and returns the workbook.
    #[must_use]
    pub fn into_workbook(self) -> teburu_core::Workbook {
        self.workbook
    }

    fn sheet_index(&self, sheet: &str) -> Option<usize> {
        self.workbook
            .sheets()
            .iter()
            .position(|candidate| candidate.name().as_str() == sheet)
            .or_else(|| {
                self.workbook
                    .sheets()
                    .iter()
                    .position(|candidate| candidate.name().as_str().eq_ignore_ascii_case(sheet))
            })
    }
}

impl WorkbookHost for CoreWorkbookHost {
    fn clone_box(&self) -> Box<dyn WorkbookHost> {
        Box::new(self.clone())
    }

    fn workbook_name(&self) -> String {
        self.workbook
            .metadata()
            .title
            .clone()
            .unwrap_or_else(|| "Book1".to_string())
    }

    fn windows(&self) -> Result<Vec<super::WindowInfo>, HostError> {
        Ok(vec![super::WindowInfo {
            caption: self.caption.clone().unwrap_or_else(|| self.workbook_name()),
            active_sheet: self.active_sheet.clone(),
            ..Default::default()
        }])
    }

    fn set_window(&mut self, index: usize, window: &super::WindowInfo) -> Result<(), HostError> {
        self.caption = Some(super::windows::session_caption(
            index,
            window,
            &self.active_sheet,
        )?);
        Ok(())
    }

    fn sheet_names(&self) -> Vec<String> {
        self.workbook
            .sheets()
            .iter()
            .map(|sheet| sheet.name().as_str().to_string())
            .collect()
    }

    fn sheet_visibility(&self, sheet: &str) -> Result<String, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok(self.workbook.sheets()[index]
            .visibility()
            .as_str()
            .to_string())
    }

    fn active_sheet(&self) -> String {
        self.active_sheet.clone()
    }

    fn set_active_sheet(&mut self, sheet: &str) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.active_sheet = self.workbook.sheets()[index].name().as_str().to_string();
        Ok(())
    }

    fn cell_visible(&self, sheet: &str, addr: CellAddr) -> Result<bool, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.into()))?;
        Ok(!self.workbook.sheets()[index]
            .data()
            .is_row_hidden(addr.row()))
    }
    fn cell(&self, sheet: &str, addr: CellAddr) -> Result<Option<CellSnapshot>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        let cell = self.workbook.sheets()[index].cell(addr);
        Ok(cell.map(|cell| CellSnapshot {
            value: cell
                .cached_value()
                .cloned()
                .or_else(|| cell.value().cloned())
                .unwrap_or(CellValue::Empty),
            formula: cell.formula().map(|formula| formula.raw_text().to_string()),
        }))
    }

    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        for (row_offset, row) in values.iter().enumerate() {
            for (col_offset, value) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let sheet_ref = self
                    .workbook
                    .sheet_at_mut(index)
                    .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
                if matches!(value, CellValue::Empty) {
                    sheet_ref.data_mut().remove(addr);
                } else {
                    sheet_ref.data_mut().set_value(addr, value.clone());
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        for (row_offset, row) in formulas.iter().enumerate() {
            for (col_offset, formula) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let sheet_ref = self
                    .workbook
                    .sheet_at_mut(index)
                    .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
                if formula.trim().is_empty() {
                    sheet_ref.data_mut().remove(addr);
                } else {
                    let text = if formula.trim_start().starts_with('=') {
                        formula.trim().to_string()
                    } else {
                        format!("={}", formula.trim())
                    };
                    let mut parsed = Formula::normal(text);
                    parsed.set_cached_value(None);
                    sheet_ref
                        .data_mut()
                        .insert(addr, Cell::from_formula(parsed));
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        let _ = clear_formats;
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        if range.cell_count() > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells: range.cell_count(),
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        let sheet_ref = self
            .workbook
            .sheet_at_mut(index)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        for row in range.top_left().row()..=range.bottom_right().row() {
            for col in range.top_left().col()..=range.bottom_right().col() {
                if let Ok(addr) = CellAddr::new(row, col) {
                    sheet_ref.data_mut().remove(addr);
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn names(&self) -> Vec<NameInfo> {
        self.workbook
            .defined_names()
            .iter()
            .map(|name| NameInfo {
                name: name.name().to_string(),
                refers_to: name.refers_to().to_string(),
                scope_sheet: name.scope().sheet_id().and_then(|id| {
                    self.workbook
                        .sheet(id)
                        .map(|sheet| sheet.name().as_str().to_string())
                }),
                hidden: name.is_hidden(),
            })
            .collect()
    }

    fn define_name_full(
        &mut self,
        name: &str,
        refers_to: &str,
        scope_sheet: Option<&str>,
        hidden: bool,
    ) -> Result<(), HostError> {
        let workbook = &self.workbook;
        let scope = match scope_sheet {
            None => DefinedNameScope::Workbook,
            Some(sheet) => DefinedNameScope::Sheet(
                workbook
                    .sheet_by_name(sheet)
                    .ok_or_else(|| HostError::InvalidArgument(sheet.to_owned()))?
                    .id()
                    .clone(),
            ),
        };
        let Some(existing) = workbook.defined_name(&scope, name) else {
            if scope_sheet.is_none() && !hidden {
                return self.define_name(name, refers_to);
            }
            return Err(HostError::Unrepresentable(
                "cannot create a local or hidden name".to_owned(),
            ));
        };
        if existing.is_hidden() != hidden {
            return Err(HostError::Unrepresentable(
                "cannot change name visibility".to_owned(),
            ));
        }
        self.workbook
            .set_name_reference(
                &scope,
                name,
                refers_to.strip_prefix('=').unwrap_or(refers_to),
            )
            .map_err(|err| HostError::EditBlocked(err.to_string()))?;
        self.revision += 1;
        Ok(())
    }

    fn define_name(&mut self, name: &str, refers_to: &str) -> Result<(), HostError> {
        let defined = DefinedName::new(name, DefinedNameScope::Workbook, refers_to)
            .map_err(|err| HostError::InvalidArgument(err.to_string()))?;
        self.workbook
            .add_defined_name(defined)
            .map_err(|err| HostError::EditBlocked(err.to_string()))?;
        self.revision += 1;
        Ok(())
    }

    fn delete_name(&mut self, name: &str) -> Result<(), HostError> {
        let _ = name;
        Err(HostError::Unsupported(
            "defined-name deletion is not supported for core Workbook hosts".to_string(),
        ))
    }

    fn tables(&self) -> Vec<TableInfo> {
        self.workbook
            .tables()
            .iter()
            .map(|table| TableInfo {
                name: table.name().to_string(),
                sheet: self
                    .workbook
                    .sheet(table.sheet())
                    .map(|sheet| sheet.name().as_str().to_string())
                    .unwrap_or_default(),
                range: table.reference(),
                has_header: table.has_header_row(),
                has_totals: table.has_totals_row(),
                columns: table
                    .columns()
                    .iter()
                    .enumerate()
                    .map(|(index, column)| TableColumnInfo {
                        name: column.name().to_string(),
                        index: index + 1,
                        calculated_formula: column
                            .calculated_column_formula()
                            .map(|formula| formula.raw_text().to_string()),
                        totals_function: column.totals_row_function().map(str::to_string),
                    })
                    .collect(),
            })
            .collect()
    }

    fn recalculate(&mut self) -> Result<u64, HostError> {
        self.revision += 1;
        Ok(self.revision)
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn enable_events(&self) -> bool {
        self.enable_events
    }

    fn set_enable_events(&mut self, enabled: bool) {
        self.enable_events = enabled;
    }

    fn calculation_mode(&self) -> String {
        self.calculation_mode.clone()
    }

    fn set_calculation_mode(&mut self, mode: &str) -> Result<(), HostError> {
        let lower = mode.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "automatic" | "manual" | "automatic_except_tables"
        ) {
            return Err(HostError::InvalidArgument(format!(
                "unsupported calculation mode '{mode}'"
            )));
        }
        self.calculation_mode = lower;
        Ok(())
    }

    fn used_bounds(&self, sheet: &str) -> Result<Option<(CellAddr, CellAddr)>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok(self.workbook.sheets()[index]
            .data()
            .bounds()
            .map(|bounds| (bounds.top_left(), bounds.bottom_right())))
    }
}
