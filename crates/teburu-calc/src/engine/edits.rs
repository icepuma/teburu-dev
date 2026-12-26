//! Apply workbook edits and manage calculation overlays.

use super::{
    BTreeMap, Cell, CellAddr, CellEdit, CellKey, CellValue, CoreFormula, EngineError, SheetId,
    Value, WorkbookSession,
};

impl WorkbookSession<'_> {
    /// Applies a single cell value edit to the owned workbook.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SheetNotFound`] for an unknown sheet id.
    pub fn set_cell_value(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
        value: CellValue,
    ) -> Result<(), EngineError> {
        self.apply_edit_inner(&CellEdit::SetValue {
            sheet_id: sheet_id.clone(),
            addr,
            value,
        })?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Replaces a cell with a normal formula in the owned workbook.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SheetNotFound`] for an unknown sheet id.
    pub fn set_cell_formula(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
        raw: &str,
    ) -> Result<(), EngineError> {
        self.apply_edit_inner(&CellEdit::SetFormula {
            sheet_id: sheet_id.clone(),
            addr,
            raw: raw.to_owned(),
        })?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Clears a cell in the owned workbook.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SheetNotFound`] for an unknown sheet id.
    pub fn clear_cell(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Result<(), EngineError> {
        self.apply_edit_inner(&CellEdit::Clear {
            sheet_id: sheet_id.clone(),
            addr,
        })?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Applies a batch of edits atomically (validated before mutation) and
    /// advances the revision once.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SheetNotFound`] when any edit names an unknown
    /// sheet; no edit is applied in that case.
    pub fn apply_edits<I>(&mut self, edits: I) -> Result<(), EngineError>
    where
        I: IntoIterator<Item = CellEdit>,
    {
        let edits: Vec<CellEdit> = edits.into_iter().collect();
        if edits.is_empty() {
            return Ok(());
        }
        for edit in &edits {
            if self.workbook.sheet(edit.sheet_id()).is_none() {
                return Err(EngineError::SheetNotFound(edit.sheet_id().clone()));
            }
        }
        for edit in &edits {
            let _ = self.apply_edit_inner(edit)?;
        }
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    fn apply_edit_inner(&mut self, edit: &CellEdit) -> Result<bool, EngineError> {
        let sheet_id = edit.sheet_id();
        if self.workbook.sheet(sheet_id).is_none() {
            return Err(EngineError::SheetNotFound(sheet_id.clone()));
        }
        let addr = edit.addr();
        let key = (sheet_id.clone(), addr);
        let old_was_formula = self
            .workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.cell(addr))
            .and_then(|cell| cell.formula())
            .is_some();
        let new_is_formula = matches!(edit, CellEdit::SetFormula { .. });
        // Check whether `addr` sits inside an imported dynamic-array spill
        // range (even before the first calculation or when typing the same
        // scalar value as Excel's cached spill child).
        let mut stale_anchors: Vec<(CellAddr, teburu_core::address::RangeRef)> = Vec::new();
        for (s, anchor, range) in &self.compiled.imported_spill_ranges {
            if s == sheet_id && *anchor != addr && range.contains(addr) {
                stale_anchors.push((*anchor, *range));
            }
        }
        for ((s, anchor), info) in &self.evaluation.spills {
            if s == sheet_id
                && *anchor != addr
                && info.bounds.contains(addr)
                && !stale_anchors.iter().any(|(a, _)| a == anchor)
            {
                stale_anchors.push((*anchor, info.bounds));
            }
        }
        let mut broke_imported_spill = false;
        if !stale_anchors.is_empty()
            && let Some(sheet) = self.workbook.sheet_mut(sheet_id)
        {
            for (anchor, _) in &stale_anchors {
                let found = sheet.data().get_compact(*anchor).and_then(|cell| {
                    let formula = cell.formula()?;
                    let teburu_core::sheet::FormulaKind::DynamicArray {
                        range: Some(imported),
                    } = formula.kind()
                    else {
                        return None;
                    };
                    if !imported.contains(addr) {
                        return None;
                    }
                    let updated = CoreFormula::new(
                        formula.raw_text().to_owned(),
                        teburu_core::sheet::FormulaKind::dynamic_array(None),
                    )
                    .with_cached(formula.cached_value().cloned());
                    let mut next = Cell::from_formula(updated);
                    if let Some(style) = cell.style_index() {
                        next = next.with_style_index(style);
                    }
                    if let Some(cm) = cell.metadata_cm() {
                        next = next.with_metadata_cm(cm);
                    }
                    if let Some(vm) = cell.metadata_vm() {
                        next = next.with_metadata_vm(vm);
                    }
                    Some((next, imported))
                });
                if let Some((next, imported)) = found {
                    broke_imported_spill = true;
                    sheet.data_mut().insert(*anchor, next);
                    // Remove untouched imported cached spill siblings so only
                    // real user edits (like `addr`) remain as obstructions.
                    let siblings: Vec<CellAddr> = sheet
                        .data()
                        .iter_range_compact(imported)
                        .filter(|(other, cell)| {
                            *other != *anchor && *other != addr && cell.formula().is_none()
                        })
                        .map(|(other, _)| other)
                        .collect();
                    for sibling in siblings {
                        sheet.data_mut().remove(sibling);
                        self.pending_edits.insert((sheet_id.clone(), sibling));
                    }
                    self.pending_edits.insert((sheet_id.clone(), *anchor));
                }
            }
            if broke_imported_spill {
                self.compiled.imported_spill_ranges.retain(|(s, a, _)| {
                    !(s == sheet_id && stale_anchors.iter().any(|(sa, _)| sa == a))
                });
            }
        }
        let changed = match edit {
            CellEdit::SetValue { value, .. } => {
                let old = self
                    .workbook
                    .sheet(sheet_id)
                    .and_then(|sheet| sheet.cell(addr));
                let same = old
                    .and_then(|cell| cell.value())
                    .is_some_and(|existing| existing == value);
                if (!same || broke_imported_spill)
                    && let Some(sheet) = self.workbook.sheet_mut(sheet_id)
                {
                    sheet.data_mut().set_value(addr, value.clone());
                }
                !same || broke_imported_spill
            }
            CellEdit::SetFormula { raw, .. } => {
                let old_raw = self
                    .workbook
                    .sheet(sheet_id)
                    .and_then(|sheet| sheet.cell(addr))
                    .and_then(|cell| cell.formula())
                    .map(|formula| formula.raw_text().to_owned());
                let same = old_raw.as_deref() == Some(raw.as_str());
                if !same && let Some(sheet) = self.workbook.sheet_mut(sheet_id) {
                    sheet
                        .data_mut()
                        .insert(addr, Cell::from_formula(CoreFormula::normal(raw.clone())));
                }
                !same
            }
            CellEdit::Clear { .. } => {
                let existed = self
                    .workbook
                    .sheet(sheet_id)
                    .and_then(|sheet| sheet.cell(addr))
                    .is_some();
                if existed && let Some(sheet) = self.workbook.sheet_mut(sheet_id) {
                    sheet.data_mut().remove(addr);
                }
                existed || broke_imported_spill
            }
        };
        if changed || old_was_formula || new_is_formula {
            self.pending_edits.insert(key);
            if old_was_formula || new_is_formula {
                self.pending_formula_change = true;
            }
        }
        Ok(changed)
    }

    /// Sets one runtime overlay value for a cell without mutating the workbook.
    pub fn set_overlay(&mut self, sheet_id: SheetId, addr: CellAddr, value: Value) {
        let key = (sheet_id, addr);
        if self.overlays.get(&key) == Some(&value) {
            return;
        }
        self.overlays.insert(key.clone(), value);
        self.pending_edits.insert(key);
        self.revision = self.revision.saturating_add(1);
    }

    /// Replaces all runtime overlays.
    pub fn set_overlays(&mut self, overlays: BTreeMap<CellKey, Value>) {
        if self.overlays == overlays {
            return;
        }
        for key in self.overlays.keys().chain(overlays.keys()) {
            if self.overlays.get(key) != overlays.get(key) {
                self.pending_edits.insert(key.clone());
            }
        }
        self.overlays = overlays;
        self.revision = self.revision.saturating_add(1);
    }

    /// Removes one runtime overlay.
    pub fn remove_overlay(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Option<Value> {
        let key = (sheet_id.clone(), addr);
        let removed = self.overlays.remove(&key);
        if removed.is_some() {
            self.pending_edits.insert(key);
            self.revision = self.revision.saturating_add(1);
        }
        removed
    }

    /// Clears all runtime overlays.
    pub fn clear_overlays(&mut self) {
        if self.overlays.is_empty() {
            return;
        }
        for key in self.overlays.keys() {
            self.pending_edits.insert(key.clone());
        }
        self.overlays.clear();
        self.revision = self.revision.saturating_add(1);
    }
}
