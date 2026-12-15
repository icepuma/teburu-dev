//! Versioned VBA JSON schemas and canonical codecs (`teburu.vba.*.v1`).
//!
//! This module owns the normative VBA wire formats described in
//! `docs/schema/vba-v1.md`:
//!
//! - Session snapshot/restore state (`teburu.vba.session-snapshot.v1`) with
//!   task, journal, pending interaction, counters, limits/host config, and
//!   report.
//! - Execution reports (`teburu.vba.execution-report.v1`) with fuel/steps,
//!   result/error, events/effects, pending interaction, and diagnostics.
//! - Project/procedure/form/UDF inventory (`teburu.vba.inventory.v1`).
//! - Standalone protocol envelopes (`teburu.vba.protocol.v1`) for pending
//!   interactions, replies, capability requests/results, form specs, messages,
//!   and execution events.
//!
//! All encoding is canonical compact JSON through [`crate::json`], with sorted
//! object keys, strict unknown-field rejection, schema/version checks before
//! payload decode, Base64 for bytes, and configurable [`RuntimeWireLimits`].
//! Conversions to/from domain types are explicit and fail closed.

pub mod convert;
pub mod dto;

use crate::runtime::RuntimeWireLimits;
use serde::Serialize;
use serde::de::DeserializeOwned;
use teburu_vba::{DeferAllHost, ExecutionLimits, FormSpec, SessionStateSnapshot, VbaInventory};

use crate::json::{JsonValue, parse_bytes, parse_str, to_canonical_string_exact};
use crate::runtime::RuntimeWireError;

pub use convert::*;
pub use dto::*;

/// Current VBA wire schema family version.
pub const VBA_SCHEMA_VERSION: u32 = 1;
/// Schema identifier for standalone VBA protocol envelopes.
pub const PROTOCOL_SCHEMA_ID: &str = "teburu.vba.protocol.v1";
/// Schema identifier for VBA session snapshot documents.
pub const SESSION_SNAPSHOT_SCHEMA_ID: &str = "teburu.vba.session-snapshot.v1";
/// Schema identifier for VBA execution report documents.
pub const EXECUTION_REPORT_SCHEMA_ID: &str = "teburu.vba.execution-report.v1";
/// Schema identifier for VBA inventory documents.
pub const INVENTORY_SCHEMA_ID: &str = "teburu.vba.inventory.v1";

fn parse_value_str(input: &str, limits: &RuntimeWireLimits) -> Result<JsonValue, RuntimeWireError> {
    parse_str(input, &limits.json).map_err(|source| RuntimeWireError::Json {
        context: "parse VBA wire JSON",
        source,
    })
}

fn parse_value_bytes(
    input: &[u8],
    limits: &RuntimeWireLimits,
) -> Result<JsonValue, RuntimeWireError> {
    parse_bytes(input, &limits.json).map_err(|source| RuntimeWireError::Json {
        context: "parse VBA wire JSON",
        source,
    })
}

fn check_header(
    value: &JsonValue,
    expected_schema: &'static str,
    supported_version: u32,
) -> Result<(), RuntimeWireError> {
    let Some(object) = value.as_object() else {
        return Err(RuntimeWireError::MalformedDocument {
            schema: expected_schema,
            reason: "document must be a JSON object".to_string(),
        });
    };
    let Some(schema) = object.get("schema").and_then(JsonValue::as_str) else {
        return Err(RuntimeWireError::MalformedDocument {
            schema: expected_schema,
            reason: "document is missing string schema".to_string(),
        });
    };
    if schema != expected_schema {
        return Err(RuntimeWireError::UnsupportedSchema {
            schema: expected_schema,
            found: schema.to_owned(),
            expected: expected_schema,
        });
    }
    let Some(version) = object.get("schema_version").and_then(JsonValue::as_u64) else {
        return Err(RuntimeWireError::MalformedDocument {
            schema: expected_schema,
            reason: "document is missing integer schema_version".to_string(),
        });
    };
    if version != u64::from(supported_version) {
        return Err(RuntimeWireError::UnsupportedSchemaVersion {
            schema: expected_schema,
            found: version,
            supported: supported_version,
        });
    }
    Ok(())
}

fn encode_canonical<T: Serialize + ?Sized>(
    value: &T,
    context: &'static str,
) -> Result<String, RuntimeWireError> {
    to_canonical_string_exact(value).map_err(|source| RuntimeWireError::Json { context, source })
}

fn deserialize_value<T: DeserializeOwned>(
    value: JsonValue,
    context: &'static str,
) -> Result<T, RuntimeWireError> {
    serde_json::from_value(value).map_err(|error| RuntimeWireError::Json {
        context,
        source: crate::json::JsonError::Serde(error),
    })
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct VbaEnvelopeDto<T> {
    schema: String,
    schema_version: u32,
    payload: T,
}

fn encode_envelope<T: Serialize>(
    payload: &T,
    context: &'static str,
) -> Result<String, RuntimeWireError> {
    encode_canonical(
        &VbaEnvelopeDto {
            schema: PROTOCOL_SCHEMA_ID.to_string(),
            schema_version: VBA_SCHEMA_VERSION,
            payload,
        },
        context,
    )
}

fn decode_envelope_str<T: DeserializeOwned>(
    input: &str,
    limits: &RuntimeWireLimits,
    context: &'static str,
) -> Result<T, RuntimeWireError> {
    let value = parse_value_str(input, limits)?;
    check_header(&value, PROTOCOL_SCHEMA_ID, VBA_SCHEMA_VERSION)?;
    let envelope: VbaEnvelopeDto<T> = deserialize_value(value, context)?;
    Ok(envelope.payload)
}

fn decode_envelope_bytes<T: DeserializeOwned>(
    input: &[u8],
    limits: &RuntimeWireLimits,
    context: &'static str,
) -> Result<T, RuntimeWireError> {
    let value = parse_value_bytes(input, limits)?;
    check_header(&value, PROTOCOL_SCHEMA_ID, VBA_SCHEMA_VERSION)?;
    let envelope: VbaEnvelopeDto<T> = deserialize_value(value, context)?;
    Ok(envelope.payload)
}

fn decode_document_str<T: DeserializeOwned + Serialize>(
    input: &str,
    schema_id: &'static str,
    limits: &RuntimeWireLimits,
    context: &'static str,
) -> Result<T, RuntimeWireError> {
    let value = parse_value_str(input, limits)?;
    check_header(&value, schema_id, VBA_SCHEMA_VERSION)?;
    deserialize_value(value, context)
}

fn decode_document_bytes<T: DeserializeOwned>(
    input: &[u8],
    schema_id: &'static str,
    limits: &RuntimeWireLimits,
    context: &'static str,
) -> Result<T, RuntimeWireError> {
    let value = parse_value_bytes(input, limits)?;
    check_header(&value, schema_id, VBA_SCHEMA_VERSION)?;
    deserialize_value(value, context)
}

macro_rules! protocol_codec {
    ($encode:ident, $decode:ident, $encode_bytes:ident, $decode_bytes:ident, $dto:ty, $label:literal) => {
        #[doc = concat!("Encodes a VBA ", $label, " DTO as canonical `teburu.vba.protocol.v1` JSON.")]
        ///
        /// # Errors
        ///
        /// Returns a [`RuntimeWireError`] on validation or serialization failure.
        pub fn $encode(value: &$dto) -> Result<String, RuntimeWireError> {
            value.validate()?;
            encode_envelope(value, concat!("encode VBA ", $label))
        }

        #[doc = concat!("Encodes a VBA ", $label, " DTO as canonical JSON bytes.")]
        ///
        /// # Errors
        ///
        /// See the string encoder.
        pub fn $encode_bytes(value: &$dto) -> Result<Vec<u8>, RuntimeWireError> {
            $encode(value).map(String::into_bytes)
        }

        #[doc = concat!("Decodes a VBA ", $label, " DTO from canonical JSON.")]
        ///
        /// # Errors
        ///
        /// Returns a [`RuntimeWireError`] on malformed JSON, schema/version
        /// mismatch, unknown fields, or invalid values.
        pub fn $decode(input: &str, limits: &RuntimeWireLimits) -> Result<$dto, RuntimeWireError> {
            let dto: $dto = decode_envelope_str(input, limits, concat!("decode VBA ", $label))?;
            dto.validate_with_limits(limits)?;
            Ok(dto)
        }

        #[doc = concat!("Decodes a VBA ", $label, " DTO from JSON bytes.")]
        ///
        /// # Errors
        ///
        /// See the string decoder.
        pub fn $decode_bytes(
            input: &[u8],
            limits: &RuntimeWireLimits,
        ) -> Result<$dto, RuntimeWireError> {
            let dto: $dto = decode_envelope_bytes(input, limits, concat!("decode VBA ", $label))?;
            dto.validate_with_limits(limits)?;
            Ok(dto)
        }
    };
}

macro_rules! validate_impl {
    ($dto:ty, $context:literal, $validate:expr) => {
        impl $dto {
            /// Validates this DTO using default wire limits.
            ///
            /// # Errors
            ///
            /// Returns a [`RuntimeWireError`] when values or invariants are invalid.
            pub fn validate(&self) -> Result<(), RuntimeWireError> {
                self.validate_with_limits(&RuntimeWireLimits::DEFAULT)
            }

            /// Validates this DTO using explicit wire limits.
            ///
            /// # Errors
            ///
            /// Returns a [`RuntimeWireError`] when values or invariants are invalid.
            pub fn validate_with_limits(
                &self,
                limits: &RuntimeWireLimits,
            ) -> Result<(), RuntimeWireError> {
                let _ = limits;
                let _ = self;
                let validate: fn(&Self, &RuntimeWireLimits) -> Result<(), RuntimeWireError> =
                    $validate;
                validate(self, limits).map_err(|error| match error {
                    RuntimeWireError::InvalidValue { reason, .. } => {
                        RuntimeWireError::InvalidValue {
                            context: $context,
                            reason,
                        }
                    }
                    other => other,
                })
            }
        }
    };
}

fn validate_pending_interaction(
    dto: &VbaPendingInteractionDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = pending_interaction_from_dto_with_limits(dto, limits)?;
    Ok(())
}

fn validate_capability_request(
    dto: &VbaCapabilityRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = capability_request_from_dto_with_limits(dto, limits)?;
    Ok(())
}

fn validate_capability_result(
    dto: &VbaCapabilityResultDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = capability_result_from_dto_with_limits(dto, limits)?;
    Ok(())
}

fn validate_form_spec(
    dto: &VbaFormSpecDto,
    _limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = form_spec_from_dto(dto)?;
    Ok(())
}

fn validate_message(
    dto: &VbaMessageDto,
    _limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = message_from_dto(dto)?;
    Ok(())
}

fn validate_event(
    dto: &VbaExecutionEventDto,
    _limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = execution_event_from_dto(dto)?;
    Ok(())
}

fn validate_reply(
    dto: &VbaInteractionReplyDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = interaction_reply_from_dto_with_limits(dto, limits)?;
    Ok(())
}

fn validate_report(
    dto: &VbaExecutionReportDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = execution_report_from_dto(dto, limits)?;
    Ok(())
}

fn validate_snapshot_document(
    dto: &VbaSessionSnapshotDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    if dto.schema != SESSION_SNAPSHOT_SCHEMA_ID || dto.schema_version != VBA_SCHEMA_VERSION {
        return Err(RuntimeWireError::UnsupportedSchema {
            schema: SESSION_SNAPSHOT_SCHEMA_ID,
            found: dto.schema.clone(),
            expected: SESSION_SNAPSHOT_SCHEMA_ID,
        });
    }
    let _ = session_snapshot_from_dto(dto, limits)?;
    Ok(())
}

fn validate_inventory(
    dto: &VbaInventoryDto,
    _limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    if dto.schema != INVENTORY_SCHEMA_ID || dto.schema_version != VBA_SCHEMA_VERSION {
        return Err(RuntimeWireError::UnsupportedSchema {
            schema: INVENTORY_SCHEMA_ID,
            found: dto.schema.clone(),
            expected: INVENTORY_SCHEMA_ID,
        });
    }
    let _ = inventory_from_dto(dto)?;
    Ok(())
}

fn validate_report_document(
    dto: &VbaExecutionReportDocumentDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    if dto.schema != EXECUTION_REPORT_SCHEMA_ID || dto.schema_version != VBA_SCHEMA_VERSION {
        return Err(RuntimeWireError::UnsupportedSchema {
            schema: EXECUTION_REPORT_SCHEMA_ID,
            found: dto.schema.clone(),
            expected: EXECUTION_REPORT_SCHEMA_ID,
        });
    }
    let _ = execution_report_from_dto(&dto.report, limits)?;
    Ok(())
}

validate_impl!(
    VbaPendingInteractionDto,
    "vba pending interaction",
    validate_pending_interaction
);
validate_impl!(
    VbaCapabilityRequestDto,
    "vba capability request",
    validate_capability_request
);
validate_impl!(
    VbaCapabilityResultDto,
    "vba capability result",
    validate_capability_result
);
validate_impl!(VbaFormSpecDto, "vba form spec", validate_form_spec);
validate_impl!(VbaMessageDto, "vba message", validate_message);
validate_impl!(VbaExecutionEventDto, "vba execution event", validate_event);
validate_impl!(
    VbaInteractionReplyDto,
    "vba interaction reply",
    validate_reply
);
validate_impl!(
    VbaExecutionReportDto,
    "vba execution report",
    validate_report
);
validate_impl!(
    VbaSessionSnapshotDto,
    "vba session snapshot",
    validate_snapshot_document
);
validate_impl!(VbaInventoryDto, "vba inventory", validate_inventory);
validate_impl!(
    VbaExecutionReportDocumentDto,
    "vba execution report document",
    validate_report_document
);

protocol_codec!(
    encode_vba_pending_interaction_json,
    decode_vba_pending_interaction_json,
    encode_vba_pending_interaction_json_bytes,
    decode_vba_pending_interaction_json_bytes,
    VbaPendingInteractionDto,
    "pending interaction"
);
protocol_codec!(
    encode_vba_interaction_reply_json,
    decode_vba_interaction_reply_json,
    encode_vba_interaction_reply_json_bytes,
    decode_vba_interaction_reply_json_bytes,
    VbaInteractionReplyDto,
    "interaction reply"
);
protocol_codec!(
    encode_vba_capability_request_json,
    decode_vba_capability_request_json,
    encode_vba_capability_request_json_bytes,
    decode_vba_capability_request_json_bytes,
    VbaCapabilityRequestDto,
    "capability request"
);
protocol_codec!(
    encode_vba_capability_result_json,
    decode_vba_capability_result_json,
    encode_vba_capability_result_json_bytes,
    decode_vba_capability_result_json_bytes,
    VbaCapabilityResultDto,
    "capability result"
);
protocol_codec!(
    encode_vba_form_spec_json,
    decode_vba_form_spec_json,
    encode_vba_form_spec_json_bytes,
    decode_vba_form_spec_json_bytes,
    VbaFormSpecDto,
    "form spec"
);
protocol_codec!(
    encode_vba_message_json,
    decode_vba_message_json,
    encode_vba_message_json_bytes,
    decode_vba_message_json_bytes,
    VbaMessageDto,
    "message"
);
protocol_codec!(
    encode_vba_execution_event_json,
    decode_vba_execution_event_json,
    encode_vba_execution_event_json_bytes,
    decode_vba_execution_event_json_bytes,
    VbaExecutionEventDto,
    "execution event"
);

/// Encodes a VBA session snapshot state with its effective limits/host config
/// as canonical `teburu.vba.session-snapshot.v1` JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on validation/encoding failure.
pub fn encode_vba_session_snapshot_json(
    snapshot: &SessionStateSnapshot,
    execution_limits: &ExecutionLimits,
    event_limits: &teburu_vba::EventLimits,
    host: &DeferAllHost,
    max_resumes: usize,
) -> Result<String, RuntimeWireError> {
    let dto = session_snapshot_to_dto(snapshot, execution_limits, event_limits, host, max_resumes)?;
    dto.validate()?;
    encode_canonical(&dto, "encode VBA session snapshot")
}

/// Encodes a VBA session snapshot DTO as canonical JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on validation/encoding failure.
pub fn encode_vba_session_snapshot_dto_json(
    dto: &VbaSessionSnapshotDto,
) -> Result<String, RuntimeWireError> {
    dto.validate()?;
    encode_canonical(dto, "encode VBA session snapshot")
}

/// Decodes a canonical `teburu.vba.session-snapshot.v1` document into its DTO.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON, schema/version mismatch,
/// unknown fields, or invalid values.
pub fn decode_vba_session_snapshot_json(
    input: &str,
) -> Result<VbaSessionSnapshotDto, RuntimeWireError> {
    decode_vba_session_snapshot_json_with_limits(input, &RuntimeWireLimits::DEFAULT)
}

/// Decodes a session snapshot document with explicit wire limits.
///
/// # Errors
///
/// See [`decode_vba_session_snapshot_json`].
pub fn decode_vba_session_snapshot_json_with_limits(
    input: &str,
    limits: &RuntimeWireLimits,
) -> Result<VbaSessionSnapshotDto, RuntimeWireError> {
    let dto: VbaSessionSnapshotDto = decode_document_str(
        input,
        SESSION_SNAPSHOT_SCHEMA_ID,
        limits,
        "decode VBA session snapshot",
    )?;
    dto.validate_with_limits(limits)?;
    Ok(dto)
}

/// Decodes a session snapshot document from JSON bytes.
///
/// # Errors
///
/// See [`decode_vba_session_snapshot_json`].
pub fn decode_vba_session_snapshot_json_bytes(
    input: &[u8],
    limits: &RuntimeWireLimits,
) -> Result<VbaSessionSnapshotDto, RuntimeWireError> {
    let dto: VbaSessionSnapshotDto = decode_document_bytes(
        input,
        SESSION_SNAPSHOT_SCHEMA_ID,
        limits,
        "decode VBA session snapshot",
    )?;
    dto.validate_with_limits(limits)?;
    Ok(dto)
}

/// Decodes a session snapshot document directly into the domain snapshot state.
///
/// # Errors
///
/// See [`decode_vba_session_snapshot_json`].
pub fn decode_vba_session_state_json(
    input: &str,
    limits: &RuntimeWireLimits,
) -> Result<SessionStateSnapshot, RuntimeWireError> {
    let dto = decode_vba_session_snapshot_json_with_limits(input, limits)?;
    session_snapshot_from_dto(&dto, limits)
}

/// Encodes a VBA execution report as canonical `teburu.vba.execution-report.v1`
/// JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on validation/encoding failure.
pub fn encode_vba_execution_report_json(
    report: &teburu_vba::ExecutionReport,
) -> Result<String, RuntimeWireError> {
    let document = VbaExecutionReportDocumentDto {
        schema: EXECUTION_REPORT_SCHEMA_ID.to_string(),
        schema_version: VBA_SCHEMA_VERSION,
        report: execution_report_to_dto(report)?,
    };
    document.validate()?;
    encode_canonical(&document, "encode VBA execution report")
}

/// Decodes a canonical `teburu.vba.execution-report.v1` document into a DTO.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_vba_execution_report_json(
    input: &str,
) -> Result<VbaExecutionReportDocumentDto, RuntimeWireError> {
    decode_vba_execution_report_json_with_limits(input, &RuntimeWireLimits::DEFAULT)
}

/// Decodes an execution report document with explicit wire limits.
///
/// # Errors
///
/// See [`decode_vba_execution_report_json`].
pub fn decode_vba_execution_report_json_with_limits(
    input: &str,
    limits: &RuntimeWireLimits,
) -> Result<VbaExecutionReportDocumentDto, RuntimeWireError> {
    let document: VbaExecutionReportDocumentDto = decode_document_str(
        input,
        EXECUTION_REPORT_SCHEMA_ID,
        limits,
        "decode VBA execution report",
    )?;
    document.validate_with_limits(limits)?;
    Ok(document)
}

/// Encodes a VBA inventory as canonical `teburu.vba.inventory.v1` JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on validation/encoding failure.
pub fn encode_vba_inventory_json(inventory: &VbaInventory) -> Result<String, RuntimeWireError> {
    let dto = inventory_to_dto(inventory)?;
    dto.validate()?;
    encode_canonical(&dto, "encode VBA inventory")
}

/// Decodes a canonical `teburu.vba.inventory.v1` document into a DTO.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_vba_inventory_json(input: &str) -> Result<VbaInventoryDto, RuntimeWireError> {
    decode_vba_inventory_json_with_limits(input, &RuntimeWireLimits::DEFAULT)
}

/// Decodes an inventory document with explicit wire limits.
///
/// # Errors
///
/// See [`decode_vba_inventory_json`].
pub fn decode_vba_inventory_json_with_limits(
    input: &str,
    limits: &RuntimeWireLimits,
) -> Result<VbaInventoryDto, RuntimeWireError> {
    let dto: VbaInventoryDto =
        decode_document_str(input, INVENTORY_SCHEMA_ID, limits, "decode VBA inventory")?;
    dto.validate_with_limits(limits)?;
    Ok(dto)
}

/// Encodes a VBA form spec domain value as canonical protocol JSON.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on validation/encoding failure.
pub fn encode_vba_form_spec_domain_json(spec: &FormSpec) -> Result<String, RuntimeWireError> {
    let dto = form_spec_to_dto(spec)?;
    encode_vba_form_spec_json(&dto)
}

/// Decodes a protocol-encoded VBA form spec into the domain value.
///
/// # Errors
///
/// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
pub fn decode_vba_form_spec_domain_json(
    input: &str,
    limits: &RuntimeWireLimits,
) -> Result<FormSpec, RuntimeWireError> {
    let dto = decode_vba_form_spec_json(input, limits)?;
    form_spec_from_dto(&dto)
}

impl VbaSessionSnapshotDto {
    /// Serializes this snapshot DTO as canonical JSON.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on validation or serialization failure.
    pub fn to_canonical_json_string(&self) -> Result<String, RuntimeWireError> {
        encode_vba_session_snapshot_dto_json(self)
    }

    /// Serializes this snapshot DTO as canonical JSON bytes.
    ///
    /// # Errors
    ///
    /// See [`Self::to_canonical_json_string`].
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, RuntimeWireError> {
        self.to_canonical_json_string().map(String::into_bytes)
    }

    /// Decodes a snapshot DTO from canonical JSON with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
    pub fn from_json_str(input: &str) -> Result<Self, RuntimeWireError> {
        decode_vba_session_snapshot_json(input)
    }

    /// Decodes a snapshot DTO from canonical JSON with explicit limits.
    ///
    /// # Errors
    ///
    /// See [`Self::from_json_str`].
    pub fn from_json_str_with_limits(
        input: &str,
        limits: &RuntimeWireLimits,
    ) -> Result<Self, RuntimeWireError> {
        decode_vba_session_snapshot_json_with_limits(input, limits)
    }
}

impl VbaInventoryDto {
    /// Serializes this inventory DTO as canonical JSON.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on validation or serialization failure.
    pub fn to_canonical_json_string(&self) -> Result<String, RuntimeWireError> {
        self.validate()?;
        encode_canonical(self, "encode VBA inventory")
    }

    /// Decodes an inventory DTO from canonical JSON with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
    pub fn from_json_str(input: &str) -> Result<Self, RuntimeWireError> {
        decode_vba_inventory_json(input)
    }

    /// Converts this DTO to the domain inventory.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on invalid summary/form data.
    pub fn to_inventory(&self) -> Result<VbaInventory, RuntimeWireError> {
        self.validate()?;
        inventory_from_dto(self)
    }

    /// Converts a domain inventory to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on invalid form specs/encoding issues.
    pub fn from_inventory(inventory: &VbaInventory) -> Result<Self, RuntimeWireError> {
        inventory_to_dto(inventory)
    }
}

impl VbaExecutionReportDocumentDto {
    /// Serializes this report document as canonical JSON.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on validation or serialization failure.
    pub fn to_canonical_json_string(&self) -> Result<String, RuntimeWireError> {
        self.validate()?;
        encode_canonical(self, "encode VBA execution report")
    }

    /// Decodes a report document from canonical JSON with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on malformed JSON/schema/values.
    pub fn from_json_str(input: &str) -> Result<Self, RuntimeWireError> {
        decode_vba_execution_report_json(input)
    }
}
