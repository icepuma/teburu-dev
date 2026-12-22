import { test, expect } from 'bun:test'
import { chromium } from 'playwright'
import { importLimits } from './src/limits'

test('viewer allows five million cells and shares the expanded size limit across worksheets', () => {
    expect(importLimits.maxCells).toBe(5_000_000)
    expect(importLimits.maxUncompressedBytes).toBe(512 * 1024 * 1024)
    expect(importLimits.maxEntryBytes).toBe(importLimits.maxUncompressedBytes)
})

test('browsers cache hashed assets', async () => {
    expect(await Bun.file('dist/_headers').text()).toMatch(
        /\n\/_astro\/\*\n {2}Cache-Control: public, max-age=31536000, immutable\n/,
    )
})

test('inspect, recalculate, run VBA explicitly and reopen a saved copy', async () => {
    const policy = (await Bun.file('dist/_headers').text()).match(
        /Content-Security-Policy: (.+)/,
    )?.[1]
    if (!policy) throw new Error('Missing production content security policy')
    const browser = await chromium.launch()
    const server = Bun.serve({
        hostname: '127.0.0.1',
        port: 0,
        fetch(request) {
            const path = new URL(request.url).pathname
            return new Response(Bun.file('dist' + (path === '/' ? '/index.html' : path)), {
                headers: { 'Content-Security-Policy': policy },
            })
        },
    })
    const page = await browser.newPage({ colorScheme: 'light' })
    page.setDefaultTimeout(6000)
    const click = (name: string) => page.getByRole('button', { name, exact: true }).click()
    const file = page.locator('input[type=file]')
    const cell = (address: string) => page.locator('.grid button[data-cell="' + address + '"]')
    const wait = (text: string) => page.getByText(text, { exact: true }).first().waitFor()
    const checkChevron = async (label: string) => {
        const select = page.getByRole('combobox', { name: label, exact: true })
        await select.evaluate(async (el) => {
            const image = new Image()
            const url = getComputedStyle(el).backgroundImage.match(/^url\("(.+)"\)$/)?.[1]
            if (!url) throw new Error('Missing dropdown chevron')
            image.src = url
            await image.decode()
        })
    }
    page.on('pageerror', console.error)
    try {
        await page.goto(server.url.href)
        await page.waitForSelector('astro-island:not([ssr])')
        // The engine worker starts before the first workbook is opened.
        if (!page.workers().length) await page.waitForEvent('worker')
        await page.evaluate(() => document.fonts.ready)
        if (process.env.SITE_SCREENSHOTS) {
            await page.screenshot({ path: '/tmp/teburu-open.png' })
            await page.setViewportSize({ width: 390, height: 844 })
            await page.screenshot({ path: '/tmp/teburu-open-phone.png' })
            await page.setViewportSize({ width: 1280, height: 800 })
        }
        for (const [width, height] of [
            [1024, 640],
            [1280, 720],
            [1440, 900],
        ] as const) {
            await page.setViewportSize({ width, height })
            expect(await page.evaluate(() => document.documentElement.scrollHeight)).toBe(height)
        }
        expect(
            await page
                .getByRole('link')
                .evaluateAll(
                    (links) =>
                        links.length > 0 &&
                        links.every(
                            (link) =>
                                !link.textContent?.includes('↗') &&
                                getComputedStyle(link).textDecorationLine === 'underline',
                        ),
                ),
        ).toBe(true)
        const playground = page.getByRole('region', { name: 'Browser playground' })
        expect(await playground.getByRole('button', { name: 'Choose file' }).isVisible()).toBe(true)
        expect(
            await playground.getByRole('button', { name: 'Try the sample workbook' }).isVisible(),
        ).toBe(true)
        expect(await page.locator('.uses dt').count()).toBe(4)
        expect(await page.locator('.landing pre').count()).toBe(0)
        expect(
            await page.locator('.hero img').evaluate((el: HTMLImageElement) => el.naturalWidth),
        ).toBeGreaterThan(0)
        await page.setViewportSize({ width: 390, height: 844 })
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390)
        await page.setViewportSize({ width: 1280, height: 800 })
        const theme = page.getByRole('button', { name: 'Dark mode' })
        const colors = () =>
            page.locator('body').evaluate((el) => {
                const style = getComputedStyle(el)
                return [style.backgroundColor, style.color]
            })
        const paper = ['rgb(244, 239, 223)', 'rgb(32, 44, 51)']
        const indigo = ['rgb(16, 30, 43)', 'rgb(243, 237, 223)']
        expect(await colors()).toEqual(paper)
        await page.emulateMedia({ colorScheme: 'dark' })
        expect(await colors()).toEqual(indigo)
        await page.emulateMedia({ colorScheme: 'light' })
        await page.locator('.theme[aria-pressed=false]').waitFor()
        await theme.click()
        expect(await colors()).toEqual(indigo)
        await page.reload()
        await page.waitForSelector('astro-island:not([ssr])')
        expect(await colors()).toEqual(indigo)
        if (process.env.SITE_SCREENSHOTS) await page.screenshot({ path: '/tmp/teburu-night.png' })
        const chooser = page.waitForEvent('filechooser')
        await click('Choose file')
        await (
            await chooser
        ).setFiles({ name: 'empty.xlsx', mimeType: '', buffer: Buffer.alloc(0) })
        await wait('This file is empty. Choose another workbook.')
        await file.setInputFiles({
            name: 'notes.txt',
            mimeType: 'text/plain',
            buffer: Buffer.from('hi'),
        })
        await wait('Choose an .xlsx, .xlsm, .xltx or .xltm file.')
        await page.evaluate(() => {
            const dataTransfer = new DataTransfer()
            dataTransfer.items.add(new File([new Uint8Array(50 * 1024 * 1024 + 1)], 'large.xlsx'))
            window.dispatchEvent(new DragEvent('drop', { dataTransfer }))
        })
        await wait('Choose a workbook of 50 MiB or less.')
        // Hold the sample download until Cancel is clicked, regardless of the asset name.
        const sampleUrl = '**/*.xlsm'
        await page.route(sampleUrl, () => {})
        const sampleRequest = page.waitForRequest(sampleUrl)
        await click('Try the sample workbook')
        await sampleRequest
        await click('Cancel')
        expect(await page.getByRole('button', { name: 'Choose file' }).isEnabled()).toBe(true)
        await page.unroute(sampleUrl)
        await click('Try the sample workbook')
        await cell('D2').waitFor()
        const header = () =>
            cell('B1').evaluate((el) => {
                const css = getComputedStyle(el)
                return [css.backgroundColor, css.color, css.fontWeight, css.textAlign]
            })
        const expectedHeader = ['rgb(22, 90, 96)', 'rgb(255, 255, 255)', '700', 'center']
        expect(await header()).toEqual(expectedHeader)
        expect(await cell('C7').evaluate((el) => getComputedStyle(el).borderTopWidth)).toBe('2px')
        const tab = page
            .getByRole('navigation', { name: 'Sheets' })
            .getByRole('button', { name: 'Sheet1' })
        expect(await tab.getAttribute('aria-pressed')).toBe('true')
        await checkChevron('More views')
        expect(await colors()).toEqual(indigo)
        if (process.env.SITE_SCREENSHOTS)
            await page.screenshot({ path: '/tmp/teburu-night-grid.png' })
        await theme.click()
        expect(await colors()).toEqual(paper)
        await checkChevron('More views')
        if (process.env.SITE_SCREENSHOTS) {
            await page.screenshot({ path: '/tmp/teburu-desktop.png' })
            await page.setViewportSize({ width: 390, height: 844 })
            await page.screenshot({ path: '/tmp/teburu-phone.png' })
            await page.setViewportSize({ width: 1280, height: 800 })
        }

        expect(await cell('D2').textContent()).toBe('$36.00')
        await page.setViewportSize({ width: 390, height: 844 })
        const filename = await page.locator('.filename strong').boundingBox()
        const open = await page.locator('.open-file').boundingBox()
        expect(filename!.x + filename!.width).toBeLessThan(open!.x)
        const amount = await cell('D2').boundingBox()
        expect(amount!.x + amount!.width).toBeLessThan(375)
        await page.setViewportSize({ width: 1280, height: 800 })
        const address = page.getByLabel('Go to cell')
        const search = page.getByLabel('Search cells')
        const selected = (key: string) =>
            page.locator('.grid button[aria-pressed=true][data-cell="' + key + '"]').waitFor()
        await cell('C2').click()
        expect(await cell('C2').textContent()).toBe('$12.00')
        expect(await page.getByLabel('Cell value or formula').inputValue()).toBe('12')
        await cell('D2').click()
        await page.keyboard.press('Control+f')
        expect(await search.evaluate((el) => el === document.activeElement)).toBe(true)
        await search.fill('$36.00')
        await search.press('Enter')
        await selected('D2')
        expect(await address.inputValue()).toBe('D2')
        await search.fill('pencil')
        await search.press('Enter')
        await selected('A3')
        expect(await address.inputValue()).toBe('A3')
        await search.fill('=B')
        await click('Previous match')
        await selected('D6')
        expect(await address.inputValue()).toBe('D6')
        await click('Next match')
        await selected('D2')
        expect(await address.inputValue()).toBe('D2')
        await search.clear()
        await address.fill('XFE1')
        await address.press('Enter')
        await page.getByRole('alert').waitFor()
        await address.fill('l30')
        await address.press('Enter')
        await page.keyboard.press('ArrowRight')
        await page.keyboard.press('ArrowDown')
        expect(await address.inputValue()).toBe('M31')
        await click('Previous rows')
        await click('Previous columns')
        await cell('B2').dblclick()
        const inline = page.getByLabel('Edit B2')
        await inline.fill('99')
        await inline.press('Escape')
        expect(await cell('B2').textContent()).toBe('3')
        expect(await cell('D2').getAttribute('aria-label')).toBe('D2, $36.00')
        expect(await cell('L30').getAttribute('aria-label')).toBe('L30')
        // Worker replies are tasks, so the grid stays busy for this whole script.
        const moved = await page.evaluate(async () => {
            const recalculate = document.querySelector<HTMLButtonElement>(
                '[aria-label="Recalculate"]',
            )!
            const active = () => document.querySelector<HTMLElement>('.grid [aria-pressed=true]')!
            const render = async () => {
                for (let i = 0; i < 20; i++) await null
            }
            recalculate.click()
            await render()
            active().dispatchEvent(
                new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }),
            )
            await render()
            return [recalculate.disabled, active().dataset.cell]
        })
        expect(moved).toEqual([true, 'B3'])
        await page.locator('[aria-label="Recalculate"]:enabled').waitFor()
        await cell('B2').click()
        await cell('B2').press('5')
        await inline.press('Enter')
        const editor = page.getByLabel('Cell value or formula')
        await wait('$60.00')
        await page.getByText(/Unsaved edits/).waitFor()
        expect(await cell('D7').textContent()).toBe('$110.00')
        expect(await cell('D2').textContent()).toBe('$60.00')
        await page.getByLabel('More views').selectOption('Performance')
        await page.getByRole('heading', { name: 'Incremental calculation' }).waitFor()
        await page.getByText('Find affected formulas', { exact: true }).waitFor()
        await page.getByText('Update results and dependencies', { exact: true }).waitFor()
        await click('Sheet')
        page.once('dialog', (dialog) => dialog.accept())
        await file.setInputFiles({
            name: 'broken.xlsx',
            mimeType: 'application/octet-stream',
            buffer: Buffer.from('broken'),
        })
        await page.getByText(/Could not open broken/).waitFor()
        expect(await cell('D2').textContent()).toBe('$60.00')
        await cell('E2').click()
        await editor.fill('=D2+1')
        await click('Apply')
        await wait('61')
        await page.getByLabel('More views').selectOption('Formulas')
        await wait('=D2+1')
        await click('D7')
        expect(await address.inputValue()).toBe('D7')
        expect(await editor.inputValue()).toBe('=SUM(D2:D6)')
        await page.getByLabel('More views').selectOption('Details')
        await wait('Workbook sheets')
        await page.getByLabel('More views').selectOption('Performance')
        const panel = page.getByRole('region', { name: 'Performance' })
        await panel.getByText('Full calculation').waitFor()
        await panel.getByText('First grid display').waitFor()
        expect(await panel.locator('dd').first().textContent()).toMatch(/^[0-9.]+ ms$/)
        expect(await panel.textContent()).not.toMatch(/Stationery|Notebook|SUM\(|Sheet1/)
        await page.context().grantPermissions(['clipboard-write', 'clipboard-read'])
        await click('Copy measurements')
        const copied = await page.evaluate(() => navigator.clipboard.readText())
        expect(copied).toContain('First grid display')
        for (const label of ['Worker startup', 'Result transfer', 'Rendering'])
            expect(copied).toMatch(new RegExp(label + '  [0-9.]+ ms'))
        expect(copied).toContain('Worksheet 1 XML')
        expect(copied).toContain('Static dependencies')
        expect(copied).toContain('SUM ×')
        expect(copied).toContain('SUM alone')
        expect(copied).toContain('Results reused')
        expect(copied).toContain('Cells decoded directly')
        expect(copied).not.toMatch(/Stationery|Notebook|SUM\(|Sheet1/)
        if (process.env.SITE_SCREENSHOTS)
            await page.screenshot({ path: '/tmp/teburu-performance.png' })
        await click('Sheet')
        expect(await address.inputValue()).toBe('D7')
        await click('Macros')
        const macro = page.getByRole('combobox', { name: 'Macro', exact: true })
        const source = page.getByLabel('VBA source', { exact: true })
        const original = await source.inputValue()
        await checkChevron('Macro')
        await theme.click()
        await checkChevron('Macro')
        expect(await colors()).toEqual(indigo)
        expect(await source.inputValue()).toBe(original)
        if (process.env.SITE_SCREENSHOTS)
            await page.screenshot({ path: '/tmp/teburu-night-macros.png' })
        await theme.click()
        expect(original).toContain('Add = a + b')
        expect(await macro.evaluate((el) => getComputedStyle(el).appearance)).toBe('none')
        await page.emulateMedia({ forcedColors: 'active' })
        expect(await macro.evaluate((el) => getComputedStyle(el).appearance)).toBe('auto')
        await page.emulateMedia({ forcedColors: 'none' })
        expect(await page.locator('h3').count()).toBe(0)
        await click('Run macro')
        await wait('Result 5')
        await page.getByLabel('Use sheet values').check()
        const useCell = page.getByRole('button', { name: /Use selected cell for/ })
        await cell('B2').click()
        await useCell.first().click()
        await cell('C2').click()
        await useCell.nth(1).click()
        await click('Run macro')
        await wait('Result 17')
        await page.getByLabel('Use sheet values').uncheck()
        if (process.env.SITE_SCREENSHOTS) {
            await page.screenshot({ path: '/tmp/teburu-vba.png' })
        }
        await page.setViewportSize({ width: 390, height: 844 })
        if (process.env.SITE_SCREENSHOTS)
            await page.screenshot({ path: '/tmp/teburu-vba-phone.png' })
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390)
        await page.setViewportSize({ width: 1280, height: 800 })
        await page.getByText('Advanced options').click()
        await page.getByLabel('JSON arguments').check()
        await page.getByLabel('Arguments as a JSON array').fill('[2, 3]')
        await click('Run macro')
        await wait('Result 5')
        await page.getByLabel('JSON arguments').uncheck()
        await page.getByText('Advanced options').click()
        const syntax = page.locator('.syntax')
        expect(await syntax.textContent()).toBe(original)
        expect(await syntax.locator('.procedure').first().textContent()).toBe('Add')
        const draft = `dIm x As String
\tx = "日本 ""<img>"" ' text" ' note
Rem comment
x = &HFF`
        await source.fill(draft)
        expect(await syntax.textContent()).toBe(draft)
        expect(await syntax.locator('.keyword').first().textContent()).toBe('dIm')
        expect(await syntax.locator('.string').textContent()).toContain('<img>')
        expect(await syntax.locator('.comment').allTextContents()).toEqual([
            "' note",
            'Rem comment',
        ])
        expect(await syntax.locator('.literal').textContent()).toBe('&HFF')
        await source.fill('\n'.repeat(60) + ' '.repeat(240) + draft)
        await source.evaluate((el) => {
            el.scrollTop = el.scrollHeight
            el.scrollLeft = 120
        })
        await syntax.locator('.literal').waitFor()
        await page.waitForFunction(() =>
            document.querySelector<HTMLElement>('.syntax')?.style.transform.includes('-120px'),
        )
        expect(await syntax.textContent()).toMatch(/dIm x As String/)
        await source.fill('Function Bad(')
        await click('Apply and run')
        await page.getByRole('alert').waitFor()
        expect(await page.locator('.report').count()).toBe(0)
        expect(await macro.isDisabled()).toBe(true)
        await click('Discard draft')
        expect(await source.inputValue()).toBe(original)
        await source.fill(original.replace('Add = a + b', 'Add = a * b'))
        await click('Apply and run')
        await page.getByText(/· Changes applied/).waitFor()
        await wait('Result 60')
        const line = page.getByLabel('Go to line')
        await line.fill('4')
        await line.press('Enter')
        expect(await source.evaluate((el) => el.scrollTop)).toBe(0)
        expect(
            await source.evaluate((el: HTMLTextAreaElement) =>
                el.value.slice(el.selectionStart).trimStart().startsWith('Add = a * b'),
            ),
        ).toBe(true)
        if (process.env.SITE_SCREENSHOTS) {
            await page.screenshot({ path: '/tmp/teburu-source.png' })
        }
        await page.setViewportSize({ width: 390, height: 844 })
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390)
        await page.setViewportSize({ width: 1280, height: 800 })
        const exported = page.waitForEvent('download')
        await click('Download code')
        const moduleFile = await exported
        expect(moduleFile.suggestedFilename()).toBe('Module1.bas')
        expect(await Bun.file(await moduleFile.path()).text()).toContain('Add = a * b')
        await source.fill(
            (await source.inputValue()) +
                '\nPublic Function Answer() As Long\nAnswer = 42\nEnd Function\n',
        )
        await click('Apply changes')
        await macro.selectOption({ label: 'Module1.Answer' })
        expect(await source.evaluate((el) => el.scrollTop)).toBeGreaterThan(0)
        await click('Run macro')
        await wait('Result 42')
        await source.fill(
            (await source.inputValue()).replace('Answer()', 'Answer(ByVal n As Long)'),
        )
        await click('Apply and run')
        await page.getByText(/The macro or its inputs changed/).waitFor()
        expect(await page.locator('.report').count()).toBe(0)
        await page.getByLabel('n', { exact: true }).fill('3')
        await click('Run macro')
        await wait('Result 42')
        await macro.selectOption({ label: 'Module1.Ask' })
        expect(
            await source.evaluate((el: HTMLTextAreaElement) =>
                el.value.slice(el.selectionStart).startsWith('Public Function Ask'),
            ),
        ).toBe(true)
        await click('Run macro')
        await page.getByLabel('Your reply').fill('Ada')
        await click('Resume')
        await page.getByText(/Result .*Hello Ada/).waitFor()
        await click('Sheet')
        const download = page.waitForEvent('download')
        await click('Download copy')
        const copy = await download
        const bytes = await Bun.file(await copy.path()).bytes()
        page.once('dialog', (dialog) => dialog.accept())
        await click('Close workbook')
        await file.setInputFiles({
            name: copy.suggestedFilename(),
            mimeType: 'application/octet-stream',
            buffer: Buffer.from(bytes),
        })
        await cell('D2')
            .filter({ hasText: /^\$60\.00$/ })
            .waitFor()
        expect(await cell('D2').textContent()).toBe('$60.00')
        expect(await header()).toEqual(expectedHeader)
        await cell('E2').filter({ hasText: /^61$/ }).waitFor()
        expect(await cell('E2').textContent()).toBe('61')
        await click('Macros')
        expect(await source.inputValue()).toBe(original)
        await click('Close workbook')
        const quote = await Bun.file('../../crates/teburu-wasm/tests/fixtures/quote.xlsx').bytes()
        await page.evaluate(() => {
            const dataTransfer = new DataTransfer()
            for (const name of ['one.xlsx', 'two.xlsx']) {
                dataTransfer.items.add(new File(['test'], name))
            }
            window.dispatchEvent(new DragEvent('drop', { dataTransfer }))
        })
        await wait('Choose one workbook at a time.')
        // Hold the first calculation until the cached grid is visible and an edit has started.
        await page.evaluate(() => {
            const post = Worker.prototype.postMessage
            Worker.prototype.postMessage = function (message: any) {
                if (message.action === 'background') {
                    Worker.prototype.postMessage = post
                    document.documentElement.dataset.held = 'true'
                    window.addEventListener(
                        'release-calculation',
                        () => this.postMessage(message),
                        { once: true },
                    )
                } else post.call(this, message)
            }
        })
        const transfer = await page.evaluateHandle((bytes) => {
            const data = new DataTransfer()
            data.items.add(new File([new Uint8Array(bytes)], 'quote.xlsx'))
            return data
        }, Array.from(quote))
        await page.locator('header').dispatchEvent('dragover', { dataTransfer: transfer })
        await wait('Drop to open')
        await page.locator('header').dispatchEvent('drop', { dataTransfer: transfer })
        expect(await cell('A3').textContent()).toBe('')
        await cell('A1').dblclick()
        const draftCell = page.getByLabel('Edit A1')
        await draftCell.fill('123')
        await page.waitForFunction(() => document.documentElement.dataset.held === 'true')
        await page.evaluate(() => window.dispatchEvent(new Event('release-calculation')))
        await cell('A3').filter({ hasText: /^19$/ }).waitFor()
        expect(await draftCell.inputValue()).toBe('123')
        await draftCell.press('Escape')
        expect(await cell('A3').textContent()).toBe('19')
        expect(await page.getByRole('button', { name: 'Macros', exact: true }).count()).toBe(0)
        expect(await page.getByRole('button', { name: 'VBA code', exact: true }).count()).toBe(0)
        // Queue Enter immediately behind calculation. Hold the next navigation until editing.
        await page.evaluate(() => {
            const post = Worker.prototype.postMessage
            let calculate: (() => void) | undefined
            Worker.prototype.postMessage = function (message: any) {
                if (message.action === 'background') {
                    calculate = () => post.call(this, message)
                    document.documentElement.dataset.queued = 'true'
                } else if (message.action === 'search' && message.index != null) {
                    if (calculate) {
                        calculate()
                        calculate = undefined
                        post.call(this, message)
                    } else {
                        Worker.prototype.postMessage = post
                        window.addEventListener('release-search', () => this.postMessage(message), {
                            once: true,
                        })
                    }
                } else post.call(this, message)
            }
        })
        await page.locator('header').dispatchEvent('drop', { dataTransfer: transfer })
        await page.waitForFunction(() => document.documentElement.dataset.queued === 'true')
        await search.fill('19')
        await search.press('Enter')
        await selected('A3')
        await search.fill('B1')
        await search.press('Enter')
        await cell('A1').dblclick()
        await draftCell.fill('456')
        await page.evaluate(() => window.dispatchEvent(new Event('release-search')))
        await wait('1 found')
        await selected('A1')
        expect(await draftCell.inputValue()).toBe('456')
        await draftCell.press('Escape')
        await search.clear()
        await address.fill('M1035')
        await address.press('Enter')
        await cell('M1035').waitFor()
        await page.waitForFunction(
            () =>
                !document.querySelector<HTMLInputElement>('[aria-label="Cell value or formula"]')
                    ?.disabled,
        )
        await editor.fill('Far away')
        await click('Apply')
        await wait('Far away')
        await address.fill('A1')
        await address.press('Enter')
        await cell('A1').filter({ hasText: /^2$/ }).waitFor()
        await search.fill('Far away')
        await search.press('Enter')
        await selected('M1035')
        await cell('M1035').filter({ hasText: 'Far away' }).waitFor()
        expect(await editor.inputValue()).toBe('Far away')
        page.once('dialog', (dialog) => dialog.accept())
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

test('close the workbook after a WebAssembly trap', async () => {
    const browser = await chromium.launch()
    const server = Bun.serve({
        hostname: '127.0.0.1',
        port: 0,
        async fetch(request) {
            const path = new URL(request.url).pathname
            const asset = Bun.file('dist' + (path === '/' ? '/index.html' : path))
            if (!/\/engine-[^/]+\.js$/.test(path)) return new Response(asset)
            // Make Download fail as it does when the engine traps.
            const trap = `const post = self.postMessage.bind(self);
                self.postMessage = (message) => {
                    if (message.bytes) throw new WebAssembly.RuntimeError('unreachable');
                    post(message);
                };`
            return new Response(trap + (await asset.text()), {
                headers: { 'Content-Type': 'text/javascript' },
            })
        },
    })
    try {
        const page = await browser.newPage()
        page.setDefaultTimeout(6000)
        await page.goto(server.url.href)
        await page.waitForSelector('astro-island:not([ssr])')
        await page.getByRole('button', { name: 'Try the sample workbook' }).click()
        await page.locator('.grid button[data-cell="D2"]').waitFor()
        await page.getByRole('button', { name: 'Download copy' }).click()
        await page.getByText('The workbook engine stopped. Reopen your workbook.').waitFor()
        expect(await page.locator('.grid').count()).toBe(0)
    } finally {
        await browser.close()
        server.stop(true)
    }
}, 30000)
