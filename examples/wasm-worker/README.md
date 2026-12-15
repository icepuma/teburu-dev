# Web Worker demo

Serves as a minimal host UI for `@teburu/wasm/worker`. The demo renders its own
host UI; the library never renders UI.

```sh
# from the repository root, after building the package
(cd packages/teburu-wasm && bun install --frozen-lockfile && bun run build)
python3 -m http.server 8080
# open http://localhost:8080/examples/wasm-worker/
```

Choose `crates/teburu-wasm/tests/fixtures/quote.xlsx` (or `macro.xlsm`), then
use the buttons to load, recalculate, edit, emit, export/import a bundle, create
a runtime, run the built-in prompt/form/capability workflows, and run VBA macros.
All heavy work happens in the module worker; bytes transfer as `ArrayBuffer`s
and no `SharedArrayBuffer` or COOP/COEP headers are needed. Cancellation is via
limits passed in options (e.g. `limits: { maxEvalSteps: ... }` /
`{ limits: { maxSteps: ... } }` for VBA) or `worker.terminate()`.
