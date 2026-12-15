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
            Self::Scalar => None,
            Self::Matrix {
                rows: Some(rows),
                cols: Some(cols),
            } => Some((rows, cols)),
            Self::Matrix { .. } => None,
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

/// Table region selector for [`BindingTarget::TableRegion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableRegionKind {
    /// Entire table range including headers and totals.
    All,
    /// Data rows only (excluding header and totals rows).
    Data,
    /// Header row only.
    Headers,
    /// Totals row only.
    Totals,
}

impl TableRegionKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Data => "data",
            Self::Headers => "headers",
            Self::Totals => "totals",
        }
    }
}

impl fmt::Display for TableRegionKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Target of an input or output binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingTarget {
    /// A single cell on a worksheet.
    Cell {
        /// Sheet name (case-insensitive lookup at validation).
        sheet: String,
        /// Cell address.
        cell: CellAddr,
    },
    /// A rectangular cell range on a worksheet.
    Range {
        /// Sheet name (case-insensitive lookup at validation).
        sheet: String,
        /// Range bounds (must be a cell rectangle).
        range: RangeRef,
    },
    /// A workbook- or sheet-scoped defined name whose `refers_to` is a cell
    /// rectangle.
    DefinedName {
        /// Defined name text.
        name: String,
        /// Optional sheet context for sheet-scoped names.
        sheet: Option<String>,
    },
    /// A table region.
    TableRegion {
        /// Table name (case-insensitive lookup at validation).
        table: String,
        /// Region selector.
        region: TableRegionKind,
    },
    /// A dynamic-array spill target anchored at a worksheet cell. Outputs read
    /// the spilled matrix when the anchor spills; inputs reject spill targets.
    Spill {
        /// Sheet name (case-insensitive lookup at validation).
        sheet: String,
        /// Spill anchor cell address.
        anchor: CellAddr,
    },
    /// A workflow argument input target (declared input supplied via the API
    /// and consumed by a workflow run rather than a workbook cell).
    WorkflowArgument {
        /// Workflow name.
        workflow: String,
        /// Parameter/argument name.
        parameter: String,
        /// Optional zero-based positional index.
        position: Option<u32>,
    },
    /// A VBA procedure/macro argument input target.
    ProcedureArgument {
        /// Procedure name (`Proc` or `Module.Proc`).
        procedure: String,
        /// Parameter/argument name.
        parameter: String,
        /// Optional zero-based positional index.
        position: Option<u32>,
    },
    /// A declared prompt (`InputBox`/API prompt) response field.
    PromptField {
        /// Prompt/input name.
        name: String,
        /// Optional prompt title.
        title: Option<String>,
        /// Optional prompt message.
        message: Option<String>,
    },
    /// A declared structured form field.
    FormField {
        /// Form name.
        form: String,
        /// Field name within the form.
        field: String,
    },
    /// A declared message-button response input.
    MessageResponse {
        /// Message/input name.
        name: String,
        /// Optional message title.
        title: Option<String>,
    },
    /// A declared host-capability/host-provided input value.
    HostInput {
        /// Input/value name.
        name: String,
        /// Optional capability identifier (`vfs`, `http`, `environment`, ...).
        capability: Option<String>,
    },
    /// A declared file/blob picker input.
    FileInput {
        /// Input name.
        name: String,
        /// Accepted media types (empty means any).
        media_types: Vec<String>,
        /// Optional maximum blob size in bytes.
        max_bytes: Option<u64>,
    },
    /// A workflow return-value output target.
    WorkflowReturn {
        /// Workflow name.
        workflow: String,
    },
    /// A VBA procedure/macro return-value output target.
    ProcedureReturn {
        /// Procedure name.
        procedure: String,
    },
    /// A message-event output target matched by event title/name.
    MessageEvent {
        /// Event/message name.
        name: String,
    },
}

impl BindingTarget {
    /// Parses a sheet-qualified A1 cell target.
    ///
    /// # Errors
    ///
    /// Returns [`AddressError`] for an invalid or out-of-bounds cell address.
    pub fn cell(sheet: impl Into<String>, a1: &str) -> Result<Self, AddressError> {
        Ok(Self::Cell {
            sheet: sheet.into(),
            cell: CellAddr::parse_a1(a1)?,
        })
    }

    /// Creates a cell target from an already validated address.
    #[must_use]
    pub fn cell_addr(sheet: impl Into<String>, cell: CellAddr) -> Self {
        Self::Cell {
            sheet: sheet.into(),
            cell,
        }
    }

    /// Parses a sheet-qualified A1 range target.
    ///
    /// # Errors
    ///
    /// Returns [`AddressError`] for an invalid or out-of-bounds range.
    pub fn range(sheet: impl Into<String>, a1: &str) -> Result<Self, AddressError> {
        Ok(Self::Range {
            sheet: sheet.into(),
            range: RangeRef::parse_a1(a1)?,
        })
    }

    /// Creates a range target from an already built range.
    #[must_use]
    pub fn range_ref(sheet: impl Into<String>, range: RangeRef) -> Self {
        Self::Range {
            sheet: sheet.into(),
            range,
        }
    }

    /// Creates a workbook-scoped defined-name target.
    #[must_use]
    pub fn defined_name(name: impl Into<String>) -> Self {
        Self::DefinedName {
            name: name.into(),
            sheet: None,
        }
    }

    /// Creates a defined-name target with a sheet context.
    #[must_use]
    pub fn defined_name_on(sheet: impl Into<String>, name: impl Into<String>) -> Self {
        Self::DefinedName {
            name: name.into(),
            sheet: Some(sheet.into()),
        }
    }

    /// Creates a table-region target.
    #[must_use]
    pub fn table_region(table: impl Into<String>, region: TableRegionKind) -> Self {
        Self::TableRegion {
            table: table.into(),
            region,
        }
    }

    /// Parses and creates a spill target anchored at `anchor_a1` on `sheet`.
    ///
    /// # Errors
    ///
    /// Returns [`AddressError`] for an invalid or out-of-bounds anchor.
    pub fn spill(sheet: impl Into<String>, anchor_a1: &str) -> Result<Self, AddressError> {
        Ok(Self::Spill {
            sheet: sheet.into(),
            anchor: CellAddr::parse_a1(anchor_a1)?,
        })
    }

    /// Creates a spill target from a validated anchor address.
    #[must_use]
    pub fn spill_addr(sheet: impl Into<String>, anchor: CellAddr) -> Self {
        Self::Spill {
            sheet: sheet.into(),
            anchor,
        }
    }

    /// Creates a workflow argument target.
    #[must_use]
    pub fn workflow_argument(workflow: impl Into<String>, parameter: impl Into<String>) -> Self {
        Self::WorkflowArgument {
            workflow: workflow.into(),
            parameter: parameter.into(),
            position: None,
        }
    }

    /// Creates a positional workflow argument target.
    #[must_use]
    pub fn workflow_argument_at(
        workflow: impl Into<String>,
        parameter: impl Into<String>,
        position: u32,
    ) -> Self {
        Self::WorkflowArgument {
            workflow: workflow.into(),
            parameter: parameter.into(),
            position: Some(position),
        }
    }

    /// Creates a VBA procedure argument target.
    #[must_use]
    pub fn procedure_argument(procedure: impl Into<String>, parameter: impl Into<String>) -> Self {
        Self::ProcedureArgument {
            procedure: procedure.into(),
            parameter: parameter.into(),
            position: None,
        }
    }

    /// Creates a declared prompt response target.
    #[must_use]
    pub fn prompt_field(name: impl Into<String>) -> Self {
        Self::PromptField {
            name: name.into(),
            title: None,
            message: None,
        }
    }

    /// Creates a declared structured form field target.
    #[must_use]
    pub fn form_field(form: impl Into<String>, field: impl Into<String>) -> Self {
        Self::FormField {
            form: form.into(),
            field: field.into(),
        }
    }

    /// Creates a declared message-button response target.
    #[must_use]
    pub fn message_response(name: impl Into<String>) -> Self {
        Self::MessageResponse {
            name: name.into(),
            title: None,
        }
    }

    /// Creates a host-provided input value target.
    #[must_use]
    pub fn host_input(name: impl Into<String>, capability: Option<&str>) -> Self {
        Self::HostInput {
            name: name.into(),
            capability: capability.map(ToOwned::to_owned),
        }
    }

    /// Creates a file/blob input target.
    #[must_use]
    pub fn file_input(name: impl Into<String>) -> Self {
        Self::FileInput {
            name: name.into(),
            media_types: Vec::new(),
            max_bytes: None,
        }
    }

    /// Creates a workflow return-value output target.
    #[must_use]
    pub fn workflow_return(workflow: impl Into<String>) -> Self {
        Self::WorkflowReturn {
            workflow: workflow.into(),
        }
    }

    /// Creates a VBA procedure return-value output target.
    #[must_use]
    pub fn procedure_return(procedure: impl Into<String>) -> Self {
        Self::ProcedureReturn {
            procedure: procedure.into(),
        }
    }

    /// Creates a message-event output target.
    #[must_use]
    pub fn message_event(name: impl Into<String>) -> Self {
        Self::MessageEvent { name: name.into() }
    }

    /// Returns whether this target resolves to workbook cells/ranges.
    #[must_use]
    pub const fn is_workbook_target(&self) -> bool {
        matches!(
            self,
            Self::Cell { .. }
                | Self::Range { .. }
                | Self::DefinedName { .. }
                | Self::TableRegion { .. }
                | Self::Spill { .. }
        )
    }

    /// Returns whether this is a dynamic-array spill target.
    #[must_use]
    pub const fn is_spill(&self) -> bool {
        matches!(self, Self::Spill { .. })
    }

    /// Returns whether this target kind is valid for an input binding.
    #[must_use]
    pub const fn is_input_allowed(&self) -> bool {
        !matches!(
            self,
            Self::Spill { .. }
                | Self::WorkflowReturn { .. }
                | Self::ProcedureReturn { .. }
                | Self::MessageEvent { .. }
        )
    }

    /// Returns whether this target kind is valid for an output binding.
    #[must_use]
    pub const fn is_output_allowed(&self) -> bool {
        matches!(
            self,
            Self::Cell { .. }
                | Self::Range { .. }
                | Self::DefinedName { .. }
                | Self::TableRegion { .. }
                | Self::Spill { .. }
                | Self::WorkflowReturn { .. }
                | Self::ProcedureReturn { .. }
                | Self::MessageEvent { .. }
        )
    }

    /// Returns the stable target kind tag used in diagnostics.
    #[must_use]
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::Cell { .. } => "cell",
            Self::Range { .. } => "range",
            Self::DefinedName { .. } => "defined_name",
            Self::TableRegion { .. } => "table_region",
            Self::Spill { .. } => "spill",
            Self::WorkflowArgument { .. } => "workflow_argument",
            Self::ProcedureArgument { .. } => "procedure_argument",
            Self::PromptField { .. } => "prompt_field",
            Self::FormField { .. } => "form_field",
            Self::MessageResponse { .. } => "message_response",
            Self::HostInput { .. } => "host_input",
            Self::FileInput { .. } => "file_input",
            Self::WorkflowReturn { .. } => "workflow_return",
            Self::ProcedureReturn { .. } => "procedure_return",
            Self::MessageEvent { .. } => "message_event",
        }
    }
}

impl fmt::Display for BindingTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cell { sheet, cell } => write!(formatter, "{sheet}!{cell}"),
            Self::Range { sheet, range } => write!(formatter, "{sheet}!{range}"),
            Self::DefinedName { name, sheet } => match sheet {
                Some(sheet) => write!(formatter, "name {sheet}!{name}"),
                None => write!(formatter, "name {name}"),
            },
            Self::TableRegion { table, region } => write!(formatter, "table {table}[{region}]"),
            Self::Spill { sheet, anchor } => write!(formatter, "spill {sheet}!{anchor}"),
            Self::WorkflowArgument {
                workflow,
                parameter,
                position,
            } => match position {
                Some(index) => write!(
                    formatter,
                    "workflow {workflow} argument #{index} {parameter}"
                ),
                None => write!(formatter, "workflow {workflow} argument {parameter}"),
            },
            Self::ProcedureArgument {
                procedure,
                parameter,
                position,
            } => match position {
                Some(index) => write!(
                    formatter,
                    "procedure {procedure} argument #{index} {parameter}"
                ),
                None => write!(formatter, "procedure {procedure} argument {parameter}"),
            },
            Self::PromptField { name, .. } => write!(formatter, "prompt field {name}"),
            Self::FormField { form, field } => write!(formatter, "form {form} field {field}"),
            Self::MessageResponse { name, .. } => write!(formatter, "message response {name}"),
            Self::HostInput { name, capability } => match capability {
                Some(capability) => write!(formatter, "host input {name} ({capability})"),
                None => write!(formatter, "host input {name}"),
            },
            Self::FileInput { name, .. } => write!(formatter, "file input {name}"),
            Self::WorkflowReturn { workflow } => write!(formatter, "workflow {workflow} return"),
            Self::ProcedureReturn { procedure } => {
                write!(formatter, "procedure {procedure} return")
            }
            Self::MessageEvent { name } => write!(formatter, "message event {name}"),
        }
    }
}

/// Error resolving a [`BindingTarget`] against a workbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetResolutionError {
    /// Sheet name does not exist in the workbook.
    UnknownSheet {
        /// Missing sheet name.
        sheet: String,
    },
    /// Sheet exists but is not a worksheet.
    NonWorksheetSheet {
        /// Sheet name.
        sheet: String,
        /// Sheet kind.
        kind: SheetKind,
    },
    /// Defined name was not found.
    UnknownDefinedName {
        /// Name text.
        name: String,
    },
    /// Defined name exists in multiple sheet scopes with no workbook-scoped
    /// match and no sheet context.
    AmbiguousDefinedName {
        /// Name text.
        name: String,
        /// Number of matching sheet-scoped names.
        count: usize,
    },
    /// Defined name did not refer to a simple sheet-qualified cell rectangle.
    InvalidDefinedNameTarget {
        /// Name text.
        name: String,
        /// Raw `refers_to` text.
        refers_to: String,
    },
    /// Table name was not found.
    UnknownTable {
        /// Missing table name.
        table: String,
    },
    /// Requested table region does not exist (for example totals row absent).
    InvalidTableRegion {
        /// Table name.
        table: String,
        /// Region selector.
        region: TableRegionKind,
        /// Reason.
        reason: String,
    },
    /// Target range is a whole-row/whole-column range or otherwise unbounded.
    UnboundedRange {
        /// Range text.
        range: String,
    },
    /// Address error while constructing the target.
    Address(AddressError),
    /// Target does not resolve to workbook cells (workflow/input/output kind).
    NonWorkbookTarget {
        /// Target kind tag.
        kind: &'static str,
    },
}

impl fmt::Display for TargetResolutionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSheet { sheet } => write!(formatter, "sheet {sheet:?} does not exist"),
            Self::NonWorksheetSheet { sheet, kind } => {
                write!(formatter, "sheet {sheet:?} is a {kind}, not a worksheet")
            }
            Self::UnknownDefinedName { name } => {
                write!(formatter, "defined name {name:?} does not exist")
            }
            Self::AmbiguousDefinedName { name, count } => write!(
                formatter,
                "defined name {name:?} is ambiguous across {count} sheet scopes"
            ),
            Self::InvalidDefinedNameTarget { name, refers_to } => write!(
                formatter,
                "defined name {name:?} refers to {refers_to:?}, which is not a cell rectangle"
            ),
            Self::UnknownTable { table } => write!(formatter, "table {table:?} does not exist"),
            Self::InvalidTableRegion {
                table,
                region,
                reason,
            } => write!(formatter, "table {table:?} region {region}: {reason}"),
            Self::UnboundedRange { range } => {
                write!(formatter, "range {range:?} is not a bounded cell rectangle")
            }
            Self::Address(error) => write!(formatter, "invalid address: {error}"),
            Self::NonWorkbookTarget { kind } => {
                write!(
                    formatter,
                    "target kind {kind} does not reference workbook cells"
                )
            }
        }
    }
}

impl std::error::Error for TargetResolutionError {}

/// A binding target resolved to concrete sheet id, range geometry, and
/// dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTarget {
    /// Owning sheet id.
    pub sheet_id: SheetId,
    /// Canonical sheet name.
    pub sheet_name: String,
    /// Resolved rectangular range (always `RangeRef::Cells`).
    pub range: RangeRef,
    /// Number of rows in the target rectangle.
    pub rows: u32,
    /// Number of columns in the target rectangle.
    pub cols: u32,
}

impl ResolvedTarget {
    /// Returns the number of cells covered by the target.
    #[must_use]
    pub fn cell_count(&self) -> u64 {
        u64::from(self.rows).saturating_mul(u64::from(self.cols))
    }

    /// Returns whether the target covers exactly one cell.
    #[must_use]
    pub fn is_single_cell(&self) -> bool {
        self.rows == 1 && self.cols == 1
    }

    /// Returns the top-left address.
    #[must_use]
    pub fn top_left(&self) -> CellAddr {
        self.range.top_left()
    }

    /// Returns the bottom-right address.
    #[must_use]
    pub fn bottom_right(&self) -> CellAddr {
        self.range.bottom_right()
    }

    /// Returns whether the target contains `addr`.
    #[must_use]
    pub fn contains(&self, addr: CellAddr) -> bool {
        self.range.contains(addr)
    }

    /// Returns whether two resolved targets overlap geometrically.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        if self.sheet_id != other.sheet_id {
            return false;
        }
        let a_top = self.top_left();
        let a_bottom = self.bottom_right();
        let b_top = other.top_left();
        let b_bottom = other.bottom_right();
        a_top.row() <= b_bottom.row()
            && b_top.row() <= a_bottom.row()
            && a_top.col() <= b_bottom.col()
            && b_top.col() <= a_bottom.col()
    }
}

fn resolve_defined_name_target(
    workbook: &Workbook,
    name: &str,
    sheet: Option<&str>,
) -> Result<ResolvedTarget, TargetResolutionError> {
    let folded = name.to_lowercase();
    let mut chosen = None;
    if let Some(sheet_name) = sheet {
        let sheet_obj = workbook.sheet_by_name(sheet_name).ok_or_else(|| {
            TargetResolutionError::UnknownSheet {
                sheet: sheet_name.to_owned(),
            }
        })?;
        if sheet_obj.kind() != SheetKind::Worksheet {
            return Err(TargetResolutionError::NonWorksheetSheet {
                sheet: sheet_obj.name().as_str().to_owned(),
                kind: sheet_obj.kind(),
            });
        }
        if let Some(found) =
            workbook.defined_name(&DefinedNameScope::Sheet(sheet_obj.id().clone()), name)
        {
            chosen = Some(found);
        }
    }
    if chosen.is_none() {
        if let Some(found) = workbook.defined_name(&DefinedNameScope::Workbook, name) {
            chosen = Some(found);
        } else if sheet.is_none() {
            let scoped: Vec<_> = workbook
                .defined_names()
                .iter()
                .filter(|defined| {
                    defined.scope().sheet_id().is_some() && defined.name().to_lowercase() == folded
                })
                .collect();
            match scoped.as_slice() {
                [] => {}
                [only] => chosen = Some(*only),
                many => {
                    return Err(TargetResolutionError::AmbiguousDefinedName {
                        name: name.to_owned(),
                        count: many.len(),
                    });
                }
            }
        }
    }
    let Some(defined) = chosen else {
        return Err(TargetResolutionError::UnknownDefinedName {
            name: name.to_owned(),
        });
    };
    let refers_to = defined.refers_to().trim();
    let body = refers_to.strip_prefix('=').unwrap_or(refers_to).trim();
    let invalid = || TargetResolutionError::InvalidDefinedNameTarget {
        name: defined.name().to_owned(),
        refers_to: defined.refers_to().to_owned(),
    };
    let (target_sheet_name, range) = if body.contains('!') {
        let qualified = QualifiedRangeRef::parse(body).map_err(|_| invalid())?;
        let qualifier = qualified.sheet();
        if qualifier.is_3d() {
            return Err(invalid());
        }
        let SheetQualifier::Single(sheet_name) = qualifier else {
            return Err(invalid());
        };
        (sheet_name.as_str().to_owned(), qualified.range())
    } else {
        let range = RangeRef::parse_a1(body).map_err(|_| invalid())?;
        let context_sheet = match defined.scope() {
            DefinedNameScope::Sheet(sheet_id) => workbook
                .sheet(sheet_id)
                .ok_or_else(|| TargetResolutionError::UnknownSheet {
                    sheet: sheet_id.as_str().to_owned(),
                })?
                .name()
                .as_str()
                .to_owned(),
            DefinedNameScope::Workbook => {
                if let Some(sheet_name) = sheet {
                    sheet_name.to_owned()
                } else if let Some(sheet_obj) = workbook.sheets().first() {
                    sheet_obj.name().as_str().to_owned()
                } else {
                    return Err(invalid());
                }
            }
        };
        (context_sheet, range)
    };
    if range.is_whole_columns() || range.is_whole_rows() {
        return Err(TargetResolutionError::UnboundedRange {
            range: range.to_string(),
        });
    }
    let sheet_obj =
        workbook
            .sheet_by_name(&target_sheet_name)
            .ok_or(TargetResolutionError::UnknownSheet {
                sheet: target_sheet_name,
            })?;
    if sheet_obj.kind() != SheetKind::Worksheet {
        return Err(TargetResolutionError::NonWorksheetSheet {
            sheet: sheet_obj.name().as_str().to_owned(),
            kind: sheet_obj.kind(),
        });
    }
    let range = RangeRef::from_addrs(range.top_left(), range.bottom_right())
        .map_err(TargetResolutionError::Address)?;
    Ok(ResolvedTarget {
        sheet_id: sheet_obj.id().clone(),
        sheet_name: sheet_obj.name().as_str().to_owned(),
        range,
        rows: range.row_count(),
        cols: range.col_count(),
    })
}

fn resolve_table_region(
    workbook: &Workbook,
    table_name: &str,
    region: TableRegionKind,
) -> Result<ResolvedTarget, TargetResolutionError> {
    let table =
        workbook
            .table_by_name(table_name)
            .ok_or_else(|| TargetResolutionError::UnknownTable {
                table: table_name.to_owned(),
            })?;
    let RangeRef::Cells { start, end } = table.reference() else {
        return Err(TargetResolutionError::InvalidTableRegion {
            table: table.name().to_owned(),
            region,
            reason: "table reference is not a cell rectangle".to_owned(),
        });
    };
    let top = start.addr().row();
    let bottom = end.addr().row();
    let left = start.addr().col();
    let right = end.addr().col();
    let (row_start, row_end) = match region {
        TableRegionKind::All => (top, bottom),
        TableRegionKind::Data => {
            let start_row = top.checked_add(table.header_row_count()).ok_or_else(|| {
                TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "row range overflow".to_owned(),
                }
            })?;
            let end_row = bottom
                .checked_sub(table.totals_row_count())
                .ok_or_else(|| TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "row range underflow".to_owned(),
                })?;
            if start_row > end_row {
                return Err(TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "table has no data rows".to_owned(),
                });
            }
            (start_row, end_row)
        }
        TableRegionKind::Headers => {
            if !table.has_header_row() {
                return Err(TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "table has no header row".to_owned(),
                });
            }
            (top, top)
        }
        TableRegionKind::Totals => {
            if !table.has_totals_row() {
                return Err(TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "table has no totals row".to_owned(),
                });
            }
            (bottom, bottom)
        }
    };
    let top_left = CellAddr::new(row_start, left).map_err(TargetResolutionError::Address)?;
    let bottom_right = CellAddr::new(row_end, right).map_err(TargetResolutionError::Address)?;
    let range =
        RangeRef::from_addrs(top_left, bottom_right).map_err(TargetResolutionError::Address)?;
    let sheet_obj =
        workbook
            .sheet(table.sheet())
            .ok_or_else(|| TargetResolutionError::UnknownSheet {
                sheet: table.sheet().as_str().to_owned(),
            })?;
    Ok(ResolvedTarget {
        sheet_id: sheet_obj.id().clone(),
        sheet_name: sheet_obj.name().as_str().to_owned(),
        range,
        rows: range.row_count(),
        cols: range.col_count(),
    })
}

/// Resolves a binding target against a workbook.
///
/// # Errors
///
/// Returns [`TargetResolutionError`] when the sheet/name/table is missing or
/// ambiguous, the target is not a worksheet cell rectangle, or the range is
/// unbounded.
pub fn resolve_target(
    workbook: &Workbook,
    target: &BindingTarget,
) -> Result<ResolvedTarget, TargetResolutionError> {
    match target {
        BindingTarget::Cell { sheet, cell } => {
            let sheet_obj = workbook.sheet_by_name(sheet).ok_or_else(|| {
                TargetResolutionError::UnknownSheet {
                    sheet: sheet.clone(),
                }
            })?;
            if sheet_obj.kind() != SheetKind::Worksheet {
                return Err(TargetResolutionError::NonWorksheetSheet {
                    sheet: sheet_obj.name().as_str().to_owned(),
                    kind: sheet_obj.kind(),
                });
            }
            Ok(ResolvedTarget {
                sheet_id: sheet_obj.id().clone(),
                sheet_name: sheet_obj.name().as_str().to_owned(),
                range: RangeRef::single(teburu_core::address::CellRef::new(*cell)),
                rows: 1,
                cols: 1,
            })
        }
        BindingTarget::Range { sheet, range } => {
            if range.is_whole_columns() || range.is_whole_rows() {
                return Err(TargetResolutionError::UnboundedRange {
                    range: range.to_string(),
                });
            }
            let sheet_obj = workbook.sheet_by_name(sheet).ok_or_else(|| {
                TargetResolutionError::UnknownSheet {
                    sheet: sheet.clone(),
                }
            })?;
            if sheet_obj.kind() != SheetKind::Worksheet {
                return Err(TargetResolutionError::NonWorksheetSheet {
                    sheet: sheet_obj.name().as_str().to_owned(),
                    kind: sheet_obj.kind(),
                });
            }
            let normalized = RangeRef::from_addrs(range.top_left(), range.bottom_right())
                .map_err(TargetResolutionError::Address)?;
            Ok(ResolvedTarget {
                sheet_id: sheet_obj.id().clone(),
                sheet_name: sheet_obj.name().as_str().to_owned(),
                range: normalized,
                rows: normalized.row_count(),
                cols: normalized.col_count(),
            })
        }
        BindingTarget::DefinedName { name, sheet } => {
            resolve_defined_name_target(workbook, name, sheet.as_deref())
        }
        BindingTarget::TableRegion { table, region } => {
            resolve_table_region(workbook, table, *region)
        }
        BindingTarget::Spill { sheet, anchor } => {
            let sheet_obj = workbook.sheet_by_name(sheet).ok_or_else(|| {
                TargetResolutionError::UnknownSheet {
                    sheet: sheet.clone(),
                }
            })?;
            if sheet_obj.kind() != SheetKind::Worksheet {
                return Err(TargetResolutionError::NonWorksheetSheet {
                    sheet: sheet_obj.name().as_str().to_owned(),
                    kind: sheet_obj.kind(),
                });
            }
            Ok(ResolvedTarget {
                sheet_id: sheet_obj.id().clone(),
                sheet_name: sheet_obj.name().as_str().to_owned(),
                range: RangeRef::single(teburu_core::address::CellRef::new(*anchor)),
                rows: 1,
                cols: 1,
            })
        }
        other => Err(TargetResolutionError::NonWorkbookTarget {
            kind: other.kind_str(),
        }),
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

/// Validates a single binding name (empty/length/reserved-prefix/character rules).
///
/// # Errors
///
/// Returns a static explanation when `name` violates the manifest naming rules:
/// names must be non-empty, at most 255 characters, start with an ASCII letter
/// or underscore, contain only ASCII letters, digits, `_`, `-`, and `.`, and
/// must not start with the reserved `teburu.` prefix (case-insensitive).
pub fn validate_binding_name(name: &str) -> Result<(), &'static str> {
    binding_name_error(name).map_or(Ok(()), Err)
}

fn validate_type_shape(
    value_type: &BindingType,
    shape: BindingShape,
    resolved: &ResolvedTarget,
) -> Result<(), String> {
    validate_type_shape_for_target(value_type, shape, resolved, false)
}

fn validate_type_shape_for_target(
    value_type: &BindingType,
    shape: BindingShape,
    resolved: &ResolvedTarget,
    allow_matrix_on_single_cell: bool,
) -> Result<(), String> {
    if let BindingType::Matrix(inner) = value_type
        && matches!(inner.as_ref(), BindingType::Matrix(_))
    {
        return Err("nested matrix binding types are not supported".to_owned());
    }
    if value_type.is_matrix() && shape.is_scalar() {
        return Err(format!(
            "type {} requires a matrix shape, found scalar",
            value_type.describe()
        ));
    }
    if let BindingShape::Matrix { rows, cols } = shape
        && (rows == Some(0) || cols == Some(0))
    {
        return Err("matrix dimensions must be greater than zero".to_owned());
    }
    let target_cells = resolved.cell_count();
    if resolved.is_single_cell() {
        if let BindingShape::Matrix {
            rows: Some(rows),
            cols: Some(cols),
        } = shape
            && !allow_matrix_on_single_cell
            && (rows != 1 || cols != 1)
        {
            return Err(format!(
                "target is a single cell but shape requires {rows}x{cols}"
            ));
        }
    } else {
        match shape {
            BindingShape::Scalar => {
                return Err(format!(
                    "scalar binding targets a {}x{} range",
                    resolved.rows, resolved.cols
                ));
            }
            BindingShape::Matrix { rows, cols } => {
                if let Some(rows) = rows
                    && rows != resolved.rows
                {
                    return Err(format!(
                        "shape requires {rows} rows but target has {} rows",
                        resolved.rows
                    ));
                }
                if let Some(cols) = cols
                    && cols != resolved.cols
                {
                    return Err(format!(
                        "shape requires {cols} columns but target has {} columns",
                        resolved.cols
                    ));
                }
            }
        }
    }
    if target_cells == 0 {
        return Err("target range has no cells".to_owned());
    }
    Ok(())
}

fn diagnostic_for_target_error(
    binding_name: &str,
    is_input: bool,
    target: &BindingTarget,
    error: &TargetResolutionError,
) -> Diagnostic {
    let location = if is_input {
        DiagnosticLocation::input(binding_name)
    } else {
        DiagnosticLocation::input(format!("output:{binding_name}"))
    };
    let role = if is_input { "input" } else { "output" };
    let (code, severity) = match error {
        TargetResolutionError::AmbiguousDefinedName { .. } => {
            (codes::BIND_AMBIGUOUS, Severity::Error)
        }
        TargetResolutionError::UnboundedRange { .. } => {
            (codes::BIND_INVALID_SHAPE, Severity::Error)
        }
        _ => (codes::BIND_UNRESOLVED_TARGET, Severity::Error),
    };
    Diagnostic::new(
        code,
        severity,
        DiagnosticCategory::Binding,
        format!("{role} binding {binding_name:?} target {target}: {error}"),
        location,
    )
    .with_note(format!("binding target: {target}"))
}

fn non_empty_target_field(value: &str) -> bool {
    !value.trim().is_empty() && value.chars().count() <= 512 && !value.chars().any(char::is_control)
}

fn target_field_diagnostics(
    target: &BindingTarget,
    location: &DiagnosticLocation,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut push = |field: &str, reason: &str| {
        diagnostics.push(
            Diagnostic::error(
                codes::BIND_TARGET_FIELD,
                DiagnosticCategory::Binding,
                format!("binding target field {field:?} is invalid: {reason}"),
                location.clone(),
            )
            .with_note(format!("target kind: {}", target.kind_str()))
            .with_note(reason),
        );
    };
    match target {
        BindingTarget::Cell { sheet, .. }
        | BindingTarget::Range { sheet, .. }
        | BindingTarget::Spill { sheet, .. } => {
            if sheet.trim().is_empty() {
                push("sheet", "sheet name cannot be empty");
            }
        }
        BindingTarget::DefinedName { name, .. } => {
            if name.trim().is_empty() {
                push("name", "defined name cannot be empty");
            }
        }
        BindingTarget::TableRegion { table, .. } => {
            if table.trim().is_empty() {
                push("table", "table name cannot be empty");
            }
        }
        BindingTarget::WorkflowArgument {
            workflow,
            parameter,
            position,
        } => {
            if !non_empty_target_field(workflow) {
                push("workflow", "workflow name must be non-empty and bounded");
            }
            if !non_empty_target_field(parameter) {
                push("parameter", "argument name must be non-empty and bounded");
            }
            if *position == Some(u32::MAX) {
                push("position", "argument position is out of range");
            }
        }
        BindingTarget::ProcedureArgument {
            procedure,
            parameter,
            position,
        } => {
            if !non_empty_target_field(procedure) {
                push("procedure", "procedure name must be non-empty and bounded");
            }
            if !non_empty_target_field(parameter) {
                push("parameter", "argument name must be non-empty and bounded");
            }
            if *position == Some(u32::MAX) {
                push("position", "argument position is out of range");
            }
        }
        BindingTarget::PromptField { name, .. }
        | BindingTarget::MessageResponse { name, .. }
        | BindingTarget::HostInput { name, .. }
        | BindingTarget::FileInput { name, .. }
        | BindingTarget::MessageEvent { name } => {
            if !non_empty_target_field(name) {
                push("name", "name must be non-empty and bounded");
            }
            if let BindingTarget::HostInput {
                capability: Some(capability),
                ..
            } = target
                && !non_empty_target_field(capability)
            {
                push(
                    "capability",
                    "capability name must be non-empty and bounded",
                );
            }
            if let BindingTarget::FileInput {
                media_types,
                max_bytes,
                ..
            } = target
            {
                if media_types.iter().any(|media| media.trim().is_empty()) {
                    push("media_types", "media types cannot contain empty entries");
                }
                if *max_bytes == Some(0) {
                    push("max_bytes", "max_bytes must be greater than zero");
                }
            }
        }
        BindingTarget::FormField { form, field } => {
            if !non_empty_target_field(form) {
                push("form", "form name must be non-empty and bounded");
            }
            if !non_empty_target_field(field) {
                push("field", "field name must be non-empty and bounded");
            }
        }
        BindingTarget::WorkflowReturn { workflow } => {
            if !non_empty_target_field(workflow) {
                push("workflow", "workflow name must be non-empty and bounded");
            }
        }
        BindingTarget::ProcedureReturn { procedure } => {
            if !non_empty_target_field(procedure) {
                push("procedure", "procedure name must be non-empty and bounded");
            }
        }
    }
    diagnostics
}

fn validate_target_role(name: &str, is_input: bool, target: &BindingTarget) -> Vec<Diagnostic> {
    let location = if is_input {
        DiagnosticLocation::input(name)
    } else {
        DiagnosticLocation::input(format!("output:{name}"))
    };
    let role = if is_input { "input" } else { "output" };
    let mut diagnostics = target_field_diagnostics(target, &location);
    let allowed = if is_input {
        target.is_input_allowed()
    } else {
        target.is_output_allowed()
    };
    if !allowed {
        diagnostics.push(
            Diagnostic::error(
                codes::BIND_TARGET_ROLE,
                DiagnosticCategory::Binding,
                format!(
                    "{role} binding {name:?} cannot use target kind {} ({target})",
                    target.kind_str()
                ),
                location,
            )
            .with_note(if is_input {
                "spill/return/message-event targets are output-only"
            } else {
                "workflow/prompt/form/host/file input targets are input-only"
            }),
        );
    }
    diagnostics
}

fn validate_non_workbook_default(
    binding: &InputBinding,
    system: DateSystem,
) -> Result<(), ConversionError> {
    let Some(default) = &binding.default else {
        return Ok(());
    };
    match &binding.target {
        BindingTarget::FileInput {
            media_types,
            max_bytes,
            ..
        } => match default {
            InputValue::Blob(blob) => {
                let size = u64::try_from(blob.data.len()).unwrap_or(u64::MAX);
                if let Some(limit) = max_bytes
                    && size > *limit
                {
                    return Err(ConversionError::BlobTooLarge {
                        size,
                        limit: *limit,
                    });
                }
                if !media_types.is_empty() {
                    let accepted = blob.media_type.as_ref().is_some_and(|media| {
                        media_types
                            .iter()
                            .any(|allowed| allowed.eq_ignore_ascii_case(media))
                    });
                    if !accepted {
                        return Err(ConversionError::constraint(
                            "media_type",
                            format!(
                                "blob media type {:?} is not one of {media_types:?}",
                                blob.media_type
                            ),
                        ));
                    }
                }
                Ok(())
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "blob".to_owned(),
                actual: other.kind_name(),
            }),
        },
        BindingTarget::FormField { .. } | BindingTarget::PromptField { .. } => {
            crate::value::validate_input_value(
                default,
                &binding.value_type,
                &binding.shape,
                &binding.constraints,
                system,
            )
        }
        _ => crate::value::validate_input_value(
            default,
            &binding.value_type,
            &binding.shape,
            &binding.constraints,
            system,
        ),
    }
}

/// Validates the workbook-independent structure of a binding manifest.
///
/// This checks the manifest version, binding naming rules (including the
/// reserved `teburu.` prefix), case-insensitive uniqueness across inputs and
/// outputs, constraint definitions, binding type/shape consistency, and input
/// default value kind/shape/constraints (using the 1900 date system; workbook
/// date-system-specific default validation happens in
/// [`validate_manifest_with_limits`]).
///
/// Target resolution against a specific workbook (sheet/name/table existence,
/// range geometry, formula protection, overlaps, and unused/blank warnings) is
/// performed only by [`validate_manifest_with_limits`].
#[must_use]
pub fn validate_manifest_structure(manifest: &BindingManifest) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    if manifest.version != BINDING_MANIFEST_VERSION {
        diagnostics.push(Diagnostic::error(
            codes::BIND_VERSION,
            DiagnosticCategory::Binding,
            format!(
                "unsupported binding manifest version {} (expected {})",
                manifest.version, BINDING_MANIFEST_VERSION
            ),
            DiagnosticLocation::input("manifest"),
        ));
    }

    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    for (is_input, name) in manifest
        .inputs
        .iter()
        .map(|input| (true, input.name.as_str()))
        .chain(
            manifest
                .outputs
                .iter()
                .map(|output| (false, output.name.as_str())),
        )
    {
        let role = if is_input { "input" } else { "output" };
        let location = if is_input {
            DiagnosticLocation::input(name)
        } else {
            DiagnosticLocation::input(format!("output:{name}"))
        };
        if let Some(reason) = binding_name_error(name) {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_INVALID_NAME,
                    DiagnosticCategory::Binding,
                    format!("{role} binding name {name:?} is invalid: {reason}"),
                    location.clone(),
                )
                .with_note(reason),
            );
        }
        if !seen_names.insert(name.to_lowercase()) {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_DUPLICATE_NAME,
                    DiagnosticCategory::Binding,
                    format!("binding name {name:?} is duplicated (names are case-insensitive)"),
                    location,
                )
                .with_note("binding names must be unique across all inputs and outputs"),
            );
        }
    }

    let validate_definition = |is_input: bool,
                               name: &str,
                               value_type: &BindingType,
                               shape: BindingShape,
                               constraints: &BindingConstraints|
     -> Vec<Diagnostic> {
        let mut found = Vec::new();
        let role = if is_input { "input" } else { "output" };
        let location = if is_input {
            DiagnosticLocation::input(name)
        } else {
            DiagnosticLocation::input(format!("output:{name}"))
        };
        if let Err(error) = constraints.validate() {
            found.push(
                Diagnostic::error(
                    codes::BIND_INVALID_CONSTRAINTS,
                    DiagnosticCategory::Binding,
                    format!("{role} binding {name:?} has invalid constraints: {error}"),
                    location.clone(),
                )
                .with_note(error.to_string()),
            );
        }
        if let BindingType::Matrix(inner) = value_type
            && matches!(inner.as_ref(), BindingType::Matrix(_))
        {
            found.push(
                Diagnostic::error(
                    codes::BIND_INVALID_SHAPE,
                    DiagnosticCategory::Binding,
                    format!(
                        "{role} binding {name:?}: nested matrix binding types are not supported"
                    ),
                    location.clone(),
                )
                .with_note("nested matrix binding types are not supported"),
            );
        }
        if value_type.is_matrix() && shape.is_scalar() {
            found.push(
                Diagnostic::error(
                    codes::BIND_INVALID_SHAPE,
                    DiagnosticCategory::Binding,
                    format!(
                        "{role} binding {name:?}: type {} requires a matrix shape, found scalar",
                        value_type.describe()
                    ),
                    location.clone(),
                )
                .with_note("matrix binding types require a matrix shape"),
            );
        }
        if let BindingShape::Matrix { rows, cols } = shape
            && (rows == Some(0) || cols == Some(0))
        {
            found.push(
                Diagnostic::error(
                    codes::BIND_INVALID_SHAPE,
                    DiagnosticCategory::Binding,
                    format!("{role} binding {name:?}: matrix dimensions must be greater than zero"),
                    location,
                )
                .with_note("matrix dimensions must be greater than zero"),
            );
        }
        found
    };

    for input in &manifest.inputs {
        diagnostics.extend(validate_definition(
            true,
            &input.name,
            &input.value_type,
            input.shape,
            &input.constraints,
        ));
        diagnostics.extend(validate_target_role(&input.name, true, &input.target));
        if input.target.is_workbook_target() && !input.target.is_input_allowed() {
            // role diagnostic already emitted
        }
        if let Some(default) = &input.default {
            let blob_target = matches!(input.target, BindingTarget::FileInput { .. });
            if !blob_target && input.shape.is_scalar() && !default.is_scalar() {
                diagnostics.push(Diagnostic::error(
                    codes::BIND_INVALID_DEFAULT,
                    DiagnosticCategory::Binding,
                    format!(
                        "input binding {:?} default has shape {} but binding expects scalar",
                        input.name,
                        default.kind_name()
                    ),
                    DiagnosticLocation::input(input.name.clone()),
                ));
            } else if let Err(error) = validate_non_workbook_default(input, DateSystem::Date1900)
                .or_else(|_| {
                    crate::value::validate_input_value(
                        default,
                        &input.value_type,
                        &input.shape,
                        &input.constraints,
                        DateSystem::Date1900,
                    )
                })
            {
                diagnostics.push(
                    Diagnostic::error(
                        codes::BIND_INVALID_DEFAULT,
                        DiagnosticCategory::Binding,
                        format!(
                            "input binding {:?} has invalid default value: {error}",
                            input.name
                        ),
                        DiagnosticLocation::input(input.name.clone()),
                    )
                    .with_note(error.to_string()),
                );
            }
        }
    }
    for output in &manifest.outputs {
        diagnostics.extend(validate_definition(
            false,
            &output.name,
            &output.value_type,
            output.shape,
            &output.constraints,
        ));
        diagnostics.extend(validate_target_role(&output.name, false, &output.target));
    }
    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}

/// Validates a manifest against `workbook` with explicit runtime limits.
///
/// Returns deterministically sorted and deduplicated diagnostics. Errors block
/// runtime construction; warnings are informational (overlaps, blank output
/// targets, unused inputs).
#[must_use]
pub fn validate_manifest_with_limits(
    manifest: &BindingManifest,
    workbook: &Workbook,
    limits: &Limits,
) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    if manifest.version != BINDING_MANIFEST_VERSION {
        diagnostics.push(Diagnostic::error(
            codes::BIND_VERSION,
            DiagnosticCategory::Binding,
            format!(
                "unsupported binding manifest version {} (expected {})",
                manifest.version, BINDING_MANIFEST_VERSION
            ),
            DiagnosticLocation::input("manifest"),
        ));
    }

    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    let system = workbook.calc_settings().date_system();

    // Validate names/uniqueness across both lists first for deterministic
    // duplicate diagnostics.
    for (is_input, name) in manifest
        .inputs
        .iter()
        .map(|input| (true, input.name.as_str()))
        .chain(
            manifest
                .outputs
                .iter()
                .map(|output| (false, output.name.as_str())),
        )
    {
        let role = if is_input { "input" } else { "output" };
        let location = if is_input {
            DiagnosticLocation::input(name)
        } else {
            DiagnosticLocation::input(format!("output:{name}"))
        };
        if let Some(reason) = binding_name_error(name) {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_INVALID_NAME,
                    DiagnosticCategory::Binding,
                    format!("{role} binding name {name:?} is invalid: {reason}"),
                    location.clone(),
                )
                .with_note(reason),
            );
        }
        if !seen_names.insert(name.to_lowercase()) {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_DUPLICATE_NAME,
                    DiagnosticCategory::Binding,
                    format!("binding name {name:?} is duplicated (names are case-insensitive)"),
                    location,
                )
                .with_note("binding names must be unique across all inputs and outputs"),
            );
        }
    }

    let mut resolved_inputs: Vec<Option<ResolvedTarget>> =
        Vec::with_capacity(manifest.inputs.len());
    for input in &manifest.inputs {
        let location = DiagnosticLocation::input(input.name.clone());
        if let Err(error) = input.constraints.validate() {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_INVALID_CONSTRAINTS,
                    DiagnosticCategory::Binding,
                    format!(
                        "input binding {:?} has invalid constraints: {error}",
                        input.name
                    ),
                    location.clone(),
                )
                .with_note(error.to_string()),
            );
        }
        diagnostics.extend(validate_target_role(&input.name, true, &input.target));
        if !input.target.is_workbook_target() {
            diagnostics.extend(validate_target_role(&input.name, true, &input.target));
            if let Some(default) = &input.default {
                let blob_target = matches!(input.target, BindingTarget::FileInput { .. });
                if !blob_target && input.shape.is_scalar() && !default.is_scalar() {
                    diagnostics.push(Diagnostic::error(
                        codes::BIND_INVALID_DEFAULT,
                        DiagnosticCategory::Binding,
                        format!(
                            "input binding {:?} default has shape {} but binding expects scalar",
                            input.name,
                            default.kind_name()
                        ),
                        location.clone(),
                    ));
                } else if let Err(error) = validate_non_workbook_default(input, system) {
                    diagnostics.push(
                        Diagnostic::error(
                            codes::BIND_INVALID_DEFAULT,
                            DiagnosticCategory::Binding,
                            format!(
                                "input binding {:?} has invalid default value: {error}",
                                input.name
                            ),
                            location.clone(),
                        )
                        .with_note(error.to_string()),
                    );
                }
            }
            resolved_inputs.push(None);
            continue;
        }
        match resolve_target(workbook, &input.target) {
            Ok(resolved) => {
                let resolved_location = binding_location_for_input(&input.name, Some(&resolved));
                if let Err(reason) = validate_type_shape(&input.value_type, input.shape, &resolved)
                {
                    diagnostics.push(
                        Diagnostic::error(
                            codes::BIND_INVALID_SHAPE,
                            DiagnosticCategory::Binding,
                            format!("input binding {:?}: {reason}", input.name),
                            resolved_location.clone(),
                        )
                        .with_note(format!("target {input}", input = input.target)),
                    );
                }
                if resolved.cell_count() > limits.max_array_cells {
                    diagnostics.push(
                        Diagnostic::error(
                            codes::BIND_INVALID_SHAPE,
                            DiagnosticCategory::Binding,
                            format!(
                                "input binding {:?} targets {} cells, exceeding max_array_cells {}",
                                input.name,
                                resolved.cell_count(),
                                limits.max_array_cells
                            ),
                            resolved_location.clone(),
                        )
                        .with_note("bind a smaller rectangular range or increase the limit"),
                    );
                }
                if !input.overwrite.allows_formula_overwrite() {
                    let mut reported = 0usize;
                    let mut total = 0usize;
                    if let Some(sheet) = workbook.sheet(&resolved.sheet_id) {
                        for (addr, cell) in sheet.data().iter_range(resolved.range) {
                            if cell.formula().is_some() {
                                total += 1;
                                if reported < 8 {
                                    diagnostics.push(
                                        Diagnostic::error(
                                            codes::BIND_FORMULA_PROTECTED,
                                            DiagnosticCategory::Binding,
                                            format!(
                                                "input binding {:?} targets formula cell {}!{}; set overwrite policy to allow formula overwrite explicitly",
                                                input.name, resolved.sheet_name, addr
                                            ),
                                            DiagnosticLocation::sheet_cell(
                                                resolved.sheet_name.clone(),
                                                addr,
                                            ),
                                        )
                                        .with_note(
                                            "use OverwritePolicy::AllowFormulaOverwrite for intentional what-if overlays",
                                        ),
                                    );
                                    reported += 1;
                                }
                            }
                        }
                    }
                    if total > reported {
                        diagnostics.push(
                            Diagnostic::error(
                                codes::BIND_FORMULA_PROTECTED,
                                DiagnosticCategory::Binding,
                                format!(
                                    "input binding {:?} targets {} more formula cell(s)",
                                    input.name,
                                    total - reported
                                ),
                                location.clone(),
                            )
                            .with_note("diagnostics for protected formula cells are capped at 8 per binding"),
                        );
                    }
                }
                if let Some(default) = &input.default {
                    if !input.target.is_spill()
                        && !matches!(input.target, BindingTarget::FileInput { .. })
                        && input.shape.is_scalar()
                        && !default.is_scalar()
                    {
                        diagnostics.push(
                            Diagnostic::error(
                                codes::BIND_INVALID_DEFAULT,
                                DiagnosticCategory::Binding,
                                format!(
                                    "input binding {:?} default has shape {} but binding expects scalar",
                                    input.name,
                                    default.kind_name()
                                ),
                                location.clone(),
                            ),
                        );
                    } else if let Err(error) = convert_input_to_cells(
                        default,
                        &input.value_type,
                        &input.shape,
                        &input.constraints,
                        resolved.rows,
                        resolved.cols,
                        system,
                        limits.max_array_cells,
                    ) {
                        diagnostics.push(
                            Diagnostic::error(
                                codes::BIND_INVALID_DEFAULT,
                                DiagnosticCategory::Binding,
                                format!(
                                    "input binding {:?} has invalid default value: {error}",
                                    input.name
                                ),
                                resolved_location.clone(),
                            )
                            .with_note(error.to_string()),
                        );
                    }
                }
                resolved_inputs.push(Some(resolved));
            }
            Err(error) => {
                diagnostics.push(diagnostic_for_target_error(
                    &input.name,
                    true,
                    &input.target,
                    &error,
                ));
                resolved_inputs.push(None);
            }
        }
    }

    let mut resolved_outputs: Vec<Option<ResolvedTarget>> =
        Vec::with_capacity(manifest.outputs.len());
    for output in &manifest.outputs {
        let location = binding_location_for_output(&output.name, None);
        if let Err(error) = output.constraints.validate() {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_INVALID_CONSTRAINTS,
                    DiagnosticCategory::Binding,
                    format!(
                        "output binding {:?} has invalid constraints: {error}",
                        output.name
                    ),
                    location.clone(),
                )
                .with_note(error.to_string()),
            );
        }
        diagnostics.extend(validate_target_role(&output.name, false, &output.target));
        if !output.target.is_workbook_target() {
            resolved_outputs.push(None);
            continue;
        }
        match resolve_target(workbook, &output.target) {
            Ok(resolved) => {
                let resolved_location = binding_location_for_output(&output.name, Some(&resolved));
                if let Err(reason) = validate_type_shape_for_target(
                    &output.value_type,
                    output.shape,
                    &resolved,
                    output.target.is_spill(),
                ) {
                    diagnostics.push(
                        Diagnostic::error(
                            codes::BIND_INVALID_SHAPE,
                            DiagnosticCategory::Binding,
                            format!("output binding {:?}: {reason}", output.name),
                            resolved_location.clone(),
                        )
                        .with_note(format!("target {target}", target = output.target)),
                    );
                }
                if resolved.cell_count() > limits.max_array_cells {
                    diagnostics.push(Diagnostic::error(
                        codes::BIND_INVALID_SHAPE,
                        DiagnosticCategory::Binding,
                        format!(
                            "output binding {:?} targets {} cells, exceeding max_array_cells {}",
                            output.name,
                            resolved.cell_count(),
                            limits.max_array_cells
                        ),
                        resolved_location.clone(),
                    ));
                }
                // Output sanity: warn when every target cell is blank in the
                // base workbook.
                let stored = workbook
                    .sheet(&resolved.sheet_id)
                    .map(|sheet| sheet.data().iter_range(resolved.range).count())
                    .unwrap_or(0);
                if stored == 0 {
                    diagnostics.push(
                        Diagnostic::new(
                            codes::BIND_OUTPUT_SANITY,
                            Severity::Warning,
                            DiagnosticCategory::Binding,
                            format!(
                                "output binding {:?} targets blank cells on {}; value will be empty until inputs/formulas populate them",
                                output.name, resolved.sheet_name
                            ),
                            resolved_location,
                        )
                        .with_note("output targets should normally point at formula or populated cells"),
                    );
                }
                resolved_outputs.push(Some(resolved));
            }
            Err(error) => {
                diagnostics.push(diagnostic_for_target_error(
                    &output.name,
                    false,
                    &output.target,
                    &error,
                ));
                resolved_outputs.push(None);
            }
        }
    }

    // Overlap warnings across all boundaries (independent of input/output
    // role, deterministic manifest order).
    struct Entry<'a> {
        role: &'static str,
        name: &'a str,
        resolved: &'a ResolvedTarget,
        is_input: bool,
    }
    let mut entries: Vec<Entry<'_>> = Vec::new();
    for (index, input) in manifest.inputs.iter().enumerate() {
        if let Some(Some(resolved)) = resolved_inputs.get(index) {
            entries.push(Entry {
                role: "input",
                name: &input.name,
                resolved,
                is_input: true,
            });
        }
    }
    for (index, output) in manifest.outputs.iter().enumerate() {
        if let Some(Some(resolved)) = resolved_outputs.get(index) {
            entries.push(Entry {
                role: "output",
                name: &output.name,
                resolved,
                is_input: false,
            });
        }
    }
    for left_index in 0..entries.len() {
        for right_index in (left_index + 1)..entries.len() {
            let left = &entries[left_index];
            let right = &entries[right_index];
            if left.resolved.overlaps(right.resolved) {
                let location = if left.is_input {
                    DiagnosticLocation::input(left.name)
                } else {
                    DiagnosticLocation::input(format!("output:{}", left.name))
                };
                diagnostics.push(
                    Diagnostic::new(
                        codes::BIND_OVERLAP,
                        Severity::Warning,
                        DiagnosticCategory::Binding,
                        format!(
                            "{} binding {:?} overlaps {} binding {:?} on {}",
                            left.role, left.name, right.role, right.name, left.resolved.sheet_name
                        ),
                        location,
                    )
                    .with_related(DiagnosticLocation::sheet_range(
                        left.resolved.sheet_name.clone(),
                        left.resolved.range,
                    ))
                    .with_related(DiagnosticLocation::sheet_range(
                        right.resolved.sheet_name.clone(),
                        right.resolved.range,
                    )),
                );
            }
        }
    }

    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}

/// Validates a binding manifest against a workbook using default limits.
///
/// # Examples
///
/// ```
/// use teburu_core::{
///     Sheet, SheetId, SheetKind, SheetName, Workbook, WorkbookId,
/// };
/// use teburu_runtime::{
///     BindingManifest, BindingTarget, BindingType, InputBinding, validate_manifest,
/// };
///
/// let workbook_id = WorkbookId::derive(&[b"manifest-example"]);
/// let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
/// let mut workbook = Workbook::new(workbook_id);
/// workbook
///     .add_sheet(Sheet::new(
///         sheet_id,
///         SheetName::new("Sheet1").expect("sheet name"),
///         SheetKind::Worksheet,
///     ))
///     .expect("sheet");
/// let manifest = BindingManifest::new().with_input(InputBinding::new(
///     "quantity",
///     BindingTarget::cell("Sheet1", "A1").expect("target"),
///     BindingType::Number,
/// ));
/// assert!(validate_manifest(&manifest, &workbook).is_empty());
/// ```
#[must_use]
pub fn validate_manifest(manifest: &BindingManifest, workbook: &Workbook) -> Vec<Diagnostic> {
    validate_manifest_with_limits(manifest, workbook, &Limits::default())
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
