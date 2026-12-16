use super::{
    CellAddr, CellOverlay, CellValue, Diagnostic, DocumentError, FidelityReport, OverlayKind,
    SheetId, WorkbookCapabilities, WorkbookDocument,
};

impl WorkbookDocument {
    /// Sets a runtime input overlay for a cell without modifying committed
    /// model content or the revision.
    ///
    /// Returns `Ok(true)` when the overlay was added/changed, `Ok(false)` when
    /// an identical overlay already existed.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::UnknownSheet`] if the sheet does not exist.
    pub fn set_overlay(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        value: CellValue,
        kind: OverlayKind,
    ) -> Result<bool, DocumentError> {
        if self.workbook.sheet(sheet).is_none() {
            return Err(DocumentError::UnknownSheet {
                sheet: sheet.clone(),
            });
        }
        let key = (sheet.clone(), addr);
        if let Some(existing) = self.overlays.get(&key)
            && existing.value == value
            && existing.kind == kind
        {
            return Ok(false);
        }
        self.overlays.insert(
            key,
            CellOverlay {
                sheet: sheet.clone(),
                addr,
                value,
                kind,
            },
        );
        Ok(true)
    }

    /// Clears the overlay at `(sheet, addr)`, returning whether one existed.
    pub fn clear_overlay(&mut self, sheet: &SheetId, addr: CellAddr) -> bool {
        self.overlays.remove(&(sheet.clone(), addr)).is_some()
    }

    /// Clears all overlays.
    pub fn clear_overlays(&mut self) {
        self.overlays.clear();
    }

    /// Returns the overlay at `(sheet, addr)`, if present.
    #[must_use]
    pub fn overlay(&self, sheet: &SheetId, addr: CellAddr) -> Option<&CellOverlay> {
        self.overlays.get(&(sheet.clone(), addr))
    }

    /// Returns the number of overlays.
    #[must_use]
    pub fn overlay_count(&self) -> usize {
        self.overlays.len()
    }

    /// Iterates overlays in deterministic `(sheet_id, cell_addr)` order.
    pub fn overlays(&self) -> impl Iterator<Item = &CellOverlay> + '_ {
        self.overlays.values()
    }

    /// Replaces the capabilities report.
    pub fn set_capabilities(&mut self, capabilities: WorkbookCapabilities) {
        self.capabilities = capabilities;
    }

    /// Replaces the fidelity report.
    pub fn set_fidelity(&mut self, fidelity: FidelityReport) {
        self.fidelity = fidelity;
    }

    /// Adds a diagnostic, keeping the collection sorted deterministically.
    pub fn push_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
        self.diagnostics.sort();
    }

    /// Removes all diagnostics.
    pub fn clear_diagnostics(&mut self) {
        self.diagnostics.clear();
    }
}
