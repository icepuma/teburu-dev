# Contributing to Teburu

Start with the [first workbook](README.md#quick-start) and [change and test map](docs/README.md#change-and-test-map). Read the [architecture overview](docs/ARCHITECTURE.md), the [architecture and delivery plan](docs/plan/README.md), the [delivery checklist](docs/plan/CHECKLIST.md), and the [accepted ADRs](docs/adr/README.md) before proposing significant changes. Coding agents should also read [AGENTS.md](AGENTS.md).

- Repository: <https://github.com/icepuma/teburu-dev>
- License: **AGPL-3.0-or-later** (see `LICENSE`)
- By participating, you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Setup

Teburu is a Rust workspace (Rust 2024 edition, resolver 3).

- **Pinned toolchain:** Rust **1.100.1** with `rustfmt`, `clippy`, and the `wasm32-unknown-unknown` target, defined in `rust-toolchain.toml` (installed automatically by `rustup` when you run Cargo inside the repository).
- **MSRV:** Rust **1.89** (`rust-version` in `Cargo.toml`), tested separately in CI. Do not use language or library features newer than the MSRV in shipped crates. (Raised from 1.88 because latest `zip 9.9.0` requires Rust 1.89 — see ADR-0015.)
- **Python 3.11 or later** is required for release checks. Run `python3 -c "import tomllib"` to check the interpreter on your path. CI uses Python 3.12.
- **Additional tools:** [`cargo-nextest`](https://nexte.st/) for tests (doctests still run through `cargo test --doc`), **Bun 1.4.5** for the TypeScript/WASM package tooling/tests/bundling (`packages/teburu-wasm`, `bun.lock`), and optionally `cargo-deny`, `cargo-llvm-cov`, and `cargo-hack` for the CI checks.
- Dependabot provides security alerts only. Review alerts and update Cargo, Bun and GitHub Actions dependencies manually. Review the Rust toolchain pin when a new stable release lands. Record MSRV changes in the changelog. `cargo-deny` remains the required supply-chain check.

```sh
git clone https://github.com/icepuma/teburu-dev.git
cd teburu-dev
rustup show            # confirms 1.100.1 from rust-toolchain.toml
```

## Workbook viewer

The [Astro site](packages/site/) uses Vue, Panda CSS and the full local WASM package.
Bun runs the TypeScript tools, Astro, Panda CSS and tests. Install the WASM build tools below. The Cloudflare CLI requires Node 24 in CI to load its TypeScript configuration. Run these tasks at the repository root.

| Task | Result |
|---|---|
| `cuenv t site-dev` | Start the Astro development server. |
| `cuenv t site-build` | Build static assets in `packages/site/dist`. |
| `cuenv t site-check` | Check types, build, run a Cloudflare dry run and test the site in Chromium. |

Each task builds the full WASM package and installs locked dependencies. To install Chromium,
run `bun install --frozen-lockfile` and `bunx playwright install chromium --only-shell` in
`packages/site`. The CI browser job reuses the full WASM artifact.

Every push to `main`, including a pull request merge, starts **Deploy teburu.dev**. You can also run it manually on `main` to redeploy. The workflow builds and checks the site, then publishes the tested directory with `cf`. Only the last step uses the Actions secrets `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`. Pull requests do not publish.

The **Browser playground** demonstrates the workbook engine, and `/docs/` renders the
generated OKF v0.3 worksheet-function bundle from `docs/okf/`. For application integration,
see the [Rust guide](crates/teburu/RUST-EMBEDDING.md) or the [TypeScript guide](docs/WASM.md).

The viewer uses the system color scheme by default. Select the moon or sun in the header
to change the theme. The browser saves your choice when local storage is available.

Select **Choose file**, drop a workbook anywhere on the page, or select **Try the sample workbook**.
Files stay in the browser. If you cancel a replacement or the new file fails to open,
the current workbook and its edits stay open.

The viewer accepts one workbook at a time (50 MiB compressed, 512 MiB expanded,
5,000,000 cells across all worksheets). The 512 MiB limit applies to all
expanded parts combined. A single worksheet can use the available space.
Opening times out after 120 seconds.
Double-click a cell to edit its value or use the formula bar. Press Enter to apply the edit.
Use the arrow keys to move. Enter a cell address in the box to the left of the formula bar
and press Enter to jump to it. In the grid, use Ctrl+F or Command+F to search the sheet.
Press Enter or Shift+Enter in the search box to move between matches. Select an address
in **More → All cells** or **More → Formulas** to go to that cell in the grid.

Use a leading apostrophe for literal text and an equals sign for a formula.
Download a copy before closing. The grid shows cell data, without Excel formatting.

Select **Macros** and choose a macro. The editor opens its module and highlights the
declaration. Syntax colors change as you type. Select **Apply changes** to check the code.
For a protected project, enter the project password and select **Load source**.
Enter values or select **Use sheet values** to copy a selected cell into an input.
For arrays or explicit types, select **Advanced options → JSON arguments**.

Select **Run macro** to start a new sandbox session. After editing code, select
**Apply and run** to compile and run it, or **Apply changes** to compile only.
If the macro or its inputs change, check your selection and values before running.
A failed compile keeps the draft. Select **Discard draft** to undo pending edits.
Answer prompts in the panel. Inspect simulated effects under **Run details**.
Macro effects stay separate from grid edits.

Use **Download code** to save the current module as UTF-8 text. The workbook download
preserves the original VBA project. Closing the workbook removes source edits.

## cuenv tasks

Install [cuenv 0.89.0](https://github.com/cuenv/cuenv/releases/tag/0.89.0)
and make sure `cuenv --version` reports `0.89.0`. Run `cuenv t` at the
repository root to list the tasks in [env.cue](env.cue).

Tasks run in the checkout with your shell environment and the tools in
[Setup](#setup). The first run needs network access to load the CUE module.
Use the direct Cargo and Bun commands below if cuenv is unavailable.

```sh
cuenv t build  # Build the Rust workspace
cuenv t fmt    # Check Rust formatting
cuenv t lint   # Run Clippy
cuenv t test   # Run nextest and doctests
cuenv t docs   # Build Rust documentation
cuenv t ci     # Run xtask ci
cuenv t wasm   # Install locked Bun dependencies and run the package checks
```

### GitHub Actions

Edit the CUE files at the repository root. [ci.cue](ci.cue) defines shared
steps and action pins. [jobs_ci.cue](jobs_ci.cue), [jobs_nightly.cue](jobs_nightly.cue)
and [jobs_release.cue](jobs_release.cue) define the three pipelines.
A [release PR](docs/RELEASE.md) runs the full suite and builds the release files. Merge only to publish.
Regenerate the workflows and include the YAML changes in the same commit.

```sh
cuenv sync ci
cuenv sync ci --check
python3 -m unittest discover -s scripts
actionlint
```

To upgrade a GitHub Action, update the action pin in CUE and regenerate the
workflow. To upgrade cuenv, update [env.cue](env.cue), the Linux x64
checksum in [jobs_ci.cue](jobs_ci.cue) and [cue.mod/module.cue](cue.mod/module.cue).
The [required check](docs/BRANCH-PROTECTION.md) verifies that each selected
job passed. Use **Run workflow** on CI to run all jobs.

## Build, format, and lint

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked
cargo check --workspace --all-features --locked --target wasm32-unknown-unknown
```

Code rules:

- **No `unsafe`** in logic crates (`unsafe_code = "forbid"`). Any exception strictly required by proc-macro/WASM glue must be crate-scoped, minimal, and documented in an ADR or inline rationale.
- Logic crates must remain deterministic and target-agnostic: no ambient I/O, clock, RNG, locale, or network; inject environment/capability services instead.
- `cargo fmt` and `clippy -D warnings` are required; `missing_docs` and rustdoc warnings are treated as errors in CI.
- Keep dependencies minimal and **AGPL-compatible**; `cargo-deny` enforces the allowlist in `deny.toml`. External versions are declared once in root `[workspace.dependencies]` at the latest stable release verified against MSRV; crates reference `{ workspace = true }`. Adding a dependency requires justification in the PR.
- No database drivers, storage adapters, or SQL DDL. Teburu is lossless export/import only (see [ADR-0011](docs/adr/0011-export-import-only.md)).
- Implement engines/runtimes from scratch; do not wrap, vendor, or copy prior-art engines ([ADR-0013](docs/adr/0013-from-scratch-policy.md)).
- Use approved **basic crates** for generic plumbing instead of hand-rolling it: `sha2` (hashing), `serde`/`serde_json`/`base64` (wire codecs), `zip`/`quick-xml` (OOXML container/XML plumbing), WASM bindings, and test/benchmark helpers. Each concern has one owning crate (hash helpers in `teburu-core`; JSON/NDJSON/Base64 in `teburu-wire`; ZIP/XML in `teburu-ooxml`; see [ADR-0015](docs/adr/0015-foundation-crates-and-module-ownership.md)). Do not add parallel JSON/SHA/Base64 helpers or duplicate plumbing in other crates.

## Tests

Run the same commands CI uses:

```sh
cargo nextest run --workspace --all-features --profile ci --locked
cargo test --workspace --all-features --doc --locked
```

`nextest` does not run doctests, so doctests are a separate required step. Follow the test layout in `CHECKLIST.md` (`M1-10`): unit tests in-module, integration tests under `tests/`, compile-fail tests where warranted, and fixtures loaded through `teburu-testkit`. Every untrusted-input parser needs limit/error tests and fuzzing or property tests where applicable.

## Fixtures and the wild corpus

Fixture integrity is checked in CI and before committing fixture changes:

```sh
python3 fixtures/wild/verify_demo_set_1.py
python3 -m py_compile fixtures/wild/fetch_demo_set_1.py fixtures/wild/verify_demo_set_1.py
cargo xtask fixtures verify
```

`cargo xtask fixtures verify` and `cargo run --locked --package xtask -- deps check` are the canonical workspace checks alongside the Python verifier. See [docs/XTASK.md](docs/XTASK.md) for all automation commands (`ci`, `schema check`, `wild verify`, `vba coverage`, `export-roundtrip`, fixture regeneration with hash checks, benchmarks, and WASM size reporting).

## Clean-clone bootstrap and toolchain notes

A fresh clone reproduces CI with the following pinned/bootstrap steps (also
encoded in `.github/workflows/ci.yml`):

1. **Rust toolchain:** `rust-toolchain.toml` pins the current stable toolchain
   (`1.100.1`) with `rustfmt`, `clippy`, and `wasm32-unknown-unknown`; MSRV is
   **Rust 1.89.0** and is tested separately. Install targets/components with
   `rustup toolchain install 1.100.1 --component rustfmt clippy --target wasm32-unknown-unknown`
   and `rustup toolchain install 1.89.0`.
2. **Cargo tools:** `cargo install cargo-nextest --locked`, `cargo install cargo-deny --locked`,
   and (for WASM/coverage) `cargo install cargo-llvm-cov cargo-hack --locked`.
   `cargo-hack` is only needed for the feature-matrix job; `wasm-pack 0.15.x`
   plus `binaryen` (`wasm-opt`) and Bun 1.4.5 are needed for `packages/teburu-wasm` (Node 22+ is still used by `wasm-pack test --node`).
3. **Python:** Python 3.12 (stdlib only) is used for wild-corpus and release
   scripts (`fixtures/wild/*.py`, `scripts/coverage_gate.py`,
   `scripts/release_artifacts.py`).
4. **Clean-clone commands (Linux/macOS/Windows):**
   ```bash
   git clone https://github.com/icepuma/teburu-dev.git
   cd teburu-dev
   cargo run --locked --package xtask -- ci
   cargo llvm-cov nextest --workspace --all-features --locked --lcov --output-path lcov.info
   python3 scripts/coverage_gate.py --lcov lcov.info --baseline docs/coverage/baseline.json
   cargo deny check bans licenses sources advisories
   cargo hack check -p teburu --each-feature --all-targets --locked
   cargo check --workspace --all-features --locked --target wasm32-unknown-unknown
   (cd packages/teburu-wasm && bun install --frozen-lockfile && bun run build && bun run typecheck && bun test && bun run test:pack && bun run test:bundler)
   ```
   On Windows use PowerShell/cmd equivalents for `cd packages/teburu-wasm && ...`
   (or run each command separately); the CI `nextest` matrix verifies Linux,
   macOS, and Windows on every push/PR. Browser Playwright e2e requires a local
   Chrome/Chromium (`bun run test:e2e`; install with
   `bunx playwright install chromium`) and skips with an explicit message when
   unavailable.
5. **Branch protection:** required checks and merge queue are documented in
   [docs/BRANCH-PROTECTION.md](docs/BRANCH-PROTECTION.md).

Wild-corpus rules (see [ADR-0010](docs/adr/0010-wild-corpus-governance.md) and [docs/WILD-CORPUS-HOWTO.md](docs/WILD-CORPUS-HOWTO.md)):

- **Never auto-run macros** from wild workbooks, in tests or tooling. Macro-enabled files are parsed/preserved only; explicit sandboxed invocation requires a dedicated test with no host capabilities.
- **Do not commit unverified workbooks.** Every fixture needs a `manifest.json` entry with provenance, pinned commit/URL, SHA-256, license/terms status, category, screening notes (PII/malware/archive-bomb), and redistribution/`FetchPolicy`.
- Files that cannot be redistributed stay external and hash-pinned; fetch them on demand with the checked-in script.
- Wild fixtures are robustness/round-trip data only — never a semantic oracle and never a source of recorded expected values. Synthetic spec-derived fixtures provide expected values.

## Commits and pull requests

- Use **Conventional Commits**: `feat`, `fix`, `docs`, `test`, `chore`, `refactor`, `perf`, `ci`, `build` (for example `feat(calc): add SUMIFS criterion ranking`).
- **Sign off every commit** with the [Developer Certificate of Origin](https://developercertificate.org/):

  ```sh
  git commit -s -m "docs: add governance templates"
  ```

  The sign-off certifies you have the right to submit the contribution under the project license. Use your real name and email (`git config user.name` / `user.email`).
- Fill out `.github/PULL_REQUEST_TEMPLATE.md`, reference checklist IDs (`M0-24`, `M3-12`, …) and any relevant ADR, and link evidence (tests, benchmarks, validators).
- Keep commits focused and reviewable. PRs changing a hard-to-reverse decision or workspace boundary need an ADR.

## Licensing and contributions

Teburu is licensed under the **GNU Affero General Public License v3.0 or later** (`AGPL-3.0-or-later`).

- By submitting a contribution, you license it under AGPL-3.0-or-later and certify it via DCO sign-off. No CLA is required.
- Only contribute code you authored or have permission to license compatibly. Do not copy code from incompatible or prior-art engines.
- Third-party fixture data remains under its upstream license; include license texts/notices under `fixtures/wild/demo-set-1/LICENSES/` (or the relevant fixture directory) and update the manifest.
- If you deploy Teburu (or a derivative) as a network service, AGPL section 13 requires exposing the Corresponding Source; see [ADR-0008](docs/adr/0008-license-and-webservice.md).

## Architecture Decision Records

Significant design decisions are recorded in [`docs/adr/`](docs/adr/README.md):

1. Discuss the proposal in an issue or draft PR.
2. Add a new numbered ADR (`NNNN-kebab-case-title.md`) with Status, Date, Deciders, Related docs, Context, Decision, Consequences, and Alternatives where useful. Update `docs/adr/README.md`.
3. Mark it **Accepted** when the maintainers approve it; supersede rather than rewrite accepted ADRs.
4. Update [docs/plan/README.md](docs/plan/README.md) and [docs/plan/CHECKLIST.md](docs/plan/CHECKLIST.md) if scope or tasks change.

## Reporting security issues

Do **not** open public issues for vulnerabilities. Follow [SECURITY.md](SECURITY.md), especially for VBA sandbox/capability escapes, archive/XML bombs, and malicious bundle handling.

## Documentation and support

- Full documentation index: [docs/README.md](docs/README.md)
- Agent operations and Rust style: [AGENTS.md](AGENTS.md)
- Support and questions: [SUPPORT.md](SUPPORT.md)

Documentation changes follow the rules in [docs/README.md#documentation-maintenance](docs/README.md#documentation-maintenance).

## Definition of Done

A change is ready when it includes implementation, unit/edge/limit tests, docs/examples, property/conformance/fuzz tests for untrusted input or semantic claims, typed diagnostics and resource limits (no panics, no silent fallback or data loss), passing fmt/clippy/tests/docs/deny/target checks, benchmark evidence for hot paths, and an ADR when the decision is hard to reverse.
