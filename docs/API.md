# Public API and semver gate

The `api-semver` CI job records a deterministic `cargo public-api` snapshot for
the published-facing crates (`teburu-core`, `teburu-formula`, `teburu-graph`,
`teburu-calc`, `teburu-functions`, `teburu-runtime`, `teburu-vba`,
`teburu-ooxml`, `teburu-wire`, and `teburu`), compares it against the checked-in
1.0 snapshot [`docs/api/public-api-1.0.0.txt`](api/public-api-1.0.0.txt), and
uploads it as the `public-api-snapshot` artifact for reviewers. The snapshot is
generated with pinned `cargo-public-api 0.53.0` and nightly `2026-12-14`; refresh
it only for an intentional API change with `PUBLIC_API_UPDATE=1 bash
scripts/semver_gate.sh`.

Once the first release tag (`vX.Y.Z`) exists, the same job runs
`cargo-semver-checks` against that tag as the baseline and fails on any
breaking API change that is not accompanied by a major/minor version bump per
the policy in [GOVERNANCE.md](GOVERNANCE.md) and [RELEASE.md](RELEASE.md).
Until the `v1.0.0` tag is pushed (no `v*` tag exists yet), the snapshot is
still recorded and the semver comparison prints an explicit skip message rather
than passing a missing baseline.

## Running locally

`cargo public-api` builds rustdoc JSON with the nightly toolchain, so install
it once (`rustup toolchain install nightly-2026-12-14 --profile minimal`) and
install the subcommands (`cargo install cargo-public-api --version 0.53.0
--locked`, `cargo install cargo-semver-checks --version 0.52.0 --locked`).

```bash
# Snapshot + checked-in baseline diff (no tag needed):
bash scripts/semver_gate.sh

# Intentionally refresh the checked-in 1.0 snapshot:
PUBLIC_API_UPDATE=1 bash scripts/semver_gate.sh
```

The baseline for a release is the previous `v*` tag reachable from `HEAD`. When
adding public items, prefer additive changes and `#[non_exhaustive]` on public
enums/structs per the Rust API Guidelines; update [MIGRATION.md](MIGRATION.md)
and [CHANGELOG.md](../CHANGELOG.md) when a breaking change is intentional
before 1.0. See the Rust API Guidelines review below for the M12-09 findings,
thread-safety/ownership contract, and extension-trait policy.

## M12-10 release API/supply-chain checks

- **Checked-in 1.0 snapshot:** `docs/api/public-api-1.0.0.txt` (10 published
  crates, all features, simplified public API).
- **Feature powerset:** `bash scripts/feature_powerset.sh` runs pairwise
  `cargo hack check --feature-powerset --depth 2` for `teburu` (function-family
  features grouped, with a separate `--each-feature --all-targets` pass for
  every individual feature) and `teburu-wasm` (wasm32), plus
  `--each-feature --all-targets` for `teburu-calc`, `teburu-functions`,
  `teburu-runtime`, `teburu-vba`, and `teburu-wire`. CI runs this in the
  `feature-matrix` job.
- **MSRV:** `rust-version = "1.89"` is pinned in workspace metadata; CI `msrv`
  runs the workspace nextest suite on Rust `1.89.0`. Local confirmation:
  `cargo +1.89.0 check --workspace --all-targets --all-features --locked`.
- **JSON Schemas + TypeScript codegen:** draft 2020-12 schemas in
  `docs/schema/*.schema.json` (`binding-manifest`, `input-request`,
  `bundle-export-import`) are validated with checked-in examples by
  `scripts/schema_check.py`, which also generates and diff-checks
  `packages/teburu-wasm/schema.generated.d.ts` (re-exported from
  `packages/teburu-wasm/index.d.ts`). `cargo run --locked -p xtask -- schema
  check` runs this gate.
- **Dependency review:** `scripts/dependency_review.py` checks resolved
  duplicate crate versions and license metadata; evidence and direct-dependency
  counts are in [DEPENDENCIES.md](DEPENDENCIES.md).
- **AGPL metadata/license:** `scripts/release_artifacts.py check` verifies
  Cargo workspace/crate license and repository metadata, the AGPL v3 `LICENSE`
  text, npm package license/repository fields, npm `files` allowlist, and the
  build-script license copy. CI runs it in the `deny` job and verifies the built
  npm package `LICENSE` matches the root license in `wasm-package`.

## Rust API Guidelines review (M12-09)

The 1.0 review covered the `teburu` facade, `teburu-runtime` binding/input/request
API, and `teburu-vba` host/object-model/session APIs. Findings and resolutions:

- **Naming and IDs:** public IDs are distinct newtypes (`WorkbookId`, `SheetId`,
  `NodeId`, `EdgeId`); manifest/target/value types use domain nouns and
  `with_*` builders.
- **`#[non_exhaustive]`:** `FacadeError`, `RuntimeError`, `ConversionError`, and
  `VbaError` are `#[non_exhaustive]`; downstream matches need a wildcard arm.
- **Errors:** errors implement `Display`/`std::error::Error`; fallible public
  methods document `# Errors`; Excel errors remain data (`Value::Error` /
  `OutputValue::Error`).
- **Extension traits:** `HostProvider`, `Workflow`, `WorkbookHost`,
  `HostServices`, `ProjectPasswordVerifier`, and `Transport` remain open for
  host implementations. Adding required methods is a breaking change; add
  defaulted methods or new traits instead.
- **Ownership and thread safety:** `ImportedWorkbook`, `WorkbookBundle`, and
  `FacadeError` are `Send + Sync` (asserted in
  `crates/teburu/tests/api_guidelines.rs`). `Runtime`, `WorkbookRuntime`, and
  VBA sessions are single-threaded and own their handles; move across threads by
  rebuilding or serializing.
- **Builders:** option and manifest types use consuming `with_*` builders.
- **Docs and examples:** facade/runtime/VBA crate docs include examples, and
  `crates/teburu/examples/` covers native service embedding, VBA embedding,
  workflow inputs, and memory profiling. `missing_docs` and
  `missing_debug_implementations` remain warnings to avoid churning internal
  public modules before the 1.0 snapshot.

Verification: `cargo test --locked -p teburu --test api_guidelines`,
`cargo check --locked --workspace --all-targets --all-features`, and
`cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`.
