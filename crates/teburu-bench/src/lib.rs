//! Deterministic benchmark workloads and a lightweight std-time harness for
//! Teburu (M0-26/M1-23/M12-08).
//!
//! The harness intentionally avoids unsafe code (including a counting global
//! allocator): allocation/memory tracking is reported as structural proxies
//! (populated cells/formulas, generated model estimates, encoded artifact
//! sizes) rather than allocator counters. Timings use [`std::time::Instant`]
//! with warmup, multiple samples, and median/min/p95 aggregation. The same
//! workloads are executed by Criterion benches in `benches/criterion_benches.rs`.
//!
//! CLI usage lives in `xtask bench`; see `docs/benchmarks/REPORT.md` and
//! `docs/PERFORMANCE.md`.

#![forbid(unsafe_code)]

mod baseline;
mod bundles;
mod calculation;
mod macros;
mod runtime;
mod workbooks;

pub use baseline::{
    build_baseline, check_report_against_baseline, default_threshold, load_baseline, parse_report,
    serialize_baseline, time_once, write_report,
};
use bundles::{
    prepare_bundle_graph_only, prepare_bundle_json_export, prepare_bundle_json_import,
    prepare_bundle_ndjson_export, prepare_bundle_ndjson_import, prepare_bundle_zip_export,
    prepare_bundle_zip_import, prepare_wire_blob_codec, prepare_wire_json_canonical,
};
use calculation::{
    prepare_array_lambda, prepare_dependency_graph, prepare_dynamic_refs, prepare_formula_bind,
    prepare_formula_parse, prepare_full_recalc, prepare_incremental_edit, prepare_ir_intern,
    prepare_ir_memory, prepare_iterative, prepare_lookup_criteria, prepare_spill,
};

use macros::{
    prepare_vba_call, prepare_vba_compile_program, prepare_vba_input_resume, prepare_vba_loop,
    prepare_vba_parse_project, prepare_vba_range_rw,
};
use runtime::{
    prepare_runtime_input_loop, prepare_runtime_large_model, prepare_runtime_many_sessions,
    prepare_runtime_reset_loop,
};

use workbooks::{
    prepare_emit_f0, prepare_graph_build, prepare_import_table, prepare_large_dense_emit_f0,
    prepare_large_dense_import, prepare_large_dense_patch_emit, prepare_large_dense_xml_scan,
    prepare_large_sparse_import, prepare_patch_emit, prepare_wild_demo,
    prepare_wild_large_import_emit, prepare_wild_large_xml_scan, prepare_xml_scan,
};

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use teburu::bundle::{
    emit_document_default, export_bundle_json, export_bundle_ndjson, export_bundle_zip_bytes,
    export_graph_only_json, import_bundle_json, import_bundle_ndjson, import_bundle_zip_bytes,
};
use teburu::runtime::Runtime;
use teburu::teburu_core::address::CellAddr;
use teburu::teburu_core::document::{CellEdit, WorkbookDocument};
use teburu::teburu_core::package::Package;
use teburu::teburu_core::value::CellValue;
use teburu::teburu_core::{Limits, sha256_hex};
use teburu::teburu_formula::parse_formula;
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputBinding, InputValue, OutputBinding,
};
use teburu::teburu_vba::{
    ExecutionLimits, Interpreter, ParserLimits, PendingInteractionKind, Program,
    RuntimeWorkbookHost, SandboxHost, SessionOutcome, Value as VbaValue, VbaProject, VbaSession,
};
use teburu::teburu_wire::base64;
use teburu::teburu_wire::json::{JsonLimits, JsonValue, parse_str, to_canonical_string};
use teburu::workbook::ImportedWorkbook;
use teburu_testkit::{
    FixtureModule, FormulaFixture, VbaProjectBuilder, chain_formula_workbook, dense_xlsx,
    dynamic_ref_workbook, formula_samples, iterative_workbook, linear_formula_workbook,
    lookup_criteria_workbook, sparse_large_xlsx, sparse_xlsx, spill_workbook, table_xlsx,
    vba_benchmark_module,
};

/// Benchmark report schema identifier.
pub const REPORT_SCHEMA: &str = "teburu.bench.report.v1";
/// Checked-in baseline document schema identifier.
pub const BASELINE_SCHEMA: &str = "teburu.bench.baseline.v1";
/// Workspace package version embedded in reports.
pub const BENCH_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Execution mode: quick smoke workload sizes or full calibration sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    /// Small fast smoke sizes (CI default).
    Quick,
    /// Larger calibration sizes for baseline reports.
    Full,
}

impl RunMode {
    /// Returns the canonical mode token (`quick`/`full`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Full => "full",
        }
    }
}

/// Error produced by the benchmark harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchError {
    /// Human-readable error message.
    pub message: String,
}

impl BenchError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for BenchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for BenchError {}

/// Machine/toolchain metadata captured in reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineInfo {
    /// Operating system family (`std::env::consts::OS`).
    pub os: String,
    /// CPU architecture (`std::env::consts::ARCH`).
    pub arch: String,
    /// Logical CPU count when available.
    pub logical_cpus: usize,
    /// Cargo profile used to build the harness (or `unknown`).
    pub profile: String,
}

impl MachineInfo {
    /// Captures metadata for the current process.
    #[must_use]
    pub fn current() -> Self {
        let logical_cpus = std::thread::available_parallelism().map_or(1, usize::from);
        let profile = if cfg!(debug_assertions) {
            "dev/debug".to_owned()
        } else {
            "release/bench".to_owned()
        };
        Self {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            logical_cpus,
            profile,
        }
    }
}

/// Aggregated timing and size metrics for one workload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkloadResult {
    /// Stable workload identifier.
    pub id: String,
    /// Category grouping.
    pub category: String,
    /// Human-readable description.
    pub description: String,
    /// Logical unit measured (`op`, `formula`, `cell`, `byte`, etc.).
    pub unit: String,
    /// Number of timing samples collected.
    pub samples: usize,
    /// Iterations executed per sample (per-operation timing = elapsed/iterations).
    pub iterations_per_sample: usize,
    /// Median per-operation/unit latency in milliseconds.
    pub median_ms: f64,
    /// Minimum observed per-operation latency in milliseconds.
    pub min_ms: f64,
    /// p95 per-operation latency in milliseconds.
    pub p95_ms: f64,
    /// Mean per-operation latency in milliseconds.
    pub mean_ms: f64,
    /// Input payload bytes processed per operation/unit (0 if not byte-oriented).
    pub input_bytes: u64,
    /// Output payload bytes produced per operation/unit (0 if not byte-oriented).
    pub output_bytes: u64,
    /// Structural memory proxy in bytes (not allocator-measured; documented).
    pub memory_proxy_bytes: u64,
    /// Throughput in MiB/s based on input bytes when non-zero, else output bytes.
    pub throughput_mib_s: f64,
    /// Deterministic sanity digest verified across calls and `--check` baselines.
    pub sanity: String,
    /// Notes/limitations for this workload.
    pub notes: String,
}

/// Complete benchmark run report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchReport {
    /// Report schema identifier.
    pub schema: String,
    /// Workspace package version.
    pub version: String,
    /// Run mode (`quick` or `full`).
    pub mode: RunMode,
    /// Unix timestamp when the run started.
    pub generated_unix_seconds: u64,
    /// Machine/toolchain metadata.
    pub machine: MachineInfo,
    /// Tolerance/noise policy note.
    pub tolerance_policy: String,
    /// Workload results in deterministic catalog order.
    pub workloads: Vec<WorkloadResult>,
}

/// Per-workload regression thresholds stored in the checked-in baseline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkloadThreshold {
    /// Maximum allowed median milliseconds for this mode.
    pub max_median_ms: f64,
    /// Maximum allowed p95 milliseconds for this mode.
    pub max_p95_ms: f64,
}

/// Baseline profile for one run mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineProfile {
    /// Baseline workload results for this mode.
    pub workloads: Vec<WorkloadResult>,
    /// Noise-aware thresholds keyed by workload id.
    pub thresholds: BTreeMap<String, WorkloadThreshold>,
}

/// Checked-in deterministic baseline document (`docs/benchmarks/baseline.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineDocument {
    /// Baseline schema identifier.
    pub schema: String,
    /// Human-readable generation note (date/command/profile); baseline timings
    /// are machine-specific and thresholds are intentionally generous.
    pub generated_at: String,
    /// Version used when capturing the baseline.
    pub version: String,
    /// Reference machine metadata from the baseline run.
    pub machine: MachineInfo,
    /// Noise-aware threshold policy description.
    pub policy: String,
    /// Baseline profiles keyed by `quick`/`full`.
    pub profiles: BTreeMap<String, BaselineProfile>,
}

/// Catalog metadata for one workload (available without running it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadInfo {
    /// Stable workload identifier.
    pub id: String,
    /// Category grouping.
    pub category: String,
    /// Human-readable description.
    pub description: String,
    /// Logical unit measured.
    pub unit: String,
}

type StepFn = Box<dyn FnMut() -> Result<u64, String>>;

struct Prepared {
    step: StepFn,
    input_bytes: u64,
    output_bytes: u64,
    memory_proxy_bytes: u64,
    notes: String,
}

struct WorkloadSpec {
    id: &'static str,
    category: &'static str,
    description: &'static str,
    unit: &'static str,
    samples_quick: usize,
    samples_full: usize,
    iterations_quick: usize,
    iterations_full: usize,
    prepare: fn(bool) -> Result<Prepared, String>,
}

fn catalog() -> Vec<WorkloadSpec> {
    vec![
        WorkloadSpec {
            id: "ooxml.import_dense",
            category: "ooxml",
            description: "Import deterministic dense synthetic .xlsx (package + semantic model)",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_import_dense,
        },
        WorkloadSpec {
            id: "ooxml.import_sparse",
            category: "ooxml",
            description: "Import extreme sparse synthetic .xlsx (A1 + XFD1048576)",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 5,
            iterations_full: 5,
            prepare: prepare_import_sparse,
        },
        WorkloadSpec {
            id: "ooxml.import_table",
            category: "ooxml",
            description: "Import synthetic table/name-bearing .xlsx",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_import_table,
        },
        WorkloadSpec {
            id: "ooxml.graph_build",
            category: "ooxml",
            description: "Project imported dense workbook into deterministic property graph",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_graph_build,
        },
        WorkloadSpec {
            id: "ooxml.emit_f0",
            category: "ooxml",
            description: "F0 pristine byte-identical emission of imported workbook",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 5,
            iterations_full: 5,
            prepare: prepare_emit_f0,
        },
        WorkloadSpec {
            id: "ooxml.patch_emit",
            category: "ooxml",
            description: "Lossless patched emission after a scalar cell edit",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_patch_emit,
        },
        WorkloadSpec {
            id: "ooxml.xml_scan",
            category: "ooxml",
            description: "Tokenize worksheet XML payload with own lossless XML scanner",
            unit: "worksheet-xml",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 5,
            iterations_full: 5,
            prepare: prepare_xml_scan,
        },
        WorkloadSpec {
            id: "ooxml.large_dense_import",
            category: "ooxml",
            description: "Import large dense synthetic .xlsx (2,500 / 10,000 cells)",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 2,
            iterations_full: 1,
            prepare: prepare_large_dense_import,
        },
        WorkloadSpec {
            id: "ooxml.large_sparse_import",
            category: "ooxml",
            description: "Import large sparse synthetic .xlsx over huge declared dimensions",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 3,
            iterations_full: 1,
            prepare: prepare_large_sparse_import,
        },
        WorkloadSpec {
            id: "ooxml.large_dense_xml_scan",
            category: "ooxml",
            description: "Tokenize worksheet XML payload of large dense synthetic workbook",
            unit: "worksheet-xml",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 3,
            iterations_full: 1,
            prepare: prepare_large_dense_xml_scan,
        },
        WorkloadSpec {
            id: "ooxml.large_dense_emit_f0",
            category: "ooxml",
            description: "F0 pristine byte-identical emission of large dense workbook",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 3,
            iterations_full: 1,
            prepare: prepare_large_dense_emit_f0,
        },
        WorkloadSpec {
            id: "ooxml.large_dense_patch_emit",
            category: "ooxml",
            description: "Lossless patched emission of large dense workbook after scalar edit",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 2,
            iterations_full: 1,
            prepare: prepare_large_dense_patch_emit,
        },
        WorkloadSpec {
            id: "wild.demo_import_graph_emit",
            category: "wild",
            description: "Parse-only import + graph + F0 emit over wild demo-set-1 demo fixtures",
            unit: "corpus",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 1,
            iterations_full: 1,
            prepare: prepare_wild_demo,
        },
        WorkloadSpec {
            id: "wild.large_demo_import_emit",
            category: "wild",
            description: "Parse-only import + graph + F0 emit over largest wild demo-set-1 fixtures",
            unit: "corpus",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 1,
            iterations_full: 1,
            prepare: prepare_wild_large_import_emit,
        },
        WorkloadSpec {
            id: "wild.large_demo_xml_scan",
            category: "wild",
            description: "Tokenize worksheet XML from largest wild demo-set-1 fixtures",
            unit: "corpus",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 1,
            iterations_full: 1,
            prepare: prepare_wild_large_xml_scan,
        },
        WorkloadSpec {
            id: "formula.parse",
            category: "formula",
            description: "Parse representative Excel formula texts into AST",
            unit: "formula",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 4,
            iterations_full: 12,
            prepare: prepare_formula_parse,
        },
        WorkloadSpec {
            id: "formula.bind_ir",
            category: "formula",
            description: "Bind dense formula sheet into resolved/bound IR",
            unit: "formula",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_formula_bind,
        },
        WorkloadSpec {
            id: "formula.ir_memory",
            category: "formula",
            description: "Bind dense formula sheet and measure bound IR structural memory",
            unit: "formula",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_ir_memory,
        },
        WorkloadSpec {
            id: "formula.ir_intern",
            category: "formula",
            description: "Extract and intern reference/function keys from bound formula IR",
            unit: "formula",
            samples_quick: 5,
            samples_full: 5,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_ir_intern,
        },
        WorkloadSpec {
            id: "calc.dependency_graph",
            category: "calc",
            description: "Build calc dependency graph/hyperedges for a deep formula chain",
            unit: "formula",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_dependency_graph,
        },
        WorkloadSpec {
            id: "calc.full_recalc_dag",
            category: "calc",
            description: "Full recalculation of a linear formula DAG",
            unit: "formula",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_full_recalc,
        },
        WorkloadSpec {
            id: "calc.lookup_criteria",
            category: "calc",
            description: "Lookup/criteria-heavy sheet evaluation (XLOOKUP/MATCH/SUMIF/COUNTIF/SUMIFS)",
            unit: "formula",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_lookup_criteria,
        },
        WorkloadSpec {
            id: "calc.spill",
            category: "calc",
            description: "Dynamic-array spill materialization (SEQUENCE)",
            unit: "cell",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_spill,
        },
        WorkloadSpec {
            id: "calc.iterative",
            category: "calc",
            description: "Iterative circular calculation convergence",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_iterative,
        },
        WorkloadSpec {
            id: "calc.dynamic_refs",
            category: "calc",
            description: "Dynamic reference resolution (INDIRECT/OFFSET) evaluation",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_dynamic_refs,
        },
        WorkloadSpec {
            id: "calc.array_lambda",
            category: "calc",
            description: "Array/lambda workload (SUM(MAP(SEQUENCE(..), LAMBDA(..))))",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_array_lambda,
        },
        WorkloadSpec {
            id: "calc.incremental_single_edit",
            category: "calc",
            description: "Incremental recalc after single input edit on dense formula sheet",
            unit: "edit",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_incremental_edit,
        },
        WorkloadSpec {
            id: "runtime.input_loop",
            category: "runtime",
            description: "Warm runtime set_input -> recalc -> read_output loop on a dependency chain",
            unit: "flow",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 5,
            iterations_full: 5,
            prepare: prepare_runtime_input_loop,
        },
        WorkloadSpec {
            id: "runtime.large_model",
            category: "runtime",
            description: "Warm runtime set_input -> recalc -> read_output on a large formula sheet",
            unit: "flow",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 5,
            iterations_full: 3,
            prepare: prepare_runtime_large_model,
        },
        WorkloadSpec {
            id: "runtime.reset_loop",
            category: "runtime",
            description: "Runtime set_input -> recalc -> read_output -> reset loop",
            unit: "flow",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 5,
            iterations_full: 5,
            prepare: prepare_runtime_reset_loop,
        },
        WorkloadSpec {
            id: "runtime.many_sessions",
            category: "runtime",
            description: "Create many runtime sessions from .xlsx, run one input flow each",
            unit: "session",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 1,
            iterations_full: 1,
            prepare: prepare_runtime_many_sessions,
        },
        WorkloadSpec {
            id: "bundle.json_export",
            category: "bundle",
            description: "Canonical single-file JSON bundle export (with blobs/graph)",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_bundle_json_export,
        },
        WorkloadSpec {
            id: "bundle.json_import",
            category: "bundle",
            description: "Canonical single-file JSON bundle import + restore",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_bundle_json_import,
        },
        WorkloadSpec {
            id: "bundle.ndjson_export",
            category: "bundle",
            description: "Streaming NDJSON tables + raw blob map export",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_bundle_ndjson_export,
        },
        WorkloadSpec {
            id: "bundle.ndjson_import",
            category: "bundle",
            description: "Streaming NDJSON tables + raw blob map import + restore",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_bundle_ndjson_import,
        },
        WorkloadSpec {
            id: "bundle.zip_export",
            category: "bundle",
            description: "Deterministic ZIP container bundle export",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_bundle_zip_export,
        },
        WorkloadSpec {
            id: "bundle.zip_import",
            category: "bundle",
            description: "Deterministic ZIP container bundle import + restore",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_bundle_zip_import,
        },
        WorkloadSpec {
            id: "bundle.graph_only_export",
            category: "bundle",
            description: "Graph-only read-only projection bundle export (JSON)",
            unit: "workbook",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_bundle_graph_only,
        },
        WorkloadSpec {
            id: "wire.blob_codec",
            category: "bundle",
            description: "Large blob Base64 encode/decode + SHA-256 content addressing",
            unit: "blob",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_wire_blob_codec,
        },
        WorkloadSpec {
            id: "wire.json_canonical",
            category: "bundle",
            description: "Parse + canonical re-encode of a synthetic JSON document",
            unit: "document",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_wire_json_canonical,
        },
        WorkloadSpec {
            id: "vba.parse_project",
            category: "vba",
            description: "Parse CFB/MS-OVBA vbaProject.bin with synthetic modules",
            unit: "project",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_vba_parse_project,
        },
        WorkloadSpec {
            id: "vba.compile_program",
            category: "vba",
            description: "Compile parsed VBA modules into a Program",
            unit: "project",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_vba_compile_program,
        },
        WorkloadSpec {
            id: "vba.call",
            category: "vba",
            description: "VBA procedure call (Add(2, 3)) through interpreter",
            unit: "call",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 5,
            iterations_full: 5,
            prepare: prepare_vba_call,
        },
        WorkloadSpec {
            id: "vba.loop",
            category: "vba",
            description: "VBA arithmetic loop under deterministic fuel metering",
            unit: "loop",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 2,
            iterations_full: 2,
            prepare: prepare_vba_loop,
        },
        WorkloadSpec {
            id: "vba.range_read_write",
            category: "vba",
            description: "VBA Range(\"A1\").Value write loop through runtime workbook host",
            unit: "range-loop",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 1,
            iterations_full: 1,
            prepare: prepare_vba_range_rw,
        },
        WorkloadSpec {
            id: "vba.input_resume",
            category: "vba",
            description: "VBA InputBox suspend -> provide_input -> resume completion",
            unit: "resume",
            samples_quick: 5,
            samples_full: 7,
            iterations_quick: 3,
            iterations_full: 3,
            prepare: prepare_vba_input_resume,
        },
    ]
}

/// Lists all benchmark workloads without running them.
#[must_use]
pub fn workload_catalog() -> Vec<WorkloadInfo> {
    catalog()
        .into_iter()
        .map(|spec| WorkloadInfo {
            id: spec.id.to_owned(),
            category: spec.category.to_owned(),
            description: spec.description.to_owned(),
            unit: spec.unit.to_owned(),
        })
        .collect()
}

/// Runs the benchmark suite in `mode`, optionally filtering workload IDs by
/// substring.
///
/// # Errors
///
/// Returns [`BenchError`] if a workload fails setup/sanity checks or no
/// workload matches the filter.
pub fn run_benchmarks(mode: RunMode, filter: Option<&str>) -> Result<BenchReport, BenchError> {
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let mut results = Vec::new();
    for spec in catalog() {
        if let Some(filter) = filter
            && !spec.id.contains(filter)
            && !spec.category.contains(filter)
        {
            continue;
        }
        results.push(run_workload(&spec, mode)?);
    }
    if results.is_empty() {
        return Err(BenchError::new("no benchmark workload matched the filter"));
    }
    Ok(BenchReport {
        schema: REPORT_SCHEMA.to_owned(),
        version: BENCH_VERSION.to_owned(),
        mode,
        generated_unix_seconds: started,
        machine: MachineInfo::current(),
        tolerance_policy: "Timings are machine/profile-specific; --check verifies deterministic sanity digests and generous noise-aware thresholds stored in docs/benchmarks/baseline.json (no tight CI timing gate).".to_owned(),
        workloads: results,
    })
}

fn run_workload(spec: &WorkloadSpec, mode: RunMode) -> Result<WorkloadResult, BenchError> {
    let quick = mode == RunMode::Quick;
    let samples = if quick {
        spec.samples_quick
    } else {
        spec.samples_full
    };
    let iterations = if quick {
        spec.iterations_quick
    } else {
        spec.iterations_full
    };
    let mut prepared = (spec.prepare)(quick)
        .map_err(|message| BenchError::new(format!("{}: {message}", spec.id)))?;
    let warmup_sanity = (prepared.step)()
        .map_err(|message| BenchError::new(format!("{} warmup: {message}", spec.id)))?;
    let mut elapsed_samples: Vec<f64> = Vec::with_capacity(samples);
    for sample in 0..samples {
        let start = Instant::now();
        for _ in 0..iterations {
            let digest = (prepared.step)().map_err(|message| {
                BenchError::new(format!("{} sample {sample}: {message}", spec.id))
            })?;
            if digest != warmup_sanity {
                return Err(BenchError::new(format!(
                    "{}: non-deterministic sanity digest {digest} != {warmup_sanity}",
                    spec.id
                )));
            }
            black_box(digest);
        }
        let elapsed = start.elapsed();
        elapsed_samples.push(elapsed.as_secs_f64() * 1000.0 / iterations as f64);
    }
    elapsed_samples.sort_by(f64::total_cmp);
    let min_ms = elapsed_samples.first().copied().unwrap_or(0.0);
    let median_ms = percentile(&elapsed_samples, 0.5);
    let p95_ms = percentile(&elapsed_samples, 0.95);
    let mean_ms = elapsed_samples.iter().sum::<f64>() / elapsed_samples.len().max(1) as f64;
    let bytes = if prepared.input_bytes > 0 {
        prepared.input_bytes
    } else {
        prepared.output_bytes
    };
    let throughput_mib_s = if median_ms > 0.0 && bytes > 0 {
        (bytes as f64 / (1024.0 * 1024.0)) / (median_ms / 1000.0)
    } else {
        0.0
    };
    Ok(WorkloadResult {
        id: spec.id.to_owned(),
        category: spec.category.to_owned(),
        description: spec.description.to_owned(),
        unit: spec.unit.to_owned(),
        samples,
        iterations_per_sample: iterations,
        median_ms,
        min_ms,
        p95_ms,
        mean_ms,
        input_bytes: prepared.input_bytes,
        output_bytes: prepared.output_bytes,
        memory_proxy_bytes: prepared.memory_proxy_bytes,
        throughput_mib_s,
        sanity: format!("{warmup_sanity:016x}"),
        notes: prepared.notes.clone(),
    })
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f64 * fraction).ceil() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn model_memory_bytes(workbook: &teburu::teburu_core::workbook::Workbook) -> u64 {
    workbook
        .sheets()
        .iter()
        .map(|sheet| sheet.data().memory_estimate_bytes() as u64)
        .sum()
}

fn mix_bytes(seed: u64, bytes: &[u8]) -> u64 {
    let mut hash = seed ^ 0xcbf2_9ce4_8422_2325;
    for byte in bytes.iter().step_by(4093) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn prepare_import_dense(quick: bool) -> Result<Prepared, String> {
    let dataset = if quick {
        dense_xlsx(24, 8)
    } else {
        dense_xlsx(140, 10)
    }
    .map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let cells = dataset.cells as u64;
    let measure =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(measure.workbook());
    let bytes = dataset.bytes;
    Ok(Prepared {
        step: Box::new(move || {
            let imported =
                ImportedWorkbook::from_bytes(&bytes).map_err(|error| error.to_string())?;
            let value = imported.workbook().cell_count();
            Ok(cells ^ value ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!("cells={cells}; memory proxy = SheetData::memory_estimate_bytes sum"),
    })
}

fn prepare_import_sparse(quick: bool) -> Result<Prepared, String> {
    let _ = quick;
    let dataset = sparse_xlsx().map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let measure =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(measure.workbook());
    let bytes = dataset.bytes;
    Ok(Prepared {
        step: Box::new(move || {
            let imported = ImportedWorkbook::from_bytes(&bytes).map_err(|error| error.to_string())?;
            Ok(imported.workbook().cell_count() ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: "2 populated cells at extreme bounds; memory proxy = SheetData::memory_estimate_bytes sum".to_owned(),
    })
}
