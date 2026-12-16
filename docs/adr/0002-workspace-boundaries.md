# ADR-0002: Workspace boundaries and crate dependency rules

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §2.2](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-08`, `M1-01`–`M1-04`, `M1-17`

## Context

Teburu spans lossless OOXML handling, formula parsing, calculation, graph services, an application runtime, a VBA runtime, wire codecs, and two embedding targets. Without enforced boundaries, OOXML or host I/O would leak into calculation/runtime code and break determinism, WASM compatibility, and independent testing.

## Decision

Structure the workspace as single-responsibility crates with dependencies pointing inward toward `teburu-core` and no cycles:

- **Target-agnostic logic crates:** `teburu-core` (IDs, addresses, values, errors, dates, limits, diagnostics, sparse model, package model types, graph types, environment/capability traits), `teburu-formula` (lexer, parser, AST, printer, structured refs, shared-formula translation), `teburu-graph` (projection, deterministic IDs, indexes, traversals, SCC/topological order), `teburu-calc` (IR, dependency hypergraph, scheduler, evaluator, coercions, spills, lambdas, function ABI/registry, limits), `teburu-functions` (worksheet functions; uses core types and the calculation API, with formula and graph dependencies for integration tests only), `teburu-runtime` (sessions, bindings, input/output/capability protocol, validation, error attribution), `teburu-wire` (wire DTOs, canonical JSON/NDJSON, bundle codecs, schemas), and `teburu-vba` (read-only MS-OVBA parser, interpreter, Excel object bridge, sandbox policy).
- **Hosted OOXML layer:** `teburu-ooxml` owns ZIP/OPC, lossless XML, workbook import, surgical patching, raw `vbaProject.bin` extraction, and emission. It is `std` + `wasm32-unknown-unknown` compatible but is not target-agnostic in the same sense as the logic crates.
- **Facades and tooling:** `teburu` (native facade with additive features), `teburu-wasm` (thin `wasm-bindgen` cdylib with opaque handles and zero business logic), `teburu-cli`, `teburu-testkit` (dev-only), and `xtask` (CI, fixture verification, coverage dashboards, dependency-direction checks, benchmarks).

Hard rules:

- `teburu-calc` never depends on `teburu-functions`; the facade, runtime and VBA bridge compose their default registries with `teburu-functions`.
- `teburu-vba` never touches OOXML directly; it consumes read-only project bytes and calls runtime/document APIs.
- Logic crates have no ambient I/O, clock, RNG, or locale, and compile for native and `wasm32-unknown-unknown`. `no_std`/MCU support is not a 1.0 requirement.
- Logic crates `forbid(unsafe_code)`; any proc-macro/WASM-glue exception is crate-scoped and documented.
- Wire DTOs are separate from domain types. No native FFI/C ABI bindings. **No database drivers, storage adapters, SQL DDL, ORM, or persistence clients in any crate.**
- Dependency direction is enforced by an `xtask deps check` gate.

## Consequences

- Formula/calc/runtime/VBA logic is testable without ZIP/XML or host services and runs identically on native and WASM.
- Feature flags on the `teburu` facade are additive and keep trimmed builds possible.
- Adding a crate, crossing a boundary, or introducing a dependency class requires an ADR amendment or superseding ADR.
