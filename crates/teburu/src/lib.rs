//! Primary Rust facade for Teburu.
//!
//! The facade re-exports the stable APIs of the lossless OOXML, property graph,
//! formula, calculation, function, runtime, VBA, and wire crates and adds thin
//! convenience wrappers with no business logic:
//!
//! - [`workbook::ImportedWorkbook`] — import workbook bytes, inspect
//!   capabilities/fidelity, build graphs, evaluate formulas, emit, parse VBA
//!   projects, and construct runtimes.
//! - [`bundle`] — lossless `WorkbookBundle` export/import as canonical JSON,
//!   NDJSON tables + blobs, or deterministic ZIP; graph-only read-only
//!   projection; blob-verified F0/F1 emission via `teburu-ooxml`.
//! - [`runtime::Runtime`] — high-level runtime wrapper with bytes/document/
//!   restored-bundle construction, manifest JSON helpers, batch inputs,
//!   validation/JSON reports, workflow suspend/resume delegation, error
//!   explanation, and session export/snapshot/summary JSON.
//! - [`vba`] — read-only project inspection and explicit macro invocation.
//!
//! There are no database drivers, storage adapters, filesystem/network
//! dependencies, or ambient UI calls in the facade; runtime and wire crates are
//! `wasm32-unknown-unknown` compatible.
//!
//! # Feature packs
//!
//! The facade exposes additive compile-time feature packs:
//!
//! - `default = ["full-functions", "runtime", "vba"]`;
//! - `full-functions` enables every function family via `family-all`;
//! - per-family features (`logical`, `math`, `statistical`, `text`, `format`,
//!   `date`, `lookup`, `array`, `lambda`, `financial`, `engineering`,
//!   `database`, `cube`, `web`) forward additively to `teburu-calc` and
//!   `teburu-functions`, so trimmed builds such as
//!   `cargo check -p teburu --no-default-features --features logical` compile
//!   only the requested function families;
//! - `runtime` and `vba` are facade capability-pack markers (runtime/VBA crates
//!   are compiled as part of the facade in this slice).
//!
//! # Quick start
//!
//! ```
//! use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
//! use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
//! use teburu::workbook::ImportedWorkbook;
//!
//! let bytes = WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional)
//!     .build()
//!     .expect("fixture workbook");
//! let imported = ImportedWorkbook::from_bytes(&bytes).expect("import");
//! assert!(imported.is_f0_eligible());
//! assert_eq!(imported.emit().expect("emit").bytes, bytes);
//! let graph = imported.graph();
//! assert!(graph.node_count() > 0);
//! ```

#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

pub mod bundle;
pub mod embedding;
pub mod error;
pub mod presentation;
pub mod runtime;
pub mod vba;
pub mod workbook;

pub use teburu_calc;
pub use teburu_core;
pub use teburu_formula;
pub use teburu_functions;
pub use teburu_graph;
pub use teburu_ooxml;
pub use teburu_runtime;
pub use teburu_vba;
pub use teburu_wire;
pub use teburu_wire as wire;

pub use bundle::{
    BundleFormat, bundle_from_document_with_computation, emit_bundle, export_bundle_json,
    export_bundle_json_bytes, export_bundle_json_with_computation, export_bundle_ndjson,
    export_bundle_ndjson_with_computation, export_bundle_zip_bytes,
    export_bundle_zip_bytes_with_computation, import_bundle_json, import_bundle_json_bytes,
    import_bundle_ndjson, import_bundle_zip_bytes,
};
pub use error::FacadeError;
pub use runtime::Runtime;
pub use teburu_wire::bundle::{RestoredBundle, WorkbookBundle};
pub use workbook::{
    ImportedWorkbook, evaluate_document, import_workbook_bytes, import_workbook_bytes_with_limits,
};

/// Commonly used domain types re-exported for convenience.
pub mod prelude {
    pub use crate::{FacadeError, ImportedWorkbook, RestoredBundle, Runtime, WorkbookBundle};
    pub use teburu_core::{
        CellAddr, CellValue, Diagnostic, DiagnosticCategory, DiagnosticLocation, ExcelError,
        Limits, Revision, Severity, Workbook, WorkbookDocument,
    };
    pub use teburu_graph::{GraphValue, WorkbookGraph};
    pub use teburu_runtime::{
        BindingConstraints, BindingManifest, BindingShape, BindingTarget, BindingType,
        InputBinding, InputValue, OutputBinding, OutputValue, RuntimeOptions, ValidationMode,
        ValidationPolicy, ValidationReport, WorkbookRuntime,
    };
}

/// Workspace package version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
