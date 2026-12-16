use super::{
    CellAddr, CellEdit, CellValue, DocumentEdit, DocumentError, EditOutcome, Formula, OverlayKind,
    SheetId, TransactionOutcome, WorkbookDocument, validate_formula_text,
};

/// Staged operation inside a [`DocumentTransaction`].
#[derive(Debug, Clone, PartialEq)]
enum TransactionOperation {
    Edit(DocumentEdit),
    Overlay {
        sheet: SheetId,
        addr: CellAddr,
        value: CellValue,
        kind: OverlayKind,
    },
    ClearOverlay {
        sheet: SheetId,
        addr: CellAddr,
    },
    SpillAnchorEdit {
        sheet: SheetId,
        addr: CellAddr,
        edit: CellEdit,
    },
    SetCachedValue {
        sheet: SheetId,
        addr: CellAddr,
        cached: Option<CellValue>,
    },
}

/// A staged, transactional batch of document mutations.
///
/// Created by [`WorkbookDocument::begin_transaction`]. Operations are staged
/// without mutating the document. [`Self::commit`] applies every staged
/// operation atomically; if any operation fails, the document (semantic
/// model, package, revision, change set, overlays, diagnostics, and reports)
/// is restored to the exact pre-transaction state. [`Self::rollback`] discards
/// the staged operations and leaves the document untouched.
#[derive(Debug)]
pub struct DocumentTransaction<'a> {
    document: &'a mut WorkbookDocument,
    snapshot: WorkbookDocument,
    operations: Vec<TransactionOperation>,
}

impl DocumentTransaction<'_> {
    /// Returns the number of staged operations.
    #[must_use]
    pub fn len(&self) -> usize {
        self.operations.len()
    }

    /// Returns whether no operations are staged.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    /// Stages a scalar value edit.
    pub fn set_value(&mut self, sheet: &SheetId, addr: CellAddr, value: CellValue) -> &mut Self {
        self.operations
            .push(TransactionOperation::Edit(DocumentEdit::set_value(
                sheet.clone(),
                addr,
                value,
            )));
        self
    }

    /// Stages a formula edit (raw text/kind preserved in the semantic model;
    /// canonical syntax is validated and emitted by the OOXML layer).
    pub fn set_formula(&mut self, sheet: &SheetId, addr: CellAddr, formula: Formula) -> &mut Self {
        self.operations
            .push(TransactionOperation::Edit(DocumentEdit::set_formula(
                sheet.clone(),
                addr,
                formula,
            )));
        self
    }

    /// Stages a normal formula edit from raw text, validating formula length
    /// and characters eagerly.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::InvalidFormula`] or
    /// [`DocumentError::FormulaTooLong`] without mutating the document.
    pub fn set_formula_text(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        text: &str,
    ) -> Result<&mut Self, DocumentError> {
        validate_formula_text(text)?;
        Ok(self.set_formula(sheet, addr, Formula::normal(text)))
    }

    /// Stages a clear edit.
    pub fn clear(&mut self, sheet: &SheetId, addr: CellAddr) -> &mut Self {
        self.operations
            .push(TransactionOperation::Edit(DocumentEdit::clear(
                sheet.clone(),
                addr,
            )));
        self
    }

    /// Stages an arbitrary typed edit.
    pub fn apply_edit(&mut self, edit: DocumentEdit) -> &mut Self {
        self.operations.push(TransactionOperation::Edit(edit));
        self
    }

    /// Stages a computed-result overlay (runtime-only; no revision bump).
    pub fn set_computed_result(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        value: CellValue,
    ) -> &mut Self {
        self.set_overlay(sheet, addr, value, OverlayKind::CalculationResult)
    }

    /// Stages a runtime-input overlay (runtime-only; no revision bump).
    pub fn set_runtime_input(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        value: CellValue,
    ) -> &mut Self {
        self.set_overlay(sheet, addr, value, OverlayKind::RuntimeInput)
    }

    /// Stages an overlay with explicit provenance kind.
    pub fn set_overlay(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        value: CellValue,
        kind: OverlayKind,
    ) -> &mut Self {
        self.operations.push(TransactionOperation::Overlay {
            sheet: sheet.clone(),
            addr,
            value,
            kind,
        });
        self
    }

    /// Stages clearing an overlay at `(sheet, addr)`.
    pub fn clear_overlay(&mut self, sheet: &SheetId, addr: CellAddr) -> &mut Self {
        self.operations.push(TransactionOperation::ClearOverlay {
            sheet: sheet.clone(),
            addr,
        });
        self
    }

    /// Stages a spill-aware edit to a dynamic-array anchor cell.
    pub fn edit_spill_anchor(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        edit: CellEdit,
    ) -> &mut Self {
        self.operations.push(TransactionOperation::SpillAnchorEdit {
            sheet: sheet.clone(),
            addr,
            edit,
        });
        self
    }

    /// Stages a committed cached-value write for an existing normal formula
    /// cell (runtime-only calculation overlays should use [`Self::set_computed_result`]
    /// instead).
    pub fn set_cached_value(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        cached: Option<CellValue>,
    ) -> &mut Self {
        self.operations.push(TransactionOperation::SetCachedValue {
            sheet: sheet.clone(),
            addr,
            cached,
        });
        self
    }

    /// Discards all staged operations. The document was never mutated during
    /// staging, and is restored to the begin snapshot defensively.
    pub fn rollback(self) {
        let DocumentTransaction {
            document, snapshot, ..
        } = self;
        *document = snapshot;
    }

    /// Applies all staged operations atomically.
    ///
    /// On any error the exact pre-transaction document state is restored and
    /// no partial mutation remains.
    ///
    /// # Errors
    ///
    /// Returns the first [`DocumentError`] encountered after restoring the
    /// snapshot.
    pub fn commit(self) -> Result<TransactionOutcome, DocumentError> {
        let DocumentTransaction {
            document,
            snapshot,
            operations,
        } = self;
        let mut applied = 0usize;
        let mut unchanged = 0usize;
        let mut overlays_changed = 0usize;
        let result = (|| -> Result<(), DocumentError> {
            for operation in operations {
                match operation {
                    TransactionOperation::Edit(edit) => match document.apply_edit(edit)? {
                        EditOutcome::Applied => applied += 1,
                        EditOutcome::Unchanged => unchanged += 1,
                    },
                    TransactionOperation::Overlay {
                        sheet,
                        addr,
                        value,
                        kind,
                    } => {
                        if document.set_overlay(&sheet, addr, value, kind)? {
                            overlays_changed += 1;
                        }
                    }
                    TransactionOperation::ClearOverlay { sheet, addr } => {
                        if document.clear_overlay(&sheet, addr) {
                            overlays_changed += 1;
                        }
                    }
                    TransactionOperation::SpillAnchorEdit { sheet, addr, edit } => {
                        let outcome = document.apply_spill_anchor_edit(&sheet, addr, edit)?;
                        let changed =
                            !outcome.cleared_children.is_empty() || outcome.anchor.is_applied();
                        if outcome.anchor.is_unchanged() && outcome.cleared_children.is_empty() {
                            unchanged += 1;
                        } else if changed {
                            applied += 1;
                        }
                    }
                    TransactionOperation::SetCachedValue {
                        sheet,
                        addr,
                        cached,
                    } => match document.set_formula_cached_value(&sheet, addr, cached)? {
                        EditOutcome::Applied => applied += 1,
                        EditOutcome::Unchanged => unchanged += 1,
                    },
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => Ok(TransactionOutcome {
                applied,
                unchanged,
                overlays_changed,
                revision: document.revision(),
            }),
            Err(error) => {
                *document = snapshot;
                Err(error)
            }
        }
    }
}
impl WorkbookDocument {
    /// Begins a transactional mutation batch.
    ///
    /// The returned [`DocumentTransaction`] stages edits/overlays without
    /// mutating this document; call [`DocumentTransaction::commit`] to apply
    /// atomically or [`DocumentTransaction::rollback`] to discard.
    pub fn begin_transaction(&mut self) -> DocumentTransaction<'_> {
        let snapshot = self.clone();
        DocumentTransaction {
            document: self,
            snapshot,
            operations: Vec::new(),
        }
    }
}
