//! Fixture and corpus verification/regeneration commands (`xtask fixtures ...`,
//! `xtask wild verify`).

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

use teburu::teburu_core::sha256_hex;
use teburu_testkit::{demo_set_1_root, load_demo_set_1};

const SYNTHETIC_MANIFEST_SCHEMA: &str = "teburu.synthetic-fixtures.v1";

fn synthetic_fixtures_dir(root: &Path) -> std::path::PathBuf {
    root.join("crates/teburu-wasm/tests/fixtures")
}

/// Verifies hashes/sizes for the checked-in synthetic WASM fixtures.
pub(crate) fn verify_synthetic(root: &Path) -> Result<(), Vec<String>> {
    let dir = synthetic_fixtures_dir(root);
    let manifest_path = dir.join("manifest.json");
    let text = fs::read_to_string(&manifest_path)
        .map_err(|error| vec![format!("cannot read {}: {error}", manifest_path.display())])?;
    let manifest: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| vec![format!("invalid synthetic fixture manifest: {error}")])?;
    if manifest.get("schema").and_then(serde_json::Value::as_str) != Some(SYNTHETIC_MANIFEST_SCHEMA)
    {
        return Err(vec![format!(
            "{}: expected schema {SYNTHETIC_MANIFEST_SCHEMA:?}",
            manifest_path.display()
        )]);
    }
    let entries = manifest
        .get("files")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| vec!["synthetic fixture manifest is missing files[]".to_owned()])?;
    let mut expected = BTreeSet::new();
    let mut errors = Vec::new();
    for entry in entries {
        let Some(name) = entry.get("path").and_then(serde_json::Value::as_str) else {
            errors.push("synthetic fixture entry is missing string path".to_owned());
            continue;
        };
        if name.contains('/') || name.contains('\\') || name == ".." || name == "." {
            errors.push(format!("unsafe synthetic fixture path {name:?}"));
            continue;
        }
        expected.insert(name.to_owned());
        let path = dir.join(name);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                errors.push(format!("missing synthetic fixture {name}: {error}"));
                continue;
            }
        };
        let recorded_bytes = entry.get("bytes").and_then(serde_json::Value::as_u64);
        if recorded_bytes != Some(bytes.len() as u64) {
            errors.push(format!(
                "{name}: size mismatch (manifest {:?}, actual {})",
                recorded_bytes,
                bytes.len()
            ));
        }
        let recorded_sha = entry.get("sha256").and_then(serde_json::Value::as_str);
        let actual_sha = sha256_hex(&bytes);
        if recorded_sha != Some(actual_sha.as_str()) {
            errors.push(format!(
                "{name}: sha256 mismatch (manifest {:?}, actual {actual_sha})",
                recorded_sha
            ));
        }
    }
    if let Ok(read_dir) = fs::read_dir(&dir) {
        for entry in read_dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_file() && name != "manifest.json" && !expected.contains(&name) {
                errors.push(format!(
                    "unlisted synthetic fixture {name} (regenerate manifest if intentional)"
                ));
            }
        }
    }
    if errors.is_empty() {
        println!(
            "synthetic fixtures: OK ({} verified files in {})",
            expected.len(),
            dir.display()
        );
        Ok(())
    } else {
        Err(errors)
    }
}

fn write_synthetic_manifest(root: &Path) -> Result<(), String> {
    let dir = synthetic_fixtures_dir(root);
    let mut entries = Vec::new();
    let read_dir =
        fs::read_dir(&dir).map_err(|error| format!("cannot read {}: {error}", dir.display()))?;
    let mut names: Vec<_> = read_dir
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (name != "manifest.json").then_some(name)
        })
        .collect();
    names.sort();
    for name in names {
        let bytes =
            fs::read(dir.join(&name)).map_err(|error| format!("cannot read {name}: {error}"))?;
        entries.push(serde_json::json!({
            "path": name,
            "bytes": bytes.len(),
            "sha256": sha256_hex(&bytes),
        }));
    }
    let manifest = serde_json::json!({
        "schema": SYNTHETIC_MANIFEST_SCHEMA,
        "version": 1,
        "generator": "cargo run --locked -p teburu-wasm --example gen_fixtures && TEBURU_UPDATE_GOLDEN=1 cargo test --locked -p teburu-wasm --test parity_golden",
        "files": entries,
    });
    let mut text = serde_json::to_string_pretty(&manifest)
        .map_err(|error| format!("serialize synthetic manifest: {error}"))?;
    text.push('\n');
    fs::write(dir.join("manifest.json"), text)
        .map_err(|error| format!("write synthetic manifest: {error}"))?;
    Ok(())
}

fn run_step(root: &Path, program: &str, args: &[&str], env: &[(&str, &str)]) -> Result<(), String> {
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
        Err(format!("{program} {} failed with {status}", args.join(" ")))
    }
}

pub(crate) fn verify(root: &Path) -> ExitCode {
    let script = root.join("fixtures/wild/verify_demo_set_1.py");
    match Command::new("python3").arg(script).status() {
        Ok(status) if status.success() => {}
        Ok(_) => return ExitCode::FAILURE,
        Err(error) => {
            eprintln!("failed to run fixture verifier: {error}");
            return ExitCode::FAILURE;
        }
    }
    match verify_synthetic(root) {
        Ok(()) => ExitCode::SUCCESS,
        Err(errors) => {
            for error in errors {
                eprintln!("error: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn regenerate(root: &Path) -> ExitCode {
    let result = (|| -> Result<(), String> {
        run_step(
            root,
            "cargo",
            &[
                "run",
                "--locked",
                "-p",
                "teburu-wasm",
                "--example",
                "gen_fixtures",
            ],
            &[],
        )?;
        run_step(
            root,
            "cargo",
            &[
                "test",
                "--locked",
                "-p",
                "teburu-wasm",
                "--test",
                "parity_golden",
            ],
            &[("TEBURU_UPDATE_GOLDEN", "1")],
        )?;
        write_synthetic_manifest(root)?;
        verify_synthetic(root).map_err(|errors| errors.join("; "))
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn wild_verify() -> ExitCode {
    let root = demo_set_1_root();
    let corpus = match load_demo_set_1() {
        Ok(corpus) => corpus,
        Err(error) => {
            eprintln!("error: wild corpus manifest load failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    match corpus.verify() {
        Ok(report) => {
            println!(
                "wild corpus: OK ({} files, {} bytes verified, {} categories, root {})",
                report.file_count,
                report.total_bytes,
                report.by_category.len(),
                root.display()
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: wild corpus verification failed: {error}");
            ExitCode::FAILURE
        }
    }
}
