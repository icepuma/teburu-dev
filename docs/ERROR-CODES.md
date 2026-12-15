# Error and diagnostic code reference

Teburu separates **Excel error values** (data), **typed API/engine errors**, **structured diagnostics**, and **suspension states** (`InputRequired`/`CapabilityRequired`). Codes are stable strings; wire/validation reports carry code, severity, category, message, and locations. Source-of-truth constants live in each crate (`teburu_runtime::codes`, `teburu_calc::error`, `teburu_vba` error/`RuntimeError`, etc.).

## Runtime diagnostic codes (`teburu-runtime::codes`)

| Prefix/range | Meaning |
|---|---|
| `TB-BIND-001`..`TB-BIND-015` | Binding manifest issues: duplicate/invalid/reserved name, unresolved/ambiguous target, invalid shape, formula-protected input, output sanity, overlap, invalid default, unused input, invalid constraints, unsupported manifest version, malformed extended target, target role incompatibility, malformed target field. |
| `TB-REQ-001`..`TB-REQ-010` | Input request/issues: unknown request, invalid response, input required, declined, conflicting response, workflow failed, invalid request, stale response, cancelled, kind mismatch. |
| `TB-CAP-001`..`TB-CAP-003` | Capability required, invalid capability response, capability denied. |
| `TB-LIMIT-001` | Runtime limit/fuel/resource exceeded. |
| `TB-VAL-001`..`TB-VAL-008` | Static/graph validation: cycle, huge range, volatile/dynamic warning, capability function, external link, array/data-table limitation, duplicate name, spill conflict. |
| `TB-LINT-001`..`TB-LINT-005` | Reference-consistency lints: empty-cell reference, outside used range, inconsistent adjacent pattern, self-reference, hard-coded constant near formula run. |
| `TB-ERR-001`..`TB-ERR-005` | Post-calc error analysis: root cause, propagated, cycle, output error, output conversion. |

Compute/formula diagnostics use `TB-CALC-*` codes (`teburu_calc::error`): formula parse/opaque, data-table opaque, shared master missing/translation, unknown/external/unresolved, cycles, spills/obstructions/limits, dynamic/stabilization/iterative limits, capability unavailable, XML/regex limits (`TB-CALC-CAPABILITY-UNAVAILABLE`, `DIAG_SPILL_*`, `DIAG_DYNAMIC_PASS_LIMIT`, `DIAG_STABILIZATION_LIMIT`, `DIAG_ITERATIVE_MAX_ITERATIONS`, `DIAG_ITERATIVE_OSCILLATION`, regex resource codes). See `teburu_calc::error` and `docs/functions/PARITY-NOTES.md`.

## API/engine error surfaces

| Surface | Types | Notes |
|---|---|---|
| Core primitives/model | `CoreError`/`AddressError`/`ValueError`/date/limits errors in `teburu-core` | Invalid IDs/addresses/values, non-finite numbers, limits; workbook values cannot hold `NaN`/`Infinity`. |
| Formula front end | `LexError`/`ParseError`/`BindStatus::Opaque`/diagnostics in `teburu-formula`/`teburu-calc` | Spans/locations; malformed/empty/R1C1 formulas are explicit opaque/error, never silently misparsed. |
| Calculation | `EvalError`, `FunctionError`, `EngineError` in `teburu-calc` | Engine/resource/fuel/array/lambda/dynamic/spill/iterative errors; cell Excel errors stay `Value::Error`. |
| OOXML/OPC | `OoxmlError` in `teburu-ooxml` | Typed detection/read/XML/export/edit errors (`UnsupportedEdit`, `UnsupportedXmlEncoding`, `InvalidCellValue`, `DiffLimitExceeded`, signed/structural blockers, limit/IO/ZIP errors); failures transactional. |
| Bundle/wire | `BundleError`, `RuntimeWireError`, `VbaWireError` in `teburu-wire` | Fail-closed schema/version/unknown-field/Base64/blob/hash/count/path/limit/container errors; no partial state. |
| Runtime | `RuntimeError`, `ConversionError` in `teburu-runtime` + facade `FacadeError` | API errors: invalid manifest/name/state, conversion/shape/constraint/limits, invalid request responses; Excel errors are values. |
| VBA | `VbaError`, `ParseError`, `LexError`, `CompressionError`, `VfsError`, `NetworkError`, `FormDesignerError`, `SessionError`, `CoverageError`, catchable `RuntimeError::Vba{number}` | Full VBA runtime error numbers/sandbox/capability/limit codes are in [vba/diagnostics.md](vba/diagnostics.md). |
| WASM/TS | JS `Error` with `name="TeburuError"`, `code`, `message`, `details` | Mapped from facade/wire errors; Excel errors are data objects (`{kind:"error",value:"#..."}`); dev-only panic hook feature. |

## Excel error values

`#NULL!`, `#DIV/0!`, `#VALUE!`, `#REF!`, `#NAME?`, `#NUM!`, `#N/A`, `#SPILL!`, `#CALC!`, `#GETTING_DATA`, `#BLOCKED!`, `#CONNECT!`, `#FIELD!`, `#BUSY!`, `#UNKNOWN!`, `#PYTHON!` (see `teburu-core::ExcelError`); CVErr mappings use `2007/2015/2023/2029/2036/2042/2045`.

## CLI exit codes

| Code | Meaning |
|---:|---|
| 0 | Success (including workflow completed). |
| 1 | Validation/model/workflow-failed/explanation-not-found. |
| 2 | Usage, IO, schema, API, or bundle error. |
| 3 | Suspended (`InputRequired`/`CapabilityRequired`); inspect pending requests, provide responses via response plan. |

See [CLI.md](CLI.md) for response-plan schema and commands.

## Handling and reporting

- Never branch on message text; branch on `code`/typed variants/`kind`.
- Excel errors are expected model outcomes; use validation/error analysis/explanations for root-cause triage.
- Limits/sandbox/capability denials are stable and deterministic; hosts should configure limits/capabilities and surface `details` to users.
- Unknown/newer wire/schema versions and missing/corrupt blobs are fail-closed; do not retry with relaxed validation.
