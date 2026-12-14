# ADR-0015: Foundation crates and module ownership

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma)
- **Related:** [ADR-0013](0013-from-scratch-policy.md) · [ADR-0002](0002-workspace-boundaries.md) · [ADR-0003](0003-graph-bundle-shape.md) · [docs/plan/README.md](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-24`, `M1-09`, `M2-17`, `M2-18`, `M2-24`

## Context

ADR-0013 requires teburu's spreadsheet, formula, VBA, lossless OOXML editing, graph/runtime, and export/import engines to be implemented from scratch rather than wrapping prior-art engines. That decision was initially over-applied to generic plumbing: early slices hand-rolled SHA-256, JSON parsing/canonicalisation, NDJSON framing, and Base64. Those utilities are not product differentiators, are easy to get subtly wrong on hostile input, and duplicate battle-tested crates already vetted for AGPL compatibility.

At the same time, using basic crates freely can create a different mess: two crates implementing overlapping helpers, mismatched dependency versions, domain types leaking into wire formats, or multiple crates independently parsing the same format.

## Decision

1. **From-scratch applies to engines and product semantics, not generic infrastructure.** Mature, actively maintained, AGPL-compatible crates are allowed and preferred for basic plumbing.
2. **Approved foundation categories (latest stable pinned in workspace dependencies):**
   - hashing: `sha2` (SHA-256); hex encoding may be a tiny local formatter or a small crate if already present
   - serialization: `serde`, `serde_json`, `base64` (no hand-rolled JSON/Base64 parsers/encoders)
   - OOXML container/XML plumbing: `zip`, `quick-xml` (the lossless package model, XML token preservation, patching, and emission semantics remain in-house)
   - WASM facade: `wasm-bindgen`, `js-sys`, `web-sys`, `wasm-bindgen-futures`
   - errors/CLI/testing/benchmark support: `thiserror`, `proptest`, `criterion`, `nextest`, `wasm-bindgen-test` (only where they add value; tiny manual `Error` impls remain acceptable)
3. **In-house engine layer remains complete:** formula lexer/parser/AST/printer/binder, calculation engine and function library, VBA interpreter/object model/forms/events/capability sandbox, semantic workbook model, graph projection/traversals, runtime input/capability protocol and diagnostics, lossless OOXML patching/emission, and bundle round-trip semantics are still implemented by teburu.
4. **Single owner per concern; no parallel implementations:**
   - `teburu-core`: IDs, addresses, values/errors, dates, workbook/package model, limits, diagnostics, and the single SHA-256 helper module (`sha2`-backed).
   - `teburu-wire`: all serialization plumbing — serde DTOs, canonical JSON helper, NDJSON framing/streaming, Base64 blob helpers, schema versions/migrations. Other crates use these helpers; they do not hand-roll JSON/Base64.
   - `teburu-ooxml`: the only crate that talks to ZIP/XML libraries for OPC/SpreadsheetML; other crates consume its package/part APIs.
   - `teburu-formula`, `teburu-graph`, `teburu-calc`, `teburu-functions`, `teburu-runtime`, `teburu-vba`: own their domain logic; no duplicate address/value/formula/JSON utilities.
   - `teburu-testkit`: fixture loading/validation and synthetic builders built on core/wire helpers.
5. **Domain/wire separation stays:** wire DTOs live in `teburu-wire` and use `serde` derives/converters. Domain types in `teburu-core` do not depend on serde; conversions explicitly map to/from DTOs (preserves ADR-0003/0011 boundaries).
6. **Dependency hygiene:** external versions are declared once in root `[workspace.dependencies]` at the latest stable release verified against MSRV; crates reference `{ workspace = true }`. `Cargo.lock` is committed. `cargo-deny` checks licenses/advisories/bans/sources; duplicate versions are avoided or removed. Adding a basic crate is preferred over growing a bespoke parser/codec; adding an engine/runtime library remains forbidden by ADR-0013.
7. **MSRV policy:** if the latest basic crate requires a newer Rust than the current MSRV, bump MSRV deliberately (and in CI/docs) rather than pinning known-old crate versions, unless a security/MSRV trade-off is recorded.

## Consequences

- `teburu-core` drops its custom SHA-256 implementation and uses `sha2` behind the existing hash helper API.
- `teburu-wire` drops its custom JSON parser/serializer and Base64 engine, using `serde_json` + `base64` behind thin canonical/limits/NDJSON helpers; testkit uses the same wire value type/helpers.
- Duplicate utility code and subtle parser bugs disappear; fewer lines to review and fuzz.
- Supply-chain/license review now includes these basic crates (`serde`, `serde_json`, `base64`, `sha2`, `zip`, `quick-xml`, `wasm-bindgen` etc.); all are AGPL-compatible (MIT/Apache-2.0/BSD) and must be tracked in SBOM/notices.
- OOXML/XML semantics still require careful limits and lossless token handling on top of `zip`/`quick-xml`; using a parser crate does not weaken F0/F1 guarantees.
- Reviewers should reject new hand-rolled JSON/SHA/Base64 parsers and new duplicate helpers when an approved basic crate or existing owner helper exists.

## Alternatives considered

- **Hand-roll all plumbing (initial approach):** rejected; high maintenance/bug surface with no product benefit.
- **Adopt full spreadsheet engines (Formualizer/IronCalc/OpenCalc/Elixcee/WolfXL):** still rejected by ADR-0013; they conflict with lossless/graph/runtime/VBA/performance requirements and ownership goals.
- **Derive serde on all core domain types directly:** rejected for now; keeps wire schema decoupled from internal layout and avoids serde features leaking into core. Revisit only if conversion boilerplate becomes material.
