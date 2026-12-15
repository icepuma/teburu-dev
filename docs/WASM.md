# Teburu browser TypeScript/WASM guide

- **Crate:** `crates/teburu-wasm` (`wasm-bindgen` facade, `cdylib` + `rlib`; no business logic)
- **npm package:** `packages/teburu-wasm` (`@teburu/wasm`, version aligned with workspace `0.1.0`, AGPL-3.0-or-later)
- **Related:** [ADR-0024](adr/0024-wasm-ts-facade-and-target-matrix.md), [runtime-v1 schema](schema/runtime-v1.md), [vba-v1 schema](schema/vba-v1.md), [bundle-v1 schema](schema/bundle-v1.md), [graph-v1 schema](schema/graph-v1.md), [VBA guide](VBA.md), [unverified parity register](UNVERIFIED-PARITY.md), [plan M11](plan/CHECKLIST.md)
- **Status:** first M11 slice implemented and tested with Node ESM, Node `worker_threads`, `wasm-bindgen-test` (Node), TypeScript 7 compile checks, Vite production bundling, and Playwright against system Chrome (synthetic + selected wild fixtures). Real-Excel/VBA parity remains unverified per `docs/UNVERIFIED-PARITY.md`.

---

## 1. Target matrix (M11-01 / M11-24)

| Target | 1.0 status | Notes |
|---|---|---|
| Native in-process Rust runtime (`teburu` facade) | **Primary** | Rust API only — **no C ABI / non-Rust native FFI bindings**. |
| Browser TypeScript/WASM (`wasm32-unknown-unknown` + `wasm-bindgen`) | **Primary** | `@teburu/wasm`, `target web` ESM glue + `.d.ts`, opaque handles, `Uint8Array` bytes, Workers recommended for long work. |
| Optional native / WASI CLI (`teburu-cli`) | Supported | Optional scripting/diagnostics surface; native binary today, WASI optional. |
| Reference HTTP webservice | Example-only | Not 1.0-gating; AGPL §13 source offer points at `https://github.com/icepuma/teburu-dev`. |
| `no_std` / MCU / bare metal | **Post-1.0 exploration** | Not supported in 1.0 (std is assumed by OOXML/ZIP/XML dependencies). |
| WIT / component model | **Post-1.0 exploration** | Out of scope for 1.0; no component ABI promised. |
| Native FFI / C ABI bindings | **Out of scope** | No C ABI planned for 1.0. |
| Threads / `SharedArrayBuffer` / COOP+COEP | **Not required** | Single-threaded facade; use a Worker for background execution; cancellation by limits or worker termination. |

### Build/tooling matrix

- Rust edition 2024, MSRV 1.89 (toolchain tested with 1.100.1; `cargo +1.89.0 check -p teburu-wasm --all-features` passes).
- `wasm-bindgen = 0.2.130`, `js-sys = 0.3.107`, `serde-wasm-bindgen = 0.6.5`, `wasm-bindgen-test = 0.3.80`, dev-only `console_error_panic_hook = 0.1.7`.
- `wasm-pack 0.15.x` pinned by `packages/teburu-wasm/scripts/build.mjs`; wasm-bindgen target **web** (ESM + JS glue + generated `.d.ts`), compatible with module Web Workers and Node ESM (`init`/`initSync`).
- **Speed profile (default):** workspace release profile (`opt-level = 3`, LTO fat, `codegen-units = 1`, `panic = abort`, `strip = true`) plus `wasm-opt -O3` when `wasm-opt` is available (`WASM_OPT` or PATH or wasm-pack cache; explicit Wasm feature flags are passed because wasm-pack 0.15's bundled binaryen 117 predates modern rustc defaults).
- **Size profile:** `TEBURU_WASM_SIZE=1 npm run build` runs `wasm-opt -Oz`; feature packs via `TEBURU_WASM_FEATURES` (`runtime`, `vba`, empty = core workbook facade only), e.g. `TEBURU_WASM_SIZE=1 TEBURU_WASM_FEATURES=runtime npm run build`. No business logic is feature-gated conditionally except module exports.
- Generated artifacts (`pkg/*`) are **never hand-edited** and are ignored by git (`pkg/`); run `npm run build`. `npm pack` includes only the allowlisted files in `package.json`.

---

## 2. Quickstart

### Build from the workspace

```sh
cd packages/teburu-wasm
npm run build            # wasm-pack build crates/teburu-wasm --target web --release -- --locked
npm run typecheck        # tsc --noEmit (hand-written API types + generated pkg/teburu_wasm.d.ts)
npm test                 # Node ESM smoke + worker protocol tests
npm run test:pack        # npm pack + unpack tarball + ESM smoke
npm run test:bundler     # Vite production build using @teburu/wasm
npm run test:e2e         # Playwright against system Chrome (skips if browser absent)
npm run bench:browser -- --check   # browser/Worker timing regression vs baseline (use --record-baseline to refresh)
```

### Import and use

```js
import init, { Workbook, WorkbookRuntime } from '@teburu/wasm';

await init(); // browser: fetches pkg/teburu_wasm_bg.wasm; Node: pass bytes or URL
// Node: import fs; await init({ module_or_path: fs.readFileSync('.../teburu_wasm_bg.wasm') });
// Sync: import { initSync } from '@teburu/wasm'; initSync({ module: wasmBytes });

const bytes = new Uint8Array(await (await fetch('model.xlsx')).arrayBuffer());
const workbook = new Workbook(bytes);
console.log(workbook.info());
workbook.recalculate();                 // deterministic fixed clock/RNG/locale by default
const value = workbook.getValue('Sheet1', 'A3'); // OutputValueDto; errors are data
const graph = workbook.graph();         // {nodes, edges, diagnostics, nodeCount, edgeCount}
```

`Workbook` constructors/methods (`import`/`new Workbook`/`fromBytes`) accept optional
`{ limits: Partial<Limits> }` (see `docs/schema/runtime-v1.md` and `teburu_core::Limits`
fields; camelCase names: `maxArchiveBytes`, `maxCells`, `maxEvalSteps`, ...). Invalid
options/limits throw a typed `TeburuError`.

### Package exports

- `@teburu/wasm` → `index.js` re-exporting generated ESM glue from `pkg/teburu_wasm.js`,
  typed by `index.d.ts`.
- `@teburu/wasm/worker` → module Web Worker protocol (`worker.js` + `worker.d.ts`).
- `@teburu/wasm/package.json`.
- `sideEffects: false`; `files` allowlist contains glue, `.d.ts`, `.wasm`, README, LICENSE.
- License AGPL-3.0-or-later. When offering the software over a network, provide a visible
  Corresponding Source link to `https://github.com/icepuma/teburu-dev` (or your fork) per AGPL §13.

---

## 3. JS/TS API design (M11-06)

The facade mirrors the native `teburu` Rust API with no business logic. Rust domain types
cross the boundary through versioned `teburu-wire` DTO JSON (`runtime-v1`, `bundle-v1`,
`graph-v1`); JSON objects are serialized as plain JS objects (`null` for absent options,
never `Map`), with `Uint8Array` for bytes. Custom summary objects use camelCase keys;
canonical DTO objects keep the documented snake_case field names from `docs/schema/runtime-v1.md`.

### 3.1 `Workbook`

| Method | Behavior |
|---|---|
| `new Workbook(bytes, options?)`, `Workbook.import(bytes, options?)`, `Workbook.fromBytes(bytes, options?)` | Import `.xlsx/.xlsm/.xltx/.xltm` with default or overridden limits. |
| `Workbook.fromBundleJson(json)`, `fromBundleZip(bytes)`, `fromBundleBytes(bytes, format?)`, `fromBundleNdjson(map)` | Restore lossless bundle (graph-only and missing/corrupt blobs fail closed). |
| `info()`, `capabilities()`, `fidelity()`, `warnings()`, `diagnostics()`, `isF0Eligible()`, `revision()`, `sheetNames()`, `snapshot()` | Inspection/lifecycle introspection (`info` includes format, sheets, capabilities, fidelity, revision). |
| `cell(sheet, cell)`, `getValue(sheet, cell)`, `getFormula(sheet, cell)`, `computedValue(sheet, cell)` | Typed value/formula getters; `getValue` uses last recalculation when present else cell/cached value. |
| `setValue(sheet, cell, value)`, `setFormula(sheet, cell, formula)`, `clearCell(sheet, cell)` | Committed lossless edits (advance revision; fail closed on blocked/complex cells). Values accept primitives, 2D arrays, or canonical typed envelopes (`{kind:"number",value:1}`, dates `{kind:"date",...}`, blobs base64, etc.). |
| `recalculate(options?)` | Evaluates with deterministic environment (`{environment:{year,month,day,hour,minute,second,seed,locale,capabilities}}`); returns `{evaluatedCells, spills, diagnostics}`. |
| `graph()`, `nodes()`, `edges()`, `nodeById(id)`, `cellNode(sheet, cell)`, `directPrecedents(id)`, `directDependents(id)`, `transitivePrecedents(id)`, `transitiveDependents(id)`, `impactSet(ids)`, `cycles()`, `topologicalOrder()` | Property graph queries/traversals; node/edge objects have `{id, kind, label/ordinal, properties}`. |
| `exportBundleJson()`, `exportBundleJsonBytes()`, `exportBundleZip()`, `exportBundleBytes(format?)`, `exportBundleNdjson()`, `exportGraphOnlyJson()` | Lossless bundle exports (`graphOnly` is read-only for emission). |
| `emitWorkbook()` / `emit()`, `emissionReport()` | Emits bytes: F0 exact original archive if unmodified, F1 lossless patch for committed edits; report is retained for `emissionReport()`. |
| `runtime(manifest, options?)` | Creates a `WorkbookRuntime` from a clone of the document. |
| `vbaProject()` | Returns a read-only `VbaProject` handle or `undefined` (no auto-run; parse-only). |
| generated `free()`, `[Symbol.dispose]()` | Explicit handle cleanup; `using workbook = ...` is supported. |

### 3.2 `WorkbookRuntime`

| Method | Behavior |
|---|---|
| `WorkbookRuntime.fromBytes(bytes, manifest, options?)` | Import workbook + binding manifest; manifest may be a JSON string or JS object (headers/binding defaults normalized: shape scalar, empty constraints, reject_formulas, description ""). |
| `fromBundleJson(json, manifest, options?)`, `fromBundleZip(bytes, manifest, options?)`, `fromBundleBytes(bytes, format, manifest, options?)` | Restore full bundle then validate manifest (graph-only/missing blobs fail closed). |
| `registerWorkflow(name, declaredInputs, stepFn)`, `workflows()` | Register a JS workflow step callback (sync; no eval/new Function). `stepFn({inputs, capabilities, declined})` returns `{kind:"suspend"|"completed"|"failed", inputs?, capabilities?, messages?, outputs?, code?, message?}`; messages/outputs may accompany any step. |
| `setInput(name, value)`, `setInputs(mapOrPairs)`, `setCellInput(sheet, cell, value)`, `setCellInputs([{sheet,cell,value}])`, `applyInputDefaults()`, `revertInput(name)`, `prefillInput(key, value)`, `prefillCapability(key, result)` | Typed inputs and atomic batches; manual mode requires `run()`/`recalculate()` before reads; auto mode recalcs per mutation. |
| `run()` / `recalculate()` | One deterministic recalculation; returns `{evaluated, changed, errorCells, state, generation, workingRevision, outputs, diagnostics}`. |
| `output(name)`, `readOutput(name)`, `readOutputs()`, `outputMetadata(name)`, `workflowOutputs()` | Fresh typed `OutputValueDto` reads; stale reads throw `teburu.runtime.output_stale`. Excel errors are values (`{kind:"error", value:"#DIV/0!"}`). |
| `pendingInputs()`, `pendingForms()`, `pendingCapabilities()`, `messages()`, `sessionDiagnostics()` | Suspension/message/diagnostic inspection; forms are pending input requests whose `spec.kind.kind === "form"`. |
| `runWorkflow(name)`, `provideInputs(responses)`, `provideInput(id, value)`, `provideCapabilityResults(results)`, `provideCapabilityResult(id, result)`, `declineInput(id)`, `declineCapability(id)`, `cancel()` | Suspend/resume protocol; `responses` accepts `[{id,value}]` or `{idOrSpecName: value}`; capability results accept `[{id,result}]` or `{id: result}`. Responses are validated atomically by the runtime. |
| `validate(options?)` | Returns `ValidationReportDto` (`mode:"full"|"static"`, `policy:"strict"|"lenient"`, `lints:"recommended"|"none"`). |
| `explainError(sheet, cell)`, `explainOutput(name)`, `errorAnalysis()` | Bounded root-cause/affected-output explanations and cached analysis, or `null`. |
| `inputToOutputDependencies()`, `outputsAffectedByInput(name)`, `errorToAffectedOutputs()`, `graph()` | Dependency/impact introspection. |
| `reset()`, `snapshot()`, `snapshotJson()`, `exportSession()`, `exportSessionJson()`, `summary()`, `summaryJson()`, `manifest()`, `manifestJson()`, `manifestDiagnostics()`, `dateSystem()`, `sessionState()` | What-if/reset, reproducible snapshots, session exports, manifest helpers. |
| generated `free()`, `[Symbol.dispose]()` | Explicit cleanup (also frees pending host state). |

#### Manifest and DTO types

`BindingManifestDto` follows `teburu.runtime.manifest.v1` (see `docs/schema/runtime-v1.md`):
bindings have `name`, `target` (`cell`/`range`/`defined_name`/`table_region`), `value_type`
(`number`/`integer`/`bool`/`text`/`date`/`any`/`matrix`), `shape`, `constraints`,
`default`, `overwrite`, `description`. Standalone helpers `parseManifest(manifest)` and
`encodeManifestJson(manifest)` are also exported.

Typed boundary values:

- **Input/Output DTOs:** `empty`, `number`, `integer`, `bool`, `text`, `date`
  (`{year,month,day}`), `date_time`, `error` (`#DIV/0!`, `#SPILL!`, ...), `matrix`
  (`{rows,cols,values}`), plus input-only `form` (`{fields}`) and `blob`
  (`{name,media_type,data_base64}`). Dates convert using the workbook's 1900/1904 date
  system at the domain boundary (`runtime.dateSystem()`).
- **Requests:** `InputRequestDto` carries `id`, `spec` (`InputSpecDto` with kind
  `typed_value`/`prompt`/`message_button`/`form`/`form_field`/`file_blob`), `origin`.
  `CapabilityRequestDto` carries `id`, `kind` (`vfs`/`http`/`environment_lookup`/
  `clipboard`/`host_object`/`external_data`/`custom`), `policy`, description/origin.
- **Responses/results:** follow `runtime-v1` exactly; `provideInputs`/`provideCapabilityResults`
  add JS convenience shorthands while preserving canonical wire validation.
- **Messages/forms:** `MessageEventDto` (`title`, `text`, `buttons`, `icon`, `severity`,
  `render_hint`) and `FormSpecDto` (`title`, `description`, `fields`, labels) are rendered
  only by the host; the library never renders UI.

### 3.3 VBA surface

`VbaProject` (read-only `vbaProject.bin` handle):

- `VbaProject.parse(bytes)`, `VbaProject.fromWorkbookBytes(bytes)`, `Workbook.vbaProject()`
- `summary()`, `metadata()`, `modules()`, `procedures()` (parameters, return type,
  `isMacro`/`isUdf`/`isEvent`), `macros()`, `udfs()`, `eventProcedures()`, `forms()`,
  `warnings()`, `isProtected()`, `isExecutable()`, `verifyPassword(password)`
- `createSession(options?)`, `runMacro(procedure, args?, options?)`,
  `runEvent(event, args?, options?)` (convenience one-call helpers; use a session for
  suspend/resume)

`VbaSession` (resumable explicit execution):

- `runMacro`/`invoke`/`start(procedure, args?)`, `triggerEvent(event, args?)`
- `resume(reply)`, `provideInput(requestId, value)`, `provideMessage(requestId, button)`,
  `provideCapability(requestId, result)`, `decline()`, `cancelPending()`, `timeout()`,
  `cancel()`, `reset()`
- `pending()`, `report()`, `events()`, `messages()`, `fileEffects()`, `networkEffects()`,
  `stepsUsed()`, `journalLen()`, `state()`, `setEventsEnabled(bool)`, `eventsEnabled()`
- Typed Variant conversion: JS primitives/arrays or `{type:"long"|"integer"|"double"|
  "string"|"bool"|"date"|"currency"|"decimal"|"byte"|"single"|"longlong"|"longptr"|
  "error"|"empty"|"null", value}` arguments; results are `{type, value}` (arrays/UDTs
  converted deterministically; objects/errors described explicitly).
- Reports include `{state, result, error:{code,message,vbaNumber,catchable}, steps,
  resumes, pending, events, messages, fileEffects, networkEffects, diagnosticCode}`.
  `triggerEvent` reports also include `eventReport` (`handlers`, `cancelled`,
  `skippedReason`).
- Events are explicit-only (`Workbook_Open` is never auto-run; `triggerEvent` accepts
  `"Workbook_Open"`, `"BeforeClose"`, `{type:"sheet_change", sheet, range}`,
  `"Application_<name>"`, or custom event names). `TriggerEvent` respects
  `Application.EnableEvents`; disable via `setEventsEnabled(false)` or VBA code.
- V3 object model/forms: explicit textual UserForm designer fixtures and
  `Form.Show` capability flows are surfaced as pending capability requests
  (`kind:"form"`) with structured `FormSpecDto`; binary VB6 designer streams are
  unsupported; V3 formatting/shapes/charts metadata fail closed where unrepresentable
  (see `docs/UNVERIFIED-PARITY.md`). OS-specific `Declare`/`Shell`/arbitrary
  `CreateObject`/registry/UI automation remain typed diagnostics.

`VbaSession` options (`VbaSessionOptions`):

```ts
{
  password?: string,                    // only for protected projects; no cracking
  limits?: { maxSteps?, maxCallDepth?, maxArrayCells?, maxStringBytes?, maxCollectionItems?, maxObjects? },
  host?: {
    nowSerial?, timerSeconds?, locale?, codePage?, rngSeed?, environment?: {name: string},
    inputs?: string[], messageResponses?: number[], acceptMessages?,
    deferInputs?, deferMessages?, deferForms?, deferHttp?, deferPickers?: boolean,
    vfs?: { defaultMount?: boolean, readOnly?: boolean, files?: {[path]: string} },
    clipboard?: { text?: string, bytesBase64?: string },
    pickers?: string[][], forms?: [{values, cancelled?}],
    http?: { allowedDomains?, requireConsent?, allowPrivateNetwork?, defaultResponse?, routes? },
    externalObjects?: {progId: {prop: string}}, externalData?: {source: string}
  },
  enableObjectModel?: boolean, enableDefaultFactories?: boolean,
  initEventsEnabled?: boolean, eventMaxDepth?: number, eventMaxHandlers?: number, maxResumes?: number,
  onInput?: (req) => string | null | undefined,        // sync JS callback
  onMessage?: (msg) => number | null | undefined,      // sync JS callback
  onCapability?: (req) => resultObject | null | undefined
}
```

Macro invocation is **explicit only**; `vbaProject.bin` is read-only and preserved
byte-for-byte. Unprotected visible projects execute directly; protected projects require
`password` and fail with `teburu.vba` (`details.variant = "protected_project"`) otherwise.

**Rust facade/wire additions:** the Rust workspace now provides versioned VBA wire
schemas/codecs in `teburu_wire::vba` (`teburu.vba.protocol.v1`,
`teburu.vba.session-snapshot.v1`, `teburu.vba.execution-report.v1`,
`teburu.vba.inventory.v1`; normative spec in [vba-v1.md](schema/vba-v1.md)) and
runtime integration helpers on `teburu::Runtime` (`attach_vba`, `run_macro`,
`trigger_vba_*`, `pending_forms`, `vba_report_json`, `vba_snapshot_json`,
`restore_vba_snapshot_json`; see [invoking-macros.md](vba/invoking-macros.md) §6).
These compile for wasm32 as Rust APIs and are not yet re-exported as new
`teburu-wasm` JS methods in this slice; the JS `VbaProject`/`VbaSession` surface
above remains the existing wasm API. `teburu-wasm` code/API was intentionally left
unchanged.

---

## 4. Host environment bridge (M11-10)

Host-dependent behavior is injected, never ambient:

- **Calculation environment:** `options.environment` for `Workbook.recalculate` and
  `WorkbookRuntime` constructors (`year/month/day/hour/minute/second`, `seed`,
  `locale`, `capabilities`). Defaults: fixed clock `2026-01-01 00:00:00`, deterministic
  SplitMix64 seed, invariant `en-US` locale. Locale tags control decimal/thousands/currency
  formatting/coercion (`fr/de/es` comma decimal, `en-GB`, `ja`).
- **Runtime sync host callbacks:** `options.hostProvider = { onInput(request), onCapability(request) }`.
  Called synchronously while a workflow resolves pending requests; return `null`/`undefined`
  to leave the request pending (suspend), or return an input value/response or canonical
  `CapabilityResultDto`. Callbacks that throw surface a `TeburuError` with
  `code = "teburu.host_callback_failed"` (the provider is isolated; no ambient host state
  is passed implicitly). Prefer returning small values and avoiding re-entrant runtime calls
  from inside a callback.
- **VBA sync callbacks:** `onInput`, `onMessage`, `onCapability` in session options; return
  `null`/`undefined` to fall back to deterministic sandbox queues/deferral. VFS mounts/files,
  HTTP transport allowlist/mock routes, environment maps, clipboard, file-picker selections,
  external objects/data, and form responses are configured explicitly in `host`.
- **Deterministic mock/default behavior:** deny by default for VBA capabilities; queued
  inputs/messages/forms/pickers; sandbox VFS root confinement/quotas; HTTP policy
  allowlist/SSRF/limits/mock routes; deterministic clock/RNG/locale. `MockEnvironment` is
  always deterministic; no `Math.random`, `Date.now`, system locale, network, filesystem,
  or env reads occur in Rust code.
- **No rendering:** prompts/forms/messages/macros only return DTO/events; the host draws UI.
- **Custom functions/host objects:** host allowlisted VBA factories (`Scripting.Dictionary`,
  VFS-backed `Scripting.FileSystemObject`, `ADODB.Stream`, `XMLHTTP`/`WinHttp`,
  `Teburu.Clipboard`) plus `host.externalObjects`/`host.externalData`; runtime custom
  capabilities (`CapabilityKind::Custom`) round-trip via `provideCapabilityResults`.
  Dynamic worksheet function registration is not exposed as a JS callback in this slice;
  use built-in functions + host capability values (documented follow-up).

---

## 5. Errors, panic policy, and limits (M11-11)

Every fallible export throws a real JS `Error` with:

```ts
interface TeburuError extends Error {
  name: 'TeburuError';
  code: string;                  // stable, machine-readable
  message: string;               // human-readable (from underlying typed error)
  details: Record<string, unknown>; // structured context/diagnostics
}
```

Stable code families (see `crates/teburu-wasm/src/error.rs`):

| Code | Source / details |
|---|---|
| `teburu.invalid_argument` | Invalid JS arguments, options, manifest objects (missing fields/non-finite values), empty formulas, bad addresses/dates. |
| `teburu.not_found` | Unknown sheet, missing VBA project part, requested resource absent. |
| `teburu.invalid_state` | Illegal state (graph unavailable, session not waiting, wrong bundle operation). |
| `teburu.serialization` | JSON/JS conversion failure. |
| `teburu.ooxml` | OOXML import/emit errors; `details.variant` e.g. `not_zip`, `ole_or_encrypted`, `archive_too_large`, `invalid_archive`, `xml`. |
| `teburu.bundle` | Bundle codec/integrity/read-only errors; `details.variant` e.g. `graph_only_read_only`, `missing_blob`, `unsupported_schema_version`, `hash_mismatch`. |
| `teburu.runtime_wire` | Manifest/protocol/session JSON schema decode errors (`details.variant`). |
| `teburu.runtime.*` | Typed runtime errors: `invalid_manifest` (with `details.diagnostics`), `unknown_input`, `input_conversion`, `output_stale`, `unknown_output`, `unknown_workflow`, `run_active`, `invalid_state`, `unknown_request`, `request_kind_mismatch`, `invalid_response`, `invalid_capability_response`, `invalid_workflow_request`, `message_limit_exceeded`, etc. |
| `teburu.limit_exceeded` | Deterministic limit/fuel/iteration budget exhaustion (`details.limit`, `actual`, `maximum`). |
| `teburu.document` / `teburu.workbook` | Core edit/model failures (`unsupported_edit`, `unknown_sheet`, `invalid_cell_address`, `revision_overflow`). |
| `teburu.evaluation` | Formula evaluation/fuel failure (`details.causeCode`). |
| `teburu.vba` | Project parse/password/execution failure; `details.variant` e.g. `protected_project`, `not_cfb`, `invalid_cfb`. |
| `teburu.vba_parse` / `teburu.vba_runtime` | VBA compile/runtime failures (`details.causeCode`, `vbaNumber`). |
| `teburu.vba_forms` | Unsupported/malformed form designer stream (`details.code`). |
| `teburu.host_callback_failed` | JS host/VBA callback threw. |

Excel error values (`#DIV/0!`, `#REF!`, `#NAME?`, `#SPILL!`, ...) are **data** in
`OutputValueDto` and diagnostics, never thrown. Limits (archive/entry/uncompressed size,
cells, formula depth/AST, array cells, eval/VBA steps, inputs/input bytes, network
requests/bytes, VFS bytes, export bytes) fail deterministically with typed errors or
diagnostics rather than Wasm traps. `Workbook`/`VbaSession` constructors accept limit
overrides; `options.limits` are validated at construction.

**No `unwrap`/`expect` on untrusted input** in `crates/teburu-wasm/src`; clippy
`-D warnings`, `#![forbid(unsafe_code)]`, and workspace lints apply. The crate has a
**dev-only** `panic-hook` feature (not default) enabling `initPanicHook()` to route
Rust panics to `console.error`; production calls must avoid panics and rely on typed
errors (an unexpected panic would still trap the Wasm instance, so hosts should treat
worker death as fatal and recreate it). Generated `.d.ts` is checked by TypeScript
compilation (`npm run typecheck`), and the hand-written `index.d.ts` is compile-tested
against consumer code in `packages/teburu-wasm/tests/types.ts`.

---

## 6. Memory, lifecycle, and handle ownership (M11-12)

- Every exported class (`Workbook`, `WorkbookRuntime`, `VbaProject`, `VbaSession`) has
  generated `free()` and `[Symbol.dispose]()`; modern JS supports
  `using handle = ...`. Explicitly call `free()` in `finally`/cleanup, or `disposeAll` in
  the worker (`disposeWorkbook`/`disposeRuntime`/`vbaDispose`).
- **Ownership:** handles own their Rust state (document + caches, runtime + pending
  requests/host provider, VBA project/session + callbacks). Freeing drops overlays,
  pending requests, and cached evaluations; double-free is guarded by wasm-bindgen
  (throws); accessing a freed handle traps as a use-after-free error — don't retain
  handles across worker disposal.
- **Pending cleanup:** `runtime.reset()` clears inputs/overlays/results/pending
  requests/messages/workflow state; `cancel()` cancels an active workflow; freeing a
  runtime drops pending requests and provider callbacks. VBA `cancel()`/`reset()` clear
  pending interaction state; lowering limits/fuel yields typed failures.
- **Byte copies:** inputs (`bytes: &[u8]`) are copied once into wasm memory by
  wasm-bindgen; outputs (`Vec<u8>`) are copied out into a fresh `Uint8Array`/`ArrayBuffer`
  for transfer to the host/main thread. The worker protocol transfers output buffers
  (`ArrayBuffer` transfer list), avoiding a structured-clone copy between worker and main
  thread, and accepts transferred input buffers. Within Rust, bundle/JSON/ZIP paths
  allocate encoded bytes plus base64 for JSON; avoid holding multiple full bundle
  strings/arrays simultaneously in memory-constrained browsers.
- **Peak memory:** linear memory grows to the peak working set of document + graph +
  evaluation caches + serialized bundle/emit copy. It is not returned to the OS (Wasm
  memory can stay high after a large workbook is freed until the worker is terminated).
  For large/interactive workbooks, run in a Worker and terminate/recreate it when done;
  prefer ZIP/NDJSON bundles over JSON strings when size matters.
- **Leak checks:** Node smoke tests loop create/free for `Workbook`, `WorkbookRuntime`,
  `VbaProject`, and `VbaSession`; Playwright e2e also loops in-browser create/recalc/free;
  wasm-bindgen boundary tests exercise handle drop paths. True Wasm heap accounting is a
  follow-up (`xtask wasm size`/memory budget gate).

---

## 7. Web Worker protocol and guide (M11-13)

`@teburu/wasm/worker` is an ESM module worker with a simple `{id, op, ...}` request /
`{id, ok: true, result}` or `{id, ok: false, error:{name, code, message, details}}`
response protocol. `id` is reserved for correlation; payload fields use `requestId`
(decline/provide), `nodeId` (graph lookups/traversals). Use `...payload, id, op` order to
avoid overwriting the correlation id.

```js
const worker = new Worker(new URL('@teburu/wasm/worker', import.meta.url), { type: 'module' });
worker.postMessage({ id: 1, op: 'init', wasmBytes: wasmBuffer }, [wasmBuffer]); // or omit wasmBytes to fetch
worker.postMessage({ id: 2, op: 'load', bytes: xlsxBuffer }, [xlsxBuffer]);
worker.postMessage({ id: 3, op: 'recalculate' });
worker.postMessage({ id: 4, op: 'emitWorkbook' });
worker.postMessage({ id: 5, op: 'runtimeCreate', bytes: xlsxBuffer, manifest });
worker.postMessage({ id: 6, op: 'runtimeSetInputs', inputs: { quantity: 5 } });
worker.postMessage({ id: 7, op: 'runtimeRun' });
worker.postMessage({ id: 8, op: 'runtimeRunWorkflow', name: 'prompt' });
worker.postMessage({ id: 9, op: 'runtimeProvideInputs', responses: { ask: 'Ada' } });
worker.postMessage({ id: 10, op: 'exportBundle', format: 'json' });
```

Supported operations (grouped):

- **Lifecycle:** `init`, `disposeAll`, `disposeWorkbook`, `disposeRuntime`, `vbaDispose`.
- **Workbook:** `load`, `info`, `capabilities`, `fidelity`, `warnings`, `snapshot`,
  `sheetNames`, `cell`, `getValue`, `getFormula`, `setValue`, `setFormula`, `clearCell`,
  `recalculate`, `graph`, `nodes`, `edges`, `nodeById({nodeId})`, `cellNode`,
  `directPrecedents({nodeId})`, `directDependents({nodeId})`, `transitivePrecedents({nodeId})`,
  `transitiveDependents({nodeId})`, `impactSet`, `cycles`, `topologicalOrder`,
  `emitWorkbook`, `emissionReport`, `exportBundle({format})`, `importBundle({format,data|entries})`.
- **Runtime:** `runtimeCreate`, `runtimeFromBundle`, `runtimeState`, `runtimeSnapshot`,
  `runtimeSummary`, `runtimeManifest`, `runtimeSetInput(s)`, `runtimeSetCellInput(s)`,
  `runtimeRun`, `runtimeRecalculate`, `runtimeOutputs`, `runtimeOutput`, `runtimeValidate`,
  `runtimeExplainError`, `runtimeExplainOutput`, `runtimePending`, `runtimeMessages`,
  `runtimeForms`, `runtimeRunWorkflow`, `runtimeProvideInputs`,
  `runtimeProvideCapabilities`, `runtimeDeclineInput`, `runtimeDeclineCapability`,
  `runtimeCancel`, `runtimeReset`, `runtimeExportSession`, `runtimeGraph`.
  `runtimeCreate`/`runtimeFromBundle` register deterministic demo workflows by default
  (`prompt`, `form`, `message`, `capability`) unless `registerBuiltinWorkflows: false`;
  production code can register richer workflow logic on the main thread or inside the
  worker bundle.
- **VBA:** `vbaLoad`, `vbaLoadFromWorkbook`, `workbookVbaProject`, `vbaSummary`,
  `vbaProcedures`, `vbaMacros`, `vbaUdfs`, `vbaForms`, `vbaEventProcedures`, `vbaWarnings`,
  `vbaCreateSession`, `vbaRunMacro`, `vbaInvoke`, `vbaTriggerEvent`, `vbaResume`,
  `vbaProvideInput({requestId,value})`, `vbaProvideMessage({requestId,button})`,
  `vbaProvideCapability({requestId,result})`, `vbaDecline`, `vbaCancelPending`,
  `vbaCancel`, `vbaReport`, `vbaPending`, `vbaMessages`, `vbaFileEffects`,
  `vbaNetworkEffects`.

**Transferables:** input byte buffers are passed in the transfer list and transferred
outputs (`emitWorkbook`, bundle bytes, etc.) are transferred back; nested `Uint8Array`s in
NDJSON maps are collected automatically. **Cancellation:** pass limits (e.g.
`limits: { maxEvalSteps }` / `limits: { maxSteps }`) for deterministic typed failures, or
call `worker.terminate()` to abort long work; the host treats termination as fatal and
recreates the worker. **No SharedArrayBuffer / COOP / COEP** is required (no SharedArrayBuffer
used anywhere). See `examples/wasm-worker/` for a complete host-rendered demo and
`packages/teburu-wasm/scripts/worker-smoke.test.mjs` for the tested protocol/node
`worker_threads` path.

---

## 8. Build pipeline, npm packaging, and AGPL notes (M11-14/15)

- **Pinned tools:** `wasm-pack 0.15.0` (script enforces 0.15.x unless
  `TEBURU_ALLOW_UNPINNED_TOOL=1`), wasm-bindgen 0.2.130 crates, TypeScript 7.0.2,
  Vite 8.4.3, Playwright 1.66.0 (dev-only for browser e2e; system Chrome used locally).
- **Reproducible build:** `packages/teburu-wasm/scripts/build.mjs` runs
  `wasm-pack build crates/teburu-wasm --target web --release --out-dir ... -- --locked`,
  removes nested wasm-pack package metadata, runs `wasm-opt -O3` (or `-Oz` with
  `TEBURU_WASM_SIZE=1`) with explicit feature flags when available, verifies required
  generated files, and copies root `LICENSE` into the package. No generated file is
  hand-edited; `pkg/` is gitignored and generated by the script/prepack.
- **npm package:** `packages/teburu-wasm/package.json` (`@teburu/wasm`, version 0.1.0,
  AGPL-3.0-or-later, repository/homepage/bugs to `https://github.com/icepuma/teburu-dev`),
  exports `"."` and `"./worker"`, `types` → `index.d.ts`, `sideEffects: false`, explicit
  `files` allowlist. `npm pack` produces a ~3 MB tarball containing `index.js`,
  `index.d.ts`, `worker.js`, `worker.d.ts`, `README.md`, `LICENSE`, and the four generated
  `pkg/` files; `npm run test:pack` verifies the allowlist, unpacks the tarball into a
  temp consumer, and smokes ESM import/import/recalc/bundle. Bundler smoke (`Vite 8.4.3`)
  builds `tests/vite-smoke` and emits the wasm asset; Playwright verifies the bundled page.
- **AGPL compliance:** package `license` and `LICENSE` are AGPL-3.0-or-later; npm metadata
  points at the canonical repository; package README contains the AGPL §13 source-offer
  guidance. `cargo-deny` remains the Rust license/security gate; npm `devDependencies`
  are TypeScript/Vite/Playwright only (MIT/Apache-2.0; not shipped in runtime artifact).
  SBOM/provenance release workflow (M11-23) is not part of this slice.
- **Measured sizes (local, release, `wasm-opt -O3`/`-Oz`, gzip level 9, brotli quality 11):**

  | Feature pack | Profile | Raw wasm | gzip | brotli |
  |---|---|---:|---:|---:|
  | full (`runtime`+`vba`, default) | speed `-O3` | 7,942,581 B | 2,917,674 B | 1,915,323 B |
  | core (no default features; workbook only) | speed `-O3` | 4,469,643 B | 1,620,579 B | 1,035,685 B |
  | `runtime` only | speed `-O3` | 5,646,167 B | 2,009,808 B | 1,272,956 B |
  | `vba` only | speed `-O3` | 6,771,339 B | 2,533,543 B | 1,678,547 B |
  | full | size `-Oz` | 7,816,584 B | 2,916,852 B | 1,917,204 B |
  | core | size `-Oz` | 4,392,087 B | 1,620,600 B | 1,039,441 B |

  These are measurements, not yet enforced budgets; `xtask wasm size` and CI size gates
  remain M11-18 follow-ups. Build script prints raw bytes. Use `TEBURU_WASM_FEATURES` /
  `TEBURU_WASM_SIZE=1` for trimmed/size packs. `wasm-bindgen` prints a warning that
  workspace `strip = true` hides the `target_features` custom section; explicit wasm-opt
  feature flags make `-O3`/`-Oz` work regardless.

---

## 9. Native/WASM parity and goldens (M11-03 / M11-21)

- `crates/teburu-wasm/tests/parity_golden.rs` computes native golden vectors from the
  checked-in synthetic fixtures (`quote.xlsx`, `quote-manifest.json`, `macro-vba.bin`,
  `form-vba.bin`) and compares them to `crates/teburu-wasm/tests/fixtures/golden.json`
  (regenerate deliberately with `TEBURU_UPDATE_GOLDEN=1`). The native test runs under
  `cargo nextest --workspace --all-features --profile ci`.
- `packages/teburu-wasm/scripts/smoke.test.mjs` (Node ESM) compares WASM results against
  the same golden file: graph counts/traversals, canonical bundle JSON hash, F0/F1 emit
  bytes/hash, recalculated values, runtime outputs/validation codes/error explanations,
  prompt/capability/form workflow suspend→resume transcripts, VBA project summary,
  procedure list, macros (`Add`, `UseEnv`, `WriteFile`, `DoHttp`, `Ask`, `AskForm`),
  file/network effects, and protected-project password flow.
- **Tolerance policy:** deterministic golden vectors (graph structure/IDs, diagnostics
  codes, canonical bundle bytes/hashes, emitted workbook bytes/hashes, typed values,
  VBA results) are compared **exact** (exact canonical JSON/hash/byte equality). Floating
  point values are exact (`f64` equality) on these vectors; approximate Excel math
  semantics and ambiguous corners remain tracked in `docs/UNVERIFIED-PARITY.md` and are
  not claimed as Excel-validated. Known allowed differences: none observed on the golden
  set. `Workbook.recalculate`/runtime use deterministic fixed clock/RNG/locale by default;
  injected environments must be identical on both targets to compare outputs.
- **Additional coverage:** `wasm-bindgen-test` boundary tests
  (`crates/teburu-wasm/tests/boundary_wasm.rs`) run with `wasm-pack test --node`; Node
  worker protocol tests run with `node --test`; Playwright e2e runs in real Chrome
  against synthetic fixtures and selected `fixtures/wild/demo-set-1/` workloads
  (`calc_arithmetic.xlsx`, `minimal.xlsx`, `openpyxl-formulas.xlsx` — parse/graph/recalc/F0
  only; never treated as semantic oracle).

---

## 10. Browser e2e status (M11-16) and test coverage

Implemented in this slice:

- `packages/teburu-wasm/scripts/browser-e2e.mjs`: Playwright + system Chrome test covering
  main-thread WASM API (synthetic fixtures vs goldens, edit/recalc/emit/re-import, bundle
  export/import in memory, runtime input/output/validate/workflow suspend/resume, VBA
  project/macros/input/VFS effects, typed error objects, create/free loop), selected wild
  fixtures, the Worker demo UI (load/recalc/runtime/prompt/form/macro flows), and the Vite
  production bundle page. It **skips** with a diagnostic if no Playwright browser is
  available on the machine (e.g. CI without Chrome).
- **Run locally:** `npm run build && npm run test:bundler && npm run test:e2e` (skipped
  browser if unavailable). Last local run: 1/1 passed against macOS system Chrome.
- **Not yet covered (follow-ups):** exhaustive wild-corpus e2e matrix, full V1–V3 VBA
  forms/events/object-model UI flows in browser, Firefox/WebKit cross-browser, CI browser
  installation, memory/leak instrumentation in-browser, Playwright tests in CI. See
  M11-16 checklist status in the delivery report.

---

## 11. Known limitations and follow-ups

- **No native FFI**, no `no_std`/MCU, no WIT (ADR-0024; post-1.0 exploration only).
- **Runtime recalculation is deterministic full-workbook per call** (inherits runtime
  slice limitation); incremental dirty-subgraph optimization is a runtime/calc follow-up.
- **Byte copies at the wasm boundary** remain (wasm-bindgen copies in/out); zero-copy
  WASM memory views/SharedArrayBuffer are deliberately out of scope.
- **Worker facade holds one active handle per class** (`workbook`, `runtime`,
  `vbaProject`, `vbaSession`); multi-document worker apps should create one worker per
  active workbook or call the main-thread JS facade with multiple handles.
- **Worker built-in workflows** (`prompt`, `form`, `message`, `capability`) are demo
  helpers; arbitrary workflow logic requires registering callbacks in the worker bundle
  or driving built-in flows / main-thread callbacks.
- **Host callbacks are synchronous** (required by wasm single-threaded/browser callback
  constraints); async host I/O must return `null`/suspend and answer via
  `provideInputs`/`provideCapabilityResults`/VBA `provideCapability`/`resume`.
- **Custom worksheet UDF registration** and **host-object callbacks beyond VBA
  capabilities** are not exposed as JS hooks yet; runtime custom capabilities and VBA
  allowlisted factories/external objects are.
- **VBA parity/limitations:** real Excel/VBA parity is unverified (see
  `docs/UNVERIFIED-PARITY.md`); binary VB6 designer streams unsupported; V3 metadata
  persistence fail-closed on core/document hosts; `GetObject` denied; R1C1 unsupported;
  `Declare`/Win32/arbitrary COM/shell/registry/UI automation denied.
- **Protected projects** require host-supplied password verification; no cracking.
- **Hand-written `index.d.ts`** narrows generated `any` boundaries; keep it in sync with
  Wasm signatures (compile tests catch interface drift only in tested paths). Generated
  `pkg/teburu_wasm.d.ts` is also compile-checked.
- **`wasm-pack` strip warning** comes from workspace `strip = true`; wasm-opt is invoked
  explicitly with feature flags instead. Install/ensure `wasm-opt` (or set `WASM_OPT`) for
  size/speed optimization; build succeeds without it with a warning.
- **Playwright** uses system Chrome locally; CI wiring for browsers is a follow-up.
- **npm release provenance** (M11-23) and full SBOM are follow-ups; packed artifact smoke
  and AGPL metadata/notice are in place.

---

## 12. Versioning and migration

- npm package version is kept aligned with workspace crates (`0.1.0` currently);
  `VERSION()`/`schemaInfo()` expose build and schema identifiers.
- Wire documents use versioned schema identifiers (`teburu.runtime.manifest.v1`,
  `teburu.runtime.protocol.v1`, `teburu.bundle.v1`, `teburu.graph.v1`). Generated JS glue
  changes are additive within a package minor; breaking JS API changes require a semver
  major/minor policy documented at release time. `runtime-v1` additive changes require a
  new schema version (see `docs/schema/runtime-v1.md`); older bundle/runtime versions fail
  closed with typed `UnsupportedSchemaVersion` errors. There is no silent downgrade.
