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

## Install / build

The published package contains the generated ESM glue, `.d.ts`, and wasm
binary under `pkg/`. From a workspace checkout build it reproducibly with
pinned `wasm-pack 0.15.x`:

```sh
cd packages/teburu-wasm
npm run build            # wasm-pack build crates/teburu-wasm --target web --release + wasm-opt -O3
npm run typecheck
npm test                 # Node ESM smoke + worker protocol tests
npm run test:pack        # npm pack + packed-artifact Node ESM smoke
```

Size-oriented builds: `TEBURU_WASM_SIZE=1 npm run build` uses `wasm-opt -Oz`.
Feature packs: `TEBURU_WASM_FEATURES=runtime npm run build` (or `vba`, or
empty for the core workbook facade).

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
