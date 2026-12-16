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

mod edits;
mod fidelity;
mod overlays;
mod spills;
mod transaction;

pub use fidelity::{EmissionReadiness, FidelityReport};
pub use transaction::DocumentTransaction;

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditAllowance {
    None,
    SharedMemberConversion,
    SpillOwnedChild,
    DynamicArrayAnchor,
}

fn spill_owner_in_sheet(sheet: &Sheet, addr: CellAddr) -> Option<(CellAddr, RangeRef)> {
    for (anchor, cell) in sheet.data().formula_candidates() {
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
        let size = part.payload_len() as u64;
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
mod tests;
