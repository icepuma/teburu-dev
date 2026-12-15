//! `xtask wasm size` command implementation: reports raw/gzip/brotli sizes for
//! built `@teburu/wasm` packages under `packages/teburu-wasm/pkg*`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

/// Entry point for `xtask wasm size [--json]`.
pub(crate) fn size(root: &Path, args: &[String]) -> ExitCode {
    let json = args.iter().any(|arg| arg == "--json");
    if let Some(unknown) = args.iter().find(|arg| arg.as_str() != "--json") {
        eprintln!("unknown wasm size option: {unknown:?}");
        return ExitCode::FAILURE;
    }
    let package_dir = root.join("packages").join("teburu-wasm");
    let mut packs = Vec::new();
    match fs::read_dir(&package_dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if name == "pkg" || name.starts_with("pkg-") {
                    let wasm = path.join("teburu_wasm_bg.wasm");
                    if wasm.is_file() {
                        packs.push((name.to_owned(), path));
                    }
                }
            }
        }
        Err(error) => {
            eprintln!("error: cannot read {}: {error}", package_dir.display());
            return ExitCode::FAILURE;
        }
    }
    packs.sort_by(|a, b| a.0.cmp(&b.0));
    if packs.is_empty() {
        eprintln!(
            "error: no built @teburu/wasm package found under {} (expected pkg/teburu_wasm_bg.wasm; run `cd packages/teburu-wasm && npm run build`)",
            package_dir.display()
        );
        return ExitCode::FAILURE;
    }
    let mut rows = Vec::new();
    for (name, path) in &packs {
        let wasm = path.join("teburu_wasm_bg.wasm");
        let js = path.join("teburu_wasm.js");
        let dts = path.join("teburu_wasm.d.ts");
        let raw = file_len(&wasm);
        let gzip = compress_len(&wasm, "gzip", &["-9", "-c"]);
        let brotli = compress_len(&wasm, "brotli", &["-q", "11", "-c"]);
        let js_len = file_len(&js);
        let dts_len = file_len(&dts);
        rows.push(PackSize {
            package: name.clone(),
            wasm_raw: raw,
            wasm_gzip: gzip,
            wasm_brotli: brotli,
            js_bytes: js_len,
            dts_bytes: dts_len,
        });
    }
    if json {
        println!("{{");
        println!("  \"schema\": \"teburu.wasm.size.v1\",");
        println!("  \"version\": \"{}\",", env!("CARGO_PKG_VERSION"));
        println!("  \"packs\": [");
        for (index, row) in rows.iter().enumerate() {
            let comma = if index + 1 == rows.len() { "" } else { "," };
            println!(
                "    {{\"package\": \"{}\", \"wasm_raw_bytes\": {}, \"wasm_gzip_bytes\": {}, \"wasm_brotli_bytes\": {}, \"js_bytes\": {}, \"dts_bytes\": {}}}{}",
                row.package,
                row.wasm_raw,
                option_num(row.wasm_gzip),
                option_num(row.wasm_brotli),
                row.js_bytes,
                row.dts_bytes,
                comma
            );
        }
        println!("  ]");
        println!("}}");
    } else {
        println!(
            "{:<16} {:>12} {:>12} {:>12} {:>10} {:>10}",
            "package", "wasm_raw", "wasm_gzip", "wasm_brotli", "js", "dts"
        );
        for row in &rows {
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
            "note: gzip/brotli sizes measured via `gzip -9 -c` / `brotli -q 11 -c` when available; raw wasm is the wasm-opt profile produced by packages/teburu-wasm/scripts/build.mjs."
        );
    }
    ExitCode::SUCCESS
}

struct PackSize {
    package: String,
    wasm_raw: u64,
    wasm_gzip: Option<u64>,
    wasm_brotli: Option<u64>,
    js_bytes: u64,
    dts_bytes: u64,
}

fn file_len(path: &PathBuf) -> u64 {
    fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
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

fn option_num(value: Option<u64>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

fn format_optional(value: Option<u64>) -> String {
    value.map_or_else(|| "n/a".to_owned(), |value| value.to_string())
}
