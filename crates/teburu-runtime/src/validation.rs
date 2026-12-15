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

fn sheet_meta_map(workbook: &Workbook) -> (BTreeMap<SheetId, String>, BTreeMap<SheetId, usize>) {
    let mut names = BTreeMap::new();
    let mut tabs = BTreeMap::new();
    for (index, sheet) in workbook.sheets().iter().enumerate() {
        names.insert(sheet.id().clone(), sheet.name().as_str().to_owned());
        tabs.insert(sheet.id().clone(), index);
    }
    (names, tabs)
}

fn effective_value(
    workbook: &Workbook,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
    sheet_id: &SheetId,
    addr: CellAddr,
) -> CalcValue {
    let key = (sheet_id.clone(), addr);
    if let Some(value) = overlays.get(&key) {
        return value.clone();
    }
    if let Some(value) = evaluation.values.get(&key) {
        return value.clone();
    }
    match workbook
        .sheet(sheet_id)
        .and_then(|sheet| sheet.cell(addr))
        .map(teburu_core::Cell::content)
    {
        Some(CellContent::Value(value)) => CalcValue::from(value.clone()),
        Some(CellContent::Formula(formula)) => formula
            .cached_value()
            .cloned()
            .map_or(CalcValue::Empty, CalcValue::from),
        None => CalcValue::Empty,
    }
}

fn cell_location(
    sheet_id: &SheetId,
    addr: CellAddr,
    sheet_names: &BTreeMap<SheetId, String>,
) -> Option<CellLocation> {
    let sheet_name = sheet_names.get(sheet_id)?.clone();
    Some(CellLocation::new(sheet_id.clone(), sheet_name, addr))
}

fn graph_node_location(graph: &WorkbookGraph, node_id: &NodeId) -> Option<CellLocation> {
    let node = graph.node(node_id)?;
    if node.kind != NodeKind::Cell {
        return None;
    }
    let sheet_id = match node.property("sheet_id") {
        Some(GraphValue::String(value)) => SheetId::parse(value).ok()?,
        _ => return None,
    };
    let sheet_name = match node.property("sheet_name") {
        Some(GraphValue::String(value)) => value.clone(),
        _ => return None,
    };
    let cell = match node.property("address") {
        Some(GraphValue::String(value)) => CellAddr::parse_a1(value).ok()?,
        _ => return None,
    };
    Some(CellLocation::new(sheet_id, sheet_name, cell))
}

fn dependency_matches_location(dependency: &Dependency, location: &CellLocation) -> bool {
    match dependency {
        Dependency::Cell {
            sheet_id, address, ..
        } => sheet_id == &location.sheet_id && *address == location.cell,
        Dependency::Range {
            sheet_id, bounds, ..
        }
        | Dependency::Structured {
            sheet_id, bounds, ..
        } => sheet_id == &location.sheet_id && bounds.contains(location.cell),
        Dependency::ThreeD {
            sheet_ids, bounds, ..
        } => sheet_ids.contains(&location.sheet_id) && bounds.contains(location.cell),
        Dependency::WholeColumns {
            sheet_id,
            first_col,
            last_col,
            ..
        } => {
            sheet_id == &location.sheet_id
                && location.cell.col() >= *first_col
                && location.cell.col() <= *last_col
        }
        Dependency::WholeRows {
            sheet_id,
            first_row,
            last_row,
            ..
        } => {
            sheet_id == &location.sheet_id
                && location.cell.row() >= *first_row
                && location.cell.row() <= *last_row
        }
        Dependency::Name { .. }
        | Dependency::External { .. }
        | Dependency::Dynamic { .. }
        | Dependency::Volatile { .. }
        | Dependency::Capability { .. }
        | Dependency::Host { .. } => false,
    }
}

fn dependency_targets_range(dependency: &Dependency, target: &ResolvedTarget) -> bool {
    match dependency {
        Dependency::Cell {
            sheet_id, address, ..
        } => sheet_id == &target.sheet_id && target.contains(*address),
        Dependency::Range {
            sheet_id, bounds, ..
        }
        | Dependency::Structured {
            sheet_id, bounds, ..
        } => {
            sheet_id == &target.sheet_id && bounds.contains(target.top_left())
                || sheet_id == &target.sheet_id && bounds.contains(target.bottom_right())
                || sheet_id == &target.sheet_id && target.contains(bounds.top_left())
                || sheet_id == &target.sheet_id && target.contains(bounds.bottom_right())
        }
        Dependency::ThreeD {
            sheet_ids, bounds, ..
        } => {
            sheet_ids.contains(&target.sheet_id)
                && (bounds.contains(target.top_left())
                    || bounds.contains(target.bottom_right())
                    || target.contains(bounds.top_left())
                    || target.contains(bounds.bottom_right()))
        }
        Dependency::WholeColumns {
            sheet_id,
            first_col,
            last_col,
            ..
        } => {
            sheet_id == &target.sheet_id
                && target.top_left().col() <= *last_col
                && target.bottom_right().col() >= *first_col
        }
        Dependency::WholeRows {
            sheet_id,
            first_row,
            last_row,
            ..
        } => {
            sheet_id == &target.sheet_id
                && target.top_left().row() <= *last_row
                && target.bottom_right().row() >= *first_row
        }
        _ => false,
    }
}

/// Collects static validation diagnostics for a runtime session.
///
/// `manifest_diagnostics` should already include the runtime's construction
/// manifest diagnostics (warnings and any errors). `session_diagnostics` are
/// pending request or failure diagnostics from the workflow session.
#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
pub fn collect_static_diagnostics(
    workbook: &Workbook,
    bound: &BoundWorkbook,
    graph: &WorkbookGraph,
    graph_diagnostics: &[Diagnostic],
    manifest: &BindingManifest,
    manifest_diagnostics: &[Diagnostic],
    resolved_inputs: &BTreeMap<String, ResolvedTarget>,
    resolved_outputs: &BTreeMap<String, ResolvedTarget>,
    lint_config: &LintConfig,
    limits: &teburu_core::limits::Limits,
    session_diagnostics: &[Diagnostic],
) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    diagnostics.extend(manifest_diagnostics.iter().cloned());
    diagnostics.extend(bound.diagnostics.iter().cloned());
    diagnostics.extend(graph_diagnostics.iter().cloned());
    diagnostics.extend(session_diagnostics.iter().cloned());

    // Dependencies per bound formula cell.
    let mut all_deps: BTreeMap<(SheetId, CellAddr), Vec<Dependency>> = BTreeMap::new();
    for entry in &bound.formulas {
        let Some(bound_formula) = entry.result.bound.as_ref() else {
            continue;
        };
        let deps = extract_dependencies(bound_formula).dependencies;
        all_deps.insert((entry.sheet_id.clone(), entry.address), deps);
    }

    for entry in &bound.formulas {
        let key = (entry.sheet_id.clone(), entry.address);
        let location = DiagnosticLocation::sheet_cell(entry.sheet_name.clone(), entry.address);
        match entry.formula_kind {
            FormulaKind::Array { .. } => {
                diagnostics.push(
                    Diagnostic::warning(
                        codes::VAL_ARRAY_LIMITATION,
                        DiagnosticCategory::Validation,
                        format!(
                            "legacy array formula at {}!{} is evaluated as an array value but spill materialization is not implemented in this calc slice",
                            entry.sheet_name, entry.address
                        ),
                        location.clone(),
                    )
                    .with_note("outputs bound as matrices can still read array anchor values"),
                );
            }
            // Dynamic arrays are materialized by the calc engine; spill
            // obstructions are diagnosed below from declared ranges and
            // at runtime via `#SPILL!` error analysis.
            FormulaKind::DynamicArray { .. }
            | FormulaKind::DataTable { .. }
            | FormulaKind::Shared { .. }
            | FormulaKind::Normal => {}
        }

        // Potential spill obstruction via dynamic-array metadata/ranges.
        let spill_range = entry.formula_kind.range().or_else(|| {
            entry
                .result
                .bound
                .as_ref()
                .and_then(|formula| formula.spill_range)
        });
        if let Some(spill_range) = spill_range
            && !spill_range.is_whole_columns()
            && !spill_range.is_whole_rows()
            && let Some(sheet) = workbook.sheet(&entry.sheet_id)
        {
            for (addr, cell) in sheet.data().iter_range(spill_range) {
                if addr == entry.address {
                    continue;
                }
                let obstructed = !matches!(cell.content(), CellContent::Value(CellValue::Empty));
                if obstructed {
                    diagnostics.push(
                        Diagnostic::warning(
                            codes::VAL_SPILL_CONFLICT,
                            DiagnosticCategory::Validation,
                            format!(
                                "potential spill conflict: {}!{} is non-empty inside the declared spill range {}",
                                entry.sheet_name, addr, spill_range
                            ),
                            location.clone(),
                        )
                        .with_related(DiagnosticLocation::sheet_cell(
                            entry.sheet_name.clone(),
                            addr,
                        )),
                    );
                    break;
                }
            }
        }

        if let Some(deps) = all_deps.get(&key) {
            for dependency in deps {
                match dependency {
                    Dependency::WholeColumns { .. } | Dependency::WholeRows { .. } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_HUGE_RANGE,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} references an unbounded whole-row/column range",
                                    entry.sheet_name, entry.address
                                ),
                                location.clone(),
                            )
                            .with_note("prefer bounded ranges to keep calculation and dependency memory predictable"),
                        );
                    }
                    Dependency::Range {
                        sheet_id,
                        sheet_name,
                        bounds,
                    } => {
                        if bounds.cell_count() > limits.max_array_cells {
                            diagnostics.push(
                                Diagnostic::warning(
                                    codes::VAL_HUGE_RANGE,
                                    DiagnosticCategory::Validation,
                                    format!(
                                        "formula at {}!{} references {} cells on {} (exceeds max_array_cells {})",
                                        entry.sheet_name,
                                        entry.address,
                                        bounds.cell_count(),
                                        sheet_name,
                                        limits.max_array_cells
                                    ),
                                    location.clone(),
                                )
                                .with_related(DiagnosticLocation::sheet_range(
                                    sheet_name.clone(),
                                    *bounds,
                                ))
                                .with_note(format!("sheet id {sheet_id}")),
                            );
                        }
                    }
                    Dependency::Dynamic { function, call } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_VOLATILE_DYNAMIC,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} uses dynamic reference function {function} ({call})",
                                    entry.sheet_name, entry.address
                                ),
                                location.clone(),
                            )
                            .with_note("dynamic references are not resolved to static dependency edges"),
                        );
                    }
                    Dependency::Volatile { function } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_VOLATILE_DYNAMIC,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} uses volatile function {function}",
                                    entry.sheet_name, entry.address
                                ),
                                location.clone(),
                            )
                            .with_note("volatile results depend on the injected environment and recalc policy"),
                        );
                    }
                    Dependency::Capability { function } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_CAPABILITY_FUNCTION,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} uses capability-gated function {function}",
                                    entry.sheet_name, entry.address
                                ),
                                location.clone(),
                            )
                            .with_note("results depend on host capabilities and may evaluate to an Excel error when unavailable"),
                        );
                    }
                    Dependency::External { target, sheets, .. } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_EXTERNAL_LINK,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} references external workbook {} ({}); external links are never followed",
                                    entry.sheet_name,
                                    entry.address,
                                    target.display_label(),
                                    sheets
                                ),
                                location.clone(),
                            ),
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    // Declared external links are never followed implicitly.
    for link in workbook.external_links() {
        diagnostics.push(Diagnostic::warning(
            codes::VAL_EXTERNAL_LINK,
            DiagnosticCategory::Validation,
            format!(
                "workbook declares external link {} ({}) which is never followed implicitly",
                link.index(),
                link.book().target()
            ),
            DiagnosticLocation::input(format!("external_link:{}", link.index())),
        ));
    }

    // Duplicate defined names / tables (defensive: core workbook validation
    // already rejects these, but static validation re-checks the model).
    let mut name_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for defined in workbook.defined_names() {
        let scope = match defined.scope() {
            teburu_core::DefinedNameScope::Workbook => "workbook".to_owned(),
            teburu_core::DefinedNameScope::Sheet(sheet) => sheet.as_str().to_owned(),
        };
        *name_counts
            .entry((scope, defined.name().to_lowercase()))
            .or_default() += 1;
    }
    for ((_scope, name), count) in &name_counts {
        if *count > 1 {
            diagnostics.push(Diagnostic::error(
                codes::VAL_DUPLICATE_NAME,
                DiagnosticCategory::Validation,
                format!("duplicate defined name {name:?} within the same scope"),
                DiagnosticLocation::input(name.clone()),
            ));
        }
    }
    let mut table_counts: BTreeMap<String, usize> = BTreeMap::new();
    for table in workbook.tables() {
        *table_counts.entry(table.name().to_lowercase()).or_default() += 1;
    }
    for (name, count) in &table_counts {
        if *count > 1 {
            diagnostics.push(Diagnostic::error(
                codes::VAL_DUPLICATE_NAME,
                DiagnosticCategory::Validation,
                format!("duplicate table name {name:?}"),
                DiagnosticLocation::input(name.clone()),
            ));
        }
    }

    // Graph cycles vs iterative calculation settings.
    let iterate = workbook.calc_settings().iterate();
    for component in graph.cycles() {
        let mut locations: Vec<CellLocation> = component
            .iter()
            .filter_map(|node_id| graph_node_location(graph, node_id))
            .collect();
        locations.sort();
        locations.dedup();
        let Some(first) = locations.first() else {
            continue;
        };
        let diagnostic = Diagnostic::new(
            codes::VAL_CYCLE,
            if iterate {
                Severity::Warning
            } else {
                Severity::Error
            },
            DiagnosticCategory::Validation,
            format!(
                "circular dependency involving {} cell(s): {}",
                locations.len(),
                locations
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            first.to_diagnostic_location(),
        )
        .with_related_locations(
            locations
                .iter()
                .skip(1)
                .map(CellLocation::to_diagnostic_location),
        )
        .with_note(if iterate {
            "iterative calculation is enabled in workbook settings; verify convergence settings and intended circular dependency"
        } else {
            "enable iterative calculation in workbook settings or break the cycle"
        });
        diagnostics.push(diagnostic);
    }

    // Unused input binding warnings.
    for input in &manifest.inputs {
        let Some(target) = resolved_inputs.get(&input.name) else {
            continue;
        };
        let mut used = resolved_outputs
            .values()
            .any(|output| output.overlaps(target));
        if !used {
            'search: for deps in all_deps.values() {
                for dependency in deps {
                    if dependency_targets_range(dependency, target) {
                        used = true;
                        break 'search;
                    }
                }
            }
        }
        if !used {
            diagnostics.push(Diagnostic::warning(
                codes::BIND_UNUSED,
                DiagnosticCategory::Binding,
                format!(
                    "input binding {:?} targets {}!{} but no formula or output depends on it",
                    input.name, target.sheet_name, target.range
                ),
                DiagnosticLocation::input(input.name.clone()),
            ));
        }
    }

    // Lints.
    diagnostics.extend(run_lints(
        workbook,
        bound,
        manifest,
        resolved_inputs,
        lint_config,
    ));

    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}

fn error_cells_within_target(
    error_locations: &[CellLocation],
    target: &ResolvedTarget,
) -> Vec<CellLocation> {
    error_locations
        .iter()
        .filter(|location| location.sheet_id == target.sheet_id && target.contains(location.cell))
        .cloned()
        .collect()
}

pub(crate) fn read_raw_output(
    workbook: &Workbook,
    resolved: &ResolvedTarget,
    shape: crate::binding::BindingShape,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
) -> Result<OutputValue, ConversionError> {
    if resolved.rows == 1 && resolved.cols == 1 {
        let anchor = resolved.top_left();
        if shape.is_matrix()
            && let Some(spill_range) = evaluation.spill_range(&resolved.sheet_id, anchor)
            && !(spill_range.row_count() == 1 && spill_range.col_count() == 1)
        {
            return read_raw_grid(
                workbook,
                evaluation,
                overlays,
                &resolved.sheet_id,
                spill_range,
            );
        }
        let value = effective_value(workbook, evaluation, overlays, &resolved.sheet_id, anchor);
        return raw_output_from_calc(&value);
    }
    read_raw_grid(
        workbook,
        evaluation,
        overlays,
        &resolved.sheet_id,
        resolved.range,
    )
}

fn read_raw_grid(
    workbook: &Workbook,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
    sheet_id: &SheetId,
    range: teburu_core::address::RangeRef,
) -> Result<OutputValue, ConversionError> {
    let top = range.top_left();
    let bottom = range.bottom_right();
    let rows = usize::try_from(range.row_count()).unwrap_or(usize::MAX);
    let cols = usize::try_from(range.col_count()).unwrap_or(usize::MAX);
    let capacity = rows.checked_mul(cols).unwrap_or(0);
    if capacity > 1_000_000 {
        return Err(ConversionError::MatrixLimitExceeded {
            cells: capacity as u64,
            limit: 1_000_000,
        });
    }
    let mut values = Vec::with_capacity(capacity);
    for row in top.row()..=bottom.row() {
        for col in top.col()..=bottom.col() {
            let Some(addr) = CellAddr::new(row, col).ok() else {
                return Err(ConversionError::UnsupportedValue { kind: "cell" });
            };
            let value = effective_value(workbook, evaluation, overlays, sheet_id, addr);
            values.push(raw_output_from_calc(&value)?);
        }
    }
    let matrix = crate::value::Matrix::new(rows, cols, values)?;
    Ok(OutputValue::Matrix(matrix))
}

fn find_error_in_output(value: &OutputValue) -> Option<ExcelError> {
    match value {
        OutputValue::Error(error) => Some(*error),
        OutputValue::Matrix(matrix) => matrix.values().iter().find_map(find_error_in_output),
        _ => None,
    }
}

/// Performs post-calc error analysis over a fresh evaluation.
///
/// `bound` supplies static formula dependencies (used to resolve error
/// precedents even when a referenced cell is blank in the base model),
/// `graph` supplies SCC cycles and dependent traversal, and `overlays` are the
/// active runtime input overlays.
#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
pub fn analyze_errors(
    workbook: &Workbook,
    bound: &BoundWorkbook,
    graph: &WorkbookGraph,
    manifest: &BindingManifest,
    resolved_outputs: &BTreeMap<String, ResolvedTarget>,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
    date_system: DateSystem,
) -> ErrorAnalysis {
    fn gather_roots(
        location: &CellLocation,
        direct_error_precedents: &BTreeMap<CellLocation, Vec<CellLocation>>,
        error_map_keys: &BTreeSet<(SheetId, CellAddr)>,
        cycle_set: &BTreeSet<CellLocation>,
        visited: &mut BTreeSet<CellLocation>,
        depth: usize,
        roots: &mut BTreeSet<CellLocation>,
    ) {
        if cycle_set.contains(location) {
            roots.insert(location.clone());
            return;
        }
        if roots.len() >= MAX_EXPLAIN_ROOTS {
            return;
        }
        if depth == 0 {
            roots.insert(location.clone());
            return;
        }
        let predecessors: Vec<CellLocation> = direct_error_precedents
            .get(location)
            .map(|list| {
                list.iter()
                    .filter(|candidate| {
                        error_map_keys.contains(&(candidate.sheet_id.clone(), candidate.cell))
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if predecessors.is_empty() {
            roots.insert(location.clone());
            return;
        }
        if !visited.insert(location.clone()) {
            return;
        }
        for predecessor in predecessors {
            gather_roots(
                &predecessor,
                direct_error_precedents,
                error_map_keys,
                cycle_set,
                visited,
                depth.saturating_sub(1),
                roots,
            );
        }
    }

    let (sheet_names, tab_indices) = sheet_meta_map(workbook);
    let mut keys: BTreeSet<(SheetId, CellAddr)> = BTreeSet::new();
    for sheet in workbook.sheets() {
        for (addr, _) in sheet.data().iter() {
            keys.insert((sheet.id().clone(), addr));
        }
    }
    for key in evaluation.values.keys() {
        keys.insert(key.clone());
    }
    for key in overlays.keys() {
        keys.insert(key.clone());
    }
    let mut error_map: BTreeMap<(SheetId, CellAddr), ExcelError> = BTreeMap::new();
    for (sheet_id, addr) in &keys {
        let value = effective_value(workbook, evaluation, overlays, sheet_id, *addr);
        if let CalcValue::Error(error) = value {
            error_map.insert((sheet_id.clone(), *addr), error);
        }
    }

    let mut error_locations: Vec<CellLocation> = error_map
        .keys()
        .filter_map(|(sheet_id, addr)| cell_location(sheet_id, *addr, &sheet_names))
        .collect();
    error_locations.sort_by_key(|location| {
        (
            tab_indices
                .get(&location.sheet_id)
                .copied()
                .unwrap_or(usize::MAX),
            location.cell,
        )
    });

    // Formula raw texts from the base workbook.
    let mut formula_texts: BTreeMap<(SheetId, CellAddr), String> = BTreeMap::new();
    for sheet in workbook.sheets() {
        for (addr, cell) in sheet.data().iter() {
            if let Some(formula) = cell.formula() {
                formula_texts.insert((sheet.id().clone(), addr), formula.raw_text().to_owned());
            }
        }
    }

    // Static dependencies per formula cell.
    let mut formula_deps: BTreeMap<CellLocation, Vec<Dependency>> = BTreeMap::new();
    for entry in &bound.formulas {
        let Some(bound_formula) = entry.result.bound.as_ref() else {
            continue;
        };
        if let Some(location) = cell_location(&entry.sheet_id, entry.address, &sheet_names) {
            let deps = extract_dependencies(bound_formula).dependencies;
            formula_deps.insert(location, deps);
        }
    }

    // Cycle cells from graph SCCs.
    let mut cycle_cells: Vec<CellLocation> = Vec::new();
    for component in graph.cycles() {
        for node_id in component {
            if let Some(location) = graph_node_location(graph, &node_id) {
                cycle_cells.push(location);
            }
        }
    }
    cycle_cells.sort_by_key(|location| {
        (
            tab_indices
                .get(&location.sheet_id)
                .copied()
                .unwrap_or(usize::MAX),
            location.cell,
        )
    });
    cycle_cells.dedup();
    let cycle_set: BTreeSet<CellLocation> = cycle_cells.iter().cloned().collect();

    // Direct error precedents keyed by cell location.
    let mut direct_error_precedents: BTreeMap<CellLocation, Vec<CellLocation>> = BTreeMap::new();
    let mut sorted_error_locations = error_locations.clone();
    sorted_error_locations.sort();
    for location in &sorted_error_locations {
        let Some(deps) = formula_deps.get(location) else {
            continue;
        };
        let mut precedents: BTreeSet<CellLocation> = BTreeSet::new();
        for dependency in deps {
            match dependency {
                Dependency::Cell {
                    sheet_id, address, ..
                } => {
                    if error_map.contains_key(&(sheet_id.clone(), *address))
                        && let Some(precedent) = cell_location(sheet_id, *address, &sheet_names)
                    {
                        precedents.insert(precedent);
                    }
                }
                Dependency::Range {
                    sheet_id, bounds, ..
                }
                | Dependency::Structured {
                    sheet_id, bounds, ..
                } => {
                    for other in &error_locations {
                        if &other.sheet_id == sheet_id && bounds.contains(other.cell) {
                            precedents.insert(other.clone());
                        }
                    }
                }
                Dependency::ThreeD {
                    sheet_ids, bounds, ..
                } => {
                    for other in &error_locations {
                        if sheet_ids.contains(&other.sheet_id) && bounds.contains(other.cell) {
                            precedents.insert(other.clone());
                        }
                    }
                }
                Dependency::WholeColumns {
                    sheet_id,
                    first_col,
                    last_col,
                    ..
                } => {
                    for other in &error_locations {
                        if &other.sheet_id == sheet_id
                            && other.cell.col() >= *first_col
                            && other.cell.col() <= *last_col
                        {
                            precedents.insert(other.clone());
                        }
                    }
                }
                Dependency::WholeRows {
                    sheet_id,
                    first_row,
                    last_row,
                    ..
                } => {
                    for other in &error_locations {
                        if &other.sheet_id == sheet_id
                            && other.cell.row() >= *first_row
                            && other.cell.row() <= *last_row
                        {
                            precedents.insert(other.clone());
                        }
                    }
                }
                _ => {}
            }
        }
        precedents.remove(location);
        direct_error_precedents.insert(location.clone(), precedents.into_iter().collect());
    }

    // Helper root-cause traversal bounded in depth and count.
    let error_map_keys: BTreeSet<(SheetId, CellAddr)> = error_map.keys().cloned().collect();

    // Dependents closure helper (graph + static deps for blank cells).
    let dependent_cells = |location: &CellLocation| -> Vec<CellLocation> {
        let mut result: BTreeSet<CellLocation> = BTreeSet::new();
        let mut direct_formulas: Vec<CellLocation> = Vec::new();
        for (formula_location, deps) in &formula_deps {
            if formula_location == location {
                continue;
            }
            if deps
                .iter()
                .any(|dependency| dependency_matches_location(dependency, location))
            {
                direct_formulas.push(formula_location.clone());
            }
        }
        if let Some(node_id) = graph.cell_node_id(&location.sheet_id, location.cell)
            && let Some(node) = graph.node(node_id)
        {
            for dependent_id in graph.transitive_dependents(&node.id) {
                if let Some(dependent) = graph_node_location(graph, &dependent_id) {
                    result.insert(dependent);
                }
            }
        }
        for formula_location in direct_formulas {
            result.insert(formula_location.clone());
            if let Some(node_id) =
                graph.cell_node_id(&formula_location.sheet_id, formula_location.cell)
                && let Some(node) = graph.node(node_id)
            {
                for dependent_id in graph.transitive_dependents(&node.id) {
                    if let Some(dependent) = graph_node_location(graph, &dependent_id) {
                        result.insert(dependent);
                    }
                }
            }
        }
        result.remove(location);
        result.into_iter().collect()
    };

    let affected_outputs_for =
        |dependents: &[CellLocation], location: &CellLocation| -> Vec<String> {
            let mut names = Vec::new();
            for output in &manifest.outputs {
                let Some(target) = resolved_outputs.get(&output.name) else {
                    continue;
                };
                let direct = target.sheet_id == location.sheet_id && target.contains(location.cell);
                let downstream = dependents.iter().any(|dependent| {
                    dependent.sheet_id == target.sheet_id && target.contains(dependent.cell)
                });
                if direct || downstream {
                    names.push(output.name.clone());
                }
            }
            names
        };

    let mut error_cells: Vec<ErrorCell> = Vec::new();
    for location in &error_locations {
        let key = (location.sheet_id.clone(), location.cell);
        let Some(&error) = error_map.get(&key) else {
            continue;
        };
        let in_cycle = cycle_set.contains(location);
        let kind = if in_cycle {
            ErrorKind::Cycle
        } else {
            ErrorKind::from_excel(error)
        };
        let direct_precedents: Vec<CellLocation> = direct_error_precedents
            .get(location)
            .cloned()
            .unwrap_or_default();
        let is_root_cause = in_cycle || direct_precedents.is_empty();
        let propagated_from = if is_root_cause {
            None
        } else {
            direct_precedents.first().cloned()
        };
        let mut roots_set: BTreeSet<CellLocation> = BTreeSet::new();
        if is_root_cause {
            roots_set.insert(location.clone());
        } else {
            let mut visited = BTreeSet::new();
            for predecessor in &direct_precedents {
                gather_roots(
                    predecessor,
                    &direct_error_precedents,
                    &error_map_keys,
                    &cycle_set,
                    &mut visited,
                    MAX_EXPLAIN_DEPTH.saturating_sub(1),
                    &mut roots_set,
                );
            }
            if roots_set.is_empty() {
                roots_set.insert(location.clone());
            }
        }
        let root_causes: Vec<CellLocation> =
            roots_set.into_iter().take(MAX_EXPLAIN_ROOTS).collect();
        let dependents = dependent_cells(location);
        let affected_outputs = affected_outputs_for(&dependents, location);
        error_cells.push(ErrorCell {
            location: location.clone(),
            error,
            kind,
            is_root_cause,
            in_cycle,
            formula: formula_texts.get(&key).cloned(),
            propagated_from,
            root_causes,
            affected_outputs,
            affected_cells: dependents.into_iter().take(MAX_AFFECTED_CELLS).collect(),
        });
    }

    // Diagnostics for error cells.
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for cell in &error_cells {
        let location = cell.location.to_diagnostic_location();
        if cell.in_cycle {
            diagnostics.push(
                Diagnostic::error(
                    codes::ERR_CYCLE,
                    DiagnosticCategory::Calculation,
                    format!("cycle error {} at {}", cell.error, cell.location),
                    location,
                )
                .with_note("cell participates in a circular dependency"),
            );
        } else if cell.is_root_cause {
            diagnostics.push(
                Diagnostic::error(
                    codes::ERR_ROOT_CAUSE,
                    DiagnosticCategory::Calculation,
                    format!("root-cause error {} at {}", cell.error, cell.location),
                    location,
                )
                .with_note(format!("error kind: {}", cell.kind)),
            );
        } else {
            let mut diagnostic = Diagnostic::warning(
                codes::ERR_PROPAGATED,
                DiagnosticCategory::Calculation,
                format!(
                    "error {} at {} propagated from {}",
                    cell.error,
                    cell.location,
                    cell.propagated_from
                        .as_ref()
                        .map_or_else(|| "a precedent".to_owned(), ToString::to_string)
                ),
                location,
            )
            .with_note(format!("error kind: {}", cell.kind));
            if let Some(origin) = &cell.propagated_from {
                diagnostic = diagnostic.with_related(origin.to_diagnostic_location());
            }
            diagnostics.push(diagnostic);
        }
    }

    // Per-output error state and diagnostics.
    let mut output_states: Vec<OutputErrorState> = Vec::new();
    let mut output_errors: Vec<OutputErrorState> = Vec::new();
    for output in &manifest.outputs {
        let Some(resolved) = resolved_outputs.get(&output.name) else {
            continue;
        };
        let cells_with_errors = error_cells_within_target(&error_locations, resolved);
        let mut roots: BTreeSet<CellLocation> = BTreeSet::new();
        for location in &cells_with_errors {
            if let Some(entry) = error_cells
                .iter()
                .find(|candidate| &candidate.location == location)
            {
                for root in &entry.root_causes {
                    roots.insert(root.clone());
                }
            }
        }
        let raw = read_raw_output(workbook, resolved, output.shape, evaluation, overlays);
        let mut conversion_error: Option<String> = None;
        let mut excel_error: Option<ExcelError> = None;
        match raw {
            Ok(raw) => match convert_output_value(
                raw,
                &output.value_type,
                &output.shape,
                &output.constraints,
                resolved.rows,
                resolved.cols,
                date_system,
            ) {
                Ok(value) => {
                    excel_error = find_error_in_output(&value);
                }
                Err(error) => {
                    conversion_error = Some(error.to_string());
                }
            },
            Err(error) => {
                conversion_error = Some(error.to_string());
            }
        }
        if excel_error.is_none()
            && let Some(first) = cells_with_errors.first()
            && let Some(entry) = error_cells
                .iter()
                .find(|candidate| &candidate.location == first)
        {
            excel_error = Some(entry.error);
        }
        let state = OutputErrorState {
            output: output.name.clone(),
            fresh: true,
            excel_error,
            error_cells: cells_with_errors.clone(),
            root_causes: roots.into_iter().collect(),
            conversion_error,
        };
        if state.has_error() {
            let primary = if resolved.is_single_cell()
                && let Some(location) =
                    cell_location(&resolved.sheet_id, resolved.top_left(), &sheet_names)
            {
                location.to_diagnostic_location()
            } else {
                DiagnosticLocation::sheet_range(resolved.sheet_name.clone(), resolved.range)
            };
            if let Some(error) = state.excel_error {
                let mut diagnostic = Diagnostic::error(
                    codes::ERR_OUTPUT,
                    DiagnosticCategory::Calculation,
                    format!("output {:?} resolves to Excel error {error}", output.name),
                    primary.clone(),
                )
                .with_note(format!("affected error cells: {}", state.error_cells.len()));
                if let Some(root) = state.root_causes.first() {
                    diagnostic = diagnostic.with_related(root.to_diagnostic_location());
                }
                diagnostics.push(diagnostic);
            }
            if let Some(conversion) = &state.conversion_error {
                diagnostics.push(Diagnostic::error(
                    codes::ERR_OUTPUT_CONVERSION,
                    DiagnosticCategory::Runtime,
                    format!(
                        "output {:?} failed typed conversion: {conversion}",
                        output.name
                    ),
                    primary,
                ));
            }
            output_errors.push(state.clone());
        }
        output_states.push(state);
    }

    diagnostics.sort();
    diagnostics.dedup();

    ErrorAnalysis {
        error_cells,
        output_errors,
        output_states,
        cycle_cells,
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_kind_maps_all_excel_errors() {
        for error in ExcelError::ALL {
            let kind = ErrorKind::from_excel(error);
            assert!(!kind.as_str().is_empty());
        }
        assert_eq!(
            ErrorKind::from_excel(ExcelError::Div0),
            ErrorKind::DivisionByZero
        );
        assert_eq!(ErrorKind::from_excel(ExcelError::Spill), ErrorKind::Spill);
    }
}
