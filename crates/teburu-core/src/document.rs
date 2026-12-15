//! Workbook document lifecycle: package + sparse semantic model + committed
//! edits + overlays + revision + capabilities/fidelity reporting.
//!
//! [`WorkbookDocument`] owns an imported [`Package`] and semantic [`Workbook`]
//! along with the limits used to validate document boundaries. No OOXML
//! parsing or emission happens here; instead the document provides:
//!
//! - construction/validation ([`WorkbookDocument::new`]),
//! - F0 pass-through eligibility ([`WorkbookDocument::is_f0_eligible`]),
//! - typed committed cell edits ([`DocumentEdit`]) with deterministic
//!   [`ChangeSet`] tracking against the imported baseline and revision bumps,
//! - distinct runtime input / calculation-result overlays ([`CellOverlay`]),
//! - fail-closed rejection of unsupported structural changes, complex formula
//!   edits, and fidelity edit blockers.
//!
//! Committed edits mutate the in-memory semantic model only; XML patching and
//! emission belong to later milestones.

use std::collections::BTreeMap;
use std::fmt;

use crate::address::{AddressError, CellAddr, RangeRef};
use crate::diagnostic::Diagnostic;
use crate::ids::{Revision, SheetId};
use crate::limits::{LimitError, Limits};
use crate::package::Package;
use crate::sheet::{Cell, Formula, FormulaKind, Sheet, SheetKind};
use crate::value::CellValue;
use crate::workbook::{Workbook, WorkbookError};

/// Maximum formula text length accepted by the document mutation API
/// (matching Excel's 8192-character formula limit; counted in UTF-8 bytes by
/// the formula front end).
pub const MAX_FORMULA_TEXT_BYTES: usize = 8192;

/// Edit protection state detected for a workbook.
///
/// Signed, IRM-protected, and encrypted workbooks are pass-through-only by
/// default; mutating them requires explicitly clearing the protection state
/// and any corresponding fidelity blocker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum EditProtection {
    /// No protection marker detected.
    #[default]
    None,
    /// A package digital signature is present.
    DigitalSignature,
    /// An information-rights-management (IRM) protection marker is present.
    Irm,
    /// The container/package is encrypted.
    Encrypted,
}

impl EditProtection {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::DigitalSignature => "digital_signature",
            Self::Irm => "irm",
            Self::Encrypted => "encrypted",
        }
    }

    /// Returns whether edits are blocked by this protection state.
    #[must_use]
    pub const fn is_protected(self) -> bool {
        !matches!(self, Self::None)
    }
}

impl fmt::Display for EditProtection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Errors produced by workbook document construction or mutations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentError {
    /// The supplied limits failed [`Limits::validate`].
    Limit(LimitError),
    /// The semantic workbook failed validation.
    Workbook(WorkbookError),
    /// A document edit referenced a sheet id that is not in the workbook.
    UnknownSheet {
        /// Missing sheet id.
        sheet: SheetId,
    },
    /// An A1 address string could not be parsed or was out of bounds.
    InvalidCellAddress {
        /// Rejected address text.
        address: String,
        /// Address parse error.
        error: AddressError,
    },
    /// A document or package resource budget was exceeded.
    ResourceLimitExceeded {
        /// Stable limit name.
        limit: &'static str,
        /// Observed/requested value.
        actual: u64,
        /// Configured maximum.
        maximum: u64,
    },
    /// The edit is unsupported or cannot be applied losslessly.
    UnsupportedEdit {
        /// Human-readable reason.
        reason: String,
    },
    /// A formula edit supplied empty or otherwise invalid formula text.
    InvalidFormula {
        /// Human-readable reason.
        reason: &'static str,
    },
    /// Structural workbook changes (row/column/sheet edits) are not supported.
    UnsupportedStructuralChange {
        /// Stable operation name.
        operation: &'static str,
    },
    /// The document revision counter would overflow `u64`.
    RevisionOverflow,
    /// Formula text exceeds [`MAX_FORMULA_TEXT_BYTES`].
    FormulaTooLong {
        /// Observed UTF-8 byte length.
        length: usize,
        /// Maximum allowed byte length.
        maximum: usize,
    },
    /// The workbook carries an edit-protection marker (signature/IRM/encryption)
    /// and edits are refused by default.
    WorkbookProtected {
        /// Detected protection state.
        protection: EditProtection,
    },
    /// A cell is owned by a dynamic-array spill range; only the spill anchor
    /// (via the spill-aware mutation API) may be edited.
    SpillOwnedCell {
        /// Owning sheet.
        sheet: SheetId,
        /// Attempted target cell.
        addr: CellAddr,
        /// Spill anchor cell.
        anchor: CellAddr,
        /// Declared spill range.
        range: RangeRef,
    },
    /// A shared-formula member could not be safely converted/edited because
    /// the shared group metadata is missing or inconsistent.
    SharedFormulaConflict {
        /// Owning sheet.
        sheet: SheetId,
        /// Target cell.
        addr: CellAddr,
        /// Stable reason description.
        reason: &'static str,
    },
}

impl fmt::Display for DocumentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit(error) => write!(formatter, "{error}"),
            Self::Workbook(error) => write!(formatter, "{error}"),
            Self::UnknownSheet { sheet } => write!(formatter, "unknown sheet {sheet}"),
            Self::InvalidCellAddress { address, error } => {
                write!(formatter, "invalid cell address {address:?}: {error}")
            }
            Self::ResourceLimitExceeded {
                limit,
                actual,
                maximum,
            } => write!(
                formatter,
                "resource limit '{limit}' exceeded: {actual} > {maximum}"
            ),
            Self::UnsupportedEdit { reason } => write!(formatter, "unsupported edit: {reason}"),
            Self::InvalidFormula { reason } => write!(formatter, "invalid formula: {reason}"),
            Self::UnsupportedStructuralChange { operation } => write!(
                formatter,
                "unsupported structural change {operation:?} (structural edits are post-1.0)"
            ),
            Self::RevisionOverflow => formatter.write_str("document revision overflowed u64"),
            Self::FormulaTooLong { length, maximum } => write!(
                formatter,
                "formula text is {length} bytes, exceeding limit {maximum}"
            ),
            Self::WorkbookProtected { protection } => {
                write!(
                    formatter,
                    "workbook edits are blocked by protection state '{protection}'"
                )
            }
            Self::SpillOwnedCell {
                sheet,
                addr,
                anchor,
                range,
            } => write!(
                formatter,
                "cell {addr} on sheet {sheet} is owned by dynamic-array spill anchor {anchor} (range {range})"
            ),
            Self::SharedFormulaConflict {
                sheet,
                addr,
                reason,
            } => write!(
                formatter,
                "shared-formula edit conflict at {sheet}!{addr}: {reason}"
            ),
        }
    }
}

impl std::error::Error for DocumentError {}

impl DocumentError {
    /// Returns a stable machine-readable error code.
    #[must_use]
    pub const fn stable_code(&self) -> &'static str {
        match self {
            Self::Limit(_) => "document.limit",
            Self::Workbook(_) => "document.workbook_invalid",
            Self::UnknownSheet { .. } => "document.unknown_sheet",
            Self::InvalidCellAddress { .. } => "document.invalid_cell_address",
            Self::ResourceLimitExceeded { .. } => "document.resource_limit",
            Self::UnsupportedEdit { .. } => "document.unsupported_edit",
            Self::InvalidFormula { .. } => "document.invalid_formula",
            Self::UnsupportedStructuralChange { .. } => "document.unsupported_structural_change",
            Self::RevisionOverflow => "document.revision_overflow",
            Self::FormulaTooLong { .. } => "document.formula_too_long",
            Self::WorkbookProtected { .. } => "document.workbook_protected",
            Self::SpillOwnedCell { .. } => "document.spill_owned_cell",
            Self::SharedFormulaConflict { .. } => "document.shared_formula_conflict",
        }
    }
}

impl From<LimitError> for DocumentError {
    fn from(error: LimitError) -> Self {
        Self::Limit(error)
    }
}

impl From<WorkbookError> for DocumentError {
    fn from(error: WorkbookError) -> Self {
        Self::Workbook(error)
    }
}

/// Structural workbook operations that are explicitly unsupported until F3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructuralChange {
    /// Insert rows into a sheet.
    InsertRows {
        /// Target sheet.
        sheet: SheetId,
        /// One-based row at which to insert.
        at_row: u32,
        /// Number of rows to insert.
        count: u32,
    },
    /// Delete rows from a sheet.
    DeleteRows {
        /// Target sheet.
        sheet: SheetId,
        /// One-based row at which to start deleting.
        at_row: u32,
        /// Number of rows to delete.
        count: u32,
    },
    /// Insert columns into a sheet.
    InsertColumns {
        /// Target sheet.
        sheet: SheetId,
        /// One-based column at which to insert.
        at_col: u32,
        /// Number of columns to insert.
        count: u32,
    },
    /// Delete columns from a sheet.
    DeleteColumns {
        /// Target sheet.
        sheet: SheetId,
        /// One-based column at which to start deleting.
        at_col: u32,
        /// Number of columns to delete.
        count: u32,
    },
    /// Add a sheet.
    AddSheet {
        /// New sheet name.
        name: String,
        /// New sheet kind.
        kind: SheetKind,
    },
    /// Remove a sheet.
    RemoveSheet {
        /// Target sheet.
        sheet: SheetId,
    },
    /// Rename a sheet.
    RenameSheet {
        /// Target sheet.
        sheet: SheetId,
        /// New name.
        new_name: String,
    },
    /// Move/reorder a sheet.
    MoveSheet {
        /// Target sheet.
        sheet: SheetId,
        /// Destination tab index.
        to_index: usize,
    },
}

impl StructuralChange {
    /// Returns the stable operation name.
    #[must_use]
    pub const fn operation(&self) -> &'static str {
        match self {
            Self::InsertRows { .. } => "insert_rows",
            Self::DeleteRows { .. } => "delete_rows",
            Self::InsertColumns { .. } => "insert_columns",
            Self::DeleteColumns { .. } => "delete_columns",
            Self::AddSheet { .. } => "add_sheet",
            Self::RemoveSheet { .. } => "remove_sheet",
            Self::RenameSheet { .. } => "rename_sheet",
            Self::MoveSheet { .. } => "move_sheet",
        }
    }
}

/// Payload of a single cell edit.
#[derive(Debug, Clone, PartialEq)]
pub enum CellEdit {
    /// Set a scalar value. [`CellValue::Empty`] clears the cell.
    SetValue(CellValue),
    /// Set a formula with raw text, kind metadata, and optional cached value.
    SetFormula(Formula),
    /// Clear the cell (remove it from sparse storage).
    Clear,
}

/// A typed committed cell edit targeting a sheet and cell.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentEdit {
    /// Target sheet id.
    pub sheet: SheetId,
    /// Target cell address.
    pub addr: CellAddr,
    /// Edit payload.
    pub edit: CellEdit,
}

impl DocumentEdit {
    /// Creates a `SetValue` edit.
    #[must_use]
    pub fn set_value(sheet: SheetId, addr: CellAddr, value: CellValue) -> Self {
        Self {
            sheet,
            addr,
            edit: CellEdit::SetValue(value),
        }
    }

    /// Creates a `SetFormula` edit.
    #[must_use]
    pub fn set_formula(sheet: SheetId, addr: CellAddr, formula: Formula) -> Self {
        Self {
            sheet,
            addr,
            edit: CellEdit::SetFormula(formula),
        }
    }

    /// Creates a `SetFormula` edit from raw formula text (leading `=` is
    /// accepted). Formula syntax/canonicalization is validated by the
    /// `teburu-formula` front end at emission; the document enforces length,
    /// non-empty, and XML-character limits before mutating.
    #[must_use]
    pub fn set_formula_text(sheet: SheetId, addr: CellAddr, text: impl Into<String>) -> Self {
        Self::set_formula(sheet, addr, Formula::normal(text))
    }

    /// Creates a `Clear` edit.
    #[must_use]
    pub fn clear(sheet: SheetId, addr: CellAddr) -> Self {
        Self {
            sheet,
            addr,
            edit: CellEdit::Clear,
        }
    }
}

/// Result of applying a single edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditOutcome {
    /// The model changed and the revision advanced.
    Applied,
    /// The edit was a no-op (content already matched) and nothing changed.
    Unchanged,
}

impl EditOutcome {
    /// Returns whether the edit was applied.
    #[must_use]
    pub const fn is_applied(self) -> bool {
        matches!(self, Self::Applied)
    }

    /// Returns whether the edit was a no-op.
    #[must_use]
    pub const fn is_unchanged(self) -> bool {
        matches!(self, Self::Unchanged)
    }
}

/// Result summary of an atomic batch of edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchOutcome {
    /// Number of edits that changed the model.
    pub applied: usize,
    /// Number of no-op edits.
    pub unchanged: usize,
    /// Document revision after the batch.
    pub revision: Revision,
}

/// Result summary of a committed document transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransactionOutcome {
    /// Number of cell edits that changed the model.
    pub applied: usize,
    /// Number of no-op cell edits.
    pub unchanged: usize,
    /// Number of overlay entries added/changed/removed.
    pub overlays_changed: usize,
    /// Document revision after the transaction.
    pub revision: Revision,
}

/// Information about a dynamic-array spill range anchored on a sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpillRangeInfo {
    /// Owning sheet id.
    pub sheet: SheetId,
    /// Anchor cell carrying the dynamic-array formula.
    pub anchor: CellAddr,
    /// Declared spill range (`<f t="dynamic" ref="...">`).
    pub range: RangeRef,
    /// Stored cells inside the range excluding the anchor, sorted row-major.
    pub owned_cells: Vec<CellAddr>,
}

/// Outcome of a spill-aware anchor edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpillAnchorOutcome {
    /// Outcome for the anchor cell edit itself.
    pub anchor: EditOutcome,
    /// Stale spill-owned child cells removed by the edit (row-major).
    pub cleared_children: Vec<CellAddr>,
    /// Document revision after the operation.
    pub revision: Revision,
}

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

/// A committed change relative to the imported baseline.
#[derive(Debug, Clone, PartialEq)]
pub struct CellChange {
    sheet: SheetId,
    addr: CellAddr,
    baseline: Option<Cell>,
    current: Option<Cell>,
}

impl CellChange {
    /// Returns the changed sheet id.
    #[must_use]
    pub const fn sheet(&self) -> &SheetId {
        &self.sheet
    }

    /// Returns the changed cell address.
    #[must_use]
    pub const fn addr(&self) -> CellAddr {
        self.addr
    }

    /// Returns the cell as imported (baseline), if present.
    #[must_use]
    pub const fn baseline(&self) -> Option<&Cell> {
        self.baseline.as_ref()
    }

    /// Returns the current committed cell content, if present.
    #[must_use]
    pub const fn current(&self) -> Option<&Cell> {
        self.current.as_ref()
    }

    /// Returns whether this change added a new cell relative to baseline.
    #[must_use]
    pub const fn is_insertion(&self) -> bool {
        self.baseline.is_none() && self.current.is_some()
    }

    /// Returns whether this change removed a baseline cell.
    #[must_use]
    pub const fn is_deletion(&self) -> bool {
        self.baseline.is_some() && self.current.is_none()
    }
}

/// Deterministic set of dirty cells and sheets relative to the imported
/// baseline.
///
/// Entries are keyed by `(sheet_id, cell_addr)` in a [`BTreeMap`], so iteration
/// is stable (sheet id, then row-major cell address). Editing a cell back to
/// its baseline content removes it from the change set even though the document
/// revision still advances for the actual edits.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChangeSet {
    entries: BTreeMap<(SheetId, CellAddr), CellChange>,
}

impl ChangeSet {
    /// Creates an empty change set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether no cells differ from the baseline.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of dirty cells.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Iterates dirty cells deterministically.
    pub fn iter(&self) -> impl Iterator<Item = &CellChange> + '_ {
        self.entries.values()
    }

    /// Returns the change entry for a cell, if dirty.
    #[must_use]
    pub fn get(&self, sheet: &SheetId, addr: CellAddr) -> Option<&CellChange> {
        self.entries.get(&(sheet.clone(), addr))
    }

    /// Returns whether any cell on `sheet` is dirty.
    #[must_use]
    pub fn contains_sheet(&self, sheet: &SheetId) -> bool {
        self.entries
            .keys()
            .any(|(entry_sheet, _)| entry_sheet == sheet)
    }

    /// Returns dirty sheet ids in sorted (sheet-id) order.
    #[must_use]
    pub fn dirty_sheets(&self) -> Vec<SheetId> {
        let mut sheets: Vec<SheetId> = Vec::new();
        for (sheet, _) in self.entries.keys() {
            if sheets.last() != Some(sheet) {
                sheets.push(sheet.clone());
            }
        }
        sheets
    }

    fn record(
        &mut self,
        sheet: SheetId,
        addr: CellAddr,
        current_before: Option<Cell>,
        current_after: Option<Cell>,
    ) {
        let key = (sheet.clone(), addr);
        let baseline = match self.entries.get(&key) {
            Some(existing) => existing.baseline.clone(),
            None => current_before,
        };
        if current_after == baseline {
            self.entries.remove(&key);
        } else {
            self.entries.insert(
                key,
                CellChange {
                    sheet,
                    addr,
                    baseline,
                    current: current_after,
                },
            );
        }
    }
}

/// Provenance kind of an in-memory overlay value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OverlayKind {
    /// Runtime input override supplied for what-if calculation.
    RuntimeInput,
    /// Calculation result overlay.
    CalculationResult,
}

impl OverlayKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeInput => "runtime_input",
            Self::CalculationResult => "calculation_result",
        }
    }
}

/// An overlay value for a cell, distinct from committed document edits.
#[derive(Debug, Clone, PartialEq)]
pub struct CellOverlay {
    sheet: SheetId,
    addr: CellAddr,
    value: CellValue,
    kind: OverlayKind,
}

impl CellOverlay {
    /// Returns the sheet id.
    #[must_use]
    pub const fn sheet(&self) -> &SheetId {
        &self.sheet
    }

    /// Returns the cell address.
    #[must_use]
    pub const fn addr(&self) -> CellAddr {
        self.addr
    }

    /// Returns the overlay value.
    #[must_use]
    pub const fn value(&self) -> &CellValue {
        &self.value
    }

    /// Returns the overlay provenance kind.
    #[must_use]
    pub const fn kind(&self) -> OverlayKind {
        self.kind
    }
}

/// Summary of workbook/package features detected for downstream capabilities
/// reporting.
///
/// OOXML analysis can extend or replace this report; every flag is additive and
/// deterministic.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkbookCapabilities {
    /// A `vbaProject.bin` part is present.
    pub has_vba_project: bool,
    /// The workbook has external-link references.
    pub has_external_links: bool,
    /// The workbook defines one or more tables.
    pub has_tables: bool,
    /// The workbook defines one or more defined names.
    pub has_defined_names: bool,
    /// At least one cell uses shared-formula metadata.
    pub has_shared_formulas: bool,
    /// At least one cell uses legacy array-formula metadata.
    pub has_array_formulas: bool,
    /// At least one cell uses dynamic-array formula metadata.
    pub has_dynamic_array_formulas: bool,
    /// At least one cell uses data-table formula metadata.
    pub has_data_table_formulas: bool,
    /// The workbook contains non-worksheet sheets (chart/dialog/macro).
    pub has_non_worksheet_sheets: bool,
    /// The workbook contains hidden or very-hidden sheets.
    pub has_hidden_sheets: bool,
}

impl WorkbookCapabilities {
    /// Detects capability flags by scanning the workbook and package.
    #[must_use]
    pub fn detect(workbook: &Workbook, package: &Package) -> Self {
        let mut capabilities = Self {
            has_vba_project: package.vba_project_part().is_some(),
            has_external_links: !workbook.external_links().is_empty(),
            has_tables: !workbook.tables().is_empty(),
            has_defined_names: !workbook.defined_names().is_empty(),
            ..Self::default()
        };
        for sheet in workbook.sheets() {
            if sheet.kind() != SheetKind::Worksheet {
                capabilities.has_non_worksheet_sheets = true;
            }
            if !sheet.visibility().is_visible() {
                capabilities.has_hidden_sheets = true;
            }
            for (_, cell) in sheet.data().iter() {
                if let Some(formula) = cell.formula() {
                    match formula.kind() {
                        FormulaKind::Normal => {}
                        FormulaKind::Shared { .. } => capabilities.has_shared_formulas = true,
                        FormulaKind::Array { .. } => capabilities.has_array_formulas = true,
                        FormulaKind::DataTable { .. } => {
                            capabilities.has_data_table_formulas = true;
                        }
                        FormulaKind::DynamicArray { .. } => {
                            capabilities.has_dynamic_array_formulas = true;
                        }
                    }
                }
            }
        }
        capabilities
    }
}

/// Fidelity report recording opaque features, edit blockers, and notes.
///
/// The OOXML layer populates this report with detected preserved-only features
/// (drawings, pivots, signatures, etc.) and fail-closed edit blockers.
/// Document edits are rejected while any edit blocker is present.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FidelityReport {
    opaque_features: Vec<String>,
    edit_blockers: Vec<String>,
    notes: Vec<String>,
}

impl FidelityReport {
    /// Creates an empty fidelity report.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records an opaque feature tag that is preserved but not semantically
    /// modeled (deduplicated, insertion order preserved).
    pub fn add_opaque_feature(&mut self, feature: impl Into<String>) {
        let feature = feature.into();
        if !self.opaque_features.contains(&feature) {
            self.opaque_features.push(feature);
        }
    }

    /// Records a reason that lossless edits must be rejected (deduplicated).
    pub fn add_edit_blocker(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        if !self.edit_blockers.contains(&reason) {
            self.edit_blockers.push(reason);
        }
    }

    /// Adds a free-form note.
    pub fn add_note(&mut self, note: impl Into<String>) {
        self.notes.push(note.into());
    }

    /// Returns recorded opaque feature tags.
    #[must_use]
    pub fn opaque_features(&self) -> &[String] {
        &self.opaque_features
    }

    /// Returns recorded edit blockers.
    #[must_use]
    pub fn edit_blockers(&self) -> &[String] {
        &self.edit_blockers
    }

    /// Returns recorded notes.
    #[must_use]
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Returns whether the report has no features, blockers, or notes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.opaque_features.is_empty() && self.edit_blockers.is_empty() && self.notes.is_empty()
    }

    /// Returns whether any edit blocker is recorded.
    #[must_use]
    pub fn blocks_edits(&self) -> bool {
        !self.edit_blockers.is_empty()
    }
}

/// Emission readiness summary for a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmissionReadiness {
    /// Document is untouched and original archive bytes are stored: F0
    /// pass-through is eligible.
    PassThrough,
    /// Document has committed edits, overlays, or a modified package: modified
    /// emission is required.
    Modified,
}

impl EmissionReadiness {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PassThrough => "pass_through",
            Self::Modified => "modified",
        }
    }
}

/// Workbook document lifecycle owner.
///
/// Holds an imported [`Package`], the semantic [`Workbook`], limits, the
/// initial baseline revision, committed [`ChangeSet`], distinct runtime/calc
/// overlays, diagnostics, capabilities, and fidelity report.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkbookDocument {
    package: Package,
    workbook: Workbook,
    revision: Revision,
    baseline_revision: Revision,
    limits: Limits,
    changes: ChangeSet,
    overlays: BTreeMap<(SheetId, CellAddr), CellOverlay>,
    diagnostics: Vec<Diagnostic>,
    capabilities: WorkbookCapabilities,
    fidelity: FidelityReport,
    protection: EditProtection,
}

impl WorkbookDocument {
    /// Constructs a document from an imported package and validated workbook.
    ///
    /// Validates limits, workbook invariants, package resource limits, and the
    /// total sparse cell count against `limits.max_cells`. The initial revision
    /// is [`Revision::ZERO`].
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError`] if limits/workbook/package validation fails.
    pub fn new(
        package: Package,
        workbook: Workbook,
        limits: Limits,
    ) -> Result<Self, DocumentError> {
        limits.validate()?;
        workbook.validate()?;
        validate_package_limits(&package, &limits)?;
        let cell_count = workbook.cell_count();
        if cell_count > limits.max_cells {
            return Err(DocumentError::ResourceLimitExceeded {
                limit: "max_cells",
                actual: cell_count,
                maximum: limits.max_cells,
            });
        }
        let capabilities = WorkbookCapabilities::detect(&workbook, &package);
        Ok(Self {
            package,
            workbook,
            revision: Revision::ZERO,
            baseline_revision: Revision::ZERO,
            limits,
            changes: ChangeSet::new(),
            overlays: BTreeMap::new(),
            diagnostics: Vec::new(),
            capabilities,
            fidelity: FidelityReport::new(),
            protection: EditProtection::None,
        })
    }

    /// Constructs a document with an explicit starting revision.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError`] under the same conditions as [`Self::new`].
    pub fn new_with_revision(
        package: Package,
        workbook: Workbook,
        limits: Limits,
        revision: Revision,
    ) -> Result<Self, DocumentError> {
        let mut document = Self::new(package, workbook, limits)?;
        document.revision = revision;
        document.baseline_revision = revision;
        Ok(document)
    }

    /// Replaces the starting revision (builder style), resetting the baseline
    /// revision used for pristine/F0 checks.
    #[must_use]
    pub const fn with_revision(mut self, revision: Revision) -> Self {
        self.revision = revision;
        self.baseline_revision = revision;
        self
    }

    /// Replaces the current revision without changing the baseline revision
    /// used for pristine/F0 checks.
    #[must_use]
    pub const fn with_revision_preserving_baseline(mut self, revision: Revision) -> Self {
        self.revision = revision;
        self
    }

    /// Replaces the fidelity report (builder style).
    #[must_use]
    pub fn with_fidelity(mut self, fidelity: FidelityReport) -> Self {
        self.fidelity = fidelity;
        self
    }

    /// Replaces the capabilities report (builder style).
    #[must_use]
    pub fn with_capabilities(mut self, capabilities: WorkbookCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Replaces the edit-protection guardrail state (builder style).
    ///
    /// Signed, IRM-protected, and encrypted workbooks refuse committed edits
    /// by default with [`DocumentError::WorkbookProtected`]. Clearing the
    /// protection state is an explicit caller opt-in (and does not clear any
    /// fidelity blocker, which must also be cleared explicitly).
    #[must_use]
    pub const fn with_edit_protection(mut self, protection: EditProtection) -> Self {
        self.protection = protection;
        self
    }

    /// Replaces diagnostics (sorted deterministically).
    #[must_use]
    pub fn with_diagnostics(mut self, diagnostics: impl IntoIterator<Item = Diagnostic>) -> Self {
        self.diagnostics = diagnostics.into_iter().collect();
        self.diagnostics.sort();
        self
    }

    /// Returns the package.
    #[must_use]
    pub const fn package(&self) -> &Package {
        &self.package
    }

    /// Returns the semantic workbook.
    #[must_use]
    pub const fn workbook(&self) -> &Workbook {
        &self.workbook
    }

    /// Returns the configured limits.
    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Returns the current committed revision.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the baseline revision used for pristine/F0 checks.
    #[must_use]
    pub const fn baseline_revision(&self) -> Revision {
        self.baseline_revision
    }

    /// Returns the committed change set relative to the imported baseline.
    #[must_use]
    pub const fn changes(&self) -> &ChangeSet {
        &self.changes
    }

    /// Returns the document capabilities summary.
    #[must_use]
    pub const fn capabilities(&self) -> &WorkbookCapabilities {
        &self.capabilities
    }

    /// Returns the fidelity report.
    #[must_use]
    pub const fn fidelity(&self) -> &FidelityReport {
        &self.fidelity
    }

    /// Returns the edit-protection guardrail state.
    #[must_use]
    pub const fn edit_protection(&self) -> EditProtection {
        self.protection
    }

    /// Replaces the edit-protection guardrail state.
    pub const fn set_edit_protection(&mut self, protection: EditProtection) {
        self.protection = protection;
    }

    /// Returns whether committed edits are currently refused by guardrails
    /// (fidelity blockers or protection state).
    #[must_use]
    pub fn edits_blocked(&self) -> bool {
        self.fidelity.blocks_edits() || self.protection.is_protected()
    }

    /// Returns diagnostics attached to the document in deterministic sorted
    /// order.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Returns the sheet with the given id, if present.
    #[must_use]
    pub fn sheet(&self, sheet: &SheetId) -> Option<&Sheet> {
        self.workbook.sheet(sheet)
    }

    /// Returns the current cell at `addr` on `sheet`, if stored.
    #[must_use]
    pub fn cell(&self, sheet: &SheetId, addr: CellAddr) -> Option<&Cell> {
        self.workbook.sheet(sheet).and_then(|s| s.cell(addr))
    }

    /// Returns whether any committed cell edit differs from the baseline.
    #[must_use]
    pub fn has_committed_edits(&self) -> bool {
        !self.changes.is_empty()
    }

    /// Returns whether any runtime/calculation overlay is present.
    #[must_use]
    pub fn has_overlays(&self) -> bool {
        !self.overlays.is_empty()
    }

    /// Returns whether the document has package modifications, committed
    /// edits (including edits that have since been reverted), or overlays.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.package.is_dirty()
            || self.revision != self.baseline_revision
            || !self.changes.is_empty()
            || !self.overlays.is_empty()
    }

    /// Returns whether the document is pristine: package untouched with original
    /// archive present, no committed edits ever applied, and no overlays.
    #[must_use]
    pub fn is_pristine(&self) -> bool {
        self.package.is_pristine()
            && self.revision == self.baseline_revision
            && self.changes.is_empty()
            && self.overlays.is_empty()
    }

    /// Returns whether F0 byte-identical pass-through is eligible.
    ///
    /// Requires a pristine package with original archive bytes, no committed
    /// edits, and no overlays.
    #[must_use]
    pub fn is_f0_eligible(&self) -> bool {
        self.is_pristine()
    }

    /// Returns the emission readiness state.
    #[must_use]
    pub fn emission_readiness(&self) -> EmissionReadiness {
        if self.is_f0_eligible() {
            EmissionReadiness::PassThrough
        } else {
            EmissionReadiness::Modified
        }
    }

    /// Returns dirty sheet ids in workbook tab order.
    #[must_use]
    pub fn dirty_sheets(&self) -> Vec<&SheetId> {
        self.workbook
            .sheets()
            .iter()
            .map(Sheet::id)
            .filter(|sheet_id| self.changes.contains_sheet(sheet_id))
            .collect()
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
        self.apply_edit_inner(&edit, EditAllowance::None)
    }

    fn apply_edit_inner(
        &mut self,
        edit: &DocumentEdit,
        allowance: EditAllowance,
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
            && let Some((anchor, range)) =
                spill_owner_in_sheet(&self.workbook.sheets()[sheet_index], edit.addr)
        {
            return Err(DocumentError::SpillOwnedCell {
                sheet: edit.sheet.clone(),
                addr: edit.addr,
                anchor,
                range,
            });
        }
        let current = self.workbook.sheets()[sheet_index].cell(edit.addr).cloned();
        let new_cell = match &edit.edit {
            CellEdit::SetValue(value) => {
                if value.is_empty() {
                    None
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
            CellEdit::Clear => None,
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
        let saved_changes = self.changes.clone();
        let mut applied_log: Vec<(SheetId, CellAddr, Option<Cell>)> = Vec::new();
        let mut applied = 0usize;
        let mut unchanged = 0usize;
        for edit in edits {
            let before = self.cell(&edit.sheet, edit.addr).cloned();
            match self.apply_edit(edit.clone()) {
                Ok(EditOutcome::Applied) => {
                    applied += 1;
                    applied_log.push((edit.sheet, edit.addr, before));
                }
                Ok(EditOutcome::Unchanged) => unchanged += 1,
                Err(error) => {
                    for (sheet_id, addr, old_cell) in applied_log.into_iter().rev() {
                        if let Some(sheet) = self.workbook.sheet_mut(&sheet_id) {
                            match old_cell {
                                Some(cell) => {
                                    let _ = sheet.data_mut().insert(addr, cell);
                                }
                                None => {
                                    let _ = sheet.data_mut().remove(addr);
                                }
                            }
                        }
                    }
                    self.revision = saved_revision;
                    self.changes = saved_changes;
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
        if let Some((anchor, range)) =
            spill_owner_in_sheet(&self.workbook.sheets()[sheet_index], addr)
        {
            return Err(DocumentError::SpillOwnedCell {
                sheet: sheet.clone(),
                addr,
                anchor,
                range,
            });
        }
        let current = self.workbook.sheets()[sheet_index]
            .cell(addr)
            .cloned()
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
        let sheet = self.workbook.sheet(sheet)?;
        spill_owner_in_sheet(sheet, addr)
    }

    /// Returns all declared dynamic-array spill ranges on `sheet` in
    /// deterministic anchor order.
    #[must_use]
    pub fn spill_ranges(&self, sheet: &SheetId) -> Vec<SpillRangeInfo> {
        let Some(sheet_ref) = self.workbook.sheet(sheet) else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        for (anchor, cell) in sheet_ref.data().iter() {
            if let Some(formula) = cell.formula()
                && let FormulaKind::DynamicArray { range: Some(range) } = formula.kind()
            {
                let owned_cells = sheet_ref
                    .data()
                    .iter()
                    .filter(|(addr, _)| *addr != anchor && range.contains(*addr))
                    .map(|(addr, _)| addr)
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
    #[expect(
        clippy::needless_pass_by_value,
        reason = "public API accepts owned edit values for ergonomic callers"
    )]
    pub fn apply_spill_anchor_edit(
        &mut self,
        sheet: &SheetId,
        addr: CellAddr,
        edit: CellEdit,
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
            .cell(addr)
            .cloned()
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
            .iter()
            .filter(|(child_addr, _)| *child_addr != addr && range.contains(*child_addr))
            .map(|(child_addr, _)| child_addr)
            .collect();
        for child in &children {
            if let Some(cell) = self.workbook.sheets()[sheet_index].cell(*child)
                && cell.formula().is_some_and(|f| !f.kind().is_normal())
            {
                return Err(DocumentError::UnsupportedEdit {
                    reason: format!(
                        "spill range {range} contains complex formula cell {child}; refusing to clear stale children"
                    ),
                });
            }
        }
        let snapshot = self.clone();
        let mut cleared_children = Vec::new();
        for child in &children {
            let clear_edit = DocumentEdit::clear(sheet.clone(), *child);
            match self.apply_edit_inner(&clear_edit, EditAllowance::SpillOwnedChild) {
                Ok(EditOutcome::Applied) => cleared_children.push(*child),
                Ok(EditOutcome::Unchanged) => {}
                Err(error) => {
                    *self = snapshot;
                    return Err(error);
                }
            }
        }
        let anchor_edit = DocumentEdit {
            sheet: sheet.clone(),
            addr,
            edit: edit.clone(),
        };
        let anchor = match self.apply_edit_inner(&anchor_edit, EditAllowance::DynamicArrayAnchor) {
            Ok(outcome) => outcome,
            Err(error) => {
                *self = snapshot;
                return Err(error);
            }
        };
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
        self.apply_edit_inner(&edit, EditAllowance::SharedMemberConversion)
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditAllowance {
    None,
    SharedMemberConversion,
    SpillOwnedChild,
    DynamicArrayAnchor,
}

fn spill_owner_in_sheet(sheet: &Sheet, addr: CellAddr) -> Option<(CellAddr, RangeRef)> {
    for (anchor, cell) in sheet.data().iter() {
        if anchor == addr {
            continue;
        }
        if let Some(formula) = cell.formula()
            && let FormulaKind::DynamicArray { range: Some(range) } = formula.kind()
            && range.contains(addr)
        {
            return Some((anchor, range));
        }
    }
    None
}

fn validate_formula_text(text: &str) -> Result<(), DocumentError> {
    if text.len() > MAX_FORMULA_TEXT_BYTES {
        return Err(DocumentError::FormulaTooLong {
            length: text.len(),
            maximum: MAX_FORMULA_TEXT_BYTES,
        });
    }
    let body = text.strip_prefix('=').unwrap_or(text);
    if body.trim().is_empty() {
        return Err(DocumentError::InvalidFormula {
            reason: "formula text cannot be empty",
        });
    }
    if text
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n' | '\r'))
    {
        return Err(DocumentError::InvalidFormula {
            reason: "formula text contains an illegal control character",
        });
    }
    Ok(())
}

fn with_previous_metadata(mut cell: Cell, previous: Option<&Cell>) -> Cell {
    if let Some(previous) = previous {
        if let Some(style) = previous.style_index() {
            cell = cell.with_style_index(style);
        }
        if let Some(cm) = previous.metadata_cm() {
            cell = cell.with_metadata_cm(cm);
        }
        if let Some(vm) = previous.metadata_vm() {
            cell = cell.with_metadata_vm(vm);
        }
    }
    cell
}

fn validate_package_limits(package: &Package, limits: &Limits) -> Result<(), DocumentError> {
    if let Some(archive) = package.original_archive() {
        let size = archive.len() as u64;
        if size > limits.max_archive_bytes {
            return Err(DocumentError::ResourceLimitExceeded {
                limit: "max_archive_bytes",
                actual: size,
                maximum: limits.max_archive_bytes,
            });
        }
    }
    let entry_count = package.len() as u64;
    let max_entries = u64::from(limits.max_archive_entries);
    if entry_count > max_entries {
        return Err(DocumentError::ResourceLimitExceeded {
            limit: "max_archive_entries",
            actual: entry_count,
            maximum: max_entries,
        });
    }
    let mut total = 0u64;
    for part in package.parts() {
        let size = part.payload().len() as u64;
        if size > limits.max_entry_bytes {
            return Err(DocumentError::ResourceLimitExceeded {
                limit: "max_entry_bytes",
                actual: size,
                maximum: limits.max_entry_bytes,
            });
        }
        total = total.saturating_add(size);
        if total > limits.max_uncompressed_bytes {
            return Err(DocumentError::ResourceLimitExceeded {
                limit: "max_uncompressed_bytes",
                actual: total,
                maximum: limits.max_uncompressed_bytes,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        CellEdit, CellOverlay, ChangeSet, DocumentEdit, DocumentError, EditOutcome,
        EmissionReadiness, FidelityReport, OverlayKind, StructuralChange, WorkbookCapabilities,
        WorkbookDocument,
    };
    use crate::address::{CellAddr, RangeRef, SheetName};
    use crate::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation};
    use crate::ids::{Revision, SheetId, WorkbookId};
    use crate::limits::Limits;
    use crate::package::{Package, PackagePart, PartName, PartRole};
    use crate::sheet::{Cell, Formula, FormulaKind, Sheet, SheetData, SheetKind, SheetVisibility};
    use crate::value::CellValue;
    use crate::workbook::{CalcSettings, Workbook, WorkbookMetadata};

    fn workbook_id() -> WorkbookId {
        WorkbookId::derive(&[b"document-test"])
    }

    fn sheet_id(name: &str) -> SheetId {
        SheetId::derive_for_workbook(&workbook_id(), name)
    }

    fn addr(a1: &str) -> CellAddr {
        CellAddr::parse_a1(a1).expect("addr")
    }

    fn sheet(name: &str) -> Sheet {
        Sheet::new(
            sheet_id(name),
            SheetName::new(name).expect("name"),
            SheetKind::Worksheet,
        )
    }

    fn package_with_archive() -> Package {
        Package::from_parts(
            vec![
                PackagePart::new(
                    PartName::new("[Content_Types].xml").expect("name"),
                    b"<Types/>".to_vec(),
                )
                .with_role(PartRole::ContentTypes),
                PackagePart::new(
                    PartName::new("xl/workbook.xml").expect("name"),
                    b"<workbook/>".to_vec(),
                )
                .with_role(PartRole::Workbook),
            ],
            Some(b"PK-original-archive".to_vec()),
        )
        .expect("package")
    }

    fn workbook_with_sheet() -> Workbook {
        let mut workbook =
            Workbook::new(workbook_id()).with_metadata(WorkbookMetadata::new().with_title("Doc"));
        workbook.add_sheet(sheet("Sheet1")).expect("add sheet");
        workbook
    }

    fn document() -> WorkbookDocument {
        WorkbookDocument::new(
            package_with_archive(),
            workbook_with_sheet(),
            Limits::default(),
        )
        .expect("document")
    }

    #[test]
    fn new_validates_limits_workbook_and_package_resources() {
        let limits = Limits::default().with_max_xml_depth(0);
        assert_eq!(
            WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), limits,),
            Err(DocumentError::Limit(crate::limits::LimitError::Zero {
                field: "max_xml_depth"
            }))
        );

        let invalid_workbook = Workbook::new(workbook_id());
        assert_eq!(
            WorkbookDocument::new(package_with_archive(), invalid_workbook, Limits::default()),
            Err(DocumentError::Workbook(
                crate::workbook::WorkbookError::NoSheets
            ))
        );

        let small_limit = Limits::default().with_max_cells(1);
        let mut workbook = workbook_with_sheet();
        {
            let data = workbook
                .sheet_mut(&sheet_id("Sheet1"))
                .expect("sheet")
                .data_mut();
            let _ = data.set_value(addr("A1"), CellValue::number(1.0).expect("finite"));
            let _ = data.set_value(addr("B1"), CellValue::number(2.0).expect("finite"));
        }
        assert!(matches!(
            WorkbookDocument::new(package_with_archive(), workbook, small_limit),
            Err(DocumentError::ResourceLimitExceeded {
                limit: "max_cells",
                actual: 2,
                maximum: 1
            })
        ));

        let archive_limit = Limits::default().with_max_archive_bytes(2);
        assert!(matches!(
            WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), archive_limit),
            Err(DocumentError::ResourceLimitExceeded {
                limit: "max_archive_bytes",
                ..
            })
        ));
        let entry_limit = Limits::default().with_max_archive_entries(1);
        assert!(matches!(
            WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), entry_limit),
            Err(DocumentError::ResourceLimitExceeded {
                limit: "max_archive_entries",
                ..
            })
        ));
        let part_limit = Limits::default().with_max_entry_bytes(3);
        assert!(matches!(
            WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), part_limit),
            Err(DocumentError::ResourceLimitExceeded {
                limit: "max_entry_bytes",
                ..
            })
        ));
        let total_limit = Limits::default().with_max_uncompressed_bytes(5);
        assert!(matches!(
            WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), total_limit),
            Err(DocumentError::ResourceLimitExceeded {
                limit: "max_uncompressed_bytes",
                ..
            })
        ));
    }

    #[test]
    fn accessors_revision_and_initial_state() {
        let doc = document();
        assert_eq!(doc.revision(), Revision::ZERO);
        assert!(doc.changes().is_empty());
        assert!(!doc.has_committed_edits());
        assert!(!doc.has_overlays());
        assert!(!doc.is_dirty());
        assert!(doc.is_pristine());
        assert!(doc.is_f0_eligible());
        assert_eq!(doc.emission_readiness(), EmissionReadiness::PassThrough);
        assert_eq!(doc.emission_readiness().as_str(), "pass_through");
        assert_eq!(doc.workbook().metadata().title.as_deref(), Some("Doc"));
        assert_eq!(
            doc.sheet(&sheet_id("Sheet1")).expect("sheet").data().len(),
            0
        );
        assert_eq!(doc.limits(), &Limits::default());
        assert_eq!(
            doc.package().original_archive(),
            Some(b"PK-original-archive".as_slice())
        );
        assert!(!doc.capabilities().has_vba_project);
    }

    #[test]
    fn revision_and_capabilities_can_be_preset() {
        let doc = WorkbookDocument::new_with_revision(
            package_with_archive(),
            workbook_with_sheet(),
            Limits::default(),
            Revision::new(7),
        )
        .expect("doc")
        .with_revision(Revision::new(9))
        .with_capabilities(WorkbookCapabilities {
            has_vba_project: true,
            ..WorkbookCapabilities::default()
        })
        .with_fidelity(FidelityReport::new())
        .with_diagnostics([
            Diagnostic::warning(
                "TB-DOC-002",
                DiagnosticCategory::Validation,
                "second",
                DiagnosticLocation::part("xl/workbook.xml"),
            ),
            Diagnostic::warning(
                "TB-DOC-001",
                DiagnosticCategory::Validation,
                "first",
                DiagnosticLocation::part("xl/workbook.xml"),
            ),
        ]);
        assert_eq!(doc.revision(), Revision::new(9));
        assert!(doc.capabilities().has_vba_project);
        assert_eq!(doc.diagnostics().len(), 2);
        assert_eq!(doc.diagnostics()[0].code, "TB-DOC-001");
        assert!(doc.is_pristine());
    }

    #[test]
    fn capabilities_detect_package_and_workbook_features() {
        let mut workbook = workbook_with_sheet();
        workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut()
            .insert(
                addr("A1"),
                Cell::from_formula(Formula::new(
                    "SUM(B1:B2)",
                    FormulaKind::shared(1, None, None),
                )),
            );
        workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut()
            .insert(
                addr("B1"),
                Cell::from_formula(Formula::new(
                    "A1:A2",
                    FormulaKind::array(Some(RangeRef::parse_a1("B1:B2").expect("range"))),
                )),
            );
        workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut()
            .insert(
                addr("C1"),
                Cell::from_formula(Formula::new(
                    "TABLE(D1,E1)",
                    FormulaKind::data_table(None, true, false),
                )),
            );
        workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut()
            .insert(
                addr("D1"),
                Cell::from_formula(Formula::new(
                    "SEQUENCE(3)",
                    FormulaKind::dynamic_array(None),
                )),
            );
        workbook
            .add_sheet(
                sheet("Hidden")
                    .with_visibility(SheetVisibility::Hidden)
                    .with_data(SheetData::new()),
            )
            .expect("hidden sheet");
        workbook
            .add_sheet(Sheet::new(
                SheetId::derive(&[b"chart"]),
                SheetName::new("Chart1").expect("name"),
                SheetKind::ChartSheet,
            ))
            .expect("chart");
        let package = Package::from_parts(
            vec![
                PackagePart::new(
                    PartName::new("xl/vbaProject.bin").expect("name"),
                    b"macro".to_vec(),
                ),
                PackagePart::new(
                    PartName::new("[Content_Types].xml").expect("name"),
                    b"<Types/>".to_vec(),
                ),
            ],
            None,
        )
        .expect("package");
        let capabilities = WorkbookCapabilities::detect(&workbook, &package);
        assert!(capabilities.has_vba_project);
        assert!(capabilities.has_shared_formulas);
        assert!(capabilities.has_array_formulas);
        assert!(capabilities.has_data_table_formulas);
        assert!(capabilities.has_dynamic_array_formulas);
        assert!(capabilities.has_non_worksheet_sheets);
        assert!(capabilities.has_hidden_sheets);
        assert!(!capabilities.has_tables);
        assert!(!capabilities.has_defined_names);
        assert!(!capabilities.has_external_links);
    }

    #[test]
    fn capabilities_detect_tables_names_and_external_links() {
        let mut workbook = workbook_with_sheet();
        workbook
            .add_defined_name(
                crate::workbook::DefinedName::new(
                    "Rate",
                    crate::workbook::DefinedNameScope::Workbook,
                    "Sheet1!$A$1",
                )
                .expect("defined name"),
            )
            .expect("add name");
        let range = RangeRef::parse_a1("A1:B2").expect("range");
        let columns = vec![
            crate::workbook::TableColumn::new(1, "A").expect("col"),
            crate::workbook::TableColumn::new(2, "B").expect("col"),
        ];
        workbook
            .add_table(
                crate::workbook::Table::new(1, "T", sheet_id("Sheet1"), range, columns)
                    .expect("table"),
            )
            .expect("add table");
        workbook
            .add_external_link(
                crate::workbook::ExternalLink::new(
                    1,
                    crate::workbook::ExternalBookRef::new("other.xlsx").expect("book"),
                )
                .expect("link"),
            )
            .expect("add link");
        let capabilities = WorkbookCapabilities::detect(&workbook, &package_with_archive());
        assert!(capabilities.has_defined_names);
        assert!(capabilities.has_tables);
        assert!(capabilities.has_external_links);
        assert!(!capabilities.has_vba_project);
    }

    #[test]
    fn set_value_formula_and_clear_update_model_changes_and_revision() {
        let mut doc = document();
        let sheet = sheet_id("Sheet1");
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(1.5).expect("finite")
            )),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(doc.revision(), Revision::new(1));
        assert!(doc.has_committed_edits());
        assert!(doc.is_dirty());
        assert!(!doc.is_pristine());
        assert!(!doc.is_f0_eligible());
        assert_eq!(doc.emission_readiness(), EmissionReadiness::Modified);
        assert_eq!(
            doc.cell(&sheet, addr("A1")).and_then(Cell::value),
            Some(&CellValue::number(1.5).expect("finite"))
        );
        let change = doc.changes().get(&sheet, addr("A1")).expect("change");
        assert_eq!(change.baseline(), None);
        assert!(change.is_insertion());
        assert!(!change.is_deletion());
        assert_eq!(change.sheet(), &sheet);
        assert_eq!(change.addr(), addr("A1"));
        assert_eq!(
            change.current().and_then(Cell::value),
            Some(&CellValue::number(1.5).expect("finite"))
        );
        assert_eq!(doc.dirty_sheets(), vec![&sheet]);
        assert_eq!(doc.changes().dirty_sheets(), vec![sheet.clone()]);

        let formula =
            Formula::normal("=A1*2").with_cached_value(CellValue::number(3.0).expect("finite"));
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_formula(
                sheet.clone(),
                addr("B1"),
                formula.clone()
            )),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(doc.revision(), Revision::new(2));
        assert_eq!(
            doc.cell(&sheet, addr("B1")).and_then(Cell::formula),
            Some(&formula)
        );
        assert_eq!(
            doc.cell(&sheet, addr("B1")).and_then(Cell::cached_value),
            Some(&CellValue::number(3.0).expect("finite"))
        );

        assert_eq!(
            doc.apply_edit(DocumentEdit::clear(sheet.clone(), addr("A1"))),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(doc.revision(), Revision::new(3));
        assert!(doc.cell(&sheet, addr("A1")).is_none());
        // A1 did not exist at baseline, so clearing it restores baseline state.
        assert!(doc.changes().get(&sheet, addr("A1")).is_none());
        assert_eq!(doc.changes().len(), 1);
        assert!(
            doc.changes()
                .get(&sheet, addr("B1"))
                .expect("B1 change")
                .is_insertion()
        );
    }

    #[test]
    fn clearing_baseline_cell_records_deletion_change() {
        let mut workbook = workbook_with_sheet();
        workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut()
            .set_value(addr("A1"), CellValue::number(4.0).expect("finite"));
        let mut doc = WorkbookDocument::new(package_with_archive(), workbook, Limits::default())
            .expect("doc");
        let sheet = sheet_id("Sheet1");
        assert_eq!(
            doc.apply_edit(DocumentEdit::clear(sheet.clone(), addr("A1"))),
            Ok(EditOutcome::Applied)
        );
        let change = doc.changes().get(&sheet, addr("A1")).expect("deletion");
        assert!(change.is_deletion());
        assert!(!change.is_insertion());
        assert_eq!(
            change.baseline().and_then(Cell::value),
            Some(&CellValue::number(4.0).expect("finite"))
        );
        assert_eq!(change.current(), None);
    }

    #[test]
    fn clearing_new_cell_is_noop_and_identical_edits_do_not_bump_revision() {
        let mut doc = document();
        let sheet = sheet_id("Sheet1");
        assert_eq!(
            doc.apply_edit(DocumentEdit::clear(sheet.clone(), addr("A1"))),
            Ok(EditOutcome::Unchanged)
        );
        assert_eq!(doc.revision(), Revision::ZERO);
        assert!(doc.changes().is_empty());

        let value = CellValue::text("hello");
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                value.clone()
            )),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                value.clone()
            )),
            Ok(EditOutcome::Unchanged)
        );
        assert_eq!(doc.revision(), Revision::new(1));
        assert_eq!(doc.changes().len(), 1);

        // Empty value is equivalent to Clear.
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::Empty
            )),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(doc.revision(), Revision::new(2));
        assert!(doc.changes().is_empty());
        assert!(!doc.has_committed_edits());
        assert!(!doc.is_pristine(), "revision still advanced");
    }

    #[test]
    fn reverting_to_baseline_clears_dirty_tracking_but_not_revision() {
        let mut file_workbook = workbook_with_sheet();
        file_workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut()
            .set_value(addr("A1"), CellValue::number(10.0).expect("finite"));
        let mut doc =
            WorkbookDocument::new(package_with_archive(), file_workbook, Limits::default())
                .expect("doc");
        let sheet = sheet_id("Sheet1");
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(20.0).expect("finite")
            )),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(doc.changes().len(), 1);
        let change = doc.changes().get(&sheet, addr("A1")).expect("change");
        assert_eq!(
            change.baseline().and_then(Cell::value),
            Some(&CellValue::number(10.0).expect("finite"))
        );
        assert_eq!(
            change.current().and_then(Cell::value),
            Some(&CellValue::number(20.0).expect("finite"))
        );
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(10.0).expect("finite")
            )),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(doc.revision(), Revision::new(2));
        assert!(doc.changes().is_empty());
        assert!(doc.dirty_sheets().is_empty());
        assert_eq!(
            doc.cell(&sheet, addr("A1")).and_then(Cell::value),
            Some(&CellValue::number(10.0).expect("finite"))
        );
    }

    #[test]
    fn edit_preserves_style_and_metadata_of_existing_cell() {
        let mut workbook = workbook_with_sheet();
        workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut()
            .insert(
                addr("A1"),
                Cell::from_value(CellValue::number(1.0).expect("finite"))
                    .with_style_index(4)
                    .with_metadata_cm(5)
                    .with_metadata_vm(6),
            );
        let mut doc = WorkbookDocument::new(package_with_archive(), workbook, Limits::default())
            .expect("doc");
        let sheet = sheet_id("Sheet1");
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::text("changed"),
        ))
        .expect("edit");
        let cell = doc.cell(&sheet, addr("A1")).expect("cell");
        assert_eq!(cell.style_index(), Some(4));
        assert_eq!(cell.metadata_cm(), Some(5));
        assert_eq!(cell.metadata_vm(), Some(6));
        assert_eq!(cell.value(), Some(&CellValue::text("changed")));

        doc.apply_edit(DocumentEdit::set_formula(
            sheet.clone(),
            addr("A1"),
            Formula::normal("NOW()"),
        ))
        .expect("formula edit");
        let cell = doc.cell(&sheet, addr("A1")).expect("cell");
        assert_eq!(cell.style_index(), Some(4));
        assert_eq!(cell.formula().expect("formula").raw_text(), "NOW()");
    }

    #[test]
    fn edit_rejects_unknown_sheet_invalid_address_and_bad_formula() {
        let mut doc = document();
        let missing = SheetId::derive(&[b"missing"]);
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                missing.clone(),
                addr("A1"),
                CellValue::boolean(true)
            )),
            Err(DocumentError::UnknownSheet {
                sheet: missing.clone()
            })
        );
        assert_eq!(doc.revision(), Revision::ZERO);
        assert!(doc.changes().is_empty());

        let sheet = sheet_id("Sheet1");
        assert_eq!(
            doc.apply_a1_edit(&sheet, "A0", CellEdit::SetValue(CellValue::boolean(true))),
            Err(DocumentError::InvalidCellAddress {
                address: "A0".to_owned(),
                error: crate::address::AddressError::RowOutOfBounds { row: 0 }
            })
        );
        assert!(matches!(
            doc.apply_a1_edit(&sheet, "XFE1", CellEdit::SetValue(CellValue::boolean(true))),
            Err(DocumentError::InvalidCellAddress { .. })
        ));
        assert_eq!(
            doc.apply_a1_edit(
                &sheet,
                "B2",
                CellEdit::SetValue(CellValue::number(2.0).expect("finite"))
            ),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_formula(
                sheet,
                addr("C3"),
                Formula::normal("   ")
            )),
            Err(DocumentError::InvalidFormula {
                reason: "formula text cannot be empty"
            })
        );
        assert_eq!(doc.revision(), Revision::new(1));
        assert_eq!(
            doc.apply_a1_edit(&sheet_id("Sheet1"), "D4", CellEdit::Clear),
            Ok(EditOutcome::Unchanged)
        );
    }

    #[test]
    fn edit_rejects_complex_formula_cells_fail_closed() {
        let complex_kinds = [
            FormulaKind::shared(1, Some(addr("A1")), None),
            FormulaKind::array(Some(RangeRef::parse_a1("A1:A2").expect("range"))),
            FormulaKind::data_table(None, false, false),
            FormulaKind::dynamic_array(None),
        ];
        for (index, kind) in complex_kinds.into_iter().enumerate() {
            let mut workbook = workbook_with_sheet();
            workbook
                .sheet_mut(&sheet_id("Sheet1"))
                .expect("sheet")
                .data_mut()
                .insert(
                    addr("A1"),
                    Cell::from_formula(Formula::new("SUM(B1:B2)", kind)),
                );
            let mut doc =
                WorkbookDocument::new(package_with_archive(), workbook, Limits::default())
                    .expect("doc");
            let sheet = sheet_id("Sheet1");
            let error = doc
                .apply_edit(DocumentEdit::set_value(
                    sheet.clone(),
                    addr("A1"),
                    CellValue::number(1.0).expect("finite"),
                ))
                .expect_err("complex formula edit must fail");
            match error {
                DocumentError::UnsupportedEdit { reason } => {
                    assert!(reason.contains(kind.name()), "kind {}", kind.name());
                }
                other => panic!("unexpected error for case {index}: {other:?}"),
            }
            assert_eq!(doc.revision(), Revision::ZERO);
            assert!(doc.changes().is_empty());
            // Identical formula no-op is still Unchanged.
            assert_eq!(
                doc.apply_edit(DocumentEdit::set_formula(
                    sheet,
                    addr("A1"),
                    Formula::new("SUM(B1:B2)", kind)
                )),
                Ok(EditOutcome::Unchanged)
            );
        }
    }

    #[test]
    fn cell_limit_is_enforced_on_new_cells_and_rolls_back() {
        let mut doc = WorkbookDocument::new(
            package_with_archive(),
            workbook_with_sheet(),
            Limits::default().with_max_cells(1),
        )
        .expect("doc");
        let sheet = sheet_id("Sheet1");
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(1.0).expect("finite")
            )),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A2"),
                CellValue::number(2.0).expect("finite")
            )),
            Err(DocumentError::ResourceLimitExceeded {
                limit: "max_cells",
                actual: 2,
                maximum: 1
            })
        );
        assert_eq!(doc.revision(), Revision::new(1));
        assert_eq!(doc.changes().len(), 1);
        // Replacing the existing cell is allowed at the limit.
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet,
                addr("A1"),
                CellValue::number(3.0).expect("finite")
            )),
            Ok(EditOutcome::Applied)
        );
        assert_eq!(doc.revision(), Revision::new(2));
    }

    #[test]
    fn revision_overflow_fails_closed() {
        let mut doc = WorkbookDocument::new_with_revision(
            package_with_archive(),
            workbook_with_sheet(),
            Limits::default(),
            Revision::new(u64::MAX),
        )
        .expect("doc");
        let sheet = sheet_id("Sheet1");
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::boolean(true)
            )),
            Err(DocumentError::RevisionOverflow)
        );
        assert!(doc.cell(&sheet, addr("A1")).is_none());
        assert!(doc.changes().is_empty());
        // No-op still succeeds at max revision because it does not advance.
        assert_eq!(
            doc.apply_edit(DocumentEdit::clear(sheet, addr("A1"))),
            Ok(EditOutcome::Unchanged)
        );
    }

    #[test]
    fn batch_edits_apply_atomically_and_roll_back_on_error() {
        let mut doc = document();
        let sheet = sheet_id("Sheet1");
        let outcome = doc
            .apply_edits([
                DocumentEdit::set_value(
                    sheet.clone(),
                    addr("A1"),
                    CellValue::number(1.0).expect("finite"),
                ),
                DocumentEdit::set_value(
                    sheet.clone(),
                    addr("A1"),
                    CellValue::number(1.0).expect("finite"),
                ),
                DocumentEdit::set_formula(sheet.clone(), addr("B1"), Formula::normal("A1+1")),
            ])
            .expect("batch");
        assert_eq!(outcome.applied, 2);
        assert_eq!(outcome.unchanged, 1);
        assert_eq!(outcome.revision, Revision::new(2));
        assert_eq!(doc.revision(), Revision::new(2));

        let before = doc.clone();
        let error = doc
            .apply_edits([
                DocumentEdit::set_value(
                    sheet.clone(),
                    addr("A1"),
                    CellValue::number(9.0).expect("finite"),
                ),
                DocumentEdit::clear(sheet.clone(), addr("B1")),
                DocumentEdit::set_value(
                    SheetId::derive(&[b"missing"]),
                    addr("C1"),
                    CellValue::boolean(true),
                ),
            ])
            .expect_err("batch must fail");
        assert!(matches!(error, DocumentError::UnknownSheet { .. }));
        assert_eq!(doc, before, "failed batch must restore full document");
    }

    #[test]
    fn structural_changes_are_rejected_without_mutation() {
        let mut doc = document();
        let before = doc.clone();
        let changes = [
            StructuralChange::InsertRows {
                sheet: sheet_id("Sheet1"),
                at_row: 1,
                count: 1,
            },
            StructuralChange::DeleteRows {
                sheet: sheet_id("Sheet1"),
                at_row: 1,
                count: 1,
            },
            StructuralChange::InsertColumns {
                sheet: sheet_id("Sheet1"),
                at_col: 1,
                count: 1,
            },
            StructuralChange::DeleteColumns {
                sheet: sheet_id("Sheet1"),
                at_col: 1,
                count: 1,
            },
            StructuralChange::AddSheet {
                name: "New".to_owned(),
                kind: SheetKind::Worksheet,
            },
            StructuralChange::RemoveSheet {
                sheet: sheet_id("Sheet1"),
            },
            StructuralChange::RenameSheet {
                sheet: sheet_id("Sheet1"),
                new_name: "Renamed".to_owned(),
            },
            StructuralChange::MoveSheet {
                sheet: sheet_id("Sheet1"),
                to_index: 0,
            },
        ];
        for change in changes {
            let operation = change.operation();
            assert_eq!(
                doc.apply_structural_change(change),
                Err(DocumentError::UnsupportedStructuralChange { operation })
            );
            assert_eq!(doc, before);
        }
    }

    #[test]
    fn overlays_are_tracked_separately_from_committed_edits() {
        let mut doc = document();
        let sheet = sheet_id("Sheet1");
        assert_eq!(
            doc.set_overlay(
                &sheet,
                addr("A1"),
                CellValue::number(5.0).expect("finite"),
                OverlayKind::RuntimeInput
            ),
            Ok(true)
        );
        assert_eq!(
            doc.set_overlay(
                &sheet,
                addr("A1"),
                CellValue::number(5.0).expect("finite"),
                OverlayKind::RuntimeInput
            ),
            Ok(false)
        );
        assert_eq!(
            doc.set_overlay(
                &sheet,
                addr("A1"),
                CellValue::number(5.0).expect("finite"),
                OverlayKind::CalculationResult
            ),
            Ok(true)
        );
        assert_eq!(doc.overlay_count(), 1);
        assert!(doc.has_overlays());
        assert!(doc.is_dirty());
        assert!(!doc.is_pristine());
        assert!(!doc.is_f0_eligible());
        assert_eq!(doc.revision(), Revision::ZERO);
        assert!(doc.changes().is_empty());
        assert!(doc.cell(&sheet, addr("A1")).is_none());
        let overlay = doc.overlay(&sheet, addr("A1")).expect("overlay");
        assert_eq!(overlay.sheet(), &sheet);
        assert_eq!(overlay.addr(), addr("A1"));
        assert_eq!(overlay.value(), &CellValue::number(5.0).expect("finite"));
        assert_eq!(overlay.kind(), OverlayKind::CalculationResult);
        assert_eq!(overlay.kind().as_str(), "calculation_result");

        assert_eq!(
            doc.set_overlay(
                &sheet,
                addr("B2"),
                CellValue::text("input"),
                OverlayKind::RuntimeInput
            ),
            Ok(true)
        );
        let overlays: Vec<CellAddr> = doc.overlays().map(CellOverlay::addr).collect();
        assert_eq!(overlays, [addr("A1"), addr("B2")]);
        assert!(doc.clear_overlay(&sheet, addr("A1")));
        assert!(!doc.clear_overlay(&sheet, addr("A1")));
        assert_eq!(doc.overlay_count(), 1);
        doc.clear_overlays();
        assert!(!doc.has_overlays());
        assert!(doc.is_f0_eligible());

        let missing = SheetId::derive(&[b"missing"]);
        assert_eq!(
            doc.set_overlay(
                &missing,
                addr("A1"),
                CellValue::Empty,
                OverlayKind::RuntimeInput
            ),
            Err(DocumentError::UnknownSheet { sheet: missing })
        );
    }

    #[test]
    fn fidelity_blockers_reject_edits_and_lists_features() {
        let mut fidelity = FidelityReport::new();
        assert!(fidelity.is_empty());
        assert!(!fidelity.blocks_edits());
        fidelity.add_opaque_feature("drawing");
        fidelity.add_opaque_feature("drawing");
        fidelity.add_opaque_feature("pivot_table");
        fidelity.add_edit_blocker("digital signature");
        fidelity.add_edit_blocker("digital signature");
        fidelity.add_note("signed workbook");
        assert!(fidelity.blocks_edits());
        assert_eq!(fidelity.opaque_features(), ["drawing", "pivot_table"]);
        assert_eq!(fidelity.edit_blockers(), ["digital signature"]);
        assert_eq!(fidelity.notes(), ["signed workbook"]);

        let mut doc = document().with_fidelity(fidelity);
        let sheet = sheet_id("Sheet1");
        let before = doc.clone();
        let error = doc
            .apply_edit(DocumentEdit::set_value(
                sheet,
                addr("A1"),
                CellValue::boolean(true),
            ))
            .expect_err("blocked edit");
        assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
        assert!(error.to_string().contains("digital signature"));
        assert_eq!(doc, before);
        assert_eq!(doc.revision(), Revision::ZERO);

        doc.set_fidelity(FidelityReport::new());
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(
                sheet_id("Sheet1"),
                addr("A1"),
                CellValue::boolean(true)
            )),
            Ok(EditOutcome::Applied)
        );
        doc.set_capabilities(WorkbookCapabilities::default());
        assert!(!doc.capabilities().has_tables);
    }

    #[test]
    fn diagnostics_sort_deterministically_and_can_be_cleared() {
        let mut doc = document();
        let diagnostics = [
            Diagnostic::error(
                "TB-Z",
                DiagnosticCategory::Formula,
                "z",
                DiagnosticLocation::sheet("Sheet1"),
            ),
            Diagnostic::info(
                "TB-A",
                DiagnosticCategory::Validation,
                "a",
                DiagnosticLocation::sheet("Sheet1"),
            ),
        ];
        for diagnostic in diagnostics {
            doc.push_diagnostic(diagnostic);
        }
        assert_eq!(doc.diagnostics()[0].code, "TB-A");
        assert_eq!(doc.diagnostics()[1].code, "TB-Z");
        doc.clear_diagnostics();
        assert!(doc.diagnostics().is_empty());
    }

    #[test]
    fn changeset_api_and_empty_document_behavior() {
        let mut changes = ChangeSet::new();
        assert!(changes.is_empty());
        assert_eq!(changes.len(), 0);
        assert_eq!(changes.dirty_sheets(), Vec::<SheetId>::new());
        assert!(changes.get(&sheet_id("Sheet1"), addr("A1")).is_none());
        assert!(!changes.contains_sheet(&sheet_id("Sheet1")));
        assert_eq!(changes.iter().count(), 0);

        let mut doc = document();
        let sheet = sheet_id("Sheet1");
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::number(1.0).expect("finite"),
        ))
        .expect("edit");
        changes = doc.changes().clone();
        assert_eq!(changes.len(), 1);
        assert!(changes.contains_sheet(&sheet));
        assert_eq!(changes.iter().count(), 1);
        assert!(changes.get(&sheet, addr("A1")).is_some());
    }

    #[test]
    fn document_error_display_and_conversions_are_stable() {
        let errors = [
            DocumentError::UnknownSheet {
                sheet: sheet_id("Sheet1"),
            },
            DocumentError::UnsupportedStructuralChange {
                operation: "add_sheet",
            },
            DocumentError::RevisionOverflow,
            DocumentError::InvalidFormula {
                reason: "formula text cannot be empty",
            },
            DocumentError::ResourceLimitExceeded {
                limit: "max_cells",
                actual: 2,
                maximum: 1,
            },
        ];
        for error in errors {
            assert!(!error.to_string().is_empty());
        }
        let from_limit: DocumentError =
            crate::limits::LimitError::Zero { field: "max_cells" }.into();
        assert!(matches!(from_limit, DocumentError::Limit(_)));
        let from_workbook: DocumentError = crate::workbook::WorkbookError::NoSheets.into();
        assert!(matches!(from_workbook, DocumentError::Workbook(_)));
    }

    #[test]
    fn calc_settings_round_trip_into_document_validation() {
        let mut workbook = workbook_with_sheet();
        workbook.set_calc_settings(
            CalcSettings::new()
                .with_mode(crate::workbook::CalcMode::Manual)
                .with_full_calc_on_load(true),
        );
        let doc = WorkbookDocument::new(package_with_archive(), workbook, Limits::default())
            .expect("doc");
        assert_eq!(
            doc.workbook().calc_settings().mode(),
            crate::workbook::CalcMode::Manual
        );
        assert!(doc.workbook().calc_settings().full_calc_on_load());
    }
}
