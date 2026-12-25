use std::borrow::Cow;
use std::sync::Arc;

use super::{
    BatchOutcome, Cell, CellAddr, CellChange, CellEdit, CellOverlay, CellValue, DocumentEdit,
    DocumentError, EditAllowance, EditOutcome, Formula, OverlayKind, RangeRef, Revision, SheetId,
    StructuralChange, WorkbookDocument, spill_range, validate_formula_text, with_previous_metadata,
};

pub(super) enum UndoEntry {
    Cell {
        sheet: SheetId,
        addr: CellAddr,
        old_cell: Option<Cell>,
        old_phonetic: Option<Arc<str>>,
        old_change: Option<CellChange>,
    },
    Overlay {
        sheet: SheetId,
        addr: CellAddr,
        old_overlay: Option<CellOverlay>,
    },
    SpillAnchorRemoved {
        sheet_index: usize,
        index: usize,
        addr: CellAddr,
    },
}

impl WorkbookDocument {
    pub(super) fn restore_undo_entries(
        &mut self,
        saved_revision: Revision,
        entries: Vec<UndoEntry>,
    ) {
        for entry in entries.into_iter().rev() {
            match entry {
                UndoEntry::Cell {
                    sheet,
                    addr,
                    old_cell,
                    old_phonetic,
                    old_change,
                } => {
                    if let Some(target_sheet) = self.workbook.sheet_mut(&sheet) {
                        match old_cell {
                            Some(cell) => {
                                let _ = target_sheet.data_mut().insert(addr, cell);
                                if let Some(guide) = old_phonetic {
                                    let _ = target_sheet.data_mut().set_phonetic(addr, guide);
                                }
                            }
                            None => {
                                let _ = target_sheet.data_mut().remove(addr);
                            }
                        }
                    }
                    self.changes.restore_entry(sheet, addr, old_change);
                }
                UndoEntry::Overlay {
                    sheet,
                    addr,
                    old_overlay,
                } => {
                    let key = (sheet, addr);
                    match old_overlay {
                        Some(overlay) => {
                            self.overlays.insert(key, overlay);
                        }
                        None => {
                            self.overlays.remove(&key);
                        }
                    }
                }
                UndoEntry::SpillAnchorRemoved {
                    sheet_index,
                    index,
                    addr,
                } => {
                    let anchors = self.spill_anchors.entry(sheet_index).or_default();
                    let pos = index.min(anchors.len());
                    anchors.insert(pos, addr);
                }
            }
        }
        self.revision = saved_revision;
    }

    /// Applies a single committed edit.
    ///
    /// On an actual change the sparse model is updated, the change set is
    /// updated relative to baseline, and the revision advances by one. Identical
    /// content is a no-op returning [`EditOutcome::Unchanged`]. Invalid sheets,
    /// cell-limit violations, empty/oversized/invalid formulas, edits to complex
    /// (shared/array/data-table/dynamic-array) formula cells, spill-owned cells,
    /// fidelity/protection edit blockers, and revision overflow fail closed
    /// without mutating the document.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError`] when validation or application fails.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "public API accepts owned edit values for ergonomic callers"
    )]
    pub fn apply_edit(&mut self, edit: DocumentEdit) -> Result<EditOutcome, DocumentError> {
        self.apply_edit_inner(&edit, EditAllowance::None, None)
    }

    pub(super) fn apply_edit_inner(
        &mut self,
        edit: &DocumentEdit,
        allowance: EditAllowance,
        undo: Option<&mut Vec<UndoEntry>>,
    ) -> Result<EditOutcome, DocumentError> {
        self.apply_cell_edit(edit, allowance, true, undo)
    }

    /// Removes a cell with its style and metadata.
    ///
    /// [`CellEdit::Clear`] deletes the contents and keeps the style, like
    /// Excel's Delete key. This method also drops the formatting, like Clear
    /// All. The checks and the change tracking are those of
    /// [`Self::apply_edit`].
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError`] when validation or application fails.
    pub fn remove_cell(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
    ) -> Result<EditOutcome, DocumentError> {
        let edit = DocumentEdit::clear(sheet.clone(), addr);
        self.apply_cell_edit(&edit, EditAllowance::None, false, None)
    }

    fn apply_cell_edit(
        &mut self,
        edit: &DocumentEdit,
        allowance: EditAllowance,
        keep_style: bool,
        undo: Option<&mut Vec<UndoEntry>>,
    ) -> Result<EditOutcome, DocumentError> {
        if let Some(blocker) = self.fidelity.edit_blockers().first() {
            return Err(DocumentError::UnsupportedEdit {
                reason: format!("edits blocked by fidelity report: {blocker}"),
            });
        }
        if self.protection.is_protected() {
            return Err(DocumentError::WorkbookProtected {
                protection: self.protection,
            });
        }
        let sheet_index =
            self.workbook
                .sheet_index(&edit.sheet)
                .ok_or_else(|| DocumentError::UnknownSheet {
                    sheet: edit.sheet.clone(),
                })?;
        if allowance != EditAllowance::SpillOwnedChild
            && let Some((anchor, range)) = self.spill_owner_at(sheet_index, edit.addr)
        {
            return Err(DocumentError::SpillOwnedCell {
                sheet: edit.sheet.clone(),
                addr: edit.addr,
                anchor,
                range,
            });
        }
        let current = self.workbook.sheets()[sheet_index]
            .data()
            .get_compact(edit.addr)
            .map(Cow::into_owned);
        let cleared = || {
            let style = current.as_ref().and_then(Cell::style_index);
            style
                .filter(|_| keep_style)
                .map(|style| Cell::from_value(CellValue::Empty).with_style_index(style))
        };
        let new_cell = match &edit.edit {
            CellEdit::SetValue(value) => {
                if value.is_empty() {
                    cleared()
                } else {
                    Some(with_previous_metadata(
                        Cell::from_value(value.clone()),
                        current.as_ref(),
                    ))
                }
            }
            CellEdit::SetFormula(formula) => {
                validate_formula_text(formula.raw_text())?;
                Some(with_previous_metadata(
                    Cell::from_formula(formula.clone()),
                    current.as_ref(),
                ))
            }
            CellEdit::Clear => cleared(),
        };
        if new_cell == current {
            return Ok(EditOutcome::Unchanged);
        }
        if let Some(formula) = new_cell.as_ref().and_then(Cell::formula)
            && !formula.kind().is_normal()
        {
            return Err(DocumentError::UnsupportedEdit {
                reason: format!(
                    "cannot create a {} formula; only ordinary normal formulas may be authored",
                    formula.kind().name()
                ),
            });
        }
        let complex_formula = current
            .as_ref()
            .and_then(Cell::formula)
            .filter(|formula| formula.kind().is_complex());
        if let Some(formula) = complex_formula {
            let allowed = match allowance {
                EditAllowance::None => false,
                EditAllowance::SpillOwnedChild => true,
                EditAllowance::DynamicArrayAnchor => formula.kind().is_dynamic_array(),
                EditAllowance::SharedMemberConversion => formula.kind().is_shared(),
            };
            if !allowed {
                return Err(DocumentError::UnsupportedEdit {
                    reason: format!(
                        "cell {addr} on sheet {sheet} contains a {} formula that cannot be edited losslessly",
                        formula.kind().name(),
                        addr = edit.addr,
                        sheet = self.workbook.sheets()[sheet_index].name()
                    ),
                });
            }
        }
        if current.is_none() && new_cell.is_some() {
            let count = self.workbook.cell_count();
            if count >= self.limits.max_cells {
                return Err(DocumentError::ResourceLimitExceeded {
                    limit: "max_cells",
                    actual: count.saturating_add(1),
                    maximum: self.limits.max_cells,
                });
            }
        }
        let next_revision = self
            .revision
            .checked_next()
            .ok_or(DocumentError::RevisionOverflow)?;
        if let Some(undo_log) = undo {
            let old_phonetic = self.workbook.sheets()[sheet_index]
                .data()
                .phonetic_arc(edit.addr);
            let old_change = self.changes.entry_cloned(&edit.sheet, edit.addr);
            undo_log.push(UndoEntry::Cell {
                sheet: edit.sheet.clone(),
                addr: edit.addr,
                old_cell: current.clone(),
                old_phonetic,
                old_change,
            });
        }
        let Some(sheet) = self.workbook.sheet_at_mut(sheet_index) else {
            return Err(DocumentError::UnknownSheet {
                sheet: edit.sheet.clone(),
            });
        };
        match &new_cell {
            Some(cell) => {
                let _ = sheet.data_mut().insert(edit.addr, cell.clone());
            }
            None => {
                let _ = sheet.data_mut().remove(edit.addr);
            }
        }
        self.changes
            .record(edit.sheet.clone(), edit.addr, current, new_cell);
        self.revision = next_revision;
        Ok(EditOutcome::Applied)
    }

    /// Applies an A1-addressed edit, validating the address string and grid
    /// bounds.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::InvalidCellAddress`] for malformed/out-of-bounds
    /// addresses or any error from [`Self::apply_edit`].
    pub fn apply_a1_edit(
        &mut self,
        sheet: &SheetId,
        address: &str,
        edit: CellEdit,
    ) -> Result<EditOutcome, DocumentError> {
        let addr =
            CellAddr::parse_a1(address).map_err(|error| DocumentError::InvalidCellAddress {
                address: address.to_owned(),
                error,
            })?;
        self.apply_edit(DocumentEdit {
            sheet: sheet.clone(),
            addr,
            edit,
        })
    }

    /// Applies a batch of edits atomically: if any edit fails, every applied
    /// edit is rolled back and the document state/revision/change set are
    /// unchanged.
    ///
    /// # Errors
    ///
    /// Returns the first [`DocumentError`] encountered, after rolling back.
    pub fn apply_edits<I>(&mut self, edits: I) -> Result<BatchOutcome, DocumentError>
    where
        I: IntoIterator<Item = DocumentEdit>,
    {
        let saved_revision = self.revision;
        let mut undo_log = Vec::new();
        let mut applied = 0usize;
        let mut unchanged = 0usize;
        for edit in edits {
            match self.apply_edit_inner(&edit, EditAllowance::None, Some(&mut undo_log)) {
                Ok(EditOutcome::Applied) => applied += 1,
                Ok(EditOutcome::Unchanged) => unchanged += 1,
                Err(error) => {
                    self.restore_undo_entries(saved_revision, undo_log);
                    return Err(error);
                }
            }
        }
        Ok(BatchOutcome {
            applied,
            unchanged,
            revision: self.revision,
        })
    }

    /// Writes a committed cached value onto an existing normal formula cell.
    ///
    /// Raw formula text and style/metadata attributes are preserved; the
    /// revision advances and the change set tracks the cell. Complex formula
    /// cells (shared/array/data-table/dynamic-array) fail closed; use runtime
    /// computed-result overlays for calculation-only values.
    ///
    /// # Errors
    ///
    /// Returns typed [`DocumentError`] values for unknown sheets, spill-owned
    /// cells, non-formula or complex-formula targets, guardrails, limits, or
    /// revision overflow.
    pub fn set_formula_cached_value(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        cached: Option<CellValue>,
    ) -> Result<EditOutcome, DocumentError> {
        self.set_formula_cached_value_inner(sheet, addr, cached, None)
    }

    pub(super) fn set_formula_cached_value_inner(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        cached: Option<CellValue>,
        undo: Option<&mut Vec<UndoEntry>>,
    ) -> Result<EditOutcome, DocumentError> {
        if let Some(blocker) = self.fidelity.edit_blockers().first() {
            return Err(DocumentError::UnsupportedEdit {
                reason: format!("edits blocked by fidelity report: {blocker}"),
            });
        }
        if self.protection.is_protected() {
            return Err(DocumentError::WorkbookProtected {
                protection: self.protection,
            });
        }
        let sheet_index =
            self.workbook
                .sheet_index(sheet)
                .ok_or_else(|| DocumentError::UnknownSheet {
                    sheet: sheet.clone(),
                })?;
        if let Some((anchor, range)) = self.spill_owner_at(sheet_index, addr) {
            return Err(DocumentError::SpillOwnedCell {
                sheet: sheet.clone(),
                addr,
                anchor,
                range,
            });
        }
        let current = self.workbook.sheets()[sheet_index]
            .data()
            .get_compact(addr)
            .map(Cow::into_owned)
            .ok_or_else(|| DocumentError::UnsupportedEdit {
                reason: format!("cell {addr} on sheet {sheet} is not a formula cell"),
            })?;
        let Some(formula) = current.formula() else {
            return Err(DocumentError::UnsupportedEdit {
                reason: format!("cell {addr} on sheet {sheet} is not a formula cell"),
            });
        };
        if !formula.kind().is_normal() {
            return Err(DocumentError::UnsupportedEdit {
                reason: format!(
                    "cannot write cached value for {} formula cell {addr} on sheet {sheet}",
                    formula.kind().name()
                ),
            });
        }
        if formula.cached_value() == cached.as_ref() {
            return Ok(EditOutcome::Unchanged);
        }
        let next_revision = self
            .revision
            .checked_next()
            .ok_or(DocumentError::RevisionOverflow)?;
        if let Some(undo_log) = undo {
            let old_phonetic = self.workbook.sheets()[sheet_index]
                .data()
                .phonetic_arc(addr);
            let old_change = self.changes.entry_cloned(sheet, addr);
            undo_log.push(UndoEntry::Cell {
                sheet: sheet.clone(),
                addr,
                old_cell: Some(current.clone()),
                old_phonetic,
                old_change,
            });
        }
        let mut new_cell = current.clone();
        if let Some(new_formula) = new_cell.formula_mut() {
            new_formula.set_cached_value(cached);
        }
        let Some(target_sheet) = self.workbook.sheet_at_mut(sheet_index) else {
            return Err(DocumentError::UnknownSheet {
                sheet: sheet.clone(),
            });
        };
        let _ = target_sheet.data_mut().insert(addr, new_cell.clone());
        self.changes
            .record(sheet.clone(), addr, Some(current), Some(new_cell));
        self.revision = next_revision;
        Ok(EditOutcome::Applied)
    }

    /// Sets a calculation-result overlay (runtime-only; no committed model
    /// edit, package change, or revision bump).
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::UnknownSheet`] if the sheet does not exist.
    pub fn set_computed_result(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        value: CellValue,
    ) -> Result<bool, DocumentError> {
        self.set_overlay(sheet, addr, value, OverlayKind::CalculationResult)
    }

    /// Sets a runtime-input overlay (runtime-only; no committed model edit,
    /// package change, or revision bump).
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::UnknownSheet`] if the sheet does not exist.
    pub fn set_runtime_input(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        value: CellValue,
    ) -> Result<bool, DocumentError> {
        self.set_overlay(sheet, addr, value, OverlayKind::RuntimeInput)
    }

    /// Rejects a structural workbook change with a typed error.
    ///
    /// Structural edits (row/column/sheet insertion, deletion, renaming, and
    /// moving) are post-1.0 (F3); this method always fails without mutating the
    /// document.
    ///
    /// # Errors
    ///
    /// Always returns [`DocumentError::UnsupportedStructuralChange`].
    #[expect(
        clippy::needless_pass_by_value,
        reason = "public API accepts owned edit values for ergonomic callers"
    )]
    pub fn apply_structural_change(
        &mut self,
        change: StructuralChange,
    ) -> Result<(), DocumentError> {
        Err(DocumentError::UnsupportedStructuralChange {
            operation: change.operation(),
        })
    }

    /// Validates formula length/non-empty/XML-control-character rules before
    /// staging or applying an edit.
    fn validate_formula_text_checked(text: &str) -> Result<(), DocumentError> {
        validate_formula_text(text)
    }

    /// Applies a normal formula edit from raw text after validating basic
    /// formula text limits. Leading `=` is accepted and preserved in the
    /// semantic model; emission canonicalizes through the formula front end.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::InvalidFormula`] or
    /// [`DocumentError::FormulaTooLong`] for malformed/oversized text, or any
    /// error from [`Self::apply_edit`].
    pub fn apply_formula_text(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        text: &str,
    ) -> Result<EditOutcome, DocumentError> {
        Self::validate_formula_text_checked(text)?;
        self.apply_edit(DocumentEdit::set_formula(
            sheet.clone(),
            addr,
            Formula::normal(text),
        ))
    }

    /// Returns the dynamic-array spill anchor owning `addr` (excluding the
    /// anchor itself), if the cell lies inside a declared spill range.
    #[must_use]
    pub fn spill_owner(&self, sheet: &SheetId, addr: CellAddr) -> Option<(CellAddr, RangeRef)> {
        self.spill_owner_at(self.workbook.sheet_index(sheet)?, addr)
    }

    fn spill_owner_at(&self, sheet_index: usize, addr: CellAddr) -> Option<(CellAddr, RangeRef)> {
        let data = self.workbook.sheets()[sheet_index].data();
        self.spill_anchors
            .get(&sheet_index)?
            .iter()
            .filter(|anchor| **anchor != addr)
            .find_map(|anchor| {
                let cell = data.get(*anchor)?;
                spill_range(cell)
                    .filter(|range| range.contains(addr))
                    .map(|range| (*anchor, range))
            })
    }
}
