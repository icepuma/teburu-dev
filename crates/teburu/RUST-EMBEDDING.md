# Native Rust embedding guide (M11-04)

Teburu's primary native target is an in-process Rust service linked through the `teburu`
facade crate. No C ABI or non-Rust FFI is required: an application loads workbook bytes,
constructs a long-lived `Runtime`, binds named inputs/outputs, drives recalculation and
suspend/resume workflows, inspects validation/error attribution, exports/imports lossless
bundle bytes, executes VBA through the sandboxed interpreter, and emits the workbook back.

Runnable examples live under `crates/teburu/examples/`:

```sh
cargo run -p teburu --example native_service     # long-lived service, bundles, emission
cargo run -p teburu --example workflow_inputs    # InputRequired/provide_inputs/resume
cargo run -p teburu --example vba_embedding      # VBA attach/run/events/emit
```

The code blocks in this guide are doctested by `cargo test -p teburu --doc`. The facade
re-exports the underlying crates (`teburu_core`, `teburu_graph`, `teburu_calc`,
`teburu_runtime`, `teburu_vba`, `teburu_wire`, `teburu_ooxml`).

## Archive ownership

Use `from_owned_bytes` to move a `Vec<u8>` into the workbook. Use
`from_owned_bytes_with_limits` for explicit resource limits. The slice-based
`from_bytes` methods retain a copy of the input.

```rust,no_run
use teburu::ImportedWorkbook;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let book = ImportedWorkbook::from_owned_bytes(std::fs::read("model.xlsx")?)?;
    let output = book.emit_borrowed()?;
    std::fs::write("output.xlsx", output.bytes.as_ref())?;
    println!("{}", output.report.output_sha256);
    Ok(())
}
```

`emit_borrowed()` returns the full report and borrows the original bytes for
pass-through. Use `output.into_owned()` if the result must outlive the workbook.
For a document with committed edits, call `teburu_ooxml::emit_document_borrowed`.
It returns the patched archive in an owned buffer.

## 1. Long-lived runtime service

A runtime owns an immutable `WorkbookDocument` base snapshot, a validated
`BindingManifest`, runtime overlays, and an incremental `WorkbookSession`. Inputs never
mutate the committed document; explicit emission/commit is separate. Manual mode marks
results dirty until `recalculate()`; auto mode batches each input mutation through one
incremental recalculation pass.

```rust,no_run
use teburu::runtime::Runtime;
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputBinding, InputValue, OutputBinding,
    RuntimeOptions,
};
use teburu::workbook::ImportedWorkbook;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("model.xlsx")?;
    let imported = ImportedWorkbook::from_bytes(&bytes)?;
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1")?,
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3")?,
            BindingType::Number,
        ));
    let mut service = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )?;
    service.set_inputs([("quantity", InputValue::Number(4.0))])?;
    let summary = service.recalculate()?;
    println!(
        "evaluated={} this_pass={} changed={} spills={} errors={} full={} generation={}",
        summary.evaluated,
        summary.evaluated_this_pass,
        summary.changed,
        summary.spill_count,
        summary.error_cells,
        summary.full,
        summary.generation
    );
    let total = service.read_output("total")?;
    println!("total = {total:?}");
    Ok(())
}
```

## 2. Versioned binding manifests

`BindingManifest` is app-owned and versioned (`teburu.runtime.manifest.v1`, version 1). It
is stored beside app data, never inside the workbook package. Builders cover workbook and
non-workbook targets:

- inputs: cells, ranges, defined names, table regions, workflow/procedure arguments,
  prompt/form fields, message responses, host inputs, file/blob inputs;
- outputs: cells, ranges, defined names, table regions, spill anchors, workflow/procedure
  return values, message events.

```rust,no_run
use teburu::runtime::{manifest_from_json, manifest_to_json};
use teburu::teburu_runtime::{
    BindingConstraints, BindingManifest, BindingShape, BindingTarget, BindingType,
    InputBinding, OutputBinding,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest = BindingManifest::new()
        .with_input(
            InputBinding::new(
                "quantity",
                BindingTarget::cell("Sheet1", "A1")?,
                BindingType::Integer,
            )
            .with_constraints(BindingConstraints::new().with_min(1.0).with_max(100.0))
            .with_description("order quantity"),
        )
        .with_input(InputBinding::new(
            "prompt_customer",
            BindingTarget::prompt_field("customer"),
            BindingType::Text,
        ))
        .with_input(InputBinding::new(
            "form_priority",
            BindingTarget::form_field("details", "priority"),
            BindingType::Text,
        ))
        .with_input(InputBinding::new(
            "workflow_multiplier",
            BindingTarget::workflow_argument("quote", "multiplier"),
            BindingType::Integer,
        ))
        .with_input(InputBinding::new(
            "upload",
            BindingTarget::FileInput {
                name: "upload".to_owned(),
                media_types: vec!["text/plain".to_owned()],
                max_bytes: Some(1024),
            },
            BindingType::Any,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3")?,
            BindingType::Number,
        ))
        .with_output(
            OutputBinding::new(
                "spill_grid",
                BindingTarget::spill("Sheet1", "D1")?,
                BindingType::matrix(BindingType::Number),
            )
            .with_shape(BindingShape::matrix()),
        )
        .with_output(OutputBinding::new(
            "flow_result",
            BindingTarget::workflow_return("quote"),
            BindingType::Text,
        ))
        .with_output(OutputBinding::new(
            "message",
            BindingTarget::message_event("quote_done"),
            BindingType::Text,
        ));
    let json = manifest_to_json(&manifest)?;
    let decoded = manifest_from_json(&json)?;
    assert_eq!(decoded, manifest);
    Ok(())
}
```

Validation is field-level: `Runtime::from_document` / `from_bytes` reject invalid manifests
with `RuntimeError::InvalidManifest { diagnostics }` (stable codes `TB-BIND-*`, including
`TB-BIND-013` invalid target definition, `TB-BIND-014` target/role mismatch, and
`TB-BIND-015` invalid target field). Manifest validation checks target existence, bounds,
shape/type consistency, formula-protected inputs unless `AllowFormulaOverwrite`, output
sanity/blank warnings, overlapping targets, unused inputs, defaults/constraints, and
workflow/prompt/form/file field schemas. Existing v1 manifests decode unchanged; new target
kinds are additive within v1 and older readers fail closed on unknown fields/variants.

## 3. Batch input → incremental recalculation → output loops

`set_inputs` is atomic: names and values are validated before any state changes, duplicate
names are rejected, and unchanged values do not advance the revision. A batch therefore
triggers at most one recalculation in `RecalcMode::Auto`; incremental recalculation only
visits the dirty subgraph and always equals a fresh full recalculation.

```rust,no_run
use teburu::runtime::Runtime;
use teburu::teburu_runtime::{InputValue, RecalcMode, RuntimeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("model.xlsx")?;
    let manifest_json = std::fs::read_to_string("manifest.json")?;
    let mut runtime = Runtime::from_xlsx_manifest_json(
        &bytes,
        &manifest_json,
        RuntimeOptions::new().with_recalc_mode(RecalcMode::Auto),
    )?;
    for (quantity, price) in [(1.0, 2.0), (2.0, 3.0), (3.0, 4.0)] {
        let batch = runtime.set_inputs([
            ("quantity", InputValue::Number(quantity)),
            ("price", InputValue::Number(price)),
        ])?;
        assert_eq!(batch.applied, 2);
        let outputs = runtime.read_outputs()?;
        let meta = runtime.output_metadata("total")?;
        println!(
            "rev={} gen={} fresh={} total={:?}",
            batch.working_revision,
            meta.recalc_generation,
            meta.fresh,
            outputs.get("total")
        );
    }
    runtime.reset();
    Ok(())
}
```

## 4. `InputRequired` / `provide_inputs` / resume workflows

Workflows are deterministic state machines registered with `register_workflow(_simple)`.
When a workflow needs a prompt, message choice, form response, or capability, it returns
`WorkflowStep::Suspend`; the host gets an ordinary `Ok(RunOutcome)` in
`SessionState::InputRequired` / `CapabilityRequired` with typed pending requests. The host
supplies validated responses or declines/cancels, and the session resumes. The library
never renders UI or blocks on hidden dialogs.

```rust,no_run
use std::collections::BTreeMap;
use teburu::runtime::Runtime;
use teburu::teburu_runtime::{
    FormFieldSpec, FormSpec, InputRequest, InputResponse, InputSpec, InputValue, MessageEvent,
    OutputValue, RuntimeOptions, SessionState, Workflow, WorkflowContext, WorkflowStep,
    BindingType,
};

struct OrderWorkflow {
    stage: u8,
    customer: String,
}

impl Workflow for OrderWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        match self.stage {
            0 => {
                self.stage = 1;
                WorkflowStep::request_input(InputRequest::new(
                    "customer",
                    InputSpec::prompt("customer", "Customer name?"),
                ))
            }
            1 => {
                self.stage = 2;
                if ctx.was_declined("customer") {
                    return WorkflowStep::failed("customer declined");
                }
                self.customer = ctx
                    .input("customer")
                    .and_then(|response| response.value.as_text())
                    .unwrap_or("anonymous")
                    .to_owned();
                let form = FormSpec::new("Order")
                    .with_field(FormFieldSpec::new("priority", "Priority", BindingType::Text));
                WorkflowStep::request_input(InputRequest::new(
                    "details",
                    InputSpec::form("details", form),
                ))
            }
            _ => {
                let priority = match ctx.input("details").map(|response| &response.value) {
                    Some(InputValue::Form(fields)) => fields
                        .get("priority")
                        .and_then(InputValue::as_text)
                        .unwrap_or("normal")
                        .to_owned(),
                    _ => "normal".to_owned(),
                };
                ctx.emit_message(
                    MessageEvent::info("order complete").with_title("order_done"),
                );
                ctx.set_output(
                    "summary",
                    OutputValue::Text(format!("{}|{priority}", self.customer)),
                );
                WorkflowStep::completed()
            }
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("model.xlsx")?;
    let manifest_json = std::fs::read_to_string("manifest.json")?;
    let mut runtime = Runtime::from_xlsx_manifest_json(
        &bytes,
        &manifest_json,
        RuntimeOptions::default(),
    )?;
    runtime.inner_mut().register_workflow_simple("order", || {
        Box::new(OrderWorkflow {
            stage: 0,
            customer: String::new(),
        })
    })?;
    let outcome = runtime.run_workflow("order")?;
    assert_eq!(outcome.state, SessionState::InputRequired);
    let outcome = runtime.provide_inputs([InputResponse::new(
        "customer",
        InputValue::text("Ada"),
    )])?;
    assert_eq!(outcome.state, SessionState::InputRequired);
    let mut fields = BTreeMap::new();
    fields.insert("priority".to_owned(), InputValue::text("high"));
    let outcome = runtime.provide_inputs([InputResponse::new(
        "details",
        InputValue::Form(fields),
    )])?;
    assert_eq!(outcome.state, SessionState::Completed);
    println!("messages = {:?}", runtime.messages());
    println!("summary = {:?}", runtime.read_output("summary")?);
    Ok(())
}
```

## 5. Validation and error attribution

Excel errors are data: `read_output` returns `OutputValue::Error(...)`, while bad manifests,
conversions, limits, and illegal state transitions return typed `RuntimeError`/`FacadeError`
values. `validate()` runs static checks plus recalculation and returns a versioned
`ValidationReport` with diagnostics, error analysis, root causes, propagation paths, and
affected outputs. `validate_with(ValidationOptions { mode: StaticOnly, .. })` skips
recalculation for pre-flight checks.

```rust,no_run
use teburu::runtime::Runtime;
use teburu::teburu_runtime::{ValidationMode, ValidationOptions, ValidationPolicy};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("model.xlsx")?;
    let manifest_json = std::fs::read_to_string("manifest.json")?;
    let mut runtime = Runtime::from_xlsx_manifest_json(
        &bytes,
        &manifest_json,
        Default::default(),
    )?;
    let report = runtime.validate_with(ValidationOptions {
        mode: ValidationMode::Full,
        policy: ValidationPolicy::Strict,
        ..ValidationOptions::default()
    })?;
    println!(
        "ok={} exit={} errors={} error_cells={} root_causes={} output_errors={}",
        report.ok,
        report.exit_code,
        report.summary.errors,
        report.summary.error_cells,
        report.summary.root_cause_cells,
        report.summary.output_errors
    );
    for diagnostic in &report.diagnostics {
        println!("{} {:?} {}", diagnostic.code, diagnostic.primary, diagnostic.message);
    }
    if let Some(explanation) = runtime.explain_output("total") {
        println!("explanation = {explanation:?}");
    }
    Ok(())
}
```

## 6. Lossless bundle bytes, computed-state persistence, and graph-only bundles

`WorkbookBundle` export/import values are owned by the host (no database or storage adapter
is in scope). Canonical single-file JSON, NDJSON tables + raw blobs, and deterministic ZIP
containers all decode to the identical logical model. When exporting computation state,
`persist_computed_values = true` stores computed cell/spill values plus provenance,
revision/epoch, dirty flags, spill relationships, and resolved dynamic edges in both graph
properties and `document.computation`; `false` omits values while retaining markers. A
restored runtime with persisted values and a clean state can read outputs without
recomputing.

```rust,no_run
use teburu::bundle::{emit_bundle, export_bundle_json_with_computation, import_bundle_json};
use teburu::runtime::Runtime;
use teburu::teburu_runtime::RuntimeOptions;
use teburu::workbook::ImportedWorkbook;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("model.xlsx")?;
    let manifest_json = std::fs::read_to_string("manifest.json")?;
    let manifest = teburu::workbook::manifest_from_json(&manifest_json)?;
    let imported = ImportedWorkbook::from_bytes(&bytes)?;
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest.clone(),
        RuntimeOptions::default(),
    )?;
    runtime.recalculate()?;
    let overlay = runtime.calculation_overlay().expect("computation overlay").clone();
    let bundle_json = export_bundle_json_with_computation(imported.document(), &overlay, true)?;
    let restored = import_bundle_json(&bundle_json)?;
    let fresh = Runtime::from_bundle(&restored, manifest, RuntimeOptions::default())?;
    assert!(!fresh.inner().is_dirty());
    let _ = fresh.read_output("total")?;
    let emitted = emit_bundle(&restored)?;
    assert_eq!(emitted.bytes, bytes); // F0 byte-identical for untouched input
    let graph_only = teburu::bundle::bundle_from_document_with_computation(
        imported.document(),
        &overlay,
        true,
    )?
    .to_graph_only()?;
    let read_only = import_bundle_json(&graph_only.to_canonical_json_string()?)?;
    assert!(read_only.is_read_only());
    Ok(())
}
```

## 7. VBA: all layers, events, and capability mocks

VBA projects are parsed read-only from `vbaProject.bin`; macros never auto-run. Attach a
project to a runtime and invoke procedures or events explicitly. Prompts, `MsgBox`, forms,
VFS, HTTP(S), environment, clipboard, file pickers, external data, and allowlisted host
objects all flow through the same typed suspend/resume protocol and `MockHost`/sandbox
capabilities—never ambient OS access. `vbaProject.bin` bytes are preserved on emission.

```rust,no_run
use teburu::runtime::Runtime;
use teburu::teburu_runtime::{BindingManifest, RuntimeOptions};
use teburu::teburu_vba::{DeferAllHost, VbaAttachOptions};
use teburu::workbook::ImportedWorkbook;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("macro.xlsm")?;
    let imported = ImportedWorkbook::from_bytes(&bytes)?;
    let project_bytes = imported
        .vba_project_bytes()
        .ok_or("workbook has no vbaProject.bin")?;
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )?;
    runtime.attach_vba(
        project_bytes,
        VbaAttachOptions::default()
            .with_host(DeferAllHost::default())
            .with_default_factories(true),
    )?;
    let inventory = runtime.vba_inventory().ok_or("no VBA inventory")?;
    println!("macros = {:?}", inventory.macro_names());
    let outcome = runtime.run_macro("Module1.Main", &[])?;
    println!("state = {} messages = {:?}", outcome.state.as_str(), outcome.messages);
    let open = runtime.trigger_vba_workbook_open()?;
    println!("Workbook_Open state = {}", open.state.as_str());
    let emitted = teburu::bundle::emit_document_default(runtime.base_document())?;
    assert!(emitted.report.vba_project_preserved);
    Ok(())
}
```

## 8. Host providers, capabilities, and typed errors

`HostProvider` is the host registration hook for declared inputs and capabilities. A
provider may answer synchronously by returning `Some(response)`; returning `None` is the
explicit async/suspend constraint and leaves a typed pending request for
`provide_inputs`/`provide_capability_results`. `HostProvider::descriptor()` exposes
sync/suspend flags, limits, capability families, and declared input names. `MockHost` is a
deterministic in-memory implementation for tests/offline runs (VFS mounts with root
confinement/read-only/quota, HTTP routes with allowlist/consent/size/time/redirect policy
metadata, environment map, clipboard, host-object factories, external data, file-picker
selection, scripted inputs). Hosts never grant ambient filesystem/network access.

Common typed errors and limits:

- `RuntimeError::InvalidManifest { diagnostics }` — field-level manifest diagnostics.
- `RuntimeError::InputConversion` / `OutputConversion` / `OutputStale` / `EvaluationStale`.
- `RuntimeError::LimitExceeded { limit, actual, maximum }` and `RuntimeError::Eval(EvalError)`
  for per-call fuel/array/string/recursion caps (`recalculate_with_limits`).
- `RuntimeError::InvalidResponse` / `InvalidCapabilityResponse` / `UnknownRequest` /
  `RequestKindMismatch` / `RequestAlreadyResolved` for protocol violations.
- `FacadeError::Ooxml` / `Bundle` / `RuntimeWire` / `Runtime` / `Vba*` for construction,
  lossless bundle, and VBA boundaries.

Example provider and limits:

```rust,no_run
use teburu::runtime::Runtime;
use teburu::teburu_core::limits::Limits;
use teburu::teburu_runtime::{HostProvider, InputRequest, MockHost, RuntimeOptions};

fn describe(provider: &dyn HostProvider) {
    let descriptor = provider.descriptor();
    println!(
        "{} sync_inputs={} sync_caps={} suspend={} caps={:?} inputs={:?}",
        descriptor.name,
        descriptor.sync_inputs,
        descriptor.sync_capabilities,
        descriptor.suspend_resume,
        descriptor.allowed_capabilities,
        descriptor.declared_inputs
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("model.xlsx")?;
    let manifest_json = std::fs::read_to_string("manifest.json")?;
    let mock = MockHost::new()
        .with_vfs_root("/workspace")
        .with_vfs_file("/workspace/input.txt", b"hello".to_vec())
        .with_environment("MODE", "test")
        .with_input_response("customer", teburu::teburu_runtime::InputValue::text("Ada"));
    describe(&mock);
    let mut runtime = Runtime::from_xlsx_manifest_json(
        &bytes,
        &manifest_json,
        RuntimeOptions::default()
            .with_limits(Limits::default().with_max_eval_steps(1_000_000)),
    )?;
    runtime.inner_mut().set_host_provider(Box::new(mock));
    let _ = InputRequest::new("x", teburu::teburu_runtime::InputSpec::value("x", teburu::teburu_runtime::BindingType::Text));
    Ok(())
}
```

## 9. Emission and session checkpoints

`emit_bundle`/`emit_document_default` apply only committed document edits; unmodified
workbooks emit byte-identical F0 bytes, and untouched parts/VBA projects are preserved
byte-for-byte. Runtime inputs live in overlays and never mutate the base document. Use
`snapshot()`/`restore()` for in-memory what-if checkpoints and `reset()` to return to the
base workbook; restoring cancels active workflows/pending requests and keeps the next
recalculation consistent.
