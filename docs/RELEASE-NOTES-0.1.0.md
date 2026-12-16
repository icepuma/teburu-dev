# Teburu 0.1.0 release notes

**Status:** 0.1.0 release notes (2026-12-15). The [release workflow](RELEASE.md)
creates the tag and publishes the tested files on merge. npm is optional.
All 13 crates are available on crates.io at version 0.1.0. The earlier dry run,
artifacts, SBOM, source offer, checksums, and explicit residual-risk waivers are
recorded in [docs/READINESS.md](READINESS.md).

Teburu is in initial development. Public APIs can change during 0.x.
The stable compatibility policy starts with 1.0.0.

## License and source availability

Teburu is licensed under **AGPL-3.0-or-later**. The corresponding source is
available at <https://github.com/icepuma/teburu-dev>; network-service operators
must offer the Corresponding Source for the deployed revision under AGPL §13
(see [docs/GOVERNANCE.md](GOVERNANCE.md) and the example webservice source-offer
endpoint). Cargo workspace/crate metadata and the `@teburu/wasm` npm package
carry `AGPL-3.0-or-later` and the repository URL; release artifacts include
`LICENSE`, notices/source-offer material, SBOM, and checksums.

## Highlights

- Native Rust runtime and browser TypeScript/WASM facade for lossless OOXML
  import/graph/evaluation/emission, deterministic typed bindings, resumable
  input/capability workflows, and full V1–V3 sandboxed VBA runtime layers.
- 526-entry Microsoft worksheet-function inventory reconciled with
  implementation/parity/capability states; number-format engine; dynamic
  arrays/spills, incremental calculation, iterative calculation, and formula
  trace/error analysis.
- Lossless `WorkbookBundle` export/import as canonical JSON, NDJSON+blobs, and
  deterministic ZIP, with graph-only read-only projection and content-addressed
  blobs. No database/storage adapters are included.
- Native `teburu` CLI and example-only HTTP/1.1 webservice wrapper with AGPL
  source-offer endpoints.
- Versioned fail-closed wire schemas (`bundle-v1`, `graph-v1`, `runtime-v1`,
  `vba-v1`), draft 2020-12 JSON Schemas with TypeScript codegen, checked-in
  public API snapshot, feature-powerset builds, dependency review, and
  Cargo/npm AGPL metadata gates.

## Pre-1.0 migration notes

- **MSRV:** Rust **1.89** (toolchain pin 1.100.1; CI checks 1.89). Earlier 1.88
  draft notes are obsolete.
- **Schemas:** persisted bundles/manifests/sessions remain `*.v1`; decode is
  fail-closed for unknown fields/newer versions and migration hooks are
  explicit. Re-export persisted data through current codecs when upgrading.
- **Public errors:** `FacadeError`, `RuntimeError`, `ConversionError`, and
  `VbaError` are `#[non_exhaustive]`; downstream matches need a wildcard arm.
  See [docs/API.md](API.md) and [docs/MIGRATION.md](MIGRATION.md).
- **WASM/TypeScript:** `Workbook`/`WorkbookRuntime`/`VbaProject`/`VbaSession`
  handles require explicit `free()` or `using`; TypeScript DTO declarations for
  manifests/input requests/bundles are generated from JSON Schemas
  (`packages/teburu-wasm/schema.generated.d.ts`) and re-exported by
  `index.d.ts`.
- **Feature packs:** `teburu`/`teburu-wasm` function families are additive
  Cargo features; pairwise feature-powerset builds are CI-gated.
- **OOXML determinism:** emitted rewritten ZIP entries use deterministic Unix
  attributes/timestamps; untouched entries are raw-copied.

## Support and deprecation policy

Latest `main` and the latest published release line are supported on a
best-effort basis. After 1.0, public Rust APIs use `#[deprecated]` and
TypeScript/npm exports use `@deprecated` JSDoc with changelog/migration notes
for at least one minor release before removal. Wire schema versions are never
removed in place; additive changes follow the documented schema-family policy
or introduce `*.vN` with migration/refusal behavior. Security fixes may shorten
deprecation windows with explicit disclosure. See [SUPPORT.md](../SUPPORT.md)
and [docs/GOVERNANCE.md](GOVERNANCE.md).

## Validation disclosure

- **Synthetic conformance:** executed campaign recorded in
  [docs/CONFORMANCE.md](CONFORMANCE.md); workspace nextest suite (zero skipped
  tests), doctests, clippy/fmt/docs, function/VBA inventories, and
  native↔WASM kernel parity.
- **Wild corpus:** pinned `demo-set-1` contains 100 files across 9 upstream
  sources (2,093,248 bytes). It is used only for robustness, fail-closed, and
  round-trip/emit checks — never as a semantic oracle. Wild VBA macros are
  parsed read-only and never executed. Stress campaign results are in
  [docs/STRESS.md](STRESS.md) (99 packages: 83 imported, 16 typed fail-closed;
  all imported packages passed JSON/NDJSON/ZIP round-trips and F0 emit).
- **Fuzzing/robustness:** 13 nightly coverage-guided `cargo-fuzz` targets,
  Miri, ASan/overflow-check jobs, resource-limit tests, and deterministic
  malformed-input tests.
- **Performance:** measured report in [docs/benchmarks/REPORT.md](benchmarks/REPORT.md).
  Known performance deviations: 100k-formula full recalc projected ~142 ms vs ≤100 ms
  target; graph-build/large-dense-import throughput below the original 10 MB/s
  target; WASM size packs remain slightly over original aspirational budgets
  (tracked in `docs/WASM.md`/`wasm-sizes.json`). Lookup/criteria 50k rows and
  1M-cell sparse/dense RSS targets are met.

## Deferred Excel/VBA acceptance (unexecuted residual risk)

Real desktop Excel/VBA acceptance remains **unexecuted and unverified** in CI
and release dry-runs. All cases in the machine-readable acceptance packs remain
`executed: false` / `excel_validated: false`; see
[docs/EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md),
[docs/vba/excel-acceptance-vba.md](vba/excel-acceptance-vba.md), and the open
parity entries in [docs/UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md). This
residual risk is disclosed in release artifacts and must be repeated in any
future release notes until real Excel evidence is recorded and reviewed.

## Known limitations

- Real Excel/VBA behavioral acceptance remains deferred (above).
- OS-specific VBA calls (Win32/DLL `Declare`, arbitrary COM/ActiveX,
  shell/process/registry, UI automation) are unsupported; files, network,
  environment, clipboard, and UI interactions are sandboxed/emulated via host
  capabilities.
- Structural row/column/sheet edits (F3) and database/storage adapters are
  post-1.0/out of scope; unsupported edits fail closed.
- `no_std`, WIT, and native non-Rust FFI bindings are post-1.0/out of scope.
