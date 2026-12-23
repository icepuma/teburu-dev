# @teburu/wasm

Browser TypeScript/WebAssembly facade for **Teburu** — a lossless OOXML
workbook engine, typed workbook runtime, and sandboxed resumable VBA
interpreter.

- **License:** AGPL-3.0-or-later (see `LICENSE`; source:
  <https://github.com/icepuma/teburu-dev>).
- **Source availability (AGPL §13):** if you offer Teburu or a derivative over
  a network, provide users a visible link to the Corresponding Source at
  <https://github.com/icepuma/teburu-dev> (or your deployed fork's repository).
- **Design/API guide:** [`docs/WASM.md`](https://github.com/icepuma/teburu-dev/blob/main/docs/WASM.md)
- **Target matrix ADR:** [`docs/adr/0024-wasm-ts-facade-and-target-matrix.md`](https://github.com/icepuma/teburu-dev/blob/main/docs/adr/0024-wasm-ts-facade-and-target-matrix.md)

## Edit VBA in memory

Use the full pack and an open workbook with a VBA project. This example assumes
an unlocked module named `Module1` with an `Add` function.

```ts
const project = workbook.vbaProject()
if (project) {
  try {
    const source = project.moduleSource('Module1')
    const edited = project.withModuleSource('Module1', source.replace('a + b', 'a * b'))
    try {
      console.log(edited.runMacro('Module1.Add', [2, 3]).result)
    } finally {
      edited.free()
    }
  } finally {
    project.free()
  }
}
```

Each entry from `project.procedures()` includes the module name and the one-based
`startLine` of the declaration. Use this location to navigate the decoded source.
The two source methods accept a project password as the last argument.
Only an explicit invocation runs code. Workbook downloads retain the original VBA.

## Install / build

The published package contains the generated ESM glue, `.d.ts`, and wasm
binary under `pkg/`. From a workspace checkout build it reproducibly with
pinned `wasm-pack 0.15.x`:

All package tooling, tests, type checks, and bundling use Bun 1.4.5
(`packageManager` in `package.json`); TypeScript is the source language and
`index.js`/`worker.js`/`examples/wasm-worker/main.js` are generated artifacts.

```sh
cd packages/teburu-wasm
bun install --frozen-lockfile
bun run build            # transpile TS + wasm-pack build crates/teburu-wasm --target web --release + wasm-opt -O2
bun run typecheck        # tsc --noEmit for API types, scripts, entrypoints, example, generated .d.ts
bun test                 # Bun ESM smoke + worker protocol tests
bun run test:pack        # bun pm pack + packed-artifact ESM smoke
bun run test:bundler     # Bun browser bundle smoke
bun run verify           # check the existing full pack and compare it with a fresh build
bun run test:repro       # build the full pack twice and compare WASM hashes
bun run test:e2e         # Playwright browser e2e (Chromium/Chrome)
bun run bench:browser -- --check
```

The default WASM build uses Rust `opt-level="s"` and limits inlining for single-caller and lightweight functions to keep the compressed package within its size budget.

The core pack uses Rust `opt-level="z"` with `wasm-opt -O2`.
`bun run build:packs core` checks import, ZIP bundle restoration, exact emission
and arithmetic on the generated core module. Use `TEBURU_WASM_SIZE=1 bun run build`
for Rust `opt-level="z"` with `wasm-opt -Oz`.
CI and size builds require Binaryen. If `wasm-opt` fails, the script stops
before it replaces any pack files. Only the default `pkg` output generates
the JavaScript entry points and worker demo.

Feature packs: `bun run build:packs` builds `pkg-core` (workbook facade core),
`pkg-functions` (full worksheet functions), `pkg-runtime` (functions + runtime
bindings), and `pkg` (full functions + runtime + VBA/forms) for
`xtask wasm size --check`. To build a subset, use `bun run build:packs core`
or `bun run build:packs functions runtime full`. You can also build one pack with
`TEBURU_WASM_OUT_DIR=pkg-core TEBURU_WASM_FEATURES="" bun run build`; the
feature names are `full-functions`, `runtime`, and `vba`.

## Quickstart (ESM / no bundler)

```js
import init, { Workbook, WorkbookRuntime } from '@teburu/wasm';

await init(); // or initSync({ module: wasmBytes }) / init({ module_or_path: ... })

const workbook = new Workbook(new Uint8Array(xlsxBytes));
console.log(workbook.info().capabilities);
workbook.recalculate();
console.log(workbook.getValue('Sheet1', 'A3')); // { kind: 'number', value: 19 }

const runtime = WorkbookRuntime.fromBytes(new Uint8Array(xlsxBytes), {
  inputs: [{ name: 'quantity', target: { kind: 'cell', sheet: 'Sheet1', cell: 'A1' }, value_type: { kind: 'number' } }],
  outputs: [{ name: 'total', target: { kind: 'cell', sheet: 'Sheet1', cell: 'A3' }, value_type: { kind: 'number' } }],
});
runtime.setInputs({ quantity: 5 });
runtime.run();
console.log(runtime.output('total'));
workbook.free();
runtime.free();
```

Use `new Workbook(bytes)` or `Workbook.import(bytes, options?)`; constructors
validate archive limits. Every fallible export throws a `TeburuError` (`name`,
`code`, `message`, `details`). Excel errors such as `#DIV/0!` are returned as
data (`{kind:"error", value:"#DIV/0!"}`), never thrown.

## Recalculate after a value edit

Use the same workbook handle for each edit. The first call prepares the
dependency graph. The second call can reuse results from the first call.

```ts
const book = Workbook.fromBytes(bytes)
try {
  book.recalculateProfiled({ incremental: true })
  book.setValue('Sheet1', 'A1', 5)
  const { profile } = book.recalculateProfiled({ incremental: true })
  console.log(profile.incremental, profile.evaluatedFormulas, profile.formulas)
} finally {
  book.free()
}
```

For an incremental calculation, the profile reports the time to find
affected formulas (`invalidationMs`), prepare the cache and order
(`schedulingMs`), evaluate formulas (`evaluationMs`) and finish the update
(`mergeMs`). These fields are zero for a full calculation.

The session uses extra memory for a workbook copy and the graph. Use
`recalculate()` for an explicit full calculation. Changing or clearing a
formula, custom environments, iterative calculation, blocked spills and
incomplete dynamic reference tracking require a full calculation. So do random
functions together with spills or dynamic references.

## Profile a full calculation

```ts
const book = Workbook.importProfiled(bytes)
try {
  const { profile } = book.recalculateProfiled()
  console.log(book.importProfile(), profile)
} finally {
  book.free()
}
```

These APIs require a host with `performance.now()`. The profile contains
counts and milliseconds. Each worksheet time excludes ZIP reads. A range
counts as one static dependency. Each built-in function entry contains its
call count and time including nested calls. Do not add these times together.
Use `exclusiveMs` to exclude nested built-in calls. Each `passStats` entry
contains elapsed milliseconds, reused results and two flags for changes to
dynamic references and spills. The preparation time includes `parseMs` for
ordinary formulas and `graphMs` for graph construction. Check `templateHits`,
`lookupBuilds`, `lookupHits`, `sumHits` and `arrayCells` to see which work
the engine repeats. `lookupRefusals` counts lookups that scanned the range
instead of using an index, keyed by reason, such as `pending_formula` or
`build_budget`. Worksheet times include `compactMs` for final cell storage.
Only copy the profiles when you share measurements. The full calculation
response can include cell data in diagnostics.

## Displaying cells

Use `workbook.readCells(sheet, "A1:L30")` for a grid page. This reads
stored cells and spilled values in row order. Each result is an array of tuples
`[address, value, formula, styleIndex]`. The value includes the most recent
calculation result when available. After an edit or a failed calculation, the
last results remain for cells that you did not edit. The formula and style index can be null.
For larger ranges, continue after the last address in each full batch.

```ts
let after: string | undefined
for (;;) {
  const batch = workbook.readCells(sheet, "A1:L500", after)
  for (const [address, value] of batch) console.log(address, value)
  if (batch.length < 1024) break
  after = batch[batch.length - 1]![0]
}
```

The [site viewer](../site) preloads WebAssembly. It shows saved values first
and recalculates in a worker after the first frame. Saved results can be
missing or out of date during this interval. Search scans the selected sheet
on request. Select **More → Performance** to see local timings, cell counts
and WebAssembly memory capacity. **Copy measurements** copies these metrics
without file names, formulas or cell values.

Use `workbook.cell(sheet, address)` to read one cell. The returned
`CellSnapshot.styleIndex` is the index of its explicit format, or `null`
if none is set. Use index 0 for the default format.

The style and number formatting methods require `full-functions`, enabled by default.
Use `workbook.cellStylesFor(Uint32Array.of(0, 7))` to resolve only two formats.
The result uses local component IDs and the requested order. Each request
accepts up to 1,024 IDs. For all formats, call `workbook.cellStyles()` once per workbook
and look up `styles.formats[cell.styleIndex ?? 0]`. The format refers to
shared fonts, fills, borders and number formats. If there is no styles part,
the format table is empty.

Use `workbook.formatNumber(value, code)` with a numeric value and an Excel
format code such as `0.00%`. It uses the workbook date system and returns
`undefined` on a format error. Keep the original value for edits.

## Running in a Web Worker

`@teburu/wasm/worker` is a module Web Worker with a JSON request/response
protocol and transferable `ArrayBuffer`s (no `SharedArrayBuffer`, threads, or
COOP/COEP requirement):

```js
const worker = new Worker(new URL('@teburu/wasm/worker', import.meta.url), { type: 'module' });
worker.postMessage({ id: 1, op: 'init', wasmBytes }); // transfer wasmBytes
worker.postMessage({ id: 2, op: 'load', bytes: workbookBytes }); // transfer
worker.postMessage({ id: 3, op: 'runtimeCreate', bytes: workbookBytes, manifest });
worker.postMessage({ id: 4, op: 'runtimeRun' });
worker.postMessage({ id: 5, op: 'runtimeRunWorkflow', name: 'prompt' });
worker.postMessage({ id: 6, op: 'runtimeProvideInputs', responses: { ask: 'Ada' } });
```

See `docs/WASM.md` and `examples/wasm-worker/` for the full op list, demo, and
cancellation via limits or `worker.terminate()`. The library never renders UI;
hosts render forms/messages from the returned DTOs.

## Memory and lifecycle

Every exported class has an explicit `free()` method and `[Symbol.dispose]()`
(`using` works in modern runtimes):

```js
using workbook = Workbook.fromBytes(bytes);
```

Call `free()` or `disposeAll` in the worker when replacing/discarding handles.
Wasm linear memory can grow to the peak working set (workbook + graph +
evaluation + bundle copies); see `docs/WASM.md` for guidance.

## Not bundled

No ambient filesystem, network, environment, clock, RNG, or UI access exists
in the engine. Host bridges inject deterministic clock/RNG/locale values and
resolve inputs/capabilities synchronously or via suspend/resume. `vbaProject.bin`
is strictly read-only; `Declare`/Win32, arbitrary COM/ActiveX, shell/process/
registry, and UI automation are denied with typed diagnostics; macros are never
auto-run.
