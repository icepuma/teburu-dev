//! Workbook runtime bindings, typed boundary values, suspend/resume input and
//! capability requests, validation, reference lints, and error attribution for
//! Teburu.
//!
//! This crate is the application-facing workbook service above
//! `teburu-core`, `teburu-graph`, and `teburu-calc` (see `docs/plan/README.md`
//! §2.5, ADR-0009, and ADR-0014/0015). It is target-agnostic (`std` only, no
//! ambient I/O/time/RNG/network, `unsafe` forbidden) and deterministic: the
//! same base document + manifest + inputs + injected environment yields the
//! same outputs, diagnostics, requests, and error explanations.
//!
//! # Modules
//!
//! - [`binding`] — [`BindingManifest`], [`InputBinding`], [`OutputBinding`],
//!   [`BindingTarget`] (cell/range/defined name/table region), [`BindingType`],
//!   [`BindingShape`], [`BindingConstraints`], [`OverwritePolicy`], target
//!   resolution, and manifest validation diagnostics (`validate_manifest`).
//! - [`value`] — [`InputValue`]/[`OutputValue`], rectangular [`Matrix`],
//!   explicit date-system conversions, constraint/shape enforcement, and
//!   Excel-error-as-data preservation.
//! - [`request`] — [`InputSpec`]/[`InputRequest`]/[`InputResponse`] and
//!   [`CapabilityRequest`]/[`CapabilityResult`] protocols (typed values,
//!   prompts, message buttons, forms/form fields, file blobs, VFS, HTTP(S),
//!   environment, clipboard, host objects, external data, custom), messages,
//!   and allowlist/consent policy metadata.
//! - [`host`] — [`HostProvider`] hooks and the deterministic [`MockHost`] with
//!   in-memory VFS/HTTP/environment/clipboard/host-object mocks.
//! - [`runtime`] — [`WorkbookRuntime`] session API: immutable base snapshot,
//!   named and direct cell input overlays, manual/auto recalculation,
//!   fresh typed output reads, reset/what-if/snapshot/export,
//!   [`Workflow`]/[`WorkflowStep`] suspend/resume registry, and introspection.
//! - [`lint`] — configurable reference-consistency lints with severity,
//!   confidence, and false-positive controls.
//! - [`validation`] — static validation, [`ValidationReport`], post-calc
//!   [`ErrorAnalysis`], per-output error state, and bounded
//!   [`ErrorExplanation`] traces.
//! - [`errors`] — stable diagnostic code catalog (`codes`), [`RuntimeError`]
//!   API errors, and [`ConversionError`] boundary conversion errors.
//!
//! # Error-handling policy
//!
//! Excel errors (`#DIV/0!`, `#NAME?`, `#SPILL!`, ...) are **data**: they are
//! returned inside [`OutputValue::Error`], preserved in error analysis, and
//! mapped to diagnostics with provenance. They never become `Err(...)`.
//! API errors ([`RuntimeError`]) are for invalid manifests, unknown bindings,
//! impossible host conversions, shape/constraint violations, exhausted
//! limits/fuel, invalid request responses, and invalid state transitions.
//! Missing host input/capability responses are ordinary `Ok` outcomes in
//! [`SessionState::InputRequired`]/[`SessionState::CapabilityRequired`] with
//! pending request lists. Diagnostics are structured findings with stable codes.
//!
//! # Example
//!
//! ```
//! use teburu_core::{
//!     CellAddr, CellValue, Formula, Limits, Package, Sheet, SheetId, SheetKind,
//!     SheetName, Workbook, WorkbookDocument, WorkbookId,
//! };
//! use teburu_runtime::{
//!     BindingManifest, BindingTarget, BindingType, InputBinding, InputValue,
//!     OutputBinding, RecalcMode, RuntimeOptions, WorkbookRuntime,
//! };
//!
//! let workbook_id = WorkbookId::derive(&[b"runtime-doc-example"]);
//! let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
//! let mut sheet = Sheet::new(
//!     sheet_id.clone(),
//!     SheetName::new("Sheet1").expect("sheet name"),
//!     SheetKind::Worksheet,
//! );
//! let a1 = CellAddr::parse_a1("A1").expect("A1");
//! let a2 = CellAddr::parse_a1("A2").expect("A2");
//! sheet.data_mut().set_value(a1, CellValue::number(2.0).expect("finite"));
//! sheet
//!     .data_mut()
//!     .insert(a2, teburu_core::Cell::from_formula(Formula::normal("=A1*3")));
//! let mut workbook = Workbook::new(workbook_id);
//! workbook.add_sheet(sheet).expect("sheet");
//! let package = Package::from_parts(Vec::new(), None).expect("package");
//! let document =
//!     WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
//! let manifest = BindingManifest::new()
//!     .with_input(InputBinding::new(
//!         "quantity",
//!         BindingTarget::cell("Sheet1", "A1").expect("target"),
//!         BindingType::Number,
//!     ))
//!     .with_output(OutputBinding::new(
//!         "total",
//!         BindingTarget::cell("Sheet1", "A2").expect("target"),
//!         BindingType::Number,
//!     ));
//! let mut runtime = WorkbookRuntime::new(
//!     document,
//!     manifest,
//!     RuntimeOptions::new().with_recalc_mode(RecalcMode::Manual),
//! )
//! .expect("runtime");
//! runtime
//!     .set_input("quantity", InputValue::number(5.0).expect("finite"))
//!     .expect("input");
//! runtime.recalculate().expect("recalc");
//! assert_eq!(
//!     runtime.read_output("total").expect("total"),
//!     teburu_runtime::OutputValue::Number(15.0)
//! );
//! ```
//!
//! # Implemented slice and documented gaps
//!
//! Implemented in this first runtime slice:
//! - App-owned binding manifest with cell/range/defined-name/table-region
//!   targets, typed input/output conversions, date systems (1900/1904),
//!   matrix shape/constraint enforcement, formula protection, overlap/blank/
//!   unused diagnostics.
//! - `WorkbookRuntime` with immutable base document, runtime-owned overlays
//!   (named bindings and direct cell inputs), manual/auto recalculation through
//!   `teburu-calc`'s `WorkbookEvaluator`, fresh typed output reads, reset,
//!   snapshot/restore, session export, introspection dependency maps, and
//!   per-call fuel/limit recalculation.
//! - Generalized request/capability protocol, deterministic workflow registry
//!   with suspend/resume, prefilled inputs/capabilities, host provider hooks,
//!   mock host capabilities, atomic/idempotent responses, decline/cancel, and
//!   bounded ordered messages/form specs.
//! - Static validation (binder/model/graph diagnostics, cycles vs iterative
//!   settings, huge/volatile/dynamic/capability/external/array limitations,
//!   duplicate symbol checks, unused bindings, configurable lints), full
//!   validation with post-calc error analysis/root causes/paths/affected
//!   outputs/explanations, and strict/lenient report policy.
//!
//! Deferred/documented gaps:
//! - **No persistence/wire serialization** here: manifests, snapshots, and
//!   session exports are plain Rust structs; `teburu-wire` DTOs/JSON/NDJSON
//!   come in a later slice.
//! - **No VBA integration yet**: workflows are Rust [`Workflow`]
//!   implementations; macro calls/forms/events are wired by `teburu-vba` later.
//! - **Spill/iterative behavior follows `teburu-calc`**: this runtime is
//!   spill-aware for output reads (single-cell matrix bindings read the spilled
//!   range from the evaluator, multi-cell ranges read spilled child values) and
//!   surfaces `#SPILL!`/cycle errors through error analysis. Calc currently
//!   materializes dynamic-array spills and honors workbook iterative settings;
//!   legacy array-formula edge cases and unverified Excel parity remain calc
//!   follow-ups, and static spill-conflict checks remain conservative warnings.
//! - **Full-workbook recalculation**: each `recalculate` runs one deterministic
//!   full evaluator pass with fresh fuel; incremental dirty-subgraph
//!   optimization is a calc follow-up (behavior is still deterministic and
//!   equals a full recalc by construction).
//! - **No document commit**: runtime inputs never mutate the committed
//!   `WorkbookDocument`; explicit commit/emission belongs to the mutation/
//!   emission slice.
//! - **Error analysis is bounded** ([`validation::MAX_EXPLAIN_DEPTH`],
//!   [`validation::MAX_EXPLAIN_ROOTS`], [`validation::MAX_AFFECTED_CELLS`]) and
//!   explanations are plain structs ready for later wire JSON.
//! - **Capability transports are host-supplied**: the runtime only models
//!   request/response suspend/resume and limits; it never performs network or
//!   filesystem I/O. [`MockHost`] is deterministic and test-only by nature.

#![forbid(unsafe_code)]

pub mod binding;
pub mod errors;
pub mod host;
pub mod lint;
pub mod request;
pub mod runtime;
pub mod validation;
pub mod value;

pub use binding::{
    BINDING_MANIFEST_VERSION, BindingConstraints, BindingManifest, BindingShape, BindingTarget,
    BindingType, InputBinding, OutputBinding, OverwritePolicy, ResolvedTarget, TableRegionKind,
    TargetResolutionError, resolve_manifest_targets, resolve_target, validate_binding_name,
    validate_manifest, validate_manifest_structure, validate_manifest_with_limits,
};
pub use errors::{ConversionError, RuntimeError, codes};
pub use host::{
    HostProvider, HostProviderDescriptor, MockHost, MockHttpOutcome, normalize_vfs_path,
};
pub use lint::{
    LintConfidence, LintConfig, LintRule, LintRuleSetting, formula_fingerprint, run_lints,
};
pub use request::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, ClipboardOperation,
    FormFieldSpec, FormSpec, HttpMethod, HttpRequestSpec, HttpResponse, InputKind, InputRequest,
    InputResponse, InputSpec, MessageButton, MessageEvent, MessageIcon, REQUEST_PROTOCOL_VERSION,
    RequestId, VfsOperation, VfsResult,
};
pub use runtime::{
    CellInput, InputBatchOutcome, OutputMetadata, OutputRead, RecalcMode, RecalcSummary,
    RunOutcome, RuntimeOptions, RuntimeSnapshot, RuntimeTask, SessionExport, SessionState,
    WorkbookRuntime, Workflow, WorkflowContext, WorkflowStep, date_input,
};
pub use validation::{
    CellLocation, ErrorAnalysis, ErrorCell, ErrorExplanation, ErrorKind, ErrorRootCause,
    ErrorTarget, MAX_AFFECTED_CELLS, MAX_EXPLAIN_DEPTH, MAX_EXPLAIN_ROOTS, OutputErrorState,
    ValidationMode, ValidationOptions, ValidationPolicy, ValidationReport, ValidationSummary,
    analyze_errors, collect_static_diagnostics,
};
pub use value::{
    BlobValue, InputValue, MAX_SAFE_INTEGER, Matrix, OutputValue, convert_cell_to_output_scalar,
    convert_input_to_cells, convert_output_value, input_value_size_bytes, raw_output_from_calc,
    raw_output_from_cell, validate_input_value,
};
