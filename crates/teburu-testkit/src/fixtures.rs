//! Fixture metadata loading, workspace locators, and golden-value assertions.
//!
//! Metadata documents use the `teburu.fixture-metadata.v1` JSON schema and are
//! parsed through `teburu-wire`'s strict JSON helpers (no ambient parser
//! duplicates). Fixture contents are never executed by this module.

use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use teburu_calc::Value;
use teburu_core::sha256_hex;
use teburu_wire::json::{JsonError, JsonLimits, JsonValue, parse_bytes};

/// Schema identifier accepted by [`FixtureMetadata`].
pub const FIXTURE_METADATA_SCHEMA: &str = "teburu.fixture-metadata.v1";

/// Error returned while loading or verifying fixture metadata/files.
#[derive(Debug)]
pub enum FixtureError {
    /// Filesystem I/O failure.
    Io {
        /// Path involved in the failure.
        path: PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// JSON parsing or shape failure.
    Json {
        /// Human-readable context.
        context: String,
        /// Underlying JSON error or validation message.
        detail: String,
    },
    /// The metadata document declared an unsupported schema.
    Schema {
        /// Actual schema identifier.
        actual: String,
    },
    /// A fixture path was absolute, empty, or attempted traversal.
    UnsafePath(String),
    /// A verified digest/size did not match the metadata.
    Integrity {
        /// Field that failed verification.
        field: &'static str,
        /// Expected value from metadata.
        expected: String,
        /// Actual value observed.
        actual: String,
    },
}

impl fmt::Display for FixtureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(formatter, "cannot read {}: {source}", path.display())
            }
            Self::Json { context, detail } => write!(formatter, "{context}: {detail}"),
            Self::Schema { actual } => write!(
                formatter,
                "unsupported fixture metadata schema {actual:?}; expected {FIXTURE_METADATA_SCHEMA:?}"
            ),
            Self::UnsafePath(path) => write!(formatter, "unsafe fixture path {path:?}"),
            Self::Integrity {
                field,
                expected,
                actual,
            } => write!(
                formatter,
                "fixture integrity mismatch for {field}: expected {expected}, got {actual}"
            ),
        }
    }
}

impl std::error::Error for FixtureError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<JsonError> for FixtureError {
    fn from(error: JsonError) -> Self {
        Self::Json {
            context: "fixture metadata".to_owned(),
            detail: error.to_string(),
        }
    }
}

/// Parsed `teburu.fixture-metadata.v1` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureMetadata {
    /// Metadata schema identifier.
    pub schema: String,
    /// Stable fixture name/identifier.
    pub name: String,
    /// Optional human description.
    pub description: Option<String>,
    /// Expected fixture byte length, when recorded.
    pub bytes: Option<u64>,
    /// Expected lowercase SHA-256 digest, when recorded.
    pub sha256: Option<String>,
    /// Observed feature tags.
    pub features: Vec<String>,
}

impl FixtureMetadata {
    /// Parses metadata from UTF-8 JSON text.
    ///
    /// # Errors
    ///
    /// Returns [`FixtureError`] for malformed JSON, missing/wrongly typed
    /// fields, or an unsupported schema identifier.
    pub fn from_json_str(input: &str) -> Result<Self, FixtureError> {
        Self::from_json_bytes(input.as_bytes())
    }

    /// Parses metadata from raw JSON bytes.
    ///
    /// # Errors
    ///
    /// Returns [`FixtureError`] for malformed JSON, missing/wrongly typed
    /// fields, or an unsupported schema identifier.
    pub fn from_json_bytes(input: &[u8]) -> Result<Self, FixtureError> {
        let value = parse_bytes(input, &JsonLimits::DEFAULT).map_err(FixtureError::from)?;
        Self::from_json_value(&value)
    }

    /// Converts a parsed JSON object into metadata.
    ///
    /// # Errors
    ///
    /// Returns [`FixtureError`] when required fields are missing or invalid.
    pub fn from_json_value(value: &JsonValue) -> Result<Self, FixtureError> {
        let object = value.as_object().ok_or_else(|| FixtureError::Json {
            context: "fixture metadata".to_owned(),
            detail: "root value must be an object".to_owned(),
        })?;
        let schema = required_string(object, "schema")?;
        if schema != FIXTURE_METADATA_SCHEMA {
            return Err(FixtureError::Schema { actual: schema });
        }
        let name = required_string(object, "name")?;
        let description = match object.get("description") {
            Some(JsonValue::String(text)) => Some(text.clone()),
            Some(JsonValue::Null) | None => None,
            Some(_) => {
                return Err(FixtureError::Json {
                    context: "fixture metadata.description".to_owned(),
                    detail: "must be a string or null".to_owned(),
                });
            }
        };
        let bytes = match object.get("bytes") {
            Some(JsonValue::Number(number)) => {
                Some(number.as_u64().ok_or_else(|| FixtureError::Json {
                    context: "fixture metadata.bytes".to_owned(),
                    detail: "must be a non-negative integer".to_owned(),
                })?)
            }
            Some(JsonValue::Null) | None => None,
            Some(_) => {
                return Err(FixtureError::Json {
                    context: "fixture metadata.bytes".to_owned(),
                    detail: "must be an unsigned integer".to_owned(),
                });
            }
        };
        let sha256 = match object.get("sha256") {
            Some(JsonValue::String(digest)) => {
                if digest.len() != 64 || !digest.chars().all(|ch| ch.is_ascii_hexdigit()) {
                    return Err(FixtureError::Json {
                        context: "fixture metadata.sha256".to_owned(),
                        detail: "must be 64 hexadecimal characters".to_owned(),
                    });
                }
                Some(digest.to_ascii_lowercase())
            }
            Some(JsonValue::Null) | None => None,
            Some(_) => {
                return Err(FixtureError::Json {
                    context: "fixture metadata.sha256".to_owned(),
                    detail: "must be a string".to_owned(),
                });
            }
        };
        let features = match object.get("features") {
            Some(JsonValue::Array(items)) => {
                let mut features = Vec::with_capacity(items.len());
                for (index, item) in items.iter().enumerate() {
                    let Some(text) = item.as_str() else {
                        return Err(FixtureError::Json {
                            context: format!("fixture metadata.features[{index}]"),
                            detail: "must be a string".to_owned(),
                        });
                    };
                    if text.trim().is_empty() {
                        return Err(FixtureError::Json {
                            context: format!("fixture metadata.features[{index}]"),
                            detail: "must not be empty".to_owned(),
                        });
                    }
                    features.push(text.to_owned());
                }
                features
            }
            Some(JsonValue::Null) | None => Vec::new(),
            Some(_) => {
                return Err(FixtureError::Json {
                    context: "fixture metadata.features".to_owned(),
                    detail: "must be an array".to_owned(),
                });
            }
        };
        Ok(Self {
            schema,
            name,
            description,
            bytes,
            sha256,
            features,
        })
    }

    /// Loads metadata from a filesystem path.
    ///
    /// # Errors
    ///
    /// Returns [`FixtureError::Io`] or the validation errors of
    /// [`Self::from_json_bytes`].
    pub fn load(path: impl AsRef<Path>) -> Result<Self, FixtureError> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|source| FixtureError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_json_bytes(&bytes)
    }

    /// Verifies fixture bytes against the recorded size and SHA-256 digest.
    ///
    /// Fields not recorded in the metadata are skipped.
    ///
    /// # Errors
    ///
    /// Returns [`FixtureError::Integrity`] on a size or digest mismatch.
    pub fn verify_bytes(&self, bytes: &[u8]) -> Result<(), FixtureError> {
        if let Some(expected) = self.bytes {
            let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            if actual != expected {
                return Err(FixtureError::Integrity {
                    field: "bytes",
                    expected: expected.to_string(),
                    actual: actual.to_string(),
                });
            }
        }
        if let Some(expected) = &self.sha256 {
            let actual = sha256_hex(bytes);
            if &actual != expected {
                return Err(FixtureError::Integrity {
                    field: "sha256",
                    expected: expected.clone(),
                    actual,
                });
            }
        }
        Ok(())
    }
}

/// Returns the workspace root directory as resolved at compile time from
/// `CARGO_MANIFEST_DIR` (no ambient current-directory assumption).
#[must_use]
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// Returns the workspace `fixtures/` directory.
#[must_use]
pub fn fixtures_dir() -> PathBuf {
    workspace_root().join("fixtures")
}

/// Resolves a safe relative path under `fixtures/`.
///
/// # Errors
///
/// Returns [`FixtureError::UnsafePath`] for absolute paths, traversal, empty
/// paths, backslashes, or NUL/control characters.
pub fn locate_fixture(relative: &str) -> Result<PathBuf, FixtureError> {
    if relative.is_empty()
        || relative.contains('\0')
        || relative.contains('\\')
        || relative.starts_with('/')
        || relative.ends_with('/')
    {
        return Err(FixtureError::UnsafePath(relative.to_owned()));
    }
    let mut depth = 0usize;
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(part) => {
                let name = part.to_string_lossy();
                if name.is_empty() || name.chars().any(char::is_control) || name.contains(':') {
                    return Err(FixtureError::UnsafePath(relative.to_owned()));
                }
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(FixtureError::UnsafePath(relative.to_owned()));
            }
        }
    }
    if depth == 0 {
        return Err(FixtureError::UnsafePath(relative.to_owned()));
    }
    Ok(fixtures_dir().join(relative))
}

/// Reads a fixture file from `fixtures/<relative>`.
///
/// # Errors
///
/// Returns [`FixtureError::UnsafePath`] for unsafe paths or
/// [`FixtureError::Io`] when the file cannot be read.
pub fn read_fixture(relative: &str) -> Result<Vec<u8>, FixtureError> {
    let path = locate_fixture(relative)?;
    fs::read(&path).map_err(|source| FixtureError::Io { path, source })
}

/// Asserts that `actual` is within `tolerance` of the golden `expected` value.
///
/// # Panics
///
/// Panics when the numbers differ by more than `tolerance`.
#[track_caller]
pub fn assert_golden_number(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        actual.is_finite() && expected.is_finite() && (actual - expected).abs() <= tolerance,
        "golden number mismatch: expected {expected} +/- {tolerance}, got {actual}"
    );
}

/// Asserts that a calculation [`Value`] matches a golden value, applying a
/// numeric tolerance to numbers and arrays containing numbers.
///
/// # Panics
///
/// Panics with a descriptive message on any structural or numeric mismatch.
#[track_caller]
pub fn assert_golden_value(actual: &Value, expected: &Value, tolerance: f64) {
    match (actual, expected) {
        (Value::Number(a), Value::Number(e)) => assert_golden_number(*a, *e, tolerance),
        (Value::Array(a), Value::Array(e)) => {
            assert_eq!(
                (a.rows(), a.cols()),
                (e.rows(), e.cols()),
                "golden array shape mismatch"
            );
            for (index, (a, e)) in a.values().iter().zip(e.values()).enumerate() {
                if let (Value::Number(a), Value::Number(e)) = (a, e) {
                    assert!(
                        (a - e).abs() <= tolerance,
                        "golden array element {index}: expected {e} +/- {tolerance}, got {a}"
                    );
                } else {
                    assert_eq!(a, e, "golden array element {index} mismatch");
                }
            }
        }
        (a, e) => assert_eq!(a, e, "golden value mismatch"),
    }
}

/// Asserts that `bytes` hash to the expected hex SHA-256 digest.
///
/// # Panics
///
/// Panics when the digest differs.
#[track_caller]
pub fn assert_golden_sha256(bytes: &[u8], expected_sha256: &str) {
    let actual = sha256_hex(bytes);
    assert_eq!(
        actual,
        expected_sha256,
        "golden SHA-256 mismatch for {} bytes",
        bytes.len()
    );
}

fn required_string(
    object: &teburu_wire::json::JsonMap<String, JsonValue>,
    key: &str,
) -> Result<String, FixtureError> {
    match object.get(key) {
        Some(JsonValue::String(value)) if !value.trim().is_empty() => Ok(value.clone()),
        Some(JsonValue::String(_)) => Err(FixtureError::Json {
            context: format!("fixture metadata.{key}"),
            detail: "must not be empty".to_owned(),
        }),
        Some(_) => Err(FixtureError::Json {
            context: format!("fixture metadata.{key}"),
            detail: "must be a string".to_owned(),
        }),
        None => Err(FixtureError::Json {
            context: format!("fixture metadata.{key}"),
            detail: "missing required field".to_owned(),
        }),
    }
}
