import init, { VERSION, Workbook, WorkbookRuntime } from '@teburu/wasm';

const status = document.getElementById('status');
async function main(): Promise<void> {
  await init();
  if (status) status.textContent = `teburu-wasm ${VERSION()} bundled`;
  (globalThis as any).__TEBURU_BUNDLER_SMOKE__ = { VERSION, Workbook, WorkbookRuntime };
}
main().catch((error) => {
  if (status) status.textContent = `error: ${error?.message ?? error}`;
});
