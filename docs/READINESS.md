# 1.0 release readiness audit (M12-14)

**Date:** 2026-12-15 · **Auditor:** repository maintainer agent ·
**Scope:** every exit gate G0–G11 in [docs/plan/CHECKLIST.md](plan/CHECKLIST.md),
release dry-run prerequisites (M12-15), and explicit owner waivers for any
documented deviation.

The first release is 0.1.0. The 1.0 references below record the earlier readiness assessment. No 1.0.0 release was published. The
[release PR workflow](RELEASE.md) replaces the manual and tag builds.
The [0.1.0 release](https://github.com/icepuma/teburu-dev/releases/tag/v0.1.0)
and [crates.io publication](https://github.com/icepuma/teburu-dev/actions/runs/49672924700)
completed. All 13 crates now require [trusted publishing](RELEASE.md#trusted-publishing)
for new versions. The first upload through that configuration is still pending.

## Local release rehearsal on 2026-12-17

The working tree used version 0.2.0. No tag, release PR, registry upload or
publication occurred. These local files include uncommitted changes. The
source offer identifies the base commit. Use the [release PR workflow](RELEASE.md)
to create a clean, revision-matched set before distribution.

- `cargo run --locked -p xtask -- ci` passed, including 2,389 tests with no
  skips and nine workbook round trips. The public API snapshot matched.
  The semver script completed against v0.1.0. Its major-change classification
  skips compatibility lints for the 0.2.0 version change.
- Rust 1.89.0 checked all targets and features. The dependency audit and
  29 release script tests passed. The version, license and tag checks passed.
- `cargo publish --dry-run --workspace --locked --allow-dirty` built and
  verified all 13 crate archives in a separate target directory. The registry
  check found all 13 uploads pending. The macOS ARM64 CLI passed its extracted
  archive checks for version, calculation, emission and ZIP bundle restoration.
- The npm tarball passed the unpacked ESM test. The browser, Worker, bundler,
  reproducibility, size and timing checks passed. See the [measurements](benchmarks/REPORT.md#scale-checks).
- All 20 local SHA-256 checks passed. The files included 13 crates, one CLI
  archive, an npm tarball, a working-tree source archive, a 128-component
  CycloneDX SBOM, two licenses and the source offer.
- The remaining five native CLI targets, PR artifact identity, attestations,
  trusted uploads and clean installs from public registries need separate
  release evidence. M12-16 and G12-03 stay open. The original audit and
  waivers below are historical.

## Local performance checks after the rehearsal

On 2026-12-17 the updated graph and ZIP implementation passed
`cargo run --locked -p xtask -- ci` with 2,392 tests, no skips and nine
round trips. An earlier NDJSON import timing check failed while other builds
ran. The repeat passed with the same threshold. The WASM package passed
`bun run ci`, `bun run test:e2e` and `bun run bench:browser -- --check`.
The [scale checks](benchmarks/REPORT.md#scale-checks) meet the graph time
limit with packed records on both workbooks. Owned property maps still
exceed the time limit. Core WASM still exceeds the raw size limit. The earlier rehearsal files
and checksums predate these changes. The five other native targets remain
unverified for this working tree.

## Gate evidence matrix

| Gate | Status | Evidence |
|---|---|---|
| **G0-01** scope contracts confirmed | Met | `docs/plan/README.md` §7, `docs/PRODUCT.md`, `docs/FIDELITY.md`, `docs/GOVERNANCE.md`, ADRs 0001–0026 |
| **G0-02** spikes prove feasibility | Met | `docs/benchmarks/REPORT.md`, `docs/WILD-CORPUS-HOWTO.md`, conformance/stress suites, spike evidence in `docs/plan/CHECKLIST.md` (`M0-15`–`M0-26`) |
| **G0-03** ADRs/budgets/baselines | Met | `docs/adr/README.md` (0001–0026 accepted), `docs/PERFORMANCE.md`, `docs/plan/PRIOR-ART.md`, `docs/plan/README.md` §7 |
| **G0-04** verification/provenance/deferred-Excel policy | Met | ADR-0006/0010, `fixtures/wild/demo-set-1/manifest.json` + README, `docs/EXCEL-ACCEPTANCE.md`, `docs/WILD-CORPUS-HOWTO.md` |
| **G1-01** required CI green with all gates | Met | CI run `49604411584` on `e20a5e6` (Linux/macOS/Windows nextest, doctests, clippy, docs, deny/AGPL, coverage, MSRV 1.89, feature powerset, wasm32/package/e2e, bench smoke, public API/semver, fixtures) |
| **G1-02** release dry-run without publishing; AGPL/notices/pins | Met | `docs/RELEASE.md`, `.github/workflows/release.yml`/`npm-release.yml` dry-run default, `scripts/release_artifacts.py all` deterministic SBOM/source-offer/checksums, ordered `cargo publish --dry-run --workspace`, pinned action SHAs (see M12-15 dry-run evidence below) |
| **G1-03** governance/parity/baseline/plan-update exercised | Met | `docs/adr/README.md`, `docs/GOVERNANCE.md`, `docs/UNVERIFIED-PARITY.md`, `docs/benchmarks/REPORT.md`, `docs/plan/CHECKLIST.md` |
| **G2-01** graph/bundle schema normative + deterministic | Met | `docs/schema/graph-v1.md`, `docs/schema/bundle-v1.md`, `docs/schema/bundle-export-import.schema.json`, `teburu-wire` bundle tests/goldens |
| **G2-02** byte-deterministic JSON/NDJSON/ZIP; fuzz/property; no DB | Met | `crates/teburu-wire/tests/{bundle,json,ndjson}.rs`, `crates/teburu/tests/codec_properties.rs`, fuzz targets, dependency review/no DB adapters |
| **G2-03** traversal/dynamic/provenance/graph-only/fail-closed | Met | `teburu-graph` tests, `docs/schema/bundle-v1.md`, `docs/schema/graph-v1.md`, graph-only read-only tests |
| **G3-01** synthetic/wild import or typed fail-closed; no macro auto-run | Met | `docs/STRESS.md` (99 packages: 83 imported/16 typed fail-closed; wild macros parse-only), `crates/teburu/tests/stress_campaign.rs`, `docs/CONFORMANCE.md` |
| **G3-02** F0 byte-identical; untouched metadata preserved; validators | Met | `crates/teburu-ooxml` F0/F1 tests, `crates/teburu-ooxml/tests/matrix_conformance.rs`, `docs/FIDELITY.md` |
| **G3-03** VBA read-only; round-trip/deferred acceptance recorded | Met | `crates/teburu-vba` read-only tests, `docs/STRESS.md`, `docs/EXCEL-ACCEPTANCE.md`, `docs/vba/excel-acceptance-vba.md`, `docs/UNVERIFIED-PARITY.md` |
| **G4-01** parse/bind or explicit opaque diagnostic | Met | `crates/teburu-formula/tests`, `crates/teburu-calc` binder tests, `docs/functions/PARITY-NOTES.md` |
| **G4-02** dependency/shared translation fixtures + fuzz/property | Met | `crates/teburu-calc` dependency/shared-formula tests, `crates/teburu-formula/tests/fuzz_no_panic.rs`, fuzz targets |
| **G4-03** bound IR/R1C1/policies documented | Met | `docs/functions/FORMAT-ENGINE.md`, `docs/functions/PARITY-NOTES.md`, ADR-0016, `docs/adr/README.md` |
| **G5-01** engine dependency/incremental/dynamic/spill/lambda/cycle/limit suites | Met | `crates/teburu-functions/tests/{engine,spills,dynamic,incremental,iterative,graph_overlay}.rs` (workspace nextest green) |
| **G5-02** pilot/semantic kernels conformance + parity register | Met | `docs/CONFORMANCE.md`, `crates/teburu-functions/tests`, `docs/UNVERIFIED-PARITY.md` |
| **G5-03** function ABI/registry/authoring docs | Met | `docs/functions/AUTHORING.md`, `docs/functions/README.md`, `teburu-calc` registry tests |
| **G6-01** 100% baseline accounted; CI gate | Met | `docs/functions/dashboard.md`, `inventory.json` (526 entries, 0 not-started), `xtask functions check` CI |
| **G6-02** spec-derived fixtures/edge/error/array/locale tests | Met | `crates/teburu-functions/tests`, `docs/CONFORMANCE.md`, `docs/functions/PARITY-NOTES.md` |
| **G6-03** coverage dashboard/custom-function/refresh docs + parity register | Met | `docs/functions/dashboard.md`, `docs/functions/AUTHORING.md`, `docs/functions/README.md`, `docs/UNVERIFIED-PARITY.md` |
| **G7-01** full bundle lossless; JSON/NDJSON/ZIP logical identity; graph-only | Met | `crates/teburu-wire/tests/bundle.rs`, `crates/teburu/tests/bundle_lossless.rs`, `codec_properties.rs`, `docs/schema/bundle-v1.md` |
| **G7-02** graph incremental consistency; corrupt/newer fail closed; no DB | Met | `teburu-graph` tests, `teburu-wire` fail-closed tests, fuzz targets, dependency review |
| **G7-03** export/import schema/docs/benchmarks/limits | Met (waiver W1) | `docs/schema/bundle-v1.md`, `bundle-export-import.schema.json`, `docs/benchmarks/REPORT.md`, `docs/PERFORMANCE.md`; 1–5 MB/10 MB scale follow-up under W1 |
| **G8-01** edited synthetic/wild acceptance/preservation/reimport; deferred Excel recorded | Met | `teburu-ooxml`/`teburu` mutation tests, `docs/STRESS.md`, `docs/EXCEL-ACCEPTANCE.md`, `docs/UNVERIFIED-PARITY.md` |
| **G8-02** F0 byte-identical; modes/guardrails/transactional; VBA read-only | Met | `docs/FIDELITY.md`, `crates/teburu-ooxml`/`teburu-core`/`teburu-vba` tests |
| **G8-03** fidelity report/acceptance evidence linked | Met | `docs/FIDELITY.md`, `docs/RELEASE-NOTES-0.1.0.md`, `docs/EXCEL-ACCEPTANCE.md` |
| **G9-01** runtime typed inputs/outputs/batch/recalc/spill/reset/freshness | Met | `docs/RUNTIME.md`, `crates/teburu-runtime/tests`, `crates/teburu/tests/runtime_facade.rs` |
| **G9-02** validation/lints/root-cause attribution | Met | `docs/RUNTIME.md`, `crates/teburu-runtime/tests`, `docs/ERROR-CODES.md` |
| **G9-03** incremental==full; fuzz/bench; Rust API/docs; TS contract | Met (waiver W1) | `teburu-calc`/runtime tests, `docs/benchmarks/REPORT.md`, `docs/API.md`, `crates/teburu/RUST-EMBEDDING.md`, `packages/teburu-wasm/index.d.ts` |
| **G9-04** every input kind typed API; suspend/resume; no blocking UI | Met | `docs/RUNTIME.md`, `crates/teburu-runtime` request/protocol tests, `crates/teburu/tests`, WASM runtime tests |
| **G10-01** VBA fixtures parse safely; fuzz; typed errors; protected password | Met | `crates/teburu-vba` tests, fuzz targets, `docs/vba/diagnostics.md`, `docs/vba/capabilities-security.md` |
| **G10-02** V1 interpreter/runtime semantic suite/limits/sandbox | Met | `crates/teburu-vba` tests, `docs/CONFORMANCE.md`, `docs/vba/runtime-library-coverage.md` |
| **G10-03** V2/V3 object-model/events/forms/invocation end-to-end | Met | `crates/teburu/tests/vba_runtime_integration.rs`, `docs/vba/`, `docs/VBA.md` |
| **G10-04** VBA inventories 100% accounted; CI gate; parity recorded | Met | `crates/teburu-vba/data/*-inventory.json`/dashboards, `vba-inventory check`, `docs/UNVERIFIED-PARITY.md` |
| **G10-05** all VBA inputs/capabilities typed; resume parity | Met | `docs/VBA.md`, `docs/vba/forms-inputs-messages.md`, `docs/vba/capabilities-security.md`, integration tests |
| **G10-06** VFS/network/environment/clipboard/UI/host-object confinement | Met | `docs/vba/capabilities-security.md`, `docs/THREAT-MODEL.md`, VBA capability/security tests |
| **G10-07** security/trust docs/tests/budgets/generated docs/deferred pack | Met | `docs/THREAT-MODEL.md`, `SECURITY.md`, `docs/VBA.md`/`docs/vba/`, `docs/benchmarks/REPORT.md`, `docs/vba/excel-acceptance-vba.md` |
| **G11-01** clean-env browser demos from packed npm; e2e; webservice builds/tests | Met | CI `wasm-package` job (pack-smoke, bundler-smoke, Playwright e2e, wasm-pack Node tests), `crates/teburu-webservice/tests/smoke.rs` |
| **G11-02** native/WASM golden outputs/diagnostics/transcripts/bytes/macro parity | Met (waiver W1) | parity/golden tests, `docs/WASM.md`, `docs/CONFORMANCE.md`, `docs/benchmarks/REPORT.md` |
| **G11-03** embedding/WASM/runtime/VBA/export docs + AGPL npm release dry-run | Met | `crates/teburu/RUST-EMBEDDING.md`, `docs/WASM.md`, `docs/RUNTIME.md`, `docs/VBA.md`, `docs/schema/`, `docs/RELEASE.md`, npm-release dry-run `49600976192` |


## M12-15 release dry-run evidence (2026-12-15)

All commands below ran on the 1.0.0 release tree without publishing:

- **Version/tag alignment:** `python3 scripts/release_artifacts.py check --tag v1.0.0` passed
  (workspace/npm 1.0.0, AGPL-3.0-or-later, repository/source-offer URLs).
- **Ordered crate publish dry-run:** `cargo publish --dry-run --workspace --locked`
  packaged and verified all 13 publishable crates in dependency order
  (`teburu-core`, `teburu-formula`, `teburu-graph`, `teburu-calc`,
  `teburu-functions`, `teburu-runtime`, `teburu-vba`, `teburu-wire`,
  `teburu-ooxml`, `teburu-testkit`, `teburu`, `teburu-cli`, `teburu-wasm`)
  with no uploads; internal `teburu-bench`, `teburu-webservice`, and `xtask`
  stay `publish = false`. Packaged crates compile because the VBA coverage
  inventories/dashboards and native embedding guide are crate-local.
- **WASM/npm artifacts:** `bun run ci` in `packages/teburu-wasm` builds all
  feature packs, typechecks, runs smoke/worker/pack/bundler tests, and runs
  `bun run test:repro` (two clean `bun run build` passes with identical
  `pkg/teburu_wasm_bg.wasm` SHA-256 `ceab6dea7777b1fdffc77ab73d72aca3be8b8ed7d39037a40573ea968f2a8f78`);
  `bun pm pack --dry-run` lists the 12 package files (3,215,668-byte tarball)
  and the tarball smoke passes; `xtask wasm size --check` passes against the
  refreshed 1.0 baseline (full raw 8,772,927 B / gzip 3,164,885 B within the
  9.2 MB/3.32 MB hard budgets).
- **SBOM/AGPL/checksums:** `python3 scripts/release_artifacts.py all
  --output-dir dist --tag v1.0.0` writes deterministic CycloneDX 1.5 SBOM (128
  components), `SOURCE-OFFER.md` with `https://github.com/icepuma/teburu-dev`,
  `LICENSE` / `LICENSE.npm`, and `SHA256SUMS`; the same dry-run assembled
  `teburu-1.0.0-source.tar.gz` (4.4 MB) and `teburu-wasm-1.0.0.tgz` (3.1 MB),
  and `shasum -a 256 -c SHA256SUMS` verified all six checksums. The example
  webservice source-offer URL in its README and library is also checked by
  `release_artifacts.py check`.
- **Docs.rs build:** `RUSTDOCFLAGS="--cfg docsrs -D warnings" cargo +nightly doc
  --workspace --all-features --no-deps --locked` passed with docs.rs metadata
  (`all-features`, `docsrs` cfg) and `-D warnings`.
- **CI release dry-run:** Release workflow run `49600970799` and npm Release
  workflow run `49600976192` on commit `8bb65b6` passed with `dry_run=true`
  (release verification including ordered crate publish dry-run and docs.rs
  build, artifact/npm/SBOM/checksums/source-offer assembly, provenance
  attestations, and publish jobs skipped). Those runs predate the release PR workflow.

**M12-16 publication status:** The 0.1.0 release does not complete the 1.0
publication and verification tasks. See the [release checklist](plan/CHECKLIST.md#m123-release-readiness-and-launch).

## Waivers and residual risk

| ID | Deviation / residual risk | Owner | Disposition |
|---|---|---|---|
| **W1** | Documented performance deviations in `docs/benchmarks/REPORT.md`/`docs/PERFORMANCE.md`: projected ~142 ms/100k simple-formula full recalc vs ≤100 ms SLO; property graph build ~2.5 MiB/s and large dense import ~7.3 MiB/s vs 10 MB/s SLO; 1–5 MB workbook / 10 MB bundle-ZIP scale workloads and local prior-art baselines remain follow-ups (the benchmark report now includes an explicit external prior-art context table with comparability caveats); WASM core/full packs exceed original aspirational size targets but meet enforced hard budgets and regression gates. | `@icepuma` (repository owner) | Accepted for 1.0 on 2026-12-15 as explicit release waiver; follow-ups tracked in `docs/ROADMAP.md` and M6-19/M12-08. |
| **W2** | Real desktop Excel/VBA acceptance remains unexecuted/unverified; all acceptance-pack cases stay `executed: false`/`excel_validated: false`; parity-register items remain open. No Teburu output is labeled Excel-validated. | `@icepuma` (repository owner) | Accepted residual risk recorded in `docs/UNVERIFIED-PARITY.md#owner-risk-acceptance-10` (2026-12-15); disclosure repeated in `docs/RELEASE-NOTES-0.1.0.md`. |
| **W3** | Registry publication requires owner configuration. | `@icepuma` (repository owner) | All 13 crates require trusted publishing. Verify the first trusted upload on the next release. npm publication has separate credentials and controls. |

## Readiness conclusion

All G0–G11 gates are met with evidence above, with explicit owner-accepted
waivers W1–W3. No unresolved P0/P1 defects, security findings, or schema/API
blockers are open. Release dry-run artifacts and M12-15/M12-16 status are
recorded in [RELEASE.md](RELEASE.md) and [RELEASE-NOTES-0.1.0.md](RELEASE-NOTES-0.1.0.md).
