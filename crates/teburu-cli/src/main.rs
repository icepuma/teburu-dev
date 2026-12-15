//! Command-line interface for the Teburu workbook runtime.
//!
//! Commands: `validate`, `run`, `explain`, `info`, `emit`, and `bundle
//! export|import`. All commands are deterministic, never perform ambient
//! network access or render UI, and report machine-readable canonical JSON.
//! See `docs/CLI.md` for the full schema and exit-code contract.

mod automation;
mod workflows;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use automation::AutomationPlan;
use serde_json::{Map as JsonMap, Value, json};
use teburu::FacadeError;
use teburu::bundle::{
    emit_bundle, export_bundle_json_bytes, export_bundle_ndjson, export_bundle_zip_bytes,
    import_bundle_json_bytes, import_bundle_ndjson, import_bundle_zip_bytes,
};
use teburu::runtime::Runtime;
use teburu::teburu_runtime::{
    CapabilityRequest, CapabilityResult, InputRequest, InputResponse, LintConfig, RecalcMode,
    RequestId, RunOutcome, RuntimeError, RuntimeOptions, SessionState, ValidationMode,
    ValidationOptions, ValidationPolicy,
};
use teburu::wire::json::{JsonLimits, JsonValue, parse_str, to_canonical_string_exact};
use teburu::wire::runtime::{
    InputValuesDocumentDto, RuntimeWireError, SessionSnapshotDto, encode_diagnostics_json,
    encode_validation_report_json,
};
use teburu::workbook::{ImportedWorkbook, manifest_from_json_bytes};

const EXIT_OK: u8 = 0;
const EXIT_ERRORS: u8 = 1;
const EXIT_USAGE: u8 = 2;
const EXIT_SUSPENDED: u8 = 3;

const MAX_AUTOMATION_STEPS: usize = 256;

#[derive(Debug)]
struct CliError {
    kind: &'static str,
    message: String,
}

impl CliError {
    fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    fn usage(message: impl Into<String>) -> Self {
        Self::new("usage", message)
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.kind, self.message)
    }
}

impl From<FacadeError> for CliError {
    fn from(error: FacadeError) -> Self {
        let kind = match &error {
            FacadeError::Ooxml(_) => "ooxml",
            FacadeError::Bundle(_) => "bundle",
            FacadeError::RuntimeWire(_) => "schema",
            FacadeError::Runtime(_) => "runtime",
            FacadeError::Workbook(_) => "workbook",
            FacadeError::Document(_) => "document",
            FacadeError::Evaluation(_) => "evaluation",
            FacadeError::Vba(_) | FacadeError::VbaParse(_) | FacadeError::VbaRuntime(_) => "vba",
        };
        Self::new(kind, error.to_string())
    }
}

impl From<RuntimeError> for CliError {
    fn from(error: RuntimeError) -> Self {
        Self::new("runtime", error.to_string())
    }
}

impl From<RuntimeWireError> for CliError {
    fn from(error: RuntimeWireError) -> Self {
        Self::new("schema", error.to_string())
    }
}

impl From<serde_json::Error> for CliError {
    fn from(error: serde_json::Error) -> Self {
        Self::new("json", error.to_string())
    }
}

impl From<teburu::wire::JsonError> for CliError {
    fn from(error: teburu::wire::JsonError) -> Self {
        Self::new("json", error.to_string())
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        Self::new("io", error.to_string())
    }
}

#[derive(Debug, Default)]
struct Options {
    positionals: Vec<String>,
    values: BTreeMap<String, String>,
    switches: BTreeSet<String>,
}

impl Options {
    fn flag(&self, name: &str) -> bool {
        self.switches.contains(name)
    }

    fn value(&self, names: &[&str]) -> Option<&str> {
        names
            .iter()
            .find_map(|name| self.values.get(*name).map(String::as_str))
    }

    fn required(&self, names: &[&str], label: &str) -> Result<&str, CliError> {
        self.value(names)
            .ok_or_else(|| CliError::usage(format!("missing required option {label}")))
    }

    fn single_positional(&self, label: &str) -> Result<&str, CliError> {
        match self.positionals.as_slice() {
            [only] => Ok(only.as_str()),
            [] => Err(CliError::usage(format!(
                "missing required argument <{label}>"
            ))),
            _ => Err(CliError::usage(format!(
                "unexpected extra positional argument(s) after <{label}>: {}",
                self.positionals[1..].join(" ")
            ))),
        }
    }
}

fn parse_options(
    args: &[String],
    value_flags: &[&str],
    switch_flags: &[&str],
) -> Result<Options, CliError> {
    let mut options = Options::default();
    let mut index = 0usize;
    while index < args.len() {
        let token = &args[index];
        if token == "--" {
            options
                .positionals
                .extend(args[index + 1..].iter().cloned());
            break;
        }
        if token.starts_with('-') && token != "-" {
            let (name, inline) = match token.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (token.as_str(), None),
            };
            if switch_flags.contains(&name) {
                if inline.is_some() {
                    return Err(CliError::usage(format!(
                        "switch {name} does not take a value"
                    )));
                }
                options.switches.insert(name.to_owned());
            } else if value_flags.contains(&name) {
                let value = match inline {
                    Some(value) => value.to_owned(),
                    None => {
                        index += 1;
                        let Some(value) = args.get(index) else {
                            return Err(CliError::usage(format!("option {name} requires a value")));
                        };
                        value.clone()
                    }
                };
                if options.values.insert(name.to_owned(), value).is_some() {
                    return Err(CliError::usage(format!("duplicate option {name}")));
                }
            } else {
                return Err(CliError::usage(format!("unknown option {name}")));
            }
        } else {
            options.positionals.push(token.clone());
        }
        index += 1;
    }
    Ok(options)
}

fn canonical_json(value: &Value) -> Result<String, CliError> {
    to_canonical_string_exact(value).map_err(|error| CliError::new("json", error.to_string()))
}

fn write_json_output(value: &Value, output: Option<&Path>) -> Result<(), CliError> {
    let mut text = canonical_json(value)?;
    text.push('\n');
    match output {
        Some(path) => fs::write(path, text).map_err(|error| {
            CliError::new("io", format!("cannot write {}: {error}", path.display()))
        }),
        None => {
            let stdout = io::stdout();
            let mut lock = stdout.lock();
            lock.write_all(text.as_bytes())?;
            lock.flush()?;
            Ok(())
        }
    }
}

fn read_file(path: &str) -> Result<Vec<u8>, CliError> {
    fs::read(path).map_err(|error| CliError::new("io", format!("cannot read {path}: {error}")))
}

fn write_binary(path: &str, bytes: &[u8]) -> Result<(), CliError> {
    fs::write(path, bytes)
        .map_err(|error| CliError::new("io", format!("cannot write {path}: {error}")))
}

fn import_workbook_file(path: &str) -> Result<ImportedWorkbook, CliError> {
    let bytes = read_file(path)?;
    Ok(ImportedWorkbook::from_bytes(&bytes)?)
}

fn load_manifest(path: &str) -> Result<teburu::teburu_runtime::BindingManifest, CliError> {
    let bytes = read_file(path)?;
    manifest_from_json_bytes(&bytes).map_err(CliError::from)
}

fn load_inputs_document(path: &str) -> Result<InputValuesDocumentDto, CliError> {
    let bytes = read_file(path)?;
    InputValuesDocumentDto::from_json_bytes(&bytes)
        .map_err(|error| CliError::new("inputs", error.to_string()))
}

fn apply_input_document(
    runtime: &mut Runtime,
    document: &InputValuesDocumentDto,
) -> Result<(), CliError> {
    let named = document
        .named_inputs()
        .map_err(|error| CliError::new("inputs", error.to_string()))?;
    if !named.is_empty() {
        runtime.set_inputs(named)?;
    }
    let cells = document
        .cell_inputs()
        .map_err(|error| CliError::new("inputs", error.to_string()))?;
    if !cells.is_empty() {
        runtime.set_cell_inputs(cells)?;
    }
    Ok(())
}

fn parse_policy(
    options: &Options,
    default: ValidationPolicy,
) -> Result<ValidationPolicy, CliError> {
    let strict = options.flag("--strict");
    let lenient = options.flag("--lenient");
    if strict && lenient {
        return Err(CliError::usage(
            "--strict and --lenient cannot be used together",
        ));
    }
    if strict {
        Ok(ValidationPolicy::Strict)
    } else if lenient {
        Ok(ValidationPolicy::Lenient)
    } else {
        Ok(default)
    }
}

fn parse_validation_mode(value: Option<&str>) -> Result<ValidationMode, CliError> {
    match value {
        None | Some("full") => Ok(ValidationMode::Full),
        Some("static") | Some("static_only") | Some("static-only") => {
            Ok(ValidationMode::StaticOnly)
        }
        Some(other) => Err(CliError::usage(format!(
            "invalid --mode {other:?} (expected static or full)"
        ))),
    }
}

fn outcome_exit_code(state: SessionState) -> u8 {
    match state {
        SessionState::Completed | SessionState::Ready => EXIT_OK,
        SessionState::Failed => EXIT_ERRORS,
        SessionState::InputRequired | SessionState::CapabilityRequired => EXIT_SUSPENDED,
    }
}

fn report_value(report: &teburu::teburu_runtime::ValidationReport) -> Result<Value, CliError> {
    let json = encode_validation_report_json(report).map_err(FacadeError::from)?;
    Ok(parse_str(&json, &JsonLimits::DEFAULT)?)
}

fn snapshot_value(runtime: &teburu::teburu_runtime::WorkbookRuntime) -> Result<Value, CliError> {
    let snapshot = SessionSnapshotDto::capture(runtime).map_err(FacadeError::from)?;
    let json = snapshot
        .to_canonical_json_string()
        .map_err(FacadeError::from)?;
    Ok(parse_str(&json, &JsonLimits::DEFAULT)?)
}

fn build_run_result(
    runtime: &teburu::teburu_runtime::WorkbookRuntime,
    validation: Option<&teburu::teburu_runtime::ValidationReport>,
    outputs_allowed: bool,
) -> Result<Value, CliError> {
    let snapshot = snapshot_value(runtime)?;
    let Some(snapshot_object) = snapshot.as_object() else {
        return Err(CliError::new("schema", "session snapshot is not an object"));
    };
    let mut result = JsonMap::new();
    result.insert(
        "schema".to_owned(),
        Value::String("teburu.cli.run-result.v1".to_owned()),
    );
    result.insert("schema_version".to_owned(), json!(1));
    for (key, value) in snapshot_object {
        if key == "schema" || key == "schema_version" {
            continue;
        }
        if key == "outputs" && !outputs_allowed {
            result.insert("outputs".to_owned(), Value::Null);
        } else {
            result.insert(key.clone(), value.clone());
        }
    }
    if !outputs_allowed {
        result.insert("outputs".to_owned(), Value::Null);
    }
    let validation_value = match validation {
        Some(report) => report_value(report)?,
        None => Value::Null,
    };
    result.insert("validation".to_owned(), validation_value);
    Ok(Value::Object(result))
}

fn diagnostics_payload(diagnostics: &[teburu::teburu_core::Diagnostic]) -> Result<Value, CliError> {
    let envelope = encode_diagnostics_json(diagnostics).map_err(FacadeError::from)?;
    let value = parse_str(&envelope, &JsonLimits::DEFAULT)?;
    let payload = value
        .as_object()
        .and_then(|object| object.get("payload"))
        .and_then(JsonValue::as_object)
        .and_then(|payload| payload.get("diagnostics"))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    Ok(payload)
}

fn drive_workflow(
    runtime: &mut Runtime,
    name: &str,
    plan: &AutomationPlan,
) -> Result<RunOutcome, CliError> {
    workflows::register_by_name(runtime.inner_mut(), name)?;
    let mut outcome = runtime.run_workflow(name)?;
    let mut steps = 0usize;
    loop {
        if !outcome.is_waiting() {
            return Ok(outcome);
        }
        if steps >= MAX_AUTOMATION_STEPS {
            return Err(CliError::new(
                "runtime",
                format!("workflow automation exceeded {MAX_AUTOMATION_STEPS} resume steps"),
            ));
        }
        steps += 1;
        let pending_inputs: Vec<InputRequest> = outcome.pending_inputs.clone();
        let pending_capabilities: Vec<CapabilityRequest> = outcome.pending_capabilities.clone();

        let responses: Vec<InputResponse> = pending_inputs
            .iter()
            .filter_map(|request| {
                plan.input_for(request.id.as_str(), request.spec.name.as_str())
                    .map(|value| InputResponse::new(request.id.clone(), value.clone()))
            })
            .collect();
        if !responses.is_empty() {
            outcome = runtime.provide_inputs(responses)?;
            continue;
        }
        if let Some(request) = pending_inputs
            .iter()
            .find(|request| plan.input_declined(request.id.as_str(), request.spec.name.as_str()))
        {
            outcome = runtime.decline_input(request.id.clone())?;
            continue;
        }
        let capability_results: Vec<(RequestId, CapabilityResult)> = pending_capabilities
            .iter()
            .filter_map(|request| {
                plan.capability_for(request.id.as_str())
                    .map(|result| (request.id.clone(), result.clone()))
            })
            .collect();
        if !capability_results.is_empty() {
            outcome = runtime.provide_capability_results(capability_results)?;
            continue;
        }
        if let Some(request) = pending_capabilities
            .iter()
            .find(|request| plan.capability_declined(request.id.as_str()))
        {
            outcome = runtime.decline_capability(request.id.clone())?;
            continue;
        }
        return Ok(outcome);
    }
}

fn apply_prefills(runtime: &mut Runtime, plan: &AutomationPlan) {
    for (key, value) in &plan.inputs {
        runtime
            .inner_mut()
            .prefill_input(key.clone(), value.clone());
    }
    for (key, result) in &plan.capabilities {
        runtime
            .inner_mut()
            .prefill_capability(key.clone(), result.clone());
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn cmd_validate(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(
        args,
        &["--manifest", "--mode", "--output"],
        &["--strict", "--lenient", "--help", "-h"],
    )?;
    if options.flag("--help") || options.flag("-h") {
        print_validate_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let manifest_path = options.required(&["--manifest"], "--manifest <manifest.json>")?;
    let mode = parse_validation_mode(options.value(&["--mode"]))?;
    let policy = parse_policy(&options, ValidationPolicy::Strict)?;
    let imported = import_workbook_file(workbook_path)?;
    let manifest = load_manifest(manifest_path)?;
    let runtime = imported.runtime(manifest, RuntimeOptions::default())?;
    let mut runtime = Runtime::from_runtime(runtime);
    let validation_options = ValidationOptions {
        mode,
        policy,
        lints: LintConfig::recommended(),
    };
    let report = runtime.validate_with(validation_options)?;
    let output = options.value(&["--output"]).map(Path::new);
    write_json_output(&report_value(&report)?, output)?;
    Ok(if report.ok { EXIT_OK } else { EXIT_ERRORS })
}

fn cmd_run(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(
        args,
        &[
            "--manifest",
            "--inputs",
            "--workflow",
            "--responses",
            "--prefill",
            "--output",
        ],
        &["--strict", "--lenient", "--help", "-h"],
    )?;
    if options.flag("--help") || options.flag("-h") {
        print_run_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let manifest_path = options.required(&["--manifest"], "--manifest <manifest.json>")?;
    let inputs_path = options.required(&["--inputs"], "--inputs <inputs.json>")?;
    let policy = parse_policy(&options, ValidationPolicy::Lenient)?;
    let imported = import_workbook_file(workbook_path)?;
    let manifest = load_manifest(manifest_path)?;
    let inputs_document = load_inputs_document(inputs_path)?;
    let runtime = Runtime::from_runtime(imported.runtime(
        manifest,
        RuntimeOptions::default().with_recalc_mode(RecalcMode::Manual),
    )?);
    let mut runtime = runtime;
    apply_input_document(&mut runtime, &inputs_document)?;
    runtime.recalculate()?;
    let output = options.value(&["--output"]).map(Path::new);

    if let Some(workflow_name) = options.value(&["--workflow"]) {
        let prefill = match options.value(&["--prefill"]) {
            Some(path) => AutomationPlan::from_file(Path::new(path))?,
            None => AutomationPlan::default(),
        };
        apply_prefills(&mut runtime, &prefill);
        let responses = match options.value(&["--responses"]) {
            Some(path) => AutomationPlan::from_file(Path::new(path))?,
            None => AutomationPlan::default(),
        };
        let outcome = drive_workflow(&mut runtime, workflow_name, &responses)?;
        let result = build_run_result(runtime.inner(), None, true)?;
        write_json_output(&result, output)?;
        return Ok(outcome_exit_code(outcome.state));
    }

    let validation_options = ValidationOptions {
        mode: ValidationMode::Full,
        policy,
        lints: LintConfig::recommended(),
    };
    let report = runtime.validate_with(validation_options)?;
    let result = build_run_result(runtime.inner(), Some(&report), report.outputs_allowed)?;
    write_json_output(&result, output)?;
    Ok(if report.ok { EXIT_OK } else { EXIT_ERRORS })
}

fn parse_target(target: &str) -> Result<ExplainTarget, CliError> {
    if let Some(name) = target.strip_prefix("output:") {
        if name.is_empty() {
            return Err(CliError::usage("--target output: requires an output name"));
        }
        return Ok(ExplainTarget::Output(name.to_owned()));
    }
    let Some((sheet, cell_text)) = target.rsplit_once('!') else {
        return Err(CliError::usage(
            "--target must be <sheet>!<cell> or output:<name>",
        ));
    };
    if sheet.is_empty() {
        return Err(CliError::usage("--target cell requires a sheet name"));
    }
    let cell = teburu::wire::runtime::parse_canonical_cell(cell_text)
        .map_err(|error| CliError::usage(format!("invalid --target cell: {error}")))?;
    Ok(ExplainTarget::Cell {
        sheet: sheet.to_owned(),
        cell,
    })
}

enum ExplainTarget {
    Cell {
        sheet: String,
        cell: teburu::teburu_core::CellAddr,
    },
    Output(String),
}

fn cmd_explain(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(
        args,
        &[
            "--manifest",
            "--inputs",
            "--target",
            "--responses",
            "--prefill",
            "--output",
        ],
        &["--help", "-h"],
    )?;
    if options.flag("--help") || options.flag("-h") {
        print_explain_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let manifest_path = options.required(&["--manifest"], "--manifest <manifest.json>")?;
    let inputs_path = options.required(&["--inputs"], "--inputs <inputs.json>")?;
    let target_text = options.required(&["--target"], "--target <cell|output:name>")?;
    let target = parse_target(target_text)?;
    let imported = import_workbook_file(workbook_path)?;
    let manifest = load_manifest(manifest_path)?;
    let inputs_document = load_inputs_document(inputs_path)?;
    let mut runtime = Runtime::from_runtime(imported.runtime(manifest, RuntimeOptions::default())?);
    // Optional automation prefills are accepted for symmetry with `run`;
    // pending workflow responses have no effect because explain does not start
    // a workflow.
    if let Some(path) = options.value(&["--prefill"]) {
        let plan = AutomationPlan::from_file(Path::new(path))?;
        apply_prefills(&mut runtime, &plan);
    }
    if let Some(path) = options.value(&["--responses"]) {
        let _ = AutomationPlan::from_file(Path::new(path))?;
    }
    apply_input_document(&mut runtime, &inputs_document)?;
    runtime.recalculate()?;
    let explanation = match &target {
        ExplainTarget::Cell { sheet, cell } => runtime.explain_error(sheet, *cell),
        ExplainTarget::Output(name) => runtime.explain_output(name),
    };
    let found = explanation.is_some();
    let explanation_value = match explanation {
        Some(explanation) => {
            let envelope = teburu::wire::runtime::encode_error_explanation_json(&explanation)
                .map_err(FacadeError::from)?;
            let value = parse_str(&envelope, &JsonLimits::DEFAULT)?;
            value
                .as_object()
                .and_then(|object| object.get("payload"))
                .cloned()
                .ok_or_else(|| CliError::new("schema", "missing explanation payload"))?
        }
        None => Value::Null,
    };
    let result = json!({
        "schema": "teburu.cli.explain-result.v1",
        "schema_version": 1,
        "target": target_text,
        "found": found,
        "explanation": explanation_value,
    });
    let output = options.value(&["--output"]).map(Path::new);
    write_json_output(&result, output)?;
    Ok(if found { EXIT_OK } else { EXIT_ERRORS })
}

fn cmd_info(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(args, &["--output"], &["--help", "-h"])?;
    if options.flag("--help") || options.flag("-h") {
        print_info_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let imported = import_workbook_file(workbook_path)?;
    let info = imported.info();
    let caps = imported.capabilities();
    let fidelity = imported.fidelity();
    let value = json!({
        "schema": "teburu.cli.info-result.v1",
        "schema_version": 1,
        "format": info.kind().as_str(),
        "namespace": info.namespace_flavor().as_str(),
        "extension_hint": info.extension_hint(),
        "workbook_part": info.workbook_part().as_str(),
        "content_type": info.workbook_content_type(),
        "f0_eligible": imported.is_f0_eligible(),
        "capabilities": {
            "part_count": caps.part_count,
            "relationship_part_count": caps.relationship_part_count,
            "worksheet_count": caps.worksheet_count,
            "opaque_part_count": caps.opaque_part_count(),
            "opaque_parts": caps.opaque_parts.iter().map(|part| part.as_str().to_owned()).collect::<Vec<_>>(),
            "has_vba_project": caps.has_vba_project,
            "has_external_links": caps.has_external_links,
            "has_tables": caps.has_tables,
            "has_charts": caps.has_charts,
            "has_drawings": caps.has_drawings,
            "has_pivot_tables": caps.has_pivot_tables,
            "has_pivot_caches": caps.has_pivot_caches,
            "has_slicers": caps.has_slicers,
            "has_connections": caps.has_connections,
            "has_query_tables": caps.has_query_tables,
            "has_comments": caps.has_comments,
            "has_threaded_comments": caps.has_threaded_comments,
            "has_signatures": caps.has_signatures,
            "has_custom_xml": caps.has_custom_xml,
            "has_active_x": caps.has_active_x,
            "has_web_extensions": caps.has_web_extensions,
            "has_opaque_parts": caps.has_opaque_parts(),
        },
        "fidelity": {
            "opaque_features": fidelity.opaque_features(),
            "edit_blockers": fidelity.edit_blockers(),
            "notes": fidelity.notes(),
        },
        "diagnostics": diagnostics_payload(imported.diagnostics())?,
    });
    let output = options.value(&["--output"]).map(Path::new);
    write_json_output(&value, output)?;
    Ok(EXIT_OK)
}

fn cmd_emit(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(args, &["--output"], &["--help", "-h"])?;
    if options.flag("--help") || options.flag("-h") {
        print_emit_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let output_path = options.required(&["--output"], "--output <workbook.xlsx>")?;
    let imported = import_workbook_file(workbook_path)?;
    let emitted = teburu::bundle::emit_document_default(imported.document())?;
    write_binary(output_path, &emitted.bytes)?;
    let value = json!({
        "schema": "teburu.cli.emit-result.v1",
        "schema_version": 1,
        "bytes": emitted.bytes.len(),
        "output_sha256": emitted.report.output_sha256,
        "f0_byte_identical": emitted.report.f0_byte_identical,
        "pass_through": emitted.report.pass_through,
        "preserved_opaque_features": emitted.report.preserved_opaque_features.len(),
        "vba_project_preserved": emitted.report.vba_project_preserved,
    });
    write_json_output(&value, None)?;
    Ok(EXIT_OK)
}

fn safe_relative_path(name: &str) -> Result<PathBuf, CliError> {
    if name.is_empty() || name.contains('\\') || name.starts_with('/') {
        return Err(CliError::new(
            "bundle",
            format!("unsafe bundle entry path {name:?}"),
        ));
    }
    let mut result = PathBuf::new();
    for component in Path::new(name).components() {
        match component {
            Component::Normal(part) => result.push(part),
            _ => {
                return Err(CliError::new(
                    "bundle",
                    format!("unsafe bundle entry path {name:?}"),
                ));
            }
        }
    }
    Ok(result)
}

fn write_directory_map(root: &Path, entries: &BTreeMap<String, Vec<u8>>) -> Result<(), CliError> {
    fs::create_dir_all(root).map_err(|error| {
        CliError::new(
            "io",
            format!("cannot create output directory {}: {error}", root.display()),
        )
    })?;
    for (name, bytes) in entries {
        let relative = safe_relative_path(name)?;
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                CliError::new(
                    "io",
                    format!("cannot create directory {}: {error}", parent.display()),
                )
            })?;
        }
        fs::write(&path, bytes).map_err(|error| {
            CliError::new("io", format!("cannot write {}: {error}", path.display()))
        })?;
    }
    Ok(())
}

fn read_directory_map(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, CliError> {
    if !root.is_dir() {
        return Err(CliError::new(
            "bundle",
            format!("bundle directory {} does not exist", root.display()),
        ));
    }
    let mut entries = BTreeMap::new();
    let read_dir = fs::read_dir(root).map_err(|error| {
        CliError::new(
            "io",
            format!("cannot read bundle directory {}: {error}", root.display()),
        )
    })?;
    for entry in read_dir {
        let entry = entry.map_err(|error| CliError::new("io", error.to_string()))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| CliError::new("bundle", "non-UTF-8 bundle entry name"))?;
        let path = entry.path();
        if name == "blobs" && path.is_dir() {
            let blob_entries = fs::read_dir(&path).map_err(|error| {
                CliError::new(
                    "io",
                    format!("cannot read blobs directory {}: {error}", path.display()),
                )
            })?;
            for blob in blob_entries {
                let blob = blob.map_err(|error| CliError::new("io", error.to_string()))?;
                let blob_name = blob
                    .file_name()
                    .into_string()
                    .map_err(|_| CliError::new("bundle", "non-UTF-8 blob name"))?;
                let blob_path = blob.path();
                if !blob_path.is_file() {
                    return Err(CliError::new(
                        "bundle",
                        format!("unexpected nested entry in blobs directory: {blob_name:?}"),
                    ));
                }
                let bytes = fs::read(&blob_path).map_err(|error| {
                    CliError::new(
                        "io",
                        format!("cannot read {}: {error}", blob_path.display()),
                    )
                })?;
                entries.insert(format!("blobs/{blob_name}"), bytes);
            }
        } else if path.is_file() {
            let bytes = fs::read(&path).map_err(|error| {
                CliError::new("io", format!("cannot read {}: {error}", path.display()))
            })?;
            entries.insert(name, bytes);
        } else {
            return Err(CliError::new(
                "bundle",
                format!("unexpected bundle container entry {name:?}"),
            ));
        }
    }
    Ok(entries)
}

fn parse_bundle_format(value: &str, allow_ndjson: bool) -> Result<&'static str, CliError> {
    match value {
        "json" => Ok("json"),
        "zip" => Ok("zip"),
        "ndjson" if allow_ndjson => Ok("ndjson"),
        other => Err(CliError::usage(format!(
            "invalid --format {other:?} (expected json{} or zip)",
            if allow_ndjson { ", ndjson" } else { "" }
        ))),
    }
}

fn cmd_bundle_export(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(args, &["--output", "--format"], &["--help", "-h"])?;
    if options.flag("--help") || options.flag("-h") {
        print_bundle_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let output_path = options.required(&["--output"], "--output <path>")?;
    let format = parse_bundle_format(options.value(&["--format"]).unwrap_or("json"), true)?;
    let imported = import_workbook_file(workbook_path)?;
    let (bytes, entries) = match format {
        "json" => {
            let bytes = export_bundle_json_bytes(imported.document())?;
            let len = bytes.len();
            write_binary(output_path, &bytes)?;
            (len, 1usize)
        }
        "zip" => {
            let bytes = export_bundle_zip_bytes(imported.document())?;
            let len = bytes.len();
            write_binary(output_path, &bytes)?;
            (len, 1usize)
        }
        "ndjson" => {
            let map = export_bundle_ndjson(imported.document())?;
            let total: usize = map.values().map(Vec::len).sum();
            let entries = map.len();
            write_directory_map(Path::new(output_path), &map)?;
            (total, entries)
        }
        other => {
            return Err(CliError::usage(format!(
                "unsupported bundle export format {other:?}"
            )));
        }
    };
    let value = json!({
        "schema": "teburu.cli.bundle-export-result.v1",
        "schema_version": 1,
        "format": format,
        "entries": entries,
        "bytes": bytes,
        "output": output_path,
    });
    write_json_output(&value, None)?;
    Ok(EXIT_OK)
}

fn cmd_bundle_import(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(args, &["--output", "--format"], &["--help", "-h"])?;
    if options.flag("--help") || options.flag("-h") {
        print_bundle_help();
        return Ok(EXIT_OK);
    }
    let bundle_path = options.single_positional("bundle")?;
    let output_path = options.required(&["--output"], "--output <workbook.xlsx>")?;
    let path = Path::new(bundle_path);
    let format = match options.value(&["--format"]) {
        Some(value) => parse_bundle_format(value, true)?,
        None => {
            if path.is_dir() {
                "ndjson"
            } else if path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
            {
                "zip"
            } else {
                "json"
            }
        }
    };
    let restored = match format {
        "json" => {
            let bytes = read_file(bundle_path)?;
            import_bundle_json_bytes(&bytes)?
        }
        "zip" => {
            let bytes = read_file(bundle_path)?;
            import_bundle_zip_bytes(&bytes)?
        }
        "ndjson" => {
            let map = read_directory_map(path)?;
            import_bundle_ndjson(&map)?
        }
        other => {
            return Err(CliError::usage(format!(
                "unsupported bundle import format {other:?}"
            )));
        }
    };
    let emitted = emit_bundle(&restored)?;
    write_binary(output_path, &emitted.bytes)?;
    let value = json!({
        "schema": "teburu.cli.bundle-import-result.v1",
        "schema_version": 1,
        "format": format,
        "revision": restored.revision().get(),
        "read_only": restored.is_read_only(),
        "bytes": emitted.bytes.len(),
        "output_sha256": emitted.report.output_sha256,
        "f0_byte_identical": emitted.report.f0_byte_identical,
        "output": output_path,
    });
    write_json_output(&value, None)?;
    Ok(EXIT_OK)
}

fn cmd_bundle(args: &[String]) -> Result<u8, CliError> {
    let Some((subcommand, rest)) = args.split_first() else {
        print_bundle_help();
        return Ok(EXIT_OK);
    };
    match subcommand.as_str() {
        "export" => cmd_bundle_export(rest),
        "import" => cmd_bundle_import(rest),
        "--help" | "-h" | "help" => {
            print_bundle_help();
            Ok(EXIT_OK)
        }
        other => Err(CliError::usage(format!(
            "unknown bundle subcommand {other:?} (expected export or import)"
        ))),
    }
}

// ---------------------------------------------------------------------------
// Help and entry point
// ---------------------------------------------------------------------------

fn print_usage() {
    println!(
        "\
teburu {} — Teburu workbook runtime CLI

USAGE:
    teburu <command> [options]

COMMANDS:
    validate <workbook.xlsx> --manifest <manifest.json> [--mode static|full] [--strict|--lenient]
    run <workbook.xlsx> --manifest <manifest.json> --inputs <inputs.json> [--workflow <name>] [--responses <plan.json>] [--prefill <plan.json>] [--strict|--lenient]
    explain <workbook.xlsx> --manifest <manifest.json> --inputs <inputs.json> --target <Sheet!Cell|output:name>
    info <workbook.xlsx>
    emit <workbook.xlsx> --output <out.xlsx>
    bundle export <workbook.xlsx> --output <path> [--format json|ndjson|zip]
    bundle import <bundle> --output <out.xlsx> [--format json|ndjson|zip]

    teburu --help
    teburu --version

Run `teburu <command> --help` for command details.
Output JSON is compact canonical JSON on stdout; errors are JSON on stderr.

EXIT CODES:
    0  success / validation ok / workflow completed / explanation found
    1  validation or model errors / workflow failed / explanation not found
    2  usage, file I/O, manifest/input schema, or runtime API error
    3  workflow suspended (InputRequired or CapabilityRequired; pending requests in JSON)",
        teburu::VERSION
    );
}

fn print_validate_help() {
    println!(
        "\
USAGE:
    teburu validate <workbook.xlsx> --manifest <manifest.json> [--mode static|full] [--strict|--lenient] [--output <report.json>]

Defaults: --mode full --strict. Prints the canonical teburu.runtime.validation.v1 report JSON.
Exit 0 when report.ok is true, 1 when validation diagnostics contain errors, 2 on usage/API errors."
    );
}

fn print_run_help() {
    println!(
        "\
USAGE:
    teburu run <workbook.xlsx> --manifest <manifest.json> --inputs <inputs.json> [--workflow <name>] [--responses <plan.json>] [--prefill <plan.json>] [--strict|--lenient] [--output <result.json>]

--inputs uses schema teburu.runtime.inputs.v1 (named inputs + optional direct cells).
--workflow accepts one built-in deterministic CLI workflow:
  {}
--prefill applies teburu.cli.responses.v1 entries before run_workflow.
--responses supplies pending InputRequest/CapabilityRequest answers/declines in teburu.cli.responses.v1.
Default validation policy for `run` is lenient; `--strict` blocks outputs on errors.
Prints canonical teburu.cli.run-result.v1 JSON.
Exit 0 completed/ok, 1 validation errors/workflow failed, 3 suspended (pending requests), 2 errors.",
        workflows::WORKFLOW_NAMES.join(", ")
    );
}

fn print_explain_help() {
    println!(
        "\
USAGE:
    teburu explain <workbook.xlsx> --manifest <manifest.json> --inputs <inputs.json> --target <Sheet!Cell|output:name> [--output <result.json>]

Prints canonical teburu.cli.explain-result.v1 JSON with a bounded error explanation.
Exit 0 when found, 1 when the target is not an error, 2 on usage/API errors."
    );
}

fn print_info_help() {
    println!(
        "\
USAGE:
    teburu info <workbook.xlsx> [--output <info.json>]
Prints canonical teburu.cli.info-result.v1 JSON (format, capabilities, fidelity, diagnostics)."
    );
}

fn print_emit_help() {
    println!(
        "\
USAGE:
    teburu emit <workbook.xlsx> --output <out.xlsx>
Emits the workbook via the lossless F0/F1 pipeline (unmodified input returns exact original bytes)."
    );
}

fn print_bundle_help() {
    println!(
        "\
USAGE:
    teburu bundle export <workbook.xlsx> --output <path> [--format json|ndjson|zip]
    teburu bundle import <bundle> --output <out.xlsx> [--format json|ndjson|zip]

`export --format ndjson --output <dir>` writes the manifest/tables/blobs directory layout.
`import` auto-detects format by path when --format is omitted (directory=ndjson, .zip=zip, else json).
Exits 0 on byte lossless F0 emission or 2 on malformed/missing-blob/graph-only bundle errors."
    );
}

fn print_error(error: &CliError) -> ExitCode {
    let value = json!({
        "schema": "teburu.cli.error.v1",
        "schema_version": 1,
        "error": {
            "kind": error.kind,
            "message": error.message,
        }
    });
    match canonical_json(&value) {
        Ok(text) => eprintln!("{text}"),
        Err(_) => eprintln!("{{\"error\":\"internal error formatting\"}}"),
    }
    ExitCode::from(EXIT_USAGE)
}

fn run(args: &[String]) -> Result<u8, CliError> {
    let Some((command, rest)) = args.split_first() else {
        print_usage();
        return Ok(EXIT_OK);
    };
    match command.as_str() {
        "--help" | "-h" | "help" => {
            if let Some(topic) = rest.first() {
                match topic.as_str() {
                    "validate" => print_validate_help(),
                    "run" => print_run_help(),
                    "explain" => print_explain_help(),
                    "info" => print_info_help(),
                    "emit" => print_emit_help(),
                    "bundle" => print_bundle_help(),
                    other => {
                        return Err(CliError::usage(format!("unknown help topic {other:?}")));
                    }
                }
            } else {
                print_usage();
            }
            Ok(EXIT_OK)
        }
        "--version" | "-V" => {
            println!("teburu {}", teburu::VERSION);
            Ok(EXIT_OK)
        }
        "validate" => cmd_validate(rest),
        "run" => cmd_run(rest),
        "explain" => cmd_explain(rest),
        "info" => cmd_info(rest),
        "emit" => cmd_emit(rest),
        "bundle" => cmd_bundle(rest),
        other => Err(CliError::usage(format!("unknown command {other:?}"))),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = match std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(args) => args,
        Err(_) => {
            return print_error(&CliError::usage(
                "command-line arguments must be valid UTF-8",
            ));
        }
    };
    match run(&args) {
        Ok(code) => ExitCode::from(code),
        Err(error) => print_error(&error),
    }
}
