//! Bundle schema versioning and ordered migrations.
//!
//! `teburu.bundle.v2` (`SCHEMA_VERSION = 2`) is the current normative schema.
//! Decoders inspect the manifest's `schema_version` before deserializing DTOs,
//! reject versions newer than [`SCHEMA_VERSION`], and apply ordered migrations
//! for older supported versions. Migration functions operate on canonical JSON
//! values and must produce a value that deserializes cleanly into the DTOs.
//!
//! Version 1 has the same structure as version 2. Its graph records carry
//! `teburu.graph.v1` IDs. A version 1 bundle is read as it is and keeps its
//! version, its records and its bytes. Export the restored document again to
//! get a version 2 bundle.
//!
//! Downgrades are not supported: exporters always emit [`SCHEMA_VERSION`], and
//! older schema versions are only readable when listed in [`schema_id_for`]
//! or when an explicit migration exists.
//! Unknown structural fields are rejected by the v1 DTOs (`deny_unknown_fields`)
//! under a fail-closed forward-compatibility policy; additive graph property
//! keys inside `nodes[].properties`/`edges[].properties` are preserved verbatim.

use serde::Deserialize;

use crate::json::{JsonError, JsonLimits, JsonValue, check_depth_bytes, parse_bytes};

use super::dto::{BundleJsonDto, BundleManifestDto};
use super::error::BundleError;

/// Current bundle schema version.
pub const SCHEMA_VERSION: u32 = 2;

/// Canonical schema identifier stored in every manifest.
pub const SCHEMA_ID: &str = "teburu.bundle.v2";

/// Returns the schema identifier of a schema version that decoders accept
/// without migration.
#[must_use]
pub const fn schema_id_for(version: u32) -> Option<&'static str> {
    match version {
        1 => Some("teburu.bundle.v1"),
        SCHEMA_VERSION => Some(SCHEMA_ID),
        _ => None,
    }
}

/// One ordered manifest migration step.
#[derive(Debug, Clone, Copy)]
pub struct SchemaMigration {
    /// Source schema version.
    pub from_version: u32,
    /// Destination schema version (must be exactly one step newer in the
    /// ordered registry).
    pub to_version: u32,
    /// Migration function over the manifest JSON value.
    pub apply: fn(JsonValue) -> Result<JsonValue, BundleError>,
}

/// Ordered migration registry.
///
/// Versions 1 and 2 are read as they are, so there are no migrations yet.
/// Future versions append `SchemaMigration` entries in ascending order.
pub const MIGRATIONS: &[SchemaMigration] = &[];

/// Extracts and validates the numeric `schema_version` field from a manifest
/// JSON object.
///
/// # Errors
///
/// Returns [`BundleError::MalformedManifest`] if `schema_version` is missing or
/// not a non-negative integer. Returns [`BundleError::UnsupportedSchemaVersion`]
/// if it is newer than [`SCHEMA_VERSION`] or not an ASCII schema version.
pub fn manifest_schema_version(manifest: &JsonValue) -> Result<u32, BundleError> {
    let Some(object) = manifest.as_object() else {
        return Err(BundleError::MalformedManifest {
            reason: "manifest must be a JSON object".to_owned(),
        });
    };
    let Some(version_value) = object.get("schema_version") else {
        return Err(BundleError::MalformedManifest {
            reason: "manifest is missing schema_version".to_owned(),
        });
    };
    let Some(version) = version_value.as_u64() else {
        return Err(BundleError::MalformedManifest {
            reason: "manifest schema_version must be a non-negative integer".to_owned(),
        });
    };
    if version > u64::from(SCHEMA_VERSION) {
        return Err(BundleError::UnsupportedSchemaVersion {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    if version == 0 {
        return Err(BundleError::UnsupportedSchemaVersion {
            found: 0,
            supported: SCHEMA_VERSION,
        });
    }
    u32::try_from(version).map_err(|_| BundleError::UnsupportedSchemaVersion {
        found: version,
        supported: SCHEMA_VERSION,
    })
}

/// Validates the manifest schema identifier and applies ordered migrations
/// until the value reaches [`SCHEMA_VERSION`].
///
/// # Errors
///
/// Returns [`BundleError::UnsupportedSchemaVersion`] for newer or unsupported
/// versions, [`BundleError::UnsupportedSchema`] for a mismatched schema
/// tag, and [`BundleError::MalformedManifest`] for non-object values.
pub fn migrate_manifest_to_current(mut manifest: JsonValue) -> Result<JsonValue, BundleError> {
    let mut version = manifest_schema_version(&manifest)?;
    let schema = manifest
        .as_object()
        .and_then(|object| object.get("schema"))
        .and_then(JsonValue::as_str);
    if let Some(expected) = schema_id_for(version) {
        return match schema {
            Some(found) if found == expected => Ok(manifest),
            Some(found) => Err(BundleError::UnsupportedSchema {
                found: found.to_owned(),
                expected,
            }),
            None => Err(BundleError::MalformedManifest {
                reason: "manifest is missing string schema".to_owned(),
            }),
        };
    }

    let mut applied = 0usize;
    while version < SCHEMA_VERSION {
        let next = MIGRATIONS
            .iter()
            .find(|migration| migration.from_version == version && migration.to_version > version)
            .ok_or(BundleError::UnsupportedSchemaVersion {
                found: u64::from(version),
                supported: SCHEMA_VERSION,
            })?;
        if next.to_version > SCHEMA_VERSION {
            return Err(BundleError::UnsupportedSchemaVersion {
                found: u64::from(next.to_version),
                supported: SCHEMA_VERSION,
            });
        }
        manifest = (next.apply)(manifest)?;
        let migrated_version = manifest_schema_version(&manifest)?;
        if migrated_version != next.to_version || migrated_version <= version {
            return Err(BundleError::MalformedManifest {
                reason: format!(
                    "migration {} -> {} produced schema_version {}",
                    next.from_version, next.to_version, migrated_version
                ),
            });
        }
        version = migrated_version;
        applied += 1;
        if applied > MIGRATIONS.len() + 1 {
            return Err(BundleError::MalformedManifest {
                reason: "migration registry contains a cycle".to_owned(),
            });
        }
    }

    let Some(schema) = manifest
        .as_object()
        .and_then(|object| object.get("schema"))
        .and_then(JsonValue::as_str)
    else {
        return Err(BundleError::MalformedManifest {
            reason: "manifest is missing string schema".to_owned(),
        });
    };
    if schema != SCHEMA_ID {
        return Err(BundleError::UnsupportedSchema {
            found: schema.to_owned(),
            expected: SCHEMA_ID,
        });
    }
    Ok(manifest)
}

/// Returns the canonical schema identifier.
#[must_use]
pub const fn schema_id() -> &'static str {
    SCHEMA_ID
}

#[derive(Deserialize)]
struct ManifestHeader {
    #[serde(default)]
    schema: Option<JsonValue>,
    #[serde(default)]
    schema_version: Option<JsonValue>,
}

#[derive(Deserialize)]
struct BundleJsonHeader {
    #[serde(default)]
    manifest: Option<ManifestHeader>,
}

fn header_is_direct_schema(header: &ManifestHeader) -> bool {
    if !MIGRATIONS.is_empty() {
        return false;
    }
    let Some(version) = header
        .schema_version
        .as_ref()
        .and_then(JsonValue::as_u64)
        .and_then(|value| u32::try_from(value).ok())
    else {
        return false;
    };
    let Some(expected) = schema_id_for(version) else {
        return false;
    };
    header.schema.as_ref().and_then(JsonValue::as_str) == Some(expected)
}

pub(crate) fn deserialize_manifest_bytes(
    input: &[u8],
    limits: &JsonLimits,
) -> Result<BundleManifestDto, BundleError> {
    if input.len() > limits.max_input_bytes {
        return Err(BundleError::Json {
            context: "parse manifest.json",
            source: JsonError::InputTooLarge {
                limit: limits.max_input_bytes,
                actual: input.len(),
            },
        });
    }
    check_depth_bytes(input, limits.max_depth).map_err(|source| BundleError::Json {
        context: "parse manifest.json",
        source,
    })?;
    if let Ok(header) = serde_json::from_slice::<ManifestHeader>(input)
        && header_is_direct_schema(&header)
    {
        return serde_json::from_slice(input).map_err(|error| BundleError::Json {
            context: "deserialize manifest.json",
            source: JsonError::Serde(error),
        });
    }
    let manifest_value = parse_bytes(input, limits).map_err(|source| BundleError::Json {
        context: "parse manifest.json",
        source,
    })?;
    let manifest_value = migrate_manifest_to_current(manifest_value)?;
    serde_json::from_value(manifest_value).map_err(|error| BundleError::Json {
        context: "deserialize manifest.json",
        source: JsonError::Serde(error),
    })
}

pub(crate) fn deserialize_bundle_json_bytes(
    input: &[u8],
    limits: &JsonLimits,
) -> Result<BundleJsonDto, BundleError> {
    if input.len() > limits.max_input_bytes {
        return Err(BundleError::Json {
            context: "parse bundle json",
            source: JsonError::InputTooLarge {
                limit: limits.max_input_bytes,
                actual: input.len(),
            },
        });
    }
    check_depth_bytes(input, limits.max_depth).map_err(|source| BundleError::Json {
        context: "parse bundle json",
        source,
    })?;
    if let Ok(header) = serde_json::from_slice::<BundleJsonHeader>(input)
        && let Some(manifest) = header.manifest.as_ref()
        && header_is_direct_schema(manifest)
    {
        return serde_json::from_slice(input).map_err(|error| BundleError::Json {
            context: "deserialize bundle json",
            source: JsonError::Serde(error),
        });
    }
    let mut value = parse_bytes(input, limits).map_err(|source| BundleError::Json {
        context: "parse bundle json",
        source,
    })?;
    let Some(object) = value.as_object_mut() else {
        return Err(BundleError::invalid_field(
            "bundle_json",
            "root",
            "bundle JSON root must be an object",
        ));
    };
    let Some(manifest_value) = object.remove("manifest") else {
        return Err(BundleError::MalformedManifest {
            reason: "bundle JSON is missing manifest".to_owned(),
        });
    };
    let manifest_value = migrate_manifest_to_current(manifest_value)?;
    object.insert("manifest".to_owned(), manifest_value);
    serde_json::from_value(value).map_err(|error| BundleError::Json {
        context: "deserialize bundle json",
        source: JsonError::Serde(error),
    })
}
