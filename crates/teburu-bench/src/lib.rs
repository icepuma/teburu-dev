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
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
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
    elapsed_samples.sort_by(|a, b| a.total_cmp(b));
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

fn prepare_import_table(quick: bool) -> Result<Prepared, String> {
    let rows = if quick { 20 } else { 120 };
    let dataset = table_xlsx(rows).map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let measure =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(measure.workbook());
    let bytes = dataset.bytes;
    let cells = dataset.cells as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let imported = ImportedWorkbook::from_bytes(&bytes).map_err(|error| error.to_string())?;
            Ok(imported.workbook().cell_count() ^ cells ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: "includes defined name + structured table; memory proxy = SheetData::memory_estimate_bytes sum".to_owned(),
    })
}

fn prepare_graph_build(quick: bool) -> Result<Prepared, String> {
    let dataset = if quick {
        dense_xlsx(24, 8)
    } else {
        dense_xlsx(110, 10)
    }
    .map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    Ok(Prepared {
        step: Box::new(move || {
            let graph = imported.graph();
            Ok(graph.node_count() as u64 * 1_000_003 + graph.edge_count() as u64)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: "graph build excludes package import".to_owned(),
    })
}

fn prepare_emit_f0(quick: bool) -> Result<Prepared, String> {
    let dataset = if quick {
        dense_xlsx(24, 8)
    } else {
        dense_xlsx(110, 10)
    }
    .map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let expected_len = input_bytes;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    Ok(Prepared {
        step: Box::new(move || {
            let emitted = imported.emit().map_err(|error| error.to_string())?;
            if !emitted.report.f0_byte_identical || emitted.bytes.len() as u64 != expected_len {
                return Err("F0 emission was not byte-identical".to_owned());
            }
            Ok(emitted.bytes.len() as u64)
        }),
        input_bytes,
        output_bytes: expected_len,
        memory_proxy_bytes: memory,
        notes: "O(1) pass-through path; memory proxy = SheetData::memory_estimate_bytes sum"
            .to_owned(),
    })
}

fn prepare_patch_emit(quick: bool) -> Result<Prepared, String> {
    let dataset = if quick {
        dense_xlsx(24, 8)
    } else {
        dense_xlsx(110, 10)
    }
    .map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    let mut document = imported.into_document();
    let sheet_id = document
        .workbook()
        .sheet_by_name("Sheet1")
        .ok_or_else(|| "Sheet1 missing".to_owned())?
        .id()
        .clone();
    document
        .apply_a1_edit(
            &sheet_id,
            "A1",
            CellEdit::SetValue(CellValue::number(123_456.0).map_err(|error| error.to_string())?),
        )
        .map_err(|error| error.to_string())?;
    let document = std::sync::Arc::new(document);
    Ok(Prepared {
        step: Box::new(move || {
            let emitted = emit_document_default(&document).map_err(|error| error.to_string())?;
            if emitted.report.f0_byte_identical {
                return Err("edited emission unexpectedly reported F0".to_owned());
            }
            Ok(emitted.bytes.len() as u64)
        }),
        input_bytes,
        output_bytes: input_bytes,
        memory_proxy_bytes: memory,
        notes: "document clone/edit occurs in setup; timed step is surgical patch+emit".to_owned(),
    })
}

fn prepare_xml_scan(quick: bool) -> Result<Prepared, String> {
    let dataset = if quick {
        dense_xlsx(24, 8)
    } else {
        dense_xlsx(110, 10)
    }
    .map_err(|error| error.to_string())?;
    let package = teburu::teburu_ooxml::read_package(&dataset.bytes, &Limits::default())
        .map_err(|error| error.to_string())?;
    let core_package = package.into_package();
    let part = core_package
        .part_by_name("xl/worksheets/sheet1.xml")
        .ok_or_else(|| "worksheet part missing".to_owned())?;
    let xml = std::sync::Arc::new(part.payload().to_vec());
    let input_bytes = xml.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let tokens = teburu::teburu_ooxml::validate::tokenize_xml(&xml)
                .map_err(|error| error.to_string())?;
            Ok(((tokens.len() as u64) << 32) ^ input_bytes ^ 0x51)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes * 3,
        notes: "lossless XML token scanner; memory proxy ~ token/span estimate 3x input".to_owned(),
    })
}

fn large_dense_dataset(quick: bool) -> Result<teburu_testkit::Dataset, String> {
    let dataset = if quick {
        dense_xlsx(250, 10)
    } else {
        dense_xlsx(1000, 10)
    };
    dataset.map_err(|error| error.to_string())
}

fn prepare_large_dense_import(quick: bool) -> Result<Prepared, String> {
    let dataset = large_dense_dataset(quick)?;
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
            Ok(cells ^ imported.workbook().cell_count() ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!(
            "cells={cells}; archive={input_bytes} bytes; memory proxy = SheetData::memory_estimate_bytes sum"
        ),
    })
}

fn prepare_large_sparse_import(quick: bool) -> Result<Prepared, String> {
    let requested = if quick { 256 } else { 2048 };
    let dataset = sparse_large_xlsx(requested).map_err(|error| error.to_string())?;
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
            Ok(cells ^ imported.workbook().cell_count() ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!(
            "cells={cells}; scattered over XFD1048576 bounds; archive={input_bytes} bytes; memory proxy = SheetData::memory_estimate_bytes sum"
        ),
    })
}

fn prepare_large_dense_xml_scan(quick: bool) -> Result<Prepared, String> {
    let dataset = large_dense_dataset(quick)?;
    let archive_bytes = dataset.bytes.len() as u64;
    let package = teburu::teburu_ooxml::read_package(&dataset.bytes, &Limits::default())
        .map_err(|error| error.to_string())?;
    let core_package = package.into_package();
    let part = core_package
        .part_by_name("xl/worksheets/sheet1.xml")
        .ok_or_else(|| "worksheet part missing".to_owned())?;
    let xml = std::sync::Arc::new(part.payload().to_vec());
    let input_bytes = xml.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let tokens = teburu::teburu_ooxml::validate::tokenize_xml(&xml)
                .map_err(|error| error.to_string())?;
            Ok(((tokens.len() as u64) << 32) ^ input_bytes ^ 0x51)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes.saturating_mul(3),
        notes: format!(
            "worksheet XML={input_bytes} bytes from {archive_bytes}-byte archive; memory proxy ~ token/span estimate 3x input"
        ),
    })
}

fn prepare_large_dense_emit_f0(quick: bool) -> Result<Prepared, String> {
    let dataset = large_dense_dataset(quick)?;
    let input_bytes = dataset.bytes.len() as u64;
    let expected_len = input_bytes;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    Ok(Prepared {
        step: Box::new(move || {
            let emitted = imported.emit().map_err(|error| error.to_string())?;
            if !emitted.report.f0_byte_identical || emitted.bytes.len() as u64 != expected_len {
                return Err("large F0 emission was not byte-identical".to_owned());
            }
            Ok(emitted.bytes.len() as u64)
        }),
        input_bytes,
        output_bytes: expected_len,
        memory_proxy_bytes: memory,
        notes: format!(
            "O(1) pass-through path; archive={input_bytes} bytes; memory proxy = SheetData::memory_estimate_bytes sum"
        ),
    })
}

fn prepare_large_dense_patch_emit(quick: bool) -> Result<Prepared, String> {
    let dataset = large_dense_dataset(quick)?;
    let input_bytes = dataset.bytes.len() as u64;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    let mut document = imported.into_document();
    let sheet_id = document
        .workbook()
        .sheet_by_name("Sheet1")
        .ok_or_else(|| "Sheet1 missing".to_owned())?
        .id()
        .clone();
    document
        .apply_a1_edit(
            &sheet_id,
            "A1",
            CellEdit::SetValue(CellValue::number(123_456.0).map_err(|error| error.to_string())?),
        )
        .map_err(|error| error.to_string())?;
    let document = std::sync::Arc::new(document);
    Ok(Prepared {
        step: Box::new(move || {
            let emitted = emit_document_default(&document).map_err(|error| error.to_string())?;
            if emitted.report.f0_byte_identical {
                return Err("edited large emission unexpectedly reported F0".to_owned());
            }
            Ok(emitted.bytes.len() as u64)
        }),
        input_bytes,
        output_bytes: input_bytes,
        memory_proxy_bytes: memory,
        notes: format!(
            "surgical patch+emit; archive={input_bytes} bytes; memory proxy = SheetData::memory_estimate_bytes sum"
        ),
    })
}

fn large_wild_files(quick: bool) -> Result<Vec<Vec<u8>>, String> {
    let corpus = teburu_testkit::load_demo_set_1().map_err(|error| error.to_string())?;
    let limit = if quick { 3 } else { 8 };
    let mut metadata: Vec<_> = corpus
        .files()
        .iter()
        .filter(|file| file.category.is_demo())
        .collect();
    metadata.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.local_path.cmp(&right.local_path))
    });
    let mut files = Vec::new();
    for file in metadata.into_iter().take(limit) {
        let path = corpus.root().join(&file.local_path);
        let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        files.push(bytes);
    }
    Ok(files)
}

fn prepare_wild_large_import_emit(quick: bool) -> Result<Prepared, String> {
    let files = large_wild_files(quick)?;
    let total_bytes: u64 = files.iter().map(|bytes| bytes.len() as u64).sum();
    let file_count = files.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let mut ok_graph = 0u64;
            let mut ok_emit = 0u64;
            let mut failed = 0u64;
            let mut digest = 0u64;
            for bytes in &files {
                match ImportedWorkbook::from_bytes(bytes) {
                    Ok(imported) => {
                        let graph = imported.graph();
                        digest ^= (graph.node_count() as u64)
                            .wrapping_mul(1_000_003)
                            .wrapping_add(graph.edge_count() as u64);
                        ok_graph += 1;
                        if let Ok(emitted) = imported.emit()
                            && emitted.report.f0_byte_identical
                        {
                            ok_emit += 1;
                        }
                    }
                    Err(_) => {
                        failed += 1;
                        digest ^= 0x9e37_79b9;
                    }
                }
            }
            Ok(digest ^ (ok_graph << 40) ^ (ok_emit << 20) ^ failed ^ file_count)
        }),
        input_bytes: total_bytes,
        output_bytes: total_bytes,
        memory_proxy_bytes: total_bytes,
        notes: format!(
            "parse-only, no macro execution; {file_count} largest demo fixtures; memory proxy = input bytes"
        ),
    })
}

fn prepare_wild_large_xml_scan(quick: bool) -> Result<Prepared, String> {
    let files = large_wild_files(quick)?;
    let mut worksheets = Vec::new();
    for bytes in &files {
        let Ok(package) = teburu::teburu_ooxml::read_package(bytes, &Limits::default()) else {
            continue;
        };
        for part in package.package().parts() {
            let name = part.name().as_str();
            if name.starts_with("xl/worksheets/") && name.ends_with(".xml") {
                worksheets.push(std::sync::Arc::new(part.payload().to_vec()));
            }
        }
    }
    if worksheets.is_empty() {
        return Err("no worksheet XML parts in wild fixtures".to_owned());
    }
    let input_bytes: u64 = worksheets.iter().map(|xml| xml.len() as u64).sum();
    let worksheet_count = worksheets.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let mut digest = worksheet_count;
            for xml in &worksheets {
                let tokens = teburu::teburu_ooxml::validate::tokenize_xml(xml)
                    .map_err(|error| error.to_string())?;
                digest ^= ((tokens.len() as u64) << 32) ^ (xml.len() as u64);
            }
            Ok(digest)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes.saturating_mul(3),
        notes: format!(
            "lossless XML token scanner over {worksheet_count} wild worksheet parts; memory proxy ~ 3x input"
        ),
    })
}

fn prepare_wild_demo(quick: bool) -> Result<Prepared, String> {
    let corpus = teburu_testkit::load_demo_set_1().map_err(|error| error.to_string())?;
    let mut files = Vec::new();
    let limit = if quick { 8 } else { 24 };
    for file in corpus
        .files()
        .iter()
        .filter(|file| file.category.is_demo() && file.bytes <= 64 * 1024)
    {
        if files.len() >= limit {
            break;
        }
        let path = corpus.root().join(&file.local_path);
        let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        files.push(bytes);
    }
    let total_bytes: u64 = files.iter().map(|bytes| bytes.len() as u64).sum();
    let file_count = files.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let mut ok_graph = 0u64;
            let mut ok_emit = 0u64;
            let mut failed = 0u64;
            let mut digest = 0u64;
            for bytes in &files {
                match ImportedWorkbook::from_bytes(bytes) {
                    Ok(imported) => {
                        let graph = imported.graph();
                        digest ^= (graph.node_count() as u64)
                            .wrapping_mul(1_000_003)
                            .wrapping_add(graph.edge_count() as u64);
                        ok_graph += 1;
                        if let Ok(emitted) = imported.emit()
                            && emitted.report.f0_byte_identical
                        {
                            ok_emit += 1;
                        }
                    }
                    Err(_) => {
                        failed += 1;
                        digest ^= 0x9e37_79b9;
                    }
                }
            }
            Ok(digest ^ (ok_graph << 40) ^ (ok_emit << 20) ^ failed ^ file_count)
        }),
        input_bytes: total_bytes,
        output_bytes: total_bytes,
        memory_proxy_bytes: total_bytes,
        notes: format!(
            "parse-only, no macro execution; {file_count} demo fixtures; memory proxy = input bytes"
        ),
    })
}

fn prepare_formula_parse(quick: bool) -> Result<Prepared, String> {
    let samples = formula_samples();
    let input_bytes: u64 = samples
        .iter()
        .map(|formula| formula.len() as u64)
        .sum::<u64>();
    let _ = quick;
    Ok(Prepared {
        step: Box::new(move || {
            let mut nodes = 0u64;
            for formula in samples {
                let parsed = parse_formula(formula).map_err(|error| error.to_string())?;
                nodes ^= (parsed.raw().len() as u64).wrapping_mul(31);
            }
            Ok(nodes ^ samples.len() as u64)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes,
        notes: "parsed formula raw-length digest; AST memory proxy documented in report".to_owned(),
    })
}

fn prepare_formula_bind(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 300 } else { 1800 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let workbook_cells: u64 = workbook
        .sheets()
        .iter()
        .map(|sheet| sheet.data().memory_estimate_bytes() as u64)
        .sum();
    let bound_formula_size = std::mem::size_of::<teburu::teburu_calc::BoundFormula>() as u64;
    let memory = workbook_cells + count as u64 * bound_formula_size;
    let options = teburu::teburu_calc::BindOptions::new();
    Ok(Prepared {
        step: Box::new(move || {
            let bound = teburu::teburu_calc::bind_workbook(&workbook, &options);
            Ok(bound.len() as u64 ^ (bound.diagnostics.len() as u64) << 32)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!(
            "formulas={count}; size_of(BoundFormula)={bound_formula_size}; structural memory proxy"
        ),
    })
}

fn prepare_ir_memory(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 300 } else { 1800 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let options = teburu::teburu_calc::BindOptions::new();
    let measure = teburu::teburu_calc::bind_workbook(&workbook, &options);
    let ir_memory: u64 = measure
        .bound_formulas()
        .map(|formula| formula.memory_estimate_bytes() as u64)
        .sum();
    let bound_count = measure.len() as u64;
    let bound_formula_size = std::mem::size_of::<teburu::teburu_calc::BoundFormula>() as u64;
    let average = ir_memory / bound_count.max(1);
    Ok(Prepared {
        step: Box::new(move || {
            let bound = teburu::teburu_calc::bind_workbook(&workbook, &options);
            let memory: u64 = bound
                .bound_formulas()
                .map(|formula| formula.memory_estimate_bytes() as u64)
                .sum();
            if bound.len() as u64 != bound_count || memory != ir_memory {
                return Err("IR memory estimate was not deterministic".to_owned());
            }
            Ok(memory ^ (bound.len() as u64))
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: ir_memory,
        notes: format!(
            "formulas={bound_count}; size_of(BoundFormula)={bound_formula_size}; memory_estimate_bytes sum={ir_memory}; avg={average} B/formula"
        ),
    })
}

fn collect_intern_keys(expr: &teburu::teburu_calc::ir::BoundExpr, out: &mut Vec<String>) {
    use teburu::teburu_calc::ir::{BoundExprKind, CallTarget};
    match &expr.kind {
        BoundExprKind::Reference(reference) => {
            out.push(format!("ref:{:?}", reference.bounds));
        }
        BoundExprKind::Name(name) => {
            out.push(format!("name:{}", name.raw));
        }
        BoundExprKind::StructuredReference(reference) => {
            out.push(format!("struct:{}", reference.reference));
        }
        BoundExprKind::Unary { op, operand } => {
            out.push(format!("unary:{op:?}"));
            collect_intern_keys(operand, out);
        }
        BoundExprKind::Percent(operand) | BoundExprKind::ImplicitIntersection(operand) => {
            collect_intern_keys(operand, out);
        }
        BoundExprKind::Binary { op, left, right } => {
            out.push(format!("binary:{op:?}"));
            collect_intern_keys(left, out);
            collect_intern_keys(right, out);
        }
        BoundExprKind::Call {
            callee,
            target,
            args,
        } => {
            if let CallTarget::Function(symbol) = target {
                out.push(format!("fn:{}", symbol.canonical_name));
            }
            if let Some(callee) = callee {
                collect_intern_keys(callee, out);
            }
            for arg in args {
                collect_intern_keys(arg, out);
            }
        }
        BoundExprKind::Array(array) => {
            for row in &array.rows {
                for item in row {
                    collect_intern_keys(item, out);
                }
            }
        }
        BoundExprKind::Spill { operand, .. } => collect_intern_keys(operand, out),
        BoundExprKind::Let { bindings, body } => {
            for binding in bindings {
                collect_intern_keys(&binding.value, out);
            }
            collect_intern_keys(body, out);
        }
        BoundExprKind::Lambda { body, .. } => collect_intern_keys(body, out),
        BoundExprKind::Number(_)
        | BoundExprKind::Text(_)
        | BoundExprKind::Boolean(_)
        | BoundExprKind::Error(_)
        | BoundExprKind::LocalRef(_)
        | BoundExprKind::Missing => {}
    }
}

fn prepare_ir_intern(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 300 } else { 1800 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let options = teburu::teburu_calc::BindOptions::new();
    let bound = teburu::teburu_calc::bind_workbook(&workbook, &options);
    let mut keys = Vec::new();
    for formula in bound.bound_formulas() {
        collect_intern_keys(&formula.root, &mut keys);
    }
    let total_keys = keys.len() as u64;
    let unique_keys = keys.iter().collect::<std::collections::BTreeSet<_>>().len() as u64;
    let memory_proxy = unique_keys * 64;
    Ok(Prepared {
        step: Box::new(move || {
            let bound = teburu::teburu_calc::bind_workbook(&workbook, &options);
            let mut keys = Vec::new();
            for formula in bound.bound_formulas() {
                collect_intern_keys(&formula.root, &mut keys);
            }
            let unique = keys.iter().collect::<std::collections::BTreeSet<_>>().len() as u64;
            if keys.len() as u64 != total_keys || unique != unique_keys {
                return Err("IR interning key counts changed".to_owned());
            }
            Ok(unique ^ (keys.len() as u64) ^ (bound.len() as u64))
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: memory_proxy,
        notes: format!(
            "keys={total_keys}; unique_interned_keys={unique_keys}; dedupe_ratio={:.2}; proxy=64 B/unique key",
            total_keys as f64 / unique_keys.max(1) as f64
        ),
    })
}

fn prepare_dependency_graph(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 300 } else { 1800 };
    let workbook = chain_formula_workbook(count).map_err(|error| error.to_string())?;
    let bound =
        teburu::teburu_calc::bind_workbook(&workbook, &teburu::teburu_calc::BindOptions::new());
    let nodes = bound.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let graph = teburu::teburu_calc::build_calc_graph(&workbook, &bound);
            Ok((graph.node_count() as u64) << 32 ^ nodes ^ 0x9e37)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: nodes * 64,
        notes: format!("formula_nodes={nodes}; binding occurs in setup"),
    })
}

fn prepare_full_recalc(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 600 } else { 4000 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let registry = teburu::teburu_calc::FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let cells = count as u64;
    let memory = model_memory_bytes(&workbook);
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            if evaluation.has_errors() {
                return Err("recalc produced error values".to_owned());
            }
            Ok((evaluation.len() as u64) << 32 ^ cells)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!(
            "formulas={count}; includes binding on each full evaluation; memory proxy = SheetData estimate"
        ),
    })
}

fn prepare_lookup_criteria(quick: bool) -> Result<Prepared, String> {
    let rows = if quick { 300 } else { 2500 };
    let workbook = lookup_criteria_workbook(rows).map_err(|error| error.to_string())?;
    let registry = teburu::teburu_calc::FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let memory = model_memory_bytes(&workbook);
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            if evaluation.has_errors() {
                return Err("lookup evaluation produced error values".to_owned());
            }
            let mut digest = 0u64;
            for value in evaluation.values.values() {
                if let Some(number) = value.as_number() {
                    digest ^= number.to_bits();
                }
            }
            Ok(digest ^ evaluation.len() as u64)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!("rows={rows}; 5 lookup/criteria formulas"),
    })
}

fn prepare_spill(quick: bool) -> Result<Prepared, String> {
    let (rows, cols) = if quick { (8, 8) } else { (32, 32) };
    let workbook = spill_workbook(rows, cols).map_err(|error| error.to_string())?;
    let registry = teburu::teburu_calc::FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let cells = u64::from(rows) * u64::from(cols);
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            Ok((evaluation.len() as u64) << 32 ^ cells)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: cells * 32,
        notes: format!("spill={rows}x{cols}"),
    })
}

fn prepare_iterative(quick: bool) -> Result<Prepared, String> {
    let iterations = if quick { 40 } else { 120 };
    let workbook = iterative_workbook(iterations).map_err(|error| error.to_string())?;
    let registry = teburu::teburu_calc::FunctionRegistry::with_builtins();
    let limits = Limits::default();
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            let reports = evaluation.iterative.len() as u64;
            let converged = evaluation.iterative.iter().all(|report| report.converged) as u64;
            Ok(reports ^ (converged << 8))
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 512,
        notes: format!("iterate_count={iterations}"),
    })
}

fn prepare_dynamic_refs(quick: bool) -> Result<Prepared, String> {
    let _ = quick;
    let workbook = dynamic_ref_workbook().map_err(|error| error.to_string())?;
    let registry = teburu::teburu_calc::FunctionRegistry::with_builtins();
    let limits = Limits::default();
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            Ok(evaluation.len() as u64 ^ (evaluation.dynamic_edges.len() as u64) << 16)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 2048,
        notes: "INDIRECT + OFFSET over 5x2 data".to_owned(),
    })
}

fn prepare_array_lambda(quick: bool) -> Result<Prepared, String> {
    let n = if quick { 200 } else { 1200 };
    let fixture = FormulaFixture::new()
        .with_formula("A1", format!("=SUM(MAP(SEQUENCE({n}),LAMBDA(x,x*2)))"))
        .map_err(|error| error.to_string())?;
    let workbook = fixture
        .build_workbook()
        .map_err(|error| error.to_string())?;
    let registry = teburu::teburu_calc::FunctionRegistry::with_builtins();
    let limits = Limits::default();
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            if evaluation.has_errors() {
                return Err("array/lambda evaluation produced errors".to_owned());
            }
            Ok(evaluation.len() as u64 ^ n as u64)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: n as u64 * 16,
        notes: format!("lambda array length={n}"),
    })
}

fn prepare_incremental_edit(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 800 } else { 5000 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let sheet_id = workbook
        .sheet_by_name("Sheet1")
        .ok_or_else(|| "Sheet1 missing".to_owned())?
        .id()
        .clone();
    let addr = CellAddr::parse_a1("A1").map_err(|error| error.to_string())?;
    let mut session = teburu::teburu_calc::workbook_session_builder(workbook).build();
    session
        .recalculate_full()
        .map_err(|error| error.to_string())?;
    let mut tick = 0u64;
    Ok(Prepared {
        step: Box::new(move || {
            tick = tick.wrapping_add(1);
            let value =
                CellValue::number((tick % 1000 + 1) as f64).map_err(|error| error.to_string())?;
            session
                .set_cell_value(&sheet_id, addr, value)
                .map_err(|error| error.to_string())?;
            let result = session.recalculate().map_err(|error| error.to_string())?;
            let evaluated = result.stats().evaluated_cells as u64;
            if evaluated > 4 {
                return Err(format!(
                    "incremental recalc evaluated {evaluated} cells for a single-row dependent closure"
                ));
            }
            Ok(evaluated)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: count as u64 * 96,
        notes: format!("formulas={count}; edit A1 affects only A1/B1 (dirty subgraph)"),
    })
}

fn runtime_fixture(quick: bool) -> Result<(Vec<u8>, BindingManifest, &'static str), String> {
    let chain_len = if quick { 24 } else { 120 };
    let mut fixture = FormulaFixture::new()
        .with_number("A1", 1.0)
        .map_err(|error| error.to_string())?;
    fixture
        .set_formula("B1", "=A1*2")
        .map_err(|error| error.to_string())?;
    for row in 2..=chain_len {
        fixture
            .set_formula(&format!("B{row}"), format!("=B{}+1", row - 1))
            .map_err(|error| error.to_string())?;
    }
    let _ = fixture
        .build_workbook()
        .map_err(|error| error.to_string())?;
    // Build xlsx bytes from the same semantic fixture for Runtime::from_xlsx.
    let mut builder = teburu_testkit::WorkbookFixtureBuilder::new(
        teburu_testkit::OoxmlWorkbookKind::Xlsx,
        teburu_testkit::NamespaceFlavor::Transitional,
    );
    {
        let sheet = builder
            .sheet_mut(0)
            .ok_or_else(|| "fixture sheet missing".to_owned())?;
        sheet
            .set_value(
                "A1",
                CellValue::number(1.0).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
        sheet
            .set_formula("B1", "=A1*2")
            .map_err(|error| error.to_string())?;
        for row in 2..=chain_len {
            sheet
                .set_formula(&format!("B{row}"), format!("=B{}+1", row - 1))
                .map_err(|error| error.to_string())?;
        }
    }
    let bytes = builder.build().map_err(|error| error.to_string())?;
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "in",
            BindingTarget::cell("Sheet1", "A1").map_err(|error| error.to_string())?,
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "out",
            BindingTarget::cell("Sheet1", &format!("B{chain_len}"))
                .map_err(|error| error.to_string())?,
            BindingType::Number,
        ));
    Ok((bytes, manifest, "Sheet1"))
}

fn prepare_runtime_input_loop(quick: bool) -> Result<Prepared, String> {
    let (bytes, manifest, _) = runtime_fixture(quick)?;
    let mut runtime = Runtime::from_xlsx(&bytes, manifest).map_err(|error| error.to_string())?;
    let input_bytes = bytes.len() as u64;
    let chain = if quick { 24 } else { 120 } as u64;
    let mut tick = 0u64;
    runtime
        .set_input("in", InputValue::Number(1.0))
        .map_err(|error| error.to_string())?;
    runtime.recalculate().map_err(|error| error.to_string())?;
    Ok(Prepared {
        step: Box::new(move || {
            tick = tick.wrapping_add(1);
            let value = InputValue::Number((tick % 1000 + 1) as f64);
            runtime
                .set_input("in", value.clone())
                .map_err(|error| error.to_string())?;
            runtime.recalculate().map_err(|error| error.to_string())?;
            let output = runtime
                .read_output("out")
                .map_err(|error| error.to_string())?;
            if !matches!(output, teburu::teburu_runtime::OutputValue::Number(n) if n.is_finite()) {
                return Err("runtime output is not a finite number".to_owned());
            }
            Ok(1)
        }),
        input_bytes,
        output_bytes: 8,
        memory_proxy_bytes: chain * 96,
        notes: format!("dependency chain length={chain}; warm session; recalc per input"),
    })
}

fn prepare_runtime_reset_loop(quick: bool) -> Result<Prepared, String> {
    let (bytes, manifest, _) = runtime_fixture(quick)?;
    let mut runtime = Runtime::from_xlsx(&bytes, manifest).map_err(|error| error.to_string())?;
    let input_bytes = bytes.len() as u64;
    let chain = if quick { 24 } else { 120 } as u64;
    let mut tick = 0u64;
    Ok(Prepared {
        step: Box::new(move || {
            tick = tick.wrapping_add(1);
            runtime
                .set_input("in", InputValue::Number((tick % 1000 + 1) as f64))
                .map_err(|error| error.to_string())?;
            runtime.recalculate().map_err(|error| error.to_string())?;
            let _ = runtime
                .read_output("out")
                .map_err(|error| error.to_string())?;
            runtime.reset();
            Ok(1)
        }),
        input_bytes,
        output_bytes: 8,
        memory_proxy_bytes: chain * 96,
        notes: format!("dependency chain length={chain}; reset each iteration"),
    })
}

fn prepare_runtime_many_sessions(quick: bool) -> Result<Prepared, String> {
    let (bytes, manifest, _) = runtime_fixture(quick)?;
    let sessions = if quick { 4 } else { 24 } as u64;
    let input_bytes = bytes.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let mut total = 0u64;
            for index in 0..sessions {
                let mut runtime = Runtime::from_xlsx(&bytes, manifest.clone())
                    .map_err(|error| error.to_string())?;
                runtime
                    .set_input("in", InputValue::Number((index + 1) as f64))
                    .map_err(|error| error.to_string())?;
                runtime.recalculate().map_err(|error| error.to_string())?;
                let output = runtime
                    .read_output("out")
                    .map_err(|error| error.to_string())?;
                if matches!(output, teburu::teburu_runtime::OutputValue::Number(_)) {
                    total += 1;
                }
            }
            Ok((total << 32) ^ sessions ^ 8)
        }),
        input_bytes,
        output_bytes: 8,
        memory_proxy_bytes: sessions * 4096,
        notes: format!("sessions={sessions}; each session created from .xlsx bytes"),
    })
}

fn bundle_document(quick: bool) -> Result<(Vec<u8>, WorkbookDocument), String> {
    let dataset = if quick {
        dense_xlsx(16, 6)
    } else {
        dense_xlsx(80, 8)
    }
    .map_err(|error| error.to_string())?;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    Ok((dataset.bytes, imported.into_document()))
}

fn prepare_bundle_json_export(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let input_bytes = bytes.len() as u64;
    let probe = export_bundle_json(&document).map_err(|error| error.to_string())?;
    let output_bytes = probe.len() as u64;
    let memory = document
        .workbook()
        .sheets()
        .iter()
        .map(|sheet| sheet.data().memory_estimate_bytes() as u64)
        .sum();
    Ok(Prepared {
        step: Box::new(move || {
            let json = export_bundle_json(&document).map_err(|error| error.to_string())?;
            Ok(json.len() as u64 ^ mix_bytes(0, json.as_bytes()))
        }),
        input_bytes,
        output_bytes,
        memory_proxy_bytes: memory,
        notes: "includes graph projection + canonical JSON/base64 blobs".to_owned(),
    })
}

fn prepare_bundle_json_import(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let json = export_bundle_json(&document).map_err(|error| error.to_string())?;
    let input_bytes = json.len() as u64;
    let memory = json.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let restored = import_bundle_json(&json).map_err(|error| error.to_string())?;
            let doc = restored.document().map_err(|error| error.to_string())?;
            Ok(doc.revision().get() ^ input_bytes)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!("source xlsx bytes={}", bytes.len()),
    })
}

fn prepare_bundle_ndjson_export(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let input_bytes = bytes.len() as u64;
    let probe = export_bundle_ndjson(&document).map_err(|error| error.to_string())?;
    let output_bytes: u64 = probe.values().map(|value| value.len() as u64).sum();
    Ok(Prepared {
        step: Box::new(move || {
            let entries = export_bundle_ndjson(&document).map_err(|error| error.to_string())?;
            let total: u64 = entries.values().map(|value| value.len() as u64).sum();
            Ok(total ^ entries.len() as u64)
        }),
        input_bytes,
        output_bytes,
        memory_proxy_bytes: input_bytes * 3,
        notes: "in-memory NDJSON tables + raw blob files directory map".to_owned(),
    })
}

fn prepare_bundle_ndjson_import(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let entries = export_bundle_ndjson(&document).map_err(|error| error.to_string())?;
    let input_bytes: u64 = entries.values().map(|value| value.len() as u64).sum();
    Ok(Prepared {
        step: Box::new(move || {
            let restored = import_bundle_ndjson(&entries).map_err(|error| error.to_string())?;
            let doc = restored.document().map_err(|error| error.to_string())?;
            Ok(doc.revision().get() ^ input_bytes)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes,
        notes: format!("source xlsx bytes={}", bytes.len()),
    })
}

fn prepare_bundle_zip_export(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let input_bytes = bytes.len() as u64;
    let probe = export_bundle_zip_bytes(&document).map_err(|error| error.to_string())?;
    let output_bytes = probe.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let zip = export_bundle_zip_bytes(&document).map_err(|error| error.to_string())?;
            Ok(zip.len() as u64 ^ mix_bytes(1, &zip))
        }),
        input_bytes,
        output_bytes,
        memory_proxy_bytes: input_bytes * 2,
        notes: "deterministic ZIP container of NDJSON tables + blobs".to_owned(),
    })
}

fn prepare_bundle_zip_import(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let zip = export_bundle_zip_bytes(&document).map_err(|error| error.to_string())?;
    let input_bytes = zip.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let restored = import_bundle_zip_bytes(&zip).map_err(|error| error.to_string())?;
            let doc = restored.document().map_err(|error| error.to_string())?;
            Ok(doc.revision().get() ^ input_bytes)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes,
        notes: format!("source xlsx bytes={}", bytes.len()),
    })
}

fn prepare_bundle_graph_only(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let graph = teburu::teburu_graph::WorkbookGraph::from_document(&document).graph;
    let input_bytes = bytes.len() as u64;
    let probe = export_graph_only_json(&graph).map_err(|error| error.to_string())?;
    let output_bytes = probe.len() as u64;
    let memory = graph.node_count() as u64 * 128;
    Ok(Prepared {
        step: Box::new(move || {
            let json = export_graph_only_json(&graph).map_err(|error| error.to_string())?;
            Ok(json.len() as u64 ^ mix_bytes(2, json.as_bytes()))
        }),
        input_bytes,
        output_bytes,
        memory_proxy_bytes: memory,
        notes: "nodes/edges only; no package blobs".to_owned(),
    })
}

fn prepare_wire_blob_codec(quick: bool) -> Result<Prepared, String> {
    let size = if quick { 64 * 1024 } else { 512 * 1024 };
    let blob: Vec<u8> = (0..size)
        .map(|index| ((index * 31 + 17) % 251) as u8)
        .collect();
    let input_bytes = blob.len() as u64;
    let blob = std::sync::Arc::new(blob);
    Ok(Prepared {
        step: Box::new(move || {
            let encoded = base64::encode(&blob);
            let decoded = base64::decode(&encoded).map_err(|error| error.to_string())?;
            if decoded != *blob {
                return Err("base64 round-trip mismatch".to_owned());
            }
            let digest = sha256_hex(&decoded);
            Ok(mix_bytes(3, digest.as_bytes()) ^ decoded.len() as u64)
        }),
        input_bytes,
        output_bytes: input_bytes * 4 / 3,
        memory_proxy_bytes: input_bytes * 3,
        notes: "blob content-addressing hot path (base64 + SHA-256)".to_owned(),
    })
}

fn prepare_wire_json_canonical(quick: bool) -> Result<Prepared, String> {
    let rows = if quick { 200 } else { 1500 };
    let mut items = Vec::with_capacity(rows);
    for index in 0..rows {
        items.push(serde_json::json!({
            "id": index,
            "name": format!("row-{index:05}"),
            "value": (index as f64) * 1.5,
            "flags": [index % 2 == 0, index % 3 == 0],
        }));
    }
    let value = JsonValue::Array(items);
    let text = to_canonical_string(&value).map_err(|error| error.to_string())?;
    let input_bytes = text.len() as u64;
    let text = std::sync::Arc::new(text);
    Ok(Prepared {
        step: Box::new(move || {
            let parsed =
                parse_str(&text, &JsonLimits::DEFAULT).map_err(|error| error.to_string())?;
            let canonical = to_canonical_string(&parsed).map_err(|error| error.to_string())?;
            Ok(canonical.len() as u64 ^ mix_bytes(4, canonical.as_bytes()))
        }),
        input_bytes,
        output_bytes: input_bytes,
        memory_proxy_bytes: input_bytes * 2,
        notes: "wire canonical parse/re-encode plumbing".to_owned(),
    })
}

fn vba_project_bytes(quick: bool) -> Result<Vec<u8>, String> {
    let module_count = if quick { 4 } else { 12 };
    let mut modules = Vec::new();
    for index in 0..module_count {
        let source = format!(
            "Attribute VB_Name = \"Module{index}\"\r\nPublic Function Fn{index}(ByVal x As Long) As Long\r\n    Dim i As Long, total As Long\r\n    For i = 1 To 10\r\n        total = total + x + i\r\n    Next i\r\n    Fn{index} = total\r\nEnd Function\r\n"
        );
        modules.push((format!("Module{index}"), source));
    }
    let mut builder = VbaProjectBuilder::new().with_project_name("BenchProject");
    for (name, source) in modules {
        builder = builder.with_module(FixtureModule::standard(name, source));
    }
    builder.build().map_err(|error| error.to_string())
}

fn prepare_vba_parse_project(quick: bool) -> Result<Prepared, String> {
    let bytes = vba_project_bytes(quick)?;
    let input_bytes = bytes.len() as u64;
    let bytes = std::sync::Arc::new(bytes);
    Ok(Prepared {
        step: Box::new(move || {
            let project = VbaProject::parse(&bytes).map_err(|error| error.to_string())?;
            Ok(project.modules().len() as u64 ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes * 4,
        notes: "CFB/MS-OVBA parse + module decompression".to_owned(),
    })
}

fn prepare_vba_compile_program(quick: bool) -> Result<Prepared, String> {
    let bytes = vba_project_bytes(quick)?;
    let project = VbaProject::parse(&bytes).map_err(|error| error.to_string())?;
    let input_bytes = bytes.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let program = Program::from_project(&project, &ParserLimits::default())
                .map_err(|error| error.to_string())?;
            Ok((program.procedure_names().len() as u64) << 32 ^ project.modules().len() as u64 ^ 1)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes * 8,
        notes: "parse occurs in setup; timed step compiles modules into Program".to_owned(),
    })
}

fn prepare_vba_call(quick: bool) -> Result<Prepared, String> {
    let _ = quick;
    let source = vba_benchmark_module(1);
    let program = Program::from_source(&source).map_err(|error| error.to_string())?;
    let mut interpreter = Interpreter::new(program);
    Ok(Prepared {
        step: Box::new(move || {
            let value = interpreter
                .run("Add", &[VbaValue::Long(2), VbaValue::Long(3)])
                .map_err(|error| error.to_string())?;
            match value {
                VbaValue::Long(5) => Ok(5),
                other => Err(format!("unexpected Add result {other:?}")),
            }
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 4096,
        notes: "precompiled program; simple procedure call".to_owned(),
    })
}

fn prepare_vba_loop(quick: bool) -> Result<Prepared, String> {
    let iterations = if quick { 1200 } else { 12000 };
    let source = vba_benchmark_module(iterations);
    let program = Program::from_source(&source).map_err(|error| error.to_string())?;
    let mut interpreter = Interpreter::with_limits(
        program,
        ExecutionLimits {
            max_steps: 100_000_000,
            ..ExecutionLimits::default()
        },
    );
    Ok(Prepared {
        step: Box::new(move || {
            let iterations_i32 = i32::try_from(iterations)
                .map_err(|_| "iteration count does not fit VBA Long".to_owned())?;
            let value = interpreter
                .run("LoopSum", &[VbaValue::Long(iterations_i32)])
                .map_err(|error| error.to_string())?;
            let expected_i64 = i64::from(iterations) * (i64::from(iterations) + 1) / 2;
            let expected = VbaValue::Long(expected_i64 as i32);
            if value != expected {
                return Err(format!("unexpected LoopSum result {value:?}"));
            }
            Ok(u64::from(iterations) ^ 0x55aa)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: iterations as u64 * 16,
        notes: format!("iterations={iterations}; deterministic fuel metering always enabled"),
    })
}

fn prepare_vba_range_rw(quick: bool) -> Result<Prepared, String> {
    let iterations = if quick { 30 } else { 300 };
    let source = vba_benchmark_module(iterations);
    let program = Program::from_source(&source).map_err(|error| error.to_string())?;
    let workbook = FormulaFixture::new()
        .with_number("A1", 0.0)
        .map_err(|error| error.to_string())?
        .build_workbook()
        .map_err(|error| error.to_string())?;
    let package = Package::from_parts(Vec::new(), None).map_err(|error| error.to_string())?;
    let document = WorkbookDocument::new(package, workbook, Limits::default())
        .map_err(|error| error.to_string())?;
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits {
            max_steps: 100_000_000,
            ..ExecutionLimits::default()
        },
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    interpreter.set_workbook_host(Box::new(RuntimeWorkbookHost::new(document)));
    Ok(Prepared {
        step: Box::new(move || {
            interpreter
                .run("BenchLoop", &[])
                .map_err(|error| error.to_string())?;
            Ok(u64::from(iterations) ^ 0x1234)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 1024 + iterations as u64 * 32,
        notes: format!("iterations={iterations}; Range(\"A1\").Value writes via runtime host"),
    })
}

fn prepare_vba_input_resume(quick: bool) -> Result<Prepared, String> {
    let _ = quick;
    let source = "Public Function AskOnce() As String\r\n    AskOnce = \"got:\" & InputBox(\"value?\")\r\nEnd Function\r\n";
    let program = Program::from_source(source).map_err(|error| error.to_string())?;
    Ok(Prepared {
        step: Box::new(move || {
            let mut host = SandboxHost::new();
            host.defer_inputs = true;
            let mut interpreter =
                Interpreter::with_host(program.clone(), ExecutionLimits::default(), Box::new(host));
            interpreter.enable_object_model();
            let mut session = VbaSession::new(interpreter);
            match session.start("AskOnce", &[]) {
                SessionOutcome::InputRequired { pending, .. } => {
                    let id = match &pending.kind {
                        PendingInteractionKind::Input(_) => pending.id.clone(),
                        _ => return Err("unexpected pending interaction kind".to_owned()),
                    };
                    match session
                        .provide_input(&id, "x")
                        .map_err(|error| error.to_string())?
                    {
                        SessionOutcome::Completed(report) => match report.result {
                            Some(VbaValue::String(text)) if text == "got:x" => Ok(1),
                            other => Err(format!("unexpected resume result {other:?}")),
                        },
                        other => Err(format!("unexpected post-resume outcome {other:?}")),
                    }
                }
                other => Err(format!("expected InputRequired, got {other:?}")),
            }
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 8192,
        notes: "one InputBox suspension + resume; fresh session per iteration".to_owned(),
    })
}

/// Writes a report to `path` as pretty JSON (creating parent directories).
///
/// # Errors
///
/// Returns [`BenchError`] on serialization or filesystem failure.
pub fn write_report(path: &Path, report: &BenchReport) -> Result<(), BenchError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| {
            BenchError::new(format!("cannot create {}: {error}", parent.display()))
        })?;
    }
    let json = serde_json::to_string_pretty(report)
        .map_err(|error| BenchError::new(format!("cannot serialize report: {error}")))?;
    fs::write(path, format!("{json}\n"))
        .map_err(|error| BenchError::new(format!("cannot write {}: {error}", path.display())))
}

/// Loads a checked-in baseline document.
///
/// # Errors
///
/// Returns [`BenchError`] on read/parse/schema failure.
pub fn load_baseline(path: &Path) -> Result<BaselineDocument, BenchError> {
    let text = fs::read_to_string(path)
        .map_err(|error| BenchError::new(format!("cannot read {}: {error}", path.display())))?;
    let baseline: BaselineDocument = serde_json::from_str(&text)
        .map_err(|error| BenchError::new(format!("cannot parse {}: {error}", path.display())))?;
    if baseline.schema != BASELINE_SCHEMA {
        return Err(BenchError::new(format!(
            "unsupported baseline schema {:?}; expected {BASELINE_SCHEMA:?}",
            baseline.schema
        )));
    }
    Ok(baseline)
}

/// Compares a report against the checked-in baseline thresholds for its mode.
///
/// Checks workload-set completeness, deterministic sanity digests, and the
/// generous noise-aware median/p95 thresholds. Returns human-readable failures
/// (empty means the check passed).
///
/// # Errors
///
/// Returns [`BenchError`] only when the baseline file cannot be loaded or does
/// not contain a profile for the report mode.
pub fn check_report_against_baseline(
    report: &BenchReport,
    baseline_path: &Path,
) -> Result<Vec<String>, BenchError> {
    let baseline = load_baseline(baseline_path)?;
    let profile = baseline.profiles.get(report.mode.as_str()).ok_or_else(|| {
        BenchError::new(format!(
            "baseline {} has no profile for mode {}",
            baseline_path.display(),
            report.mode.as_str()
        ))
    })?;
    let baseline_by_id: BTreeMap<&str, &WorkloadResult> = profile
        .workloads
        .iter()
        .map(|workload| (workload.id.as_str(), workload))
        .collect();
    let mut failures = Vec::new();
    for result in &report.workloads {
        let Some(expected) = baseline_by_id.get(result.id.as_str()) else {
            failures.push(format!("{}: workload not present in baseline", result.id));
            continue;
        };
        if result.sanity != expected.sanity {
            failures.push(format!(
                "{}: sanity digest {} != baseline {}",
                result.id, result.sanity, expected.sanity
            ));
        }
        let Some(threshold) = profile.thresholds.get(&result.id) else {
            failures.push(format!("{}: missing baseline threshold", result.id));
            continue;
        };
        if !result.median_ms.is_finite() || result.median_ms > threshold.max_median_ms {
            failures.push(format!(
                "{}: median {:.3} ms exceeds threshold {:.3} ms (baseline {:.3} ms)",
                result.id, result.median_ms, threshold.max_median_ms, expected.median_ms
            ));
        }
        if !result.p95_ms.is_finite() || result.p95_ms > threshold.max_p95_ms {
            failures.push(format!(
                "{}: p95 {:.3} ms exceeds threshold {:.3} ms (baseline {:.3} ms)",
                result.id, result.p95_ms, threshold.max_p95_ms, expected.p95_ms
            ));
        }
    }
    Ok(failures)
}

/// Computes generous noise-aware thresholds for one profile.
///
/// Formula: `max(baseline * factor + margin_ms, baseline + 1.0)` where
/// `quick` uses factor 15 + 100 ms and `full` uses factor 6 + 50 ms. This
/// tolerates debug-profile CI runs versus optimized baselines and normal noise
/// while catching catastrophic regressions; deterministic sanity digests carry
/// the correctness check.
#[must_use]
pub fn default_threshold(baseline: &WorkloadResult, mode: RunMode) -> WorkloadThreshold {
    let (factor, margin) = match mode {
        RunMode::Quick => (15.0, 100.0),
        RunMode::Full => (6.0, 50.0),
    };
    WorkloadThreshold {
        max_median_ms: (baseline.median_ms * factor + margin).max(baseline.median_ms + 1.0),
        max_p95_ms: (baseline.p95_ms * factor + margin).max(baseline.p95_ms + 1.0),
    }
}

/// Builds a baseline document from quick and/or full reports, computing
/// default noise-aware thresholds for each profile.
#[must_use]
pub fn build_baseline(
    generated_at: impl Into<String>,
    policy: impl Into<String>,
    reports: &[(RunMode, &BenchReport)],
) -> BaselineDocument {
    let mut profiles = BTreeMap::new();
    let mut machine = MachineInfo::current();
    let mut version = BENCH_VERSION.to_owned();
    for (mode, report) in reports {
        let thresholds = report
            .workloads
            .iter()
            .map(|workload| (workload.id.clone(), default_threshold(workload, *mode)))
            .collect();
        profiles.insert(
            mode.as_str().to_owned(),
            BaselineProfile {
                workloads: report.workloads.clone(),
                thresholds,
            },
        );
        machine = report.machine.clone();
        version = report.version.clone();
    }
    BaselineDocument {
        schema: BASELINE_SCHEMA.to_owned(),
        generated_at: generated_at.into(),
        version,
        machine,
        policy: policy.into(),
        profiles,
    }
}

/// Serializes a baseline document to pretty JSON.
///
/// # Errors
///
/// Returns [`BenchError`] on serialization failure.
pub fn serialize_baseline(baseline: &BaselineDocument) -> Result<String, BenchError> {
    serde_json::to_string_pretty(baseline)
        .map_err(|error| BenchError::new(format!("cannot serialize baseline: {error}")))
}

/// Parses a benchmark report from JSON text.
///
/// # Errors
///
/// Returns [`BenchError`] on parse/schema failure.
pub fn parse_report(input: &str) -> Result<BenchReport, BenchError> {
    let report: BenchReport = serde_json::from_str(input)
        .map_err(|error| BenchError::new(format!("cannot parse report: {error}")))?;
    if report.schema != REPORT_SCHEMA {
        return Err(BenchError::new(format!(
            "unsupported report schema {:?}",
            report.schema
        )));
    }
    Ok(report)
}

/// Convenience helper used by Criterion benches to measure a closure once with
/// the std timer (kept public for ad-hoc local profiling).
///
/// # Errors
///
/// Returns [`BenchError`] if the closure returns an error.
pub fn time_once(
    label: &str,
    mut closure: impl FnMut() -> Result<(), String>,
) -> Result<(f64, Duration), BenchError> {
    let start = Instant::now();
    closure().map_err(|message| BenchError::new(format!("{label}: {message}")))?;
    let elapsed = start.elapsed();
    Ok((elapsed.as_secs_f64() * 1000.0, elapsed))
}
