# Teburu

Teburu is a from-scratch Rust engine and TypeScript/WASM library for Excel workbooks. It imports OOXML workbooks without losing data, exposes them as a typed graph and runtime, evaluates formulas, runs VBA in a sandbox, and emits workbooks losslessly.

- **Native target:** Rust workspace and `teburu` facade, plus an optional CLI.
- **Browser target:** `@teburu/wasm` TypeScript package backed by WebAssembly.
- **Formats:** `.xlsx`, `.xlsm`, `.xltx`, `.xltm` (transitional and strict OOXML).
- **License:** AGPL-3.0-or-later. Source: <https://github.com/icepuma/teburu-dev>.

Teburu does not wrap or copy existing spreadsheet engines. Its formula evaluator, VBA interpreter, lossless OOXML patcher, graph, runtime, and bundle codecs are implemented in this repository.

## Status

Version 1.0.0. The Rust API, wire schemas, CLI, and `@teburu/wasm` package are frozen for 1.0; see the [1.0 release notes](docs/RELEASE-NOTES-1.0.md) and [readiness audit](docs/READINESS.md). Registry publication is pending repository owner credentials and trusted-publishing setup; release dry-runs and artifacts are verified locally and in CI.

Real desktop Excel and VBA acceptance has not been executed. Behaviors implemented from specifications and synthetic fixtures remain tracked as unverified in [docs/UNVERIFIED-PARITY.md](docs/UNVERIFIED-PARITY.md). Wild-corpus macros are parsed read-only and never run automatically.

## Quick start

Prerequisites: Rust 1.89+ (CI pins 1.100.1), `cargo-nextest`, Python 3, and Bun 1.4.5 for the WASM package.

```bash
# Build, test, and lint the Rust workspace
cargo build --workspace --all-features --locked
cargo nextest run --workspace --all-features --locked --profile ci
cargo test --workspace --all-features --doc --locked
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings

# Native CLI
cargo run --locked -p teburu-cli -- --help

# Browser TypeScript/WASM package
(cd packages/teburu-wasm && bun install --frozen-lockfile && bun run ci)

# Full local CI gate
cargo run --locked -p xtask -- ci
```

## What it does

- **Lossless OOXML:** F0 byte-identical pass-through and F1 raw-span XML patching that preserves unknown parts, formatting, extensions, and read-only `vbaProject.bin`.
- **Workbook graph and bundles:** deterministic property graph plus `WorkbookBundle` export/import as canonical JSON, streaming NDJSON with blobs, or deterministic ZIP. No database or storage adapters.
- **Formula engine:** parser, binder, incremental scheduler, dynamic arrays and spills, iterative calculation, locale-aware coercions, and a metadata-driven function registry.
- **Application runtime:** typed inputs and outputs, binding manifests, suspend/resume requests for inputs and capabilities, validation, and error attribution.
- **VBA runtime:** resumable interpreter, Excel object model, events, forms, and host-mediated filesystem/network/clipboard/host-object capabilities. OS-specific Win32/COM/shell/registry/UI automation calls are denied with typed diagnostics.
- **Targets:** native Rust embedding, browser TypeScript/WASM (including a Worker protocol), optional CLI, and an example-only HTTP wrapper.

## Documentation

The full index is [docs/README.md](docs/README.md).

### Use Teburu

- [Native Rust embedding guide](crates/teburu/RUST-EMBEDDING.md)
- [Browser TypeScript/WASM guide](docs/WASM.md)
- [CLI guide](docs/CLI.md)
- [Runtime, bindings, and validation](docs/RUNTIME.md)
- [VBA runtime and sandbox](docs/VBA.md)
- [Lossless fidelity contract](docs/FIDELITY.md)
- [Example webservice wrapper](crates/teburu-webservice/README.md)

### Reference

- Schemas: [docs/schema/README.md](docs/schema/README.md), [bundle-v1](docs/schema/bundle-v1.md), [graph-v1](docs/schema/graph-v1.md), [runtime-v1](docs/schema/runtime-v1.md), [vba-v1](docs/schema/vba-v1.md), [webservice-v1](docs/schema/webservice-v1.md)
- [Error codes](docs/ERROR-CODES.md), [resource limits](docs/RESOURCE-LIMITS.md), [public API and semver](docs/API.md)
- [Worksheet functions](docs/functions/README.md), [VBA coverage](docs/VBA.md), [testkit](docs/TESTKIT.md), [xtask automation](docs/XTASK.md)

### Design, validation, and project

- [Architecture](docs/ARCHITECTURE.md), [ADRs](docs/adr/README.md), [architecture and delivery plan](docs/plan/README.md), [delivery checklist](docs/plan/CHECKLIST.md)
- [Product brief](docs/PRODUCT.md), [FAQ](docs/FAQ.md), [prior art](docs/plan/PRIOR-ART.md)
- [Conformance](docs/CONFORMANCE.md), [stress campaign](docs/STRESS.md), [performance](docs/PERFORMANCE.md), [benchmark report](docs/benchmarks/REPORT.md)
- [Unverified parity](docs/UNVERIFIED-PARITY.md), [deferred Excel/VBA acceptance](docs/EXCEL-ACCEPTANCE.md)
- [Contributing](CONTRIBUTING.md), [agent guide](AGENTS.md), [governance](docs/GOVERNANCE.md), [support](SUPPORT.md), [security](SECURITY.md)
- [Release procedure](docs/RELEASE.md), [1.0 release notes](docs/RELEASE-NOTES-1.0.md), [readiness audit](docs/READINESS.md), [post-1.0 roadmap](docs/ROADMAP.md), [maintenance](docs/MAINTENANCE.md)

## License

Teburu is licensed under the GNU Affero General Public License v3.0 or later (`AGPL-3.0-or-later`). See [LICENSE](LICENSE). If you modify Teburu and let users interact with it over a network, AGPL section 13 requires offering them the Corresponding Source at <https://github.com/icepuma/teburu-dev> (or your deployed revision).
