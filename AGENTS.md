# AGENTS.md

Operational guide for coding agents working in this repository. Humans should start with [CONTRIBUTING.md](CONTRIBUTING.md); the documentation index is [docs/README.md](docs/README.md).

## Project at a glance

- Rust 2024 workspace, MSRV 1.89, pinned toolchain 1.100.1. No `unsafe` in logic crates.
- Native facade crate `teburu`; core crates under `crates/`; browser TypeScript/WASM package under `packages/teburu-wasm`; workspace automation in `xtask`; fuzz targets in `fuzz/` (separate workspace, not part of `cargo` workspace commands); wild fixtures in `fixtures/wild/`.
- License is AGPL-3.0-or-later. Keep repository URL <https://github.com/icepuma/teburu-dev> and source-offer references intact in metadata, READMEs, and release artifacts.
- Public docs are grouped by purpose in [docs/README.md](docs/README.md). Decisions are in `docs/adr/`; scope and design in `docs/plan/README.md`; task history and evidence in `docs/plan/CHECKLIST.md` and `docs/READINESS.md`.

## Read before changing code

1. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for crate boundaries and ownership.
2. The module docs (`//!`) and tests of the crate you are changing.
3. The relevant ADR in `docs/adr/` when touching a hard-to-reverse boundary, schema, sandbox rule, or calculation semantic.
4. [docs/plan/README.md](docs/plan/README.md) for scope and [docs/plan/CHECKLIST.md](docs/plan/CHECKLIST.md) for task IDs. Never renumber IDs; add evidence when ticking an item.

## Commands

Run from the repository root unless noted. Use Python 3.11 or later for the full check. The [change and test map](docs/README.md#change-and-test-map) links common failures to focused tests.

```bash
# List the tasks in env.cue with cuenv 0.89.0
cuenv t

# Edit ci.cue and jobs_*.cue, then regenerate the GitHub workflows
cuenv sync ci
cuenv sync ci --check

# Formatting and lint
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked

# Tests (nextest does not run doctests)
cargo nextest run --workspace --all-features --profile ci --locked
cargo test --workspace --all-features --doc --locked

# Full local gate
cargo run --locked -p xtask -- ci
```

Targeted checks:

```bash
cargo run --locked -p xtask -- deps check
cargo run --locked -p xtask -- schema check
cargo run --locked -p xtask -- functions check
cargo run --locked -p xtask -- vba coverage check
cargo run --locked -p xtask -- conformance check
cargo run --locked -p xtask -- stress check
cargo run --locked -p xtask -- fixtures verify
cargo run --locked -p xtask -- bench --quick --check
cargo run --locked -p xtask -- wasm size --check
python3 scripts/release_artifacts.py check
python3 -m unittest discover -s scripts
bash scripts/semver_gate.sh
```

WASM package:

```bash
cd packages/teburu-wasm
bun install --frozen-lockfile
bun run ci          # build:packs + typecheck + smoke/worker/pack/bundler/repro checks
bun run test:e2e    # Playwright e2e; requires local Chromium/Chrome
```

## Where changes belong

| Change | Location |
|---|---|
| Primitive types, workbook model, limits, diagnostics | `crates/teburu-core` |
| Formula lexer/parser/AST | `crates/teburu-formula` |
| Graph projection, indexes, cycles, traversal | `crates/teburu-graph` |
| Binder, evaluator, function registry, calc sessions | `crates/teburu-calc` |
| Built-in worksheet functions, family features and registry composition | `crates/teburu-functions` |
| Runtime bindings, input/capability requests, validation | `crates/teburu-runtime` |
| VBA parser, interpreter, object model, sandbox capabilities | `crates/teburu-vba`; inventories/dashboards in `crates/teburu-vba/data/` |
| OPC/ZIP, semantic import, lossless XML patching, emission | `crates/teburu-ooxml` |
| Wire codecs, DTOs, bundle/runtime/VBA schemas | `crates/teburu-wire` |
| High-level Rust facade | `crates/teburu` (embedding guide: `crates/teburu/RUST-EMBEDDING.md`) |
| CLI commands | `crates/teburu-cli` |
| Example HTTP wrapper | `crates/teburu-webservice` |
| Astro/Vue workbook viewer | `packages/site`. Run `cuenv t site-check`. Publish only through Deploy teburu.dev. It runs on pushes to main and accepts manual runs on main. |
| Browser TypeScript/WASM facade | `crates/teburu-wasm` + `packages/teburu-wasm` |
| Test helpers and workload generators | `crates/teburu-testkit` |
| Automation and generated-artifact checks | `xtask` |
| Schema specs and JSON Schemas | `docs/schema/`; regenerate TypeScript declarations with `python3 scripts/schema_check.py write-ts` |
| Function inventory/dashboard | `docs/functions/`; refresh with `xtask functions dashboard` after registry changes |

Published crates must compile from their packaged `.crate` contents. Files embedded with `include_str!` from a published crate must live inside that crate directory, not in repository-only paths.

## Hard rules

- No `unsafe` in logic crates (`unsafe_code = "forbid"`). Do not suppress `unsafe_code`.
- Logic crates are deterministic and target-agnostic: no ambient I/O, clock, RNG, locale, or network. Inject clock/RNG/locale/environment/capability services.
- No panics or silent fallbacks on untrusted input. Use typed errors, explicit limits, and fail-closed behavior.
- Keep dependencies minimal and approved in root `[workspace.dependencies]`; each concern has one owning crate (SHA in `teburu-core`, JSON/NDJSON/Base64 in `teburu-wire`, ZIP/XML in `teburu-ooxml`). Do not add parallel JSON/SHA/Base64/ZIP/XML plumbing.
- No database drivers, storage adapters, or SQL DDL. Teburu is lossless export/import only.
- Do not wrap, vendor, or copy prior-art spreadsheet engines.
- Never auto-run macros from wild workbooks. Wild fixtures are robustness/round-trip data only, never a semantic oracle.
- Do not add `#[ignore]` tests; `xtask stress check` rejects them in `crates/` and `xtask/src/`.
- Keep AGPL-3.0-or-later metadata, license files, and source-offer URLs. The command `cargo xtask release prepare X.Y.Z` commits, pushes and opens a draft PR. Merging a release PR publishes the tested files. Require an explicit owner request for these actions or for direct publication.
- Do not weaken gates or mark unexecuted checks as passed. Real Excel/VBA acceptance is currently unexecuted; keep that disclosure accurate.

## Rust style

- Prefer `#[expect(..., reason = "...")]` over `#[allow]`.
- Use modern Rust idioms: `let ... else`, let-chains (`if let ... && let ...`), `?`, `matches!`, or-patterns, `Option::is_some_and`/`is_none_or`, `map_or`, `then_some`/`then`, `if let ... else`.
- Keep functions small. Prefer private helpers or a small options struct over `#[allow(clippy::too_many_lines)]` or `#[allow(clippy::too_many_arguments)]`; if a long match/dispatch table is clearer intact, use `#[expect]` with a reason.
- Declare helper items/types before statements, close to first use.
- Keep module docs (`//!`) at the top of each file. Within a file: imports, public types/constants, inherent impls, trait impls, private helpers, then `#[cfg(test)] mod tests`.
- Put code in the owning crate; use `pub(crate)` internally and re-export the public surface at the crate boundary. For new module trees prefer `foo.rs` + `foo/bar.rs` over `foo/mod.rs`; do not churn existing `mod.rs` layouts only for style.
- Unit tests live in-module under `#[cfg(test)]`; integration tests in `tests/`; use `teburu-testkit` helpers and fixtures.
- Public fallible functions document `# Errors`; panicking functions document `# Panics`. Derive common traits eagerly; mark pure value-returning methods/constructors `#[must_use]` where helpful.
- Workspace clippy lints are enforced in root `[workspace.lints.clippy]`; every crate keeps `[lints] workspace = true`. Do not enable all of pedantic or nursery.

## Documentation rules for agents

- Keep [README.md](README.md) short and task-oriented. Put detail in the relevant guide and link it from [docs/README.md](docs/README.md).
- Put usage in guides, contracts in reference pages, decisions in ADRs, and verification evidence in [docs/READINESS.md](docs/READINESS.md) or [docs/plan/CHECKLIST.md](docs/plan/CHECKLIST.md). Do not paste audit trails into user guides.
- When adding a document, add it to [docs/README.md](docs/README.md). When changing commands, paths, versions, or support status, update `README.md`, `CONTRIBUTING.md`, `AGENTS.md`, `docs/README.md`, and `llms.txt` if affected.
- Use relative links and verify they resolve. Keep claims current: check for stale "pre-1.0" or draft wording when touching status sections.
- Follow [docs/README.md#documentation-maintenance](docs/README.md#documentation-maintenance).

## Before finishing

- Run focused tests for the crates you changed, then `cargo fmt --all -- --check` and the relevant clippy/test/doc gates.
- Run `cargo run --locked -p xtask -- ci` for workspace-wide changes; run `bun run ci` in `packages/teburu-wasm` for WASM/TS changes.
- Update docs, schemas, dashboards, and checklist evidence in the same change when behavior or scope changes.
- Report commands run and anything that could not be run; never claim an unexecuted check passed.
