//! Test helpers, synthetic fixture builders, and conformance harnesses for Teburu.
//!
//! `teburu-testkit` is a dev-only workspace crate. It is never a dependency of shipped
//! runtime crates; instead it gives tests, `xtask`, and conformance harnesses a place to
//! load fixtures, build synthetic inputs, and assert against independent expectations.
//!
//! # Wild-corpus support
//!
//! The first slice of this crate provides the `.wild-corpus.v1` manifest model, a
//! strict loader/validator for `fixtures/wild/demo-set-1/`, local integrity checks
//! (byte size, SHA-256, license files, and stray-file detection), and workspace
//! fixture locators.
//!
//! The deferred Excel acceptance pack metadata (M3-30/M8-18) is maintained in
//! [`acceptance`] as machine-readable JSON marked unexecuted / not
//! Excel-validated until a real Excel environment executes it.
//!
//! A wild corpus is a curated robustness/fidelity corpus, **not** a semantic oracle.
//! The loader and verifier in this crate only read manifest metadata and file bytes;
//! they never extract archives, invoke macros, or execute fixture contents.
//!
//! # Security policy
//!
//! - **Never auto-run macros.** Files in the `vba` category (and any file whose
//!   inspection metadata reports a VBA project) are parse/preserve-only unless a
//!   dedicated sandboxed test explicitly invokes them. [`wild::automatic_macro_execution_allowed`]
//!   is permanently `false`.
//! - **Quarantine adversarial fixtures.** Files in the `adversarial` category are
//!   parse-only under strict limits and must never be opened in desktop Excel. Use
//!   [`WildFile::is_adversarial`] and [`wild::WildManifest::adversarial_files`] to
//!   select them for fail-closed tests.
//! - **Untrusted-input safety.** Manifest parsing uses the JSON helpers from
//!   `teburu-wire` (backed by `serde_json`) and returns typed [`WildCorpusError`]
//!   values with context. No path in this crate panics on untrusted data.
//!
//! # Basic-crate policy
//!
//! General-purpose infrastructure is delegated to mature crates rather than
//! hand-rolled implementations. `teburu-wire` owns JSON/NDJSON/Base64 serialization
//! plumbing; this crate consumes its re-exports and helpers instead of duplicating
//! JSON or Base64 code. Integrity hashing uses `teburu-core`'s hash primitive.
//!
//! # Example
//!
//! ```
//! use teburu_testkit::{WildCategory, demo_set_1_root, load_demo_set_1};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let root = demo_set_1_root();
//! assert!(root.join("manifest.json").is_file());
//!
//! let corpus = load_demo_set_1()?;
//! assert_eq!(corpus.dataset, "demo-set-1");
//! assert_eq!(corpus.files().len(), 93);
//! assert_eq!(
//!     corpus.summary.by_category.get(&WildCategory::Demo),
//!     Some(&63)
//! );
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod acceptance;
pub mod scenarios;
pub mod wild;

pub use acceptance::{
    AcceptanceCase, AcceptancePackError, EXCEL_ACCEPTANCE_EXECUTED, EXCEL_ACCEPTANCE_PACK_JSON,
    EXCEL_ACCEPTANCE_PACK_SCHEMA, EXCEL_VALIDATED, ExcelAcceptancePack,
};
pub use scenarios::{ScenarioCell, ScenarioCellContent, ScenarioSpec, scenario, scenarios};
pub use wild::{
    WILD_MANIFEST_FILE, WILD_MANIFEST_SCHEMA, WildCategory, WildCategoryParseError, WildCorpus,
    WildCorpusError, WildCorpusReport, WildDatasetSummary, WildExcludedSource, WildFetchPolicy,
    WildFile, WildInspection, WildManifest, WildRedistributionPolicy, WildSource,
    automatic_macro_execution_allowed, demo_set_1_root, load_demo_set_1,
};
