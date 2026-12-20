import { expect, test } from 'bun:test'
import fs from 'node:fs'
import path from 'node:path'
import { loadOkfBundle, okfTrustTier, parseFrontmatter, renderMarkdown } from './src/okf'
import type { FunctionState } from './src/okf-types'

const repoRoot = path.resolve(import.meta.dir, '../..')
const okfRoot = path.join(repoRoot, 'docs/okf')

function markdownFiles(dir: string): string[] {
    return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
        const full = path.join(dir, entry.name)
        if (entry.isDirectory()) return markdownFiles(full)
        return entry.name.endsWith('.md') ? [full] : []
    })
}

test('docs/okf is a conformant OKF v0.3 bundle with the expected catalog', () => {
    const bundle = loadOkfBundle()
    expect(bundle.index.frontmatter.okf_version).toBe('0.3')
    expect(bundle.index.frontmatter.title).toBe('Teburu worksheet functions')
    expect(bundle.index.frontmatter.description).toContain('Excel worksheet functions')
    expect(bundle.index.frontmatter.license).toBe('AGPL-3.0-or-later')
    expect(bundle.functions.okf_version).toBe('0.3')
    expect(bundle.functions.functions).toHaveLength(526)
    expect(bundle.functions.families).toHaveLength(14)
    expect(bundle.functions.counts.supported).toBe(507)
    expect(bundle.functions.counts.capability_gated).toBe(16)
    expect(bundle.functions.counts.excluded_by_adr).toBe(3)
    expect(bundle.functions.counts.conformance_pending).toBe(0)
    expect(bundle.functions.counts.not_started).toBe(0)
    expect(
        bundle.functions.functions.every((entry) =>
            entry.documentation_url.startsWith('https://support.microsoft.com/'),
        ),
    ).toBe(true)
    const extensions = bundle.functions.functions.filter((entry) =>
        entry.documentation_note?.includes('Teburu extension'),
    )
    expect(extensions.map((entry) => entry.name).sort()).toEqual([
        'LAPLACE.DIST',
        'LOGISTIC.DIST',
        'UNIFORM.DIST',
    ])
    expect(
        bundle.families['families/math'].raw.includes(
            'https://support.microsoft.com/en-us/excel/functions/abs-function',
        ),
    ).toBe(true)

    for (const file of markdownFiles(okfRoot)) {
        const relative = path.relative(okfRoot, file)
        const raw = fs.readFileSync(file, 'utf8')
        if (relative === 'log.md') {
            expect(raw.startsWith('---')).toBe(false)
            expect(raw).toMatch(/^# Bundle update log\n\n## \d{4}-\d{2}-\d{2}\n/)
            continue
        }
        const { frontmatter } = parseFrontmatter(raw)
        if (relative === 'index.md') {
            expect(frontmatter.okf_version).toBe('0.3')
            continue
        }
        expect(frontmatter.type, `${relative} needs a type`).toBeTruthy()
        expect(frontmatter.title, `${relative} needs a title`).toBeTruthy()
        expect(frontmatter.description, `${relative} needs a description`).toBeTruthy()
    }

    const inventory = JSON.parse(
        fs.readFileSync(path.join(repoRoot, 'docs/functions/inventory.json'), 'utf8'),
    ) as { functions: Array<{ name: string; state: FunctionState }> }
    expect(inventory.functions).toHaveLength(bundle.functions.functions.length)
    const byName = new Map(bundle.functions.functions.map((entry) => [entry.name, entry]))
    for (const entry of inventory.functions) {
        expect(byName.get(entry.name)?.state).toBe(entry.state)
    }
})

test('internal OKF links resolve to bundle files', () => {
    for (const file of markdownFiles(okfRoot)) {
        const relative = path.relative(okfRoot, file)
        const raw = fs.readFileSync(file, 'utf8')
        for (const match of raw.matchAll(/\]\(([^)\s]+)\)/g)) {
            const target = match[1]
            if (/^(https?:|mailto:|#)/.test(target)) continue
            const [withoutFragment] = target.split('#')
            const resolved = path.resolve(path.dirname(file), withoutFragment)
            expect(fs.existsSync(resolved), `${relative} -> ${target}`).toBe(true)
        }
    }
})

test('OKF trust tiers only count current verification events', () => {
    const generated = { by: 'process:teburu-xtask', at: '2026-12-15T00:00:00Z' }
    expect(okfTrustTier({ generated })).toBe('unverified')
    expect(
        okfTrustTier({
            generated,
            verified: { by: 'human:reviewer', at: '2026-12-14T00:00:00Z' },
        }),
    ).toBe('unverified')
    expect(
        okfTrustTier({
            generated,
            verified: { by: 'process:teburu-xtask-functions-check', at: '2026-12-15T00:00:00Z' },
        }),
    ).toBe('machine-confirmed')
    expect(
        okfTrustTier({
            generated,
            verified: [
                { by: 'human:reviewer', at: '2026-12-14T00:00:00Z' },
                { by: 'human:reviewer', at: '2026-12-16T00:00:00Z' },
            ],
        }),
    ).toBe('human-reviewed')
})

test('concept markdown renders headings, tables, lists, links and highlighted code safely', async () => {
    const html = await renderMarkdown(
        [
            '# Summary',
            '',
            'A **bold** claim with `code` and a [link](https://example.com/a?b=1&c=2).',
            '',
            '| Function | State |',
            '| :--- | :--- |',
            '| `WEBSERVICE` | `capability_gated` |',
            '',
            '* one',
            '* two',
            '',
            '```ts',
            'const value = "<tag>"',
            '```',
        ].join('\n'),
    )
    expect(html).toContain('<h3 id="summary">Summary</h3>')
    expect(html).toContain('<strong>bold</strong>')
    expect(html).toContain('<code>code</code>')
    expect(html).toContain(
        '<a href="https://example.com/a?b=1&amp;c=2" target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer">link</a>',
    )
    expect(html).toContain('<table>')
    expect(html).toContain('<li>one</li>')
    expect(html).toContain('data-lang="ts"')
    expect(html).toContain('--shiki-light:')
    expect(html).toContain('--shiki-dark:')
    expect(html).toContain('&#x3C;tag>')
    expect(html).not.toContain('const value = "<tag>"')
})
