//! Manifest data model, validated JSON parsing, and shared wild-corpus errors.
//!
//! JSON decoding is delegated to `teburu-wire` (which wraps `serde_json`), keeping
//! serialization plumbing in one workspace crate.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use teburu_wire::json::{JsonError, JsonLimits, JsonMap, JsonValue, parse_bytes};

/// Schema identifier accepted for wild-corpus manifests.
pub const WILD_MANIFEST_SCHEMA: &str = "teburu.wild-corpus.v1";

/// File name of the corpus manifest inside a corpus root.
pub const WILD_MANIFEST_FILE: &str = "manifest.json";

/// The manifest schema supports four fixture categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WildCategory {
    /// Ordinary demo/robustness workbook fixture.
    Demo,
    /// Macro-enabled or VBA-bearing fixture; parse/preserve-only. Never auto-run macros.
    Vba,
    /// Quarantined malformed/hostile fixture; parse-only under strict limits.
    Adversarial,
    /// Raw non-package fixture such as a standalone `vbaProject.bin`.
    Raw,
}

impl WildCategory {
    /// All categories in deterministic order.
    pub const ALL: [Self; 4] = [Self::Demo, Self::Vba, Self::Adversarial, Self::Raw];

    /// Returns the canonical lowercase manifest spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Demo => "demo",
            Self::Vba => "vba",
            Self::Adversarial => "adversarial",
            Self::Raw => "raw",
        }
    }

    /// Parses a category token, rejecting unknown values.
    ///
    /// # Errors
    ///
    /// Returns [`WildCategoryParseError`] when `value` is not one of `demo`, `vba`,
    /// `adversarial`, or `raw`.
    pub fn parse(value: &str) -> Result<Self, WildCategoryParseError> {
        match value {
            "demo" => Ok(Self::Demo),
            "vba" => Ok(Self::Vba),
            "adversarial" => Ok(Self::Adversarial),
            "raw" => Ok(Self::Raw),
            _ => Err(WildCategoryParseError {
                value: value.to_owned(),
            }),
        }
    }

    /// Returns `true` for [`WildCategory::Demo`].
    #[must_use]
    pub const fn is_demo(self) -> bool {
        matches!(self, Self::Demo)
    }

    /// Returns `true` for [`WildCategory::Vba`].
    #[must_use]
    pub const fn is_vba(self) -> bool {
        matches!(self, Self::Vba)
    }

    /// Returns `true` for [`WildCategory::Adversarial`].
    #[must_use]
    pub const fn is_adversarial(self) -> bool {
        matches!(self, Self::Adversarial)
    }

    /// Returns `true` for [`WildCategory::Raw`].
    #[must_use]
    pub const fn is_raw(self) -> bool {
        matches!(self, Self::Raw)
    }

    /// Returns `true` when fixtures in this category are quarantined parse-only inputs.
    #[must_use]
    pub const fn is_quarantined(self) -> bool {
        matches!(self, Self::Adversarial)
    }

    /// Returns `true` for categories that may contain or be VBA material.
    #[must_use]
    pub const fn is_macro_related(self) -> bool {
        matches!(self, Self::Vba | Self::Raw)
    }

    /// Returns `true` if automatic macro execution is permitted for this category.
    ///
    /// This is always `false`: Teburu never auto-runs wild macros.
    #[must_use]
    pub const fn automatic_macro_execution_allowed(self) -> bool {
        false
    }
}

impl fmt::Display for WildCategory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for WildCategory {
    type Err = WildCategoryParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

/// Error returned when a wild-corpus category token is not recognized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildCategoryParseError {
    value: String,
}

impl WildCategoryParseError {
    /// Returns the rejected category token.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

impl fmt::Display for WildCategoryParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "unknown wild-corpus category {:?}; expected one of demo, vba, adversarial, raw",
            self.value
        )
    }
}

impl std::error::Error for WildCategoryParseError {}

/// Redistribution policy metadata for a wild fixture, when recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WildRedistributionPolicy {
    /// The fixture may be redistributed with its upstream license notices.
    Redistributable,
    /// The fixture is kept as a hash-pinned external fixture fetched on demand.
    External,
    /// The fixture is local-only and must not be committed.
    LocalOnly,
    /// Any other explicit policy token recorded by a newer manifest.
    Other(String),
}

impl WildRedistributionPolicy {
    /// Parses a policy token from a manifest string.
    ///
    /// Unknown non-empty tokens are preserved in [`WildRedistributionPolicy::Other`].
    ///
    /// # Errors
    ///
    /// Returns [`WildCorpusError`] if the token is empty.
    pub fn parse(value: &str) -> Result<Self, WildCorpusError> {
        let token = value.trim();
        if token.is_empty() {
            return Err(invalid_field(
                "redistribution",
                "redistribution",
                "policy token must not be empty",
            ));
        }
        let normalized = token.to_ascii_lowercase().replace([' ', '_'], "-");
        Ok(match normalized.as_str() {
            "redistributable" | "allowed" | "committed" | "permitted" => Self::Redistributable,
            "external" | "external-fetch" | "on-demand" => Self::External,
            "local-only" | "localonly" | "restricted" => Self::LocalOnly,
            _ => Self::Other(token.to_owned()),
        })
    }

    /// Returns the canonical token for this policy.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Redistributable => "redistributable",
            Self::External => "external",
            Self::LocalOnly => "local-only",
            Self::Other(value) => value,
        }
    }

    /// Returns `true` only for [`WildRedistributionPolicy::Redistributable`].
    #[must_use]
    pub const fn is_redistributable(&self) -> bool {
        matches!(self, Self::Redistributable)
    }
}

impl fmt::Display for WildRedistributionPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Fetch policy metadata for a wild fixture, when recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WildFetchPolicy {
    /// The fixture bytes are committed to the repository corpus.
    Committed,
    /// The fixture is hash-pinned and fetched on demand by a fetch script.
    OnDemand,
    /// The fixture is supplied only from a local corpus and never fetched/committed.
    LocalOnly,
    /// Any other explicit policy token recorded by a newer manifest.
    Other(String),
}

impl WildFetchPolicy {
    /// Parses a fetch policy token from a manifest string.
    ///
    /// Unknown non-empty tokens are preserved in [`WildFetchPolicy::Other`].
    ///
    /// # Errors
    ///
    /// Returns [`WildCorpusError`] if the token is empty.
    pub fn parse(value: &str) -> Result<Self, WildCorpusError> {
        let token = value.trim();
        if token.is_empty() {
            return Err(invalid_field(
                "fetch_policy",
                "fetch_policy",
                "policy token must not be empty",
            ));
        }
        let normalized = token.to_ascii_lowercase().replace([' ', '_'], "-");
        Ok(match normalized.as_str() {
            "committed" | "bundled" | "in-repo" | "in-repository" => Self::Committed,
            "on-demand" | "ondemand" | "external" | "fetch" => Self::OnDemand,
            "local-only" | "localonly" | "restricted" => Self::LocalOnly,
            _ => Self::Other(token.to_owned()),
        })
    }

    /// Returns the canonical token for this policy.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Committed => "committed",
            Self::OnDemand => "on-demand",
            Self::LocalOnly => "local-only",
            Self::Other(value) => value,
        }
    }
}

impl fmt::Display for WildFetchPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Typed error returned when loading, parsing, validating, or verifying a wild corpus.
#[derive(Debug)]
pub enum WildCorpusError {
    /// A manifest or fixture file could not be read.
    Io {
        /// Path involved in the failed operation.
        path: PathBuf,
        /// Underlying I/O error.
        source: io::Error,
    },
    /// The manifest was not valid JSON within parser limits.
    Json {
        /// Logical path of the JSON document being parsed.
        path: PathBuf,
        /// Underlying strict JSON parser error.
        source: JsonError,
    },
    /// The manifest schema identifier was not [`WILD_MANIFEST_SCHEMA`].
    Schema {
        /// Expected schema identifier.
        expected: &'static str,
        /// Actual value found in the manifest.
        actual: String,
    },
    /// A required field was absent.
    MissingField {
        /// Context such as `files.ds1-001` or `sources.example`.
        context: String,
        /// Missing field name.
        field: String,
    },
    /// A field was present but had an invalid type or value.
    InvalidField {
        /// Context such as `files.ds1-001` or `summary`.
        context: String,
        /// Invalid field name.
        field: String,
        /// Human-readable reason.
        message: String,
    },
    /// Two manifest entries used the same fixture ID.
    DuplicateId {
        /// Duplicated identifier.
        id: String,
    },
    /// Two manifest entries used the same local path.
    DuplicatePath {
        /// Identifier of the duplicate entry.
        id: String,
        /// Duplicated local path.
        local_path: String,
    },
    /// A manifest local path was absolute, traversing, or otherwise unsafe.
    UnsafePath {
        /// Identifier of the offending entry.
        id: String,
        /// Rejected path or token.
        local_path: String,
        /// Reason the path was rejected.
        reason: String,
    },
    /// A file referenced a source key that is not in `sources`.
    UnknownSource {
        /// Identifier of the offending file entry.
        id: String,
        /// Unknown source key.
        source: String,
    },
    /// A category token was not one of the strict known categories.
    UnknownCategory {
        /// Context where the category appeared.
        context: String,
        /// Rejected category token.
        category: String,
    },
    /// A manifest file entry had no corresponding file on disk.
    MissingFile {
        /// Fixture identifier.
        id: String,
        /// Manifest-relative path.
        local_path: String,
    },
    /// An on-disk fixture's byte length did not match the manifest.
    SizeMismatch {
        /// Fixture identifier.
        id: String,
        /// Manifest-relative path.
        local_path: String,
        /// Byte length recorded in the manifest.
        expected: u64,
        /// Actual on-disk byte length.
        actual: u64,
    },
    /// An on-disk fixture's SHA-256 did not match the manifest.
    DigestMismatch {
        /// Fixture identifier.
        id: String,
        /// Manifest-relative path.
        local_path: String,
        /// Digest recorded in the manifest.
        expected: String,
        /// Actual on-disk digest.
        actual: String,
    },
    /// A referenced license file was missing under `LICENSES/`.
    MissingLicenseFile {
        /// Source key that referenced the license file.
        source: String,
        /// License file name recorded in the manifest.
        file: String,
    },
    /// A file existed in the corpus root but was not listed in the manifest.
    StrayFile {
        /// Corpus-relative path of the stray file.
        path: String,
    },
    /// A summary count or size did not match the file entries.
    SummaryMismatch {
        /// Summary field name.
        field: &'static str,
        /// Value computed from the file entries.
        expected: String,
        /// Value recorded in the manifest.
        actual: String,
    },
}

impl fmt::Display for WildCorpusError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(formatter, "I/O error for {}: {source}", path.display())
            }
            Self::Json { path, source } => {
                write!(formatter, "invalid JSON in {}: {source}", path.display())
            }
            Self::Schema { expected, actual } => write!(
                formatter,
                "unsupported manifest schema {actual:?}; expected {expected:?}"
            ),
            Self::MissingField { context, field } => {
                write!(formatter, "{context}: missing required field {field:?}")
            }
            Self::InvalidField {
                context,
                field,
                message,
            } => write!(formatter, "{context}: invalid field {field:?}: {message}"),
            Self::DuplicateId { id } => write!(formatter, "duplicate fixture id {id:?}"),
            Self::DuplicatePath { id, local_path } => {
                write!(formatter, "{id}: duplicate local_path {local_path:?}")
            }
            Self::UnsafePath {
                id,
                local_path,
                reason,
            } => write!(
                formatter,
                "{id}: unsafe local_path {local_path:?}: {reason}"
            ),
            Self::UnknownSource { id, source } => {
                write!(formatter, "{id}: unknown source {source:?}")
            }
            Self::UnknownCategory { context, category } => {
                write!(formatter, "{context}: unknown category {category:?}")
            }
            Self::MissingFile { id, local_path } => {
                write!(formatter, "{id}: missing fixture file {local_path:?}")
            }
            Self::SizeMismatch {
                id,
                local_path,
                expected,
                actual,
            } => write!(
                formatter,
                "{id}: {local_path}: size mismatch (manifest {expected} bytes, on disk {actual} bytes)"
            ),
            Self::DigestMismatch {
                id,
                local_path,
                expected,
                actual,
            } => write!(
                formatter,
                "{id}: {local_path}: SHA-256 mismatch (manifest {expected}, on disk {actual})"
            ),
            Self::MissingLicenseFile { source, file } => write!(
                formatter,
                "source {source:?}: missing license file LICENSES/{file}"
            ),
            Self::StrayFile { path } => {
                write!(formatter, "stray file not listed in manifest: {path}")
            }
            Self::SummaryMismatch {
                field,
                expected,
                actual,
            } => write!(
                formatter,
                "summary.{field} mismatch (computed {expected}, manifest {actual})"
            ),
        }
    }
}

impl std::error::Error for WildCorpusError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Json { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Provenance record for an upstream source repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildSource {
    /// Source repository URL.
    pub repo: String,
    /// Pinned commit hash or revision string.
    pub commit: String,
    /// Upstream license identifier/expression.
    pub license: String,
    /// License/notice file names stored under `LICENSES/`.
    pub license_files: Vec<String>,
}

/// Source that was reviewed but excluded from the dataset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildExcludedSource {
    /// Excluded source name.
    pub name: String,
    /// Reason for exclusion.
    pub reason: String,
}

/// Inspection/metadata notes recorded for a fixture during curation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WildInspection {
    /// Detected container kind, for example `zip` or `not-zip`.
    pub container: Option<String>,
    /// Number of ZIP central-directory entries observed during inspection.
    pub zip_entries: Option<u64>,
    /// Total uncompressed size reported by ZIP inspection.
    pub zip_uncompressed_bytes: Option<u64>,
    /// Entry names that looked suspicious (for example path traversal attempts).
    pub suspicious_names: Vec<String>,
    /// Whether inspection found a `vbaProject.bin` part.
    pub has_vba_project: Option<bool>,
    /// Optional ZIP inspection error note.
    pub zip_error: Option<String>,
    /// Optional detected file magic, for example `cfb`.
    pub magic: Option<String>,
    /// Optional free-form inspection note.
    pub notes: Option<String>,
}

impl WildInspection {
    /// Returns `true` when inspection recorded a ZIP container.
    #[must_use]
    pub fn is_zip(&self) -> bool {
        self.container.as_deref() == Some("zip")
    }

    /// Returns `true` when inspection found a VBA project.
    #[must_use]
    pub fn has_vba_project(&self) -> bool {
        self.has_vba_project == Some(true)
    }

    /// Returns `true` when inspection reported suspicious archive entry names.
    #[must_use]
    pub fn has_suspicious_names(&self) -> bool {
        !self.suspicious_names.is_empty()
    }
}

/// A single pinned fixture file recorded in the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildFile {
    /// Unique fixture ID, for example `ds1-001`.
    pub id: String,
    /// Source key referencing [`WildManifest::sources`].
    pub source: String,
    /// Curation category.
    pub category: WildCategory,
    /// Corpus-relative path using `/` separators; must be relative and traversal-free.
    pub local_path: String,
    /// Path of the file inside the upstream repository.
    pub repo_path: String,
    /// Pinned upstream URL.
    pub url: String,
    /// Byte length recorded in the manifest.
    pub bytes: u64,
    /// Lowercase 64-character SHA-256 digest recorded in the manifest.
    pub sha256: String,
    /// License identifier/expression recorded for this file.
    pub license: String,
    /// Upstream commit recorded for this file.
    pub commit: String,
    /// Observed feature tags.
    pub features: Vec<String>,
    /// Curation inspection metadata.
    pub inspection: WildInspection,
    /// Optional redistribution policy metadata.
    pub redistribution: Option<WildRedistributionPolicy>,
    /// Optional fetch policy metadata.
    pub fetch_policy: Option<WildFetchPolicy>,
}

impl WildFile {
    /// Returns the fixture category.
    #[must_use]
    pub const fn category(&self) -> WildCategory {
        self.category
    }

    /// Returns `true` when this fixture is in the adversarial/quarantine category or
    /// lives under an `adversarial` path segment.
    #[must_use]
    pub fn is_adversarial(&self) -> bool {
        self.category.is_adversarial()
            || self
                .local_path
                .split('/')
                .any(|segment| segment == "adversarial")
    }

    /// Returns `true` when this fixture is categorized as VBA/macro-related.
    #[must_use]
    pub const fn is_vba(&self) -> bool {
        self.category.is_vba()
    }

    /// Returns `true` when this fixture is a raw non-package fixture.
    #[must_use]
    pub const fn is_raw(&self) -> bool {
        self.category.is_raw()
    }

    /// Returns `true` when inspection metadata reports a VBA project in this file.
    #[must_use]
    pub fn has_vba_project(&self) -> bool {
        self.inspection.has_vba_project()
    }

    /// Returns `true` when the fixture may contain or reference VBA/macro content.
    ///
    /// Such fixtures must be treated as parse/preserve-only for normal test flows.
    /// This never permits executing macros.
    #[must_use]
    pub fn may_contain_macros(&self) -> bool {
        self.is_vba()
            || self.has_vba_project()
            || self
                .local_path
                .rsplit('/')
                .next()
                .is_some_and(has_macro_extension)
            || self
                .features
                .iter()
                .any(|feature| feature == "vba" || feature == "macro" || feature == "vba-project")
    }

    /// Returns `true` if automatic macro execution is permitted for this fixture.
    ///
    /// This is always `false`; wild macros are never auto-run.
    #[must_use]
    pub const fn automatic_macro_execution_allowed(&self) -> bool {
        false
    }
}

/// Summary counts and sizes recorded at the end of a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildDatasetSummary {
    /// Number of file entries.
    pub file_count: usize,
    /// Sum of all file byte lengths.
    pub total_bytes: u64,
    /// File count grouped by source key.
    pub by_source: BTreeMap<String, usize>,
    /// File count grouped by category.
    pub by_category: BTreeMap<WildCategory, usize>,
}

/// Parsed and validated wild-corpus manifest (`teburu.wild-corpus.v1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildManifest {
    /// Manifest schema identifier; always [`WILD_MANIFEST_SCHEMA`].
    pub schema: String,
    /// Dataset name, for example `demo-set-1`.
    pub dataset: String,
    /// Creation/curation date string.
    pub created: String,
    /// Human-readable dataset description.
    pub description: String,
    /// Corpus usage policy statements.
    pub usage_policy: Vec<String>,
    /// Upstream sources keyed by source identifier.
    pub sources: BTreeMap<String, WildSource>,
    /// Reviewed sources excluded from the dataset.
    pub excluded_sources: Vec<WildExcludedSource>,
    /// Pinned fixture entries.
    pub files: Vec<WildFile>,
    /// Manifest summary; validated against the fixture entries.
    pub summary: WildDatasetSummary,
    /// Optional dataset-level redistribution policy metadata.
    pub redistribution: Option<WildRedistributionPolicy>,
    /// Optional dataset-level fetch policy metadata.
    pub fetch_policy: Option<WildFetchPolicy>,
}

impl WildManifest {
    /// Parses and validates a manifest from UTF-8 JSON text.
    ///
    /// # Errors
    ///
    /// Returns a typed [`WildCorpusError`] with context when JSON is malformed, a field
    /// is missing/invalid, a path is unsafe, a digest/category/source is invalid, IDs
    /// or paths are duplicated, or summary counts are inconsistent.
    pub fn parse_str(input: &str) -> Result<Self, WildCorpusError> {
        Self::parse_json_bytes(input.as_bytes(), Path::new("<memory>"))
    }

    /// Parses and validates a manifest from raw bytes using the `teburu-wire`
    /// serde_json-backed JSON parser. Duplicate JSON object keys follow serde_json
    /// semantics (last value wins); duplicate fixture IDs and paths are still rejected
    /// by manifest validation.
    ///
    /// # Errors
    ///
    /// Returns [`WildCorpusError::Json`] for malformed/non-UTF-8/oversized input, or
    /// any validation error returned by [`Self::from_json_value`].
    pub fn parse_bytes(input: &[u8]) -> Result<Self, WildCorpusError> {
        Self::parse_json_bytes(input, Path::new("<memory>"))
    }

    /// Parses and validates a manifest from an already-parsed canonical JSON value.
    ///
    /// # Errors
    ///
    /// Returns a typed [`WildCorpusError`] with context when validation fails.
    pub fn from_json_value(value: &JsonValue) -> Result<Self, WildCorpusError> {
        let root = expect_object(value, "manifest")?;
        let schema = required_string(root, "manifest", "schema")?;
        if schema != WILD_MANIFEST_SCHEMA {
            return Err(WildCorpusError::Schema {
                expected: WILD_MANIFEST_SCHEMA,
                actual: schema,
            });
        }
        let dataset = required_string(root, "manifest", "dataset")?;
        let created = required_string(root, "manifest", "created")?;
        let description = required_string(root, "manifest", "description")?;
        let usage_policy_value = required(root, "manifest", "usage_policy")?;
        let usage_policy = parse_string_array(usage_policy_value, "usage_policy", true)?;

        let sources_value = required(root, "manifest", "sources")?;
        let sources = parse_sources(sources_value)?;

        let excluded_sources = match root.get("excluded_sources") {
            Some(value) => parse_excluded_sources(value)?,
            None => Vec::new(),
        };

        let files_value = required(root, "manifest", "files")?;
        let files_array = value_as_array(files_value, "files")?;
        if files_array.is_empty() {
            return Err(invalid_field(
                "files",
                "files",
                "manifest must contain at least one fixture",
            ));
        }
        let mut files = Vec::with_capacity(files_array.len());
        let mut seen_ids = BTreeSet::new();
        let mut seen_paths = BTreeSet::new();
        for (index, file_value) in files_array.iter().enumerate() {
            let file = parse_file(file_value, index, &sources)?;
            if !seen_ids.insert(file.id.clone()) {
                return Err(WildCorpusError::DuplicateId { id: file.id });
            }
            if !seen_paths.insert(file.local_path.clone()) {
                return Err(WildCorpusError::DuplicatePath {
                    id: file.id,
                    local_path: file.local_path,
                });
            }
            files.push(file);
        }

        let summary_value = required(root, "manifest", "summary")?;
        let summary = parse_summary(summary_value)?;

        let redistribution = match root.get("redistribution") {
            Some(value) => Some(parse_redistribution_policy(
                value,
                "manifest.redistribution",
            )?),
            None => None,
        };
        let fetch_policy = match root.get("fetch_policy") {
            Some(value) => Some(parse_fetch_policy(value, "manifest.fetch_policy")?),
            None => None,
        };

        let manifest = Self {
            schema,
            dataset,
            created,
            description,
            usage_policy,
            sources,
            excluded_sources,
            files,
            summary,
            redistribution,
            fetch_policy,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    /// Loads and validates `<root>/manifest.json` from a corpus directory.
    ///
    /// This reads and parses only the manifest; use [`crate::WildCorpus::verify`] to
    /// hash and check the fixture files on disk.
    ///
    /// # Errors
    ///
    /// Returns [`WildCorpusError::Io`] if the manifest cannot be read, or a typed
    /// manifest/JSON validation error otherwise.
    pub fn load(root: impl AsRef<Path>) -> Result<Self, WildCorpusError> {
        let path = root.as_ref().join(WILD_MANIFEST_FILE);
        let bytes = fs::read(&path).map_err(|source| WildCorpusError::Io {
            path: path.clone(),
            source,
        })?;
        Self::parse_json_bytes(&bytes, &path)
    }

    /// Alias for [`Self::load`] emphasizing loading from a corpus directory.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::load`].
    pub fn from_dir(root: impl AsRef<Path>) -> Result<Self, WildCorpusError> {
        Self::load(root)
    }

    fn parse_json_bytes(bytes: &[u8], path: &Path) -> Result<Self, WildCorpusError> {
        let value =
            parse_bytes(bytes, &JsonLimits::DEFAULT).map_err(|source| WildCorpusError::Json {
                path: path.to_path_buf(),
                source,
            })?;
        Self::from_json_value(&value)
    }

    /// Returns the fixture entries in manifest order.
    #[must_use]
    pub fn files(&self) -> &[WildFile] {
        &self.files
    }

    /// Looks up a fixture by ID.
    #[must_use]
    pub fn file(&self, id: &str) -> Option<&WildFile> {
        self.files.iter().find(|file| file.id == id)
    }

    /// Returns all fixtures in the `vba` category, in manifest order.
    #[must_use]
    pub fn vba_files(&self) -> Vec<&WildFile> {
        self.files.iter().filter(|file| file.is_vba()).collect()
    }

    /// Returns all fixtures whose inspection metadata reports a VBA project.
    #[must_use]
    pub fn macro_containing_files(&self) -> Vec<&WildFile> {
        self.files
            .iter()
            .filter(|file| file.has_vba_project())
            .collect()
    }

    /// Returns all fixtures that may contain VBA/macro content and must be handled
    /// parse-only for normal test flows.
    #[must_use]
    pub fn parse_only_macro_files(&self) -> Vec<&WildFile> {
        self.files
            .iter()
            .filter(|file| file.may_contain_macros())
            .collect()
    }

    /// Returns all adversarial/quarantined fixtures in manifest order.
    #[must_use]
    pub fn adversarial_files(&self) -> Vec<&WildFile> {
        self.files
            .iter()
            .filter(|file| file.is_adversarial())
            .collect()
    }

    /// Returns `true` if automatic macro execution is permitted for this corpus.
    ///
    /// Always `false` for wild corpora.
    #[must_use]
    pub const fn automatic_macro_execution_allowed(&self) -> bool {
        false
    }

    /// Revalidates internal manifest invariants: schema, sources, paths, digests,
    /// source references, duplicate IDs/paths, and summary consistency.
    ///
    /// # Errors
    ///
    /// Returns a typed [`WildCorpusError`] describing the first violated invariant.
    pub fn validate(&self) -> Result<(), WildCorpusError> {
        if self.schema != WILD_MANIFEST_SCHEMA {
            return Err(WildCorpusError::Schema {
                expected: WILD_MANIFEST_SCHEMA,
                actual: self.schema.clone(),
            });
        }
        if self.dataset.trim().is_empty() {
            return Err(invalid_field(
                "manifest",
                "dataset",
                "dataset must not be empty",
            ));
        }
        if self.created.trim().is_empty() {
            return Err(invalid_field(
                "manifest",
                "created",
                "created date must not be empty",
            ));
        }
        if self.sources.is_empty() {
            return Err(invalid_field(
                "manifest",
                "sources",
                "sources must contain at least one source",
            ));
        }
        for (source_id, source) in &self.sources {
            let context = format!("sources.{source_id}");
            validate_source(source, &context)?;
        }
        if self.files.is_empty() {
            return Err(invalid_field(
                "manifest",
                "files",
                "files must contain at least one fixture",
            ));
        }
        let mut seen_ids = BTreeSet::new();
        let mut seen_paths = BTreeSet::new();
        for file in &self.files {
            let context = format!("files.{}", file.id);
            if file.id.trim().is_empty() {
                return Err(invalid_field(&context, "id", "id must not be empty"));
            }
            if !seen_ids.insert(file.id.clone()) {
                return Err(WildCorpusError::DuplicateId {
                    id: file.id.clone(),
                });
            }
            if !seen_paths.insert(file.local_path.clone()) {
                return Err(WildCorpusError::DuplicatePath {
                    id: file.id.clone(),
                    local_path: file.local_path.clone(),
                });
            }
            if let Err(reason) = validate_relative_path(&file.local_path) {
                return Err(WildCorpusError::UnsafePath {
                    id: file.id.clone(),
                    local_path: file.local_path.clone(),
                    reason,
                });
            }
            if !is_lowercase_sha256(&file.sha256) {
                return Err(invalid_field(
                    &context,
                    "sha256",
                    "must be exactly 64 lowercase hexadecimal characters",
                ));
            }
            if file.url.trim().is_empty() {
                return Err(invalid_field(&context, "url", "url must not be empty"));
            }
            if !(file.url.starts_with("https://") || file.url.starts_with("http://")) {
                return Err(invalid_field(
                    &context,
                    "url",
                    "url must use http:// or https://",
                ));
            }
            if file.license.trim().is_empty() {
                return Err(invalid_field(
                    &context,
                    "license",
                    "license must not be empty",
                ));
            }
            if file.commit.trim().is_empty() {
                return Err(invalid_field(
                    &context,
                    "commit",
                    "commit must not be empty",
                ));
            }
            if file.features.is_empty()
                || file
                    .features
                    .iter()
                    .any(|feature| feature.trim().is_empty())
            {
                return Err(invalid_field(
                    &context,
                    "features",
                    "features must be a non-empty array of non-empty strings",
                ));
            }
            if !self.sources.contains_key(&file.source) {
                return Err(WildCorpusError::UnknownSource {
                    id: file.id.clone(),
                    source: file.source.clone(),
                });
            }
        }

        let mut total_bytes: u64 = 0;
        let mut by_source: BTreeMap<String, usize> = BTreeMap::new();
        let mut by_category: BTreeMap<WildCategory, usize> = BTreeMap::new();
        for file in &self.files {
            total_bytes = total_bytes.checked_add(file.bytes).ok_or_else(|| {
                invalid_field("summary", "total_bytes", "total byte size overflows u64")
            })?;
            *by_source.entry(file.source.clone()).or_insert(0) += 1;
            *by_category.entry(file.category).or_insert(0) += 1;
        }
        if self.summary.file_count != self.files.len() {
            return Err(WildCorpusError::SummaryMismatch {
                field: "file_count",
                expected: self.files.len().to_string(),
                actual: self.summary.file_count.to_string(),
            });
        }
        if self.summary.total_bytes != total_bytes {
            return Err(WildCorpusError::SummaryMismatch {
                field: "total_bytes",
                expected: total_bytes.to_string(),
                actual: self.summary.total_bytes.to_string(),
            });
        }
        if self.summary.by_source != by_source {
            return Err(WildCorpusError::SummaryMismatch {
                field: "by_source",
                expected: format_map(&by_source),
                actual: format_map(&self.summary.by_source),
            });
        }
        if self.summary.by_category != by_category {
            return Err(WildCorpusError::SummaryMismatch {
                field: "by_category",
                expected: format_category_map(&by_category),
                actual: format_category_map(&self.summary.by_category),
            });
        }
        Ok(())
    }
}

/// Returns whether automatic macro execution is permitted for wild corpora.
///
/// Always `false`: wild macros are never auto-run. Macro-bearing fixtures are
/// parse/preserve-only unless a dedicated sandboxed test explicitly invokes them.
#[must_use]
pub const fn automatic_macro_execution_allowed() -> bool {
    false
}

fn validate_source(source: &WildSource, context: &str) -> Result<(), WildCorpusError> {
    if source.repo.trim().is_empty() {
        return Err(invalid_field(context, "repo", "repo must not be empty"));
    }
    if source.commit.trim().is_empty() {
        return Err(invalid_field(context, "commit", "commit must not be empty"));
    }
    if source.license.trim().is_empty() {
        return Err(invalid_field(
            context,
            "license",
            "license must not be empty",
        ));
    }
    if source.license_files.is_empty() {
        return Err(invalid_field(
            context,
            "license_files",
            "license_files must contain at least one file",
        ));
    }
    for license_file in &source.license_files {
        if license_file.trim().is_empty() {
            return Err(invalid_field(
                context,
                "license_files",
                "license file names must not be empty",
            ));
        }
        validate_relative_path(license_file).map_err(|reason| {
            invalid_field(
                context,
                "license_files",
                format!("unsafe license file path {license_file:?}: {reason}"),
            )
        })?;
    }
    Ok(())
}

fn parse_sources(value: &JsonValue) -> Result<BTreeMap<String, WildSource>, WildCorpusError> {
    let map = expect_object(value, "sources")?;
    if map.is_empty() {
        return Err(invalid_field(
            "sources",
            "sources",
            "sources must contain at least one source",
        ));
    }
    let mut sources = BTreeMap::new();
    for (source_id, source_value) in map {
        if source_id.trim().is_empty() {
            return Err(invalid_field(
                "sources",
                "sources",
                "source keys must not be empty",
            ));
        }
        let context = format!("sources.{source_id}");
        let object = expect_object(source_value, &context)?;
        let repo = required_string(object, &context, "repo")?;
        let commit = required_string(object, &context, "commit")?;
        let license = required_string(object, &context, "license")?;
        let license_files_value = required(object, &context, "license_files")?;
        let license_files = parse_string_array(license_files_value, &context, true)?;
        let source = WildSource {
            repo,
            commit,
            license,
            license_files,
        };
        validate_source(&source, &context)?;
        sources.insert(source_id.clone(), source);
    }
    Ok(sources)
}

fn parse_excluded_sources(value: &JsonValue) -> Result<Vec<WildExcludedSource>, WildCorpusError> {
    let array = value_as_array(value, "excluded_sources")?;
    let mut excluded = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let context = format!("excluded_sources[{index}]");
        let object = expect_object(item, &context)?;
        let name = required_string(object, &context, "name")?;
        let reason = required_string(object, &context, "reason")?;
        excluded.push(WildExcludedSource { name, reason });
    }
    Ok(excluded)
}

fn parse_file(
    value: &JsonValue,
    index: usize,
    sources: &BTreeMap<String, WildSource>,
) -> Result<WildFile, WildCorpusError> {
    let base_context = format!("files[{index}]");
    let object = expect_object(value, &base_context)?;
    let id = required_string(object, &base_context, "id")?;
    let context = format!("files.{id}");
    let source = required_string(object, &context, "source")?;
    let category_token = required_string(object, &context, "category")?;
    let category =
        WildCategory::parse(&category_token).map_err(|_| WildCorpusError::UnknownCategory {
            context: context.clone(),
            category: category_token,
        })?;
    let local_path = required_string(object, &context, "local_path")?;
    if let Err(reason) = validate_relative_path(&local_path) {
        return Err(WildCorpusError::UnsafePath {
            id,
            local_path,
            reason,
        });
    }
    let repo_path = required_string(object, &context, "repo_path")?;
    let url = required_string(object, &context, "url")?;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(invalid_field(
            &context,
            "url",
            "url must use http:// or https://",
        ));
    }
    let bytes = required_u64(object, &context, "bytes")?;
    let sha256 = required_string(object, &context, "sha256")?;
    if !is_lowercase_sha256(&sha256) {
        return Err(invalid_field(
            &context,
            "sha256",
            "must be exactly 64 lowercase hexadecimal characters",
        ));
    }
    let license = required_string(object, &context, "license")?;
    let commit = required_string(object, &context, "commit")?;
    let features_value = required(object, &context, "features")?;
    let features = parse_string_array(features_value, &context, true)?;
    let inspection_value = required(object, &context, "inspection")?;
    let inspection = parse_inspection(inspection_value, &context)?;

    if !sources.contains_key(&source) {
        return Err(WildCorpusError::UnknownSource { id, source });
    }

    let redistribution = match object.get("redistribution") {
        Some(value) => Some(parse_redistribution_policy(
            value,
            &format!("{context}.redistribution"),
        )?),
        None => None,
    };
    let fetch_policy = match object
        .get("fetch_policy")
        .or_else(|| object.get("fetchPolicy"))
    {
        Some(value) => Some(parse_fetch_policy(
            value,
            &format!("{context}.fetch_policy"),
        )?),
        None => None,
    };

    Ok(WildFile {
        id,
        source,
        category,
        local_path,
        repo_path,
        url,
        bytes,
        sha256,
        license,
        commit,
        features,
        inspection,
        redistribution,
        fetch_policy,
    })
}

fn parse_inspection(
    value: &JsonValue,
    file_context: &str,
) -> Result<WildInspection, WildCorpusError> {
    let context = format!("{file_context}.inspection");
    let object = expect_object(value, &context)?;
    let container = optional_string(object, &context, "container")?;
    let zip_entries = optional_u64(object, &context, "zip_entries")?;
    let zip_uncompressed_bytes = optional_u64(object, &context, "zip_uncompressed_bytes")?;
    let suspicious_names = match object.get("suspicious_names") {
        Some(value) => parse_string_array(value, &context, false)?,
        None => Vec::new(),
    };
    let has_vba_project = optional_bool(object, &context, "has_vba_project")?;
    let zip_error = optional_string(object, &context, "zip_error")?;
    let magic = optional_string(object, &context, "magic")?;
    let notes = optional_string(object, &context, "notes")?;
    Ok(WildInspection {
        container,
        zip_entries,
        zip_uncompressed_bytes,
        suspicious_names,
        has_vba_project,
        zip_error,
        magic,
        notes,
    })
}

fn parse_summary(value: &JsonValue) -> Result<WildDatasetSummary, WildCorpusError> {
    let object = expect_object(value, "summary")?;
    let file_count_u64 = required_u64(object, "summary", "file_count")?;
    let file_count = usize::try_from(file_count_u64)
        .map_err(|_| invalid_field("summary", "file_count", "file_count does not fit in usize"))?;
    let total_bytes = required_u64(object, "summary", "total_bytes")?;
    let by_source_value = required(object, "summary", "by_source")?;
    let by_source_object = expect_object(by_source_value, "summary.by_source")?;
    let mut by_source = BTreeMap::new();
    for (source, count_value) in by_source_object {
        if source.trim().is_empty() {
            return Err(invalid_field(
                "summary.by_source",
                "by_source",
                "source keys must not be empty",
            ));
        }
        let count = json_usize(count_value, "summary.by_source", source)?;
        by_source.insert(source.clone(), count);
    }
    let by_category_value = required(object, "summary", "by_category")?;
    let by_category_object = expect_object(by_category_value, "summary.by_category")?;
    let mut by_category = BTreeMap::new();
    for (category_token, count_value) in by_category_object {
        let category =
            WildCategory::parse(category_token).map_err(|_| WildCorpusError::UnknownCategory {
                context: "summary.by_category".to_owned(),
                category: category_token.clone(),
            })?;
        let count = json_usize(count_value, "summary.by_category", category_token)?;
        if by_category.insert(category, count).is_some() {
            return Err(invalid_field(
                "summary.by_category",
                "by_category",
                "category keys must not normalize to duplicates",
            ));
        }
    }
    Ok(WildDatasetSummary {
        file_count,
        total_bytes,
        by_source,
        by_category,
    })
}

fn parse_redistribution_policy(
    value: &JsonValue,
    context: &str,
) -> Result<WildRedistributionPolicy, WildCorpusError> {
    let token = policy_token(value, context)?;
    WildRedistributionPolicy::parse(&token).map_err(|err| match err {
        WildCorpusError::InvalidField { message, .. } => {
            invalid_field(context, "redistribution", message)
        }
        other => other,
    })
}

fn parse_fetch_policy(
    value: &JsonValue,
    context: &str,
) -> Result<WildFetchPolicy, WildCorpusError> {
    let token = policy_token(value, context)?;
    WildFetchPolicy::parse(&token).map_err(|err| match err {
        WildCorpusError::InvalidField { message, .. } => {
            invalid_field(context, "fetch_policy", message)
        }
        other => other,
    })
}

fn policy_token(value: &JsonValue, context: &str) -> Result<String, WildCorpusError> {
    match value {
        JsonValue::String(text) => {
            if text.trim().is_empty() {
                return Err(invalid_field(
                    context,
                    "policy",
                    "policy token must not be empty",
                ));
            }
            Ok(text.clone())
        }
        JsonValue::Object(object) => {
            for key in ["policy", "status", "mode", "value"] {
                if let Some(token) = object.get(key) {
                    if let Some(text) = token.as_str() {
                        if text.trim().is_empty() {
                            return Err(invalid_field(
                                context,
                                key,
                                "policy token must not be empty",
                            ));
                        }
                        return Ok(text.to_owned());
                    }
                    return Err(invalid_field(context, key, "policy token must be a string"));
                }
            }
            Err(invalid_field(
                context,
                "policy",
                "object policy metadata requires one of policy/status/mode/value",
            ))
        }
        _ => Err(invalid_field(
            context,
            "policy",
            "expected a policy string or object",
        )),
    }
}

fn required<'a>(
    object: &'a JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<&'a JsonValue, WildCorpusError> {
    object
        .get(field)
        .ok_or_else(|| WildCorpusError::MissingField {
            context: context.to_owned(),
            field: field.to_owned(),
        })
}

fn expect_object<'a>(
    value: &'a JsonValue,
    context: &str,
) -> Result<&'a JsonMap<String, JsonValue>, WildCorpusError> {
    value
        .as_object()
        .ok_or_else(|| invalid_field(context, "value", "expected a JSON object"))
}

fn value_as_array<'a>(
    value: &'a JsonValue,
    context: &str,
) -> Result<&'a [JsonValue], WildCorpusError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid_field(context, "value", "expected a JSON array"))
}

fn required_string(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<String, WildCorpusError> {
    let value = required(object, context, field)?;
    let Some(text) = value.as_str() else {
        return Err(invalid_field(context, field, "expected a string"));
    };
    if text.trim().is_empty() {
        return Err(invalid_field(context, field, "must not be empty"));
    }
    Ok(text.to_owned())
}

fn optional_string(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<Option<String>, WildCorpusError> {
    match object.get(field) {
        None => Ok(None),
        Some(value) => {
            let Some(text) = value.as_str() else {
                return Err(invalid_field(context, field, "expected a string"));
            };
            if text.trim().is_empty() {
                return Err(invalid_field(
                    context,
                    field,
                    "must not be empty when present",
                ));
            }
            Ok(Some(text.to_owned()))
        }
    }
}

fn optional_bool(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<Option<bool>, WildCorpusError> {
    match object.get(field) {
        None => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| invalid_field(context, field, "expected a boolean")),
    }
}

fn required_u64(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<u64, WildCorpusError> {
    let value = required(object, context, field)?;
    json_u64(value, context, field)
}

fn optional_u64(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<Option<u64>, WildCorpusError> {
    match object.get(field) {
        None => Ok(None),
        Some(value) => json_u64(value, context, field).map(Some),
    }
}

fn json_u64(value: &JsonValue, context: &str, field: &str) -> Result<u64, WildCorpusError> {
    const MAX_EXACT_INTEGER: u64 = 9_007_199_254_740_992;
    let Some(number) = value.as_number() else {
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer",
        ));
    };
    if let Some(raw) = number.as_u64() {
        if raw <= MAX_EXACT_INTEGER {
            return Ok(raw);
        }
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer within exact JSON range",
        ));
    }
    if let Some(raw) = number.as_i64() {
        if let Ok(raw) = u64::try_from(raw)
            && raw <= MAX_EXACT_INTEGER
        {
            return Ok(raw);
        }
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer within exact JSON range",
        ));
    }
    let Some(raw) = number.as_f64() else {
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer",
        ));
    };
    const MAX_EXACT_INTEGER_F64: f64 = 9_007_199_254_740_992.0;
    if !raw.is_finite() || raw < 0.0 || raw.fract() != 0.0 || raw > MAX_EXACT_INTEGER_F64 {
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer within exact JSON range",
        ));
    }
    Ok(raw as u64)
}

fn json_usize(value: &JsonValue, context: &str, field: &str) -> Result<usize, WildCorpusError> {
    let raw = json_u64(value, context, field)?;
    usize::try_from(raw).map_err(|_| invalid_field(context, field, "integer does not fit in usize"))
}

fn parse_string_array(
    value: &JsonValue,
    context: &str,
    require_non_empty: bool,
) -> Result<Vec<String>, WildCorpusError> {
    let array = value_as_array(value, context)?;
    if require_non_empty && array.is_empty() {
        return Err(invalid_field(
            context,
            "array",
            "must contain at least one non-empty string",
        ));
    }
    let mut strings = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let Some(text) = item.as_str() else {
            return Err(invalid_field(
                &format!("{context}[{index}]"),
                "value",
                "expected a string",
            ));
        };
        if text.trim().is_empty() {
            return Err(invalid_field(
                &format!("{context}[{index}]"),
                "value",
                "string must not be empty",
            ));
        }
        strings.push(text.to_owned());
    }
    Ok(strings)
}

fn invalid_field(context: &str, field: &str, message: impl Into<String>) -> WildCorpusError {
    WildCorpusError::InvalidField {
        context: context.to_owned(),
        field: field.to_owned(),
        message: message.into(),
    }
}

fn is_lowercase_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn validate_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("path is empty".to_owned());
    }
    if path.contains('\0') {
        return Err("path contains NUL".to_owned());
    }
    if path.contains('\\') {
        return Err("path must use forward slashes".to_owned());
    }
    if path.starts_with('/') {
        return Err("path must be relative".to_owned());
    }
    if path.ends_with('/') {
        return Err("path must name a file, not a directory".to_owned());
    }
    for segment in path.split('/') {
        if segment.is_empty() {
            return Err("path contains an empty segment".to_owned());
        }
        if segment == "." || segment == ".." {
            return Err("path contains a traversal segment".to_owned());
        }
        if segment.contains(':') {
            return Err("path contains ':' (drive/URI-like prefix)".to_owned());
        }
        if segment.chars().any(char::is_control) {
            return Err("path contains control characters".to_owned());
        }
    }
    let parsed = Path::new(path);
    if parsed.is_absolute()
        || !parsed
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err("path must consist only of normal relative components".to_owned());
    }
    Ok(())
}

fn has_macro_extension(file_name: &str) -> bool {
    let Some((_, extension)) = file_name.rsplit_once('.') else {
        return false;
    };
    extension.eq_ignore_ascii_case("xlsm")
        || extension.eq_ignore_ascii_case("xltm")
        || extension.eq_ignore_ascii_case("xlsb")
        || extension.eq_ignore_ascii_case("xlam")
}

fn format_map(map: &BTreeMap<String, usize>) -> String {
    let mut out = String::from("{");
    for (index, (key, value)) in map.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!("{key}:{value}"));
    }
    out.push('}');
    out
}

fn format_category_map(map: &BTreeMap<WildCategory, usize>) -> String {
    let mut out = String::from("{");
    for (index, (key, value)) in map.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!("{key}:{value}"));
    }
    out.push('}');
    out
}
