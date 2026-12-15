//! Schema, export-roundtrip, VBA coverage, and local-CI orchestration commands.

use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

use teburu::bundle::{
    emit_bundle, export_bundle_json, export_bundle_ndjson, export_bundle_zip_bytes,
    import_bundle_json, import_bundle_ndjson, import_bundle_zip_bytes,
    verify_restored_bundle_blobs,
};
use teburu::teburu_core::value::CellValue;
use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::workbook::ImportedWorkbook;
use teburu_testkit::{WildCategory, load_demo_set_1};

fn fail(message: impl AsRef<str>) -> ExitCode {
    eprintln!("error: {}", message.as_ref());
    ExitCode::FAILURE
}

/// Verifies schema documents/constants and the checked-in manifest example.
pub(crate) fn schema_check(root: &Path) -> ExitCode {
    let runtime = teburu::teburu_wire::runtime::MANIFEST_SCHEMA_ID;
    let protocol = teburu::teburu_wire::runtime::PROTOCOL_SCHEMA_ID;
    let snapshot = teburu::teburu_wire::runtime::SESSION_SNAPSHOT_SCHEMA_ID;
    let validation = teburu::teburu_wire::runtime::VALIDATION_SCHEMA_ID;
    let bundle = teburu::teburu_wire::bundle::SCHEMA_ID;
    let vba_protocol = teburu::teburu_wire::vba::PROTOCOL_SCHEMA_ID;
    let vba_snapshot = teburu::teburu_wire::vba::SESSION_SNAPSHOT_SCHEMA_ID;
    let vba_report = teburu::teburu_wire::vba::EXECUTION_REPORT_SCHEMA_ID;
    let vba_inventory = teburu::teburu_wire::vba::INVENTORY_SCHEMA_ID;
    let graph = teburu::teburu_graph::GRAPH_SCHEMA_ID;

    let checks: &[(&str, &[&str])] = &[
        (
            "docs/schema/bundle-v1.md",
            &[bundle, "SCHEMA_VERSION = 1", "no database"],
        ),
        ("docs/schema/graph-v1.md", &[graph, "teburu.graph.v1"]),
        (
            "docs/schema/runtime-v1.md",
            &[runtime, protocol, snapshot, validation, "no database"],
        ),
        (
            "docs/schema/vba-v1.md",
            &[vba_protocol, vba_snapshot, vba_report, vba_inventory],
        ),
        (
            "docs/schema/webservice-v1.md",
            &[
                "teburu.webservice.schema.v1",
                "teburu.webservice.error.v1",
                "AGPL-3.0-or-later",
                "https://github.com/icepuma/teburu-dev",
            ],
        ),
    ];
    let mut errors = Vec::new();
    for (relative, needles) in checks {
        let path = root.join(relative);
        match fs::read_to_string(&path) {
            Ok(text) => {
                for needle in *needles {
                    if !text.contains(needle) {
                        errors.push(format!(
                            "{relative}: missing expected schema reference {needle:?}"
                        ));
                    }
                }
            }
            Err(error) => errors.push(format!("{relative}: cannot read: {error}")),
        }
    }
    let manifest_path = root.join("crates/teburu-wasm/tests/fixtures/quote-manifest.json");
    match fs::read(&manifest_path) {
        Ok(bytes) => match teburu::workbook::manifest_from_json_bytes(&bytes) {
            Ok(_) => {}
            Err(error) => errors.push(format!(
                "crates/teburu-wasm/tests/fixtures/quote-manifest.json: invalid manifest: {error}"
            )),
        },
        Err(error) => errors.push(format!("cannot read quote-manifest.json: {error}")),
    }
    for relative in [
        "docs/schema/binding-manifest.schema.json",
        "docs/schema/input-request.schema.json",
        "docs/schema/bundle-export-import.schema.json",
    ] {
        match fs::read_to_string(root.join(relative)) {
            Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(value) => {
                    if value.get("$schema").and_then(serde_json::Value::as_str)
                        != Some("https://json-schema.org/draft/2020-12/schema")
                    {
                        errors.push(format!(
                            "{relative}: $schema must be JSON Schema draft 2020-12"
                        ));
                    }
                    if !value
                        .get("$id")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|id| id.starts_with("https://"))
                    {
                        errors.push(format!("{relative}: $id must be an https URL"));
                    }
                    if value
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .is_none()
                    {
                        errors.push(format!("{relative}: title is required"));
                    }
                }
                Err(error) => errors.push(format!("{relative}: invalid JSON: {error}")),
            },
            Err(error) => errors.push(format!("{relative}: cannot read: {error}")),
        }
    }
    let readme = fs::read_to_string(root.join("README.md")).unwrap_or_default();
    for schema in [
        "docs/schema/README.md",
        "docs/schema/bundle-v1.md",
        "docs/schema/runtime-v1.md",
        "docs/schema/vba-v1.md",
        "docs/schema/graph-v1.md",
        "docs/schema/webservice-v1.md",
    ] {
        let file = schema.rsplit('/').next().unwrap_or(schema);
        if !readme.contains(file) {
            errors.push(format!("README.md does not link {schema}"));
        }
    }
    let schema_script = root.join("scripts/schema_check.py");
    match Command::new("python3")
        .arg(&schema_script)
        .arg("check")
        .current_dir(root)
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => errors.push(format!(
            "scripts/schema_check.py check failed with status {status}"
        )),
        Err(error) => errors.push(format!("cannot run scripts/schema_check.py check: {error}")),
    }
    if errors.is_empty() {
        println!(
            "schema check: OK (schema docs, JSON Schemas, examples, and TypeScript codegen validated)"
        );
        ExitCode::SUCCESS
    } else {
        for error in &errors {
            eprintln!("error: {error}");
        }
        ExitCode::FAILURE
    }
}

enum RoundtripOutcome {
    Roundtripped,
    RejectedFailClosed(String),
}

fn roundtrip_one(
    name: &str,
    bytes: &[u8],
    allow_typed_rejection: bool,
) -> Result<RoundtripOutcome, String> {
    let imported = match ImportedWorkbook::from_bytes(bytes) {
        Ok(imported) => imported,
        Err(error) => {
            let message = format!("{name}: import: {error}");
            return if allow_typed_rejection {
                Ok(RoundtripOutcome::RejectedFailClosed(message))
            } else {
                Err(message)
            };
        }
    };
    let document = imported.document();
    let json =
        export_bundle_json(document).map_err(|error| format!("{name}: export json: {error}"))?;
    let restored_json =
        import_bundle_json(&json).map_err(|error| format!("{name}: import json: {error}"))?;
    verify_restored_bundle_blobs(&restored_json)
        .map_err(|error| format!("{name}: verify json blobs: {error}"))?;
    let emitted_json =
        emit_bundle(&restored_json).map_err(|error| format!("{name}: emit json: {error}"))?;
    if emitted_json.bytes != bytes {
        return Err(format!("{name}: JSON bundle emit is not F0 byte-identical"));
    }
    let reexport_json = export_bundle_json(
        restored_json
            .document()
            .map_err(|error| format!("{name}: restored document: {error}"))?,
    )
    .map_err(|error| format!("{name}: re-export json: {error}"))?;
    if reexport_json != json {
        return Err(format!(
            "{name}: export->import->export JSON canonical mismatch"
        ));
    }

    let ndjson = export_bundle_ndjson(document)
        .map_err(|error| format!("{name}: export ndjson: {error}"))?;
    let restored_ndjson =
        import_bundle_ndjson(&ndjson).map_err(|error| format!("{name}: import ndjson: {error}"))?;
    verify_restored_bundle_blobs(&restored_ndjson)
        .map_err(|error| format!("{name}: verify ndjson blobs: {error}"))?;
    let emitted_ndjson =
        emit_bundle(&restored_ndjson).map_err(|error| format!("{name}: emit ndjson: {error}"))?;
    if emitted_ndjson.bytes != bytes {
        return Err(format!(
            "{name}: NDJSON bundle emit is not F0 byte-identical"
        ));
    }
    let reexport_ndjson = export_bundle_ndjson(
        restored_ndjson
            .document()
            .map_err(|error| format!("{name}: restored ndjson document: {error}"))?,
    )
    .map_err(|error| format!("{name}: re-export ndjson: {error}"))?;
    if reexport_ndjson != ndjson {
        return Err(format!("{name}: export->import->export NDJSON mismatch"));
    }

    let zip = export_bundle_zip_bytes(document)
        .map_err(|error| format!("{name}: export zip: {error}"))?;
    let restored_zip =
        import_bundle_zip_bytes(&zip).map_err(|error| format!("{name}: import zip: {error}"))?;
    verify_restored_bundle_blobs(&restored_zip)
        .map_err(|error| format!("{name}: verify zip blobs: {error}"))?;
    let emitted_zip =
        emit_bundle(&restored_zip).map_err(|error| format!("{name}: emit zip: {error}"))?;
    if emitted_zip.bytes != bytes {
        return Err(format!("{name}: ZIP bundle emit is not F0 byte-identical"));
    }
    let reexport_zip = export_bundle_zip_bytes(
        restored_zip
            .document()
            .map_err(|error| format!("{name}: restored zip document: {error}"))?,
    )
    .map_err(|error| format!("{name}: re-export zip: {error}"))?;
    if reexport_zip != zip {
        return Err(format!("{name}: export->import->export ZIP bytes mismatch"));
    }
    Ok(RoundtripOutcome::Roundtripped)
}

/// Runs synthetic + selected wild-corpus export/import round-trips.
pub(crate) fn export_roundtrip(root: &Path, limit: Option<usize>) -> ExitCode {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let Some(sheet) = builder.sheet_mut(0) else {
        return fail("synthetic fixture builder has no default sheet");
    };
    let setup = (|| -> Result<(), Box<dyn std::error::Error>> {
        sheet.set_value("A1", CellValue::number(2.0)?)?;
        sheet.set_value("A2", CellValue::number(3.0)?)?;
        sheet.set_formula("A3", "=A1*A2")?;
        Ok(())
    })();
    if let Err(error) = setup {
        return fail(format!("synthetic fixture setup failed: {error}"));
    }
    let synthetic = match builder.build() {
        Ok(bytes) => bytes,
        Err(error) => return fail(format!("synthetic fixture build failed: {error}")),
    };

    let mut verified = 0usize;
    match roundtrip_one("synthetic", &synthetic, false) {
        Ok(RoundtripOutcome::Roundtripped) => verified += 1,
        Ok(RoundtripOutcome::RejectedFailClosed(message)) => {
            return fail(format!(
                "synthetic fixture unexpectedly failed closed: {message}"
            ));
        }
        Err(error) => return fail(error),
    }

    let corpus = match load_demo_set_1() {
        Ok(corpus) => corpus,
        Err(error) => return fail(format!("wild corpus load failed: {error}")),
    };
    let root_dir = root.join("fixtures/wild/demo-set-1");
    let mut wild_count = 0usize;
    let mut rejected_count = 0usize;
    for file in corpus.files() {
        if file.category != WildCategory::Demo {
            continue;
        }
        if limit.is_some_and(|limit| wild_count + rejected_count >= limit) {
            break;
        }
        let path = root_dir.join(&file.local_path);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => return fail(format!("read {}: {error}", path.display())),
        };
        match roundtrip_one(&file.id, &bytes, true) {
            Ok(RoundtripOutcome::Roundtripped) => {
                wild_count += 1;
                verified += 1;
            }
            Ok(RoundtripOutcome::RejectedFailClosed(message)) => {
                println!(
                    "export-roundtrip: wild fixture failed closed (typed import error): {message}"
                );
                rejected_count += 1;
            }
            Err(error) => return fail(error),
        }
    }
    if limit.is_none() && wild_count < 50 {
        return fail(format!(
            "export-roundtrip: expected most wild demo fixtures to round-trip; only {wild_count} succeeded and {rejected_count} failed closed"
        ));
    }
    println!(
        "export-roundtrip: OK ({verified} workbooks: synthetic + {wild_count} wild demo fixtures, {rejected_count} failed closed; JSON/NDJSON/ZIP canonical + F0 emit)"
    );
    ExitCode::SUCCESS
}

/// Runs the VBA inventory/dashboard gate.
pub(crate) fn vba_coverage(root: &Path, mode: &str) -> ExitCode {
    let args = match mode {
        "check" => vec![
            "run",
            "--locked",
            "--package",
            "teburu-vba",
            "--bin",
            "vba-inventory",
            "--",
            "check",
        ],
        "render" => vec![
            "run",
            "--locked",
            "--package",
            "teburu-vba",
            "--bin",
            "vba-inventory",
            "--",
            "render",
        ],
        other => {
            return fail(format!(
                "unknown vba coverage mode {other:?} (expected check|render)"
            ));
        }
    };
    match Command::new("cargo").args(&args).current_dir(root).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => fail(format!("failed to run cargo: {error}")),
    }
}

fn run_ci_step(
    root: &Path,
    label: &str,
    program: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<(), String> {
    println!("\n== {label} ==");
    println!("+ {program} {}", args.join(" "));
    let mut command = Command::new(program);
    command.args(args).current_dir(root);
    for (key, value) in env {
        command.env(key, value);
    }
    let status = command
        .status()
        .map_err(|error| format!("failed to run {program}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{label} failed with {status}"))
    }
}

type CiStep<'a> = (&'a str, &'a str, Vec<&'a str>, Vec<(&'a str, &'a str)>);

/// Runs the local CI-equivalent gate sequence.
pub(crate) fn ci(root: &Path) -> ExitCode {
    let steps: Vec<CiStep<'_>> = vec![
        (
            "fmt",
            "cargo",
            vec!["fmt", "--all", "--", "--check"],
            vec![],
        ),
        (
            "dependency rules",
            "cargo",
            vec![
                "run",
                "--locked",
                "--package",
                "xtask",
                "--",
                "deps",
                "check",
            ],
            vec![],
        ),
        (
            "function inventory",
            "cargo",
            vec![
                "run",
                "--locked",
                "--package",
                "xtask",
                "--",
                "functions",
                "check",
            ],
            vec![],
        ),
        (
            "conformance check",
            "cargo",
            vec![
                "run",
                "--locked",
                "--package",
                "xtask",
                "--",
                "conformance",
                "check",
            ],
            vec![],
        ),
        (
            "stress check",
            "cargo",
            vec![
                "run",
                "--locked",
                "--package",
                "xtask",
                "--",
                "stress",
                "check",
            ],
            vec![],
        ),
        (
            "VBA coverage",
            "cargo",
            vec![
                "run",
                "--locked",
                "--package",
                "xtask",
                "--",
                "vba",
                "coverage",
            ],
            vec![],
        ),
        (
            "schema check",
            "cargo",
            vec![
                "run",
                "--locked",
                "--package",
                "xtask",
                "--",
                "schema",
                "check",
            ],
            vec![],
        ),
        (
            "dependency review",
            "python3",
            vec!["scripts/dependency_review.py"],
            vec![],
        ),
        (
            "release metadata",
            "python3",
            vec!["scripts/release_artifacts.py", "check"],
            vec![],
        ),
        (
            "fixtures verify",
            "cargo",
            vec![
                "run",
                "--locked",
                "--package",
                "xtask",
                "--",
                "fixtures",
                "verify",
            ],
            vec![],
        ),
        (
            "clippy",
            "cargo",
            vec![
                "clippy",
                "--workspace",
                "--all-targets",
                "--all-features",
                "--locked",
                "--",
                "-D",
                "warnings",
            ],
            vec![],
        ),
        (
            "nextest",
            "cargo",
            vec![
                "nextest",
                "run",
                "--workspace",
                "--all-features",
                "--profile",
                "ci",
                "--locked",
            ],
            vec![],
        ),
        (
            "doctests",
            "cargo",
            vec!["test", "--workspace", "--all-features", "--doc", "--locked"],
            vec![],
        ),
        (
            "rustdoc",
            "cargo",
            vec![
                "doc",
                "--workspace",
                "--all-features",
                "--no-deps",
                "--locked",
            ],
            vec![("RUSTDOCFLAGS", "-D warnings")],
        ),
        (
            "bench smoke",
            "cargo",
            vec![
                "run",
                "--locked",
                "--package",
                "xtask",
                "--",
                "bench",
                "--quick",
                "--check",
            ],
            vec![],
        ),
        (
            "export roundtrip",
            "cargo",
            vec![
                "run",
                "--locked",
                "--package",
                "xtask",
                "--",
                "export-roundtrip",
                "--limit",
                "8",
            ],
            vec![],
        ),
    ];
    for (label, program, args, env) in steps {
        if let Err(error) = run_ci_step(root, label, program, &args, &env) {
            return fail(error);
        }
    }
    println!("\nxtask ci: all steps passed");
    ExitCode::SUCCESS
}
