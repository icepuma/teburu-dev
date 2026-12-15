//! Wild-corpus manifest model, loader, and integrity verifier (`teburu.wild-corpus.v1`).
//!
//! Wild fixtures are curated public workbooks used for parser robustness, feature
//! coverage, performance, lossless F1 round-trips, and fail-closed behavior. They are
//! **never** a semantic oracle and their macros are **never** auto-executed. See
//! [`WildCorpus`] and [`WildManifest`] for loading and verification, and the crate-level
//! documentation for the full provenance/security policy.
//!
//! # Security policy
//!
//! - [`automatic_macro_execution_allowed`] always returns `false`; macro-bearing files
//!   are parse/preserve-only for normal test flows.
//! - Adversarial fixtures are quarantined parse-only inputs. Use
//!   [`WildFile::is_adversarial`] / [`WildManifest::adversarial_files`].
//! - Loading and verification only read manifest metadata and raw file bytes for
//!   size/SHA-256 checks. No archive is extracted and no fixture content is executed.
//! - Parsing is strict about schema version, categories, paths, digests, source
//!   references, and summary counts, returning typed [`WildCorpusError`] errors with
//!   context instead of panicking on malformed input.

mod corpus;
mod manifest;
mod screening;

pub use corpus::{WildCorpus, WildCorpusReport, demo_set_1_root, load_demo_set_1};
pub use manifest::{
    WILD_MANIFEST_FILE, WILD_MANIFEST_SCHEMA, WildCategory, WildCategoryParseError,
    WildCorpusError, WildDatasetSummary, WildExcludedSource, WildFetchPolicy, WildFile,
    WildInspection, WildManifest, WildRedistributionPolicy, WildSource,
    automatic_macro_execution_allowed,
};
pub use screening::{
    QUARANTINE_POLICY, QuarantineEntry, SCREENING_CHECKLIST, ScreeningChecklistItem,
    ScreeningSummary, quarantine_entries, quarantine_entry_for, quarantine_policy,
    screening_checklist, screening_summary,
};
