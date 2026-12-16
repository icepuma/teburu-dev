//! Versioned wire DTOs for VBA project/session/protocol/report state.
//!
//! Every structural DTO denies unknown fields and rejects unknown enum
//! variants. Conversions and validation live in the parent module.

mod capabilities;
mod inventory;
mod session;

pub use capabilities::{
    VbaCapabilityKindDto, VbaCapabilityPolicyDto, VbaCapabilityRequestDto, VbaCapabilityResultDto,
    VbaClipboardDataDto, VbaClipboardOperationDto, VbaFilePickerModeDto, VbaFilePickerRequestDto,
    VbaHostControlOperationDto, VbaHostObjectRequestDto, VbaHttpRequestDto, VbaHttpResponseDto,
    VbaVfsOperationDto, VbaVfsResultDto,
};
pub use inventory::{
    VbaDiagnosticInfoDto, VbaDiagnosticSeverityDto, VbaEventProcedureInfoDto, VbaFormInfoDto,
    VbaInventoryDto, VbaInventorySummaryDto, VbaModuleInfoDto, VbaModuleKindDto,
    VbaParameterInfoDto, VbaPassModeDto, VbaProcedureInfoDto, VbaProcedureKindDto,
    VbaVisibilityDto, VbaWarningInfoDto,
};
pub use session::{
    VbaExecutionEventDto, VbaExecutionReportDocumentDto, VbaExecutionReportDto, VbaFileEffectDto,
    VbaFileEffectKindDto, VbaInteractionReplyDto, VbaInteractionRequestDto, VbaJournalOutcomeDto,
    VbaJournalRecordDto, VbaNetworkEffectDto, VbaPendingInteractionDto,
    VbaPendingInteractionKindDto, VbaPendingRequestDto, VbaRequestKindDto, VbaRuntimeErrorDto,
    VbaSessionSnapshotDto, VbaSessionStateDto, VbaSessionTaskDto, VbaWorkbookEventDto,
};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::bundle::dto::{DiagnosticDto, DiagnosticLocationDto};

/// Wire form of a VBA runtime value (`teburu_vba::Value`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaValueDto {
    /// `Empty`.
    Empty,
    /// `Null`.
    Null,
    /// Missing optional argument marker.
    Missing,
    /// `Boolean`.
    Bool {
        /// Boolean payload.
        value: bool,
    },
    /// `Byte`.
    Byte {
        /// Unsigned 8-bit payload.
        value: u8,
    },
    /// 16-bit `Integer`.
    Integer {
        /// Signed 16-bit payload.
        value: i16,
    },
    /// 32-bit `Long`.
    Long {
        /// Signed 32-bit payload.
        value: i32,
    },
    /// 64-bit `LongLong`.
    LongLong {
        /// Signed 64-bit payload.
        value: i64,
    },
    /// 64-bit `LongPtr`.
    LongPtr {
        /// Signed 64-bit payload.
        value: i64,
    },
    /// `Single`.
    Single {
        /// Finite f32 payload.
        value: f32,
    },
    /// `Double`.
    Double {
        /// Finite f64 payload.
        value: f64,
    },
    /// `Currency` scaled by 10,000.
    Currency {
        /// Scaled currency payload.
        value: i64,
    },
    /// `Decimal` in plain base-10 text form.
    Decimal {
        /// Plain decimal string.
        value: String,
    },
    /// `Date` OLE Automation serial.
    Date {
        /// Finite date serial (`1899-12-30` epoch).
        value: f64,
    },
    /// `String`.
    String {
        /// UTF-8 text.
        value: String,
    },
    /// `CVErr` error value carrying a VBA error number.
    Error {
        /// VBA error number.
        value: i32,
    },
    /// Opaque object reference description (not reconstructible).
    Object {
        /// Deterministic description (`Nothing` for `Nothing`).
        description: String,
    },
    /// VBA array with bounds and row-major elements.
    Array {
        /// Array bounds in dimension order.
        dims: Vec<VbaArrayDimDto>,
        /// Declared base type name (for example `variant`, `long`).
        base_type: String,
        /// Row-major elements (`product(dims) == values.len()`).
        values: Vec<Self>,
    },
    /// User-defined type value.
    Udt {
        /// UDT type name.
        type_name: String,
        /// Field name to value map (deterministic key order).
        fields: BTreeMap<String, Self>,
    },
}

/// Inclusive array dimension bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaArrayDimDto {
    /// Lower bound.
    pub lower: i32,
    /// Upper bound.
    pub upper: i32,
}

/// VBA execution limit configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaExecutionLimitsDto {
    /// Maximum fuel/step ticks.
    pub max_steps: u64,
    /// Maximum call depth.
    pub max_call_depth: u64,
    /// Maximum array cells.
    pub max_array_cells: u64,
    /// Maximum string bytes.
    pub max_string_bytes: u64,
    /// Maximum collection entries.
    pub max_collection_items: u64,
    /// Maximum interpreter heap objects.
    pub max_objects: u64,
}

/// VBA event limit configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaEventLimitsDto {
    /// Maximum nested event dispatch depth.
    pub max_depth: u64,
    /// Maximum handlers invoked per event.
    pub max_handlers: u64,
}

/// Deterministic host clock/RNG/locale/code-page configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaHostConfigDto {
    /// Fixed VBA date serial for `Now`/`Date`/`Time`, if available.
    pub now_serial: Option<f64>,
    /// Fixed seconds since midnight for `Timer`, if available.
    pub timer_seconds: Option<f64>,
    /// Deterministic locale tag.
    pub locale: String,
    /// Deterministic byte-string code page.
    pub code_page: u16,
    /// Deterministic RNG seed.
    pub rng_seed: u64,
}

/// `InputBox` request payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaInputRequestDto {
    /// Prompt text.
    pub prompt: String,
    /// Optional title text.
    pub title: String,
    /// Default value text.
    pub default_value: String,
    /// VBA input kind/type constant.
    pub kind: u32,
}

/// `MsgBox` message payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaMessageDto {
    /// Prompt text.
    pub prompt: String,
    /// VBA button flags.
    pub buttons: u32,
    /// VBA icon/type flags.
    pub kind: u32,
    /// Optional title text.
    pub title: String,
}

/// VBA form field value type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaFormFieldTypeDto {
    /// Free text.
    Text,
    /// Integer number.
    Integer,
    /// Floating-point number.
    Number,
    /// Boolean.
    Bool,
    /// Date/time text.
    Date,
    /// Choice from options.
    Choice,
    /// Multiline text.
    MultilineText,
}

/// VBA form field validation constraints.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormFieldValidationDto {
    /// Minimum numeric value.
    pub min: Option<f64>,
    /// Maximum numeric value.
    pub max: Option<f64>,
    /// Minimum text length.
    pub min_length: Option<u64>,
    /// Maximum text length.
    pub max_length: Option<u64>,
    /// Allowed exact values.
    pub allowed_values: Vec<String>,
    /// Required text prefix.
    pub required_prefix: Option<String>,
}

/// One field in a VBA form spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormFieldSpecDto {
    /// Field name.
    pub name: String,
    /// Display label/caption.
    pub label: String,
    /// Field value type.
    pub value_type: VbaFormFieldTypeDto,
    /// Optional default text value.
    pub default_value: Option<String>,
    /// Whether the field is required.
    pub required: bool,
    /// Validation constraints.
    pub validation: VbaFormFieldValidationDto,
    /// Choice options.
    pub options: Vec<String>,
    /// Control events subscribed on the form.
    pub events: Vec<String>,
    /// Original designer control type.
    pub control_type: String,
}

/// Structured VBA UserForm specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormSpecDto {
    /// Form/module name.
    pub name: String,
    /// Window title/caption.
    pub title: String,
    /// Form description.
    pub description: String,
    /// Ordered fields.
    pub fields: Vec<VbaFormFieldSpecDto>,
    /// Submit button label.
    pub submit_label: String,
    /// Cancel button label.
    pub cancel_label: String,
    /// Optional response byte limit.
    pub max_response_bytes: Option<u64>,
}

/// Structured VBA form submission.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormResponseDto {
    /// Submitted field values keyed by field name.
    pub values: BTreeMap<String, String>,
    /// Whether the user cancelled the form.
    pub cancelled: bool,
}
