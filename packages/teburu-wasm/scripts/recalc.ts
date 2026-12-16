// Run the same full passes as the native recalc example. Serve only the selected local artifacts.
import path from 'node:path';
import { chromium } from 'playwright';

const [, , pkg, ...files] = process.argv;
if (!pkg || !files.length) throw Error('usage: bun scripts/recalc.ts <pkg> <file.xlsx> ...');
const browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_EXECUTABLE });
try {
    console.error('Chromium', browser.version());
    const page = await browser.newPage();
    await page.route('**/*', (route) => {
        switch (new URL(route.request().url()).pathname) {
            case '/':
                return route.fulfill({ contentType: 'text/html', body: '<input type=file>' });
            case '/teburu_wasm.js':
                return route.fulfill({
                    path: path.join(pkg, 'teburu_wasm.js'),
                    contentType: 'text/javascript',
                });
            case '/teburu_wasm_bg.wasm':
                return route.fulfill({
                    path: path.join(pkg, 'teburu_wasm_bg.wasm'),
                    contentType: 'application/wasm',
                });
            default:
                return route.abort();
        }
    });
    await page.goto('https://bench.invalid/');
    for (const file of files) {
        await page.locator('input').setInputFiles(file);
        const result = await page.evaluate(async () => {
            const url = '/teburu_wasm.js';
            const { default: init, Workbook } = await import(url);
            await init();
            const bytes = await document.querySelector('input').files[0].arrayBuffer();
            const book = new Workbook(new Uint8Array(bytes));
            try {
                const times: number[] = [];
                let calc;
                for (let i = 0; i < 6; i++) {
                    const start = performance.now();
                    calc = book.recalculate();
                    if (i) times.push(performance.now() - start);
                    if (calc.diagnostics.length) throw Error('unexpected calculation diagnostic');
                }
                let count = 0,
                    sum = 0;
                for (const sheet of book.sheetNames()) {
                    let after: string | undefined;
                    for (;;) {
                        const rows = book.readCells(sheet, 'A1:XFD1048576', after);
                        for (const [, value, formula] of rows) {
                            if (formula == null) continue;
                            if (value.kind !== 'number') throw Error('expected numeric result');
                            sum += value.value;
                            count++;
                        }
                        if (rows.length < 1024) break;
                        after = rows.at(-1)[0];
                    }
                }
                if (count !== calc.evaluatedCells) throw Error('formula count mismatch');
                return [count, sum, times.sort((a, b) => a - b)[2].toFixed(3)];
            } finally {
                book.free();
            }
        });
        console.log(file, ...result);
    }
} finally {
    await browser.close();
}
