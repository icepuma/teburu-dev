//! End-to-end CLI integration tests (M9-19/M9-33/M11-05 first slice).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use teburu::runtime::manifest_to_json;
use teburu::teburu_core::{CellValue, Limits};
use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputBinding, InputValue, OutputBinding,
};
use teburu::teburu_wire::json::{JsonLimits, JsonValue, parse_str};
use teburu::teburu_wire::runtime::InputValuesDocumentDto;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "teburu-cli-test-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> String {
        let path = self.path(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, bytes).expect("write temp file");
        path.to_string_lossy().into_owned()
    }

    fn write_str(&self, name: &str, text: &str) -> String {
        self.write(name, text.as_bytes())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct CliOutput {
    code: i32,
    stdout: String,
    stderr: String,
}

impl CliOutput {
    fn json(&self) -> JsonValue {
        parse_str(self.stdout.trim_end(), &JsonLimits::DEFAULT).unwrap_or_else(|error| {
            panic!("invalid stdout JSON: {error}\nstdout:\n{}", self.stdout)
        })
    }

    fn error_json(&self) -> JsonValue {
        parse_str(self.stderr.trim_end(), &JsonLimits::DEFAULT).unwrap_or_else(|error| {
            panic!("invalid stderr JSON: {error}\nstderr:\n{}", self.stderr)
        })
    }
}

fn run_cli(args: &[&str]) -> CliOutput {
    let output = Command::new(env!("CARGO_BIN_EXE_teburu"))
        .args(args)
        .output()
        .expect("spawn teburu");
    CliOutput {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn quote_xlsx_bytes() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet
        .set_value("A1", CellValue::number(2.0).expect("finite"))
        .expect("A1");
    sheet
        .set_value("A2", CellValue::number(9.5).expect("finite"))
        .expect("A2");
    sheet.set_formula("A3", "=A1*A2").expect("A3");
    sheet
        .set_formula("A4", "=IF(A3>100,\"high\",\"low\")")
        .expect("A4");
    builder.build().expect("quote xlsx")
}

fn broken_xlsx_bytes() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet
        .set_value("A1", CellValue::number(2.0).expect("finite"))
        .expect("A1");
    sheet
        .set_value("A2", CellValue::number(9.5).expect("finite"))
        .expect("A2");
    sheet.set_formula("A3", "=A1*A2").expect("A3");
    sheet
        .set_formula("A4", "=IF(A3>100,\"high\",\"low\")")
        .expect("A4");
    sheet.set_formula("C1", "=1/0").expect("C1");
    builder.build().expect("broken xlsx")
}

fn opaque_xlsx_bytes() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_formula("A1", "=SUM(")
        .expect("A1");
    builder.build().expect("opaque xlsx")
}

fn quote_manifest() -> BindingManifest {
    BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "price",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "label",
            BindingTarget::cell("Sheet1", "A4").expect("target"),
            BindingType::Text,
        ))
}

fn broken_manifest() -> BindingManifest {
    let mut manifest = quote_manifest();
    manifest.add_output(OutputBinding::new(
        "broken",
        BindingTarget::cell("Sheet1", "C1").expect("target"),
        BindingType::Any,
    ));
    manifest
}

fn empty_manifest_json() -> String {
    r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[],"outputs":[]}"#.to_owned()
}

fn inputs_json(quantity: f64, price: f64) -> String {
    let mut named = BTreeMap::new();
    named.insert("quantity".to_owned(), InputValue::Number(quantity));
    named.insert("price".to_owned(), InputValue::Number(price));
    InputValuesDocumentDto::from_inputs(&named, &[])
        .expect("inputs document")
        .to_canonical_json_string()
        .expect("inputs json")
}

fn empty_inputs_json() -> String {
    r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{}}"#.to_owned()
}

fn setup_quote(temp: &TempDir) -> (String, String) {
    let workbook = temp.write("quote.xlsx", quote_xlsx_bytes());
    let manifest = temp.write_str(
        "manifest.json",
        &manifest_to_json(&quote_manifest()).expect("manifest json"),
    );
    (workbook, manifest)
}

#[test]
fn validate_full_static_policy_and_errors() {
    let temp = TempDir::new("validate");
    let (workbook, manifest) = setup_quote(&temp);
    let inputs = temp.write_str("inputs.json", &inputs_json(5.0, 4.0));

    let output = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &manifest,
        "--mode",
        "full",
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    let value = output.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.runtime.validation.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("ok"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("mode"))
            .and_then(JsonValue::as_str),
        Some("full")
    );

    let output = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &manifest,
        "--mode=static",
        "--lenient",
        "--output",
        &temp.path("report.json").to_string_lossy(),
    ]);
    assert_eq!(output.code, 0);
    assert!(output.stdout.is_empty());
    let report_text = fs::read_to_string(temp.path("report.json")).expect("report file");
    let report = parse_str(&report_text, &JsonLimits::DEFAULT).expect("report json");
    assert_eq!(
        report
            .as_object()
            .and_then(|o| o.get("mode"))
            .and_then(JsonValue::as_str),
        Some("static_only")
    );

    // Syntax error formula is caught by static validation.
    let opaque = temp.write("opaque.xlsx", opaque_xlsx_bytes());
    let opaque_manifest = temp.write_str(
        "opaque-manifest.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[],"outputs":[{"name":"bad","target":{"kind":"cell","sheet":"Sheet1","cell":"A1"},"value_type":{"kind":"any"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":""}]}"#,
    );
    let output = run_cli(&[
        "validate",
        &opaque,
        "--manifest",
        &opaque_manifest,
        "--mode",
        "static",
        "--strict",
    ]);
    assert_eq!(output.code, 1, "stderr: {}", output.stderr);
    let value = output.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("ok"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    let diagnostics = value
        .as_object()
        .and_then(|o| o.get("diagnostics"))
        .and_then(JsonValue::as_array)
        .expect("diagnostics");
    assert!(diagnostics.iter().any(|d| {
        d.as_object()
            .and_then(|o| o.get("code"))
            .and_then(JsonValue::as_str)
            .is_some_and(|code| code.starts_with("TB-CALC-FORMULA"))
    }));

    // Error workbook strict vs lenient policy changes outputs_allowed.
    let broken = temp.write("broken.xlsx", broken_xlsx_bytes());
    let broken_manifest = temp.write_str(
        "broken-manifest.json",
        &manifest_to_json(&broken_manifest()).expect("json"),
    );
    let strict = run_cli(&[
        "validate",
        &broken,
        "--manifest",
        &broken_manifest,
        "--strict",
    ]);
    assert_eq!(strict.code, 1);
    let strict_value = strict.json();
    assert_eq!(
        strict_value
            .as_object()
            .and_then(|o| o.get("outputs_allowed"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    let lenient = run_cli(&[
        "validate",
        &broken,
        "--manifest",
        &broken_manifest,
        "--lenient",
    ]);
    assert_eq!(lenient.code, 1);
    let lenient_value = lenient.json();
    assert_eq!(
        lenient_value
            .as_object()
            .and_then(|o| o.get("outputs_allowed"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    // Inputs flag is not used by validate; bad mode/args are deterministic usage errors.
    let output = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &manifest,
        "--mode",
        "wild",
    ]);
    assert_eq!(output.code, 2);
    let error = output.error_json();
    assert_eq!(
        error
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.error.v1")
    );
    assert_eq!(
        error
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("usage")
    );
    let _ = inputs;
}

#[test]
fn run_inputs_recalc_outputs_json_and_validation_policy() {
    let temp = TempDir::new("run");
    let (workbook, manifest) = setup_quote(&temp);
    let inputs = temp.write_str("inputs.json", &inputs_json(5.0, 4.0));
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    let value = output.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.run-result.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("ready")
    );
    let outputs = value
        .as_object()
        .and_then(|o| o.get("outputs"))
        .and_then(JsonValue::as_object)
        .expect("outputs");
    assert_eq!(
        outputs
            .get("total")
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_f64),
        Some(20.0)
    );
    assert_eq!(
        outputs
            .get("label")
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("low")
    );
    let validation = value
        .as_object()
        .and_then(|o| o.get("validation"))
        .and_then(JsonValue::as_object)
        .expect("validation");
    assert_eq!(
        validation.get("ok").and_then(JsonValue::as_bool),
        Some(true)
    );

    // Direct cell input combined with named inputs.
    let direct_inputs = r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"price":{"kind":"number","value":2.0}},"cells":[{"sheet":"Sheet1","cell":"A1","value":{"kind":"number","value":7.0}}]}"#;
    let direct_path = temp.write_str("direct-inputs.json", direct_inputs);
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &direct_path,
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    let value = output.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .and_then(|o| o.get("total"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_f64),
        Some(14.0)
    );

    // Broken workbook: lenient surfaces outputs alongside errors (exit 1);
    // strict blocks outputs (exit 1, outputs null).
    let broken = temp.write("broken.xlsx", broken_xlsx_bytes());
    let broken_manifest = temp.write_str(
        "broken-manifest.json",
        &manifest_to_json(&broken_manifest()).expect("json"),
    );
    let broken_inputs = temp.write_str("broken-inputs.json", &inputs_json(2.0, 3.0));
    let lenient = run_cli(&[
        "run",
        &broken,
        "--manifest",
        &broken_manifest,
        "--inputs",
        &broken_inputs,
    ]);
    assert_eq!(lenient.code, 1, "stderr: {}", lenient.stderr);
    let lenient_value = lenient.json();
    assert!(
        lenient_value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .is_some_and(JsonValue::is_object)
    );
    assert_eq!(
        lenient_value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .and_then(|o| o.get("broken"))
            .and_then(|o| o.get("kind"))
            .and_then(JsonValue::as_str),
        Some("error")
    );
    let strict = run_cli(&[
        "run",
        &broken,
        "--manifest",
        &broken_manifest,
        "--inputs",
        &broken_inputs,
        "--strict",
    ]);
    assert_eq!(strict.code, 1);
    let strict_value = strict.json();
    assert_eq!(
        strict_value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .and_then(JsonValue::as_str),
        None
    );
    assert!(
        strict_value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .is_some_and(JsonValue::is_null)
    );

    // Bad input type is an API error (exit 2, stderr JSON kind runtime).
    let bad_inputs = temp.write_str(
        "bad-inputs.json",
        r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"quantity":{"kind":"text","value":"nope"}}}"#,
    );
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &bad_inputs,
    ]);
    assert_eq!(output.code, 2);
    let error = output.error_json();
    assert_eq!(
        error
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("runtime")
    );

    // Malformed inputs schema is an inputs error (exit 2).
    let malformed = temp.write_str(
        "malformed-inputs.json",
        r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{},"extra":1}"#,
    );
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &malformed,
    ]);
    assert_eq!(output.code, 2);
    let error = output.error_json();
    assert_eq!(
        error
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("inputs")
    );
}

fn workflow_setup(temp: &TempDir) -> (String, String, String) {
    let workbook = temp.write("quote.xlsx", quote_xlsx_bytes());
    let manifest = temp.write_str("manifest.json", &empty_manifest_json());
    let inputs = temp.write_str("inputs.json", &empty_inputs_json());
    (workbook, manifest, inputs)
}

fn run_workflow(
    workbook: &str,
    manifest: &str,
    inputs: &str,
    workflow: &str,
    extra: &[&str],
) -> CliOutput {
    let mut args = vec![
        "run",
        workbook,
        "--manifest",
        manifest,
        "--inputs",
        inputs,
        "--workflow",
        workflow,
    ];
    args.extend_from_slice(extra);
    run_cli(&args)
}

#[test]
fn run_workflow_prompt_suspend_resume_decline_and_prefill() {
    let temp = TempDir::new("workflow-prompt");
    let (workbook, manifest, inputs) = workflow_setup(&temp);

    let suspended = run_workflow(&workbook, &manifest, &inputs, "prompt", &[]);
    assert_eq!(suspended.code, 3, "stderr: {}", suspended.stderr);
    let value = suspended.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("input_required")
    );
    let pending = value
        .as_object()
        .and_then(|o| o.get("pending_inputs"))
        .and_then(JsonValue::as_array)
        .expect("pending inputs");
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0]
            .as_object()
            .and_then(|o| o.get("id"))
            .and_then(JsonValue::as_str),
        Some("prompt")
    );
    assert_eq!(
        pending[0]
            .as_object()
            .and_then(|o| o.get("spec"))
            .and_then(|s| s.get("kind"))
            .and_then(|k| k.get("kind"))
            .and_then(JsonValue::as_str),
        Some("prompt")
    );
    let messages = value
        .as_object()
        .and_then(|o| o.get("messages"))
        .and_then(JsonValue::as_array)
        .expect("messages");
    assert!(!messages.is_empty());

    let responses = temp.write_str(
        "responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"inputs":{"prompt":{"kind":"text","value":"Ada"}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "prompt",
        &["--responses", &responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("completed")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("value"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("Ada")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("pending_inputs"))
            .and_then(JsonValue::as_array)
            .map(Vec::len),
        Some(0)
    );

    let declined = temp.write_str(
        "decline.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"declined_inputs":["prompt"]}"#,
    );
    let result = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "prompt",
        &["--responses", &declined],
    );
    assert_eq!(result.code, 1, "stderr: {}", result.stderr);
    let value = result.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("failed")
    );
    let diagnostics = value
        .as_object()
        .and_then(|o| o.get("diagnostics"))
        .and_then(JsonValue::as_array)
        .expect("diagnostics");
    assert!(diagnostics.iter().any(|d| {
        d.as_object()
            .and_then(|o| o.get("code"))
            .and_then(JsonValue::as_str)
            == Some("USER_DECLINED")
    }));

    // Prefill resolves before suspension without needing responses.
    let prefill = temp.write_str(
        "prefill.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"inputs":{"value":{"kind":"text","value":"Prefilled"}}}"#,
    );
    let prefilled = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "prompt",
        &["--prefill", &prefill],
    );
    assert_eq!(prefilled.code, 0, "stderr: {}", prefilled.stderr);
    let value = prefilled.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("completed")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("value"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("Prefilled")
    );

    // Invalid response plan schema fails closed.
    let bad_plan = temp.write_str(
        "bad-plan.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":2,"inputs":{}}"#,
    );
    let result = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "prompt",
        &["--responses", &bad_plan],
    );
    assert_eq!(result.code, 2);
    assert_eq!(
        result
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("automation")
    );
}

#[test]
fn run_workflow_form_vfs_http_host_object_and_pending_capability() {
    let temp = TempDir::new("workflow-capability");
    let (workbook, manifest, inputs) = workflow_setup(&temp);

    let form_suspended = run_workflow(&workbook, &manifest, &inputs, "form", &[]);
    assert_eq!(form_suspended.code, 3);
    let value = form_suspended.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("input_required")
    );
    let pending = value
        .as_object()
        .and_then(|o| o.get("pending_inputs"))
        .and_then(JsonValue::as_array)
        .expect("pending");
    assert_eq!(
        pending[0]
            .as_object()
            .and_then(|o| o.get("spec"))
            .and_then(|s| s.get("kind"))
            .and_then(|k| k.get("kind"))
            .and_then(JsonValue::as_str),
        Some("form")
    );
    let form_fields = pending[0]
        .as_object()
        .and_then(|o| o.get("spec"))
        .and_then(|s| s.get("kind"))
        .and_then(|k| k.get("form"))
        .and_then(|f| f.get("fields"))
        .and_then(JsonValue::as_array)
        .expect("form fields");
    assert_eq!(form_fields.len(), 3);

    let form_responses = temp.write_str(
        "form-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"inputs":{"form":{"kind":"form","fields":{"name":{"kind":"text","value":"Ada"},"quantity":{"kind":"integer","value":3},"priority":{"kind":"text","value":"high"}}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "form",
        &["--responses", &form_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("name"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("Ada")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("quantity"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(3)
    );

    let vfs_responses = temp.write_str(
        "vfs-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"vfs":{"kind":"vfs","result":{"kind":"data","data_base64":"aGVsbG8="}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "vfs",
        &["--responses", &vfs_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("vfs_data"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("hello")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("vfs_bytes"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(5)
    );

    let http_suspended = run_workflow(&workbook, &manifest, &inputs, "http", &[]);
    assert_eq!(http_suspended.code, 3);
    let value = http_suspended.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("capability_required")
    );
    let pending_caps = value
        .as_object()
        .and_then(|o| o.get("pending_capabilities"))
        .and_then(JsonValue::as_array)
        .expect("pending capabilities");
    assert_eq!(
        pending_caps[0]
            .as_object()
            .and_then(|o| o.get("id"))
            .and_then(JsonValue::as_str),
        Some("http")
    );
    assert_eq!(
        pending_caps[0]
            .as_object()
            .and_then(|o| o.get("policy"))
            .and_then(|p| p.get("require_consent"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );

    let http_responses = temp.write_str(
        "http-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"http":{"kind":"http","response":{"status":200,"headers":{"Content-Type":"text/plain"},"body_base64":"b2s=","final_url":"https://example.com/final"}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "http",
        &["--responses", &http_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("http_status"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(200)
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("http_body"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("ok")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("http_final_url"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("https://example.com/final")
    );

    let host_responses = temp.write_str(
        "host-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"host_object":{"kind":"host_object","handle":"obj:Scripting.Dictionary","properties":{"alpha":"1","beta":"2"}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "host_object",
        &["--responses", &host_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("host_handle"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("obj:Scripting.Dictionary")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("host_properties"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("alpha=1;beta=2")
    );

    let denied_responses = temp.write_str(
        "denied-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"http":{"kind":"denied","reason":"policy"}}}"#,
    );
    let failed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "http",
        &["--responses", &denied_responses],
    );
    assert_eq!(failed.code, 1);
    assert_eq!(
        failed
            .json()
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("failed")
    );
}

#[test]
fn explain_cell_output_and_not_found() {
    let temp = TempDir::new("explain");
    let workbook = temp.write("broken.xlsx", broken_xlsx_bytes());
    let manifest = temp.write_str(
        "manifest.json",
        &manifest_to_json(&broken_manifest()).expect("json"),
    );
    let inputs = temp.write_str("inputs.json", &inputs_json(2.0, 3.0));

    let cell = run_cli(&[
        "explain",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--target",
        "Sheet1!C1",
    ]);
    assert_eq!(cell.code, 0, "stderr: {}", cell.stderr);
    let value = cell.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.explain-result.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("found"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    let explanation = value
        .as_object()
        .and_then(|o| o.get("explanation"))
        .and_then(JsonValue::as_object)
        .expect("explanation");
    assert_eq!(
        explanation.get("error").and_then(JsonValue::as_str),
        Some("#DIV/0!")
    );
    assert_eq!(
        explanation.get("kind").and_then(JsonValue::as_str),
        Some("div0")
    );
    assert!(
        explanation
            .get("root_causes")
            .and_then(JsonValue::as_array)
            .is_some_and(|roots| !roots.is_empty())
    );

    let output = run_cli(&[
        "explain",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--target",
        "output:broken",
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    let value = output.json();
    let explanation = value
        .as_object()
        .and_then(|o| o.get("explanation"))
        .and_then(JsonValue::as_object)
        .expect("explanation");
    assert_eq!(
        explanation
            .get("target")
            .and_then(|t| t.get("kind"))
            .and_then(JsonValue::as_str),
        Some("output")
    );

    let not_error = run_cli(&[
        "explain",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--target",
        "Sheet1!A3",
    ]);
    assert_eq!(not_error.code, 1);
    let value = not_error.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("found"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert!(
        value
            .as_object()
            .and_then(|o| o.get("explanation"))
            .is_some_and(JsonValue::is_null)
    );

    let bad_target = run_cli(&[
        "explain",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--target",
        "not-a-target",
    ]);
    assert_eq!(bad_target.code, 2);
    assert_eq!(
        bad_target
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("usage")
    );
}

#[test]
fn info_emit_and_bundle_export_import_roundtrips() {
    let temp = TempDir::new("bundle");
    let (workbook, manifest) = setup_quote(&temp);
    let original = quote_xlsx_bytes();

    let info = run_cli(&["info", &workbook]);
    assert_eq!(info.code, 0, "stderr: {}", info.stderr);
    let value = info.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.info-result.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("format"))
            .and_then(JsonValue::as_str),
        Some("xlsx")
    );

    let emitted_path = temp.path("emitted.xlsx");
    let emitted = run_cli(&[
        "emit",
        &workbook,
        "--output",
        &emitted_path.to_string_lossy(),
    ]);
    assert_eq!(emitted.code, 0, "stderr: {}", emitted.stderr);
    assert_eq!(fs::read(&emitted_path).expect("emitted file"), original);
    assert_eq!(
        emitted
            .json()
            .as_object()
            .and_then(|o| o.get("f0_byte_identical"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    let json_bundle = temp.path("bundle.json");
    let exported_json = run_cli(&[
        "bundle",
        "export",
        &workbook,
        "--output",
        &json_bundle.to_string_lossy(),
        "--format",
        "json",
    ]);
    assert_eq!(exported_json.code, 0, "stderr: {}", exported_json.stderr);
    assert_eq!(
        exported_json
            .json()
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.bundle-export-result.v1")
    );
    let imported_path = temp.path("restored.json.xlsx");
    let imported = run_cli(&[
        "bundle",
        "import",
        &json_bundle.to_string_lossy(),
        "--output",
        &imported_path.to_string_lossy(),
    ]);
    assert_eq!(imported.code, 0, "stderr: {}", imported.stderr);
    assert_eq!(fs::read(&imported_path).expect("imported xlsx"), original);

    let zip_bundle = temp.path("bundle.zip");
    let exported_zip = run_cli(&[
        "bundle",
        "export",
        &workbook,
        "--output",
        &zip_bundle.to_string_lossy(),
        "--format",
        "zip",
    ]);
    assert_eq!(exported_zip.code, 0, "stderr: {}", exported_zip.stderr);
    let restored_zip = temp.path("restored-zip.xlsx");
    let imported_zip = run_cli(&[
        "bundle",
        "import",
        &zip_bundle.to_string_lossy(),
        "--output",
        &restored_zip.to_string_lossy(),
    ]);
    assert_eq!(imported_zip.code, 0, "stderr: {}", imported_zip.stderr);
    assert_eq!(fs::read(&restored_zip).expect("zip restored"), original);

    let ndjson_dir = temp.path("bundle-ndjson");
    let exported_ndjson = run_cli(&[
        "bundle",
        "export",
        &workbook,
        "--output",
        &ndjson_dir.to_string_lossy(),
        "--format",
        "ndjson",
    ]);
    assert_eq!(
        exported_ndjson.code, 0,
        "stderr: {}",
        exported_ndjson.stderr
    );
    assert!(ndjson_dir.join("manifest.json").is_file());
    assert!(ndjson_dir.join("nodes.ndjson").is_file());
    assert!(ndjson_dir.join("blobs").is_dir());
    let restored_ndjson = temp.path("restored-ndjson.xlsx");
    let imported_ndjson = run_cli(&[
        "bundle",
        "import",
        &ndjson_dir.to_string_lossy(),
        "--output",
        &restored_ndjson.to_string_lossy(),
    ]);
    assert_eq!(
        imported_ndjson.code, 0,
        "stderr: {}",
        imported_ndjson.stderr
    );
    assert_eq!(
        fs::read(&restored_ndjson).expect("ndjson restored"),
        original
    );

    // Tampered bundle/missing blob fails closed with exit 2 JSON error.
    let tampered_path = temp.write_str(
        "tampered.json",
        r#"{"manifest":{},"package_entries":[],"nodes":[],"edges":[],"blobs":[]}"#,
    );
    let failed = run_cli(&[
        "bundle",
        "import",
        &tampered_path,
        "--output",
        &temp.path("nope.xlsx").to_string_lossy(),
    ]);
    assert_eq!(failed.code, 2);
    assert_eq!(
        failed
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("bundle")
    );

    // Missing output flag is usage error.
    let bad_args = run_cli(&["bundle", "export", &workbook]);
    assert_eq!(bad_args.code, 2);
    assert_eq!(
        bad_args
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("usage")
    );
    let _ = manifest;
}

#[test]
fn cli_help_examples_match_documented_commands() {
    let docs = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/CLI.md"))
        .expect("docs/CLI.md");
    for command in ["validate", "run", "explain", "info", "emit"] {
        let help = run_cli(&[command, "--help"]);
        assert_eq!(help.code, 0, "{command} --help");
        assert!(
            help.stdout.contains(&format!("teburu {command} ")),
            "{command} help missing usage"
        );
        assert!(
            docs.contains(&format!("teburu {command} ")),
            "docs/CLI.md missing {command} usage example"
        );
    }
    let bundle_help = run_cli(&["bundle", "--help"]);
    assert_eq!(bundle_help.code, 0);
    for example in ["teburu bundle export", "teburu bundle import"] {
        assert!(bundle_help.stdout.contains(example));
        assert!(docs.contains(example));
    }
}

#[test]
fn help_version_and_error_reporting() {
    let help = run_cli(&["--help"]);
    assert_eq!(help.code, 0);
    assert!(help.stdout.contains("validate"));
    assert!(help.stdout.contains("run"));
    assert!(help.stdout.contains("explain"));
    assert!(help.stdout.contains("bundle export"));

    let validate_help = run_cli(&["validate", "--help"]);
    assert_eq!(validate_help.code, 0);
    assert!(validate_help.stdout.contains("--manifest"));

    let run_help = run_cli(&["run", "--help"]);
    assert_eq!(run_help.code, 0);
    for workflow in ["prompt", "form", "http", "host_object"] {
        assert!(run_help.stdout.contains(workflow));
    }

    let version = run_cli(&["--version"]);
    assert_eq!(version.code, 0);
    assert!(version.stdout.starts_with("teburu "));

    let unknown = run_cli(&["frobnicate"]);
    assert_eq!(unknown.code, 2);
    let value = unknown.error_json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.error.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("usage")
    );

    let missing = run_cli(&[
        "validate",
        "no-such-file.xlsx",
        "--manifest",
        "missing.json",
    ]);
    assert_eq!(missing.code, 2);
    assert_eq!(
        missing
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("io")
    );

    let temp = TempDir::new("bad-manifest");
    let workbook = temp.write("quote.xlsx", quote_xlsx_bytes());
    let bad_manifest = temp.write_str(
        "bad.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":2,"version":1,"inputs":[],"outputs":[]}"#,
    );
    let invalid = run_cli(&["validate", &workbook, "--manifest", &bad_manifest]);
    assert_eq!(invalid.code, 2);
    assert_eq!(
        invalid
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("schema")
    );
    let _ = Path::new(&workbook);
    let _ = Limits::default();
}

#[test]
fn run_remaining_capability_and_message_workflows() {
    let temp = TempDir::new("workflow-more");
    let (workbook, manifest, inputs) = workflow_setup(&temp);

    let message_responses = temp.write_str(
        "message-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"inputs":{"message":{"kind":"text","value":"ok"}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "message",
        &["--responses", &message_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("choice"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("ok")
    );

    let env_responses = temp.write_str(
        "env-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"environment":{"kind":"environment_lookup","value":"production"}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "environment",
        &["--responses", &env_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("env_value"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("production")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("env_present"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    let clip_responses = temp.write_str(
        "clip-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"clipboard":{"kind":"clipboard","text":"clip text","bytes_base64":"AQI="}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "clipboard",
        &["--responses", &clip_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("clipboard_text"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("clip text")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("clipboard_bytes"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(2)
    );

    let external_responses = temp.write_str(
        "external-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"external_data":{"kind":"external_data","payload_base64":"cGF5bG9hZA=="}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "external_data",
        &["--responses", &external_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("external_payload"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("payload")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("external_bytes"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(7)
    );

    let custom_responses = temp.write_str(
        "custom-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"custom":{"kind":"custom","value":{"kind":"integer","value":42}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "custom",
        &["--responses", &custom_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("custom_value"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(42)
    );
}

#[test]
fn validate_target_errors_unused_warning_and_reserved_manifest_names() {
    let temp = TempDir::new("validate-errors");
    let (workbook, manifest) = setup_quote(&temp);

    let missing_sheet_manifest = temp.write_str(
        "missing-sheet.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"x","target":{"kind":"cell","sheet":"Missing","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#,
    );
    let error = run_cli(&["validate", &workbook, "--manifest", &missing_sheet_manifest]);
    assert_eq!(error.code, 2);
    assert_eq!(
        error
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("runtime")
    );

    let reserved_manifest = temp.write_str(
        "reserved.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"teburu.reserved","target":{"kind":"cell","sheet":"Sheet1","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#,
    );
    let error = run_cli(&["validate", &workbook, "--manifest", &reserved_manifest]);
    assert_eq!(error.code, 2);
    assert_eq!(
        error
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("schema")
    );

    // Unused input binding produces a warning; validation still ok / exit 0.
    let warning_manifest = temp.write_str(
        "warning-manifest.json",
        &manifest_to_json(&quote_manifest().with_input(InputBinding::new(
            "unused",
            BindingTarget::cell("Sheet1", "E1").expect("target"),
            BindingType::Number,
        )))
        .expect("json"),
    );
    let report = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &warning_manifest,
        "--mode",
        "static",
    ]);
    assert_eq!(report.code, 0, "stderr: {}", report.stderr);
    let value = report.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("ok"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    let diagnostics = value
        .as_object()
        .and_then(|o| o.get("diagnostics"))
        .and_then(JsonValue::as_array)
        .expect("diagnostics");
    assert!(diagnostics.iter().any(|d| {
        d.as_object()
            .and_then(|o| o.get("code"))
            .and_then(JsonValue::as_str)
            == Some("TB-BIND-009")
    }));
    let _ = manifest;
}

#[test]
fn run_output_file_and_bundle_directory_missing_blob_fails_closed() {
    let temp = TempDir::new("output-and-bundle");
    let (workbook, manifest) = setup_quote(&temp);
    let inputs = temp.write_str("inputs.json", &inputs_json(3.0, 6.0));
    let result_path = temp.path("result.json");
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--output",
        &result_path.to_string_lossy(),
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    assert!(output.stdout.is_empty());
    let text = fs::read_to_string(&result_path).expect("result file");
    let value = parse_str(&text, &JsonLimits::DEFAULT).expect("result json");
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .and_then(|o| o.get("total"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_f64),
        Some(18.0)
    );

    // NDJSON export, remove a blob, and verify import fails closed with exit 2.
    let ndjson_dir = temp.path("bundle-dir");
    let exported = run_cli(&[
        "bundle",
        "export",
        &workbook,
        "--output",
        &ndjson_dir.to_string_lossy(),
        "--format",
        "ndjson",
    ]);
    assert_eq!(exported.code, 0, "stderr: {}", exported.stderr);
    let blob_to_remove = fs::read_dir(ndjson_dir.join("blobs"))
        .expect("read blobs")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .next()
        .expect("blob file");
    fs::remove_file(blob_to_remove).expect("remove blob");
    let import_output = run_cli(&[
        "bundle",
        "import",
        &ndjson_dir.to_string_lossy(),
        "--output",
        &temp.path("out.xlsx").to_string_lossy(),
    ]);
    assert_eq!(import_output.code, 2);
    assert_eq!(
        import_output
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("bundle")
    );
}

#[test]
fn cli_quote_calculator_scenario_run_and_validate_parity() {
    let temp = TempDir::new("scenario-quote");
    let (workbook, manifest) = setup_quote(&temp);
    let inputs = temp.write_str("inputs.json", &inputs_json(10.0, 50.0));
    let validate = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &manifest,
        "--mode",
        "static",
    ]);
    assert_eq!(validate.code, 0, "stderr: {}", validate.stderr);
    let run = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
    ]);
    assert_eq!(run.code, 0, "stderr: {}", run.stderr);
    let value = run.json();
    let outputs = value
        .as_object()
        .and_then(|object| object.get("outputs"))
        .and_then(JsonValue::as_object)
        .expect("outputs");
    assert_eq!(
        outputs
            .get("total")
            .and_then(|value| value.as_object())
            .and_then(|object| object.get("value"))
            .and_then(JsonValue::as_f64),
        Some(500.0)
    );
    assert_eq!(
        outputs
            .get("label")
            .and_then(|value| value.as_object())
            .and_then(|object| object.get("value"))
            .and_then(JsonValue::as_str),
        Some("high")
    );
}

#[test]
fn cli_extended_manifest_invalid_target_role_is_schema_error() {
    let temp = TempDir::new("extended-manifest");
    let workbook = temp.write("quote.xlsx", quote_xlsx_bytes());
    let manifest = temp.write_str(
        "manifest.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"bad","target":{"kind":"spill","sheet":"Sheet1","anchor":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#,
    );
    let output = run_cli(&["validate", &workbook, "--manifest", &manifest]);
    assert_eq!(output.code, 2);
    let error = output.error_json();
    assert_eq!(
        error
            .as_object()
            .and_then(|object| object.get("error"))
            .and_then(|value| value.as_object())
            .and_then(|object| object.get("kind"))
            .and_then(JsonValue::as_str),
        Some("schema")
    );
}
