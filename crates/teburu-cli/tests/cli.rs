//! End-to-end CLI integration tests (M9-19/M9-33/M11-05 first slice).

#[path = "cli/commands.rs"]
mod commands;
#[path = "cli/inspection.rs"]
mod inspection;
#[path = "cli/run.rs"]
mod run;
#[path = "cli/validation.rs"]
mod validation;
#[path = "cli/workflows.rs"]
mod workflows;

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
