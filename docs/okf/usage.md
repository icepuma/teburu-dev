---
type: Guide
title: "Using worksheet functions"
description: "How to evaluate Teburu's mapped functions in Rust, TypeScript/WASM and the CLI, choose feature packs, and inject host capabilities."
tags: ["functions", "usage", "rust", "wasm", "cli"]
status: stable
generated: { by: "process:teburu-xtask", at: "2026-12-20T00:00:00Z" }
verified: { by: "process:teburu-xtask-functions-check", at: "2026-12-20T00:00:00Z" }
sources:
  - id: "rust-guide"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/crates/teburu/RUST-EMBEDDING.md"
    title: "Native Rust embedding guide"
  - id: "wasm-guide"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/WASM.md"
    title: "Browser TypeScript/WASM guide"
  - id: "cli-guide"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/CLI.md"
    title: "Teburu CLI guide"
  - id: "function-guide"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/functions/README.md"
    title: "Worksheet-function governance"
---

# Evaluation model

Teburu evaluates formulas with the built-in registry compiled into the current feature set. Evaluation is deterministic: the clock, RNG, locale, date system and host capabilities are injected by the caller. No calculation reads ambient network, filesystem, locale or time state.

# Rust

Use `teburu_functions::builtin_registry()` for one-off evaluation with `teburu_calc::evaluate_formula`. For a bound workbook service, `Runtime` and `WorkbookRuntime` use `builtin_registry()` internally; use `WorkbookRuntime::with_environment` when you need a custom `CalcEnvironment` with injected capabilities. The snippet below assumes `workbook` is a `teburu_core::Workbook` and `sheet` is a sheet handle from that workbook.

```rust
use teburu::teburu_calc::{Limits, MockEnvironment, evaluate_formula};
use teburu::teburu_functions::builtin_registry;

let registry = builtin_registry();
let mut environment = MockEnvironment::default();
let evaluation = evaluate_formula(
    workbook,
    &registry,
    &mut environment,
    &Limits::default(),
    sheet.id(),
    "=SUM(A1:A3)",
)?;
println!("{:?}", evaluation.value);
```

For a long-lived service, build a `Runtime` with a manifest and options, then call `set_inputs` and `recalculate`. See the [native Rust embedding guide](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu/RUST-EMBEDDING.md) for the complete flow.

Inject a host capability with `MockEnvironment::with_capability`:

```rust
let mut environment = MockEnvironment::default()
    .with_capability("ai", "text:en")
    .with_capability("transform.TRANSLATE", "text:bonjour");
```

# TypeScript and WASM

`@teburu/wasm` exposes `Workbook` and `WorkbookRuntime`. Call `recalculate` after edits, then read typed values. Excel errors are data, not thrown exceptions.

```ts
import init, { Workbook } from '@teburu/wasm';

await init();
const workbook = new Workbook(bytes);
workbook.recalculate();
console.log(workbook.getValue('Sheet1', 'A3'));
```

Pass a deterministic environment to `Workbook.recalculate` or `WorkbookRuntime.fromBytes`:

```ts
import { WorkbookRuntime } from '@teburu/wasm';

const runtime = WorkbookRuntime.fromBytes(bytes, manifest, {
  environment: {
    locale: 'de-DE',
    capabilities: {
      ai: 'text:en',
      'transform.TRANSLATE': 'text:bonjour',
    },
  },
});
```

The capability map uses the same payload grammar as Rust. The [WASM guide](https://github.com/icepuma/teburu-dev/blob/main/docs/WASM.md) covers the worker protocol, limits, errors and package exports.

# CLI

The optional CLI evaluates the same workbook engine from the command line:

```sh
cargo run --locked -p teburu-cli -- run model.xlsx --manifest bindings.json --inputs inputs.json
cargo run --locked -p teburu-cli -- explain model.xlsx --manifest bindings.json --inputs inputs.json --target output:total
```

`run` applies typed inputs and recalculates. `explain` traces an error cell or output back to its root cause. See the [CLI guide](https://github.com/icepuma/teburu-dev/blob/main/docs/CLI.md) for exit codes and schemas.

# Feature packs

`teburu-functions` defaults to `family-all`. `teburu` defaults to `full-functions`, which enables every worksheet-function family. Select individual families for smaller builds:

| Feature | Scope |
| :--- | :--- |
| `logical` | Boolean logic, error handling, `LET`/`LAMBDA` special forms and lambda helpers |
| `information` | `CELL`, `INFO`, type and reference checks |
| `math` | Arithmetic, rounding, trigonometry, matrices and combinatorics |
| `text` | Text, regex, byte functions and the `format` feature |
| `date` | Date and time functions |
| `lookup` | Lookup, reference, dynamic arrays and reshaping |
| `statistical` | Aggregates, distributions, tests, regression and forecasting |
| `financial` | Time value of money, cash flows, securities and depreciation |
| `engineering` | Radix, bitwise, complex, Bessel and units |
| `database` | Criteria-based database aggregates |
| `cube` | Host-capability cube and OLAP functions |
| `web` | URL, XML, linked-data, image and network capability functions |

For the browser package, `TEBURU_WASM_FEATURES=full-functions` selects the full worksheet-function set. `array`, `lambda` and `format` are also exposed as additive Cargo features in `teburu-functions`; the catalog groups array and lambda functions under their Excel reference families.

# Excel names, aliases and volatility

Each function entry links to Microsoft's official Excel function reference. The three supplemental Teburu distributions (`LOGISTIC.DIST`, `LAPLACE.DIST`, and `UNIFORM.DIST`) are not listed on Microsoft's alphabetical page; their entries link to the official reference index and carry an extension note.

The catalog records canonical uppercase names. Excel formula metadata prefixes such as `_xlfn.` and `_xlfn._xlws.` are stored separately from the canonical name; edited formulas are normalized with the required prefix. Legacy aliases are explicit: for example `CONCATENATE` resolves to `CONCAT`.

Volatile functions such as `NOW`, `TODAY`, `RAND`, `RANDBETWEEN`, `RANDARRAY`, `OFFSET`, `INDIRECT`, `CELL` and `INFO` read the injected clock, RNG or environment. They are deterministic under a fixed environment and do not read host state.

# Host capabilities

Capability-gated functions never perform ambient I/O. The host injects a capability value; when it is absent or denied, the function returns its documented Excel error (`#N/A`, or `#REF!` for `GETPIVOTDATA`) and records `TB-CALC-CAPABILITY-UNAVAILABLE`. The shared payload grammar is:

* `<capability>.<FUNCTION>.<args>` (arguments joined by `|`)
* `<capability>.<FUNCTION>`
* `<capability>`

Values parse as plain numbers/text, `num:`, `text:`/`str:`, `bool:`, `array:r1c1,r1c2;r2c1,r2c2`, or Excel error literals. State tokens `pending`/`enabled`/`ready`/`mock` produce `#GETTING_DATA`; `blocked`/`denied` produce `#BLOCKED!`.

See the [gap register](gaps.md) for every capability-gated function and its required capabilities.
