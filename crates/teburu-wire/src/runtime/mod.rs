//! Versioned runtime JSON schemas and canonical codecs.
//!
//! This module owns the normative runtime wire formats described in
//! `docs/schema/runtime-v1.md`:
//!
//! - [`BindingManifestDto`] / [`encode_manifest_json`] — app-owned binding
//!   manifest (`teburu.runtime.manifest.v1`) with migration framework,
//!   unknown-field rejection, reserved-name validation, and newer-version
//!   refusal.
//! - Input/capability protocol documents (`teburu.runtime.protocol.v1`):
//!   [`InputSpec`],
//!   [`InputRequest`],
//!   [`InputResponse`],
//!   [`CapabilityRequest`],
//!   [`CapabilityResult`],
//!   [`MessageEvent`], and
//!   [`FormSpec`], plus values
//!   (`teburu.runtime.input-value.v1`, `teburu.runtime.output-value.v1`).
//! - Session export, reproducible snapshot, summary, and input-values
//!   documents (`teburu.runtime.session-export.v1`,
//!   `teburu.runtime.session-snapshot.v1`, `teburu.runtime.session-summary.v1`,
//!   `teburu.runtime.inputs.v1`).
//! - Validation reports, diagnostics lists, error analysis, and error
//!   explanations (`teburu.runtime.validation.v1`,
//!   `teburu.runtime.diagnostics.v1`, `teburu.runtime.error-analysis.v1`,
//!   `teburu.runtime.error-explanation.v1`).
//!
//! All JSON output is compact canonical JSON with sorted object keys and no
//! trailing newline, produced through [`crate::json`] (`to_canonical_string_exact`),
//! preserving finite numbers and distinct float zero (`0.0` vs `0`). Decoding
//! parses through [`crate::json`] with configurable limits, validates the
//! schema header before deserializing, and rejects unknown fields/variants,
//! malformed Base64, non-finite/invalid values, invalid ids/addresses, and
//! inconsistent domain state atomically. No filesystem, network, clock, or
//! randomness access exists here; the module is `wasm32`-safe.
//!
//! # Example
//!
//! ```
//! use teburu_core::{CellAddr, Limits, Package, Sheet, SheetId, SheetKind, SheetName, Workbook, WorkbookDocument, WorkbookId};
//! use teburu_graph::WorkbookGraph;
//! use teburu_runtime::{
//!     BindingManifest, BindingTarget, BindingType, InputBinding, InputValue,
//!     OutputBinding, OutputValue, RuntimeOptions, WorkbookRuntime,
//! };
//! use teburu_wire::runtime::{decode_manifest_json, encode_manifest_json};
//!
//! let manifest = BindingManifest::new()
//!     .with_input(InputBinding::new(
//!         "quantity",
//!         BindingTarget::cell("Sheet1", "A1").expect("target"),
//!         BindingType::Number,
//!     ))
//!     .with_output(OutputBinding::new(
//!         "total",
//!         BindingTarget::cell("Sheet1", "B1").expect("target"),
//!         BindingType::Number,
//!     ));
//! let json = encode_manifest_json(&manifest).expect("canonical manifest");
//! let decoded = decode_manifest_json(&json).expect("decoded manifest");
//! assert_eq!(decoded, manifest);
//! # Ok::<(), teburu_wire::runtime::RuntimeWireError>(())
//! ```

mod codecs;
mod convert;
mod protocol;
mod session;
mod values;

pub use codecs::{
    decode_diagnostics_json, decode_diagnostics_json_bytes, decode_error_analysis_json,
    decode_manifest_json, decode_manifest_json_bytes, decode_manifest_json_bytes_with_limits,
    decode_manifest_json_with_limits, decode_session_export_json, decode_session_export_json_bytes,
    decode_session_snapshot_json, decode_session_snapshot_json_bytes, decode_session_summary_json,
    decode_session_summary_json_bytes, decode_validation_report_json,
    decode_validation_report_json_bytes, encode_diagnostics_json, encode_diagnostics_json_bytes,
    encode_error_analysis_json, encode_error_analysis_json_bytes, encode_manifest_json,
    encode_manifest_json_bytes, encode_session_export_json, encode_session_export_json_bytes,
    encode_session_snapshot_json, encode_session_snapshot_json_bytes, encode_session_summary_json,
    encode_session_summary_json_bytes, encode_validation_report_json,
    encode_validation_report_json_bytes,
};
use codecs::{
    message_event_from_dto_with_limits, message_event_to_dto_result,
    output_value_from_dto_with_limits,
};

pub mod dto;
pub mod error;
pub mod migrate;

use std::collections::BTreeMap;

use serde::Serialize;
use serde::de::DeserializeOwned;
use teburu_core::address::CellAddr;
use teburu_core::diagnostic::Diagnostic;
use teburu_runtime::binding::BindingManifest;
use teburu_runtime::request::{
    CapabilityRequest, CapabilityResult, FormSpec, InputRequest, InputResponse, InputSpec,
    MessageEvent,
};
use teburu_runtime::runtime::{CellInput, SessionExport, SessionState, WorkbookRuntime};
use teburu_runtime::validation::{ErrorAnalysis, ErrorExplanation, ValidationReport};
use teburu_runtime::value::{InputValue, OutputValue};

use crate::base64::Base64Limits;
use crate::bundle::convert::{diagnostic_from_dto, diagnostic_to_dto};
use crate::json::{
    JsonError, JsonLimits, JsonValue, parse_bytes, parse_str, to_canonical_string_exact,
};

pub use dto::*;
pub use error::RuntimeWireError;
pub use migrate::{
    MANIFEST_MIGRATIONS, RuntimeSchemaMigration, manifest_schema_id, manifest_schema_version,
    migrate_manifest_to_current,
};

/// Current runtime wire schema version.
pub const RUNTIME_SCHEMA_VERSION: u32 = 1;

/// Schema identifier for the binding manifest document.
pub const MANIFEST_SCHEMA_ID: &str = "teburu.runtime.manifest.v1";
/// Schema version for the binding manifest document.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Schema identifier for standalone protocol documents (specs, requests,
/// responses, capabilities, messages, and forms).
pub const PROTOCOL_SCHEMA_ID: &str = "teburu.runtime.protocol.v1";
/// Schema identifier for standalone input-value documents.
pub const INPUT_VALUE_SCHEMA_ID: &str = "teburu.runtime.input-value.v1";
/// Schema identifier for standalone output-value documents.
pub const OUTPUT_VALUE_SCHEMA_ID: &str = "teburu.runtime.output-value.v1";
/// Schema identifier for input-values batch documents used by CLI/facade.
pub const INPUTS_SCHEMA_ID: &str = "teburu.runtime.inputs.v1";
/// Schema identifier for session export documents.
pub const SESSION_EXPORT_SCHEMA_ID: &str = "teburu.runtime.session-export.v1";
/// Schema identifier for reproducible session snapshot documents.
pub const SESSION_SNAPSHOT_SCHEMA_ID: &str = "teburu.runtime.session-snapshot.v1";
/// Schema identifier for compact session summary documents.
pub const SESSION_SUMMARY_SCHEMA_ID: &str = "teburu.runtime.session-summary.v1";
/// Schema identifier for validation report documents.
pub const VALIDATION_SCHEMA_ID: &str = "teburu.runtime.validation.v1";
/// Schema identifier for standalone diagnostics list documents.
pub const DIAGNOSTICS_SCHEMA_ID: &str = "teburu.runtime.diagnostics.v1";
/// Schema identifier for standalone error-analysis documents.
pub const ERROR_ANALYSIS_SCHEMA_ID: &str = "teburu.runtime.error-analysis.v1";
/// Schema identifier for standalone error-explanation documents.
pub const ERROR_EXPLANATION_SCHEMA_ID: &str = "teburu.runtime.error-explanation.v1";

/// Configurable resource limits for runtime wire codecs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeWireLimits {
    /// JSON input size and nesting-depth limits.
    pub json: JsonLimits,
    /// Strict Base64 decoding limits for embedded blobs/bytes.
    pub base64: Base64Limits,
}

impl RuntimeWireLimits {
    /// Default limits: [`JsonLimits::DEFAULT`] and [`Base64Limits::DEFAULT`].
    pub const DEFAULT: Self = Self {
        json: JsonLimits::DEFAULT,
        base64: Base64Limits::DEFAULT,
    };
}

impl Default for RuntimeWireLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

fn json_error(context: &'static str, source: JsonError) -> RuntimeWireError {
    RuntimeWireError::Json { context, source }
}

fn parse_value_str(input: &str, limits: &RuntimeWireLimits) -> Result<JsonValue, RuntimeWireError> {
    parse_str(input, &limits.json).map_err(|source| json_error("parse runtime wire JSON", source))
}

fn parse_value_bytes(
    input: &[u8],
    limits: &RuntimeWireLimits,
) -> Result<JsonValue, RuntimeWireError> {
    parse_bytes(input, &limits.json).map_err(|source| json_error("parse runtime wire JSON", source))
}

fn deserialize_value<T: DeserializeOwned>(
    value: JsonValue,
    context: &'static str,
) -> Result<T, RuntimeWireError> {
    serde_json::from_value(value).map_err(|error| json_error(context, JsonError::Serde(error)))
}

fn check_header(
    value: &JsonValue,
    expected_schema: &'static str,
    supported_version: u32,
) -> Result<(), RuntimeWireError> {
    let Some(object) = value.as_object() else {
        return Err(RuntimeWireError::malformed(
            expected_schema,
            "document must be a JSON object",
        ));
    };
    let Some(schema_value) = object.get("schema") else {
        return Err(RuntimeWireError::malformed(
            expected_schema,
            "document is missing schema",
        ));
    };
    let Some(schema) = schema_value.as_str() else {
        return Err(RuntimeWireError::malformed(
            expected_schema,
            "document schema must be a string",
        ));
    };
    if schema != expected_schema {
        return Err(RuntimeWireError::UnsupportedSchema {
            schema: expected_schema,
            found: schema.to_owned(),
            expected: expected_schema,
        });
    }
    let Some(version_value) = object.get("schema_version") else {
        return Err(RuntimeWireError::malformed(
            expected_schema,
            "document is missing schema_version",
        ));
    };
    let Some(version) = version_value.as_u64() else {
        return Err(RuntimeWireError::malformed(
            expected_schema,
            "document schema_version must be a non-negative integer",
        ));
    };
    if version == 0 || version > u64::from(supported_version) {
        return Err(RuntimeWireError::UnsupportedSchemaVersion {
            schema: expected_schema,
            found: version,
            supported: supported_version,
        });
    }
    if version < u64::from(supported_version) {
        return Err(RuntimeWireError::UnsupportedSchemaVersion {
            schema: expected_schema,
            found: version,
            supported: supported_version,
        });
    }
    Ok(())
}

fn check_dto_header(
    schema: &str,
    schema_version: u32,
    expected_schema: &'static str,
    supported_version: u32,
) -> Result<(), RuntimeWireError> {
    if schema != expected_schema {
        return Err(RuntimeWireError::UnsupportedSchema {
            schema: expected_schema,
            found: schema.to_owned(),
            expected: expected_schema,
        });
    }
    if schema_version != supported_version {
        return Err(RuntimeWireError::UnsupportedSchemaVersion {
            schema: expected_schema,
            found: u64::from(schema_version),
            supported: supported_version,
        });
    }
    Ok(())
}

fn encode_canonical<T: Serialize + ?Sized>(
    value: &T,
    context: &'static str,
) -> Result<String, RuntimeWireError> {
    to_canonical_string_exact(value).map_err(|source| json_error(context, source))
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionedEnvelopeDto<T> {
    schema: String,
    schema_version: u32,
    payload: T,
}

fn encode_envelope<T: Serialize>(
    schema_id: &'static str,
    payload: &T,
    context: &'static str,
) -> Result<String, RuntimeWireError> {
    let envelope = VersionedEnvelopeDto {
        schema: schema_id.to_owned(),
        schema_version: RUNTIME_SCHEMA_VERSION,
        payload,
    };
    encode_canonical(&envelope, context)
}

fn decode_envelope<T: DeserializeOwned>(
    value: JsonValue,
    schema_id: &'static str,
    context: &'static str,
) -> Result<T, RuntimeWireError> {
    check_header(&value, schema_id, RUNTIME_SCHEMA_VERSION)?;
    let envelope: VersionedEnvelopeDto<T> = deserialize_value(value, context)?;
    Ok(envelope.payload)
}

fn decode_envelope_str<T: DeserializeOwned>(
    input: &str,
    schema_id: &'static str,
    limits: &RuntimeWireLimits,
    context: &'static str,
) -> Result<T, RuntimeWireError> {
    let value = parse_value_str(input, limits)?;
    decode_envelope(value, schema_id, context)
}

fn decode_envelope_bytes<T: DeserializeOwned>(
    input: &[u8],
    schema_id: &'static str,
    limits: &RuntimeWireLimits,
    context: &'static str,
) -> Result<T, RuntimeWireError> {
    let value = parse_value_bytes(input, limits)?;
    decode_envelope(value, schema_id, context)
}

trait WireDocument: Sized {
    const SCHEMA_ID: &'static str;
    const SCHEMA_VERSION: u32;
    fn validate_document(&self, limits: &RuntimeWireLimits) -> Result<(), RuntimeWireError>;
}

fn decode_wire_document<T: WireDocument + DeserializeOwned>(
    input: &str,
    limits: &RuntimeWireLimits,
) -> Result<T, RuntimeWireError> {
    let value = parse_value_str(input, limits)?;
    check_header(&value, T::SCHEMA_ID, T::SCHEMA_VERSION)?;
    let document: T = deserialize_value(value, "deserialize runtime wire document")?;
    document.validate_document(limits)?;
    Ok(document)
}

fn decode_wire_document_bytes<T: WireDocument + DeserializeOwned>(
    input: &[u8],
    limits: &RuntimeWireLimits,
) -> Result<T, RuntimeWireError> {
    let value = parse_value_bytes(input, limits)?;
    check_header(&value, T::SCHEMA_ID, T::SCHEMA_VERSION)?;
    let document: T = deserialize_value(value, "deserialize runtime wire document")?;
    document.validate_document(limits)?;
    Ok(document)
}

fn encode_wire_document<T: WireDocument + Serialize>(
    document: &T,
    context: &'static str,
) -> Result<String, RuntimeWireError> {
    document.validate_document(&RuntimeWireLimits::DEFAULT)?;
    encode_canonical(document, context)
}

macro_rules! wire_document_methods {
    ($dto:ty, $label:literal, $context:literal) => {
        impl $dto {
            #[doc = concat!("Validates this ", $label, " DTO and its embedded domain values.")]
            ///
            /// # Errors
            ///
            /// Returns a [`RuntimeWireError`] when schema/version, embedded
            /// values, or cross-field invariants are invalid.
            pub fn validate(&self) -> Result<(), RuntimeWireError> {
                <Self as WireDocument>::validate_document(self, &RuntimeWireLimits::DEFAULT)
            }

            #[doc = concat!("Serializes this ", $label, " DTO as canonical JSON.")]
            ///
            /// # Errors
            ///
            /// Returns a [`RuntimeWireError`] on validation or serialization failure.
            pub fn to_canonical_json_string(&self) -> Result<String, RuntimeWireError> {
                encode_wire_document(self, $context)
            }

            #[doc = concat!("Serializes this ", $label, " DTO as canonical JSON bytes.")]
            ///
            /// # Errors
            ///
            /// Returns a [`RuntimeWireError`] on validation or serialization failure.
            pub fn to_json_bytes(&self) -> Result<Vec<u8>, RuntimeWireError> {
                self.to_canonical_json_string().map(String::into_bytes)
            }

            #[doc = concat!("Decodes a ", $label, " DTO from JSON text with default limits.")]
            ///
            /// # Errors
            ///
            /// Returns a [`RuntimeWireError`] on malformed JSON, schema/version
            /// mismatch, unknown fields, or invalid values.
            pub fn from_json_str(input: &str) -> Result<Self, RuntimeWireError> {
                Self::from_json_str_with_limits(input, &RuntimeWireLimits::DEFAULT)
            }

            #[doc = concat!("Decodes a ", $label, " DTO from JSON text with explicit limits.")]
            ///
            /// # Errors
            ///
            /// Returns a [`RuntimeWireError`] on malformed JSON, schema/version
            /// mismatch, unknown fields, limit exhaustion, or invalid values.
            pub fn from_json_str_with_limits(
                input: &str,
                limits: &RuntimeWireLimits,
            ) -> Result<Self, RuntimeWireError> {
                decode_wire_document::<Self>(input, limits)
            }

            #[doc = concat!("Decodes a ", $label, " DTO from JSON bytes with default limits.")]
            ///
            /// # Errors
            ///
            /// Returns a [`RuntimeWireError`] on malformed JSON, schema/version
            /// mismatch, unknown fields, or invalid values.
            pub fn from_json_bytes(input: &[u8]) -> Result<Self, RuntimeWireError> {
                Self::from_json_bytes_with_limits(input, &RuntimeWireLimits::DEFAULT)
            }

            #[doc = concat!("Decodes a ", $label, " DTO from JSON bytes with explicit limits.")]
            ///
            /// # Errors
            ///
            /// Returns a [`RuntimeWireError`] on malformed JSON, schema/version
            /// mismatch, unknown fields, limit exhaustion, or invalid values.
            pub fn from_json_bytes_with_limits(
                input: &[u8],
                limits: &RuntimeWireLimits,
            ) -> Result<Self, RuntimeWireError> {
                decode_wire_document_bytes::<Self>(input, limits)
            }
        }
    };
}

impl WireDocument for SessionExportDto {
    const SCHEMA_ID: &'static str = SESSION_EXPORT_SCHEMA_ID;
    const SCHEMA_VERSION: u32 = RUNTIME_SCHEMA_VERSION;

    fn validate_document(&self, limits: &RuntimeWireLimits) -> Result<(), RuntimeWireError> {
        check_dto_header(
            &self.schema,
            self.schema_version,
            SESSION_EXPORT_SCHEMA_ID,
            RUNTIME_SCHEMA_VERSION,
        )?;
        let _ = convert::session_export_from_dto(self, limits)?;
        Ok(())
    }
}

impl WireDocument for SessionSnapshotDto {
    const SCHEMA_ID: &'static str = SESSION_SNAPSHOT_SCHEMA_ID;
    const SCHEMA_VERSION: u32 = RUNTIME_SCHEMA_VERSION;

    fn validate_document(&self, limits: &RuntimeWireLimits) -> Result<(), RuntimeWireError> {
        check_dto_header(
            &self.schema,
            self.schema_version,
            SESSION_SNAPSHOT_SCHEMA_ID,
            RUNTIME_SCHEMA_VERSION,
        )?;
        convert::session_snapshot_validate(self, limits)
    }
}

impl WireDocument for SessionSummaryDto {
    const SCHEMA_ID: &'static str = SESSION_SUMMARY_SCHEMA_ID;
    const SCHEMA_VERSION: u32 = RUNTIME_SCHEMA_VERSION;

    fn validate_document(&self, limits: &RuntimeWireLimits) -> Result<(), RuntimeWireError> {
        let _ = limits;
        check_dto_header(
            &self.schema,
            self.schema_version,
            SESSION_SUMMARY_SCHEMA_ID,
            RUNTIME_SCHEMA_VERSION,
        )?;
        convert::session_summary_validate(self)
    }
}

impl WireDocument for InputValuesDocumentDto {
    const SCHEMA_ID: &'static str = INPUTS_SCHEMA_ID;
    const SCHEMA_VERSION: u32 = RUNTIME_SCHEMA_VERSION;

    fn validate_document(&self, limits: &RuntimeWireLimits) -> Result<(), RuntimeWireError> {
        self.validate_with_limits(limits)
    }
}

impl WireDocument for ValidationReportDto {
    const SCHEMA_ID: &'static str = VALIDATION_SCHEMA_ID;
    const SCHEMA_VERSION: u32 = RUNTIME_SCHEMA_VERSION;

    fn validate_document(&self, limits: &RuntimeWireLimits) -> Result<(), RuntimeWireError> {
        check_dto_header(
            &self.schema,
            self.schema_version,
            VALIDATION_SCHEMA_ID,
            RUNTIME_SCHEMA_VERSION,
        )?;
        let _ = convert::validation_report_from_dto(self, limits)?;
        Ok(())
    }
}

impl WireDocument for DiagnosticsDocumentDto {
    const SCHEMA_ID: &'static str = DIAGNOSTICS_SCHEMA_ID;
    const SCHEMA_VERSION: u32 = RUNTIME_SCHEMA_VERSION;

    fn validate_document(&self, limits: &RuntimeWireLimits) -> Result<(), RuntimeWireError> {
        let _ = limits;
        check_dto_header(
            &self.schema,
            self.schema_version,
            DIAGNOSTICS_SCHEMA_ID,
            RUNTIME_SCHEMA_VERSION,
        )?;
        let _ = self.to_diagnostics()?;
        Ok(())
    }
}

wire_document_methods!(SessionExportDto, "session export", "encode session export");
wire_document_methods!(
    SessionSnapshotDto,
    "session snapshot",
    "encode session snapshot"
);
wire_document_methods!(
    SessionSummaryDto,
    "session summary",
    "encode session summary"
);
wire_document_methods!(
    InputValuesDocumentDto,
    "input values document",
    "encode input values"
);
wire_document_methods!(
    ValidationReportDto,
    "validation report",
    "encode validation report"
);
wire_document_methods!(
    DiagnosticsDocumentDto,
    "diagnostics document",
    "encode diagnostics"
);

macro_rules! protocol_codec_functions {
    (
        $encode_json:ident,
        $decode_json:ident,
        $encode_bytes:ident,
        $decode_bytes:ident,
        $domain:ty,
        $dto:ty,
        $schema:expr,
        $label:literal,
        $to_dto:expr,
        $from_dto:expr
    ) => {
        #[doc = concat!("Encodes a `", stringify!($domain), "` as canonical versioned JSON.")]
        ///
        /// # Errors
        ///
        /// Returns a [`RuntimeWireError`] on validation or encoding failure.
        pub fn $encode_json(value: &$domain) -> Result<String, RuntimeWireError> {
            let dto: $dto = ($to_dto)(value)?;
            encode_envelope($schema, &dto, concat!("encode ", $label))
        }

        #[doc = concat!("Encodes a `", stringify!($domain), "` as canonical versioned JSON bytes.")]
        ///
        /// # Errors
        ///
        /// See the string encoder.
        pub fn $encode_bytes(value: &$domain) -> Result<Vec<u8>, RuntimeWireError> {
            $encode_json(value).map(String::into_bytes)
        }

        #[doc = concat!("Decodes a `", stringify!($domain), "` from versioned JSON with default limits.")]
        ///
        /// # Errors
        ///
        /// Returns a [`RuntimeWireError`] on malformed JSON, schema/version
        /// mismatch, unknown fields, or invalid values.
        pub fn $decode_json(input: &str) -> Result<$domain, RuntimeWireError> {
            let limits = RuntimeWireLimits::DEFAULT;
            let dto: $dto = decode_envelope_str(
                input,
                $schema,
                &limits,
                concat!("decode ", $label),
            )?;
            ($from_dto)(&dto, &limits)
        }

        #[doc = concat!("Decodes a `", stringify!($domain), "` from versioned JSON bytes with default limits.")]
        ///
        /// # Errors
        ///
        /// See the string decoder.
        pub fn $decode_bytes(input: &[u8]) -> Result<$domain, RuntimeWireError> {
            let limits = RuntimeWireLimits::DEFAULT;
            let dto: $dto = decode_envelope_bytes(
                input,
                $schema,
                &limits,
                concat!("decode ", $label),
            )?;
            ($from_dto)(&dto, &limits)
        }
    };
}

protocol_codec_functions!(
    encode_input_spec_json,
    decode_input_spec_json,
    encode_input_spec_json_bytes,
    decode_input_spec_json_bytes,
    InputSpec,
    InputSpecDto,
    PROTOCOL_SCHEMA_ID,
    "input spec",
    convert::input_spec_to_dto,
    convert::input_spec_from_dto
);

protocol_codec_functions!(
    encode_input_request_json,
    decode_input_request_json,
    encode_input_request_json_bytes,
    decode_input_request_json_bytes,
    InputRequest,
    InputRequestDto,
    PROTOCOL_SCHEMA_ID,
    "input request",
    convert::input_request_to_dto,
    convert::input_request_from_dto
);

protocol_codec_functions!(
    encode_input_response_json,
    decode_input_response_json,
    encode_input_response_json_bytes,
    decode_input_response_json_bytes,
    InputResponse,
    InputResponseDto,
    PROTOCOL_SCHEMA_ID,
    "input response",
    convert::input_response_to_dto,
    convert::input_response_from_dto
);

protocol_codec_functions!(
    encode_capability_request_json,
    decode_capability_request_json,
    encode_capability_request_json_bytes,
    decode_capability_request_json_bytes,
    CapabilityRequest,
    CapabilityRequestDto,
    PROTOCOL_SCHEMA_ID,
    "capability request",
    convert::capability_request_to_dto,
    convert::capability_request_from_dto
);

protocol_codec_functions!(
    encode_capability_result_json,
    decode_capability_result_json,
    encode_capability_result_json_bytes,
    decode_capability_result_json_bytes,
    CapabilityResult,
    CapabilityResultDto,
    PROTOCOL_SCHEMA_ID,
    "capability result",
    convert::capability_result_to_dto,
    convert::capability_result_from_dto
);

protocol_codec_functions!(
    encode_message_event_json,
    decode_message_event_json,
    encode_message_event_json_bytes,
    decode_message_event_json_bytes,
    MessageEvent,
    MessageEventDto,
    PROTOCOL_SCHEMA_ID,
    "message event",
    message_event_to_dto_result,
    message_event_from_dto_with_limits
);

protocol_codec_functions!(
    encode_form_spec_json,
    decode_form_spec_json,
    encode_form_spec_json_bytes,
    decode_form_spec_json_bytes,
    FormSpec,
    FormSpecDto,
    PROTOCOL_SCHEMA_ID,
    "form spec",
    convert::form_spec_to_dto,
    convert::form_spec_from_dto
);

protocol_codec_functions!(
    encode_input_value_json,
    decode_input_value_json,
    encode_input_value_json_bytes,
    decode_input_value_json_bytes,
    InputValue,
    InputValueDto,
    INPUT_VALUE_SCHEMA_ID,
    "input value",
    convert::input_value_to_dto,
    convert::input_value_from_dto
);

protocol_codec_functions!(
    encode_output_value_json,
    decode_output_value_json,
    encode_output_value_json_bytes,
    decode_output_value_json_bytes,
    OutputValue,
    OutputValueDto,
    OUTPUT_VALUE_SCHEMA_ID,
    "output value",
    convert::output_value_to_dto,
    output_value_from_dto_with_limits
);

/// Decodes post-calc error analysis from versioned JSON bytes with default
/// limits.
///
/// # Errors
///
/// See [`decode_error_analysis_json`].
pub fn decode_error_analysis_json_bytes(input: &[u8]) -> Result<ErrorAnalysis, RuntimeWireError> {
    let dto: ErrorAnalysisDto = decode_envelope_bytes(
        input,
        ERROR_ANALYSIS_SCHEMA_ID,
        &RuntimeWireLimits::DEFAULT,
        "decode error analysis",
    )?;
    convert::error_analysis_from_dto(&dto)
}

/// Encodes an error explanation as canonical versioned JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_error_explanation_json(
    explanation: &ErrorExplanation,
) -> Result<String, RuntimeWireError> {
    let dto = convert::error_explanation_to_dto(explanation)?;
    encode_envelope(
        ERROR_EXPLANATION_SCHEMA_ID,
        &dto,
        "encode error explanation",
    )
}

/// Encodes an error explanation as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_error_explanation_json`].
pub fn encode_error_explanation_json_bytes(
    explanation: &ErrorExplanation,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_error_explanation_json(explanation).map(String::into_bytes)
}

/// Decodes an error explanation from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_error_explanation_json(input: &str) -> Result<ErrorExplanation, RuntimeWireError> {
    let dto: ErrorExplanationDto = decode_envelope_str(
        input,
        ERROR_EXPLANATION_SCHEMA_ID,
        &RuntimeWireLimits::DEFAULT,
        "decode error explanation",
    )?;
    convert::error_explanation_from_dto(&dto)
}

/// Decodes an error explanation from versioned JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_error_explanation_json`].
pub fn decode_error_explanation_json_bytes(
    input: &[u8],
) -> Result<ErrorExplanation, RuntimeWireError> {
    let dto: ErrorExplanationDto = decode_envelope_bytes(
        input,
        ERROR_EXPLANATION_SCHEMA_ID,
        &RuntimeWireLimits::DEFAULT,
        "decode error explanation",
    )?;
    convert::error_explanation_from_dto(&dto)
}

/// Returns the canonical runtime schema version.
#[must_use]
pub const fn runtime_schema_version() -> u32 {
    RUNTIME_SCHEMA_VERSION
}

/// Returns the canonical input-values schema identifier.
#[must_use]
pub const fn inputs_schema_id() -> &'static str {
    INPUTS_SCHEMA_ID
}

/// Returns whether a session state is waiting for host responses.
#[must_use]
pub const fn session_state_is_waiting(state: SessionStateDto) -> bool {
    matches!(
        state,
        SessionStateDto::InputRequired | SessionStateDto::CapabilityRequired
    )
}

/// Converts a runtime session state to its wire enum.
#[must_use]
pub const fn session_state_to_dto(state: SessionState) -> SessionStateDto {
    match state {
        SessionState::Ready => SessionStateDto::Ready,
        SessionState::InputRequired => SessionStateDto::InputRequired,
        SessionState::CapabilityRequired => SessionStateDto::CapabilityRequired,
        SessionState::Completed => SessionStateDto::Completed,
        SessionState::Failed => SessionStateDto::Failed,
    }
}

/// Converts a wire session state enum to the runtime state.
#[must_use]
pub const fn session_state_from_dto(state: SessionStateDto) -> SessionState {
    match state {
        SessionStateDto::Ready => SessionState::Ready,
        SessionStateDto::InputRequired => SessionState::InputRequired,
        SessionStateDto::CapabilityRequired => SessionState::CapabilityRequired,
        SessionStateDto::Completed => SessionState::Completed,
        SessionStateDto::Failed => SessionState::Failed,
    }
}

/// Parses a canonical cell address (exposed for CLI/facade helpers).
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] when `text` is not a canonical uppercase A1
/// address.
pub fn parse_canonical_cell(text: &str) -> Result<CellAddr, RuntimeWireError> {
    let addr = CellAddr::parse_a1(text).map_err(|error| {
        RuntimeWireError::invalid("cell address", format!("invalid cell {text:?}: {error}"))
    })?;
    if addr.to_a1() != text {
        return Err(RuntimeWireError::invalid(
            "cell address",
            format!("cell address {text:?} is not canonical"),
        ));
    }
    Ok(addr)
}
