use super::{
    CellAddr, CellEdit, CellSnapshot, CellValue, DefinedName, DefinedNameScope, Formula, HostError,
    MAX_BRIDGE_RANGE_CELLS, NameInfo, RangeRef, SheetId, TableColumnInfo, TableInfo,
    WorkbookDocument, WorkbookHost,
};

/// Workbook host backed by a `teburu_core::WorkbookDocument`.
///
/// Edits flow through `WorkbookDocument::apply_edit`/`apply_a1_edit`, honoring
/// lossless guardrails, edit blockers, and revision tracking. Structural
/// edits fail closed. `vbaProject.bin` is never touched by this bridge.
#[derive(Debug)]
pub struct DocumentWorkbookHost {
    document: WorkbookDocument,
    active_sheet: String,
    caption: Option<String>,
}

impl DocumentWorkbookHost {
    /// Wraps a core workbook document.
    #[must_use]
    pub fn new(document: WorkbookDocument) -> Self {
        let active_sheet = document
            .workbook()
            .sheets()
            .first()
            .map(|sheet| sheet.name().as_str().to_string())
            .unwrap_or_default();
        Self {
            document,
            active_sheet,
            caption: None,
        }
    }

    /// Returns the underlying document.
    #[must_use]
    pub const fn document(&self) -> &WorkbookDocument {
        &self.document
    }

    /// Consumes the host and returns the document.
    #[must_use]
    pub fn into_document(self) -> WorkbookDocument {
        self.document
    }

    fn sheet_id_and_name(&self, sheet: &str) -> Result<(SheetId, String), HostError> {
        let candidate = self
            .document
            .workbook()
            .sheets()
            .iter()
            .find(|candidate| candidate.name().as_str() == sheet)
            .or_else(|| {
                self.document
                    .workbook()
                    .sheets()
                    .iter()
                    .find(|candidate| candidate.name().as_str().eq_ignore_ascii_case(sheet))
            })
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok((
            candidate.id().clone(),
            candidate.name().as_str().to_string(),
        ))
    }
}

impl WorkbookHost for DocumentWorkbookHost {
    fn clone_box(&self) -> Box<dyn WorkbookHost> {
        Box::new(Self {
            document: self.document.clone(),
            active_sheet: self.active_sheet.clone(),
            caption: self.caption.clone(),
        })
    }

    fn workbook_name(&self) -> String {
        self.document
            .workbook()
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
        self.document
            .workbook()
            .sheets()
            .iter()
            .map(|sheet| sheet.name().as_str().to_string())
            .collect()
    }

    fn sheet_visibility(&self, sheet: &str) -> Result<String, HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        Ok(self.document.sheet(&id).map_or_else(
            || "visible".to_string(),
            |sheet| sheet.visibility().as_str().to_string(),
        ))
    }

    fn active_sheet(&self) -> String {
        self.active_sheet.clone()
    }

    fn set_active_sheet(&mut self, sheet: &str) -> Result<(), HostError> {
        let (_, name) = self.sheet_id_and_name(sheet)?;
        self.active_sheet = name;
        Ok(())
    }

    fn cell_visible(&self, sheet: &str, addr: CellAddr) -> Result<bool, HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        let sheet = self
            .document
            .sheet(&id)
            .ok_or_else(|| HostError::UnknownSheet(sheet.into()))?;
        Ok(!sheet.data().is_row_hidden(addr.row()))
    }
    fn cell(&self, sheet: &str, addr: CellAddr) -> Result<Option<CellSnapshot>, HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        Ok(self.document.cell(&id, addr).map(|cell| CellSnapshot {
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
        let (id, _) = self.sheet_id_and_name(sheet)?;
        let mut edits = Vec::new();
        for (row_offset, row) in values.iter().enumerate() {
            for (col_offset, value) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let edit = if matches!(value, CellValue::Empty) {
                    CellEdit::Clear
                } else {
                    CellEdit::SetValue(value.clone())
                };
                edits.push(teburu_core::DocumentEdit {
                    sheet: id.clone(),
                    addr,
                    edit,
                });
            }
        }
        if !edits.is_empty() {
            self.document
                .apply_edits(edits)
                .map_err(|err| HostError::EditBlocked(err.to_string()))?;
        }
        Ok(())
    }

    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        let mut edits = Vec::new();
        for (row_offset, row) in formulas.iter().enumerate() {
            for (col_offset, formula) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let edit = if formula.trim().is_empty() {
                    CellEdit::Clear
                } else {
                    let text = if formula.trim_start().starts_with('=') {
                        formula.trim().to_string()
                    } else {
                        format!("={}", formula.trim())
                    };
                    CellEdit::SetFormula(Formula::normal(text))
                };
                edits.push(teburu_core::DocumentEdit {
                    sheet: id.clone(),
                    addr,
                    edit,
                });
            }
        }
        if !edits.is_empty() {
            self.document
                .apply_edits(edits)
                .map_err(|err| HostError::EditBlocked(err.to_string()))?;
        }
        Ok(())
    }

    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        if range.cell_count() > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells: range.cell_count(),
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        if clear_formats {
            for row in range.top_left().row()..=range.bottom_right().row() {
                for col in range.top_left().col()..=range.bottom_right().col() {
                    let addr = CellAddr::new(row, col)
                        .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                    self.document
                        .remove_cell(&id, addr)
                        .map_err(|err| HostError::EditBlocked(err.to_string()))?;
                }
            }
            return Ok(());
        }
        let mut edits = Vec::new();
        for row in range.top_left().row()..=range.bottom_right().row() {
            for col in range.top_left().col()..=range.bottom_right().col() {
                let addr = CellAddr::new(row, col)
                    .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                edits.push(teburu_core::DocumentEdit {
                    sheet: id.clone(),
                    addr,
                    edit: CellEdit::Clear,
                });
            }
        }
        if !edits.is_empty() {
            self.document
                .apply_edits(edits)
                .map_err(|err| HostError::EditBlocked(err.to_string()))?;
        }
        Ok(())
    }

    fn names(&self) -> Vec<NameInfo> {
        self.document
            .workbook()
            .defined_names()
            .iter()
            .map(|name| NameInfo {
                name: name.name().to_string(),
                refers_to: name.refers_to().to_string(),
                scope_sheet: name.scope().sheet_id().and_then(|id| {
                    self.document
                        .workbook()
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
        let workbook = self.document.workbook();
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
        self.document
            .set_name_reference(
                &scope,
                name,
                refers_to.strip_prefix('=').unwrap_or(refers_to),
            )
            .map_err(|err| HostError::EditBlocked(err.to_string()))?;

        Ok(())
    }

    fn define_name(&mut self, name: &str, refers_to: &str) -> Result<(), HostError> {
        let defined = DefinedName::new(name, DefinedNameScope::Workbook, refers_to)
            .map_err(|err| HostError::InvalidArgument(err.to_string()))?;
        let _ = defined;
        Err(HostError::Unsupported(
            "defined-name mutation requires a document API that is not exposed in this slice"
                .to_string(),
        ))
    }

    fn tables(&self) -> Vec<TableInfo> {
        self.document
            .workbook()
            .tables()
            .iter()
            .map(|table| TableInfo {
                name: table.name().to_string(),
                sheet: self
                    .document
                    .workbook()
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
        Ok(self.document.revision().get())
    }

    fn revision(&self) -> u64 {
        self.document.revision().get()
    }

    fn enable_events(&self) -> bool {
        true
    }

    fn set_enable_events(&mut self, enabled: bool) {
        let _ = enabled;
    }

    fn used_bounds(&self, sheet: &str) -> Result<Option<(CellAddr, CellAddr)>, HostError> {
        let (id, _) = self.sheet_id_and_name(sheet)?;
        Ok(self
            .document
            .workbook()
            .sheet(&id)
            .and_then(|sheet| sheet.data().bounds())
            .map(|bounds| (bounds.top_left(), bounds.bottom_right())))
    }

    fn document_snapshot(&self) -> Option<WorkbookDocument> {
        Some(self.document.clone())
    }

    fn reload_document(&mut self, document: WorkbookDocument) -> Result<(), HostError> {
        let active_ok = document
            .workbook()
            .sheets()
            .iter()
            .any(|sheet| sheet.name().as_str() == self.active_sheet);
        self.active_sheet = if active_ok {
            self.active_sheet.clone()
        } else {
            document
                .workbook()
                .sheets()
                .first()
                .map(|sheet| sheet.name().as_str().to_string())
                .unwrap_or_default()
        };
        self.document = document;
        Ok(())
    }
}
