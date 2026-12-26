//! Static validation, validation reports, and post-calc error attribution.
//!
//! # Two validation layers
//!
//! - **Static validation** works without recalculation: it runs manifest
//!   diagnostics, the `teburu-calc` binder diagnostics (parse/opaque formulas,
//!   unknown names/functions, unresolved sheet/structured/external references),
//!   graph SCC cycle detection, huge-range/volatile/dynamic/capability/external
//!   warnings, array/data-table/spill limitations, duplicate symbol checks,
//!   unused-binding warnings, and configurable reference-consistency lints.
//! - **Full validation** additionally recalcs the workbook and runs post-calc
//!   error analysis: collects every error-valued cell, classifies error kinds,
//!   separates root causes from propagated errors using precedents, detects
//!   cycle members, maps affected outputs, and produces bounded
//!   [`ErrorExplanation`] traces.
//!
//! # Validation policy
//!
//! - [`ValidationPolicy::Strict`] sets `outputs_allowed = false` whenever any
//!   error diagnostic is present (static errors, limit errors, post-calc
//!   root-cause/output errors). `ok` and `exit_code` reflect error presence.
//! - [`ValidationPolicy::Lenient`] still reports all diagnostics and sets
//!   `ok = false` when error diagnostics exist, but `outputs_allowed` remains
//!   `true` so callers may read outputs alongside surfaced errors.
//!
//! Excel error values remain data in outputs and analysis; diagnostics are
//! structured findings, not exceptions. Bounds on explanation output are
//! enforced with [`MAX_EXPLAIN_DEPTH`], [`MAX_EXPLAIN_ROOTS`], and
//! [`MAX_AFFECTED_CELLS`].

mod analysis;
mod diagnostics;

pub use analysis::analyze_errors;
pub(crate) use analysis::{
    BaseAnalysisCache, analyze_errors_cached, analyze_errors_without_cell_errors,
    collect_base_error_cells, collect_cycle_cells, read_raw_output,
};
pub use diagnostics::collect_static_diagnostics;
pub(crate) use diagnostics::sheet_meta_map;
use diagnostics::{
    cell_location, dependency_matches_location, effective_value, graph_node_location,
};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use teburu_calc::{
    BoundWorkbook, Dependency, Value as CalcValue, WorkbookEvaluation, extract_dependencies,
};
use teburu_core::address::CellAddr;
use teburu_core::date::DateSystem;
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::ids::{NodeId, SheetId};
use teburu_core::sheet::{CellContent, FormulaKind};
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::Workbook;
use teburu_graph::value::GraphValue;
use teburu_graph::{NodeKind, WorkbookGraph};

use crate::binding::{BindingManifest, ResolvedTarget};
use crate::errors::{ConversionError, codes};
use crate::lint::{LintConfig, run_lints};
use crate::request::{CapabilityRequest, InputRequest};
use crate::value::{OutputValue, convert_output_value, raw_output_from_calc};

/// Maximum depth traced in an [`ErrorExplanation`] precedent path.
pub const MAX_EXPLAIN_DEPTH: usize = 16;
/// Maximum number of root causes listed in an [`ErrorExplanation`].
pub const MAX_EXPLAIN_ROOTS: usize = 32;
/// Maximum number of affected cells listed in an [`ErrorExplanation`].
pub const MAX_AFFECTED_CELLS: usize = 64;

/// Validation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValidationMode {
    /// Static checks only (no recalculation).
    StaticOnly,
    /// Static checks plus recalculation and post-calc error analysis.
    Full,
}

impl ValidationMode {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StaticOnly => "static_only",
            Self::Full => "full",
        }
    }
}

impl fmt::Display for ValidationMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// How validation errors relate to reading outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValidationPolicy {
    /// Error diagnostics block outputs (`outputs_allowed = false`).
    Strict,
    /// Outputs remain allowed while errors are surfaced alongside them.
    Lenient,
}

impl ValidationPolicy {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Lenient => "lenient",
        }
    }
}

impl fmt::Display for ValidationPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Validation options controlling mode, policy, and lint configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationOptions {
    /// Static-only or full validation.
    pub mode: ValidationMode,
    /// Strict or lenient output policy.
    pub policy: ValidationPolicy,
    /// Lint configuration.
    pub lints: LintConfig,
}

impl Default for ValidationOptions {
    fn default() -> Self {
        Self {
            mode: ValidationMode::Full,
            policy: ValidationPolicy::Strict,
            lints: LintConfig::recommended(),
        }
    }
}

impl ValidationOptions {
    /// Creates default options (full, strict, recommended lints).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates static-only strict options.
    #[must_use]
    pub fn static_only() -> Self {
        Self {
            mode: ValidationMode::StaticOnly,
            policy: ValidationPolicy::Strict,
            lints: LintConfig::recommended(),
        }
    }

    /// Sets the validation mode.
    #[must_use]
    pub const fn with_mode(mut self, mode: ValidationMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets the validation policy.
    #[must_use]
    pub const fn with_policy(mut self, policy: ValidationPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Sets the lint configuration.
    #[must_use]
    pub fn with_lints(mut self, lints: LintConfig) -> Self {
        self.lints = lints;
        self
    }
}

/// Summary counts in a [`ValidationReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ValidationSummary {
    /// Total error-severity diagnostics.
    pub errors: usize,
    /// Total warning-severity diagnostics.
    pub warnings: usize,
    /// Total info-severity diagnostics.
    pub infos: usize,
    /// Total error-valued cells (post-calc analysis).
    pub error_cells: usize,
    /// Root-cause error cells.
    pub root_cause_cells: usize,
    /// Outputs with an Excel error or conversion failure.
    pub output_errors: usize,
}

/// Machine-readable validation report.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationReport {
    /// Validation mode used.
    pub mode: ValidationMode,
    /// Output policy used.
    pub policy: ValidationPolicy,
    /// Whether no error-severity diagnostics were produced.
    pub ok: bool,
    /// Whether outputs may be read under the selected policy.
    pub outputs_allowed: bool,
    /// Process-style exit code (`0` when `ok`, otherwise `1`).
    pub exit_code: i32,
    /// Sorted, deduplicated diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Summary counts.
    pub summary: ValidationSummary,
    /// Post-calc error analysis (present in full mode).
    pub error_analysis: Option<ErrorAnalysis>,
    /// Pending input requests at validation time.
    pub pending_inputs: Vec<InputRequest>,
    /// Pending capability requests at validation time.
    pub pending_capabilities: Vec<CapabilityRequest>,
}

impl ValidationReport {
    /// Builds a report from raw diagnostics and optional analysis.
    #[must_use]
    pub fn build(
        mode: ValidationMode,
        policy: ValidationPolicy,
        mut diagnostics: Vec<Diagnostic>,
        error_analysis: Option<ErrorAnalysis>,
        pending_inputs: Vec<InputRequest>,
        pending_capabilities: Vec<CapabilityRequest>,
    ) -> Self {
        diagnostics.sort();
        diagnostics.dedup();
        let errors = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .count();
        let warnings = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Warning)
            .count();
        let infos = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Info)
            .count();
        let (error_cells, root_cause_cells, output_errors) = match &error_analysis {
            Some(analysis) => (
                analysis.error_cells.len(),
                analysis
                    .error_cells
                    .iter()
                    .filter(|cell| cell.is_root_cause)
                    .count(),
                analysis.output_errors.len(),
            ),
            None => (0, 0, 0),
        };
        let ok = errors == 0;
        let outputs_allowed = match policy {
            ValidationPolicy::Strict => ok,
            ValidationPolicy::Lenient => true,
        };
        Self {
            mode,
            policy,
            ok,
            outputs_allowed,
            exit_code: if ok { 0 } else { 1 },
            diagnostics,
            summary: ValidationSummary {
                errors,
                warnings,
                infos,
                error_cells,
                root_cause_cells,
                output_errors,
            },
            error_analysis,
            pending_inputs,
            pending_capabilities,
        }
    }

    /// Returns whether the report passed with no error diagnostics.
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        self.ok
    }

    /// Returns all diagnostics with the given stable code.
    #[must_use]
    pub fn diagnostics_with_code(&self, code: &str) -> Vec<&Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == code)
            .collect()
    }

    /// Returns whether any diagnostic matches `code`.
    #[must_use]
    pub fn has_code(&self, code: &str) -> bool {
        self.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == code)
    }
}

/// Classification of an error-valued cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ErrorKind {
    /// `#NULL!`
    Null,
    /// `#DIV/0!`
    DivisionByZero,
    /// `#VALUE!`
    Value,
    /// `#REF!`
    Reference,
    /// `#NAME?`
    Name,
    /// `#NUM!`
    Number,
    /// `#N/A`
    NotAvailable,
    /// `#SPILL!`
    Spill,
    /// `#CALC!`
    Calculation,
    /// `#CONNECT!`
    Connect,
    /// `#BLOCKED!`
    Blocked,
    /// `#FIELD!`
    Field,
    /// `#UNKNOWN!`
    Unknown,
    /// `#BUSY!`
    Busy,
    /// `#GETTING_DATA`
    GettingData,
    /// `#PYTHON!`
    Python,
    /// Circular-reference resolution error.
    Cycle,
}

impl ErrorKind {
    /// Maps an [`ExcelError`] literal to an [`ErrorKind`].
    #[must_use]
    pub const fn from_excel(error: ExcelError) -> Self {
        match error {
            ExcelError::Null => Self::Null,
            ExcelError::Div0 => Self::DivisionByZero,
            ExcelError::Value => Self::Value,
            ExcelError::Ref => Self::Reference,
            ExcelError::Name => Self::Name,
            ExcelError::Num => Self::Number,
            ExcelError::Na => Self::NotAvailable,
            ExcelError::Spill => Self::Spill,
            ExcelError::Calc => Self::Calculation,
            ExcelError::Connect => Self::Connect,
            ExcelError::Blocked => Self::Blocked,
            ExcelError::Field => Self::Field,
            ExcelError::Unknown => Self::Unknown,
            ExcelError::Busy => Self::Busy,
            ExcelError::GettingData => Self::GettingData,
            ExcelError::Python => Self::Python,
        }
    }

    /// Returns the stable lowercase kind name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::DivisionByZero => "div0",
            Self::Value => "value",
            Self::Reference => "ref",
            Self::Name => "name",
            Self::Number => "num",
            Self::NotAvailable => "na",
            Self::Spill => "spill",
            Self::Calculation => "calc",
            Self::Connect => "connect",
            Self::Blocked => "blocked",
            Self::Field => "field",
            Self::Unknown => "unknown",
            Self::Busy => "busy",
            Self::GettingData => "getting_data",
            Self::Python => "python",
            Self::Cycle => "cycle",
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Deterministic location of a cell.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellLocation {
    /// Stable sheet id.
    pub sheet_id: SheetId,
    /// Canonical sheet name.
    pub sheet_name: String,
    /// Cell address.
    pub cell: CellAddr,
}

impl CellLocation {
    /// Creates a cell location.
    #[must_use]
    pub const fn new(sheet_id: SheetId, sheet_name: String, cell: CellAddr) -> Self {
        Self {
            sheet_id,
            sheet_name,
            cell,
        }
    }

    /// Converts to a core diagnostic location.
    #[must_use]
    pub fn to_diagnostic_location(&self) -> DiagnosticLocation {
        DiagnosticLocation::sheet_cell(self.sheet_name.clone(), self.cell)
    }
}

impl fmt::Display for CellLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}!{}", self.sheet_name, self.cell)
    }
}

/// One error-valued cell found by post-calc analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct ErrorCell {
    /// Cell location.
    pub location: CellLocation,
    /// Excel error value.
    pub error: ExcelError,
    /// Classified error kind (cycle overrides the Excel literal for cycle cells).
    pub kind: ErrorKind,
    /// Whether this cell has no error-valued precedent (or is in a cycle).
    pub is_root_cause: bool,
    /// Whether this cell is part of a circular dependency.
    pub in_cycle: bool,
    /// Raw formula text, if the cell is a formula cell.
    pub formula: Option<String>,
    /// First direct error precedent for propagated errors.
    pub propagated_from: Option<CellLocation>,
    /// Minimal root-cause error cells (bounded).
    pub root_causes: Vec<CellLocation>,
    /// Output bindings affected by this error (directly or transitively).
    pub affected_outputs: Vec<String>,
    /// Bounded list of dependent cells affected by this error.
    pub affected_cells: Vec<CellLocation>,
}

/// Per-output error state after recalculation.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputErrorState {
    /// Output binding name.
    pub output: String,
    /// Whether the output reflects a fresh recalculation.
    pub fresh: bool,
    /// Excel error value read from the output, if any.
    pub excel_error: Option<ExcelError>,
    /// Error-valued cells inside the output target.
    pub error_cells: Vec<CellLocation>,
    /// Minimal root causes for this output's errors.
    pub root_causes: Vec<CellLocation>,
    /// Typed conversion failure, if any (distinct from Excel errors).
    pub conversion_error: Option<String>,
}

impl OutputErrorState {
    /// Returns whether this output has an Excel error or conversion failure.
    #[must_use]
    pub fn has_error(&self) -> bool {
        self.excel_error.is_some()
            || self.conversion_error.is_some()
            || !self.error_cells.is_empty()
    }
}

/// Post-calc error analysis result.
#[derive(Debug, Clone, PartialEq)]
pub struct ErrorAnalysis {
    /// All error-valued cells in deterministic order.
    pub error_cells: Vec<ErrorCell>,
    /// Outputs with Excel errors or conversion failures.
    pub output_errors: Vec<OutputErrorState>,
    /// Error state for every output binding (healthy or not).
    pub output_states: Vec<OutputErrorState>,
    /// Cells that participate in dependency cycles.
    pub cycle_cells: Vec<CellLocation>,
    /// Sorted post-calc diagnostics generated by analysis.
    pub diagnostics: Vec<Diagnostic>,
}

impl ErrorAnalysis {
    /// Returns root-cause error cells.
    #[must_use]
    pub fn root_causes(&self) -> Vec<&ErrorCell> {
        self.error_cells
            .iter()
            .filter(|cell| cell.is_root_cause)
            .collect()
    }

    /// Finds the error cell at `sheet_name`!`cell`.
    #[must_use]
    pub fn error_at(&self, sheet_name: &str, cell: CellAddr) -> Option<&ErrorCell> {
        let folded = sheet_name.to_lowercase();
        self.error_cells.iter().find(|entry| {
            entry.location.sheet_name.to_lowercase() == folded && entry.location.cell == cell
        })
    }

    /// Finds the output error state by output name.
    #[must_use]
    pub fn output_state(&self, output: &str) -> Option<&OutputErrorState> {
        self.output_states
            .iter()
            .find(|state| state.output == output)
    }

    /// Returns unique sorted names of outputs affected by any error.
    #[must_use]
    pub fn affected_outputs(&self) -> Vec<String> {
        let mut names: BTreeSet<String> = BTreeSet::new();
        for cell in &self.error_cells {
            for output in &cell.affected_outputs {
                names.insert(output.clone());
            }
        }
        for state in &self.output_errors {
            names.insert(state.output.clone());
        }
        names.into_iter().collect()
    }

    /// Explains an error at `sheet_name`!`cell`, bounded in depth/size.
    #[must_use]
    pub fn explain_error(&self, sheet_name: &str, cell: CellAddr) -> Option<ErrorExplanation> {
        let target_cell = self.error_at(sheet_name, cell)?;
        let root_causes: Vec<ErrorRootCause> = target_cell
            .root_causes
            .iter()
            .take(MAX_EXPLAIN_ROOTS)
            .map(|root| {
                let info = self
                    .error_cells
                    .iter()
                    .find(|entry| &entry.location == root);
                ErrorRootCause {
                    location: root.clone(),
                    error: info.map_or(target_cell.error, |entry| entry.error),
                    kind: info.map_or(target_cell.kind, |entry| entry.kind),
                    formula: info.and_then(|entry| entry.formula.clone()),
                    in_cycle: info.is_some_and(|entry| entry.in_cycle),
                }
            })
            .collect();
        let mut precedent_path = Vec::new();
        let mut current = Some(target_cell);
        let mut depth = 0usize;
        while let Some(entry) = current {
            if depth >= MAX_EXPLAIN_DEPTH {
                break;
            }
            precedent_path.push(entry.location.clone());
            depth += 1;
            current = entry.propagated_from.as_ref().and_then(|previous| {
                self.error_cells
                    .iter()
                    .find(|candidate| &candidate.location == previous)
            });
        }
        let mut notes = Vec::new();
        if target_cell.in_cycle {
            notes.push("cell is part of a circular dependency".to_owned());
        }
        if target_cell.propagated_from.is_some() {
            notes.push(format!(
                "error propagated from {}",
                target_cell
                    .propagated_from
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default()
            ));
        }
        Some(ErrorExplanation {
            target: ErrorTarget::Cell(target_cell.location.clone()),
            error: Some(target_cell.error),
            kind: Some(target_cell.kind),
            is_root_cause: target_cell.is_root_cause,
            in_cycle: target_cell.in_cycle,
            root_causes,
            precedent_path,
            affected_outputs: target_cell.affected_outputs.clone(),
            affected_cells: target_cell
                .affected_cells
                .iter()
                .take(MAX_AFFECTED_CELLS)
                .cloned()
                .collect(),
            notes,
        })
    }

    /// Explains an output's error state, bounded in depth/size.
    #[must_use]
    pub fn explain_output(&self, output: &str) -> Option<ErrorExplanation> {
        let state = self.output_state(output)?;
        let root_causes: Vec<ErrorRootCause> = state
            .root_causes
            .iter()
            .take(MAX_EXPLAIN_ROOTS)
            .filter_map(|root| {
                self.error_cells
                    .iter()
                    .find(|entry| &entry.location == root)
                    .map(|entry| ErrorRootCause {
                        location: entry.location.clone(),
                        error: entry.error,
                        kind: entry.kind,
                        formula: entry.formula.clone(),
                        in_cycle: entry.in_cycle,
                    })
            })
            .collect();
        let mut precedent_path = Vec::new();
        if let Some(first_cell) = state.error_cells.first() {
            let mut current = self.error_at(&first_cell.sheet_name, first_cell.cell);
            let mut depth = 0usize;
            while let Some(entry) = current {
                if depth >= MAX_EXPLAIN_DEPTH {
                    break;
                }
                precedent_path.push(entry.location.clone());
                depth += 1;
                current = entry.propagated_from.as_ref().and_then(|previous| {
                    self.error_cells
                        .iter()
                        .find(|candidate| &candidate.location == previous)
                });
            }
        }
        let mut notes = Vec::new();
        if let Some(error) = state.excel_error {
            notes.push(format!("output value is Excel error {error}"));
        }
        if let Some(conversion) = &state.conversion_error {
            notes.push(format!("output conversion failed: {conversion}"));
        }
        Some(ErrorExplanation {
            target: ErrorTarget::Output(output.to_owned()),
            error: state.excel_error,
            kind: state.excel_error.map(ErrorKind::from_excel),
            is_root_cause: false,
            in_cycle: state.root_causes.iter().any(|root| {
                self.error_at(&root.sheet_name, root.cell)
                    .is_some_and(|cell| cell.in_cycle)
            }),
            root_causes,
            precedent_path,
            affected_outputs: vec![output.to_owned()],
            affected_cells: state
                .error_cells
                .iter()
                .take(MAX_AFFECTED_CELLS)
                .cloned()
                .collect(),
            notes,
        })
    }
}

/// Target of an [`ErrorExplanation`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorTarget {
    /// A specific error cell.
    Cell(CellLocation),
    /// An output binding.
    Output(String),
}

impl fmt::Display for ErrorTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cell(location) => write!(formatter, "{location}"),
            Self::Output(name) => write!(formatter, "output {name}"),
        }
    }
}

/// Root-cause summary inside an [`ErrorExplanation`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorRootCause {
    /// Root-cause cell location.
    pub location: CellLocation,
    /// Excel error value.
    pub error: ExcelError,
    /// Classified error kind.
    pub kind: ErrorKind,
    /// Raw formula text, if any.
    pub formula: Option<String>,
    /// Whether the root cause is a cycle member.
    pub in_cycle: bool,
}

/// Bounded explanation of an error cell or output.
#[derive(Debug, Clone, PartialEq)]
pub struct ErrorExplanation {
    /// Explained target.
    pub target: ErrorTarget,
    /// Excel error value at the target, if any.
    pub error: Option<ExcelError>,
    /// Error kind at the target, if any.
    pub kind: Option<ErrorKind>,
    /// Whether the target cell itself is a root cause.
    pub is_root_cause: bool,
    /// Whether the target is part of a cycle.
    pub in_cycle: bool,
    /// Root-cause cells.
    pub root_causes: Vec<ErrorRootCause>,
    /// Precedent chain from target toward the first root cause (bounded).
    pub precedent_path: Vec<CellLocation>,
    /// Output bindings affected by the error.
    pub affected_outputs: Vec<String>,
    /// Bounded dependent/error cells affected.
    pub affected_cells: Vec<CellLocation>,
    /// Additional human-readable notes.
    pub notes: Vec<String>,
}

#[cfg(test)]
mod tests;
