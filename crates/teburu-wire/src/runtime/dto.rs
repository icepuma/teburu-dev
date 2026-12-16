//! Versioned wire DTOs for runtime manifests, input/capability protocols,
//! session snapshots, and validation/error-analysis reports.
//!
//! These types are separate from the domain types in `teburu-runtime` and
//! `teburu-core`. Every structural DTO denies unknown fields and rejects
//! unknown enum variants so decoding fails closed on newer or malformed data.
//! Conversions in `convert.rs` are explicit and validated.

mod capabilities;
mod input;
mod session;
mod validation;

pub use capabilities::{
    CapabilityKindDto, CapabilityPolicyDto, CapabilityRequestDto, CapabilityResultDto,
    ClipboardOperationDto, HttpMethodDto, HttpRequestSpecDto, HttpResponseDto, VfsOperationDto,
    VfsResultDto,
};
pub use input::{
    FormFieldSpecDto, FormSpecDto, InputKindDto, InputRequestDto, InputResponseDto, InputSpecDto,
    MessageButtonDto, MessageEventDto, MessageIconDto, SeverityDto,
};
pub use session::{
    CellInputDto, DirectCellInputDto, InputValuesDocumentDto, SessionExportDto, SessionSnapshotDto,
    SessionStateDto, SessionSummaryDto,
};
pub use validation::{
    CellLocationDto, DiagnosticsDocumentDto, ErrorAnalysisDto, ErrorCellDto, ErrorExplanationDto,
    ErrorKindDto, ErrorRootCauseDto, ErrorTargetDto, OutputErrorStateDto, ValidationModeDto,
    ValidationPolicyDto, ValidationReportDto, ValidationSummaryDto,
};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::bundle::dto::{DiagnosticDto, DiagnosticLocationDto};

// ---------------------------------------------------------------------------
// Binding manifest
// ---------------------------------------------------------------------------

/// Wire form of [`teburu_runtime::BindingType`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BindingTypeDto {
    /// Finite number.
    Number,
    /// Integral number.
    Integer,
    /// Boolean.
    Bool,
    /// UTF-8 text.
    Text,
    /// Civil date/date-time value.
    Date,
    /// Any scalar value.
    Any,
    /// Matrix of an inner scalar element type.
    Matrix {
        /// Element type (must be scalar).
        element: Box<Self>,
    },
}

/// Wire form of [`teburu_runtime::BindingShape`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BindingShapeDto {
    /// Single scalar value.
    Scalar,
    /// Rectangular matrix, optionally fixed in one or both dimensions.
    Matrix {
        /// Required row count, if fixed.
        rows: Option<u32>,
        /// Required column count, if fixed.
        cols: Option<u32>,
    },
}

/// Wire form of [`teburu_runtime::BindingConstraints`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingConstraintsDto {
    /// Minimum numeric/date-serial value.
    pub min: Option<f64>,
    /// Maximum numeric/date-serial value.
    pub max: Option<f64>,
    /// Minimum text length in Unicode scalar values.
    pub min_length: Option<u64>,
    /// Maximum text length in Unicode scalar values.
    pub max_length: Option<u64>,
    /// Allowed exact text values (empty means unconstrained).
    pub allowed_values: Vec<String>,
}

/// Wire form of [`teburu_runtime::OverwritePolicy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverwritePolicyDto {
    /// Reject inputs targeting formula cells.
    RejectFormulas,
    /// Allow explicit what-if overlays over formula cells.
    AllowFormulaOverwrite,
}

/// Wire form of [`teburu_runtime::TableRegionKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableRegionKindDto {
    /// Entire table range.
    All,
    /// Data rows only.
    Data,
    /// Header row only.
    Headers,
    /// Totals row only.
    Totals,
}

/// Wire form of [`teburu_runtime::BindingTarget`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BindingTargetDto {
    /// Single worksheet cell.
    Cell {
        /// Sheet name.
        sheet: String,
        /// Canonical uppercase A1 address.
        cell: String,
    },
    /// Worksheet range.
    Range {
        /// Sheet name.
        sheet: String,
        /// Canonical `RangeRef` display string.
        range: String,
    },
    /// Workbook- or sheet-scoped defined name.
    DefinedName {
        /// Defined name text.
        name: String,
        /// Optional sheet context for sheet-scoped names.
        sheet: Option<String>,
    },
    /// Table region.
    TableRegion {
        /// Table name.
        table: String,
        /// Region selector.
        region: TableRegionKindDto,
    },
    /// Dynamic-array spill anchor target.
    Spill {
        /// Sheet name.
        sheet: String,
        /// Canonical uppercase A1 anchor address.
        anchor: String,
    },
    /// Workflow argument input target.
    WorkflowArgument {
        /// Workflow name.
        workflow: String,
        /// Parameter name.
        parameter: String,
        /// Optional zero-based position.
        position: Option<u32>,
    },
    /// VBA procedure/macro argument input target.
    ProcedureArgument {
        /// Procedure name.
        procedure: String,
        /// Parameter name.
        parameter: String,
        /// Optional zero-based position.
        position: Option<u32>,
    },
    /// Declared prompt response field target.
    PromptField {
        /// Prompt/input name.
        name: String,
        /// Optional prompt title.
        title: Option<String>,
        /// Optional prompt message.
        message: Option<String>,
    },
    /// Declared structured form field target.
    FormField {
        /// Form name.
        form: String,
        /// Field name.
        field: String,
    },
    /// Declared message-button response target.
    MessageResponse {
        /// Message/input name.
        name: String,
        /// Optional title.
        title: Option<String>,
    },
    /// Declared host-capability/host-provided input target.
    HostInput {
        /// Input name.
        name: String,
        /// Optional capability identifier.
        capability: Option<String>,
    },
    /// Declared file/blob picker input target.
    FileInput {
        /// Input name.
        name: String,
        /// Accepted media types (empty means any).
        media_types: Vec<String>,
        /// Optional maximum blob size.
        max_bytes: Option<u64>,
    },
    /// Workflow return-value output target.
    WorkflowReturn {
        /// Workflow name.
        workflow: String,
    },
    /// VBA procedure/macro return-value output target.
    ProcedureReturn {
        /// Procedure name.
        procedure: String,
    },
    /// Message-event output target.
    MessageEvent {
        /// Message event name/title.
        name: String,
    },
}

/// Wire form of [`teburu_runtime::InputValue`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputValueDto {
    /// Blank/empty value.
    Empty,
    /// Finite numeric value.
    Number {
        /// Numeric payload (must be finite).
        value: f64,
    },
    /// Signed integer value.
    Integer {
        /// Integer payload.
        value: i64,
    },
    /// Boolean value.
    Bool {
        /// Boolean payload.
        value: bool,
    },
    /// UTF-8 text value.
    Text {
        /// Text payload.
        value: String,
    },
    /// Civil date.
    Date {
        /// Year (`1..=9999`).
        year: i32,
        /// Month (`1..=12`).
        month: u8,
        /// Day (`1..=31`).
        day: u8,
    },
    /// Civil date and time of day.
    DateTime {
        /// Year (`1..=9999`).
        year: i32,
        /// Month (`1..=12`).
        month: u8,
        /// Day (`1..=31`).
        day: u8,
        /// Hour (`0..=23`).
        hour: u8,
        /// Minute (`0..=59`).
        minute: u8,
        /// Second (`0..=59`).
        second: u8,
        /// Nanosecond within the second (`0..=999_999_999`).
        nanosecond: u32,
    },
    /// Excel error literal (canonical spelling).
    Error {
        /// Canonical Excel error literal, for example `#DIV/0!`.
        value: String,
    },
    /// Rectangular matrix of values in row-major order.
    Matrix {
        /// Row count (must be greater than zero).
        rows: u32,
        /// Column count (must be greater than zero).
        cols: u32,
        /// Row-major values (`rows * cols` entries).
        values: Vec<Self>,
    },
    /// Structured form response keyed by field name.
    Form {
        /// Field name to value map.
        fields: BTreeMap<String, Self>,
    },
    /// File/blob handle.
    Blob {
        /// File name or handle label.
        name: String,
        /// Optional media type.
        media_type: Option<String>,
        /// Raw bytes encoded as strict standard padded Base64.
        data_base64: String,
    },
}

/// Wire form of [`teburu_runtime::OutputValue`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutputValueDto {
    /// Blank/empty value.
    Empty,
    /// Finite numeric value.
    Number {
        /// Numeric payload (must be finite).
        value: f64,
    },
    /// Signed integer value.
    Integer {
        /// Integer payload.
        value: i64,
    },
    /// Boolean value.
    Bool {
        /// Boolean payload.
        value: bool,
    },
    /// UTF-8 text value.
    Text {
        /// Text payload.
        value: String,
    },
    /// Civil date.
    Date {
        /// Year (`1..=9999`).
        year: i32,
        /// Month (`1..=12`).
        month: u8,
        /// Day (`1..=31`).
        day: u8,
    },
    /// Civil date and time of day.
    DateTime {
        /// Year (`1..=9999`).
        year: i32,
        /// Month (`1..=12`).
        month: u8,
        /// Day (`1..=31`).
        day: u8,
        /// Hour (`0..=23`).
        hour: u8,
        /// Minute (`0..=59`).
        minute: u8,
        /// Second (`0..=59`).
        second: u8,
        /// Nanosecond within the second (`0..=999_999_999`).
        nanosecond: u32,
    },
    /// Excel error literal (canonical spelling).
    Error {
        /// Canonical Excel error literal.
        value: String,
    },
    /// Rectangular matrix of values in row-major order.
    Matrix {
        /// Row count (must be greater than zero).
        rows: u32,
        /// Column count (must be greater than zero).
        cols: u32,
        /// Row-major values (`rows * cols` entries).
        values: Vec<Self>,
    },
}

/// Wire form of [`teburu_runtime::InputBinding`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputBindingDto {
    /// Binding name.
    pub name: String,
    /// Target cell/range/defined name/table region.
    pub target: BindingTargetDto,
    /// Element or matrix value type.
    pub value_type: BindingTypeDto,
    /// Scalar/matrix shape expectation.
    pub shape: BindingShapeDto,
    /// Value constraints.
    pub constraints: BindingConstraintsDto,
    /// Optional default input value.
    pub default: Option<InputValueDto>,
    /// Formula overwrite policy.
    pub overwrite: OverwritePolicyDto,
    /// Human-readable description.
    pub description: String,
}

/// Wire form of [`teburu_runtime::OutputBinding`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputBindingDto {
    /// Binding name.
    pub name: String,
    /// Target cell/range/defined name/table region.
    pub target: BindingTargetDto,
    /// Element or matrix value type.
    pub value_type: BindingTypeDto,
    /// Scalar/matrix shape expectation.
    pub shape: BindingShapeDto,
    /// Value constraints.
    pub constraints: BindingConstraintsDto,
    /// Human-readable description.
    pub description: String,
}

/// Versioned binding-manifest wire document (`teburu.runtime.manifest.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingManifestDto {
    /// Must equal `"teburu.runtime.manifest.v1"`.
    pub schema: String,
    /// Must equal `1` (`MANIFEST_SCHEMA_VERSION`).
    pub schema_version: u32,
    /// Must equal `1` (`BINDING_MANIFEST_VERSION`).
    pub version: u32,
    /// Input bindings in manifest order.
    pub inputs: Vec<InputBindingDto>,
    /// Output bindings in manifest order.
    pub outputs: Vec<OutputBindingDto>,
}
