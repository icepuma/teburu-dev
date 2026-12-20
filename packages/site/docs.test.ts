import { expect, test } from 'bun:test'
import { chromium } from 'playwright'

function serveDist() {
    return Bun.serve({
        hostname: '127.0.0.1',
        port: 0,
        fetch(request) {
            const pathname = new URL(request.url).pathname
            let file = pathname === '/' ? '/index.html' : pathname
            if (file.endsWith('/')) file += 'index.html'
            return new Response(Bun.file('dist' + file))
        },
    })
}

test('docs page renders the OKF bundle and filters the function catalog', async () => {
    const browser = await chromium.launch()
    const server = serveDist()
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
    page.setDefaultTimeout(6000)
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    try {
        await page.goto(server.url.href + 'docs/')
        await page.waitForSelector('astro-island:not([ssr])')
        expect(await page.locator('h1').innerText()).toContain('Worksheet functions')
        expect(await page.locator('.coverage-list').innerText()).toContain('507')
        expect(await page.locator('.coverage-list').innerText()).toContain('16')
        expect(await page.locator('.coverage-list').innerText()).toContain('3')
        expect(
            await page.locator('a[href^="http"]').evaluateAll((links) =>
                links.every(
                    (link) =>
                        link.getAttribute('target') === '_blank' &&
                        link.getAttribute('rel') === 'noopener noreferrer' &&
                        link.getAttribute('referrerpolicy') === 'no-referrer',
                ),
            ),
        ).toBe(true)
        expect(
            await page.locator('a').evaluateAll((links) =>
                links.every(
                    (link) => getComputedStyle(link).textDecorationLine === 'underline',
                ),
            ),
        ).toBe(true)
        expect(await page.locator('#usage .prose pre').count()).toBeGreaterThan(0)
        expect(await page.locator('#gaps .prose table').count()).toBeGreaterThanOrEqual(2)
        expect(await page.locator('#verification .prose table').count()).toBe(1)
        expect(await page.locator('.catalog-table tbody tr').count()).toBe(30)
        expect(await page.locator('.catalog-summary p').innerText()).toContain('30 of 526')

        const search = page.locator('.search-field input')
        await search.fill('WEBSERVICE')
        await page.waitForFunction(
            () => document.querySelectorAll('.catalog-table tbody tr').length === 1,
        )
        expect(await page.locator('.catalog-table tbody tr').innerText()).toContain(
            'capability-gated',
        )
        expect(await page.locator('.catalog-table tbody tr').innerText()).toContain('network')
        expect(
            await page
                .locator('.catalog-table tbody tr .fn-name a')
                .first()
                .getAttribute('href'),
        ).toMatch(/^https:\/\/support\.microsoft\.com\//)
        expect(
            await page.locator('.catalog-table tbody tr').evaluateAll((rows) =>
                rows.every((row) => {
                    const hrefs = [...row.querySelectorAll('a')].map((link) =>
                        link.getAttribute('href'),
                    )
                    return new Set(hrefs).size === hrefs.length
                }),
            ),
        ).toBe(true)

        await search.fill('')
        await page.locator('.family-button', { hasText: 'Cube and OLAP' }).click()
        await page.waitForFunction(
            () => document.querySelectorAll('.catalog-table tbody tr').length === 7,
        )
        expect(await page.locator('.catalog-summary p').innerText()).toContain('7 of 7')

        await page.locator('.select-field select').selectOption('capability_gated')
        await page.waitForFunction(
            () => document.querySelectorAll('.catalog-table tbody tr').length === 7,
        )
        await page.locator('.clear-button').first().click()
        await page.waitForFunction(
            () => document.querySelectorAll('.catalog-table tbody tr').length === 30,
        )

        await page.locator('.search-field input').fill('no-such-function')
        await page.locator('.catalog-empty').waitFor()
        expect(await page.locator('.catalog-empty').innerText()).toContain('No functions match')
        await page.locator('.catalog-empty .clear-button').click()
        await page.waitForFunction(
            () => document.querySelectorAll('.catalog-table tbody tr').length === 30,
        )

        await page.setViewportSize({ width: 390, height: 844 })
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390)
        await page.evaluate(() => {
            document.documentElement.style.colorScheme = 'light'
        })
        await page.locator('button.theme').click()
        expect(await page.evaluate(() => document.documentElement.style.colorScheme)).toBe('dark')
        expect(await page.evaluate(() => localStorage.getItem('teburu-theme'))).toBe('dark')
        expect(errors).toEqual([])
    } finally {
        await browser.close()
        server.stop(true)
    }
})

test('main page links to /docs/', async () => {
    const browser = await chromium.launch()
    const server = serveDist()
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
    try {
        await page.goto(server.url.href)
        await page.waitForSelector('astro-island:not([ssr])')
        const hrefs = await page
            .getByRole('link', { name: 'Docs', exact: true })
            .evaluateAll((links) => links.map((link) => link.getAttribute('href')))
        expect(hrefs).toContain('/docs/')
        expect(
            await page.locator('a[href^="http"]').evaluateAll((links) =>
                links.every(
                    (link) =>
                        link.getAttribute('target') === '_blank' &&
                        link.getAttribute('rel') === 'noopener noreferrer' &&
                        link.getAttribute('referrerpolicy') === 'no-referrer',
                ),
            ),
        ).toBe(true)
    } finally {
        await browser.close()
        server.stop(true)
    }
})
