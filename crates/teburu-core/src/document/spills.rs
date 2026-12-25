use std::borrow::Cow;

use super::{
    CellAddr, CellEdit, DocumentEdit, DocumentError, EditAllowance, EditOutcome, Formula,
    FormulaKind, SheetId, SpillAnchorOutcome, SpillRangeInfo, WorkbookDocument, edits::UndoEntry,
    spill_range, validate_formula_text,
};

impl WorkbookDocument {
    /// Returns all declared dynamic-array spill ranges on `sheet` in
    /// deterministic anchor order.
    #[must_use]
    pub fn spill_ranges(&self, sheet: &SheetId) -> Vec<SpillRangeInfo> {
        let Some(sheet_ref) = self.workbook.sheet(sheet) else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        for (anchor, cell) in sheet_ref.data().formula_candidates() {
            if let Some(range) = spill_range(cell) {
                let owned_cells = sheet_ref
                    .data()
                    .keys_range(range)
                    .filter(|addr| *addr != anchor)
                    .collect();
                ranges.push(SpillRangeInfo {
                    sheet: sheet.clone(),
                    anchor,
                    range,
                    owned_cells,
                });
            }
        }
        ranges
    }

    /// Applies an edit to a dynamic-array spill anchor safely, clearing stale
    /// spill-owned child cells within the declared spill range.
    ///
    /// The operation is atomic: on any error (unsupported anchor metadata,
    /// unsupported conversion, spilled child with conflicting formula, limit
    /// violation, revision overflow) the document is left unchanged.
    ///
    /// # Errors
    ///
    /// Returns typed [`DocumentError`] values for unknown sheets, non-anchor
    /// targets, unsupported new formula forms, anchors carrying `cm`/`vm`
    /// metadata (metadata rewrites are fail-closed), or limit/validation
    /// failures.
    pub fn apply_spill_anchor_edit(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        edit: CellEdit,
    ) -> Result<SpillAnchorOutcome, DocumentError> {
        let saved_revision = self.revision;
        let mut undo_log = Vec::new();
        match self.apply_spill_anchor_edit_with_undo(sheet, addr, edit, &mut undo_log) {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                self.restore_undo_entries(saved_revision, undo_log);
                Err(error)
            }
        }
    }

    pub(super) fn apply_spill_anchor_edit_with_undo(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        edit: CellEdit,
        undo_log: &mut Vec<UndoEntry>,
    ) -> Result<SpillAnchorOutcome, DocumentError> {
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
        let current = self.workbook.sheets()[sheet_index]
            .data()
            .get_compact(addr)
            .map(Cow::into_owned)
            .ok_or_else(|| DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "target cell is not a dynamic-array spill anchor",
            })?;
        let Some(formula) = current.formula() else {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "target cell is not a dynamic-array spill anchor",
            });
        };
        let FormulaKind::DynamicArray { range: Some(range) } = formula.kind() else {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "target cell is not a dynamic-array spill anchor with a declared range",
            });
        };
        if !range.contains(addr) {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "dynamic-array anchor does not lie inside its declared spill range",
            });
        }
        if current.metadata_cm().is_some() || current.metadata_vm().is_some() {
            return Err(DocumentError::UnsupportedEdit {
                reason: "dynamic-array anchor carries cm/vm metadata; metadata.xml rewrites are fail-closed".to_owned(),
            });
        }
        if let CellEdit::SetFormula(new_formula) = &edit
            && !new_formula.kind().is_normal()
        {
            return Err(DocumentError::UnsupportedEdit {
                reason: format!(
                    "dynamic-array anchor cannot be converted to a {} formula",
                    new_formula.kind().name()
                ),
            });
        }
        let children: Vec<CellAddr> = self.workbook.sheets()[sheet_index]
            .data()
            .keys_range(range)
            .filter(|child_addr| *child_addr != addr)
            .collect();
        for child in &children {
            if let Some(cell) = self.workbook.sheets()[sheet_index]
                .data()
                .get_compact(*child)
                && cell.formula().is_some_and(|f| !f.kind().is_normal())
            {
                return Err(DocumentError::UnsupportedEdit {
                    reason: format!(
                        "spill range {range} contains complex formula cell {child}; refusing to clear stale children"
                    ),
                });
            }
        }
        let mut cleared_children = Vec::new();
        for child in &children {
            let clear_edit = DocumentEdit::clear(sheet.clone(), *child);
            match self.apply_edit_inner(&clear_edit, EditAllowance::SpillOwnedChild, Some(undo_log))
            {
                Ok(EditOutcome::Applied) => cleared_children.push(*child),
                Ok(EditOutcome::Unchanged) => {}
                Err(error) => return Err(error),
            }
        }
        let anchor_edit = DocumentEdit {
            sheet: sheet.clone(),
            addr,
            edit,
        };
        let anchor = self.apply_edit_inner(
            &anchor_edit,
            EditAllowance::DynamicArrayAnchor,
            Some(undo_log),
        )?;
        // The new content is a value, a normal formula or a blank.
        if anchor.is_applied()
            && let Some(anchors) = self.spill_anchors.get_mut(&sheet_index)
        {
            if let Some(index) = anchors.iter().position(|anchor| *anchor == addr) {
                anchors.remove(index);
                undo_log.push(UndoEntry::SpillAnchorRemoved {
                    sheet_index,
                    index,
                    addr,
                });
            }
            if anchors.is_empty() {
                self.spill_anchors.remove(&sheet_index);
            }
        }
        Ok(SpillAnchorOutcome {
            anchor,
            cleared_children,
            revision: self.revision,
        })
    }

    /// Replaces a shared-formula member cell with an expanded normal formula.
    ///
    /// The caller (normally the OOXML layer using the shared formula front
    /// end's `expand_shared_formula` helper) supplies the translated formula
    /// text. The method verifies shared-group metadata consistency
    /// (member is not the master, lies inside the declared shared range, and
    /// the master exists with the same `si` and non-empty formula text) and
    /// fails closed on any conflict without mutating the document.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::SharedFormulaConflict`] for inconsistent shared
    /// metadata, [`DocumentError::InvalidFormula`]/[`DocumentError::FormulaTooLong`]
    /// for invalid formula text, or other typed document errors.
    pub fn apply_shared_member_conversion(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        expanded_formula: Formula,
    ) -> Result<EditOutcome, DocumentError> {
        if !expanded_formula.kind().is_normal() {
            return Err(DocumentError::UnsupportedEdit {
                reason: format!(
                    "shared-member conversion must emit a normal formula, got {}",
                    expanded_formula.kind().name()
                ),
            });
        }
        validate_formula_text(expanded_formula.raw_text())?;
        let sheet_ref = self
            .workbook
            .sheet(sheet)
            .ok_or_else(|| DocumentError::UnknownSheet {
                sheet: sheet.clone(),
            })?;
        let current = sheet_ref
            .cell(addr)
            .ok_or(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "target cell does not exist",
            })?;
        let Some(formula) = current.formula() else {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "target cell does not contain a shared formula",
            });
        };
        let FormulaKind::Shared {
            index,
            master,
            range,
        } = formula.kind()
        else {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "target cell does not contain a shared formula",
            });
        };
        let master = master.ok_or(DocumentError::SharedFormulaConflict {
            sheet: sheet.clone(),
            addr,
            reason: "shared formula master is missing",
        })?;
        let range = range.ok_or(DocumentError::SharedFormulaConflict {
            sheet: sheet.clone(),
            addr,
            reason: "shared formula range is missing",
        })?;
        if addr == master {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "editing a shared-formula master directly is unsupported; expand members instead",
            });
        }
        if !range.contains(addr) {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "member cell lies outside the declared shared-formula range",
            });
        }
        let Some(master_cell) = sheet_ref.cell(master) else {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "shared formula master cell is missing",
            });
        };
        let Some(master_formula) = master_cell.formula() else {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "shared formula master cell has no formula",
            });
        };
        match master_formula.kind() {
            FormulaKind::Shared {
                index: master_index,
                ..
            } if master_index == index => {}
            _ => {
                return Err(DocumentError::SharedFormulaConflict {
                    sheet: sheet.clone(),
                    addr,
                    reason: "shared formula master index does not match member index",
                });
            }
        }
        if master_formula.raw_text().trim().is_empty() {
            return Err(DocumentError::SharedFormulaConflict {
                sheet: sheet.clone(),
                addr,
                reason: "shared formula master text is empty",
            });
        }
        let edit = DocumentEdit::set_formula(sheet.clone(), addr, expanded_formula);
        self.apply_edit_inner(&edit, EditAllowance::SharedMemberConversion, None)
    }
}
