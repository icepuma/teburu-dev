//! `xtask wasm size` command implementation: reports raw/gzip/brotli sizes for
//! built `@teburu/wasm` packages under `packages/teburu-wasm/pkg*`, records a
//! deterministic size baseline, and enforces regression/budget gates.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use serde::{Deserialize, Serialize};

const BASELINE_SCHEMA: &str = "teburu.wasm.size-baseline.v1";
const REPORT_SCHEMA: &str = "teburu.wasm.size.v1";

/// Entry point for `xtask wasm size [--json] [--check] [--record-baseline] [--baseline <json>]`.
pub(crate) fn size(root: &Path, args: &[String]) -> ExitCode {
    let options = match parse_options(root, args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let packs = match measure_packs(root) {
        Ok(packs) => packs,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    if options.json {
        let report = SizeReport {
            schema: REPORT_SCHEMA,
            version: env!("CARGO_PKG_VERSION"),
            packs: packs.iter().map(PackReport::from).collect(),
        };
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("error: cannot encode wasm size report: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        print_table(&packs);
    }

    if options.record_baseline {
        if options.check {
            eprintln!("error: --record-baseline and --check cannot be combined");
            return ExitCode::FAILURE;
        }
        match record_baseline(&options.baseline, &packs) {
            Ok(()) => println!(
                "wasm size: recorded baseline to {}",
                options.baseline.display()
            ),
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        }
    }
    if options.check {
        let baseline = match read_baseline(&options.baseline) {
            Ok(baseline) => baseline,
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        };
        let failures = evaluate_check(&packs, &baseline);
        if failures.is_empty() {
            println!(
                "wasm size: check OK against {} (raw/gzip/brotli regression + configured budgets)",
                options.baseline.display()
            );
        } else {
            eprintln!("wasm size: check failed:");
            for failure in failures {
                eprintln!("  - {failure}");
            }
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

struct Options {
    json: bool,
    check: bool,
    record_baseline: bool,
    baseline: PathBuf,
}

fn parse_options(root: &Path, args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        json: false,
        check: false,
        record_baseline: false,
        baseline: root.join("docs").join("benchmarks").join("wasm-sizes.json"),
    };
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => options.json = true,
            "--check" => options.check = true,
            "--record-baseline" => options.record_baseline = true,
            "--baseline" => {
                index += 1;
                let Some(path) = args.get(index) else {
                    return Err("--baseline requires a path".to_owned());
                };
                options.baseline = PathBuf::from(path);
            }
            other => return Err(format!("unknown wasm size option: {other:?}")),
        }
        index += 1;
    }
    Ok(options)
}

fn measure_packs(root: &Path) -> Result<Vec<PackSize>, String> {
    let package_dir = root.join("packages").join("teburu-wasm");
    let entries = fs::read_dir(&package_dir)
        .map_err(|error| format!("cannot read {}: {error}", package_dir.display()))?;
    let mut packs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if (name == "pkg" || name.starts_with("pkg-")) && path.join("teburu_wasm_bg.wasm").is_file()
        {
            packs.push((name.to_owned(), path));
        }
    }
    packs.sort_by(|a, b| a.0.cmp(&b.0));
    if packs.is_empty() {
        return Err(format!(
            "no built @teburu/wasm package found under {} (expected pkg/teburu_wasm_bg.wasm; run `cd packages/teburu-wasm && bun run build:packs`)",
            package_dir.display()
        ));
    }
    Ok(packs
        .into_iter()
        .map(|(package, path)| measure_pack(package, &path))
        .collect())
}

fn measure_pack(package: String, path: &Path) -> PackSize {
    let wasm = path.join("teburu_wasm_bg.wasm");
    let js = path.join("teburu_wasm.js");
    let dts = path.join("teburu_wasm.d.ts");
    PackSize {
        package,
        wasm_raw: file_len(&wasm),
        wasm_gzip: compress_len(&wasm, "gzip", &["-9", "-c"]),
        wasm_brotli: compress_len(&wasm, "brotli", &["-q", "11", "-c"]),
        js_bytes: file_len(&js),
        dts_bytes: file_len(&dts),
    }
}

fn print_table(rows: &[PackSize]) {
    println!(
        "{:<16} {:>12} {:>12} {:>12} {:>10} {:>10}",
        "package", "wasm_raw", "wasm_gzip", "wasm_brotli", "js", "dts"
    );
    for row in rows {
        println!(
            "{:<16} {:>12} {:>12} {:>12} {:>10} {:>10}",
            row.package,
            row.wasm_raw,
            format_optional(row.wasm_gzip),
            format_optional(row.wasm_brotli),
            row.js_bytes,
            row.dts_bytes
        );
    }
    println!(
        "note: gzip/brotli sizes measured via `gzip -9 -c` / `brotli -q 11 -c` when available; raw wasm is the wasm-opt profile produced by packages/teburu-wasm/scripts/build.ts."
    );
}

#[derive(Debug, Clone)]
struct PackSize {
    package: String,
    wasm_raw: u64,
    wasm_gzip: Option<u64>,
    wasm_brotli: Option<u64>,
    js_bytes: u64,
    dts_bytes: u64,
}

#[derive(Debug, Serialize)]
struct SizeReport {
    schema: &'static str,
    version: &'static str,
    packs: Vec<PackReport>,
}

#[derive(Debug, Serialize)]
struct PackReport {
    package: String,
    wasm_raw_bytes: u64,
    wasm_gzip_bytes: Option<u64>,
    wasm_brotli_bytes: Option<u64>,
    js_bytes: u64,
    dts_bytes: u64,
}

impl From<&PackSize> for PackReport {
    fn from(row: &PackSize) -> Self {
        Self {
            package: row.package.clone(),
            wasm_raw_bytes: row.wasm_raw,
            wasm_gzip_bytes: row.wasm_gzip,
            wasm_brotli_bytes: row.wasm_brotli,
            js_bytes: row.js_bytes,
            dts_bytes: row.dts_bytes,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SizeBaseline {
    schema: String,
    tolerance_percent: f64,
    tolerance_bytes: u64,
    packs: BTreeMap<String, PackBaseline>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PackBaseline {
    wasm_raw_bytes: u64,
    wasm_gzip_bytes: Option<u64>,
    wasm_brotli_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    budget_raw_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    budget_gzip_bytes: Option<u64>,
}

fn read_baseline(path: &Path) -> Result<SizeBaseline, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("cannot read baseline {}: {error}", path.display()))?;
    let baseline: SizeBaseline = serde_json::from_str(&text)
        .map_err(|error| format!("cannot parse baseline {}: {error}", path.display()))?;
    if baseline.schema != BASELINE_SCHEMA {
        return Err(format!(
            "unsupported wasm size baseline schema {:?} in {} (expected {BASELINE_SCHEMA})",
            baseline.schema,
            path.display()
        ));
    }
    Ok(baseline)
}

fn record_baseline(path: &Path, rows: &[PackSize]) -> Result<(), String> {
    let existing = read_baseline(path).ok();
    let tolerance_percent = existing
        .as_ref()
        .map_or(5.0, |baseline| baseline.tolerance_percent);
    let tolerance_bytes = existing
        .as_ref()
        .map_or(32 * 1024, |baseline| baseline.tolerance_bytes);
    let mut packs = BTreeMap::new();
    for row in rows {
        let budgets = existing
            .as_ref()
            .and_then(|baseline| baseline.packs.get(&row.package));
        packs.insert(
            row.package.clone(),
            PackBaseline {
                wasm_raw_bytes: row.wasm_raw,
                wasm_gzip_bytes: row.wasm_gzip,
                wasm_brotli_bytes: row.wasm_brotli,
                budget_raw_bytes: budgets.and_then(|pack| pack.budget_raw_bytes),
                budget_gzip_bytes: budgets.and_then(|pack| pack.budget_gzip_bytes),
            },
        );
    }
    let baseline = SizeBaseline {
        schema: BASELINE_SCHEMA.to_owned(),
        tolerance_percent,
        tolerance_bytes,
        packs,
    };
    let mut text = serde_json::to_string_pretty(&baseline)
        .map_err(|error| format!("cannot encode wasm size baseline: {error}"))?;
    text.push('\n');
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    fs::write(path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

fn evaluate_check(rows: &[PackSize], baseline: &SizeBaseline) -> Vec<String> {
    let by_name: BTreeMap<&str, &PackSize> =
        rows.iter().map(|row| (row.package.as_str(), row)).collect();
    let mut failures = Vec::new();
    for (name, expected) in &baseline.packs {
        let Some(row) = by_name.get(name.as_str()) else {
            failures.push(format!(
                "{name}: missing built package (run `cd packages/teburu-wasm && bun run build:packs`)"
            ));
            continue;
        };
        compare_metric(
            &mut failures,
            name,
            "wasm_raw_bytes",
            row.wasm_raw,
            expected.wasm_raw_bytes,
            baseline,
        );
        compare_optional_metric(
            &mut failures,
            name,
            "wasm_gzip_bytes",
            row.wasm_gzip,
            expected.wasm_gzip_bytes,
            baseline,
        );
        compare_optional_metric(
            &mut failures,
            name,
            "wasm_brotli_bytes",
            row.wasm_brotli,
            expected.wasm_brotli_bytes,
            baseline,
        );
        if let Some(budget) = expected.budget_raw_bytes
            && row.wasm_raw > budget
        {
            failures.push(format!(
                "{name}: wasm_raw_bytes {} exceeds size budget {budget}",
                row.wasm_raw
            ));
        }
        if let (Some(budget), Some(measured)) = (expected.budget_gzip_bytes, row.wasm_gzip)
            && measured > budget
        {
            failures.push(format!(
                "{name}: wasm_gzip_bytes {measured} exceeds size budget {budget}"
            ));
        }
    }
    failures
}

fn compare_optional_metric(
    failures: &mut Vec<String>,
    pack: &str,
    metric: &str,
    measured: Option<u64>,
    baseline_value: Option<u64>,
    baseline: &SizeBaseline,
) {
    match (measured, baseline_value) {
        (Some(measured), Some(expected)) => {
            compare_metric(failures, pack, metric, measured, expected, baseline);
        }
        (None, Some(expected)) => failures.push(format!(
            "{pack}: {metric} unavailable (baseline {expected} B); install the compression tool used by `xtask wasm size`"
        )),
        _ => {}
    }
}

fn compare_metric(
    failures: &mut Vec<String>,
    pack: &str,
    metric: &str,
    measured: u64,
    expected: u64,
    baseline: &SizeBaseline,
) {
    let percent_allowance = (expected as f64 * baseline.tolerance_percent / 100.0).ceil() as u64;
    let allowance = percent_allowance.max(baseline.tolerance_bytes);
    let limit = expected.saturating_add(allowance);
    if measured > limit {
        failures.push(format!(
            "{pack}: {metric} {measured} B exceeds baseline {expected} B + allowance (limit {limit} B)"
        ));
    }
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| meta.len())
}

fn compress_len(path: &Path, tool: &str, args: &[&str]) -> Option<u64> {
    let file = fs::File::open(path).ok()?;
    let output = Command::new(tool)
        .args(args)
        .stdin(Stdio::from(file))
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(output.stdout.len() as u64)
}

fn format_optional(value: Option<u64>) -> String {
    value.map_or_else(|| "n/a".to_owned(), |value| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn baseline() -> SizeBaseline {
        SizeBaseline {
            schema: BASELINE_SCHEMA.to_owned(),
            tolerance_percent: 5.0,
            tolerance_bytes: 1024,
            packs: BTreeMap::from([(
                "pkg".to_owned(),
                PackBaseline {
                    wasm_raw_bytes: 10_000,
                    wasm_gzip_bytes: Some(4_000),
                    wasm_brotli_bytes: Some(3_000),
                    budget_raw_bytes: Some(11_000),
                    budget_gzip_bytes: Some(4_500),
                },
            )]),
        }
    }

    fn row(raw: u64, gzip: Option<u64>, brotli: Option<u64>) -> PackSize {
        PackSize {
            package: "pkg".to_owned(),
            wasm_raw: raw,
            wasm_gzip: gzip,
            wasm_brotli: brotli,
            js_bytes: 100,
            dts_bytes: 50,
        }
    }

    #[test]
    fn check_accepts_within_tolerance_and_budgets() {
        let failures = evaluate_check(&[row(10_500, Some(4_100), Some(3_050))], &baseline());
        assert!(failures.is_empty(), "{failures:?}");
    }

    #[test]
    fn check_rejects_regression_missing_pack_and_budget_overflow() {
        let regressed = evaluate_check(&[row(11_200, Some(4_600), Some(3_100))], &baseline());
        assert!(regressed.iter().any(|item| item.contains("wasm_raw_bytes")));
        assert!(
            regressed
                .iter()
                .any(|item| item.contains("wasm_gzip_bytes"))
        );
        assert!(regressed.iter().any(|item| item.contains("budget")));

        let missing = evaluate_check(&[], &baseline());
        assert!(
            missing
                .iter()
                .any(|item| item.contains("missing built package"))
        );

        let missing_compressor = evaluate_check(&[row(10_000, None, Some(3_000))], &baseline());
        assert!(
            missing_compressor
                .iter()
                .any(|item| item.contains("wasm_gzip_bytes unavailable"))
        );
    }
}
