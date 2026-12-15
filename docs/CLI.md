# Teburu CLI (`teburu`)

Run the CLI from the repository root with `cargo run --locked -p teburu-cli --` followed by a command.
The reference below uses `teburu` as shorthand. The CLI writes JSON to standard output and reports errors on standard error.

## Calculate a quote and trace an error

Use a POSIX shell without `set -e` for this example. The [sample workbook](../crates/teburu-wasm/tests/fixtures/quote.xlsx)
contains an intentional division by zero. The [binding manifest](../crates/teburu-wasm/tests/fixtures/quote-manifest.json)
maps `quantity` and `price` to cells A1 and A2. The commands create one temporary input file and leave the workbook unchanged.

```sh
sample=crates/teburu-wasm/tests/fixtures
out=$(mktemp -d)
cat > "$out/inputs.json" <<'JSON'
{
  "schema": "teburu.runtime.inputs.v1",
  "schema_version": 1,
  "inputs": {
    "quantity": {"kind": "number", "value": 5},
    "price": {"kind": "number", "value": 4}
  }
}
JSON
cargo run --locked -p teburu-cli -- run "$sample/quote.xlsx" \
  --manifest "$sample/quote-manifest.json" --inputs "$out/inputs.json" --lenient
echo "Run exit code $?"
cargo run --locked -p teburu-cli -- explain "$sample/quote.xlsx" \
  --manifest "$sample/quote-manifest.json" --inputs "$out/inputs.json" --target output:broken
```

Check these fields in the two JSON results.

| Command | Expected result | Meaning |
|---|---|---|
| `run` | `outputs.total.value` is `20`, `outputs.label.value` is `"low"`, and the exit code is `1`. | The total is valid. The separate output `broken` contains `#DIV/0!`. The `--lenient` option keeps the outputs available for inspection. |
| `explain` | `found` is `true`. The first item in `explanation.root_causes` identifies `Sheet1!C1` and `=1/0`. | The error comes from a formula in the workbook. Changing the quantity cannot correct it. |

For a script that must stop on model errors, use `--strict` and check the exit code before reading outputs.
For your own workbook, replace both the workbook and the manifest. See the [binding contract](schema/runtime-v1.md#22-bindings).

## 1. Global behavior and exit codes

```text
teburu --help
teburu --version
teburu <command> [options]
```

- **Output:** successful results are compact canonical JSON (sorted keys, finite numbers) on **stdout**, terminated by one `\n`. `--output <path>` writes that JSON to a file instead (only for commands that document it).
- **Errors:** usage, I/O, manifest/inputs schema, and runtime API errors print a canonical JSON error object to **stderr** and exit `2`.
- **No ambient UI/network:** the library never renders UI, blocks on prompts, opens sockets, or accesses environment variables. Prompts/forms/messages/capabilities are explicit `InputRequest`/`CapabilityRequest` values; the CLI surfaces them as JSON and resumes only from supplies provided in JSON plan files.
- **Filesystem/env assumptions:** the CLI reads the workbook/manifest/inputs/responses/plan files named on the command line and writes only the named `--output` path(s) (or a directory for `bundle export --format ndjson`). It does not read env vars for behavior (except standard process/CLI facilities). It uses no temp files.

| Exit code | Meaning |
|---|---|
| `0` | Success: validation `ok` (warnings allowed), `run` completed/valid, workflow completed, explanation found, bundle/emit/info succeeded, `--help`/`--version`. |
| `1` | Workbook validation/model errors (`validate` / `run` report `ok=false`), workflow `Failed`, or `explain` target is not currently an error (`found=false`). Lenient `run` still surfaces outputs alongside diagnostics. |
| `2` | Usage/argument error, file I/O error, malformed JSON, invalid manifest/input/response schema, unsupported schema version, graph-only or missing-blob bundle failure, or runtime API error (e.g. wrong input type). |
| `3` | Workflow suspended in `InputRequired` or `CapabilityRequired` after applying available JSON prefills/responses; pending requests are in the result JSON. Re-run with additional `--responses`/`--prefill` entries to continue. |

Error JSON schema (`teburu.cli.error.v1`):

```json
{"error":{"kind":"usage","message":"missing required option --manifest <manifest.json>"},"schema":"teburu.cli.error.v1","schema_version":1}
```

Kinds: `usage`, `io`, `json`, `schema`, `inputs`, `automation`, `ooxml`, `bundle`, `runtime`, `workbook`, `document`, `evaluation`, `vba`.

---

## 2. Command reference

### 2.1 `validate`

```text
teburu validate <workbook.xlsx> --manifest <manifest.json> [--mode static|full] [--strict|--lenient] [--output <report.json>]
```

- Imports the workbook from bytes (never mutates it), parses the versioned binding manifest (`teburu.runtime.manifest.v1`, see [runtime-v1.md](schema/runtime-v1.md)), creates a runtime (which validates the manifest targets/types/defaults against the workbook), and runs validation.
- `--mode static` / `static-only` validates parse/opaque formulas, unresolved names/sheets/tables/external links, cycles vs iterative settings, bindings, lints, etc. **without recalculation**. `--mode full` (default) adds recalculation and post-calc error analysis.
- `--strict` (default) sets `outputs_allowed=false` when error diagnostics exist; `--lenient` keeps `outputs_allowed=true` while still reporting `ok=false` and exit `1`. Passing both is a usage error.
- Prints a canonical `teburu.runtime.validation.v1` report (see [runtime-v1.md §6.1](schema/runtime-v1.md#61-validation-report-tebururuntimevalidationv1)).
- Exit `0` when `ok=true`, `1` when `ok=false`, `2` on usage/IO/schema/runtime errors.

Example:

```sh
teburu validate model.xlsx --manifest bindings.json --mode full --strict
```

### 2.2 `run`

```text
teburu run <workbook.xlsx> --manifest <manifest.json> --inputs <inputs.json> \
    [--workflow <name>] [--responses <plan.json>] [--prefill <plan.json>] \
    [--strict|--lenient] [--output <result.json>]
```

Workbook run (no `--workflow`):

1. Import workbook bytes and parse the manifest and `--inputs` document (`teburu.runtime.inputs.v1`).
2. Apply named inputs and optional direct cell inputs in batches, then perform **one** recalculation.
3. Run full validation with `--lenient` (default for `run`) or `--strict`.
4. Print `teburu.cli.run-result.v1` JSON. Exit `0` if `report.ok` else `1`. Strict mode replaces `outputs` with `null` when outputs are blocked; lenient mode keeps outputs (Excel error values appear as `{"kind":"error","value":"#DIV/0!"}` data).

Workflow run (`--workflow <name>`):

1. Steps 1–2 apply inputs and recalculate baseline outputs as above.
2. Registers the built-in deterministic CLI workflow `name` (see §4), applies `--prefill` entries to the runtime, and calls `run_workflow`.
3. While suspended (`InputRequired`/`CapabilityRequired`), the CLI matches `--responses` entries to pending requests (inputs by request id then spec name; capabilities by request id), calls `provide_inputs`/`provide_capability_results` or `decline_input`/`decline_capability`, and continues until completed/failed or no matching response remains. The automation loop is capped at **256** resume steps.
4. Prints `teburu.cli.run-result.v1` JSON. Exit `0` for `Completed`, `1` for `Failed`, `3` if still suspended (pending requests in JSON). `validation` is `null` in workflow mode.

`teburu.cli.run-result.v1` keys are the `teburu.runtime.session-snapshot.v1` fields (`state`, `base_revision`, `working_revision`, `recalc_generation`, `dirty`, `inputs`, `direct_inputs`, `outputs`, `pending_inputs`, `pending_capabilities`, `messages`, `workflow_outputs`, `diagnostics`, `error_analysis`) wrapped with `schema: "teburu.cli.run-result.v1"`, `schema_version: 1`, and an additional `validation` (`ValidationReportDto | null`) field. `outputs` is `null` when stale or blocked by strict policy.

Example result excerpt:

```json
{"base_revision":0,"dirty":false,"inputs":{"price":{"kind":"number","value":4.0},"quantity":{"kind":"number","value":5.0}},"outputs":{"label":{"kind":"text","value":"low"},"total":{"kind":"number","value":20.0}},"schema":"teburu.cli.run-result.v1","schema_version":1,"state":"ready","validation":{"ok":true},"workflow_outputs":{}}
```

Inputs JSON (`teburu.runtime.inputs.v1`, canonical schema in [runtime-v1.md §4](schema/runtime-v1.md#4-input-values-document-tebururuntimeinputsv1)):

```json
{
  "schema": "teburu.runtime.inputs.v1",
  "schema_version": 1,
  "inputs": {
    "quantity": {"kind": "number", "value": 5.0},
    "price": {"kind": "number", "value": 4.0}
  },
  "cells": [
    {"sheet": "Sheet1", "cell": "A1", "value": {"kind": "number", "value": 7.0}}
  ]
}
```

Named keys must match manifest input names; direct `cells` bypass named bindings and are validated by the runtime. Use the canonical typed `InputValueDto` (`number`, `integer`, `bool`, `text`, `date`, `date_time`, `error`, `matrix`, `form`, `blob` with Base64).

### 2.3 `explain`

```text
teburu explain <workbook.xlsx> --manifest <manifest.json> --inputs <inputs.json> \
    --target <Sheet!Cell|output:name> [--responses <plan.json>] [--prefill <plan.json>] [--output <result.json>]
```

Applies inputs, recalculates, and produces a bounded `ErrorExplanationDto` (see [runtime-v1.md §6.3](schema/runtime-v1.md#63-error-analysis-and-explanation)) for the target cell (`Sheet1!C1`) or output binding (`output:broken`). Prefill/response plan files are parsed and validated if present (prefills applied; no workflow is started).

Result schema (`teburu.cli.explain-result.v1`):

```json
{
  "schema": "teburu.cli.explain-result.v1",
  "schema_version": 1,
  "target": "Sheet1!C1",
  "found": true,
  "explanation": {
    "target": {"kind": "cell", "location": {"sheet_id": "sh_...", "sheet_name": "Sheet1", "cell": "C1"}},
    "error": "#DIV/0!",
    "kind": "div0",
    "is_root_cause": true,
    "in_cycle": false,
    "root_causes": [{"location": {"sheet_id": "sh_...", "sheet_name": "Sheet1", "cell": "C1"}, "error": "#DIV/0!", "kind": "div0", "formula": "=1/0", "in_cycle": false}],
    "precedent_path": [{"sheet_id": "sh_...", "sheet_name": "Sheet1", "cell": "C1"}],
    "affected_outputs": ["broken"],
    "affected_cells": [],
    "notes": []
  }
}
```

Exit `0` when `found=true`, `1` when target is not an error (`found=false`, `"explanation":null`), `2` for usage/IO/schema/runtime errors or invalid target syntax.

### 2.4 `info`

```text
teburu info <workbook.xlsx> [--output <info.json>]
```

Prints `teburu.cli.info-result.v1`: `format` (`xlsx`/`xlsm`/`xltx`/`xltm`), `namespace` (`transitional`/`strict`), `extension_hint`, `workbook_part`, `content_type`, `f0_eligible`, `capabilities` (part counts, worksheet count, opaque parts, VBA/external links/tables/charts/drawings/pivots/slicers/connections/query tables/comments/threaded comments/signatures/custom XML/ActiveX/web extensions flags), `fidelity` (`opaque_features`, `edit_blockers`, `notes`), and `diagnostics` (`DiagnosticDto` array). Import is parse-only; macros are never executed.

### 2.5 `emit`

```text
teburu emit <workbook.xlsx> --output <out.xlsx>
```

Imports the workbook and runs the lossless F0/F1 emission pipeline. For an unmodified workbook, output bytes are the exact original archive bytes (F0). Writes the workbook to `--output` and prints `teburu.cli.emit-result.v1` JSON (`bytes`, `output_sha256`, `f0_byte_identical`, `pass_through`, `preserved_opaque_features`, `vba_project_preserved`) to stdout.

### 2.6 `bundle export|import`

```text
teburu bundle export <workbook.xlsx> --output <path> [--format json|ndjson|zip]
teburu bundle import <bundle> --output <out.xlsx> [--format json|ndjson|zip]
```

- `--format json`: canonical self-contained single-file JSON with Base64-embedded content-addressed blobs (`teburu.bundle.v1`, see [docs/schema/bundle-v1.md](schema/bundle-v1.md)). Default for `export`.
- `--format zip`: deterministic ZIP container wrapping the NDJSON table + blob layout.
- `--format ndjson`: `export` writes a directory containing `manifest.json`, `nodes.ndjson`, `edges.ndjson`, `package_entries.ndjson`, and `blobs/<sha256>`. `import` reads such a directory and rejects missing/unsafe/unknown entries.
- `bundle import` auto-detects format when `--format` is omitted (`ndjson` for a directory, `zip` for `.zip`, otherwise `json`).
- `import` restores the full bundle and feeds `emit_bundle` (verifies required blobs and original archive; F0 exact bytes for unmodified workbooks). Graph-only bundles, missing blobs, corrupt blob hashes/sizes, malformed/newer-schema bundles, and graph-kind errors fail closed with exit `2`.
- `export` prints `teburu.cli.bundle-export-result.v1` (`format`, `entries`, `bytes`, `output`); `import` prints `teburu.cli.bundle-import-result.v1` (`format`, `revision`, `read_only`, `bytes`, `output_sha256`, `f0_byte_identical`, `output`).
- No database/storage adapter is involved; hosts persist the files described above.

Examples:

```sh
teburu bundle export model.xlsx --output model.bundle.json --format json
teburu bundle import model.bundle.json --output restored.xlsx
teburu bundle export model.xlsx --output model.bundle.zip --format zip
teburu bundle export model.xlsx --output model.bundle.dir --format ndjson
teburu bundle import model.bundle.dir --output restored.xlsx
```

---

## 3. Automation plan JSON (`teburu.cli.responses.v1`)

Used for both `--responses` and `--prefill` (same schema/parser; `--prefill` entries are installed with `runtime.prefill_input`/`prefill_capability` before `run_workflow`; `--responses` entries are applied only when a matching request is pending).

```json
{
  "schema": "teburu.cli.responses.v1",
  "schema_version": 1,
  "inputs": {
    "<request-id-or-spec-name>": { "kind": "text", "value": "Ada" }
  },
  "capabilities": {
    "<request-id>": { "kind": "env", "..." : "..." }
  },
  "declined_inputs": ["<request-id-or-spec-name>"],
  "declined_capabilities": ["<request-id>"]
}
```

- `inputs` maps request id **or** input spec name to `InputValueDto` (all value kinds from [runtime-v1.md §3.1](schema/runtime-v1.md#31-boundary-values-inputvaluedto-outputvaluedto)).
- `capabilities` maps request id to `CapabilityResultDto` (all result kinds from [runtime-v1.md §3.4](schema/runtime-v1.md#34-capability-requests-and-results)).
- Declined ids resume with the workflow's `was_declined` marker (the built-in workflows map this to a failed step with a `*_DECLINED` diagnostic code).
- All fields except `schema` and `schema_version` are optional and default empty. Unknown top-level fields, wrong schema/schema_version, unknown nested fields, malformed Base64, invalid result kinds, etc. fail closed with exit `2` and kind `automation`.

Examples for capability responses:

```json
{
  "schema": "teburu.cli.responses.v1",
  "schema_version": 1,
  "capabilities": {
    "vfs": {
      "kind": "vfs",
      "result": {"kind": "data", "data_base64": "aGVsbG8="}
    }
  }
}
```

```json
{
  "schema": "teburu.cli.responses.v1",
  "schema_version": 1,
  "capabilities": {
    "http": {
      "kind": "http",
      "response": {
        "status": 200,
        "headers": {"Content-Type": "text/plain"},
        "body_base64": "b2s=",
        "final_url": "https://example.com/final"
      }
    }
  }
}
```

```json
{
  "schema": "teburu.cli.responses.v1",
  "schema_version": 1,
  "capabilities": {
    "host_object": {
      "kind": "host_object",
      "handle": "obj:Scripting.Dictionary",
      "properties": {"alpha": "1", "beta": "2"}
    }
  }
}
```

---

## 4. Built-in deterministic CLI workflows (`run --workflow <name>`)

The CLI registers small deterministic `Workflow` implementations (never ambient UI/I/O) to exercise the full input/capability suspend/resume protocol from scripts:

| Name | First request (id / kind) | On completion/decline |
|---|---|---|
| `prompt` | Input id `prompt`, spec `prompt("value", "Enter a value")` (spec name `value`) | Output `value` (typed input converted to `OutputValueDto`); messages `prompt workflow started` + `prompt workflow completed`; decline → Failed code `USER_DECLINED`. |
| `form` | Input id `form`, spec `form("details", FormSpec)` with fields `name` (required text, min length 1), `quantity` (integer min 1, default 1), `priority` (optional text, options low/normal/high, default normal) | Outputs `name`, `quantity`, `priority` (defaults used for omitted optional fields); messages started/completed; decline → `USER_DECLINED`. |
| `message` | Input id `message`, spec `message_button("choice", "Proceed?", ok/cancel)` with question icon/default `ok` | Output `choice` text (`ok`/`cancel` from button id or 1-based integer index); messages started/completed; decline → `USER_DECLINED`. |
| `vfs` | Capability id `vfs`, VFS `Read /workspace/input.txt`, policy allowlist `["/workspace"]`, consent false | Outputs `vfs_ok: true`, plus `vfs_data` text + `vfs_bytes` integer for `data`, `vfs_exists` for `exists`, `vfs_listing` joined text for `listing`, `vfs_written` for `written`. Denied/failed/timeout → Failed `CAP_DENIED`/`CAP_FAILED`/`CAP_TIMEOUT`; decline → `CAP_DECLINED`. |
| `http` | Capability id `http`, HTTP GET `https://example.com/data` timeout 1000ms, allowlist `["example.com"]`, consent false, redirects allowed | Outputs `http_status` integer, `http_body` text (lossy UTF-8), optional `http_final_url`. |
| `environment` | Capability id `environment`, `EnvironmentLookup { name: "TEBURU_MODE" }`, allowlist `["TEBURU_MODE"]`, consent false | Outputs `env_present` bool, `env_value` text (`"<none>"` when missing). |
| `clipboard` | Capability id `clipboard`, `ClipboardOperation::ReadText`, allowlist `["clipboard"]`, consent false | Outputs `clipboard_text` text, `clipboard_bytes` integer. |
| `host_object` | Capability id `host_object`, `HostObject { class: "Scripting.Dictionary" }`, allowlist `["Scripting.Dictionary"]`, consent false | Outputs `host_handle` text, `host_properties` text `k=v` joined by `;` in sorted key order. |
| `external_data` | Capability id `external_data`, `ExternalData { source: "example" }`, allowlist `["example"]`, consent false | Outputs `external_payload` text (lossy UTF-8), `external_bytes` integer. |
| `custom` | Capability id `custom`, `Custom { name: "demo" }`, allowlist `["demo"]`, consent false | Output `custom_value` converted `InputValueDto -> OutputValueDto`. |

Each capability workflow emits a completion message (`"<name> capability workflow completed"`, title `capability`). A capability result kind that does not match the request fails the workflow (`"capability result kind does not match requested capability ..."`).

### 4.1 Prompt suspend → resume example

```sh
# 1) Suspends: state input_required, pending_inputs[0].id == "prompt", exit code 3
teburu run model.xlsx --manifest empty-manifest.json --inputs empty-inputs.json --workflow prompt

# 2) Resume with a response plan: state completed, workflow_outputs.value == "Ada", exit 0
cat > responses.json <<'EOF'
{"schema":"teburu.cli.responses.v1","schema_version":1,
 "inputs":{"prompt":{"kind":"text","value":"Ada"}}}
EOF
teburu run model.xlsx --manifest empty-manifest.json --inputs empty-inputs.json \
  --workflow prompt --responses responses.json
```

### 4.2 Form example

```json
{
  "schema": "teburu.cli.responses.v1",
  "schema_version": 1,
  "inputs": {
    "form": {
      "kind": "form",
      "fields": {
        "name": {"kind": "text", "value": "Ada"},
        "quantity": {"kind": "integer", "value": 3},
        "priority": {"kind": "text", "value": "high"}
      }
    }
  }
}
```

`--prefill` can pre-fill declared workflow inputs by spec name/id so headless runs do not pause, e.g. `{"inputs":{"value":{"kind":"text","value":"Prefilled"}}}` for `prompt`; capability prefills use request ids.

---

## 5. Limits and safety

- Workbook import uses default `teburu_core::Limits` (archive/entry/cell/formula/array limits); bundle decode uses `teburu_wire::BundleLimits` defaults; runtime JSON decode uses `RuntimeWireLimits::DEFAULT` (256 MiB JSON input/depth 128, strict Base64 limits).
- Runtime recalculation uses `Limits::default()` fuel/step/array budgets; manifest input counts/bytes, capability request/response sizes, workflow message limits (`256`), and workflow iteration limits (`256`) apply.
- CLI response/prefill automation loop is capped at 256 resume steps; exceeding it returns a runtime error (exit 2).
- Wild/untrusted workbooks are imported/round-tripped parse-only. The CLI never executes VBA macros. Unknown/unsupported formats, missing/corrupt blobs, graph-only bundles, invalid manifests/inputs/plans, and newer schema versions fail closed with typed JSON errors; no panics or partial outputs are intentionally produced.
- The CLI uses no network transport or ambient host capabilities; HTTP/VFS/env/clipboard/host-object capabilities are only supplied explicitly via `--responses`/`--prefill` plans.
