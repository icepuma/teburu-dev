//! Native golden vector generator/checker for native <-> WASM parity
//! (M11-03/M11-21). The Node smoke test in `packages/teburu-wasm` compares
//! its WASM results against the checked-in `tests/fixtures/golden.json`.
//!
//! Run `TEBURU_UPDATE_GOLDEN=1 cargo test -p teburu-wasm --test parity_golden`
//! to regenerate after intentional deterministic behavior changes.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde_json::{Value as JsonValue, json};
use teburu::bundle::{
    emit_document_default, export_bundle_json, import_bundle_json, verify_restored_bundle_blobs,
};
use teburu::runtime::{Runtime, manifest_from_json};
use teburu::teburu_core::address::CellAddr;
use teburu::teburu_core::document::CellEdit;
use teburu::teburu_core::sha256::sha256_hex;
use teburu::teburu_core::value::CellValue;
use teburu::teburu_graph::WorkbookGraph;
use teburu::teburu_runtime::{
    BindingConstraints, BindingType, CapabilityKind, CapabilityPolicy, CapabilityRequest,
    CapabilityResult, FormFieldSpec, FormSpec, InputRequest, InputResponse, InputSpec, InputValue,
    MessageEvent, OutputValue, OutputValue as RuntimeOutput, RequestId, Workflow, WorkflowContext,
    WorkflowStep,
};
use teburu::teburu_vba::{
    CapabilityResult as VbaCapabilityResult, ExecutionLimits, Interpreter, Program, SandboxHost,
    SessionOutcome, Value as VbaValue, VbaSession, parse_project_forms,
};
use teburu::teburu_wire::runtime::OutputValueDto;
use teburu::workbook::ImportedWorkbook;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn read_fixture(name: &str) -> Vec<u8> {
    let path = fixtures_dir().join(name);
    fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn output_json(value: &RuntimeOutput) -> JsonValue {
    let dto = OutputValueDto::from_output_value(value).expect("encode output");
    serde_json::to_value(dto).expect("serialize output")
}

fn calc_cell_json(
    document: &teburu::teburu_core::document::WorkbookDocument,
    sheet: &str,
    cell: &str,
) -> JsonValue {
    let evaluation = teburu::workbook::evaluate_document(document).expect("evaluate");
    let sheet_id = document
        .workbook()
        .sheet_by_name(sheet)
        .expect("sheet")
        .id()
        .clone();
    let addr = CellAddr::parse_a1(cell).expect("address");
    let value = evaluation
        .cell_value(&sheet_id, addr)
        .expect("formula value");
    let output = teburu::teburu_runtime::raw_output_from_calc(value).expect("convert calc");
    output_json(&output)
}

fn cell_value_json(
    document: &teburu::teburu_core::document::WorkbookDocument,
    sheet: &str,
    cell: &str,
) -> JsonValue {
    let sheet = document.workbook().sheet_by_name(sheet).expect("sheet");
    let addr = CellAddr::parse_a1(cell).expect("address");
    let Some(cell_ref) = sheet.cell(addr) else {
        return output_json(&OutputValue::Empty);
    };
    match cell_ref.cached_value() {
        Some(value) => output_json(&teburu::teburu_runtime::raw_output_from_cell(value)),
        None => output_json(&OutputValue::Empty),
    }
}

fn workflow_outcome_json(outcome: &teburu::teburu_runtime::RunOutcome) -> JsonValue {
    json!({
        "state": outcome.state.as_str(),
        "pendingInputs": outcome.pending_inputs.iter().map(|request| json!({
            "id": request.id.as_str(),
            "name": request.spec.name,
            "kind": match &request.spec.kind {
                teburu::teburu_runtime::InputKind::Prompt { message, .. } => json!({"kind":"prompt","message":message}),
                teburu::teburu_runtime::InputKind::MessageButton { message, .. } => json!({"kind":"message_button","message":message}),
                teburu::teburu_runtime::InputKind::Form { form } => json!({"kind":"form","title":form.title,"fields":form.fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>()}),
                teburu::teburu_runtime::InputKind::TypedValue => json!({"kind":"typed_value"}),
                teburu::teburu_runtime::InputKind::FormField { .. } => json!({"kind":"form_field"}),
                teburu::teburu_runtime::InputKind::FileBlob { .. } => json!({"kind":"file_blob"}),
            },
        })).collect::<Vec<_>>(),
        "pendingCapabilities": outcome.pending_capabilities.iter().map(|request| json!({
            "id": request.id.as_str(),
            "kind": match &request.kind {
                CapabilityKind::EnvironmentLookup { name } => json!({"kind":"environment_lookup","name":name}),
                other => json!({"capability": other.capability_name()}),
            },
        })).collect::<Vec<_>>(),
        "messages": outcome.messages.iter().map(|message| json!({
            "text": message.text,
            "title": message.title,
            "severity": match message.severity { teburu::teburu_core::Severity::Error => "error", teburu::teburu_core::Severity::Warning => "warning", teburu::teburu_core::Severity::Info => "info" },
        })).collect::<Vec<_>>(),
        "workflowOutputs": outcome.outputs.iter().map(|(name, value)| (name.clone(), output_json(value))).collect::<BTreeMap<_, _>>(),
        "diagnostics": outcome.diagnostics.iter().map(|d| d.code.clone()).collect::<Vec<_>>(),
    })
}

struct PromptWorkflow {
    stage: u8,
}

impl Workflow for PromptWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            ctx.emit_message(MessageEvent::info("start"));
            return WorkflowStep::request_input(InputRequest::new(
                "ask_name",
                InputSpec::prompt("full_name", "Enter your name")
                    .with_constraints(BindingConstraints::new().with_min_length(1)),
            ));
        }
        if ctx.was_declined("ask_name") {
            return WorkflowStep::Failed {
                code: Some("DECLINED".to_owned()),
                message: "declined".to_owned(),
            };
        }
        let name = match ctx.input("ask_name").map(|response| &response.value) {
            Some(InputValue::Text(text)) => text.clone(),
            _ => String::new(),
        };
        ctx.set_output("greeting", OutputValue::Text(format!("Hello, {name}")));
        ctx.emit_message(MessageEvent::info("done"));
        WorkflowStep::completed()
    }
}

struct CapabilityWorkflow {
    stage: u8,
}

impl Workflow for CapabilityWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            return WorkflowStep::request_capability(
                CapabilityRequest::new(
                    "env_cap",
                    CapabilityKind::EnvironmentLookup {
                        name: "MODE".to_owned(),
                    },
                )
                .with_policy(
                    CapabilityPolicy::new()
                        .with_allowlist(["MODE"])
                        .with_require_consent(false),
                ),
            );
        }
        let mode = match ctx.capability("env_cap") {
            Some(CapabilityResult::EnvironmentLookup { value }) => {
                value.clone().unwrap_or_default()
            }
            _ => String::new(),
        };
        ctx.set_output("mode", OutputValue::Text(mode));
        WorkflowStep::completed()
    }
}

struct FormWorkflow {
    stage: u8,
}

impl Workflow for FormWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            let form = FormSpec::new("Details")
                .with_description("Enter your details")
                .with_field(FormFieldSpec::new("name", "Name", BindingType::Text).optional());
            return WorkflowStep::request_input(InputRequest::new(
                "details",
                InputSpec::form("details", form),
            ));
        }
        let name = match ctx.input("details").map(|response| &response.value) {
            Some(InputValue::Form(fields)) => match fields.get("name") {
                Some(InputValue::Text(text)) => text.clone(),
                _ => String::new(),
            },
            _ => String::new(),
        };
        ctx.set_output("name", OutputValue::Text(name));
        WorkflowStep::completed()
    }
}

fn compute_golden() -> JsonValue {
    let quote_bytes = read_fixture("quote.xlsx");
    let manifest_json =
        String::from_utf8(read_fixture("quote-manifest.json")).expect("manifest utf8");

    // ---- Workbook lifecycle/graph/recalc/edit/bundle ----
    let imported = ImportedWorkbook::from_bytes(&quote_bytes).expect("import quote");
    let has_custom_xml = imported.capabilities().has_custom_xml;
    let input_has_vba = imported.capabilities().has_vba_project;
    let document = imported.into_document();
    let graph = WorkbookGraph::from_document(&document).graph;
    let a3_node = graph
        .cell_node_by_name("Sheet1", CellAddr::parse_a1("A3").expect("A3"))
        .expect("A3 node")
        .id
        .clone();
    let precedents: Vec<String> = graph
        .direct_precedents(&a3_node)
        .iter()
        .map(ToString::to_string)
        .collect();

    let eval = teburu::workbook::evaluate_document(&document).expect("evaluate quote");
    let sheet_id = document
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    let eval_cell = |cell: &str| -> JsonValue {
        let addr = CellAddr::parse_a1(cell).expect("addr");
        let Some(value) = eval.cell_value(&sheet_id, addr) else {
            return output_json(&OutputValue::Empty);
        };
        let output = teburu::teburu_runtime::raw_output_from_calc(value).expect("calc output");
        output_json(&output)
    };

    let bundle_json = export_bundle_json(&document).expect("bundle json");
    let restored = import_bundle_json(&bundle_json).expect("restore bundle");
    verify_restored_bundle_blobs(&restored).expect("blobs");
    let restored_doc = restored.document().expect("restored doc");
    let restored_emit = emit_document_default(restored_doc).expect("emit restored");
    let restored_bundle_json = export_bundle_json(restored_doc).expect("restore bundle again");

    let mut edited = document.clone();
    edited
        .apply_a1_edit(
            &sheet_id,
            "A1",
            CellEdit::SetValue(CellValue::number(5.0).expect("finite")),
        )
        .expect("edit");
    let edited_emit = emit_document_default(&edited).expect("emit edited");
    let edited_reimport =
        ImportedWorkbook::from_bytes(&edited_emit.bytes).expect("reimport edited");
    let edited_eval =
        teburu::workbook::evaluate_document(edited_reimport.document()).expect("eval edited");
    let edited_a3 = edited_reimport
        .workbook()
        .sheet_by_name("Sheet1")
        .and_then(|sheet| edited_eval.cell_value(sheet.id(), CellAddr::parse_a1("A3").expect("A3")))
        .expect("edited A3");
    let edited_a3_output = teburu::teburu_runtime::raw_output_from_calc(edited_a3).expect("output");
    let edited_a4 = calc_cell_json(edited_reimport.document(), "Sheet1", "A4");
    let edited_b1 = calc_cell_json(edited_reimport.document(), "Sheet1", "B1");

    let workbook_json = json!({
        "info": {
            "f0Eligible": document.is_f0_eligible(),
            "formatKind": "xlsx",
            "namespace": "transitional",
            "readiness": document.emission_readiness().as_str(),
            "revision": document.revision().get(),
            "sheetNames": document.workbook().sheets().iter().map(|s| s.name().as_str()).collect::<Vec<_>>(),
            "hasOpaqueCustomXml": has_custom_xml,
            "inputHasVba": input_has_vba,
            "diagnosticCount": document.diagnostics().len(),
        },
        "graph": {
            "nodeCount": graph.node_count(),
            "edgeCount": graph.edge_count(),
            "cycles": graph.cycles().len(),
            "a3DirectPrecedents": precedents,
            "hasVbaProject": document.package().vba_project_bytes().is_some(),
        },
        "recalc": {
            "A3": eval_cell("A3"),
            "A4": eval_cell("A4"),
            "B1": eval_cell("B1"),
            "C1": eval_cell("C1"),
            "diagnosticCount": eval.diagnostics.len(),
        },
        "edit": {
            "revision": edited.revision().get(),
            "A3": output_json(&edited_a3_output),
            "A4": edited_a4,
            "B1": edited_b1,
            "emitF0": edited_emit.report().f0_byte_identical,
            "emitLen": edited_emit.bytes.len(),
            "emitSha256": sha256_hex(&edited_emit.bytes),
            "reimportRevision": edited_reimport.document().revision().get(),
        },
        "bundle": {
            "jsonLen": bundle_json.len(),
            "jsonSha256": sha256_hex(bundle_json.as_bytes()),
            "restoreRevision": restored_doc.revision().get(),
            "restoreEmitF0": restored_emit.report().f0_byte_identical,
            "restoreEmitSha256": sha256_hex(&restored_emit.bytes),
            "restoreBundleSha256": sha256_hex(restored_bundle_json.as_bytes()),
            "restoredA3Formula": crate_cell_formula(restored_doc, "Sheet1", "A3"),
            "restoredA3Cached": cell_value_json(restored_doc, "Sheet1", "A3"),
        },
    });

    // ---- Runtime input/output/validate/explain/workflows ----
    let manifest = manifest_from_json(&manifest_json).expect("manifest");
    let mut runtime = Runtime::from_xlsx(&quote_bytes, manifest.clone()).expect("runtime");
    runtime
        .set_inputs([
            ("quantity", InputValue::Number(5.0)),
            ("price", InputValue::Number(4.0)),
        ])
        .expect("inputs");
    let recalc = runtime.recalculate().expect("recalc");
    let outputs: BTreeMap<String, JsonValue> = runtime
        .read_outputs()
        .expect("outputs")
        .iter()
        .map(|(key, value)| (key.clone(), output_json(value)))
        .collect();
    let validation = runtime.validate().expect("validate");
    let validation_codes: Vec<String> = validation
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.clone())
        .collect();
    let explanation = runtime.explain_output("broken").expect("explain");
    let snapshot_json = runtime.snapshot_json().expect("snapshot");

    let runtime_base = {
        let content = teburu::teburu_wire::runtime::decode_manifest_json(&manifest_json)
            .expect("manifest decode");
        drop(content);
        let _ = teburu::teburu_wire::runtime::encode_manifest_json(runtime.manifest());
        json!({
            "recalc": {
                "evaluated": recalc.evaluated,
                "changed": recalc.changed,
                "errorCells": recalc.error_cells,
                "generation": recalc.generation,
            },
            "outputs": outputs,
            "validation": {
                "ok": validation.ok,
                "outputsAllowed": validation.outputs_allowed,
                "summary": {
                    "errors": validation.summary.errors,
                    "warnings": validation.summary.warnings,
                    "errorCells": validation.summary.error_cells,
                    "outputErrors": validation.summary.output_errors,
                },
                "codes": validation_codes,
            },
            "explainOutput": {
                "error": explanation.error.map(|error| error.as_str().to_owned()),
                "targetKind": match explanation.target {
                    teburu::teburu_runtime::ErrorTarget::Output(name) if name == "broken" => json!({"kind":"output","name":name}),
                    _ => json!({"kind":"other"}),
                },
                "rootCauseCount": explanation.root_causes.len(),
                "rootCauseFormula": explanation.root_causes.first().and_then(|root| root.formula.clone()),
                "affectedOutputs": explanation.affected_outputs,
            },
            "snapshotSchema": serde_json::from_str::<JsonValue>(&snapshot_json).ok().and_then(|v| v.get("schema").cloned()).unwrap_or(JsonValue::Null),
        })
    };

    // Prompt workflow transcript (no ambient input; deterministic).
    runtime
        .inner_mut()
        .register_workflow("prompt_golden", Vec::new(), || {
            Box::new(PromptWorkflow { stage: 0 })
        })
        .expect("register prompt");
    let prompt_suspended = runtime
        .inner_mut()
        .run_workflow("prompt_golden")
        .expect("run prompt");
    let prompt_resumed = runtime
        .inner_mut()
        .provide_input(InputResponse::new("ask_name", InputValue::text("Ada")))
        .expect("provide prompt");
    let prompt_suspend_json = workflow_outcome_json(&prompt_suspended);
    let prompt_final_json = workflow_outcome_json(&prompt_resumed);

    // Capability workflow transcript.
    runtime
        .inner_mut()
        .register_workflow("capability_golden", Vec::new(), || {
            Box::new(CapabilityWorkflow { stage: 0 })
        })
        .expect("register capability");
    let cap_suspended = runtime
        .inner_mut()
        .run_workflow("capability_golden")
        .expect("run cap");
    let cap_resumed = runtime
        .inner_mut()
        .provide_capability_result(
            RequestId::new("env_cap"),
            CapabilityResult::EnvironmentLookup {
                value: Some("prod".to_owned()),
            },
        )
        .expect("provide cap");
    let cap_suspend_json = workflow_outcome_json(&cap_suspended);
    let cap_final_json = workflow_outcome_json(&cap_resumed);

    // Form workflow transcript.
    runtime
        .inner_mut()
        .register_workflow("form_golden", Vec::new(), || {
            Box::new(FormWorkflow { stage: 0 })
        })
        .expect("register form");
    let form_suspended = runtime
        .inner_mut()
        .run_workflow("form_golden")
        .expect("run form");
    let mut fields = BTreeMap::new();
    fields.insert("name".to_owned(), InputValue::text("Grace"));
    let form_resumed = runtime
        .inner_mut()
        .provide_input(InputResponse::new("details", InputValue::Form(fields)))
        .expect("provide form");
    let form_suspend_json = workflow_outcome_json(&form_suspended);
    let form_final_json = workflow_outcome_json(&form_resumed);

    let runtime_json = json!({
        "base": runtime_base,
        "workflows": {
            "prompt": {"suspended": prompt_suspend_json, "completed": prompt_final_json},
            "capability": {"suspended": cap_suspend_json, "completed": cap_final_json},
            "form": {"suspended": form_suspend_json, "completed": form_final_json},
        },
    });

    // ---- VBA macros/forms/capabilities ----
    let vba_bytes = read_fixture("macro-vba.bin");
    let project = teburu::vba::parse_project(&vba_bytes).expect("parse vba");
    let summary = teburu::vba::summarize_project(&project);
    let procedures = teburu::vba::project_procedures(&project).expect("procedures");

    let program = Program::from_project(&project, &teburu::teburu_vba::ParserLimits::default())
        .expect("program");
    let mut host = SandboxHost::new();
    host.now_serial = Some(45000.5);
    host.timer_seconds = Some(3661.25);
    host.locale = "en-US".to_owned();
    host.rng_seed = 99;
    let mut env = teburu::teburu_vba::EnvironmentMap::new();
    env.insert("MODE", "prod").expect("env");
    host.environment = env;
    host.vfs = teburu::teburu_vba::VirtualFileSystem::sandbox();
    let mut interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    let mut session = VbaSession::new(interpreter);

    let add_report = match session.start("Add", &[VbaValue::Long(2), VbaValue::Long(3)]) {
        SessionOutcome::Completed(report) => report,
        other => panic!("Add failed: {other:?}"),
    };
    let env_report = match session.start("UseEnv", &[]) {
        SessionOutcome::Completed(report) => report,
        other => panic!("UseEnv failed: {other:?}"),
    };
    let write_report = match session.start("WriteFile", &[]) {
        SessionOutcome::Completed(report) => report,
        other => panic!("WriteFile failed: {other:?}"),
    };
    let net_report = {
        let mut host = SandboxHost::new();
        let policy = teburu::teburu_vba::NetworkPolicy::allow(["example.com"]);
        let transport = teburu::teburu_vba::MockTransport::new().with_route(
            "GET",
            "https://example.com/data",
            teburu::teburu_vba::MockResponse::ok_text("pong"),
        );
        host = host.with_network(policy, transport);
        let program = Program::from_project(&project, &teburu::teburu_vba::ParserLimits::default())
            .expect("program");
        let mut interpreter =
            Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
        interpreter.enable_object_model();
        interpreter.enable_default_object_factories();
        let mut session = VbaSession::new(interpreter);
        match session.start("DoHttp", &[]) {
            SessionOutcome::Completed(report) => report,
            other => panic!("DoHttp failed: {other:?}"),
        }
    };
    // Resumable InputBox transcript on a fresh session.
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let program = Program::from_project(&project, &teburu::teburu_vba::ParserLimits::default())
        .expect("program");
    let mut interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    let mut ask_session = VbaSession::new(interpreter);
    let ask_suspended = ask_session.start("Ask", &[]);
    let pending_id = match &ask_suspended {
        SessionOutcome::InputRequired { pending, .. } => pending.id.clone(),
        other => panic!("Ask did not suspend: {other:?}"),
    };
    let ask_report = match ask_session
        .provide_input(&pending_id, "Ada")
        .expect("resume ask")
    {
        SessionOutcome::Completed(report) => report,
        other => panic!("Ask did not complete: {other:?}"),
    };

    // Form project fixture.
    let form_project_bytes = read_fixture("form-vba.bin");
    let form_project = teburu::vba::parse_project(&form_project_bytes).expect("parse form project");
    let form_model = parse_project_forms(&form_project).expect("forms");
    let program =
        Program::from_project(&form_project, &teburu::teburu_vba::ParserLimits::default())
            .expect("form program");
    let mut form_host = SandboxHost::new();
    form_host.defer_forms = true;
    let mut interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(form_host));
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    interpreter.set_forms(form_model);
    let mut form_session = VbaSession::new(interpreter);
    let form_suspended = form_session.start("AskForm", &[]);
    let form_pending_id = match &form_suspended {
        SessionOutcome::InputRequired { pending, .. } => pending.id.clone(),
        other => panic!("AskForm did not suspend: {other:?}"),
    };
    let mut form_values = BTreeMap::new();
    form_values.insert("Name".to_owned(), "Ada".to_owned());
    let form_report = match form_session
        .provide_capability(
            &form_pending_id,
            VbaCapabilityResult::Form(teburu::teburu_vba::FormResponse {
                values: form_values,
                cancelled: false,
            }),
        )
        .expect("provide form")
    {
        SessionOutcome::Completed(report) => report,
        other => panic!("AskForm did not complete: {other:?}"),
    };

    let vba_json = json!({
        "summary": {
            "name": summary.name,
            "protected": summary.protected,
            "executable": summary.executable,
            "modules": summary.modules,
            "warningCount": summary.warning_count,
            "referenceCount": summary.reference_count,
        },
        "procedures": procedures,
        "macros": {
            "Add": {"type":"Long","value": match add_report.result { Some(VbaValue::Long(value)) => json!(value), _ => JsonValue::Null }},
            "UseEnv": {"type":"String","value": match env_report.result { Some(VbaValue::String(ref text)) => json!(text), _ => JsonValue::Null }},
            "WriteFile": {
                "state": match write_report.state { teburu::teburu_vba::SessionState::Completed => "completed", other => panic!("write state {other:?}") },
                "steps": write_report.steps,
                "fileEffects": write_report.file_effects().iter().map(|effect| json!({"kind":"write","path":effect.path,"bytes":effect.bytes})).collect::<Vec<_>>(),
            },
            "DoHttp": {
                "type":"String","value": match net_report.result { Some(VbaValue::String(ref text)) => json!(text), _ => JsonValue::Null },
                "networkEffects": net_report.network_effects().iter().map(|effect| json!({"method":effect.method,"url":effect.url,"status":effect.status,"responseBytes":effect.response_bytes})).collect::<Vec<_>>(),
            },
            "Ask": {
                "suspendedPrompt": match &ask_suspended { SessionOutcome::InputRequired { pending, .. } => match &pending.kind { teburu::teburu_vba::PendingInteractionKind::Input(request) => request.prompt.clone(), _ => String::new() }, _ => String::new() },
                "type":"String","value": match ask_report.result { Some(VbaValue::String(ref text)) => json!(text), _ => JsonValue::Null },
                "steps": ask_report.steps,
                "resumes": ask_report.resumes,
            },
            "AskForm": {
                "suspendedKind": match &form_suspended { SessionOutcome::InputRequired { pending, .. } => pending.kind_name(), _ => "" },
                "events": form_report.events.iter().map(|event| match event {
                    teburu::teburu_vba::ExecutionEvent::FormShown { form, .. } => json!({"type":"form_shown","form":form}),
                    teburu::teburu_vba::ExecutionEvent::FormResult { form, cancelled } => json!({"type":"form_result","form":form,"cancelled":cancelled}),
                    other => json!({"type": other.to_string()}),
                }).collect::<Vec<_>>(),
                "type":"String","value": match form_report.result { Some(VbaValue::String(ref text)) => json!(text), _ => JsonValue::Null },
            },
        },
    });

    // ---- New math/linear-algebra/text/ETS kernel parity ----
    let kernel_bytes = read_fixture("kernels.xlsx");
    let kernel_imported = ImportedWorkbook::from_bytes(&kernel_bytes).expect("import kernels");
    let kernel_document = kernel_imported.into_document();
    let kernel_eval =
        teburu::workbook::evaluate_document(&kernel_document).expect("evaluate kernels");
    let kernel_sheet_id = kernel_document
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("kernel sheet")
        .id()
        .clone();
    let kernel_cells = [
        "A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "A9", "A10", "A11", "A12", "A13",
    ];
    let mut kernel_values = BTreeMap::new();
    for cell in kernel_cells {
        let addr = CellAddr::parse_a1(cell).expect("kernel addr");
        let value = kernel_eval
            .cell_value(&kernel_sheet_id, addr)
            .unwrap_or_else(|| panic!("missing kernel cell {cell}"));
        let output = teburu::teburu_runtime::raw_output_from_calc(value).expect("calc output");
        kernel_values.insert(cell.to_owned(), output_json(&output));
    }
    let kernel_diagnostics: Vec<String> = kernel_eval
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.clone())
        .collect();
    let kernels_json = json!({
        "fixture": "kernels.xlsx",
        "formulaCells": kernel_cells,
        "values": kernel_values,
        "diagnosticCodes": kernel_diagnostics,
    });

    json!({
        "schema": "teburu.wasm.parity-golden.v1",
        "tolerancePolicy": {
            "exact": ["graph structure/ids", "diagnostic codes", "bundle canonical JSON hashes", "emitted workbook byte hashes", "runtime outputs", "VBA results", "text/error kernel outputs"],
            "tolerance": "none for deterministic golden vectors; kernel numeric outputs (trigonometry/matrix/ETS) are compared with absolute/relative tolerance 1e-12 across native/WASM; approximate Excel math semantics remain tracked in docs/UNVERIFIED-PARITY.md",
        },
        "workbook": workbook_json,
        "runtime": runtime_json,
        "vba": vba_json,
        "kernels": kernels_json,
    })
}

fn crate_cell_formula(
    document: &teburu::teburu_core::document::WorkbookDocument,
    sheet: &str,
    cell: &str,
) -> JsonValue {
    let Some(sheet) = document.workbook().sheet_by_name(sheet) else {
        return JsonValue::Null;
    };
    let Some(cell) = sheet.cell(CellAddr::parse_a1(cell).expect("cell")) else {
        return JsonValue::Null;
    };
    cell.formula()
        .map(|formula| JsonValue::String(formula.raw_text().to_owned()))
        .unwrap_or(JsonValue::Null)
}

#[test]
fn native_golden_matches_checked_in_vectors() {
    let golden = compute_golden();
    let canonical =
        teburu::teburu_wire::json::to_canonical_string(&golden).expect("canonical golden");
    let path = fixtures_dir().join("golden.json");
    if std::env::var("TEBURU_UPDATE_GOLDEN").as_deref() == Ok("1") {
        let pretty = serde_json::to_string_pretty(&golden).expect("pretty golden") + "\n";
        fs::write(&path, pretty).expect("write golden");
        return;
    }
    let stored = fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "read {} (run with TEBURU_UPDATE_GOLDEN=1): {error}",
            path.display()
        )
    });
    let stored_value: JsonValue = serde_json::from_str(&stored).expect("parse golden");
    let stored_canonical =
        teburu::teburu_wire::json::to_canonical_string(&stored_value).expect("canonical stored");
    assert_eq!(
        canonical, stored_canonical,
        "native golden drift; regenerate with TEBURU_UPDATE_GOLDEN=1 after review"
    );
}
