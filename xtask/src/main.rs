//! Workspace automation tasks for Teburu.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod bench;
mod checks;
mod conformance;
mod fixtures;
mod functions;
mod stress;
mod wasm;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives inside the workspace")
        .to_path_buf()
}

/// Dependency rules for workspace crates: crate -> allowed `teburu-*` dependencies.
/// Internal crates must point inward and must never introduce cycles.
fn allowed_internal_dependencies() -> BTreeMap<&'static str, &'static [&'static str]> {
    BTreeMap::from([
        (
            "teburu",
            &[
                "teburu-core",
                "teburu-formula",
                "teburu-graph",
                "teburu-calc",
                "teburu-functions",
                "teburu-runtime",
                "teburu-vba",
                "teburu-ooxml",
                "teburu-wire",
                "teburu-testkit",
            ][..],
        ),
        ("teburu-wasm", &["teburu"][..]),
        ("teburu-cli", &["teburu"][..]),
        ("teburu-webservice", &["teburu", "teburu-testkit"][..]),
        ("teburu-core", &[][..]),
        ("teburu-formula", &["teburu-core"][..]),
        ("teburu-graph", &["teburu-core", "teburu-formula"][..]),
        (
            "teburu-calc",
            &["teburu-core", "teburu-formula", "teburu-graph"][..],
        ),
        (
            "teburu-functions",
            &[
                "teburu-core",
                "teburu-calc",
                "teburu-formula",
                "teburu-graph",
            ][..],
        ),
        (
            "teburu-runtime",
            &[
                "teburu-core",
                "teburu-graph",
                "teburu-calc",
                "teburu-functions",
            ][..],
        ),
        (
            "teburu-vba",
            &[
                "teburu-core",
                "teburu-runtime",
                "teburu-functions",
                "teburu-calc",
                "teburu-graph",
            ][..],
        ),
        (
            "teburu-ooxml",
            &["teburu-core", "teburu-formula", "teburu-wire"][..],
        ),
        (
            "teburu-wire",
            &[
                "teburu-core",
                "teburu-graph",
                "teburu-runtime",
                "teburu-vba",
            ][..],
        ),
        (
            "teburu-testkit",
            &[
                "teburu-core",
                "teburu-formula",
                "teburu-graph",
                "teburu-calc",
                "teburu-functions",
                "teburu-runtime",
                "teburu-vba",
                "teburu-ooxml",
                "teburu-wire",
            ][..],
        ),
        (
            "teburu-bench",
            &[
                "teburu",
                "teburu-core",
                "teburu-formula",
                "teburu-graph",
                "teburu-calc",
                "teburu-functions",
                "teburu-runtime",
                "teburu-vba",
                "teburu-ooxml",
                "teburu-wire",
                "teburu-testkit",
            ][..],
        ),
        (
            "xtask",
            &["teburu", "teburu-calc", "teburu-bench", "teburu-testkit"][..],
        ),
    ])
}

fn dependency_names(manifest: &str) -> Vec<String> {
    let mut deps = Vec::new();
    let mut in_deps = false;
    for raw in manifest.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') && line.ends_with(']') {
            let header = line[1..line.len() - 1].trim();
            in_deps = matches!(
                header,
                "dependencies" | "dev-dependencies" | "build-dependencies"
            );
            for prefix in ["dependencies.", "dev-dependencies.", "build-dependencies."] {
                if let Some(rest) = header.strip_prefix(prefix) {
                    let name = rest.split('.').next().unwrap_or("").trim();
                    if !name.is_empty() {
                        deps.push(name.to_string());
                    }
                }
            }
            continue;
        }
        if !in_deps || line.is_empty() {
            continue;
        }
        if let Some((name, _)) = line.split_once('=') {
            let name = name.trim();
            if !name.is_empty() {
                deps.push(name.to_string());
            }
        }
    }
    deps.sort();
    deps.dedup();
    deps
}

fn check_dependencies(root: &Path) -> Result<(), Vec<String>> {
    let allowed = allowed_internal_dependencies();
    let mut errors = Vec::new();
    let crates_dir = root.join("crates");
    let mut manifests: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(&crates_dir) {
        for entry in entries.flatten() {
            let manifest = entry.path().join("Cargo.toml");
            if manifest.is_file() {
                manifests.push((entry.file_name().to_string_lossy().into_owned(), manifest));
            }
        }
    }
    manifests.push(("xtask".to_string(), root.join("xtask/Cargo.toml")));
    manifests.sort_by(|a, b| a.0.cmp(&b.0));

    for (dir_name, manifest_path) in manifests {
        let text = match fs::read_to_string(&manifest_path) {
            Ok(text) => text,
            Err(err) => {
                errors.push(format!(
                    "{}: cannot read manifest: {err}",
                    manifest_path.display()
                ));
                continue;
            }
        };
        let package = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("name = "))
            .map_or(dir_name, |value| value.trim().trim_matches('"').to_string());
        let Some(expected_deps) = allowed.get(package.as_str()) else {
            errors.push(format!(
                "{package}: package is not listed in xtask dependency rules"
            ));
            continue;
        };
        for dep in dependency_names(&text) {
            if !dep.starts_with("teburu-") && dep != "teburu" {
                continue;
            }
            if !expected_deps.contains(&dep.as_str()) {
                errors.push(format!(
                    "{package}: dependency `{dep}` is not allowed (allowed: {expected_deps:?})"
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn main() -> ExitCode {
    let root = workspace_root();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["release", "prepare", version] => {
            match std::process::Command::new("python3")
                .args(["scripts/prepare_release.py", version])
                .current_dir(root)
                .status()
            {
                Ok(status) if status.success() => ExitCode::SUCCESS,
                Ok(_) => ExitCode::FAILURE,
                Err(error) => {
                    eprintln!("cannot start release preparation: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        ["fixtures", "verify"] => fixtures::verify(&root),
        ["fixtures", "verify-synthetic"] => match fixtures::verify_synthetic(&root) {
            Ok(()) => ExitCode::SUCCESS,
            Err(errors) => {
                for err in errors {
                    eprintln!("error: {err}");
                }
                ExitCode::FAILURE
            }
        },
        ["fixtures", "regenerate"] => fixtures::regenerate(&root),
        ["wild", "verify"] => fixtures::wild_verify(),
        ["schema", "check"] => checks::schema_check(&root),
        ["export-roundtrip", rest @ ..] => {
            let rest: Vec<String> = rest.iter().map(|value| (*value).to_owned()).collect();
            let mut limit = None;
            let mut index = 0;
            while index < rest.len() {
                match rest[index].as_str() {
                    "--limit" => {
                        let Some(value) = rest.get(index + 1) else {
                            eprintln!("error: --limit requires a value");
                            return ExitCode::FAILURE;
                        };
                        match value.parse::<usize>() {
                            Ok(parsed) => limit = Some(parsed),
                            Err(error) => {
                                eprintln!("error: invalid --limit {value:?}: {error}");
                                return ExitCode::FAILURE;
                            }
                        }
                        index += 2;
                    }
                    other => {
                        eprintln!("error: unknown export-roundtrip option {other:?}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            checks::export_roundtrip(&root, limit)
        }
        ["vba", "coverage"] => checks::vba_coverage(&root, "check"),
        ["vba", "coverage", mode] => checks::vba_coverage(&root, mode),
        ["ci"] => checks::ci(&root),
        ["bench", rest @ ..] => {
            let rest: Vec<String> = rest.iter().map(|value| (*value).to_owned()).collect();
            bench::run(&root, &rest)
        }
        ["wasm", "size", rest @ ..] => {
            let rest: Vec<String> = rest.iter().map(|value| (*value).to_owned()).collect();
            wasm::size(&root, &rest)
        }
        ["conformance", "check"] => conformance::check(&root),
        ["stress", "check"] => stress::check(&root),
        ["functions", "check"] => functions::check(&root),
        ["functions", "dashboard"] => functions::dashboard(&root, false),
        ["functions", "dashboard", "--check"] => functions::dashboard(&root, true),
        ["functions", "okf"] => functions::okf_bundle(&root, false),
        ["functions", "okf", "--check"] => functions::okf_bundle(&root, true),
        ["functions", "list"] => functions::list(&root),
        ["functions", "scaffold", family, name] => functions::scaffold(&root, family, name, false),
        ["functions", "scaffold", family, name, "--force"] => {
            functions::scaffold(&root, family, name, true)
        }
        ["deps", "check"] => match check_dependencies(&root) {
            Ok(()) => {
                println!("dependency rules: OK");
                ExitCode::SUCCESS
            }
            Err(errors) => {
                for err in errors {
                    eprintln!("error: {err}");
                }
                ExitCode::FAILURE
            }
        },
        [] | ["--help" | "-h"] => {
            println!(
                "usage: cargo xtask <release prepare X.Y.Z | ci | deps check | conformance check | stress check | schema check | export-roundtrip [--limit N] | fixtures <verify|verify-synthetic|regenerate> | wild verify | vba coverage [check|render] | bench [--list] [--quick|--full] [--filter <substr>] [--output <json>] [--check] [--record-baseline] | wasm size [--json] [--check] [--record-baseline] [--baseline <json>] | functions <check|dashboard [--check]|okf [--check]|list|scaffold <family> <NAME> [--force]>>"
            );
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("unknown xtask command: {other:?}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_name_is_xtask() {
        assert_eq!(env!("CARGO_PKG_NAME"), "xtask");
    }

    #[test]
    fn dependency_names_reads_tables_and_inline_tables() {
        let manifest = r#"
[package]
name = "teburu-demo"

[dependencies]
teburu-core = { workspace = true }
serde = "1"

[dev-dependencies]
teburu-wire = { workspace = true }

[dependencies.teburu-graph]
workspace = true
"#;
        assert_eq!(
            dependency_names(manifest),
            vec!["serde", "teburu-core", "teburu-graph", "teburu-wire"]
        );
    }

    #[test]
    fn dependency_rules_accept_current_workspace() {
        let root = workspace_root();
        assert!(check_dependencies(&root).is_ok());
    }
}
