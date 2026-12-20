# Teburu

Teburu is a from-scratch Rust engine and TypeScript/WASM library for Excel workbooks. It imports OOXML workbooks without losing data, exposes them as a typed graph and runtime, evaluates formulas, runs VBA in a sandbox, and emits workbooks losslessly.

- **Native target:** Rust workspace and `teburu` facade, plus an optional CLI.
- **Browser target:** `@teburu/wasm` TypeScript package backed by WebAssembly.
- **Formats:** `.xlsx`, `.xlsm`, `.xltx`, `.xltm` (transitional and strict OOXML).
- **License:** AGPL-3.0-or-later. Source: <https://github.com/icepuma/teburu-dev>.

Teburu does not wrap or copy existing spreadsheet engines. Its formula evaluator, VBA interpreter, lossless OOXML patcher, graph, runtime, and bundle codecs are implemented in this repository.

## Status

The latest release is 0.1.0. The workspace targets 0.2.0. See the [Rust migration guide](docs/MIGRATION.md) before updating. Public APIs can change before 1.0. See the [0.1.0 release notes](docs/RELEASE-NOTES-0.1.0.md) and [readiness audit](docs/READINESS.md). The [release PR](docs/RELEASE.md) builds CLI archives for Windows, Linux and macOS. All 13 crates are available on crates.io and require [trusted publishing](docs/RELEASE.md#trusted-publishing) for new versions. npm publication is optional.

Real desktop Excel and VBA acceptance has not been executed. Behaviors implemented from specifications and synthetic fixtures remain tracked as unverified in [docs/UNVERIFIED-PARITY.md](docs/UNVERIFIED-PARITY.md). Wild-corpus macros are parsed read-only and never run automatically.

Try the [workbook viewer](https://teburu.dev) or [run it locally](CONTRIBUTING.md#workbook-viewer). Files stay in your browser. [Site deployment](CONTRIBUTING.md#workbook-viewer) runs automatically after a merge to `main`. Browse [worksheet function coverage and usage](https://teburu.dev/docs/) on the same site.

## Quick start

From the repository root, use Rust with the [pinned toolchain](rust-toolchain.toml).
The following example uses a POSIX shell and a sample workbook from the repository.
It reads the workbook, saves a portable ZIP bundle and restores the workbook in a temporary directory.

```sh
book=fixtures/wild/demo-set-1/opencalc/minimal.xlsx
out=$(mktemp -d)
cargo run --locked -p teburu-cli -- info "$book"
cargo run --locked -p teburu-cli -- bundle export "$book" --format zip --output "$out/book.zip"
cargo run --locked -p teburu-cli -- bundle import "$out/book.zip" --format zip --output "$out/restored.xlsx"
cmp "$book" "$out/restored.xlsx" && echo "Identical workbook bytes"
```

The last line should print `Identical workbook bytes`. This checks that the original file survives a round trip without edits.
For recalculation with typed inputs, run `cargo run --locked -p teburu --example native_service`.
The example sets the quantity to 5 and the price to 20. Both the calculated total and the restored total should be `Number(100.0)`.

## What it does

| Task | Start here |
|---|---|
| Inspect a file, run a model or explain a cell error | [CLI commands and exit codes](docs/CLI.md) |
| Embed the engine | [Rust examples](crates/teburu/RUST-EMBEDDING.md) or [browser and Worker guide](docs/WASM.md) |
| Change inputs and read calculated outputs | [Runtime and bindings](docs/RUNTIME.md) |
| Edit a workbook or store its graph | [Preservation rules](docs/FIDELITY.md) and [bundle format](docs/schema/bundle-v1.md) |
| Check a formula or macro | [Function docs](https://teburu.dev/docs/) and [dashboard](docs/functions/dashboard.md), [VBA sandbox](docs/VBA.md) |

## Documentation

For data exchange, use the [schema index](docs/schema/README.md) or go directly to the
[workbook bundle](docs/schema/bundle-v1.md), [graph](docs/schema/graph-v1.md),
[runtime](docs/schema/runtime-v1.md), [VBA](docs/schema/vba-v1.md) or
[example webservice](docs/schema/webservice-v1.md) contract.

- [Documentation index](docs/README.md) and [troubleshooting](docs/README.md#troubleshooting)
- [Contributor setup](CONTRIBUTING.md), [cuenv tasks](CONTRIBUTING.md#cuenv-tasks) and [agent instructions](AGENTS.md)
- [Synthetic conformance tests](docs/CONFORMANCE.md), [stress tests](docs/STRESS.md) and [benchmarks](docs/benchmarks/REPORT.md)
- [Security policy](SECURITY.md) and [support](SUPPORT.md)

## License

Teburu is licensed under the GNU Affero General Public License v3.0 or later (`AGPL-3.0-or-later`). See [LICENSE](LICENSE). If you modify Teburu and let users interact with it over a network, AGPL section 13 requires offering them the Corresponding Source at <https://github.com/icepuma/teburu-dev> (or your deployed revision).
