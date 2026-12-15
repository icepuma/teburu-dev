# Teburu — Architecture & Delivery Plan

> **Status:** Draft v0.5 · 2026-12-14  
> **Companion docs:** [CHECKLIST.md](./CHECKLIST.md) — exhaustive phased execution checklist · [PRIOR-ART.md](./PRIOR-ART.md) — comparable libraries and lessons · [WILD-CORPUS.md](./WILD-CORPUS.md) — wild-corpus candidates. First fetched dataset: `fixtures/wild/demo-set-1/` (93 pinned files from 9 projects).  
> **Confirmed in review:** the name is **teburu**; repository URL is **https://github.com/icepuma/teburu-dev** (from `git remote`); license is **AGPL-3.0-or-later**; a webservice is only an **optional example** for now (AGPL source availability via the git repository URL); targets are an **in-process native Rust runtime embedded in apps** (no native FFI bindings) and a **browser TypeScript/WASM package**; **OOXML only** for now; **all VBA runtime layers (V1–V3)** are 1.0 scope; **everything that fits the WASM execution model is supported** — OS-specific VBA (Win32/DLL `Declare`, arbitrary COM/ActiveX, shell/process/registry, UI automation) is unsupported, while **files/network/environment/clipboard/UI interactions are emulated or sandboxed through explicit host capabilities** (virtual filesystem, host-mediated network transport, input/capability requests); **every input — cell inputs, macro arguments, prompts, form fields, host-dependent values — is exposed as an input and can be filled via API**; **all inputs/outputs and formula/model error detection** are runtime features; **DB access/storage adapters are out of scope** — the graph/workbook bundle only needs a lossless, portable export/import format; **performance is a first-class, release-gating requirement (“wicked fast”)**; **teburu is a complete from-scratch rewrite** — prior-art engines/runtimes are reference material, benchmark baselines, and fixture sources only, never dependencies or copied code; validation uses **our own validators first**, synthetic fixtures, and a curated **wild corpus** (no Excel oracle for now). Decisions marked *proposed* become final when accepted in milestone **M0** and recorded as ADRs in `docs/adr/`.

---

## 1. What we are building

A Rust library and runtime that lets an application load an Excel workbook, bind its cells/workflow inputs and outputs, evaluate its formulas and VBA macros across all runtime layers with Excel-compatible semantics, query and losslessly export/import the workbook graph, and emit the workbook back without losing information. It runs natively inside an application process (Rust API) or in a browser through a TypeScript/WASM facade, and is designed to be extremely fast on interactive and large-workbook workloads.

### Product promise

Given Excel workbook bytes, a caller can:

1. **Import losslessly** — parse OOXML into a lossless package plus a typed, sparse semantic model, retaining every part and XML construct we do not model.
2. **Graph it** — expose a deterministic property graph of workbook structure and formula dependencies (static, dynamic, spilled, external, named, tabular), with precedent/dependent traversal and impact analysis.
3. **Bind it to an app** — declare cells/ranges/names/tables/workflow inputs as typed inputs and outputs, push input batches, handle prompt/form/capability input requests via API, recalculate incrementally, read typed outputs, reset/what-if, and inspect structured diagnostics for broken formulas, bad references, bindings, cycles, spills, and error values.
4. **Export/import losslessly** — export a versioned, self-contained `WorkbookBundle` (graph tables + package parts/blobs + manifest) as canonical JSON/NDJSON (or equivalent container) and import it back with lossless graph/workbook round-trips. **No database access or storage adapters are in scope**; the host decides where exported bytes/JSON live.
5. **Calculate it** — parse, bind, schedule, and evaluate Excel formulas in pure Rust, covering every worksheet function in the agreed baseline, with Excel-compatible coercions, errors, arrays, dynamic arrays, lambdas, dates, precision, and locale rules.
6. **Run VBA macros across all runtime layers** — parse `vbaProject.bin` read-only, run a resumable, deterministic, resource-limited interpreter over the full documented VBA language/runtime-library inventory and the V1–V3 Excel object-model coverage inventory (objects, events, formatting, shapes/charts, sorting/filtering, UserForms/controls), expose every input through the API, and let apps invoke macros/UDFs explicitly. Macros are never auto-run on import.
7. **Emit it back** — apply only intended cell/formula/calculation changes to the stored package, preserving untouched parts byte-for-byte and untouched XML tokens, retaining macros, charts, pivots, extensions, and unknown future features, and keeping output structurally valid and fail-closed.
8. **Embed it anywhere** — link the native Rust runtime into an app or use the browser TypeScript/WASM API with the same runtime concepts, bindings, diagnostics, and error codes. An optional reference webservice wrapper can expose the same runtime over HTTP for hosted use.
9. **Be wicked fast** — incremental recalculation, compact indexed storage, compiled formula/VBA plans, streaming OOXML, minimal-copy WASM boundaries, and continuous benchmark gates from M0 through release.

### Honest scope for “any Excel file”, “all functions”, and “runs VBA”

“Any Excel file”, “all functions”, and “runs VBA” are only credible when the boundaries are explicit.

#### Fidelity contract

| Level | Name | Guarantee | How it is verified now |
|---|---|---|---|
| **F0** | Pass-through | Emitting a document with no mutations or interactive inputs returns the original archive bytes exactly, including encrypted or digitally signed files. | Automated byte-equality tests on synthetic and curated wild-corpus fixtures. |
| **F1** | Lossless package edit | Untouched parts keep identical payload bytes. Patched XML preserves all unrelated tokens, attributes, namespaces, comments, and extension lists. Unknown parts/features are retained, content types and relationships remain valid, and macro/template status is preserved. Fail closed if lossless editing cannot be proven. | Own automated token/byte diffs, OPC/content-type/relationship/XML validators, and re-import equivalence on synthetic + curated wild corpus. **Opening in real Excel without repair is an acceptance criterion that remains deferred** until an Excel environment is available. |
| **F2** | Calculation fidelity | Values, errors, arrays, spills, and optional cached-result writes follow the documented semantics without corrupting the workbook. | Spec- and documentation-derived synthetic fixtures, property tests, and independent numerical references. Exact Excel parity in ambiguous corners remains a tracked risk until real Excel cross-checks exist. |
| **F3** | Structural editing | Row/column insertion/deletion, sheet moves, table/name restructuring with reference rewriting. | Post-1.0 track, not promised by 1.0. |

F1 guarantees **payload and token preservation**, not identical ZIP central-directory bytes: re-packaging may change archive-level bytes while preserving entry payloads, order, and metadata where the ZIP layer allows. F0 is the byte-identical guarantee.

Any edit to a digitally signed workbook invalidates its signature. Encrypted/IRM workbooks are pass-through only when unmodified; editing is refused with a typed error. VBA projects are preserved byte-for-byte and are never rewritten.

#### Format support matrix

| Family | Extensions | Import / graph / calc / runtime | Lossless emit | Notes |
|---|---|---|---|---|
| OOXML SpreadsheetML (transitional + strict) | `.xlsx`, `.xlsm`, `.xltx`, `.xltm` | Yes | F1 + F2 | The confirmed 1.0 format. Strict namespaces and macro/template content types supported. |
| OOXML binary | `.xlsb` | Rejected with typed error in 1.0 | No | Post-1.0 track. |
| Legacy BIFF8 | `.xls` | Rejected with typed error | No | Not an OOXML package; post-1.0 track. |
| ODF / CSV / TSV | `.ods`, `.csv`, `.tsv` | Out of scope | No | Optional CSV import/export later; no fidelity claim. |
| Encrypted / IRM / signed | OLE-wrapped or OOXML with signatures | Detect and report; no editing; F0 only | F0 only | Never silently strip protection or signatures. |

#### What “all Excel functions” means

- **Baseline:** a checked-in snapshot of Microsoft’s official Excel worksheet-function reference, taken in M0 and refreshed deliberately. It includes legacy compatibility names, newer `_xlfn`/`_xlws` functions, and aliases.
- **Pure functions:** every deterministic worksheet function is implemented in pure Rust and matched against spec/documentation-derived synthetic fixtures.
- **Host-dependent functions:** volatile/environmental/external functions (`NOW`, `TODAY`, `RAND*`, `CELL`/`INFO` environment parts, `WEBSERVICE`, `RTD`, `STOCKHISTORY`, cube functions, external-workbook references, linked data) run through explicit capability interfaces. When the host does not supply the capability, they return the Excel-compatible error/diagnostic — never a fabricated value.
- **Volatile functions** receive time, randomness, and locale from injected host hooks; tests use deterministic fakes.
- **Not Excel built-ins:** VBA is executed by the separate sandboxed engine below, not counted as worksheet functions. Excel 4.0 XLM macros, Office Scripts, Python in Excel, COM/add-in functions, and host UDFs remain outside the built-in count; host apps may register custom functions through a separate API.
- **Moving target:** the coverage dashboard and CI gate make missing functions visible. A function is only “supported” when implementation, metadata, docs, edge-case tests, and fixtures exist.

### Workbook-to-app runtime (confirmed requirement)

The primary integration is not just import/export; the workbook acts as a headless calculation model inside an app:

```text
Workbook bytes + binding manifest (inputs/outputs)
        │
        ▼
WorkbookRuntime session
  ├─ bind inputs  : cells/ranges/names/tables/columns with expected type & shape
  ├─ bind outputs : cells/ranges/names/spill targets with expected type & shape
  ├─ validate()   : static model/binding/formula diagnostics before or without calculating
  ├─ set_inputs() : typed, atomic batches; edits overlay the document baseline
  ├─ recalculate(): incremental dirty propagation, bounded by limits
  ├─ read_outputs(): typed and shape-checked values; Excel errors are explicit results
  ├─ errors()     : error cells, root causes, propagation paths, affected outputs
  └─ reset()      : discard inputs/overlays and return to the base workbook
```

Illustrative API shapes (names are finalized in M9):

```rust
let mut runtime = teburu::Runtime::from_xlsx(&workbook_bytes, bindings)?;
runtime.set_inputs([("quantity", 42.into()), ("price", 9.5.into())])?;
let recalc = runtime.recalculate()?;            // one incremental pass
let total = runtime.output("total")?;           // typed + shape-checked
let report = runtime.validate()?;               // static + runtime diagnostics
```

```ts
const runtime = await WorkbookRuntime.fromBytes(workbookBytes, manifest);
runtime.setInputs({ quantity: 42, price: 9.5 });
runtime.recalculate();
const { total } = runtime.readOutputs();
const report = runtime.validate();
```

Key properties:

- **Bindings are an app-owned, versioned manifest**, separate from the workbook package: input/output name, kind, target (sheet + address, range, defined name, table region, workflow/procedure parameter, prompt/form field, host-provided value), scalar/array shape, value type (`number`, `integer`, `boolean`, `text`, `date`, `any`, matrix, blob/file handle, structured form data), constraints/defaults, and overwrite policies. `vbaProject.bin` and workbook parts are never used to store app configuration.
- **Every input is an API input (confirmed).** Nothing in the runtime or VBA engine blocks on a hidden modal prompt. `InputBox`, `MsgBox` responses, UserForm controls, file-picker/capability requests, macro procedure arguments, and cell/range inputs are all represented as typed `InputSpec`/`InputRequest` values with names, schemas, defaults, and constraints. The host either pre-fills declared inputs in the manifest/API or supplies them when execution returns an `InputRequired` state; execution resumes through the API. UI text/messages are exposed as message events/outputs for the host to render, never rendered by the library itself.
- **Excel errors are data, not API exceptions.** `#DIV/0!`, `#REF!`, `#NAME?`, `#VALUE!`, `#SPILL!`, etc. are returned as error-typed outputs/diagnostics with provenance; bad manifests, impossible conversions, missing blobs, or exhausted limits are API errors.
- **Error detection has two layers:**
  - *Static validation* catches parse/opaque formulas, unresolved names/functions, `#REF!` or missing-sheet references, bad structured/table references, unsupported constructs, unresolved external links, cycles vs iterative settings, input cells that contain formulas, output bindings that point to missing/blank/wrong-shaped cells, and configurable reference-consistency lints (e.g. reference to empty cells, references outside the used range, inconsistent formulas in adjacent cells, suspicious hard-coded constants).
  - *Runtime analysis* reports error-valued cells, distinguishes root causes from propagated errors, traces precedents/dependents to affected outputs, and surfaces spill collisions, cycles, unavailable capabilities, and limit/fuel events.
- **What-if sessions are deterministic:** the same base workbook + inputs + environment gives the same outputs and diagnostics. Incremental recalculation is tested for equality with full recalculation. Inputs are overlays; F0 emission still returns the original bytes unless edits are explicitly committed.

### VBA execution contract (confirmed: all runtime layers in 1.0)

Executing VBA in browser/WASM and in-process Rust is done by a **sandboxed interpreter plus Excel object-model bridge**. **All three Teburu VBA layers — V1, V2, and V3 — are required for 1.0**, not deferred to 1.x. Everything that fits the WASM execution model is supported. OS-specific integrations (Win32/DLL calls, arbitrary COM/ActiveX, shell/process/registry, UI automation) cannot be supported; **files, network, environment, clipboard, and UI interactions are emulated or sandboxed through explicit host capabilities** rather than ambient access.

| Layer | Scope | 1.0 |
|---|---|---|
| **V1 — Pure VBA** | Read-only MS-OVBA/`vbaProject.bin` parsing; standard, class, document, and form modules; `Sub`/`Function`/`Property` (including parameterized properties), all documented VBA value types/arrays/UDTs/collections, `ByRef`/`ByVal`/`Optional`/`ParamArray`, `WithEvents`/`Implements`, error handling, full documented VBA runtime-library inventory (host-dependent calls exposed as input/capability requests or sandbox-blocked), host-callable macros, UDFs, fuel/limits. | **Required** |
| **V2 — Excel object bridge & events** | `Application`, `Workbook(s)`, `Worksheet(s)`, `Range`/`Cells`/`Areas`, `Names`, `ListObjects`/columns/rows, `WorksheetFunction`, `Application.Run`, `Evaluate`, reads/writes through runtime/document APIs, and workbook/sheet/application events with `EnableEvents`, ordering, and re-entrancy guards. | **Required** |
| **V3 — Full automation surface** | Broader workbook object model: tables/validation/conditional formatting, cell formatting, sorting/filtering, protection, shapes/charts/drawings (read/write where representable), windows/panes, comments, UserForms/controls and dialogs via API-driven inputs, host-registered external object capabilities, and complete runtime library coverage. | **Required** |

**“All VBA runtime stuff” is tracked like the Excel function catalog.** M10 maintains two inventories from Microsoft documentation — VBA language/runtime-library functions and Excel object-model members relevant to workbook automation — and every entry is accounted for as **supported**, **exposed as an input/capability request**, or **sandbox-blocked by ADR**. A coverage dashboard and CI gate prevent silent gaps or no-op members. Semantics are derived from documentation plus synthetic fixtures; real Excel VBA cross-validation remains deferred.

#### Inputs and UI model for VBA (confirmed)

There is no hidden blocking UI in the runtime. All interaction is modeled as typed inputs and outputs:

- `InputBox` and other prompt functions become `InputRequest`s (prompt, title, value type, default, validation) that the host fills via API; execution suspends in an `InputRequired` state and resumes after values are supplied.
- `MsgBox` emits a message **output/event** (text, buttons, icon, title) and its return value is an `InputRequest`/declared input for the button choice. The library never draws UI.
- UserForms and dialogs are exposed as structured form input specifications (fields, control types, defaults, validation, events) that the host renders; submitted field values enter through the same input API. Form/control events are dispatched like other events.
- Macro procedure arguments and any values needed for deterministic execution can be pre-declared in the binding manifest and pre-filled via the API, so headless runs do not pause at prompts. A missing required input returns a typed `InputRequired` diagnostic/state, never a hang.

#### Sandboxed files, network, environment, and UI capabilities (confirmed)

Host-dependent VBA calls fit the WASM model when they go through explicit, bounded capabilities; none grant ambient host access.

- **Virtual filesystem (VFS):** `Open`/`Close`/`Input`/`Print`/`Write`/`Dir`/`FileLen`/`FileDateTime`/`FileCopy`/`Kill`/`MkDir`/`Chdir`, `Scripting.FileSystemObject`, and file pickers operate on host-provided sandbox mounts (in-memory, workspace-scoped, or host-backed roots). Paths are normalized and confined to configured roots (no traversal/device paths); quotas, read-only mounts, size limits, and operation logs apply. Macro writes become explicit file effects the host can commit or discard; no ambient OS filesystem access exists. Hosts may implement pickers through the input API.
- **Network transport:** HTTP(S) requests (`XMLHTTP`/`ServerXMLHTTP`/`WinHttp.WinHttpRequest`, `WEBSERVICE`/web queries) go through a host-injected transport capability. The host enforces domain allowlists/consent, TLS/proxy policy, redirects, timeouts, request/response size limits, and rate limits; no raw sockets/DNS/process spawning occur in the engine. Async/blocked transports are modeled as suspendable capability requests (like `InputRequired`): execution pauses, the host resolves/fetches, and resumes with the response; deterministic mock transports drive tests and offline runs.
- **Environment/clipboard/host objects:** `Environ` reads a host-supplied environment map; clipboard access is a host capability (bounded blob/text); `CreateObject`/`GetObject` only resolve host-registered, sandbox-safe factories (for example `Scripting.Dictionary`, VFS-backed `FileSystemObject`, blob-backed `ADODB.Stream`, capability-backed HTTP object) — never arbitrary COM. Host-provided external object capabilities (V3) follow the same allowlist/limits model.
- **UI:** forms/prompts/messages remain API inputs/outputs as above; the engine never opens OS dialogs.

**Always blocked or unsupported** (typed diagnostics, no silent no-ops):

- OS-specific Win32/DLL `Declare` calls, arbitrary COM/`CreateObject`/`GetObject` activation, ActiveX controls, `Shell`/process creation, registry access, and UI automation. These cannot exist in the WASM execution model.
- Editing `vbaProject.bin`, adding/removing VBA modules, or persisting macro source changes. The OLE/CFB project binary is read-only and preserved byte-for-byte.
- Structural workbook operations (adding/deleting sheets, rows, or columns) until F3 exists; object-model members needing them return a defined unsupported-member diagnostic.
- Automatic macro execution on import or open is forbidden; the host invokes procedures or enables specific events explicitly.
- Excel 4.0 XLM macros/Office add-ins/Python in Excel are not executed.

**Protected VBA projects:** execution is supported only when the host supplies the project password and protection verification succeeds; otherwise execution is rejected with a typed diagnostic while the project bytes remain preserved untouched. No password cracking or brute force is performed.

A macro that cannot be executed safely fails with a precise diagnostic; side effects already applied follow documented session/checkpoint rules.

### Verification: own validators, synthetic fixtures, and a wild corpus

Real Excel is not used as an oracle for now, so the plan must not pretend Excel-validated behavior exists.

- **Own validators first (confirmed):** lossless checks use token/byte diffs, OPC/relationship/content-type/schema-order validators, re-import equivalence, invariant checks, and round-trip fuzzing. No external office engine or OOXML library is used as a semantic oracle or required validator.
- **Primary references:** ECMA-376/ISO 29500 (OOXML + OPC), Microsoft function documentation, VBA language/MS-OVBA/MS-CFB documentation, and Excel object-model documentation. Ambiguities are logged as explicit “unverified Excel parity” risks rather than guessed silently.
- **Synthetic fixtures:** all expected-value fixtures, adversarial archives, runtime models, and synthetic `.xlsm`/VBA projects are generated by checked-in builders with a provenance manifest.
- **Expected values:** derived independently from specs/docs, hand-authored tables, property tests, and offline high-precision references for numerical functions — never by blindly recording our own implementation’s output.
- **Wild corpus (confirmed second source):** public Excel workbooks found on the internet are curated into a separate robustness/fidelity corpus with provenance (URL, date, license/terms check, SHA-256), PII review, malware/archive-bomb screening, and size policy. Wild workbooks are **not** a semantic oracle and are never auto-executed (including macros); they exercise parser robustness, feature coverage, performance, lossless F1 round-trips, and fail-closed behavior. Files whose license does not permit redistribution are kept as hash-pinned external fixtures fetched on demand or locally only. **First fetched dataset:** `fixtures/wild/demo-set-1/` holds 93 pinned files (2.07 MB) from Formualizer, IronCalc, OpenCalc, Elixcee, WolfXL, umya-spreadsheet, calamine, Apache POI, and excelize, with manifest hashes/commits/licenses/features and license texts; reproducible fetch script `fixtures/wild/fetch_demo_set_1.py`.
- **Deferred Excel acceptance pack:** synthetic/wild fixtures, checklists, and optional Office.js/COM harness scripts are kept ready so real Excel (and real VBA) acceptance can be run when an environment becomes available. Until then, “opens in Excel without repair” and exact Excel parity are tracked as unverified acceptance criteria.

---

## 2. Architecture

### 2.1 Data flow

```text
 Excel OOXML bytes (.xlsx/.xlsm/.xltx/.xltm)
        │
        ▼
 ┌────────────────────┐   raw parts + original archive    ┌──────────────────────────┐
 │   teburu-ooxml     │──────────────────────────────────►│ WorkbookDocument         │
 │ OPC + lossless XML │◄──── surgical patches ────────────│ package + sparse model   │
 └────────────────────┘                                   │ + edits + revision       │
                                                          └────────────┬─────────────┘
             ┌───────────────────────────────┬─────────────────────────┼──────────────────────┐
             ▼                               ▼                         ▼                      ▼
   ┌──────────────────┐         ┌────────────────────┐     ┌────────────────────┐  ┌─────────────────┐
   │  teburu-graph    │         │ teburu-formula     │     │ teburu-runtime     │  │  teburu-wire    │
   │ property graph,  │         │ parse → bind → IR  │     │ bindings, session, │  │ bundle schema,  │
   │ traversals       │         └─────────┬──────────┘     │ inputs, validation │  │ JSON/NDJSON     │
   └────────┬─────────┘                   ▼                └───────┬─────┬──────┘  └────────┬────────┘
            │                   ┌────────────────────┐             │     ▲                │
            │                   │ teburu-calc        │◄────────────┘     │                ▼
            │                   │ deps, schedule,    │  inputs/outputs    │     export/import bytes
            │                   │ eval, spills, λ    │  recalc/results    │     (host stores them;
            │                   │ + teburu-functions │                    │      no DB access)
            │                   └─────────┬──────────┘                    │
            │                             │ values, dynamic edges       │
            │                             ▼                             │
            └──────────────────► WorkbookBundle ◄──────────────────────┘
                                  (portable graph + raw package parts)
                                             ▲
                                             │
                              ┌──────────────┴────────────────┐
                              │ teburu-vba                    │
                              │ MS-OVBA reader, resumable     │
                              │ interpreter, Excel object     │
                              │ bridge, forms, events, sandbox│
                              └──────────────┬────────────────┘
                                             │
                  native Rust app ◄── teburu facade ──► teburu-wasm ◄── TypeScript/browser app
                                                              │
                                                optional reference webservice (AGPL source link via git URL)
```

`WorkbookDocument` owns package bytes, the sparse semantic model, edits, and revision. `teburu-runtime` sits above the document/calc/graph and exposes sessions, bindings, validation, and error analysis to apps. `teburu-vba` executes explicitly invoked macros against that runtime. `WorkbookBundle` is the lossless export/import unit: graph tables + raw package parts/blobs + manifest, encoded by `teburu-wire` as bytes the host can store however it wants. Emitting consults the document/bundle, patches only cells that differ from the package baseline, and copies everything else raw.

### 2.2 Crates and dependency rules

Names are proposed; the boundaries are deliberate and should only change by ADR.

| Crate | Responsibility | Constraints |
|---|---|---|
| `teburu-core` | IDs, cell/range addresses, values, Excel errors, dates, limits, diagnostics, sparse workbook model, package model, graph types, environment/capability traits. | Target-agnostic; no ambient I/O, clock, RNG, or locale. `std` allowed; `wasm32-unknown-unknown` compatible. |
| `teburu-formula` | Formula lexer, parser, AST, canonical printer, structured-reference parser, shared-formula translation. | No workbook I/O; target-agnostic. |
| `teburu-graph` | Graph projection, deterministic IDs/interning, adjacency indexes, precedent/dependent traversal, SCC/topo order, impact/subgraph queries. | Target-agnostic. |
| `teburu-calc` | Binder/resolved IR, dependency hypergraph, scheduler, evaluator, coercions, criteria, spills, lambdas, iterative calc, function ABI/registry, fuel/limits. | Does **not** depend on `teburu-functions`; target-agnostic. |
| `teburu-functions` | Built-in worksheet functions in feature-gated family modules, shared math/statistics/number-format helpers. | Depends on calc's function API only; deterministic math backend. |
| `teburu-runtime` | `WorkbookRuntime` session, input/output binding manifest and validation, generalized input/output/request protocol (cells, macro/workflow inputs, prompts/forms, host capabilities), typed boundary values/dates, static model lints, post-calc error analysis and attribution, what-if/reset, output freshness, runtime diagnostics. | Depends on core, graph, calc; no OOXML/host I/O; shared by native and WASM. |
| `teburu-vba` | Read-only CFB/MS-OVBA project parsing, VBA lexer/parser/IR/interpreter, complete runtime-library inventory, Excel object-model bridge (V2/V3 families), UserForm/form input specs, event dispatch, resumable input requests, macro sandbox/policy, invocation API. | Depends on core/runtime/calc/graph (not OOXML); never writes `vbaProject.bin`; target-agnostic. |
| `teburu-ooxml` | OPC/ZIP reader/writer, lossless XML, workbook/sheet/table import, surgical patching, raw `vbaProject.bin` extraction without modification, emission. | Hosted target with ZIP/XML dependencies; `std` + `wasm32-unknown-unknown` compatible. |
| `teburu-wire` | Wire DTOs, canonical JSON/NDJSON, self-contained single-file/streaming bundle export/import, binding-manifest and input-request schemas, versions, migrations. | No DB drivers or storage adapters. |
| `teburu` | Facade re-exporting the stable API behind additive feature flags (`ooxml`, `runtime`, `vba`, `calc`, `functions-*`, `wire-*`). | Primary native Rust entry point. |
| `teburu-wasm` | Thin `wasm-bindgen` facade, opaque JS handles, Worker-friendly API, typed errors, runtime bindings and VBA invocation surface. | `cdylib`; zero business logic. |
| `teburu-cli` | Native + optional WASI CLI: inspect, validate, bindings eval, graph export, recalc, macro run, emit, bundle round-trip. | `std`; fixtures, debugging, benchmarks. |
| `teburu-testkit` | Synthetic fixture builders (OOXML, VBA projects), wild-corpus manifest/validators, golden assertion helpers, fake clock/RNG/locale/Host services, bundle round-trip and benchmark harnesses. | Dev-only. |
| `xtask` | `ci`, fixture/wild verification, function/VBA dashboards, schema drift, runtime/VBA conformance and stress checks, WASM size reports, benchmark/performance gates, dependency-direction checks. | Workspace tooling. |

Rules:

- Dependencies point **inward** toward `teburu-core`; no cycles. `teburu-calc` never imports `teburu-functions`; the facade composes the registry. `teburu-vba` never touches OOXML directly; it consumes read-only project bytes and calls runtime/document APIs.
- Logic crates avoid ambient I/O, time, randomness, and locale, and must compile for native and `wasm32-unknown-unknown`. **`no_std`/MCU support is not a 1.0 requirement** (confirmed target = embedded in an app process or browser via WAsm).
- All logic crates forbid `unsafe`, except any narrow exception a proc-macro/WASM glue strictly requires (crate-scoped and documented).
- Wire types are separate from domain types. Internal Rust layouts are not the export schema, binding-manifest schema, or input-request schema. No database drivers, storage adapters, or persistence clients exist in the workspace.
- `teburu-wasm` contains no business logic; runtime/binding/VBA behavior is implemented once in Rust and mirrored through generated TypeScript types.
- **Project license is AGPL-3.0-or-later.** Dependencies must be AGPL-compatible; `cargo-deny` enforces the allowlist and CI checks license metadata in Cargo and npm packages plus source-availability compliance notes.

### 2.3 Domain model, graph, and bundle

#### `WorkbookDocument`

- **Package:** ordered OPC parts, raw payloads, ZIP entry metadata, content types, relationships, original archive bytes (for F0), read-only raw `vbaProject.bin` when present, and dirty tracking.
- **Sparse semantic model:** workbook metadata and calculation settings; sheets and visibility; non-empty/styled/referenced cells; formula cells with raw text, parsed AST, formula kind (normal/shared/array/data-table/dynamic), and cached value; defined names with scopes; tables and columns; external-link references.
- **Edits and revision:** intended cell edits and optional calculation-result overlays, tracked against the imported baseline. Runtime inputs are overlaid edits in a session; committed document edits advance the revision and can be emitted. If an edit cannot be applied losslessly, the transaction is rejected and the document is unchanged.
- **Unmodeled content:** everything else is retained in the package and reported through a capabilities/fidelity report; never silently dropped.

#### Property graph

Indicative schema (normative versioned schema lands in M2):

| Node kind | Meaning |
|---|---|
| `Workbook` | Root; source format, date system, calc settings, revision. |
| `Sheet` | Worksheet/chart/macro/dialog sheet with visibility and stable ID. |
| `Cell` | A cell with a value and/or formula; formula kind, cached/computed value with provenance, target of edits. |
| `Range` | Interned reference region (sheet(s) + bounds, whole row/column, spill/structured/3D/external form). Keeps `SUM(A1:A1000000)` compact. |
| `DefinedName` | Workbook- or sheet-scoped name, including hidden/built-in names. |
| `Table`, `TableColumn` | Structured-reference targets and table metadata. |
| `ExternalWorkbook` | External workbook/link target (never followed implicitly). |

Edges include `contains` (structural), `references` (formula cell → range/name/table/external; occurrence ordinal, reference kind, static/dynamic marker, resolution status), `defines`, table/column links, and spill/external relationships. Dynamic references (`INDIRECT`, `OFFSET`) are unresolved after binding and gain resolved edges after evaluation. Range expansion is on demand; blank cells in a million-row range never become million nodes.

Cell and edge IDs are deterministic (derived from stable semantic identity, not hash-map iteration order), serialized as strings, and remain stable across edits/revisions of the same bundle. Re-importing identical bytes produces identical IDs; user-supplied workbook IDs are supported.

#### `WorkbookBundle` — the lossless export/import unit

```text
manifest          schema_version, workbook_id, revision, source format + hash,
                  capabilities, fidelity flags, counts, content hashes
package_entries   part name, content type/relationships view, entry order,
                  offsets, compression metadata, blob hash, original-archive flag
nodes             id, kind, label, typed properties (canonical JSON values)
edges             src, dst, kind, ordinal, typed properties
blobs             sha256, media type, size, bytes (raw OPC parts + original archive)
```

- **Portable types only:** UTF-8 text, booleans, finite IEEE-754 numbers, null, arrays, and string-keyed maps. Excel errors, empty values, dates-as-values, and non-finite cases use explicit tagged encodings; JSON never contains `NaN`/`Infinity`. No DB-specific types.
- **Canonical encodings:** v1 offers (a) a **self-contained single-file canonical JSON** export (blobs embedded as base64/content-addressed entries) for easy storage/transport, and (b) a streaming **NDJSON tables + blob files** container (directory or single-file archive) for large workbooks. An optional compact binary/CBOR encoding, if added, must decode to the identical logical model; JSON/NDJSON is normative.
- **Lossless back-and-forth contract:** importing a workbook → exporting the bundle → importing it → exporting again yields canonical-identical graph/bundle data (modulo explicit revisions) and emitting from the imported bundle reproduces F0 bytes or the committed edited state under F1/F2. Graph/edge/node property values, formulas, cached values, provenance, IDs, revisions, and all raw package parts/blobs round-trip exactly; malformed, newer-schema, or truncated exports fail closed.
- **Source of truth on restore:** the graph is authoritative for modeled cells/formulas/edits/computed overlays; raw package parts are authoritative for unmodeled content. A graph-only projection export (nodes/edges only) can round-trip the graph but is read-only for workbook emission; the full bundle with blobs is required for lossless workbook↔bundle↔workbook round-trips.
- **Revisioning:** `revision` is bumped on every committed change and is preserved in exports. Optimistic concurrency/persistence is the host’s concern; the library only exports/imports self-contained values.
- **Runtime bindings are not stored in the workbook package.** They are a separate versioned manifest owned by the app; this keeps the workbook lossless and prevents app config from colliding with Excel features.
- **No DB access in scope (confirmed):** no SQLite/Postgres/IndexedDB clients, SQL DDL, ORM, storage traits, or database adapters are designed, shipped, or tested. The export API returns JSON/NDJSON/container bytes (or writes to a caller-provided writer); import consumes them. Where the host stores or serves those bytes is outside the library.

### 2.4 Calculation model

1. **Parse** formula text (invariant English names, commas, period decimal as stored in OOXML, including `_xlfn`/`_xlws`/`_xlpm` prefixes, structured references, 3D/external refs, `@`, `#`, unions/intersections, array constants) into a span-carrying AST. Raw text is retained for round-trip.
2. **Bind** names, sheets, tables, scopes, LET/LAMBDA locals, and reference contexts against the workbook into a resolved IR. Unknown functions/names remain diagnosable and evaluate to Excel errors, never panics. Host/VBA UDFs resolve through explicit registration.
3. **Extract dependencies** as compact hyperedges (formula cell → range/name/table/external); dynamic/volatile dependencies are marked separately.
4. **Schedule** deterministically: cycles via SCC, iterative calculation when workbook settings allow, demand-driven evaluation with lazy arguments, error isolation per formula.
5. **Evaluate** through a shared semantics kernel: value/reference model, coercions, Excel type ordering, error precedence, criteria/wildcards, array lifting/broadcasting, spill layout, closures, date systems, precision/rounding, injected locale/clock/RNG/host services. Functions declare argument and array evaluation strategy in metadata.
6. **Resolve dynamic behavior** iteratively: `INDIRECT`/`OFFSET` references and array spills update dependency/spill indexes; fixed-point passes are bounded. Volatile cells and affected dependents re-evaluate per recalc policy.
7. **Commit results** as a new revision: computed cell values, spill children, dynamic edges, and diagnostics, with provenance distinguishing authored values from computed overlays.

Excel semantics are the target. Where docs/specs are ambiguous (unary minus vs exponentiation, 15-significant-digit behavior, blank-vs-empty-string, wildcard criteria, the `1900` leap-year bug, array broadcasting mismatches, locale-dependent coercion, Unicode length/case behavior, iterative order), behavior is specified in an ADR from documentation and synthetic fixtures, and any remaining uncertainty is listed in the “unverified Excel parity” register.

### 2.5 Application runtime and diagnostics

`teburu-runtime` turns calculation into an app-facing workbook service:

- **Session:** created from a `WorkbookDocument` or restored bundle plus a binding manifest, options, limits, and injected environment/services. Holds the working revision, dirty set, cached outputs, and optional macro policy. No global state; multiple sessions can coexist. Sessions are single-owner (native) and single-threaded (browser); hosting apps provide their own synchronization.
- **Bindings:** workspace-style names mapped to targets, with types/shapes, validation, and diagnostics. Bindings are validated before use; a target can be a single cell, range, defined name, or table region. Array inputs and spilled/array outputs are supported. Input writes reject formula cells unless explicitly allowed; output reads include freshness and provenance metadata.
- **Input/capability request protocol:** inputs are named and typed across cells/ranges, workflow/procedure parameters, prompts, forms, and host capabilities. The host can pre-fill inputs in the manifest/API; when execution needs an unspecified value, external response, host object, or suspended capability (file/network/UI), the runtime returns a typed `InputRequired` state with pending `InputRequest`/`CapabilityRequest`s (id, kind, schema, default, constraints), the host supplies answers via `provide_input`/`provide_inputs` (or host transport/VFS handles), and execution resumes. Requests and messages are serializable/diagnosable; timeouts/limits remain deterministic.
- **Outputs and messages:** outputs include cell/range results, macro return values, message/notification events, and validation reports. Excel errors, conversion failures, and missing-input states stay distinct.
- **Value boundary:** explicit conversions between host values and Excel scalars/arrays/dates. Dates are converted using the workbook's 1900/1904 date system through an explicit typed date value; Excel errors remain distinguishable from conversion/API errors.
- **Calibration of errors:** static validation works without recalculation; full validation runs static checks plus recalculation and post-calc analysis. Diagnostics carry stable codes, severity (`error`/`warning`/`info`), message, location (sheet, cell/range, formula span), related cells/bindings, and category. Optional lint rules flag suspicious references/patterns with confidence and can be disabled.
- **Error explanation:** post-calc analysis identifies error cells, root-cause vs propagated errors, cycle members, spill obstruction, unavailable capability, or limit resolution, and maps them to impacted outputs through the graph. Traces are bounded and serializable.
- **Interactive performance:** setting N inputs triggers at most one recalculation in batch mode; incremental recalculation must equal a full recalculation; reset returns to the base document without leaking overlays. Input overlays never mutate the lossless package unless explicitly committed.

### 2.6 VBA runtime and object bridge

- **Project parsing:** read-only CFB/OLE container parsing of `vbaProject.bin`, MS-OVBA `dir`/`PROJECT` streams, references, module streams, source decompression, module metadata, and UserForm/designer streams. Protected projects are supported for execution when the host supplies the project password and verification succeeds; otherwise execution is rejected and bytes remain untouched (no cracking).
- **Language engine:** VBA lexer/parser/IR + resumable interpreter covering the full documented VBA language and runtime-library inventory, with fuel/step metering, recursion/depth/string/array/memory limits, deterministic error handling (`On Error …`, `Err`, `CVErr`), and injected clock/RNG/capability services. No JIT or native code. Function/procedure and object-model coverage inventories (generated from documentation) plus a dashboard and CI gate account for every entry as supported, input/capability request, or OS-blocked; no silent no-ops.
- **Sandboxed compatibility capabilities:** everything that fits the WASM execution model is supported. A host-provided virtual filesystem (VFS) backs VBA file statements/`FileSystemObject`, a host-mediated HTTP(S) transport capability backs `XMLHTTP`/`WinHttp`/`WEBSERVICE` (allowlists, consent, quotas, async suspend/resume), host maps back `Environ`, host capabilities back clipboard/UI/file pickers, and `CreateObject` resolves only host-registered sandbox-safe factories. No ambient filesystem/network/clipboard/OS access exists; writes/requests are explicit effects with limits, logging hooks, and deterministic mocks.
- **Excel object bridge (V2 + V3):** COM-like typed object handles mapped to `teburu-runtime`/document APIs, staged in coverage waves: application/workbook/worksheet/range/names/tables/functions and events first, then formatting, validation, conditional formatting, sorting/filtering, protection, shapes/charts/drawings, windows/panes, comments, and host-registered external objects. Reads/writes go through the same edit, validation, calculation, and graph layers as host inputs; macros cannot bypass lossless guardrails.
- **Inputs, forms, and messages:** `InputBox`, `MsgBox` responses, UserForm fields/events, file pickers, and capability/network requests are `InputRequest`/`CapabilityRequest`s fillable via API; message text is an output event; forms are structured input specifications rendered by the host. The resumable execution state preserves locals, call stack, event context, and fuel across input/capability requests.
- **Invocation and events:** `run_macro`/`invoke` APIs accept and return typed Variant-like arguments; procedure inspection lists callable macros/UDFs. Workbook, sheet, application, class-module (`WithEvents`), and form events are dispatched only when enabled by the host; ordering, `EnableEvents`, re-entrancy, and limits are explicit.
- **Persistence boundary:** VBA source and the OLE project are never rewritten. Macro-driven cell/range/name/table/formatting/shape changes follow document mutation and emission rules; structural changes require F3. Macro file writes/network effects are host-visible capability effects; side effects persist according to documented Excel-like behavior and optional host checkpoints.

### 2.7 Embedding targets

- **Native in-process runtime:** the `teburu` facade is linked into a Rust application. Long-lived `Runtime` sessions support batch inputs, input requests/forms/prompts via API, recalculation, outputs, validation, graph queries, lossless bundle export/import, all VBA layers, and emission. A CLI exposes the same functionality for scripting/diagnostics. **Rust is the only native embedding API confirmed for 1.0; no C ABI/non-Rust FFI bindings.**
- **Browser via TypeScript/WASM:** `wasm32-unknown-unknown` + `wasm-bindgen`. Bytes cross the boundary as `Uint8Array`; workbooks, runtimes, input requests, forms, and graph views are opaque handles with explicit lifecycle (`free`/`using`). Public calls never panic or unwind across the boundary; errors are typed JS errors with stable codes. No threads, `SharedArrayBuffer`, or cross-origin-isolation requirement. Long work runs in a Web Worker. TS API mirrors runtime bindings, `InputRequired`/`provideInputs`/resume, validation, output/message reads, graph queries, lossless bundle export/import, and macro invocation; host bridges supply time/RNG/locale/capability values with documented synchronous constraints. The library never renders UI.
- **Optional reference webservice example / CLI:** a thin **example-only** HTTP wrapper (REST/JSON input-eval/export/import endpoints) shows how to expose the native runtime for hosted use; it is not a 1.0-gating product. It contains no calculation logic; when deployed as a network service, its AGPL §13 source offer points to the git repository URL recorded from the deployment metadata. A CLI exposes the same functionality locally.
- **Not in 1.0:** bare-metal/MCU `no_std` support, C ABI/other-language native bindings, WIT components, and database/storage integrations. No native FFI is planned unless the scope is explicitly changed later.

### 2.8 Determinism

- Same input bytes + same environment (clock, RNG seed, locale, host services, macro policy) + same library version ⇒ same values, graph, diagnostics, macro results, and canonical bundle bytes on native and WASM.
- No iteration over randomized hash maps in outputs; deterministic interning, topological tie-breaking, event ordering, and VBA procedure dispatch; no ambient clock/RNG/locale/filesystem/network in core, runtime, or VBA logic.
- No fast-math. Basic IEEE-754 operations are exact; transcendental/statistical math and VBA rounding use target-independent implementations so native and WASM agree. Parity with Excel/VBA is tolerance-checked where documented behavior is approximate; ambiguous areas are logged as unverified.

### 2.9 Performance by construction (“wicked fast” is a requirement)

Performance is a first-class, release-gating feature — not a later optimization pass. Exact numeric budgets are calibrated in M0 spikes, then enforced continuously.

- **Latency-first design:** typical interactive flows (set a batch of inputs → incremental recalc → read outputs) must avoid full-workbook work and stay in the low-millisecond range for small/medium models; dirty propagation touches only affected formula nodes, spills, names, and dependents. Reset/what-if reuses base snapshots.
- **Compact indexed representation:** sparse cells in arenas/compact structs, interned symbols/ranges, dependency hyperedges with interval/range indexes, precompiled formula IR/bytecode, graph adjacency stored in CSR-like vectors. No per-cell heap objects and no randomized-map iteration in hot paths.
- **Fast parsing and emission:** streaming XML/OPC readers, zero-copy/borrowed slices where safe, minimal allocations, raw-copy untouched ZIP entries, patch only dirty cells/parts, avoid full DOM materialization of untouched parts. Export/import codecs (JSON/NDJSON/binary) are benchmarked, stream-friendly, and never sit on calculation hot paths.
- **Fast VBA:** parse modules lazily, compile hot procedures to compact bytecode/IR once per session, batch range reads/writes, avoid per-instruction allocations, and make input-request suspension cheap and serializable.
- **Fast WASM boundary:** opaque handles, `Uint8Array` in/out, batch APIs, no full-workbook copies per call, generated TypeScript that avoids JSON round-trips on hot paths. Speed-optimized release profile (`opt-level=3`, LTO, codegen-units=1, `wasm-opt -O3` for the speed profile); size profiles/feature packs remain available for load-time-sensitive use.
- **Measurement and gates:** native micro/macro benchmarks (Criterion + `iai-callgrind` instruction counts where available), browser/Worker benchmarks in Playwright, allocation/time/memory profiling, and workload suites generated from M0 spikes + synthetic/wild corpus. M0 records baseline and target budgets; CI blocks regressions beyond agreed thresholds; M12 requires targets to be met before 1.0.
- **No algorithmic excuses:** complexity and expected memory are documented for graph build, dependency indexes, lookups, criteria, spills, VBA loops, JSON export/import, and XML patching. Prefer incremental O(affected) work over O(workbook) work whenever state changes.

---

## 3. Engineering and quality strategy

Detailed tasks are in [CHECKLIST.md](./CHECKLIST.md). The non-negotiables:

- **Rust baseline:** Rust 2024 edition, Cargo resolver 3, pinned toolchain + declared MSRV tested in CI, workspace inheritance for metadata/lints/dependencies, committed `Cargo.lock`, no `unsafe` in logic crates, `missing_docs` and rustdoc gates, rustfmt/clippy with `-D warnings`.
- **From-scratch engine policy (confirmed, clarified by ADR-0015):** teburu’s formula parser/evaluator, function library, VBA interpreter/object bridge, lossless OOXML patcher/emitter, graph/runtime, and export/import semantics are implemented in-house. Prior-art projects (Formualizer, IronCalc, OpenCalc, Elixcee, WolfXL, etc.) are used only as high-level reference material, benchmark baselines, and licensed test-data sources (see `fixtures/wild/demo-set-1/`); no engine/runtime code is wrapped, vendored, or copied. **Generic plumbing uses mature basic crates** — `sha2`, `serde`/`serde_json`/`base64`, `zip`/`quick-xml`, `wasm-bindgen`, testing/benchmark helpers — pinned to the latest stable versions in workspace dependencies, with one owning crate per concern (hash helpers in `teburu-core`, serialization/NDJSON/Base64 in `teburu-wire`, ZIP/XML in `teburu-ooxml`) so no JSON/SHA/Base64 logic is duplicated across crates.
- **License and dependencies (AGPL-3.0-or-later):** the project is licensed `AGPL-3.0-or-later` (Cargo, npm, source headers/docs as appropriate). Every dependency needs a reason, active maintenance, `default-features = false`, raw-copy support where relevant (ZIP), and an **AGPL-compatible license**; `cargo-deny` enforces the allowlist, sources, bans, and duplicate versions; SBOM and license notices are generated. Since teburu may be offered as a webservice, document AGPL §13 source-availability via the git repository URL (`https://github.com/icepuma/teburu-dev`) and include license texts/source artifacts in releases. Repository URL is confirmed; GitHub Actions is the default CI assumption, with publishing targets (crates.io/npm) decided before release.
- **Verification pyramid:** unit and doc tests; property tests for parsers/codecs/round-trips; synthetic spec-derived golden fixtures; adversarial fixtures; own structural/token validators; curated **wild-corpus** round-trip/robustness tests (`fixtures/wild/demo-set-1/` + expansion); fuzzing for every byte/string parser, runtime input/capability requests, VBA parser/interpreter/forms, and emission patcher; Miri on safe core crates; `wasm-bindgen-test` + Playwright end-to-end; benchmark/performance gates; size budgets.
- **Validation discipline:** our own validators come first. Synthetic fixtures are generated by checked-in builders; expected values are derived independently (docs/spec tables, hand calculations, offline high-precision math), never by recording our own outputs as truth. Internet-found public workbooks are curated into a wild corpus with provenance, license/terms, PII, and malware/bomb screening; they test robustness/round-trips, are never a semantic oracle, and their macros are never auto-executed. Deferred Excel/VBA acceptance packs are maintained but clearly marked unexecuted.
- **Fail closed + capability safety:** untrusted archives, XML, formulas, bindings, input/capability requests, wild workbooks, VBA projects/macros, VFS/network responses, and host objects are bounded by configurable limits and explicit allowlists. Unsupported mutations/OS-specific members, missing blobs, signature/encryption conflicts, missing required inputs, path escapes, blocked network destinations, and unprovable patches return typed errors/`InputRequired` states and leave state untouched (subject to documented macro side-effect semantics).
- **Supply chain and release:** GitHub Actions pinned by commit SHA, least-privilege permissions, required checks, update automation, coverage reporting, semver/public-API checks, SBOM, AGPL license/compliance checks, checksums/attestations, trusted publishing (crates.io/npm) where supported, reproducible builds where feasible, documented release/publish/rollback runbook.
- **Documentation as a deliverable:** architecture and ADRs, schema specs, fidelity/verification-status statement, function coverage dashboard, runtime binding/input-request guide, VBA language/runtime-library/object-model coverage and security matrix, known unverified-parity register, AGPL compliance/source-availability guide (including webservice source-offer via git URL), export/import format guide, browser/WASM guide, optional webservice reference guide, error-code reference, and contributor how-tos.

### Definition of Done (applies to every checklist item unless stated otherwise)

1. Implementation + unit tests (edge, error, limit cases) + docs/examples.
2. Property/conformance/fuzz tests where the component parses untrusted input or makes a semantic claim.
3. Resource limits and typed diagnostics; no panics on untrusted input; no silent fallback or data loss.
4. `cargo fmt`, `clippy -D warnings`, tests, docs, `cargo-deny`, and feature/target checks pass; hot paths have benchmark evidence against their performance budget.
5. Public API follows Rust API Guidelines; semver and wire-schema impact assessed; ADR added when a decision is hard to reverse.
6. Checklist item ticked with a link to the PR/commit and evidence artifact; unverified parity items recorded in the risk register.

---

## 4. Milestones

Milestones are sequenced by dependency, not calendar dates. Main sequence: `M0 → M1 → M2 → (M3 ∥ M4) → M5 → (M6 ∥ M7 ∥ M8) → M9 → (M10 ∥ M11) → M12`; de-risking spikes happen in M0 and hardening runs continuously.

| Milestone | Outcome | Depends on | Exit gate |
|---|---|---|---|
| **M0** Decisions & de-risking spikes | Scope, fidelity/verification contract, all-layer VBA + sandboxed capability model, generalized input/capability API contract, own-validators + wild-corpus policy, AGPL/webservice source-offer policy, performance budgets, **from-scratch build policy + prior-art benchmark/reference baseline**, architecture validated by spikes. | — | Contracts signed off; lossless synthetic path, input/capability-request/runtime prototype, wild-corpus validator flow (demo-set-1 + expansion), performance spike, capability-sandbox feasibility, and VBA feasibility proven or plan revised; ADRs accepted. |
| **M1** Repo & engineering baseline | Workspace, AGPL licensing/compliance, lints, CI, release plumbing, synthetic + wild fixture governance, benchmark infrastructure, ADR/plan process. | M0 | Required CI green; AGPL metadata/license checks pass; empty release dry-run; branch protection active. |
| **M2** Core model, graph & bundle format | Stable domain types, deterministic property graph, versioned bundle schema/codecs, lossless export/import contract. | M1 | Golden bundle determinism; traversal tests; export/import conformance suite ready. |
| **M3** Lossless OOXML package engine | Read OPC/workbook/sheets/tables, preserve everything, surgical XML patch primitives, raw-copy repackaging, read-only VBA project extraction, curated wild-corpus validation. | M2 (parallel with M4) | Synthetic + wild corpus imports or fails typed; F0 byte-identical; edited fixtures pass own structural validators and re-import checks; deferred Excel acceptance tracked. |
| **M4** Formula front end & binder | Full formula grammar, canonical printer, structured refs, symbol/reference binding, dependency extraction, shared-formula translation. | M2 | All corpus formulas parse/bind or are explicitly opaque; dependency fixtures match. |
| **M5** Calculation engine + pilot | Coercion/operator kernel, dependency scheduler, dynamic refs, spills, lambdas, iterative calc, function ABI, pilot function set. | M3 (for fixtures), M4 | Pilot formulas match spec-derived conformance fixtures; incremental == full recalc; limits tested. |
| **M6** Function library at scale | Every baseline function implemented, conformance-tested, documented, or explicitly capability-gated/excluded by ADR. | M5 ABI frozen per wave | Coverage dashboard shows 100% accounted for; no silent stubs; accuracy/locale suites green; ambiguities logged. |
| **M7** Graph services & lossless export/import | Calc-aware graph updates, persisted edits/overlays, canonical JSON/NDJSON/container export/import, lossless round-trip conformance, streaming/perf. **No DB access/adapters.** | M2, M5 (integration) | Full bundle round-trips losslessly (export→import→export canonical-equal; emit reproduces F0/edited bytes); graph-only projection round-trips; no storage code exists. |
| **M8** Lossless emission & mutations | Transactional cell edits, formula/value patching, cached-result modes, macro/template/signature guardrails, structural acceptance suite on synthetic + wild corpus. | M3, M5, M7 | Edited synthetic and wild-corpus fixtures pass structural acceptance; untouched content preserved; failures leave state untouched; deferred Excel acceptance pack ready. |
| **M9** Application runtime & diagnostics | `WorkbookRuntime`, binding manifest, generalized input/output/capability-request protocol (cells, prompts, forms, macro/workflow inputs, VFS/network/UI/host values), batch/what-if sessions, static lints, post-calc error attribution, CLI/automation. | M5, M7, M8 | Input→recalc→output and `InputRequired`/capability→`provide_inputs`→resume flows work; validation detects binding/formula/reference/error scenarios; incremental == full; benchmarks/limits pass. |
| **M10** VBA runtime (all layers + sandboxed capabilities) | Read-only MS-OVBA/CFB parsing (password-protected projects supported when host supplies password), full V1 interpreter/runtime library, V2 + V3 Excel object-model bridge, forms/prompts as API inputs, events, VFS/network/environment/clipboard/host-object capability sandbox, invocation/UDFs, limits, coverage inventories/dashboard. | M4, M5, M9 | V1–V3 fixtures run; runtime-library and object-model inventories 100% accounted for; forms/prompts and VFS/network capabilities work through explicit API/host policy; OS-specific calls rejected; no panic/ambient access. |
| **M11** Browser TS/WASM, native embedding & optional webservice example | Thin wasm facade and npm/TS package mirroring runtime bindings/input+capability requests/validation/all VBA layers/export-import; Worker demos and no-copy hot paths; native Rust embedding examples; no FFI; example-only webservice wrapper with AGPL git source link (non-gating); perf/size budgets. | M9, M10 (API stable) | Clean-browser TS demos work; native/WASM golden outputs match; input/capability-request/forms/macro/export flows pass; npm pack smoke passes; performance budgets met; example webservice builds/tests if present. |
| **M12** Hardening, docs & 1.0 | Security/fuzz campaigns, synthetic + wild-corpus conformance/robustness campaign, performance gates, API review, complete docs, AGPL/webservice compliance, deferred-Excel pack, release readiness. | M6, M8, M9, M10, M11 | 1.0 audit and dry-run release succeed; no open P0/P1; AGPL checks pass; performance targets met; unverified-Excel-parity list explicit; support/rollback policies published. |

---

## 5. Decision register (proposed, to be accepted in M0)

| ID | Decision | Rationale | Rejected alternative |
|---|---|---|---|
| **D1** | **Preserve, then patch.** Keep original package parts and patch only modeled cells; copy untouched entries raw. | The only credible route to lossless round-trips for Excel’s huge feature surface and unknown future extensions. | Regenerating workbooks from a semantic model (loses charts, pivots, extensions, formatting, macros). |
| **D2** | **Three representations with clear authority:** lossless package (bytes) + sparse semantic document (state) + property graph (query/portable projection). | Separates fidelity from understanding; keeps graph compact with range nodes. | Single universal AST; storing every cell (including blanks) as graph nodes. |
| **D3** | **Bundle = portable tables + content-addressed blobs + revision**, versioned separately from Rust APIs, exported/imported losslessly as self-contained JSON/NDJSON/container bytes. | Storage-agnostic, deterministic, queryable, deduplicating, restorable for emission and graph round-trips. | DB-specific schemas, drivers, or storage adapters; graph-only dumps that cannot re-emit workbooks. |
| **D4** | **Front end separate from semantics:** syntax AST → resolved IR → runtime values; functions registered through metadata-driven ABI. | Independent testing, parallel function delivery, lazy args/array modes/volatile handling without parser hacks. | Evaluating directly from AST with ad-hoc per-function argument handling. |
| **D5** | **Own validators first + synthetic fixtures + curated wild corpus; deferred Excel acceptance.** Excel is the compatibility target; expected values come from docs/spec/independent references, wild files test robustness/round-trips only, and ambiguous parity stays explicitly unverified. | No Excel oracle now; uses real-world complexity without treating internet files or our own outputs as semantic truth. | Requiring external office engines as validators/oracles; recording self-output as truth; running wild macros automatically. |
| **D6** | **Pure deterministic core/runtime/VBA with injected environment** (clock, RNG, locale, host capabilities, input values, limits). | Testability, reproducibility, safe embedding in apps/browsers. | Ambient `SystemTime`, global RNG, process locale, network access, or blocking UI inside core/runtime/VBA. |
| **D7** | **Fail closed, bounded resources.** | Untrusted workbooks, formulas, and macros are hostile inputs; losslessness matters more than guessing. | Best-effort partial rewrites, unbounded ranges/lambdas/VBA loops, silent unsupported-feature drops. |
| **D8** | **Layered target-agnostic workspace, no `no_std` gate:** core/formula/graph/calc/wire/runtime/vba are portable and WASM-compatible; OOXML is a hosted layer; no_std/MCU is not a 1.0 target. | Confirmed embedding targets are app processes and browsers/WASM; dropping the MCU gate removes avoidable constraints while keeping core pure. | A monolithic crate with I/O everywhere; forcing `no_std` without a confirmed target. |
| **D9** | **Native Rust runtime + TS/WASM API parity (no native FFI).** Opaque handles, `Uint8Array`, typed errors, input-request protocol, generated TypeScript declarations, Worker-first docs, feature-packed functions. | Confirmed embedding surfaces; avoids huge JS↔WASM copies and keeps browser and native behavior aligned. | Duplicating runtime logic in TypeScript; exposing raw Rust objects directly; building C ABI/other-language native bindings in 1.0. |
| **D10** | **Boring, minimal dependencies + strong gates.** | Long-lived file-format/calculation library; supply-chain and maintenance risk dominate. | Pulling large frameworks or format writers into core. |
| **D11** | **Logical schema separate from encodings.** Canonical self-contained JSON + NDJSON/container are normative v1; optional CBOR/binary encodings must be equivalent; migrations are versioned. | Allows transports/wrappers to vary without breaking lossless round-trip contracts. | Deriving wire format from Rust structs via serde defaults. |
| **D12** | **Application runtime bindings and diagnostics are a first-class layer** (`teburu-runtime`), separate from workbook storage. | The app binds inputs/outputs and needs typed outputs, validation, and error attribution without abusing cell edits or storing app config in the workbook. | Making callers manually poke cells and parse raw errors; embedding app configuration in workbook parts. |
| **D13** | **VBA is sandboxed, opt-in, read-only, and complete across all runtime layers in 1.0.** Interpreter only; V1 language/runtime library + V2 object/events + V3 broader automation/forms all required; coverage inventories gate completeness; no auto-run; `vbaProject.bin` never rewritten. Everything that fits the WASM model is supported; OS-specific calls (Win32/DLL `Declare`, arbitrary COM/ActiveX, shell/process/registry, UI automation) are unsupported. | Delivers the requested full VBA runtime surface in native/browser without host escape routes. | Shelling out to Excel/COM; JIT/native execution; deferring V2/V3 to 1.x; rewriting VBA projects. |
| **D14** | **Every input is an API input; no hidden blocking UI.** Cell/range inputs, macro/workflow arguments, `InputBox`/`MsgBox` responses, UserForm fields, and host capability values are typed inputs/requests; messages are outputs. | Headless apps/browsers must drive every workflow deterministically and render their own UI. | Modal dialogs inside the library, ambient stdin/file/shell prompts, or inputs only reachable through host OS UI. |
| **D15** | **Project license is AGPL-3.0-or-later** with AGPL-compatible dependencies and compliance artifacts. Repository URL is `https://github.com/icepuma/teburu-dev`; because teburu may be used for a webservice, expose the Corresponding Source via that git URL per AGPL §13 in docs/templates and the example wrapper. | Confirmed by the project owner; network use triggers source-availability obligations that must be planned for. | Permissive licensing; mixing in AGPL-incompatible dependencies; hosted service without a source link. |
| **D16** | **Lossless portable export/import only; no DB access in scope.** No database drivers, storage adapters, SQL DDL, or persistence clients. | Confirmed scope: the graph/bundle must round-trip JSON/NDJSON/container bytes losslessly; the host owns storage. | SQLite/Postgres/IndexedDB adapters, ORMs, or bundled DB access in the library. |
| **D17** | **Performance is a release gate (“wicked fast”).** Latency-first incremental engine, compact indexed structures, streaming I/O, minimal-copy WASM, compiled VBA, benchmark budgets from M0 enforced in CI and M12. | Confirmed by the project owner as the primary non-functional requirement; speed cannot be bolted on after architecture choices. | Treating performance as post-1.0 tuning; full-workbook recomputation on input changes; JSON on hot paths. |
| **D18** | **Complete from-scratch implementation of engines/runtimes; approved basic crates for plumbing (ADR-0015).** Build formula/calc/functions, VBA runtime, lossless OOXML patching, graph/runtime, and bundle round-trip semantics in-house; use `sha2`, `serde`/`serde_json`/`base64`, `zip`/`quick-xml`, `wasm-bindgen`, and test/benchmark crates for generic infrastructure, pinned to latest stable with one owner crate per concern. Prior-art engines are reference/benchmark/fixture sources only. | Confirmed by the project owner; avoids inherited engine limitations while not hand-rolling error-prone JSON/SHA/Base64/ZIP plumbing and avoiding duplicated helpers. | Wrapping/vendoring/copying prior-art engines/runtimes; hand-rolling generic parsers/codecs instead of using vetted basic crates. |
| **D19** | **WASM-compatible VBA capabilities are sandboxed, not blocked wholesale.** Files/network/environment/clipboard/UI/host objects go through explicit host capabilities (virtual filesystem, host-mediated HTTP(S) transport, environment map, input/capability requests, allowlisted sandbox-safe factories); no ambient access; OS-specific calls remain unsupported. | Confirmed requirement: support everything that fits the WASM execution model in a sane sandbox; async/blocked capabilities use the same suspend/resume mechanism as inputs. | Ambient OS file/network access; arbitrary COM/ActiveX; blocking UI; blanket rejection of file/network functions. |

---

## 6. Risk register

| Risk | Impact | Mitigation |
|---|---|---|
| Lossless OOXML edits trigger Excel repair prompts, but real Excel is unavailable for validation now. | Critical | Synthetic strict/transitional corpus + curated wild corpus, token-preserving patcher, raw-copy entries, own structural/OPC validators, fail-closed rules, deferred Excel acceptance pack and explicit residual-risk record. |
| Excel semantic parity is unverified without an Excel oracle (functions, coercions, arrays, precision, locales, VBA). | High | Spec/docs-derived fixtures, independent high-precision math references, ADRs, “unverified Excel parity” register, pilot vertical slice, later Excel acceptance harness; wild files are robustness-only, never semantic truth. |
| All VBA runtime layers (V1–V3 + full runtime library/object model/forms) are in 1.0 scope, which is much larger than a normal interpreter. | Critical | Complete documentation-derived coverage inventories with CI gate; wave-based delivery inside M10; resumable input-request architecture designed early; synthetic macro-project fixtures; explicit blocked/host-capability boundary; no silent no-op members. |
| VBA sandbox escape, ambient access, or resource exhaustion (VFS path escape, network allowlist bypass, hostile host responses, event recursion, huge allocations, infinite loops), including malicious wild workbooks. | High | Interpreter-only, no ambient I/O; deny-by-default host capabilities with VFS root confinement/path normalization, transport allowlists/consent/size/rate limits, bounded clipboard/env, allowlisted sandbox object factories, OS-specific calls statically/runtime blocked, no auto-run, fuel/memory/recursion limits, adversarial fixtures, fuzzing, security review. |
| Resumable input/capability handling (prompts/forms/macro inputs/VFS/network) leaks state, hangs, or cannot resume identically across Rust/TS. | High | Explicit `InputRequired`/capability state machine, typed request/response schema, serializable suspension, session snapshot tests, missing-input errors, parity tests native vs WASM, fuzzing, Worker pause/resume tests. |
| AGPL-3.0-or-later compliance (hosted webservice source offer, dependency license incompatibility). | Medium | License allowlist in `cargo-deny` limited to AGPL-compatible licenses, legal review of dependencies/fixtures, SPDX metadata in Cargo/npm, release checks, source-availability docs and source-offer link via `https://github.com/icepuma/teburu-dev` for webservice deployments/templates. |
| Wild-corpus workbooks carry malware, license/PII issues, or cause parser DoS. | High | Curated manifest + source hash + license/terms review, PII screening, sandboxed/limit-bounded parsing, never auto-run macros, quarantine/exclusion policy, external fetch only when redistribution is not allowed. |
| Runtime binding/error diagnostics are noisy, stale, or miss wrong references. | High | Explicit binding-manifest validation, static vs runtime diagnostic taxonomy, configurable heuristic lints with confidence, freshness tracking, incremental==full tests, synthetic error-corpus tests, error attribution through graph. |
| Function library scale and semantic depth (“all Excel functions”) are underestimated. | Critical | Inventory-driven waves; shared coercion/criteria/array/number-format kernels; per-function DoD; parallelizable modules; capability/exclusion policy; dashboard. |
| Dynamic dependencies, spills, lambdas, and cycles destabilize scheduling. | High | Dedicated IR/dependency layer, bounded fixed-point passes, deterministic tie-breaks, pilot end-to-end in M5, fuzzing with fuel limits. |
| Performance targets (“wicked fast”) are missed once real workloads, wild workbooks, full VBA, or WASM are exercised. | High | Performance budgets/architecture in M0; incremental dirty-subgraph recalc; compact arenas/indexes/compiled plans; streaming I/O; minimal-copy handle API; benchmark gates in CI/nightly and hard M12 release gate; profile-guided optimization; speed-focused WASM profile. |
| WASM size, memory, or main-thread blocking makes browser use impractical (including VBA/runtime layers). | Medium | Speed-first release profile with optional size profiles/feature packs, LTO/wasm-opt, size budgets, Worker-first docs, handle API, lazy VBA module compilation, benchmarks from M0. |
| Lossless export/import format round-trip drifts (graph properties, blobs, revisions, revisions across schema versions). | High | Single logical schema + canonical JSON/NDJSON conformance suite, golden fixtures, deterministic ordering, blob hashes, export→import→export equality tests, schema versioning/migrations, fuzzing, synthetic + wild corpus round-trips. |
| Fixture/corpus provenance, synthetic-generator complexity, or unbounded wild/VBA/object-model fixtures become unmanageable. | Medium | Generator libraries with small specs, provenance manifests + hash verification, incremental growth, wild-corpus curation/size policy (external fetch when needed), check-in only compact seeds. |
| Scope creep (`no_std`, `.xlsb/.xls`, F3 structural edits, Win32/COM emulation, native FFI) delays 1.0. | High | Confirmed non-goals, ADR gate, milestone exit gates, post-1.0 backlog; all V1–V3 VBA work is explicitly in scope and tracked via inventories. |
| Release/supply-chain compromise or irreproducible artifacts. | Medium | Pinned actions/toolchains, locked builds, `cargo-deny`, SBOM, AGPL compliance checks, attestations/provenance, trusted publishing, release dry-runs. |

---

## 7. Decisions and open questions

### Confirmed in this revision (v0.5)

- **Name and repository:** `teburu`; repository URL `https://github.com/icepuma/teburu-dev` (verified from `git remote`).
- **License and webservice:** `AGPL-3.0-or-later` (Cargo/npm; AGPL-compatible dependencies only). A reference HTTP wrapper is an **example only**, not a 1.0-gating deliverable; AGPL §13 source availability is exposed via the git repository URL in docs/templates and the example wrapper.
- **Embedding targets:** native Rust library/runtime embedded in apps — **Rust API only, no native FFI/C ABI** — and browser TypeScript/WASM. MCU/`no_std` is not a 1.0 target. Publishing targets are not fixed yet; GitHub Actions and evergreen browsers are planning defaults.
- **Workbook-as-runtime use case:** plug in a workbook, bind inputs/outputs, feed inputs, read outputs, reset/what-if, and detect formula/reference/binding/runtime errors.
- **Every input is an API input:** cell/range inputs, macro/workflow arguments, `InputBox`/`MsgBox` responses, UserForm fields, and host capability/file values are exposed as typed inputs/requests fillable through the API; messages are outputs/events. No blocking library-rendered UI.
- **VBA (all layers V1–V3, 1.0):** everything that fits the WASM execution model is supported. Full language/runtime-library inventory, Excel object bridge/events, broader workbook automation, forms, and sandboxed file/network capabilities are in scope. OS-specific Win32/DLL `Declare`, arbitrary COM/ActiveX, shell/process/registry, and UI automation are unsupported; files/network/environment/clipboard/UI/host objects go through explicit host capabilities (virtual filesystem, host-mediated HTTP(S) transport, input/capability requests, allowlisted factories). `vbaProject.bin` stays read-only; password-protected projects run only when the host supplies the password; never auto-run.
- **Build from scratch:** **complete rewrite confirmed** — no wrapping, vendoring, or copying prior-art engines/runtimes. Prior-art projects are reference material, benchmark baselines, and fixture-data sources only (`fixtures/wild/demo-set-1/`). General-purpose infrastructure crates remain allowed.
- **Formats:** OOXML (`.xlsx/.xlsm/.xltx/.xltm`, strict + transitional) for now; `.xlsb/.xls` are deferred.
- **Export/import only — no DB access:** the graph/workbook bundle is exported/imported losslessly as portable JSON/NDJSON/container bytes. No SQLite/Postgres/IndexedDB drivers, storage adapters, DDL, or persistence clients are in scope; the host stores the bytes.
- **Performance:** “wicked fast” is a primary, release-gating requirement with budgets/benchmark gates from M0 through M12.
- **Validation:** our own validators first; synthetic spec/docs-derived fixtures for expected values; curated wild corpus of public internet Excel files for robustness/round-trip/fidelity testing (not a semantic oracle, macros never auto-executed); no external office engine required. First dataset fetched at `fixtures/wild/demo-set-1/` (93 files, 9 sources, manifest + licenses + reproducible fetch script). Real Excel/VBA acceptance remains deferred.

### Open items

No blocking decisions remain. The M0 spike and performance baseline data have been folded back into [PERFORMANCE.md](../PERFORMANCE.md) and [benchmarks/REPORT.md](../benchmarks/REPORT.md) (`baseline.json`, `teburu-bench`, `xtask bench`):

- **Calibrated budgets:** native baseline targets are frozen in `docs/PERFORMANCE.md` (interactive runtime median ≤10 ms/p95 ≤25 ms; single-edit dirty-subgraph ≤5 ms with ≥90% fewer evaluated cells; import/graph ≤100 ms per MB; F0 ≤1 ms overhead; patched emit ≤15 ms; JSON/NDJSON ≥50 MB/s export and ≥30 MB/s import; VBA parse ≤20 ms, 100k loop ≤50 ms, resume ≤5 ms; WASM size targets per pack — core raw ≤2 MB/gzip ≤800 KB, full+VBA raw ≤8 MB/gzip ≤3 MB; browser startup ≤200 ms). Initial quick/full benchmark thresholds are recorded in `baseline.json` and enforced by the CI `bench-smoke` job; deviations are explicitly tracked rather than waived.
- **Known deviations / optimization follow-ups:** 100k-formula full recalc and lookup/criteria hot paths (owner: calc/performance work in M6-19/M12-08); property-graph build throughput on larger workbooks and 1M-cell memory/RSS profiling (owner: OOXML/graph + performance in M3-31/M12-08); ZIP/container and 10 MB bundle codec scaling (owner: wire/performance in M7-12/M12-08); per-feature-pack WASM trimming, browser timing/memory harness, and WASM size deviation (owner: browser/WASM in M11-18/M11-19).
- **Optional product/process follow-ups:** expanding the wild corpus with domains/workbook types the owner wants (owner: project owner + corpus maintainer, tracked under M12-06); choosing crates.io/npm publishing timing (owner: project owner, tracked under M1-16/M11-23); validating AGPL source-offer wording with counsel (owner: project owner, tracked under M12-01/M12-11).

---

## 8. Sources of truth

- **File formats:** ECMA-376 / ISO/IEC 29500 (OOXML transitional and strict), Open Packaging Conventions, ZIP APPNOTE (including ZIP64), Microsoft extension documentation for features outside the standard.
- **Functions:** Microsoft’s official Excel function reference for the function inventory/signatures; documentation-derived synthetic fixtures and independent references for semantics; Excel remains the compatibility target.
- **VBA:** MS-OVBA (Office VBA File Format Structure), MS-CFB (Compound File Binary), the VBA language specification/reference, and Excel object-model documentation; synthetic macro-project fixtures; wild macro-enabled workbooks parse-only unless explicitly invoked in the sandbox; real Excel VBA acceptance deferred.
- **Wild corpus:** public internet Excel files with provenance/terms records, hashes, PII/malware screening, and redistribution policy; used for robustness/round-trip validation only, not as a semantic oracle.
- **Persistence/interchange:** bundle schema specs in `docs/schema/` (created in M2), binding-manifest and input-request schemas (M9), canonical JSON rules, RFC 8949 if/when CBOR is added, SHA-256 content addressing.
- **License:** AGPL-3.0-or-later (GNU Affero General Public License v3.0 or later) and AGPL-compatible dependency license review.
- **Rust quality:** Rust API Guidelines, Cargo/workspace conventions, RustSec advisories, `cargo-deny`, rustdoc/clippy guidance, WebAssembly and `wasm-bindgen` guidance as current at implementation time.
