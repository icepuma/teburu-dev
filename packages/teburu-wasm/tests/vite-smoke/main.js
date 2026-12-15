import init, { VERSION, Workbook, WorkbookRuntime } from '@teburu/wasm';

const status = document.getElementById('status');
async function main() {
  await init();
  status.textContent = `teburu-wasm ${VERSION()} bundled`;
  globalThis.__TEBURU_VITE_SMOKE__ = { VERSION, Workbook, WorkbookRuntime };
}
main().catch((error) => {
  status.textContent = `error: ${error?.message ?? error}`;
});
