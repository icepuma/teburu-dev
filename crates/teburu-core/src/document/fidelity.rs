use super::{FormulaKind, Package, SheetKind, Workbook, WorkbookCapabilities};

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
            for (_, cell) in sheet.data().formula_candidates() {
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
