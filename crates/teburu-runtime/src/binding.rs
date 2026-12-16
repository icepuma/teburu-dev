//! Application-owned input/output binding manifest, targets, and validation.
//!
//! Bindings describe the typed workbook interface an application uses. They
//! are deliberately separate from the workbook package and are never stored in
//! workbook parts (see `docs/plan/README.md` §2.3 and ADR-0009). The manifest
//! itself is a plain Rust value with builders; wire serialization lives in
//! `teburu-wire` in a later slice.
//!
//! # Targets
//!
//! [`BindingTarget`] supports:
//! - a sheet-qualified single cell ([`BindingTarget::Cell`]);
//! - a sheet-qualified rectangular cell range ([`BindingTarget::Range`]);
//! - a workbook- or sheet-scoped defined name referring to a cell rectangle
//!   ([`BindingTarget::DefinedName`]);
//! - a table region (`All`, `Data`, `Headers`, `Totals`) resolved from the
//!   table range and header/totals row counts ([`BindingTarget::TableRegion`]).
//!
//! Whole-row/whole-column targets and non-worksheet sheets are rejected by
//! manifest validation; table/name targets must resolve to a cell rectangle.
//!
//! # Manifest validation
//!
//! [`validate_manifest`] (and [`validate_manifest_with_limits`]) produces
//! field-level [`Diagnostic`]s with stable codes in [`crate::codes`]. Errors
//! block runtime construction; warnings (overlapping bindings, blank output
//! targets, unused inputs) are exposed and surfaced by validation reports.
//!
//! Validation checks:
//! - manifest version, binding names (non-empty, length, characters, reserved
//!   `teburu.` prefix), case-insensitive uniqueness across inputs and outputs;
//! - target resolution (sheet/name/table/region existence, ambiguity,
//!   worksheet-kind, rectangular bounds, range-size limit);
//! - shape consistency between [`BindingType`], [`BindingShape`], and target
//!   geometry;
//! - formula protection for inputs: by default an input targeting a formula
//!   cell is rejected with `TB-BIND-005` unless
//!   [`OverwritePolicy::AllowFormulaOverwrite`] is explicit;
//! - input default values (type/shape/constraints/date system);
//! - output sanity (blank output target warning) and overlapping targets
//!   warning across all bindings.

mod manifest;
mod targets;
mod validation;

pub use targets::{
    BindingTarget, ResolvedTarget, TableRegionKind, TargetResolutionError, resolve_target,
};

pub use manifest::{validate_manifest, validate_manifest_structure, validate_manifest_with_limits};
pub use validation::validate_binding_name;
use validation::{
    diagnostic_for_target_error, validate_non_workbook_default, validate_target_role,
    validate_type_shape, validate_type_shape_for_target,
};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use teburu_core::address::{AddressError, CellAddr, QualifiedRangeRef, RangeRef, SheetQualifier};
use teburu_core::date::DateSystem;
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::ids::SheetId;
use teburu_core::limits::Limits;
use teburu_core::sheet::SheetKind;
use teburu_core::workbook::{DefinedNameScope, Workbook};

use crate::errors::{ConversionError, codes};
use crate::value::{InputValue, convert_input_to_cells};

/// Schema version of the in-memory binding manifest format.
pub const BINDING_MANIFEST_VERSION: u32 = 1;

/// Value type of a binding (scalar element type or a nested matrix type).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BindingType {
    /// Finite Excel number.
    Number,
    /// Integral number within Excel's exact integer range.
    Integer,
    /// Boolean (`TRUE`/`FALSE`).
    Bool,
    /// UTF-8 text.
    Text,
    /// Typed civil date/date-time serialized using the workbook date system.
    Date,
    /// Any scalar cell value (including blanks and error literals).
    Any,
    /// Matrix of the inner scalar type; cannot nest another matrix.
    Matrix(Box<Self>),
}

impl BindingType {
    /// Creates a matrix type from an inner scalar binding type.
    #[must_use]
    pub fn matrix(inner: Self) -> Self {
        Self::Matrix(Box::new(inner))
    }

    /// Returns whether this is a [`BindingType::Matrix`].
    #[must_use]
    pub const fn is_matrix(&self) -> bool {
        matches!(self, Self::Matrix(_))
    }

    /// Returns the scalar element type used for each matrix cell.
    ///
    /// For a matrix type this is the inner type; for a scalar type it is the
    /// type itself.
    #[must_use]
    pub const fn element_type(&self) -> &Self {
        match self {
            Self::Matrix(inner) => inner,
            other => other,
        }
    }

    /// Returns a human-readable type description used in diagnostics/messages.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Number => "number".to_owned(),
            Self::Integer => "integer".to_owned(),
            Self::Bool => "bool".to_owned(),
            Self::Text => "text".to_owned(),
            Self::Date => "date".to_owned(),
            Self::Any => "any".to_owned(),
            Self::Matrix(inner) => format!("matrix<{}>", inner.describe()),
        }
    }
}

impl fmt::Display for BindingType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.describe())
    }
}

/// Expected shape of a binding value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BindingShape {
    /// Single scalar value.
    #[default]
    Scalar,
    /// Rectangular matrix, optionally constrained to fixed dimensions.
    Matrix {
        /// Required row count, if fixed.
        rows: Option<u32>,
        /// Required column count, if fixed.
        cols: Option<u32>,
    },
}

impl BindingShape {
    /// Returns an unconstrained matrix shape.
    #[must_use]
    pub const fn matrix() -> Self {
        Self::Matrix {
            rows: None,
            cols: None,
        }
    }

    /// Returns a matrix shape fixed to `rows` x `cols` cells.
    #[must_use]
    pub const fn matrix_of(rows: u32, cols: u32) -> Self {
        Self::Matrix {
            rows: Some(rows),
            cols: Some(cols),
        }
    }

    /// Returns the shape inferred from a binding type: scalar types default to
    /// [`BindingShape::Scalar`], matrix types to an unconstrained matrix.
    #[must_use]
    pub fn inferred_for_type(ty: &BindingType) -> Self {
        if ty.is_matrix() {
            Self::matrix()
        } else {
            Self::Scalar
        }
    }

    /// Returns whether this is a scalar shape.
    #[must_use]
    pub const fn is_scalar(self) -> bool {
        matches!(self, Self::Scalar)
    }

    /// Returns whether this is a matrix shape.
    #[must_use]
    pub const fn is_matrix(self) -> bool {
        matches!(self, Self::Matrix { .. })
    }

    /// Returns fixed dimensions when both row and column counts are set.
    #[must_use]
    pub const fn fixed_dims(self) -> Option<(u32, u32)> {
        match self {
            Self::Matrix {
                rows: Some(rows),
                cols: Some(cols),
            } => Some((rows, cols)),
            Self::Scalar | Self::Matrix { .. } => None,
        }
    }

    /// Returns a human-readable description used in diagnostics/messages.
    #[must_use]
    pub fn describe(self) -> String {
        match self {
            Self::Scalar => "scalar".to_owned(),
            Self::Matrix { rows, cols } => match (rows, cols) {
                (Some(rows), Some(cols)) => format!("matrix {rows}x{cols}"),
                (Some(rows), None) => format!("matrix {rows}x?"),
                (None, Some(cols)) => format!("matrix ?x{cols}"),
                (None, None) => "matrix".to_owned(),
            },
        }
    }
}

impl fmt::Display for BindingShape {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.describe())
    }
}

/// Value constraints applied to every scalar element of a binding or input
/// spec.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BindingConstraints {
    /// Minimum numeric value (applies to number/integer/date serial values).
    pub min: Option<f64>,
    /// Maximum numeric value (applies to number/integer/date serial values).
    pub max: Option<f64>,
    /// Minimum text length in Unicode scalar values.
    pub min_length: Option<usize>,
    /// Maximum text length in Unicode scalar values.
    pub max_length: Option<usize>,
    /// Allowed exact text values (empty means unconstrained).
    pub allowed_values: Vec<String>,
}

impl BindingConstraints {
    /// Creates unconstrained defaults.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the minimum numeric value.
    #[must_use]
    pub fn with_min(mut self, min: f64) -> Self {
        self.min = Some(min);
        self
    }

    /// Sets the maximum numeric value.
    #[must_use]
    pub fn with_max(mut self, max: f64) -> Self {
        self.max = Some(max);
        self
    }

    /// Sets the minimum text length.
    #[must_use]
    pub const fn with_min_length(mut self, min_length: usize) -> Self {
        self.min_length = Some(min_length);
        self
    }

    /// Sets the maximum text length.
    #[must_use]
    pub const fn with_max_length(mut self, max_length: usize) -> Self {
        self.max_length = Some(max_length);
        self
    }

    /// Sets the allowed exact text values.
    #[must_use]
    pub fn with_allowed_values<I, S>(mut self, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.allowed_values = values.into_iter().map(Into::into).collect();
        self
    }

    /// Validates the constraint definition itself.
    ///
    /// # Errors
    ///
    /// Returns [`ConversionError::InvalidConstraintDefinition`] for non-finite
    /// bounds, inverted numeric bounds, or inverted length bounds.
    pub fn validate(&self) -> Result<(), ConversionError> {
        if let Some(min) = self.min
            && !min.is_finite()
        {
            return Err(ConversionError::InvalidConstraintDefinition {
                reason: "min must be finite".to_owned(),
            });
        }
        if let Some(max) = self.max
            && !max.is_finite()
        {
            return Err(ConversionError::InvalidConstraintDefinition {
                reason: "max must be finite".to_owned(),
            });
        }
        if let (Some(min), Some(max)) = (self.min, self.max)
            && min > max
        {
            return Err(ConversionError::InvalidConstraintDefinition {
                reason: "min must not exceed max".to_owned(),
            });
        }
        if let (Some(min), Some(max)) = (self.min_length, self.max_length)
            && min > max
        {
            return Err(ConversionError::InvalidConstraintDefinition {
                reason: "min_length must not exceed max_length".to_owned(),
            });
        }
        if self.allowed_values.iter().any(String::is_empty) {
            return Err(ConversionError::InvalidConstraintDefinition {
                reason: "allowed_values entries must not be empty".to_owned(),
            });
        }
        Ok(())
    }
}

/// Policy controlling whether an input may overlay a cell that holds a formula.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OverwritePolicy {
    /// Reject inputs targeting formula cells (the default).
    #[default]
    RejectFormulas,
    /// Allow explicit what-if overlays over formula cells.
    AllowFormulaOverwrite,
}

impl OverwritePolicy {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RejectFormulas => "reject_formulas",
            Self::AllowFormulaOverwrite => "allow_formula_overwrite",
        }
    }

    /// Returns whether the policy permits overwriting formula cells.
    #[must_use]
    pub const fn allows_formula_overwrite(self) -> bool {
        matches!(self, Self::AllowFormulaOverwrite)
    }
}

/// Named input binding in the manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct InputBinding {
    /// Unique application-level binding name.
    pub name: String,
    /// Workbook target cell/range/name/table region.
    pub target: BindingTarget,
    /// Expected value type.
    pub value_type: BindingType,
    /// Expected scalar/matrix shape.
    pub shape: BindingShape,
    /// Value constraints applied to each scalar element.
    pub constraints: BindingConstraints,
    /// Optional default host value (validated at manifest validation).
    pub default: Option<InputValue>,
    /// Formula overwrite policy.
    pub overwrite: OverwritePolicy,
    /// Human-readable description.
    pub description: String,
}

impl InputBinding {
    /// Creates an input binding with shape inferred from `value_type`, default
    /// constraints, no default, and formula protection enabled.
    #[must_use]
    pub fn new(name: impl Into<String>, target: BindingTarget, value_type: BindingType) -> Self {
        let shape = BindingShape::inferred_for_type(&value_type);
        Self {
            name: name.into(),
            target,
            value_type,
            shape,
            constraints: BindingConstraints::default(),
            default: None,
            overwrite: OverwritePolicy::RejectFormulas,
            description: String::new(),
        }
    }

    /// Sets the expected shape.
    #[must_use]
    pub const fn with_shape(mut self, shape: BindingShape) -> Self {
        self.shape = shape;
        self
    }

    /// Sets value constraints.
    #[must_use]
    pub fn with_constraints(mut self, constraints: BindingConstraints) -> Self {
        self.constraints = constraints;
        self
    }

    /// Sets a default host value.
    #[must_use]
    pub fn with_default(mut self, default: InputValue) -> Self {
        self.default = Some(default);
        self
    }

    /// Sets the formula overwrite policy.
    #[must_use]
    pub const fn with_overwrite_policy(mut self, overwrite: OverwritePolicy) -> Self {
        self.overwrite = overwrite;
        self
    }

    /// Sets the human-readable description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }
}

/// Named output binding in the manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputBinding {
    /// Unique application-level binding name.
    pub name: String,
    /// Workbook target cell/range/name/table region.
    pub target: BindingTarget,
    /// Expected value type.
    pub value_type: BindingType,
    /// Expected scalar/matrix shape.
    pub shape: BindingShape,
    /// Value constraints applied to each scalar element.
    pub constraints: BindingConstraints,
    /// Human-readable description.
    pub description: String,
}

impl OutputBinding {
    /// Creates an output binding with shape inferred from `value_type` and
    /// unconstrained values.
    #[must_use]
    pub fn new(name: impl Into<String>, target: BindingTarget, value_type: BindingType) -> Self {
        let shape = BindingShape::inferred_for_type(&value_type);
        Self {
            name: name.into(),
            target,
            value_type,
            shape,
            constraints: BindingConstraints::default(),
            description: String::new(),
        }
    }

    /// Sets the expected shape.
    #[must_use]
    pub const fn with_shape(mut self, shape: BindingShape) -> Self {
        self.shape = shape;
        self
    }

    /// Sets value constraints.
    #[must_use]
    pub fn with_constraints(mut self, constraints: BindingConstraints) -> Self {
        self.constraints = constraints;
        self
    }

    /// Sets the human-readable description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }
}

/// Application-owned, versioned manifest of input and output bindings.
#[derive(Debug, Clone, PartialEq)]
pub struct BindingManifest {
    /// Manifest schema version; currently [`BINDING_MANIFEST_VERSION`].
    pub version: u32,
    /// Input bindings.
    pub inputs: Vec<InputBinding>,
    /// Output bindings.
    pub outputs: Vec<OutputBinding>,
}

impl Default for BindingManifest {
    fn default() -> Self {
        Self::new()
    }
}

impl BindingManifest {
    /// Creates an empty version-1 manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            version: BINDING_MANIFEST_VERSION,
            inputs: Vec::new(),
            outputs: Vec::new(),
        }
    }

    /// Appends an input binding (builder style; duplicates are diagnosed by
    /// validation rather than rejected here).
    #[must_use]
    pub fn with_input(mut self, input: InputBinding) -> Self {
        self.inputs.push(input);
        self
    }

    /// Appends an output binding (builder style).
    #[must_use]
    pub fn with_output(mut self, output: OutputBinding) -> Self {
        self.outputs.push(output);
        self
    }

    /// Appends an input binding in place.
    pub fn add_input(&mut self, input: InputBinding) {
        self.inputs.push(input);
    }

    /// Appends an output binding in place.
    pub fn add_output(&mut self, output: OutputBinding) {
        self.outputs.push(output);
    }

    /// Finds an input binding by exact name.
    #[must_use]
    pub fn input(&self, name: &str) -> Option<&InputBinding> {
        self.inputs.iter().find(|input| input.name == name)
    }

    /// Finds an output binding by exact name.
    #[must_use]
    pub fn output(&self, name: &str) -> Option<&OutputBinding> {
        self.outputs.iter().find(|output| output.name == name)
    }

    /// Returns input binding names in manifest order.
    #[must_use]
    pub fn input_names(&self) -> Vec<&str> {
        self.inputs
            .iter()
            .map(|input| input.name.as_str())
            .collect()
    }

    /// Returns output binding names in manifest order.
    #[must_use]
    pub fn output_names(&self) -> Vec<&str> {
        self.outputs
            .iter()
            .map(|output| output.name.as_str())
            .collect()
    }

    /// Validates this manifest against `workbook` using default limits.
    #[must_use]
    pub fn validate_against(&self, workbook: &Workbook) -> Vec<Diagnostic> {
        validate_manifest(self, workbook)
    }
}

fn binding_location_for_input(name: &str, resolved: Option<&ResolvedTarget>) -> DiagnosticLocation {
    match resolved {
        Some(target) if target.is_single_cell() => {
            DiagnosticLocation::sheet_cell(target.sheet_name.clone(), target.top_left())
        }
        Some(target) => DiagnosticLocation::sheet_range(target.sheet_name.clone(), target.range),
        None => DiagnosticLocation::input(name),
    }
}

fn binding_location_for_output(
    name: &str,
    resolved: Option<&ResolvedTarget>,
) -> DiagnosticLocation {
    match resolved {
        Some(target) if target.is_single_cell() => {
            DiagnosticLocation::sheet_cell(target.sheet_name.clone(), target.top_left())
        }
        Some(target) => DiagnosticLocation::sheet_range(target.sheet_name.clone(), target.range),
        None => DiagnosticLocation::input(format!("output:{name}")),
    }
}

fn binding_name_error(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("binding name cannot be empty");
    }
    if name.chars().count() > 255 {
        return Some("binding name exceeds 255 characters");
    }
    if name.to_lowercase().starts_with("teburu.") {
        return Some("binding names starting with 'teburu.' are reserved");
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Some("binding name cannot be empty");
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Some("binding name must start with an ASCII letter or underscore");
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')) {
        return Some("binding name may contain only ASCII letters, digits, '_', '-', and '.'");
    }
    None
}

/// Resolved input and output target maps keyed by binding name.
pub type ResolvedManifestTargets = (
    BTreeMap<String, ResolvedTarget>,
    BTreeMap<String, ResolvedTarget>,
);

/// Returns the resolved input and output targets for a validated manifest.
///
/// # Errors
///
/// Returns the first target resolution error found.
pub fn resolve_manifest_targets(
    manifest: &BindingManifest,
    workbook: &Workbook,
) -> Result<ResolvedManifestTargets, TargetResolutionError> {
    let mut inputs = BTreeMap::new();
    for input in &manifest.inputs {
        if input.target.is_workbook_target() {
            inputs.insert(input.name.clone(), resolve_target(workbook, &input.target)?);
        }
    }
    let mut outputs = BTreeMap::new();
    for output in &manifest.outputs {
        if output.target.is_workbook_target() {
            outputs.insert(
                output.name.clone(),
                resolve_target(workbook, &output.target)?,
            );
        }
    }
    Ok((inputs, outputs))
}

/// Returns the date system of `workbook` for boundary conversions.
#[must_use]
pub fn workbook_date_system(workbook: &Workbook) -> DateSystem {
    workbook.calc_settings().date_system()
}
