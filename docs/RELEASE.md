# Release, dry-run, provenance, and rollback procedure

**Status:** 1.0 release; workspace publish metadata is enabled for publishable crates (internal `teburu-bench`, `teburu-webservice`, and `xtask` remain `publish = false`). Publishing remains opt-in via repository variables/credentials (see [GOVERNANCE.md](GOVERNANCE.md)). This document defines the release process, required artifacts, dry-run checks, and rollback policy. Automation lives in `.github/workflows/release.yml` (release/SBOM/crates/GitHub release), `.github/workflows/npm-release.yml` (npm package provenance/smoke), and `.github/workflows/nightly.yml` (nightly hardening runs), with deterministic helpers in `scripts/release_artifacts.py`.

## Implemented automation

- **`scripts/release_artifacts.py`** (stdlib only): `check` verifies workspace/npm version alignment, tag alignment (`vX.Y.Z`), AGPL license metadata/files, repository/source-offer URLs, and crate manifest metadata; `sbom` generates a deterministic CycloneDX 1.5 JSON SBOM from `cargo metadata --locked`; `source-offer` writes the AGPL §13 source-offer/notices artifact; `checksums` writes SHA-256 checksums; `all` runs check plus all artifacts into `dist/`.
- **`.github/workflows/release.yml`**: triggers on `v*` tags and `workflow_dispatch` (`dry_run` defaults to **true**). `verify` runs alignment, fmt, clippy, nextest, doctests, xtask/VBA/wild-corpus gates, ordered `cargo publish --dry-run --workspace`, docs.rs-style `cargo doc`, and `cargo-deny`; `artifacts` builds the WASM/npm package, source archive, npm tarball, SBOM, source-offer/notices, and `SHA256SUMS`, then attests build provenance and uploads `release-artifacts`. Non-dry-run tag runs create a GitHub release with those assets; crate/npm publish jobs are opt-in via repository variables `TEBURU_ENABLE_CRATE_PUBLISH`/`TEBURU_ENABLE_NPM_PUBLISH` plus `CARGO_REGISTRY_TOKEN`/`NPM_TOKEN` secrets (or trusted-publishing OIDC) and run the ordered publish loop only when enabled.
- **`.github/workflows/npm-release.yml`**: triggers on `v*` tags and `workflow_dispatch` (`dry_run` defaults to **true**). Builds/typechecks/tests/packs `@teburu/wasm`, generates SBOM/checksums/AGPL artifacts, attests provenance, uploads `npm-release-artifacts`, and (non-dry-run + opt-in) publishes the tarball with `--provenance --access public`, then runs `packages/teburu-wasm/scripts/registry-smoke.ts` with Bun against the registry. Build/test/pack/typecheck tooling uses Bun 1.4.5; the npm CLI is retained only for `npm publish --provenance` because Bun 1.4.5 cannot generate npm provenance yet. Enable npm trusted publishing/OIDC (or `NPM_TOKEN` with provenance permissions) before setting the publish variable.
- **`.github/workflows/nightly.yml`**: scheduled/daily fuzz/property/limit smoke, coverage-guided `cargo-fuzz` campaigns (`fuzz/` targets seeded from synthetic + screened wild-corpus fixtures via `scripts/seed_fuzz_corpus.sh`), Miri on safe core/formula/runtime/VBA crates, ASan + overflow-check job on native crate tests, full benchmark regression (`xtask bench --full --check`), synthetic conformance + wild-corpus validators, and dependency/security audits. UBSan is not exposed by rustc nightly; overflow checks, Miri, and typed limit tests cover that gap (documented in `docs/THREAT-MODEL.md` and `docs/RESOURCE-LIMITS.md`).
- **Artifacts:** `release-artifacts` and `npm-release-artifacts` include `teburu-wasm-<version>.tgz`, `teburu-<version>-source.tar.gz` (release workflow), `sbom.cdx.json`, `SOURCE-OFFER.md`, `LICENSE`, `LICENSE.npm`, and `SHA256SUMS`; attestations are created with `actions/attest-build-provenance` (`id-token: write`, `attestations: write`).
- **Publish metadata (1.0):** root `Cargo.toml` has `publish = true`; `teburu-bench`, `teburu-webservice`, and `xtask` set `publish = false`. `cargo publish --dry-run --workspace --locked` packages and verifies every publishable crate in dependency order without uploading. The release workflow's publish jobs remain opt-in via the repository variables/secrets above; dry-run mode builds, verifies, and attests all artifacts without publishing. Runtime/coverage docs (`crates/teburu-vba/data/` inventories/dashboards and `crates/teburu/RUST-EMBEDDING.md`) live inside their crates so published `.crate` packages compile and build docs.
- **Deferred Excel/VBA acceptance (residual risk):** real desktop Excel/VBA acceptance remains **unexecuted** in CI and release dry-runs. `docs/EXCEL-ACCEPTANCE.md` and `docs/vba/excel-acceptance-vba.md` hold the synthetic + selected-wild checklists; optional Office.js/COM harnesses (`scripts/office-js/open_and_check.ts`, `scripts/com/open_and_check.ps1`) are checked in but not CI-gating; the machine-readable pack keeps every case `executed: false`/`excel_validated: false`, and parity/residual-risk entries remain open in `docs/UNVERIFIED-PARITY.md`. Release notes must repeat this disclosure until a real Excel environment records reviewed evidence.

## Versioning and tags

- Workspace crates share `[workspace.package] version`; npm `@teburu/wasm` version stays aligned with crate version; changelog and schema versions (`graph-v1`, `bundle-v1`, `runtime-v1`, `vba-v1`) are updated together.
- Release tags use `vX.Y.Z` on a signed/verified commit on `main`; pre-1.0 releases use `v0.x.y` with migration notes in [CHANGELOG.md](../CHANGELOG.md).
- `Cargo.toml` package metadata includes repository, license (`AGPL-3.0-or-later`), description, keywords/categories, and docs.rs metadata (`all-features`, `docsrs` cfg where applicable). npm package metadata includes license, repository, exports map, types, files allowlist, `sideEffects: false`, and source/source-offer links.

## Required verification before any publish

1. **CI green** on the release commit (`fmt`, clippy `-D warnings`, workspace nextest on Linux/macOS/Windows, MSRV 1.89, docs, cargo-deny/AGPL, coverage, wasm32 check, functions/VBA inventory checks, wasm-package job).
2. **API/semver:** public API snapshots (`cargo public-api`) and `cargo-semver-checks` against the previous release baseline; TypeScript declarations compile-checked; schema version/migration compatibility checked.
3. **Tests/doctests:** `cargo nextest run --workspace --all-features --profile ci --locked`, `cargo test --workspace --all-features --doc --locked`, Bun/WASM smoke/worker/pack/bundler tests, and browser e2e where available.
4. **Performance/limits:** benchmark report vs budgets in [PERFORMANCE.md](PERFORMANCE.md); resource-limit torture evidence in [RESOURCE-LIMITS.md](RESOURCE-LIMITS.md); fuzz/Miri/ASan/nightly results; no unresolved P0/P1 security issues.
5. **AGPL/compliance:** `LICENSE`, notices/attribution, dependency license audit (`cargo deny check bans licenses sources advisories`), SBOM generated (e.g. `cargo cyclonedx`/`syft` or equivalent), npm package includes license/source links, example webservice source-offer URL points to `https://github.com/icepuma/teburu-dev`.
6. **Artifacts and checksums:** built WASM speed/size packs, npm tarball (`bun pm pack`), crate `.crate` files, source archive, SBOM, checksums, and attestations/provenance generated from the same commit; reproducible-build verification for WASM (`bun run build` twice/compare hashes where toolchain pin allows).

## Dry-run procedure (no publishing)

```bash
# Workspace gates
cargo nextest run --workspace --all-features --profile ci --locked
cargo test --workspace --all-features --doc --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo fmt --all -- --check
cargo deny check bans licenses sources advisories
cargo run --locked --package xtask -- deps check
cargo run --locked --package xtask -- functions check
cargo run --locked --package teburu-vba --bin vba-inventory -- check

# WASM/npm dry-run (Bun 1.4.5; verify includes pack/bundler/reproducible-build checks)
(cd packages/teburu-wasm && bun install --frozen-lockfile && bun run build && bun run verify)
# Browser e2e (requires Chrome/Playwright Chromium installed locally/CI):
(cd packages/teburu-wasm && bun run test:e2e)

# Deterministic release artifacts (no publish/network):
python3 scripts/release_artifacts.py check
python3 scripts/release_artifacts.py all --output-dir dist

# Packaging dry-runs (all publishable crates in dependency order; no upload)
cargo publish --dry-run --workspace --locked
(cd packages/teburu-wasm && bun pm pack --dry-run)

# Docs.rs-style rustdoc build (stable CI equivalent uses -D warnings)
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked
# Verify checksums/tarball contents; unpack tarball and run ESM smoke.
```

GitHub workflow dispatch: run **Release** and/or **npm Release** with `dry_run=true` (default) to exercise the full build/verify/attest pipeline without publishing. When ready to publish, set the tag `vX.Y.Z` matching the workspace/npm version and enable the relevant repository variable(s) (`TEBURU_ENABLE_CRATE_PUBLISH`, `TEBURU_ENABLE_NPM_PUBLISH`) plus registry credentials; a `v*` tag push triggers both workflows.

Release dry-run must succeed with **zero** publish commands executed; any skipped check (e.g. missing browser) is recorded in release notes as unexecuted.

## Publish order

1. Tag/commit freeze; run dry-run on the exact commit; record artifact hashes.
2. Publish workspace crates in dependency order (`teburu-core`, `teburu-formula`, `teburu-graph`, `teburu-calc`, `teburu-functions`, `teburu-runtime`, `teburu-vba`, `teburu-wire`, `teburu-ooxml`, `teburu-testkit`, `teburu`, `teburu-cli`, `teburu-wasm`) using trusted publishing/OIDC where available; verify each appears and docs.rs builds.
3. Publish npm `@teburu/wasm` with provenance (`npm publish --provenance`, since Bun 1.4.5 cannot generate provenance yet), aligned version, and license/source metadata; smoke install from the registry with Bun.
4. Publish GitHub release with changelog, SBOM, checksums, attestations, AGPL notices/source offer, and deferred acceptance/parity disclosures; verify clean-environment install.

## Yank / rollback procedure

- **Crate/npm bad release:** yank the affected crate version(s) (`cargo yank --version X.Y.Z <crate>`; `npm unpublish`/`npm deprecate` preferred over unpublish where policy permits) and publish a patch release with the fix. Never mutate/delete published git tags; document the reason in CHANGELOG and release notes.
- **Pre-1.0 breaking issue:** mark bad version yanked/deprecated, publish next `0.x.y` with migration notes; keep previous good version installable.
- **WASM/npm package corruption:** deprecate/unpublish tarball if within registry policy, rebuild from tagged source, verify checksums/provenance/smoke, publish patch.
- **Source-offer/compliance issue:** keep `docs/GOVERNANCE.md`/ADRs and example wrappers consistent with AGPL §13; restore source availability immediately and publish corrected notices/artifacts.
- **Security incident:** follow [SECURITY.md](../SECURITY.md), private advisory/coordinated disclosure, yank compromised versions, publish patched release, notify users via GitHub release/security advisory.

## Post-release checks

- Verify install from crates.io/npm in a clean environment; docs.rs build; browser demo/Worker smoke; checksums match recorded artifacts; changelog/tags/version alignment; no unpublished/missing crate in dependency graph; rollback plan recorded in release notes.
