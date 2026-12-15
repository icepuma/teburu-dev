# VBA runtime guide

Teburu executes VBA macros in a **deterministic, sandboxed, resumable interpreter** in `crates/teburu-vba`. Macros are never auto-run, `vbaProject.bin` is strictly read-only, and all host-dependent behavior flows through explicit injected services/capabilities. This page is the entry point for the VBA documentation.

## Documentation map

| Topic | Document |
|---|---|
| Language features, statements, operators, types, errors, options | [docs/vba/language-coverage.md](vba/language-coverage.md) |
| Runtime-library coverage, `Format`, byte-string code-page policy, gap closure | [docs/vba/runtime-library-coverage.md](vba/runtime-library-coverage.md) |
| Excel object-model member matrix, V3 formatting/validation/CF/comments/protection/tables/sort/shapes/charts/windows, representability matrix | [docs/vba/object-model-matrix.md](vba/object-model-matrix.md) |
| Host capabilities, resumable bridge, events, forms, VFS, network, protection | [docs/vba/runtime-capabilities.md](vba/runtime-capabilities.md) |
| Forms / `InputBox` / `MsgBox` API and suspend/resume guide | [docs/vba/forms-inputs-messages.md](vba/forms-inputs-messages.md) |
| Events, trust model, no-auto-run policy, protected projects | [docs/vba/events-trust.md](vba/events-trust.md) |
| Capability hooks, VFS/network/environment/clipboard/host objects, sandbox security | [docs/vba/capabilities-security.md](vba/capabilities-security.md) |
| Error-code and diagnostic reference | [docs/vba/diagnostics.md](vba/diagnostics.md) |
| Invoking macros from Rust (and notes for future TS/WASM) | [docs/vba/invoking-macros.md](vba/invoking-macros.md) |
| Deferred real-Excel VBA acceptance checklist | [docs/vba/excel-acceptance-vba.md](vba/excel-acceptance-vba.md) |
| Language coverage dashboard | [crates/teburu-vba/data/language-dashboard.md](../crates/teburu-vba/data/language-dashboard.md) |
| Runtime-library coverage dashboard | [crates/teburu-vba/data/runtime-library-dashboard.md](../crates/teburu-vba/data/runtime-library-dashboard.md) |
| Object-model coverage dashboard | [crates/teburu-vba/data/object-model-dashboard.md](../crates/teburu-vba/data/object-model-dashboard.md) |
| Coverage/completeness audit (M10-46) | [docs/vba/coverage-audit.md](vba/coverage-audit.md) |

## Coverage inventories and dashboards

The documentation-derived inventories are checked into `crates/teburu-vba/data/*-inventory.json` with source URLs, retrieval date, baseline description, retrieval notes, and source-set SHA-256:

- [`crates/teburu-vba/data/language-inventory.json`](../crates/teburu-vba/data/language-inventory.json)
- [`crates/teburu-vba/data/runtime-library-inventory.json`](../crates/teburu-vba/data/runtime-library-inventory.json)
- [`crates/teburu-vba/data/object-model-inventory.json`](../crates/teburu-vba/data/object-model-inventory.json)

Statuses are one of: `supported`, `input_or_capability_request`, `sandbox_blocked_by_adr`, `not_started`, `conformance_pending`. Every non-supported entry records a reason and notes; OS/COM/ActiveX/UI-automation members are explicitly `sandbox_blocked_by_adr` (ADR-0007/0014/0016) or host-capability-only (`input_or_capability_request`). At the M10-46 audit all three inventories have **0 `not_started`** entries and 100% explicit disposition; the embedded validation rejects unexplained `not_started` entries and `audit_embedded_inventories()` records deterministic doc/spec samples. See [docs/vba/coverage-audit.md](vba/coverage-audit.md), [docs/UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md), and the deferred [real-Excel VBA acceptance pack](vba/excel-acceptance-vba.md).

The `teburu_vba::coverage` module embeds and validates these inventories (`validate_embedded_inventories`, `runtime_builtin_names`, `check_checked_in_dashboards`) and renders the dashboards deterministically:

```sh
cargo run -p teburu-vba --bin vba-inventory -- summary
cargo run -p teburu-vba --bin vba-inventory -- check
cargo run -p teburu-vba --bin vba-inventory -- render crates/teburu-vba/data
```

The JSON/dashboards were built from live Microsoft Learn retrieval on **2026-12-15** (baseline pages updated 2024-02-01 / 2024-03-26). Per-entry source links point at the Microsoft Learn functions/object-model indexes; individual doctrinal HTML hashes are not stored, so the inventories record a canonical source-manifest SHA-256 and explicit retrieval limitations. Semantics are derived from documentation and synthetic tests; **desktop Excel/VBA parity remains unverified** (see [docs/UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md) and [docs/EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md)).

## Core guarantees

- **No ambient I/O:** no clock/RNG/locale/filesystem/network/environment/clipboard/threads/UI access in the engine. All such behavior is injected through `HostServices`/capabilities with deterministic mocks.
- **No auto-run:** `VbaProject::parse` reads project bytes only; procedures/UDFs and events run only through explicit host calls (`Interpreter::run`, `VbaSession::start`/`trigger_event`).
- **Read-only project:** `vbaProject.bin` bytes are never rewritten; adding/removing/editing modules or persisting source is unsupported.
- **Sandbox denials:** Win32/DLL `Declare`, `Shell`/process, arbitrary COM/ActiveX (`CreateObject`/`GetObject`), registry, and UI automation are statically and/or runtime denied with typed diagnostics.
- **Fail closed:** unsupported constructs, unrepresentable host metadata, missing capabilities, limit exhaustion, malformed projects/designer streams, and protected projects without a verified password return typed diagnostics; no silent stubs or no-op writes.
- **Bounded resources:** fuel/step, call depth, recursion, array/string/object size, event depth/handler count, VFS/network quotas, and resume counts are metered deterministically.
- **WASM-compatible:** pure Rust, `#![forbid(unsafe_code)]`, existing dependencies only (`teburu-core`, `cfb`, `codepage`, `encoding_rs`, optional `zip` for fixture packages).
