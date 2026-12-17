# ADR-0024: Browser TypeScript/WASM facade, target matrix, and WASM build policy

- **Status:** Accepted
- **Date:** 2026-12-15
- **Deciders:** Teburu project owner (@icepuma), WASM/embedding slice review
- **Related:** [ADR-0005](0005-targets-and-determinism.md) · [ADR-0008](0008-license-and-webservice.md) · [ADR-0009](0009-input-and-capability-api.md) · [ADR-0015](0015-foundation-crates-and-module-ownership.md) · [ADR-0018](0018-vba-resumable-interpreter.md) · [ADR-0021](0021-workbook-runtime-sessions-and-bindings.md) · [docs/WASM.md](../WASM.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M11-01`, `M11-06`, `M11-11`, `M11-14`, `M11-15`, `M11-20`, `M11-22`, `M11-24`

## Context

Teburu's confirmed embedding targets are a native in-process Rust runtime (primary Rust API only, no native FFI/C ABI) and a browser TypeScript/WASM package (primary). A prior ADR-0005 recorded the targets and determinism contract; M11 needs concrete decisions for the `teburu-wasm` facade design, JS/TS API shape, error/panic policy, memory/lifecycle model, worker protocol, build tooling and profiles, packaging under AGPL-3.0-or-later, and the explicit scope of `no_std`/WIT/native FFI. The facade must contain no business logic and must preserve native/WASM golden parity.

## Decision

### 1. Final target/feature matrix

- **Native in-process Rust runtime (`teburu` facade):** primary; **Rust API only — no C ABI or other non-Rust native FFI bindings**.
- **Browser TypeScript/WASM (`wasm32-unknown-unknown` + `wasm-bindgen`):** primary; generated ESM glue + `.d.ts`, opaque handles, `Uint8Array` bytes, typed errors, Workers recommended for long work, no threads/`SharedArrayBuffer`/COOP-COEP requirement, library never renders UI.
- **Optional CLI:** native/optional WASI CLI remains an auxiliary scripting/diagnostics surface; no WASI host requirement in 1.0.
- **Example-only HTTP wrapper:** not 1.0-gating; AGPL §13 source offer points at `https://github.com/icepuma/teburu-dev`.
- **Post-1.0 exploration only:** `no_std`/MCU/bare metal and WIT/component-model targets are explicitly **out of 1.0 scope**; revisit only after 1.0 with a separate ADR and only if dependencies permit. Native FFI/C ABI remains out of scope (not just post-1.0 delayed).

### 2. Facade architecture and JS/TS API

- `crates/teburu-wasm` is a thin `wasm-bindgen` adapter over the `teburu` facade crates; all behavior (OOXML import/emit, graph, calc, runtime, VBA, bundles) lives in the existing Rust crates and is accessed through them. No business logic is reimplemented in the shim.
- Exported classes are opaque handles with explicit lifecycle: `Workbook` (`new`/`import`/`fromBytes`, `fromBundle*`, info/capabilities/fidelity/warnings, graph nodes/edges/traversals/impact, value/formula getters, `setValue`/`setFormula`/`clearCell`, `recalculate`, bundle JSON/bytes/NDJSON/ZIP export, `emitWorkbook` returning bytes, `runtime`, `vbaProject`, generated `free()`/`[Symbol.dispose]()`), `WorkbookRuntime` (`fromBytes`/`fromBundle*`, manifest helpers, typed inputs/outputs, `run`/`runWorkflow`, suspend/resume `pendingInputs`/`pendingCapabilities`/`provideInputs`/`provideCapabilityResults`/`decline*`/`cancel`, messages/forms, validation, error/output explanation, dependency/impact introspection, reset/snapshot/export/summary, JS workflow callbacks, host provider callbacks), and VBA surface (`VbaProject` read-only inspection/forms/events/macros/UDFs; `VbaSession` explicit run/invoke/trigger/resume/provide/decline/cancel/timeout/report/effects). 
- DTOs use `teburu-wire` versioned schemas (`runtime-v1`, `bundle-v1`, `graph-v1`) serialized through `serde-wasm-bindgen` with a **JSON-compatible serializer** (plain JS objects, `null` for `None`, numbers as JS numbers; bytes as `Uint8Array`), never ES `Map`/`undefined` for absent nullable fields. Human-oriented custom summaries use camelCase; canonical DTOs preserve snake_case schema field names.
- Typed boundary conversions support all input/output kinds including dates through the workbook 1900/1904 system, matrices, structured forms, and base64 blobs; Excel error values are data in `OutputValueDto`, never thrown.
- VBA Variant conversion supports JS primitives/arrays and `{type, value}` typed envelopes; results are `{type, value}` with bounded object/array/UDT conversion; diagnostics/effects/events are reported as structured JSON with handle lifecycle.
- Host environment is injected explicitly: deterministic default clock/RNG seed/locale/capabilities, synchronous JS host callbacks during workflows/VBA for inputs/messages/capabilities, VFS mounts/files, HTTP mock transport allowlist, environment/clipboard/pickers/forms/external objects/data, and host provider do not receive ambient OS access. Async host work suspends and resumes through typed requests.

### 3. Error and panic policy

- Every fallible export returns `Result<T, JsValue>` where the error is a real JS `Error` with `name = "TeburuError"`, stable `code`, `message`, and structured `details`. Error codes are documented and mapped from facade errors/runtime errors; no error path uses `unwrap`/`expect` on untrusted input. Excel errors stay data. Limits surface as typed errors/diagnostics where possible.
- Public calls must not unwind across the Wasm boundary; an unexpected panic still traps Wasm, so hosts treat worker death as fatal/recreate. A **dev-only** `panic-hook` Cargo feature (not default) exposes `initPanicHook()` using `console_error_panic_hook` for local debugging.
- Generated `.d.ts` is checked by TypeScript compile tests; a hand-written `index.d.ts` narrows `any` boundaries and is compile-tested with consumer-style TS code.

### 4. Lifecycle, memory, and Worker model

- wasm-bindgen generates `free()` and `[Symbol.dispose]()`; docs and examples use `using`/explicit `free()`/`disposeAll`. Handles own their Rust state; free drops overlays/pending requests/caches/callbacks; worker teardown is the reliable way to reclaim peak linear memory. Pending requests are cleared by reset/cancel/free. Loop create/free tests run in Bun/browser.
- Byte boundaries use `Uint8Array`/`Vec<u8>`; wasm-bindgen copies across the boundary (minimal necessary copies), worker protocol transfers `ArrayBuffer`s via the transfer list. No `SharedArrayBuffer`, threads, or cross-origin isolation requirement.
- Web Worker: `@teburu/wasm/worker` module worker with `{id, op, ...}` JSON request/response protocol, transferable buffers, explicit init (`wasmBytes` or default browser fetch), workbook/runtime/VBA ops, typed serialized errors, deterministic built-in demo workflows, cancellation via operation limits or worker termination. The library never renders UI; hosts render forms/messages.

### 5. Build, profiles, feature packs, and packaging

**Update on 2026-12-17.** The current [WASM build](../WASM.md) overrides Rust
optimization for WASM only. Core uses `opt-level="z"`. Other packs use
`opt-level="s"`. The default Binaryen pass for those packs uses `-O2` with
limited inlining. Core enables LLVM global function merging for large
functions and uses `-Oz --flatten --rereloop -Oz` to reduce the raw module
size. Merging small binding descriptors caused wasm-bindgen to fail.
The core build therefore sets the minimum to 65 instructions. The full package exceeded its gzip budget at Rust level 2.
The size budgets and native profile stay unchanged. The original settings
follow for reference.

- wasm-bindgen target **web** (ESM + JS glue + `.d.ts`) generated by pinned `wasm-pack 0.15.x`; generated files are not hand-edited and build output is generated under `packages/teburu-wasm/pkg` (gitignored). Reproducible script uses `--locked`, removes nested package metadata, copies root `LICENSE`, and verifies artifacts.
- **Speed-first profile:** workspace release profile (`opt-level = 3`, LTO fat, codegen-units = 1, panic = abort, strip = true) plus explicit `wasm-opt -O3` in the build script when available (explicit Wasm feature flags because wasm-pack 0.15's cached binaryen 117 predates modern rustc defaults; workspace `strip = true` triggers a wasm-bindgen target_features warning but is handled). **Size profile:** `TEBURU_WASM_SIZE=1` runs `wasm-opt -Oz`; **feature packs** via `TEBURU_WASM_FEATURES` (`full-functions`, `runtime`, `vba`, or empty core workbook facade) using additive Cargo features; defaults enable `full-functions`, `runtime`, and `vba`.
- npm artifact `@teburu/wasm` in `packages/teburu-wasm`: aligned version, AGPL-3.0-or-later, repository/homepage/bugs to canonical repo, exports map (`"."`, `"./worker"`, `"./package.json"`), `types`, `sideEffects: false`, explicit `files` allowlist, README with quickstart/worker/AGPL §13 source-offer guidance. Verified with `bun pm pack`, unpacked tarball ESM smoke, Bun bundler smoke, and Playwright e2e.
- AGPL source-availability: package metadata/license/README link to `https://github.com/icepuma/teburu-dev`; hosted deployments must expose Corresponding Source per §13. Dependency license gates remain `cargo-deny`; runtime artifact ships only generated glue/wasm/d.ts plus static JS/d.ts/README/LICENSE.

### 6. CSP, security, and determinism

- No `eval`/`new Function` reliance in the package/facade/worker; callbacks are existing JS functions; serializer uses plain objects; CSP-compatible with `script-src` limitations (wasm needs `wasm-unsafe-eval` in browsers as usual for WebAssembly compilation, documented as a browser requirement, no JS eval).
- No ambient secrets/filesystem/network/env/clock/RNG/locale/UI in Rust; untrusted workbook/bundle/macro/form inputs are bounded and fail with typed errors; macros are explicit-invocation only, `vbaProject.bin` read-only, protected projects need host password, OS/COM/ActiveX/shell/registry/UI automation denied; npm dev tooling is not shipped in runtime artifact.
- Native and WASM share deterministic vectors checked by native golden tests and Bun/WASM smoke/e2e tests. Exact equality is required for graph structure/IDs, diagnostics codes, canonical bundle JSON bytes/hashes, emitted workbook bytes/hashes, typed values, and VBA results on the golden fixtures; approximation/tolerance policy for approximate Excel math stays governed by ADR-0005 and `docs/UNVERIFIED-PARITY.md`. No known allowed differences on the golden set.

## Consequences

- `teburu-wasm` stays a small boundary layer; feature/behavior changes land once in the shared crates and flow to both targets.
- The npm package is reproducible and AGPL-compliant without committing large generated artifacts; local/CI builds require pinned wasm-pack (and optionally binaryen for `wasm-opt`).
- Browser consumers get typed errors, explicit lifecycle, transferable Worker protocol, and deterministic host injection; they must wire async capabilities via suspend/resume and avoid relying on ambient browser APIs inside the engine.
- Post-1.0 `no_std`/MCU/WIT exploration and browser e2e matrix expansion (cross-browser Playwright, full VBA forms/events UI flows) remain explicitly tracked follow-ups.

## Alternatives considered

- **JSON strings only across the boundary (no serde-wasm-bindgen):** rejected for ergonomics; canonical DTO conversion through wire types keeps validation while providing plain JS objects.
- **SharedArrayBuffer/threads for long work:** rejected for 1.0; Workers + suspend/limits/termination avoid COOP/COEP and thread-safety complexity.
- **Hand-written JS engine or wasm-bindgen `no-modules` target:** rejected; ESM `target web` works in module workers, Node ESM, and bundlers with generated types.
- **`no_std`/WIT in 1.0:** rejected; dependency stack (ZIP/XML/std) and scope favor post-1.0 exploration.
- **Bundling wasm-opt invocation inside wasm-pack's old cached binary only:** rejected because binaryen 117 rejects modern bulk-memory output; explicit flags/external wasm-opt with graceful fallback is reproducible.
