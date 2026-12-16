//! Command-line interface for the Teburu workbook runtime.
//!
//! Commands: `validate`, `run`, `explain`, `info`, `emit`, and `bundle
//! export|import`. All commands are deterministic, never perform ambient
//! network access or render UI, and report machine-readable canonical JSON.
//! See `docs/CLI.md` for the full schema and exit-code contract.

mod automation;
mod bundle;
mod commands;
mod workflows;

use bundle::{
    cmd_bundle, print_bundle_help, print_emit_help, print_error, print_explain_help,
    print_info_help, print_run_help, print_usage, print_validate_help,
};
use commands::{
    cmd_bundle_export, cmd_bundle_import, cmd_emit, cmd_explain, cmd_info, cmd_run, cmd_validate,
};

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
            _ => "unknown",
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
                let value = if let Some(value) = inline {
                    value.to_owned()
                } else {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        return Err(CliError::usage(format!("option {name} requires a value")));
                    };
                    value.clone()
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
    if let Some(path) = output {
        fs::write(path, text).map_err(|error| {
            CliError::new("io", format!("cannot write {}: {error}", path.display()))
        })
    } else {
        let stdout = io::stdout();
        let mut lock = stdout.lock();
        lock.write_all(text.as_bytes())?;
        lock.flush()?;
        Ok(())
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
    Ok(ImportedWorkbook::from_owned_bytes(bytes)?)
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
        Some("static" | "static_only" | "static-only") => Ok(ValidationMode::StaticOnly),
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

enum ExplainTarget {
    Cell {
        sheet: String,
        cell: teburu::teburu_core::CellAddr,
    },
    Output(String),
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
        .map(std::ffi::OsString::into_string)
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
