//! Runtime manifest schema versioning and ordered migrations.
//!
//! The binding-manifest wire schema is `teburu.runtime.manifest.v1`
//! ([`MANIFEST_SCHEMA_VERSION`] = 1). Decoders inspect `schema_version` before
//! deserializing DTOs, reject versions newer than supported, and apply ordered
//! migrations for older supported versions. Unknown structural fields are
//! rejected by the v1 DTOs (`deny_unknown_fields`).
//!
//! Downgrades are not supported: exporters always emit the current version.

use crate::json::JsonValue;

use super::error::RuntimeWireError;
use super::{MANIFEST_SCHEMA_ID, MANIFEST_SCHEMA_VERSION};

/// One ordered manifest migration step over canonical JSON values.
#[derive(Debug, Clone, Copy)]
pub struct RuntimeSchemaMigration {
    /// Source schema version.
    pub from_version: u32,
    /// Destination schema version (must be one greater than `from_version`).
    pub to_version: u32,
    /// Migration function over the manifest JSON document.
    pub apply: fn(JsonValue) -> Result<JsonValue, RuntimeWireError>,
}

/// Ordered manifest migration registry.
///
/// Version 1 is the initial schema, so there are no legacy migrations yet.
/// Future versions append [`RuntimeSchemaMigration`] entries in ascending
/// order.
pub const MANIFEST_MIGRATIONS: &[RuntimeSchemaMigration] = &[];

/// Extracts and validates `schema_version` from a manifest JSON object.
///
/// # Errors
///
/// Returns [`RuntimeWireError::MalformedDocument`] when `schema_version` is
/// missing or not a non-negative integer, and
/// [`RuntimeWireError::UnsupportedSchemaVersion`] when the version is zero or
/// newer than [`MANIFEST_SCHEMA_VERSION`].
pub fn manifest_schema_version(manifest: &JsonValue) -> Result<u32, RuntimeWireError> {
    let Some(object) = manifest.as_object() else {
        return Err(RuntimeWireError::malformed(
            MANIFEST_SCHEMA_ID,
            "manifest must be a JSON object",
        ));
    };
    let Some(version_value) = object.get("schema_version") else {
        return Err(RuntimeWireError::malformed(
            MANIFEST_SCHEMA_ID,
            "manifest is missing schema_version",
        ));
    };
    let Some(version) = version_value.as_u64() else {
        return Err(RuntimeWireError::malformed(
            MANIFEST_SCHEMA_ID,
            "manifest schema_version must be a non-negative integer",
        ));
    };
    if version == 0 || version > u64::from(MANIFEST_SCHEMA_VERSION) {
        return Err(RuntimeWireError::UnsupportedSchemaVersion {
            schema: MANIFEST_SCHEMA_ID,
            found: version,
            supported: MANIFEST_SCHEMA_VERSION,
        });
    }
    u32::try_from(version).map_err(|_| RuntimeWireError::UnsupportedSchemaVersion {
        schema: MANIFEST_SCHEMA_ID,
        found: version,
        supported: MANIFEST_SCHEMA_VERSION,
    })
}

/// Validates the manifest schema identifier and applies ordered migrations
/// until the document reaches [`MANIFEST_SCHEMA_VERSION`].
///
/// # Errors
///
/// Returns [`RuntimeWireError::UnsupportedSchemaVersion`] for newer or
/// unsupported versions, [`RuntimeWireError::UnsupportedSchema`] for a
/// mismatched schema tag, and [`RuntimeWireError::MalformedDocument`] for
/// non-object values or malformed headers.
pub fn migrate_manifest_to_current(mut manifest: JsonValue) -> Result<JsonValue, RuntimeWireError> {
    let mut version = manifest_schema_version(&manifest)?;
    let Some(object) = manifest.as_object() else {
        return Err(RuntimeWireError::malformed(
            MANIFEST_SCHEMA_ID,
            "manifest must be a JSON object",
        ));
    };
    let Some(schema) = object.get("schema").and_then(JsonValue::as_str) else {
        return Err(RuntimeWireError::malformed(
            MANIFEST_SCHEMA_ID,
            "manifest is missing string schema",
        ));
    };
    if schema != MANIFEST_SCHEMA_ID {
        return Err(RuntimeWireError::UnsupportedSchema {
            schema: MANIFEST_SCHEMA_ID,
            found: schema.to_owned(),
            expected: MANIFEST_SCHEMA_ID,
        });
    }

    let mut applied = 0usize;
    while version < MANIFEST_SCHEMA_VERSION {
        let next = MANIFEST_MIGRATIONS
            .iter()
            .find(|migration| migration.from_version == version && migration.to_version > version)
            .ok_or(RuntimeWireError::UnsupportedSchemaVersion {
                schema: MANIFEST_SCHEMA_ID,
                found: u64::from(version),
                supported: MANIFEST_SCHEMA_VERSION,
            })?;
        if next.to_version > MANIFEST_SCHEMA_VERSION {
            return Err(RuntimeWireError::UnsupportedSchemaVersion {
                schema: MANIFEST_SCHEMA_ID,
                found: u64::from(next.to_version),
                supported: MANIFEST_SCHEMA_VERSION,
            });
        }
        manifest = (next.apply)(manifest)?;
        let migrated_version = manifest_schema_version(&manifest)?;
        if migrated_version != next.to_version || migrated_version <= version {
            return Err(RuntimeWireError::malformed(
                MANIFEST_SCHEMA_ID,
                format!(
                    "migration {} -> {} produced schema_version {}",
                    next.from_version, next.to_version, migrated_version
                ),
            ));
        }
        version = migrated_version;
        applied += 1;
        if applied > MANIFEST_MIGRATIONS.len() + 1 {
            return Err(RuntimeWireError::malformed(
                MANIFEST_SCHEMA_ID,
                "migration registry contains a cycle",
            ));
        }
    }

    let Some(schema) = manifest
        .as_object()
        .and_then(|object| object.get("schema"))
        .and_then(JsonValue::as_str)
    else {
        return Err(RuntimeWireError::malformed(
            MANIFEST_SCHEMA_ID,
            "manifest is missing string schema",
        ));
    };
    if schema != MANIFEST_SCHEMA_ID {
        return Err(RuntimeWireError::UnsupportedSchema {
            schema: MANIFEST_SCHEMA_ID,
            found: schema.to_owned(),
            expected: MANIFEST_SCHEMA_ID,
        });
    }
    Ok(manifest)
}

/// Returns the canonical binding manifest schema identifier.
#[must_use]
pub const fn manifest_schema_id() -> &'static str {
    MANIFEST_SCHEMA_ID
}
