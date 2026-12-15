# Release, dry-run, provenance, and rollback procedure

**Status:** pre-1.0; publishing is intentionally disabled/later (see [GOVERNANCE.md](GOVERNANCE.md)). This document defines the release process, required artifacts, dry-run checks, and rollback policy to be automated in the release workflow.

## Versioning and tags

- Workspace crates share `[workspace.package] version`; npm `@teburu/wasm` version stays aligned with crate version; changelog and schema versions (`graph-v1`, `bundle-v1`, `runtime-v1`, `vba-v1`) are updated together.
- Release tags use `vX.Y.Z` on a signed/verified commit on `main`; pre-1.0 releases use `v0.x.y` with migration notes in [CHANGELOG.md](../CHANGELOG.md).
- `Cargo.toml` package metadata includes repository, license (`AGPL-3.0-or-later`), description, keywords/categories, and docs.rs metadata (`all-features`, `docsrs` cfg where applicable). npm package metadata includes license, repository, exports map, types, files allowlist, `sideEffects: false`, and source/source-offer links.

## Required verification before any publish

1. **CI green** on the release commit (`fmt`, clippy `-D warnings`, workspace nextest on Linux/macOS/Windows, MSRV 1.89, docs, cargo-deny/AGPL, coverage, wasm32 check, functions/VBA inventory checks, wasm-package job).
2. **API/semver:** public API snapshots (`cargo public-api`) and `cargo-semver-checks` against the previous release baseline; TypeScript declarations compile-checked; schema version/migration compatibility checked.
3. **Tests/doctests:** `cargo nextest run --workspace --all-features --profile ci --locked`, `cargo test --workspace --all-features --doc --locked`, Node/WASM smoke/worker/pack/bundler tests, and browser e2e where available.
4. **Performance/limits:** benchmark report vs budgets in [PERFORMANCE.md](PERFORMANCE.md); fuzz/Miri/nightly results; no unresolved P0/P1 security issues.
5. **AGPL/compliance:** `LICENSE`, notices/attribution, dependency license audit (`cargo deny check bans licenses sources advisories`), SBOM generated (e.g. `cargo cyclonedx`/`syft` or equivalent), npm package includes license/source links, example webservice source-offer URL points to `https://github.com/icepuma/teburu-dev`.
6. **Artifacts and checksums:** built WASM speed/size packs, npm tarball (`npm pack`), crate `.crate` files, source archive, SBOM, checksums, and attestations/provenance generated from the same commit; reproducible-build verification for WASM (`npm run build` twice/compare hashes where toolchain pin allows).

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

# WASM/npm dry-run
(cd packages/teburu-wasm && npm ci && npm run build && npm run typecheck && npm test \
  && npm run test:pack && npm run test:bundler)
# Browser e2e (requires Chrome/Playwright installed locally/CI):
(cd packages/teburu-wasm && npm run test:e2e)

# Packaging dry-runs (once publish metadata is enabled for the release branch)
cargo publish --dry-run --locked -p teburu-core   # in dependency order for all crates
npm pack --dry-run --workspace @teburu/wasm
# Verify checksums/tarball contents; unpack tarball and run ESM smoke.
```

Release dry-run must succeed with **zero** publish commands executed; any skipped check (e.g. missing browser) is recorded in release notes as unexecuted.

## Publish order

1. Tag/commit freeze; run dry-run on the exact commit; record artifact hashes.
2. Publish workspace crates in dependency order (core, formula, graph, calc, functions, runtime, vba, ooxml, wire, teburu, cli, wasm, testkit as applicable) using trusted publishing/OIDC where available; verify each appears and docs.rs builds.
3. Publish npm `@teburu/wasm` with provenance (`npm publish --provenance`), aligned version, and license/source metadata; smoke install from the registry.
4. Publish GitHub release with changelog, SBOM, checksums, attestations, AGPL notices/source offer, and deferred acceptance/parity disclosures; verify clean-environment install.

## Yank / rollback procedure

- **Crate/npm bad release:** yank the affected crate version(s) (`cargo yank --version X.Y.Z <crate>`; `npm unpublish`/`npm deprecate` preferred over unpublish where policy permits) and publish a patch release with the fix. Never mutate/delete published git tags; document the reason in CHANGELOG and release notes.
- **Pre-1.0 breaking issue:** mark bad version yanked/deprecated, publish next `0.x.y` with migration notes; keep previous good version installable.
- **WASM/npm package corruption:** deprecate/unpublish tarball if within registry policy, rebuild from tagged source, verify checksums/provenance/smoke, publish patch.
- **Source-offer/compliance issue:** keep `docs/GOVERNANCE.md`/ADRs and example wrappers consistent with AGPL §13; restore source availability immediately and publish corrected notices/artifacts.
- **Security incident:** follow [SECURITY.md](../SECURITY.md), private advisory/coordinated disclosure, yank compromised versions, publish patched release, notify users via GitHub release/security advisory.

## Post-release checks

- Verify install from crates.io/npm in a clean environment; docs.rs build; browser demo/Worker smoke; checksums match recorded artifacts; changelog/tags/version alignment; no unpublished/missing crate in dependency graph; rollback plan recorded in release notes.
