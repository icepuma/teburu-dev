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

mod convert;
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

// ---------------------------------------------------------------------------
// Versioned protocol envelope helpers
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// DTO validation and canonical document methods
// ---------------------------------------------------------------------------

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

impl InputValueDto {
    /// Converts a domain input value to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for non-finite numbers or oversized
    /// matrix dimensions.
    pub fn from_input_value(value: &InputValue) -> Result<Self, RuntimeWireError> {
        convert::input_value_to_dto(value)
    }

    /// Converts this input value DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid dates/errors/matrices or
    /// malformed/oversized Base64.
    pub fn to_input_value(&self) -> Result<InputValue, RuntimeWireError> {
        self.to_input_value_with_limits(&RuntimeWireLimits::DEFAULT)
    }

    /// Converts this input value DTO to the domain type with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid dates/errors/matrices or
    /// malformed/oversized Base64.
    pub fn to_input_value_with_limits(
        &self,
        limits: &RuntimeWireLimits,
    ) -> Result<InputValue, RuntimeWireError> {
        convert::input_value_from_dto(self, limits)
    }
}

impl OutputValueDto {
    /// Converts a domain output value to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for non-finite numbers or oversized
    /// matrix dimensions.
    pub fn from_output_value(value: &OutputValue) -> Result<Self, RuntimeWireError> {
        convert::output_value_to_dto(value)
    }

    /// Converts this output value DTO to the domain type.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid dates/errors/matrices.
    pub fn to_output_value(&self) -> Result<OutputValue, RuntimeWireError> {
        convert::output_value_from_dto(self)
    }
}

impl BindingManifestDto {
    /// Converts a domain binding manifest to its versioned DTO (validating
    /// structure, reserved/duplicate names, constraints, and defaults).
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeWireError::Validation`] with diagnostics when the
    /// manifest is structurally invalid, or a non-finite/encoding error.
    pub fn from_manifest(manifest: &BindingManifest) -> Result<Self, RuntimeWireError> {
        convert::manifest_to_dto(manifest)
    }

    /// Converts this manifest DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on unsupported schema/version, invalid
    /// values, or validation diagnostics.
    pub fn to_manifest(&self) -> Result<BindingManifest, RuntimeWireError> {
        self.to_manifest_with_limits(&RuntimeWireLimits::DEFAULT)
    }

    /// Converts this manifest DTO to the domain type with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on unsupported schema/version, invalid
    /// values, limit exhaustion, or validation diagnostics.
    pub fn to_manifest_with_limits(
        &self,
        limits: &RuntimeWireLimits,
    ) -> Result<BindingManifest, RuntimeWireError> {
        check_dto_header(
            &self.schema,
            self.schema_version,
            MANIFEST_SCHEMA_ID,
            MANIFEST_SCHEMA_VERSION,
        )?;
        convert::manifest_from_dto(self, limits)
    }

    /// Serializes this manifest DTO as canonical JSON.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when schema/version or values are invalid.
    pub fn to_canonical_json_string(&self) -> Result<String, RuntimeWireError> {
        let _ = self.to_manifest()?;
        encode_canonical(self, "encode binding manifest")
    }

    /// Serializes this manifest DTO as canonical JSON bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on validation or serialization failure.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, RuntimeWireError> {
        self.to_canonical_json_string().map(String::into_bytes)
    }

    /// Decodes a manifest DTO from JSON text with default limits, applying the
    /// ordered manifest migration framework and checking schema/version.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on malformed JSON, unsupported
    /// schema/version, unknown fields, invalid fields, or validation errors.
    pub fn from_json_str(input: &str) -> Result<Self, RuntimeWireError> {
        Self::from_json_str_with_limits(input, &RuntimeWireLimits::DEFAULT)
    }

    /// Decodes a manifest DTO from JSON text with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on malformed JSON, unsupported
    /// schema/version, unknown fields, invalid fields, limit exhaustion, or
    /// validation errors.
    pub fn from_json_str_with_limits(
        input: &str,
        limits: &RuntimeWireLimits,
    ) -> Result<Self, RuntimeWireError> {
        let value = parse_value_str(input, limits)?;
        let value = migrate_manifest_to_current(value)?;
        let dto: Self = deserialize_value(value, "deserialize binding manifest")?;
        check_dto_header(
            &dto.schema,
            dto.schema_version,
            MANIFEST_SCHEMA_ID,
            MANIFEST_SCHEMA_VERSION,
        )?;
        let _ = dto.to_manifest_with_limits(limits)?;
        Ok(dto)
    }

    /// Decodes a manifest DTO from JSON bytes with default limits.
    ///
    /// # Errors
    ///
    /// See [`Self::from_json_str`].
    pub fn from_json_bytes(input: &[u8]) -> Result<Self, RuntimeWireError> {
        Self::from_json_bytes_with_limits(input, &RuntimeWireLimits::DEFAULT)
    }

    /// Decodes a manifest DTO from JSON bytes with explicit limits.
    ///
    /// # Errors
    ///
    /// See [`Self::from_json_str_with_limits`].
    pub fn from_json_bytes_with_limits(
        input: &[u8],
        limits: &RuntimeWireLimits,
    ) -> Result<Self, RuntimeWireError> {
        let value = parse_value_bytes(input, limits)?;
        let value = migrate_manifest_to_current(value)?;
        let dto: Self = deserialize_value(value, "deserialize binding manifest")?;
        check_dto_header(
            &dto.schema,
            dto.schema_version,
            MANIFEST_SCHEMA_ID,
            MANIFEST_SCHEMA_VERSION,
        )?;
        let _ = dto.to_manifest_with_limits(limits)?;
        Ok(dto)
    }
}

impl InputSpecDto {
    /// Converts a domain input spec to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the spec definition is invalid.
    pub fn from_spec(spec: &InputSpec) -> Result<Self, RuntimeWireError> {
        convert::input_spec_to_dto(spec)
    }

    /// Converts this input spec DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the spec definition is invalid.
    pub fn to_spec(&self) -> Result<InputSpec, RuntimeWireError> {
        convert::input_spec_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl FormSpecDto {
    /// Converts a domain form spec to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the form definition is invalid.
    pub fn from_form(form: &FormSpec) -> Result<Self, RuntimeWireError> {
        convert::form_spec_to_dto(form)
    }

    /// Converts this form spec DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the form definition is invalid.
    pub fn to_form(&self) -> Result<FormSpec, RuntimeWireError> {
        convert::form_spec_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl MessageEventDto {
    /// Converts a domain message event to its wire DTO.
    #[must_use]
    pub fn from_event(event: &MessageEvent) -> Self {
        convert::message_event_to_dto(event)
    }

    /// Converts this message event DTO to the domain type.
    #[must_use]
    pub fn to_event(&self) -> MessageEvent {
        convert::message_event_from_dto(self)
    }
}

impl InputRequestDto {
    /// Converts a domain input request to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request id or spec is invalid.
    pub fn from_request(request: &InputRequest) -> Result<Self, RuntimeWireError> {
        convert::input_request_to_dto(request)
    }

    /// Converts this input request DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request id or spec is invalid.
    pub fn to_request(&self) -> Result<InputRequest, RuntimeWireError> {
        convert::input_request_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl InputResponseDto {
    /// Converts a domain input response to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request id or value is invalid.
    pub fn from_response(response: &InputResponse) -> Result<Self, RuntimeWireError> {
        convert::input_response_to_dto(response)
    }

    /// Converts this input response DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request id or value is invalid.
    pub fn to_response(&self) -> Result<InputResponse, RuntimeWireError> {
        convert::input_response_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl CapabilityRequestDto {
    /// Converts a domain capability request to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request definition/policy is invalid.
    pub fn from_request(request: &CapabilityRequest) -> Result<Self, RuntimeWireError> {
        convert::capability_request_to_dto(request)
    }

    /// Converts this capability request DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request definition/policy is invalid.
    pub fn to_request(&self) -> Result<CapabilityRequest, RuntimeWireError> {
        convert::capability_request_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl CapabilityResultDto {
    /// Converts a domain capability result to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on non-finite/encoding failures.
    pub fn from_result(result: &CapabilityResult) -> Result<Self, RuntimeWireError> {
        convert::capability_result_to_dto(result)
    }

    /// Converts this capability result DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on malformed Base64 or invalid values.
    pub fn to_result(&self) -> Result<CapabilityResult, RuntimeWireError> {
        convert::capability_result_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl SessionExportDto {
    /// Converts a domain session export to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on non-finite/encoding failures.
    pub fn from_export(export: &SessionExport) -> Result<Self, RuntimeWireError> {
        convert::session_export_to_dto(export)
    }

    /// Converts this session export DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on invalid values.
    pub fn to_export(&self) -> Result<SessionExport, RuntimeWireError> {
        convert::session_export_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl SessionSnapshotDto {
    /// Captures a reproducible session snapshot from a runtime.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when encoding values fails or fresh output
    /// conversion fails.
    pub fn capture(runtime: &WorkbookRuntime) -> Result<Self, RuntimeWireError> {
        convert::session_snapshot_capture(runtime)
    }
}

impl SessionSummaryDto {
    /// Captures a compact session summary from a runtime.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on encoding failure.
    pub fn capture(runtime: &WorkbookRuntime) -> Result<Self, RuntimeWireError> {
        convert::session_summary_capture(runtime)
    }
}

impl InputValuesDocumentDto {
    /// Creates an input-values document from named inputs and direct cell
    /// inputs.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when a value cannot be encoded.
    pub fn from_inputs(
        inputs: &BTreeMap<String, InputValue>,
        cells: &[CellInput],
    ) -> Result<Self, RuntimeWireError> {
        let inputs = inputs
            .iter()
            .map(|(name, value)| Ok((name.clone(), convert::input_value_to_dto(value)?)))
            .collect::<Result<BTreeMap<_, _>, RuntimeWireError>>()?;
        let cells = cells
            .iter()
            .map(|cell| {
                Ok(CellInputDto {
                    sheet: cell.sheet.clone(),
                    cell: cell.cell.to_a1(),
                    value: convert::input_value_to_dto(&cell.value)?,
                })
            })
            .collect::<Result<Vec<_>, RuntimeWireError>>()?;
        Ok(Self {
            schema: INPUTS_SCHEMA_ID.to_owned(),
            schema_version: RUNTIME_SCHEMA_VERSION,
            inputs,
            cells,
        })
    }

    /// Returns named inputs converted to domain values with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on invalid values.
    pub fn named_inputs(&self) -> Result<BTreeMap<String, InputValue>, RuntimeWireError> {
        convert::input_values_document_to_named(self, &RuntimeWireLimits::DEFAULT)
    }

    /// Returns direct cell inputs converted to runtime `CellInput` values with
    /// default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on invalid cells or values.
    pub fn cell_inputs(&self) -> Result<Vec<CellInput>, RuntimeWireError> {
        let cells = convert::input_values_document_to_cells(self, &RuntimeWireLimits::DEFAULT)?;
        Ok(cells
            .into_iter()
            .map(|(sheet, cell, value)| CellInput::new(sheet, cell, value))
            .collect())
    }
}

impl InputValuesDocumentDto {
    fn validate_with_limits(&self, limits: &RuntimeWireLimits) -> Result<(), RuntimeWireError> {
        check_dto_header(
            &self.schema,
            self.schema_version,
            INPUTS_SCHEMA_ID,
            RUNTIME_SCHEMA_VERSION,
        )?;
        convert::input_values_validate(self, limits)
    }
}

impl ValidationReportDto {
    /// Converts a validation report to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on encoding failures.
    pub fn from_report(report: &ValidationReport) -> Result<Self, RuntimeWireError> {
        convert::validation_report_to_dto(report)
    }

    /// Converts this validation report DTO to the domain type with default
    /// limits, rejecting inconsistent derived fields.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid diagnostics/analysis or
    /// inconsistent summary/ok/outputs_allowed/exit_code fields.
    pub fn to_report(&self) -> Result<ValidationReport, RuntimeWireError> {
        convert::validation_report_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl DiagnosticsDocumentDto {
    /// Creates a diagnostics document.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when a diagnostic cannot be encoded.
    pub fn from_diagnostics(diagnostics: &[Diagnostic]) -> Result<Self, RuntimeWireError> {
        let diagnostics = diagnostics
            .iter()
            .map(|diagnostic| {
                diagnostic_to_dto(diagnostic).map_err(|error| {
                    RuntimeWireError::invalid(
                        "diagnostic",
                        format!("failed to encode diagnostic: {error}"),
                    )
                })
            })
            .collect::<Result<Vec<DiagnosticDto>, RuntimeWireError>>()?;
        Ok(Self {
            schema: DIAGNOSTICS_SCHEMA_ID.to_owned(),
            schema_version: RUNTIME_SCHEMA_VERSION,
            diagnostics,
        })
    }

    /// Converts this diagnostics document to domain diagnostics.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid diagnostic fields.
    pub fn to_diagnostics(&self) -> Result<Vec<Diagnostic>, RuntimeWireError> {
        self.diagnostics
            .iter()
            .map(|dto| {
                diagnostic_from_dto(dto).map_err(|error| {
                    RuntimeWireError::invalid("diagnostic", format!("invalid diagnostic: {error}"))
                })
            })
            .collect()
    }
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

// ---------------------------------------------------------------------------
// Manifest codec functions
// ---------------------------------------------------------------------------

/// Encodes a binding manifest as canonical versioned JSON.
///
/// # Errors
///
/// Returns [`RuntimeWireError::Validation`] with diagnostics when the manifest
/// structure is invalid (reserved/duplicate/invalid names, constraints,
/// defaults, or version), or an encoding error.
pub fn encode_manifest_json(manifest: &BindingManifest) -> Result<String, RuntimeWireError> {
    BindingManifestDto::from_manifest(manifest)?.to_canonical_json_string()
}

/// Encodes a binding manifest as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_manifest_json`].
pub fn encode_manifest_json_bytes(manifest: &BindingManifest) -> Result<Vec<u8>, RuntimeWireError> {
    encode_manifest_json(manifest).map(String::into_bytes)
}

/// Decodes a binding manifest from versioned JSON using default limits.
///
/// Rejects malformed JSON, unknown fields, newer or unsupported
/// `schema_version`, invalid manifest `version`, reserved/duplicate names,
/// invalid targets/types/constraints/defaults, and migration failures.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] for any decode or validation failure.
pub fn decode_manifest_json(input: &str) -> Result<BindingManifest, RuntimeWireError> {
    decode_manifest_json_with_limits(input, &RuntimeWireLimits::DEFAULT)
}

/// Decodes a binding manifest from versioned JSON with explicit limits.
///
/// # Errors
///
/// See [`decode_manifest_json`].
pub fn decode_manifest_json_with_limits(
    input: &str,
    limits: &RuntimeWireLimits,
) -> Result<BindingManifest, RuntimeWireError> {
    BindingManifestDto::from_json_str_with_limits(input, limits)?.to_manifest_with_limits(limits)
}

/// Decodes a binding manifest from versioned JSON bytes using default limits.
///
/// # Errors
///
/// See [`decode_manifest_json`].
pub fn decode_manifest_json_bytes(input: &[u8]) -> Result<BindingManifest, RuntimeWireError> {
    decode_manifest_json_bytes_with_limits(input, &RuntimeWireLimits::DEFAULT)
}

/// Decodes a binding manifest from versioned JSON bytes with explicit limits.
///
/// # Errors
///
/// See [`decode_manifest_json`].
pub fn decode_manifest_json_bytes_with_limits(
    input: &[u8],
    limits: &RuntimeWireLimits,
) -> Result<BindingManifest, RuntimeWireError> {
    BindingManifestDto::from_json_bytes_with_limits(input, limits)?.to_manifest_with_limits(limits)
}

// ---------------------------------------------------------------------------
// Protocol codec functions (versioned envelope)
// ---------------------------------------------------------------------------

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

fn message_event_to_dto_result(value: &MessageEvent) -> Result<MessageEventDto, RuntimeWireError> {
    Ok(convert::message_event_to_dto(value))
}

fn message_event_from_dto_with_limits(
    dto: &MessageEventDto,
    _limits: &RuntimeWireLimits,
) -> Result<MessageEvent, RuntimeWireError> {
    Ok(convert::message_event_from_dto(dto))
}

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

fn output_value_from_dto_with_limits(
    dto: &OutputValueDto,
    _limits: &RuntimeWireLimits,
) -> Result<OutputValue, RuntimeWireError> {
    convert::output_value_from_dto(dto)
}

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

// ---------------------------------------------------------------------------
// Session and validation codec functions
// ---------------------------------------------------------------------------

/// Encodes a session export as canonical versioned JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_session_export_json(export: &SessionExport) -> Result<String, RuntimeWireError> {
    SessionExportDto::from_export(export)?.to_canonical_json_string()
}

/// Encodes a session export as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_session_export_json`].
pub fn encode_session_export_json_bytes(
    export: &SessionExport,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_session_export_json(export).map(String::into_bytes)
}

/// Decodes a session export from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_session_export_json(input: &str) -> Result<SessionExport, RuntimeWireError> {
    SessionExportDto::from_json_str(input)?.to_export()
}

/// Decodes a session export from versioned JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_session_export_json`].
pub fn decode_session_export_json_bytes(input: &[u8]) -> Result<SessionExport, RuntimeWireError> {
    SessionExportDto::from_json_bytes(input)?.to_export()
}

/// Captures and encodes a reproducible session snapshot as canonical JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure or fresh output
/// conversion failure.
pub fn encode_session_snapshot_json(runtime: &WorkbookRuntime) -> Result<String, RuntimeWireError> {
    SessionSnapshotDto::capture(runtime)?.to_canonical_json_string()
}

/// Captures and encodes a reproducible session snapshot as canonical JSON bytes.
///
/// # Errors
///
/// See [`encode_session_snapshot_json`].
pub fn encode_session_snapshot_json_bytes(
    runtime: &WorkbookRuntime,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_session_snapshot_json(runtime).map(String::into_bytes)
}

/// Decodes a session snapshot DTO from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_session_snapshot_json(input: &str) -> Result<SessionSnapshotDto, RuntimeWireError> {
    SessionSnapshotDto::from_json_str(input)
}

/// Decodes a session snapshot DTO from versioned JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_session_snapshot_json`].
pub fn decode_session_snapshot_json_bytes(
    input: &[u8],
) -> Result<SessionSnapshotDto, RuntimeWireError> {
    SessionSnapshotDto::from_json_bytes(input)
}

/// Captures and encodes a compact session summary as canonical JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_session_summary_json(runtime: &WorkbookRuntime) -> Result<String, RuntimeWireError> {
    SessionSummaryDto::capture(runtime)?.to_canonical_json_string()
}

/// Captures and encodes a compact session summary as canonical JSON bytes.
///
/// # Errors
///
/// See [`encode_session_summary_json`].
pub fn encode_session_summary_json_bytes(
    runtime: &WorkbookRuntime,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_session_summary_json(runtime).map(String::into_bytes)
}

/// Decodes a session summary DTO from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_session_summary_json(input: &str) -> Result<SessionSummaryDto, RuntimeWireError> {
    SessionSummaryDto::from_json_str(input)
}

/// Decodes a session summary DTO from versioned JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_session_summary_json`].
pub fn decode_session_summary_json_bytes(
    input: &[u8],
) -> Result<SessionSummaryDto, RuntimeWireError> {
    SessionSummaryDto::from_json_bytes(input)
}

/// Encodes a validation report as canonical versioned JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_validation_report_json(
    report: &ValidationReport,
) -> Result<String, RuntimeWireError> {
    ValidationReportDto::from_report(report)?.to_canonical_json_string()
}

/// Encodes a validation report as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_validation_report_json`].
pub fn encode_validation_report_json_bytes(
    report: &ValidationReport,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_validation_report_json(report).map(String::into_bytes)
}

/// Decodes a validation report from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/inconsistent fields.
pub fn decode_validation_report_json(input: &str) -> Result<ValidationReport, RuntimeWireError> {
    ValidationReportDto::from_json_str(input)?.to_report()
}

/// Decodes a validation report from versioned JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_validation_report_json`].
pub fn decode_validation_report_json_bytes(
    input: &[u8],
) -> Result<ValidationReport, RuntimeWireError> {
    ValidationReportDto::from_json_bytes(input)?.to_report()
}

/// Encodes diagnostics as a canonical versioned JSON list document.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_diagnostics_json(diagnostics: &[Diagnostic]) -> Result<String, RuntimeWireError> {
    DiagnosticsDocumentDto::from_diagnostics(diagnostics)?.to_canonical_json_string()
}

/// Encodes diagnostics as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_diagnostics_json`].
pub fn encode_diagnostics_json_bytes(
    diagnostics: &[Diagnostic],
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_diagnostics_json(diagnostics).map(String::into_bytes)
}

/// Decodes a versioned diagnostics list from JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/diagnostic fields.
pub fn decode_diagnostics_json(input: &str) -> Result<Vec<Diagnostic>, RuntimeWireError> {
    DiagnosticsDocumentDto::from_json_str(input)?.to_diagnostics()
}

/// Decodes a versioned diagnostics list from JSON bytes with default limits.
///
/// # Errors
///
/// See [`decode_diagnostics_json`].
pub fn decode_diagnostics_json_bytes(input: &[u8]) -> Result<Vec<Diagnostic>, RuntimeWireError> {
    DiagnosticsDocumentDto::from_json_bytes(input)?.to_diagnostics()
}

/// Encodes post-calc error analysis as canonical versioned JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on encoding failure.
pub fn encode_error_analysis_json(analysis: &ErrorAnalysis) -> Result<String, RuntimeWireError> {
    let dto = convert::error_analysis_to_dto(analysis)?;
    encode_envelope(ERROR_ANALYSIS_SCHEMA_ID, &dto, "encode error analysis")
}

/// Encodes post-calc error analysis as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`encode_error_analysis_json`].
pub fn encode_error_analysis_json_bytes(
    analysis: &ErrorAnalysis,
) -> Result<Vec<u8>, RuntimeWireError> {
    encode_error_analysis_json(analysis).map(String::into_bytes)
}

/// Decodes post-calc error analysis from versioned JSON with default limits.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_error_analysis_json(input: &str) -> Result<ErrorAnalysis, RuntimeWireError> {
    let dto: ErrorAnalysisDto = decode_envelope_str(
        input,
        ERROR_ANALYSIS_SCHEMA_ID,
        &RuntimeWireLimits::DEFAULT,
        "decode error analysis",
    )?;
    convert::error_analysis_from_dto(&dto)
}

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
