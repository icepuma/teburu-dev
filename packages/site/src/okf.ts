import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { createHighlighter, type Highlighter, type ThemeRegistration } from 'shiki'
import type {
    FunctionIndex,
    OkfBundle,
    OkfConcept,
    OkfFrontmatter,
} from './okf-types'

function findBundleRoot(): string {
    const starts = [process.cwd(), path.dirname(fileURLToPath(import.meta.url))]
    for (const start of starts) {
        let current = start
        for (let depth = 0; depth < 8; depth += 1) {
            const candidate = path.join(current, 'docs', 'okf')
            if (fs.existsSync(path.join(candidate, 'index.md'))) return candidate
            const parent = path.dirname(current)
            if (parent === current) break
            current = parent
        }
    }
    throw new Error('Could not find the docs/okf OKF bundle')
}

const bundleRoot = findBundleRoot()

function unquote(value: string): string {
    const trimmed = value.trim()
    if (trimmed.startsWith('"') && trimmed.endsWith('"')) {
        try {
            return JSON.parse(trimmed) as string
        } catch {
            return trimmed.slice(1, -1)
        }
    }
    if (trimmed.startsWith("'") && trimmed.endsWith("'")) {
        return trimmed.slice(1, -1).replace(/''/g, "'")
    }
    return trimmed
}

function splitFlow(value: string): string[] {
    const parts: string[] = []
    let current = ''
    let quoted = false
    let depth = 0
    for (let index = 0; index < value.length; index += 1) {
        const char = value[index]
        if (char === '"' && value[index - 1] !== '\\') quoted = !quoted
        if (!quoted && (char === '{' || char === '[')) depth += 1
        if (!quoted && (char === '}' || char === ']')) depth -= 1
        if (!quoted && depth === 0 && char === ',') {
            parts.push(current)
            current = ''
            continue
        }
        current += char
    }
    if (current.trim()) parts.push(current)
    return parts.map((part) => part.trim()).filter(Boolean)
}

function parseFlowMap(value: string): Record<string, unknown> {
    const inner = value.trim().slice(1, -1)
    const result: Record<string, unknown> = {}
    for (const part of splitFlow(inner)) {
        const colon = part.indexOf(':')
        if (colon < 0) continue
        const key = unquote(part.slice(0, colon))
        result[key] = parseScalar(part.slice(colon + 1))
    }
    return result
}

function parseScalar(value: string): unknown {
    const trimmed = value.trim()
    if (!trimmed) return ''
    if (trimmed.startsWith('[') && trimmed.endsWith(']')) {
        return splitFlow(trimmed.slice(1, -1)).map(parseScalar)
    }
    if (trimmed.startsWith('{') && trimmed.endsWith('}')) {
        return parseFlowMap(trimmed)
    }
    if (trimmed === 'true') return true
    if (trimmed === 'false') return false
    if (trimmed === 'null' || trimmed === '~') return null
    if (/^-?\d+(?:\.\d+)?$/.test(trimmed)) return Number(trimmed)
    return unquote(trimmed)
}

export function parseFrontmatter(raw: string): {
    frontmatter: OkfFrontmatter
    body: string
} {
    if (!raw.startsWith('---\n')) {
        return { frontmatter: {}, body: raw }
    }
    const end = raw.indexOf('\n---\n', 4)
    if (end < 0) {
        if (raw.endsWith('\n---')) {
            return {
                frontmatter: parseYamlBlock(raw.slice(4, -4)),
                body: '',
            }
        }
        return { frontmatter: {}, body: raw }
    }
    const yaml = raw.slice(4, end)
    const body = raw.slice(end + 5).replace(/^\n+/, '')
    return { frontmatter: parseYamlBlock(yaml), body }
}

function parseYamlBlock(yaml: string): OkfFrontmatter {
    const result: Record<string, unknown> = {}
    const lines = yaml.split('\n')
    for (let index = 0; index < lines.length; index += 1) {
        const line = lines[index]
        if (!line.trim() || line.trimStart().startsWith('#')) continue
        if (/^\s/.test(line)) continue
        const colon = line.indexOf(':')
        if (colon < 0) continue
        const key = line.slice(0, colon).trim()
        const rawValue = line.slice(colon + 1).trim()
        if (!rawValue) {
            const items: unknown[] = []
            let cursor = index + 1
            while (cursor < lines.length) {
                const next = lines[cursor]
                if (!next.trim()) {
                    cursor += 1
                    continue
                }
                if (!next.startsWith('  ')) break
                const trimmed = next.trim()
                if (trimmed.startsWith('- ')) {
                    const item = trimmed.slice(2).trim()
                    if (item.includes(':')) {
                        const itemColon = item.indexOf(':')
                        const map: Record<string, unknown> = {
                            [item.slice(0, itemColon).trim()]: parseScalar(
                                item.slice(itemColon + 1),
                            ),
                        }
                        cursor += 1
                        while (cursor < lines.length) {
                            const nested = lines[cursor]
                            if (!nested.startsWith('    ')) break
                            const nestedTrim = nested.trim()
                            const nestedColon = nestedTrim.indexOf(':')
                            if (nestedColon >= 0) {
                                map[nestedTrim.slice(0, nestedColon).trim()] = parseScalar(
                                    nestedTrim.slice(nestedColon + 1),
                                )
                            }
                            cursor += 1
                        }
                        items.push(map)
                        continue
                    }
                    items.push(parseScalar(item))
                }
                cursor += 1
            }
            result[key] = items
            index = cursor - 1
            continue
        }
        result[key] = parseScalar(rawValue)
    }
    return result as OkfFrontmatter
}

export function okfTrustTier(frontmatter: OkfFrontmatter): OkfBundle['trustTier'] {
    const verified = frontmatter.verified
    const events = Array.isArray(verified) ? verified : verified ? [verified] : []
    const generatedAt =
        typeof frontmatter.generated?.at === 'string'
            ? Date.parse(frontmatter.generated.at)
            : Number.NaN
    const current = events.filter((event) => {
        if (!event?.by || !event?.at) return false
        const at = Date.parse(event.at)
        if (Number.isNaN(at)) return false
        return Number.isNaN(generatedAt) || at >= generatedAt
    })
    if (current.length === 0) return 'unverified'
    if (current.some((event) => event.by?.startsWith('human:'))) return 'human-reviewed'
    return 'machine-confirmed'
}

function readConcept(root: string, relative: string): OkfConcept {
    const raw = fs.readFileSync(path.join(root, relative), 'utf8')
    const { frontmatter, body } = parseFrontmatter(raw)
    return { id: relative.replace(/\.md$/, ''), raw, frontmatter, body }
}

export function loadOkfBundle(root = bundleRoot): OkfBundle {
    const index = readConcept(root, 'index.md')
    const functions = JSON.parse(
        fs.readFileSync(path.join(root, 'functions.json'), 'utf8'),
    ) as FunctionIndex
    const familyDirectory = path.join(root, 'families')
    const families: Record<string, OkfConcept> = {}
    for (const name of fs.readdirSync(familyDirectory).sort()) {
        if (!name.endsWith('.md')) continue
        const concept = readConcept(root, `families/${name}`)
        families[concept.id] = concept
    }
    return {
        index,
        usage: readConcept(root, 'usage.md'),
        gaps: readConcept(root, 'gaps.md'),
        verification: readConcept(root, 'verification.md'),
        families,
        functions,
        trustTier: okfTrustTier(index.frontmatter),
    }
}

function escapeHtml(value: string): string {
    return value
        .replaceAll('&', '&amp;')
        .replaceAll('<', '&lt;')
        .replaceAll('>', '&gt;')
        .replaceAll('"', '&quot;')
}

function slugify(value: string): string {
    return value
        .toLowerCase()
        .replace(/`/g, '')
        .replace(/[^a-z0-9]+/g, '-')
        .replace(/^-+|-+$/g, '')
}

function resolveLink(url: string): string {
    if (/^(https?:|mailto:|#|\/)/.test(url)) return url
    const target = url.replace(/^\.\//, '')
    const anchors: Record<string, string> = {
        'index.md': '#overview',
        'usage.md': '#usage',
        'gaps.md': '#gaps',
        'verification.md': '#verification',
    }
    if (anchors[target]) return anchors[target]
    if (target.startsWith('families/')) return '#functions'
    return escapeHtml(
        `https://github.com/icepuma/teburu-dev/blob/main/docs/okf/${target}`,
    )
}

const washiTheme: ThemeRegistration = {
    name: 'teburu-washi',
    type: 'light',
    colors: {
        'editor.background': '#00000000',
        'editor.foreground': '#202c33',
    },
    tokenColors: [
        {
            scope: ['comment', 'punctuation.definition.comment'],
            settings: { foreground: '#62665e', fontStyle: 'italic' },
        },
        {
            scope: [
                'keyword',
                'storage',
                'storage.type',
                'storage.modifier',
                'storage.control',
                'keyword.control',
                'keyword.other',
                'variable.language',
            ],
            settings: { foreground: '#ad321f' },
        },
        {
            scope: [
                'string',
                'string.quoted',
                'string.template',
                'string.regexp',
                'punctuation.definition.string',
                'constant.character.escape',
            ],
            settings: { foreground: '#216160' },
        },
        {
            scope: [
                'constant.numeric',
                'constant.language',
                'constant.character',
                'constant.other',
                'support.constant',
                'constant.other.option',
            ],
            settings: { foreground: '#7a5200' },
        },
        {
            scope: [
                'entity.name.function',
                'support.function',
                'variable.function',
                'meta.function-call entity.name.function',
            ],
            settings: { foreground: '#1f4f82' },
        },
        {
            scope: [
                'entity.name.type',
                'entity.name.class',
                'entity.name.struct',
                'entity.name.enum',
                'entity.name.interface',
                'entity.name.trait',
                'support.type',
                'support.class',
                'entity.other.inherited-class',
            ],
            settings: { foreground: '#6b3f7a' },
        },
        {
            scope: [
                'variable.other.property',
                'support.type.property-name',
                'entity.name.tag',
                'meta.object-literal.key',
            ],
            settings: { foreground: '#1f4f82' },
        },
        {
            scope: ['keyword.operator', 'punctuation', 'meta.brace', 'meta.delimiter'],
            settings: { foreground: '#58605e' },
        },
        {
            scope: ['markup.heading', 'entity.name.section'],
            settings: { foreground: '#ad321f', fontStyle: 'bold' },
        },
    ],
}

const indigoTheme: ThemeRegistration = {
    name: 'teburu-indigo',
    type: 'dark',
    colors: {
        'editor.background': '#00000000',
        'editor.foreground': '#f3eddf',
    },
    tokenColors: [
        {
            scope: ['comment', 'punctuation.definition.comment'],
            settings: { foreground: '#9fb0bd', fontStyle: 'italic' },
        },
        {
            scope: [
                'keyword',
                'storage',
                'storage.type',
                'storage.modifier',
                'storage.control',
                'keyword.control',
                'keyword.other',
                'variable.language',
            ],
            settings: { foreground: '#ff9076' },
        },
        {
            scope: [
                'string',
                'string.quoted',
                'string.template',
                'string.regexp',
                'punctuation.definition.string',
                'constant.character.escape',
            ],
            settings: { foreground: '#8fd7cd' },
        },
        {
            scope: [
                'constant.numeric',
                'constant.language',
                'constant.character',
                'constant.other',
                'support.constant',
                'constant.other.option',
            ],
            settings: { foreground: '#f0c36a' },
        },
        {
            scope: [
                'entity.name.function',
                'support.function',
                'variable.function',
                'meta.function-call entity.name.function',
            ],
            settings: { foreground: '#9cc8ff' },
        },
        {
            scope: [
                'entity.name.type',
                'entity.name.class',
                'entity.name.struct',
                'entity.name.enum',
                'entity.name.interface',
                'entity.name.trait',
                'support.type',
                'support.class',
                'entity.other.inherited-class',
            ],
            settings: { foreground: '#d6b4f0' },
        },
        {
            scope: [
                'variable.other.property',
                'support.type.property-name',
                'entity.name.tag',
                'meta.object-literal.key',
            ],
            settings: { foreground: '#9cc8ff' },
        },
        {
            scope: ['keyword.operator', 'punctuation', 'meta.brace', 'meta.delimiter'],
            settings: { foreground: '#b0bec5' },
        },
        {
            scope: ['markup.heading', 'entity.name.section'],
            settings: { foreground: '#ff9076', fontStyle: 'bold' },
        },
    ],
}

const highlightLanguages = [
    'rust',
    'ts',
    'tsx',
    'js',
    'jsx',
    'bash',
    'json',
    'toml',
    'yaml',
    'markdown',
]
const languageAliases: Record<string, string> = {
    sh: 'bash',
    shell: 'bash',
    zsh: 'bash',
    typescript: 'ts',
    javascript: 'js',
    jsonc: 'json',
    md: 'markdown',
}

let highlighterPromise: Promise<Highlighter> | undefined

function getHighlighter(): Promise<Highlighter> {
    highlighterPromise ??= createHighlighter({
        themes: [washiTheme, indigoTheme],
        langs: highlightLanguages,
    })
    return highlighterPromise
}

async function highlightCode(
    highlighter: Highlighter,
    code: string,
    language: string,
): Promise<string> {
    const key = language.toLowerCase()
    const normalized = languageAliases[key] ?? key
    if (!highlightLanguages.includes(normalized)) return ''
    try {
        const html = highlighter.codeToHtml(code, {
            lang: normalized,
            themes: { light: 'teburu-washi', dark: 'teburu-indigo' },
            defaultColor: false,
        })
        return html.replace('<pre ', `<pre data-lang="${escapeHtml(language)}" `)
    } catch {
        return ''
    }
}

function renderInline(raw: string): string {
    const codes: string[] = []
    let text = escapeHtml(raw)
    text = text.replace(/`([^`]+)`/g, (_, code: string) => {
        codes.push(`<code>${code}</code>`)
        return `\u0000C${codes.length - 1}\u0000`
    })
    text = text.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    text = text.replace(
        /\[([^\]]+)\]\(([^)]+)\)/g,
        (_, label: string, url: string) => {
            const href = resolveLink(url)
            const external = /^https?:\/\//i.test(href)
                ? ' target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer"'
                : ''
            return `<a href="${href}"${external}>${label}</a>`
        },
    )
    text = text.replace(/\u0000C(\d+)\u0000/g, (_, index: string) => codes[Number(index)])
    return text
}

function splitTableRow(line: string): string[] {
    const cells: string[] = []
    let current = ''
    let escaped = false
    for (const char of line.trim()) {
        if (escaped) {
            current += char
            escaped = false
            continue
        }
        if (char === '\\') {
            escaped = true
            continue
        }
        if (char === '|') {
            cells.push(current.trim())
            current = ''
            continue
        }
        current += char
    }
    cells.push(current.trim())
    if (cells[0] === '') cells.shift()
    if (cells.at(-1) === '') cells.pop()
    return cells
}

function isTableSeparator(line: string): boolean {
    const cells = splitTableRow(line)
    return cells.length > 0 && cells.every((cell) => /^:?-{3,}:?$/.test(cell))
}

export async function renderMarkdown(markdown: string): Promise<string> {
    const lines = markdown.replace(/\r\n/g, '\n').split('\n')
    const output: string[] = []
    const highlighter = await getHighlighter()
    let index = 0
    while (index < lines.length) {
        const line = lines[index]
        if (!line.trim()) {
            index += 1
            continue
        }
        if (line.startsWith('```')) {
            const language = line.slice(3).trim()
            const code: string[] = []
            index += 1
            while (index < lines.length && !lines[index].startsWith('```')) {
                code.push(lines[index])
                index += 1
            }
            index += 1
            const source = code.join('\n')
            const highlighted = language
                ? await highlightCode(highlighter, source, language)
                : ''
            output.push(
                highlighted ||
                    `<pre class="code-block"${language ? ` data-lang="${escapeHtml(language)}"` : ''}><code>${escapeHtml(source)}</code></pre>`,
            )
            continue
        }
        const heading = /^(#{1,4})\s+(.+)$/.exec(line)
        if (heading) {
            const level = Math.min(heading[1].length + 2, 6)
            const text = heading[2].trim()
            output.push(
                `<h${level} id="${slugify(text)}">${renderInline(text)}</h${level}>`,
            )
            index += 1
            continue
        }
        if (
            line.includes('|') &&
            index + 1 < lines.length &&
            isTableSeparator(lines[index + 1])
        ) {
            const headers = splitTableRow(line)
            index += 2
            const rows: string[][] = []
            while (index < lines.length && lines[index].trim() && lines[index].includes('|')) {
                rows.push(splitTableRow(lines[index]))
                index += 1
            }
            const head = headers.map((cell) => `<th scope="col">${renderInline(cell)}</th>`).join('')
            const body = rows
                .map(
                    (row) =>
                        `<tr>${row.map((cell) => `<td>${renderInline(cell)}</td>`).join('')}</tr>`,
                )
                .join('')
            output.push(
                `<div class="table-scroll"><table><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table></div>`,
            )
            continue
        }
        if (/^\s*[*-]\s+/.test(line)) {
            const items: string[] = []
            while (index < lines.length && /^\s*[*-]\s+/.test(lines[index])) {
                items.push(lines[index].replace(/^\s*[*-]\s+/, ''))
                index += 1
            }
            output.push(
                `<ul>${items.map((item) => `<li>${renderInline(item)}</li>`).join('')}</ul>`,
            )
            continue
        }
        const paragraph: string[] = [line.trim()]
        index += 1
        while (
            index < lines.length &&
            lines[index].trim() &&
            !lines[index].startsWith('```') &&
            !/^#{1,4}\s+/.test(lines[index]) &&
            !/^\s*[*-]\s+/.test(lines[index]) &&
            !(
                lines[index].includes('|') &&
                index + 1 < lines.length &&
                isTableSeparator(lines[index + 1])
            )
        ) {
            paragraph.push(lines[index].trim())
            index += 1
        }
        output.push(`<p>${renderInline(paragraph.join(' '))}</p>`)
    }
    return output.join('\n')
}
