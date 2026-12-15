# Release a Teburu version

## Prepare the pull request

Start with a clean, current `main` checkout. Use Python 3.11 or later and
authenticate Git and the GitHub CLI. Review the Unreleased section in
[CHANGELOG.md](../CHANGELOG.md). Run this command with the intended version.

```sh
cargo xtask release prepare 0.1.1
```

The command creates `release/v0.1.1`, updates the workspace and npm versions,
internal dependency versions, both Cargo lockfiles and the changelog. It makes
a signed-off commit, pushes the branch to origin and opens a draft PR.
You can also prepare the same files and open the PR yourself. Use a branch
named `release/vX.Y.Z` in this repository and target `main`.

**Merging the PR authorizes publication.** Require the [Teburu CI check](BRANCH-PROTECTION.md)
and verified commits on main. Keep the release PR current with main and merge
it alone in the queue. If the base changes, update the PR and wait for CI again.
A different merged tree stops publication.

## Check the candidate

The PR is the dry run. [CI](../jobs_ci.cue) selects the full test suite even
for a changelog-only release. The [release jobs](../jobs_release.cue) have
read access to repository contents. They run `cargo publish --dry-run --workspace --locked`
and check documentation. **Publication to crates.io is deferred.**

| Operating system | x64 and ARM64 targets | Format |
|---|---|---|
| Linux | `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` | tar.gz |
| macOS | `x86_64-apple-darwin`, `aarch64-apple-darwin` | tar.gz |
| Windows | `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` | zip |

Each native runner builds a locked release binary. The [CLI tests](../scripts/release_cli.py)
extract the archive, check its contents, run a calculation and verify exact
workbook bytes after emission and a bundle round trip. Each archive contains
the executable, README, AGPL license and source offer. Operating system code
signing and macOS notarization are outside this workflow.

Download `release-<PR>-<head SHA>-<tree SHA>` from the PR's CI run. It contains
the six archives, the npm tarball from the packed ESM smoke test, the source
archive, CycloneDX SBOM, source offer, licenses and SHA256SUMS. Check the files
with `sha256sum -c SHA256SUMS` from the extracted directory. Rerun CI before
merge if the artifact expires. The source offer records the tested PR merge
revision. The final commit can have a different ID with the same Git tree.

## Publish on merge

[Publish](../.github/workflows/release.yml) runs only for a merged release PR.
The [verification script](../scripts/release.py) checks the merged commit,
version, latest matching PR CI run, artifact identity, GitHub archive digest,
file list and individual checksums. Missing or different files stop the job.
It attests the verified bytes, creates the version tag at the merged commit
and attaches the files to the GitHub release. An existing tag blocks creation.
No build or pack command runs during publication.

Set `TEBURU_ENABLE_NPM_PUBLISH=true` to publish the same tarball to npm with
provenance and run the [registry test](../packages/teburu-wasm/scripts/registry-smoke.ts).
Configure npm trusted publishing for `release.yml` or provide `NPM_TOKEN`.
Keep the variable disabled for a GitHub-only release.

If publication stops before tag creation, correct the cause and retry the
failed job if the exact artifact is available. If the tree differs, prepare
a new release PR. After tag creation, inspect the tag and release before
recovery. Complete missing uploads only from the verified original files.
Never move a published tag.

Desktop Excel and VBA acceptance remains **unexecuted**. Keep this disclosure
in release notes until reviewed evidence is available. See
[unverified parity](UNVERIFIED-PARITY.md).

## Versioning and tags

The first release is `0.1.0`. Use `0.x.y` during development. Document breaking changes before each release. Start the stable semantic versioning policy at `1.0.0`.

- Workspace crates share `[workspace.package] version`; npm `@teburu/wasm` version stays aligned with crate version; changelog and schema versions (`graph-v1`, `bundle-v1`, `runtime-v1`, `vba-v1`) are updated together.
- Release tags use `vX.Y.Z` on a signed/verified commit on `main`; pre-1.0 releases use `v0.x.y` with migration notes in [CHANGELOG.md](../CHANGELOG.md).
- `Cargo.toml` package metadata includes repository, license (`AGPL-3.0-or-later`), description, keywords/categories, and docs.rs metadata (`all-features`, `docsrs` cfg where applicable). npm package metadata includes license, repository, exports map, types, files allowlist, `sideEffects: false`, and source/source-offer links.

## Required verification before any publish

1. **CI green** on the release commit (`fmt`, clippy `-D warnings`, workspace nextest on Linux/macOS/Windows, MSRV 1.89, docs, cargo-deny/AGPL, coverage, wasm32 check, functions/VBA inventory checks, wasm-package job).
2. **API/semver:** public API snapshots (`cargo public-api`) and `cargo-semver-checks` against the previous release baseline; TypeScript declarations compile-checked; schema version/migration compatibility checked.
3. **Tests/doctests:** `cargo nextest run --workspace --all-features --profile ci --locked`, `cargo test --workspace --all-features --doc --locked`, Bun/WASM smoke/worker/pack/bundler tests, and browser e2e where available.
4. **Performance/limits:** benchmark report vs budgets in [PERFORMANCE.md](PERFORMANCE.md); resource-limit torture evidence in [RESOURCE-LIMITS.md](RESOURCE-LIMITS.md); fuzz/Miri/ASan/nightly results; no unresolved P0/P1 security issues.
5. **AGPL/compliance:** `LICENSE`, notices/attribution, dependency license audit (`cargo deny check bans licenses sources advisories`), SBOM generated (e.g. `cargo cyclonedx`/`syft` or equivalent), npm package includes license/source links, example webservice source-offer URL points to `https://github.com/icepuma/teburu-dev`.
6. **Artifacts and checksums:** built WASM speed/size packs, npm tarball (`bun pm pack`), source archive, SBOM, checksums, and attestations for the verified files; reproducible-build verification for WASM (`bun run build` twice/compare hashes where toolchain pin allows).

## Optional local checks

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

## Yank / rollback procedure

- **Crate/npm bad release:** yank the affected crate version(s) (`cargo yank --version X.Y.Z <crate>`; `npm unpublish`/`npm deprecate` preferred over unpublish where policy permits) and publish a patch release with the fix. Never mutate/delete published git tags; document the reason in CHANGELOG and release notes.
- **Pre-1.0 breaking issue:** mark bad version yanked/deprecated, publish next `0.x.y` with migration notes; keep previous good version installable.
- **WASM/npm package corruption:** deprecate/unpublish tarball if within registry policy, rebuild from tagged source, verify checksums/provenance/smoke, publish patch.
- **Source-offer/compliance issue:** keep `docs/GOVERNANCE.md`/ADRs and example wrappers consistent with AGPL §13; restore source availability immediately and publish corrected notices/artifacts.
- **Security incident:** follow [SECURITY.md](../SECURITY.md), private advisory/coordinated disclosure, yank compromised versions, publish patched release, notify users via GitHub release/security advisory.

## Post-release checks

- Verify the CLI archives and any enabled npm install in a clean environment. Test the browser demo and Worker. Verify the checksums, version tag, changelog and rollback instructions.
