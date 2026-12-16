use super::{
    CliError, EXIT_OK, EXIT_USAGE, ExitCode, canonical_json, cmd_bundle_export, cmd_bundle_import,
    json, workflows,
};

pub(super) fn cmd_bundle(args: &[String]) -> Result<u8, CliError> {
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

pub(super) fn print_usage() {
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

pub(super) fn print_validate_help() {
    println!(
        "\
USAGE:
    teburu validate <workbook.xlsx> --manifest <manifest.json> [--mode static|full] [--strict|--lenient] [--output <report.json>]

Defaults: --mode full --strict. Prints the canonical teburu.runtime.validation.v1 report JSON.
Exit 0 when report.ok is true, 1 when validation diagnostics contain errors, 2 on usage/API errors."
    );
}

pub(super) fn print_run_help() {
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

pub(super) fn print_explain_help() {
    println!(
        "\
USAGE:
    teburu explain <workbook.xlsx> --manifest <manifest.json> --inputs <inputs.json> --target <Sheet!Cell|output:name> [--output <result.json>]

Prints canonical teburu.cli.explain-result.v1 JSON with a bounded error explanation.
Exit 0 when found, 1 when the target is not an error, 2 on usage/API errors."
    );
}

pub(super) fn print_info_help() {
    println!(
        "\
USAGE:
    teburu info <workbook.xlsx> [--output <info.json>]
Prints canonical teburu.cli.info-result.v1 JSON (format, capabilities, fidelity, diagnostics)."
    );
}

pub(super) fn print_emit_help() {
    println!(
        "\
USAGE:
    teburu emit <workbook.xlsx> --output <out.xlsx>
Emits the workbook via the lossless F0/F1 pipeline (unmodified input returns exact original bytes)."
    );
}

pub(super) fn print_bundle_help() {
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

pub(super) fn print_error(error: &CliError) -> ExitCode {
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
