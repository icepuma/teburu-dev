import { test, expect } from 'bun:test'
import { chromium } from 'playwright'

test('inspect, recalculate, run VBA explicitly and reopen a saved copy', async () => {
    const browser = await chromium.launch()
    const server = Bun.serve({
        hostname: '127.0.0.1',
        port: 0,
        fetch(request) {
            const path = new URL(request.url).pathname
            return new Response(Bun.file('dist' + (path === '/' ? '/index.html' : path)))
        },
    })
    const page = await browser.newPage()
    page.setDefaultTimeout(6000)
    const click = (name: string) => page.getByRole('button', { name, exact: true }).click()
    const file = page.locator('input[type=file]')
    const cell = (address: string) => page.getByRole('button', { name: address, exact: true })
    const wait = (text: string) => page.getByText(text, { exact: true }).first().waitFor()
    page.on('pageerror', console.error)
    try {
        await page.goto(server.url.href)
        await page.waitForSelector('astro-island:not([ssr])')
        await cell('D2').waitFor()
        expect(
            await page
                .locator('body')
                .evaluate((el) => getComputedStyle(el).getPropertyValue('--colors-ink')),
        ).toBe('#1c2026')
        if (process.env.SITE_SCREENSHOTS) {
            await page.screenshot({ path: '/tmp/teburu-desktop.png' })
            await page.setViewportSize({ width: 390, height: 844 })
            await page.screenshot({ path: '/tmp/teburu-phone.png' })
            await page.setViewportSize({ width: 1280, height: 800 })
        }

        expect(await cell('D2').textContent()).toBe('36')
        await page.setViewportSize({ width: 390, height: 844 })
        const amount = await cell('D2').boundingBox()
        expect(amount!.x + amount!.width).toBeLessThan(375)
        await page.setViewportSize({ width: 1280, height: 800 })
        await click('B2')
        const editor = page.getByLabel('Cell value or formula')
        await editor.fill('5')
        await editor.press('Enter')
        await wait('60')
        expect(await cell('D7').textContent()).toBe('110')
        expect(await cell('D2').textContent()).toBe('60')
        await click('E2')
        await editor.fill('=D2+1')
        await click('Apply')
        await wait('61')
        await click('Formulas')
        await wait('=D2+1')
        await click('VBA')
        expect(await page.locator('h3').count()).toBe(0)
        await page.getByLabel('Arguments').fill('[2, 3]')
        await click('Run macro')
        await wait('Result (Long) 5')
        await page.locator('fieldset select').selectOption({ label: 'Module1.Ask' })
        await click('Run macro')
        await page.getByLabel('Your reply').fill('Ada')
        await click('Resume')
        await page.getByText(/Result .*Hello Ada/).waitFor()
        await click('Grid')
        const download = page.waitForEvent('download')
        await click('Download copy')
        const copy = await download
        const bytes = await Bun.file(await copy.path()).bytes()
        await click('Close workbook')
        await file.setInputFiles({
            name: copy.suggestedFilename(),
            mimeType: 'application/octet-stream',
            buffer: Buffer.from(bytes),
        })
        expect(await cell('D2').textContent()).toBe('60')
        expect(await cell('E2').textContent()).toBe('61')
        await click('Close workbook')
        await file.setInputFiles('../../crates/teburu-wasm/tests/fixtures/quote.xlsx')
        expect(await cell('A3').textContent()).toBe('19')
        await click('Close workbook')
        await file.setInputFiles({
            name: 'invalid.xlsx',
            mimeType: 'application/octet-stream',
            buffer: Buffer.from('bad'),
        })
        await page.getByRole('alert').waitFor()
    } catch (e) {
        console.error((await page.locator('body').innerText()).slice(0, 1200))
        throw e
    } finally {
        server.stop(true)
        await browser.close()
    }
}, 45000)

test('the published source archive contains the original file bytes', async () => {
    const archive = new Bun.Archive(await Bun.file('dist/site-source.tar.gz').bytes())
    const entries = await archive.files()
    for (const path of ['package.json', 'bun.lock', 'src/engine.ts', 'src/pages/index.astro']) {
        expect(entries.has(path)).toBe(true)
    }
    for (const [path, file] of entries) {
        expect(await file.bytes()).toEqual(await Bun.file(path).bytes())
    }
})
