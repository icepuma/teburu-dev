// Static ESM wrapper over the wasm-pack generated module in ./pkg/.
// Source for the generated `index.js` npm artifact; run `bun run build` in this
// package after editing. Generated `pkg/` files are never hand-edited.
export * from './pkg/teburu_wasm.js';
export { default } from './pkg/teburu_wasm.js';
