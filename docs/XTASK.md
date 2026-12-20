# `xtask` workspace automation

`xtask` is the workspace's deterministic automation binary. Run commands from
the repository root as `cargo run --locked --package xtask -- <command>` (or
`cargo xtask <command>` with a cargo alias).

| Command | Purpose |
|---|---|
| `xtask release prepare X.Y.Z` | Create the release branch, update versions and changelog, commit, push and open a draft [release PR](RELEASE.md). |
| `xtask ci` | Local CI-equivalent sequence: fmt, dependency rules, function inventory, conformance check, stress check, VBA coverage, schema check, fixtures verify, clippy `-D warnings`, nextest, doctests, rustdoc `-D warnings`, benchmark smoke, and export round-trip smoke. |
| `xtask deps check` | Enforces workspace crate dependency direction rules (`crates/teburu-*` and `xtask`). |
| `xtask schema check` | Verifies `docs/schema/{bundle-v1,graph-v1,runtime-v1,vba-v1}.md` against the code schema IDs/versions, checks README schema links, and validates the checked-in WASM manifest example. |
| `xtask fixtures verify` | Runs the wild-corpus Python integrity verifier (`fixtures/wild/verify_demo_set_1.py`) and checks the synthetic WASM fixture manifest hashes/sizes. |
| `xtask fixtures verify-synthetic` | Verifies `crates/teburu-wasm/tests/fixtures/manifest.json` (size + SHA-256 + no unlisted files). |
| `xtask fixtures regenerate` | Regenerates synthetic WASM fixtures (`cargo run -p teburu-wasm --example gen_fixtures`) and golden vectors (`TEBURU_UPDATE_GOLDEN=1`), rewrites the hash manifest, and verifies it. Review the diff before committing. |
| `xtask wild verify` | Loads `fixtures/wild/demo-set-1/manifest.json` through `teburu-testkit`, verifies all fixture sizes/hashes, license files, and stray-file invariants. |
| `xtask stress check` | Verifies the M12-06 stress report (`docs/STRESS.md`), wild-corpus manifest file/byte totals, reproducible harness files, parse-only wording, README link, and rejects any `#[ignore]` test attribute in `crates/` or `xtask/src/`. |
| `xtask conformance check` | Cross-checks the function/VBA coverage inventories against `docs/UNVERIFIED-PARITY.md`, requires every `conformance_pending` function to be named in the register, requires zero `not_started` entries, and verifies the conformance report and owner risk-acceptance record. |
| `xtask functions check` | Validates the Microsoft worksheet-function inventory, registry consistency, dashboard freshness, and OKF bundle freshness; `functions dashboard [--check]`, `functions okf [--check]`, `functions list`, and `functions scaffold <family> <NAME> [--force]` are also available. `functions okf` regenerates the OKF v0.3 bundle in `docs/okf/` rendered at `/docs/` on the website. |
| `xtask vba coverage [check\|render]` | Runs the VBA language/runtime-library/object-model inventory validation and dashboard check (or renders dashboards). |
| `xtask export-roundtrip [--limit N]` | Imports synthetic + wild demo-set-1 demo workbooks, exports JSON/NDJSON/ZIP bundles, restores them, verifies blobs, checks canonical export→import→export equality, and verifies F0 byte-identical emission. Wild fixtures that fail closed with typed import errors are reported and counted; the check requires most demo fixtures to round-trip. |
| `xtask bench [--list\|--quick\|--full\|--filter <s>\|--output <json>\|--check\|--record-baseline]` | Deterministic std-time benchmark harness (see `docs/PERFORMANCE.md`). |
| `xtask wasm size [--json] [--check] [--record-baseline] [--baseline <json>]` | Reports raw/gzip/brotli sizes for built `packages/teburu-wasm/pkg*` feature packs; `--check` enforces regression allowances and configured budgets against `docs/benchmarks/wasm-sizes.json`; `--record-baseline` refreshes the measured values while preserving budgets/tolerance. |

Synthetic fixture regeneration is deterministic: VBA fixture builders normalize
CFB storage timestamps to a fixed epoch, so repeated regeneration produces
identical bytes and hashes. The synthetic manifest (`teburu.synthetic-fixtures.v1`)
records every fixture's path, byte length, and SHA-256; `fixtures verify` fails
if a fixture drifts without an explicit `fixtures regenerate`.
