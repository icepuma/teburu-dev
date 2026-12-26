import { isFatal } from './fatal'
import { formatGeneralFast, parseMessageButton } from './helpers'
import { importLimits } from './limits'
import { viewport } from './viewport'
import { gridStyles } from './styles'
import init, { Workbook } from '../../teburu-wasm'
import type {
    RangeCell,
    VbaProject,
    VbaSession,
    VbaArgument,
    VbaHostOptions,
} from '../../teburu-wasm'
import wasm from '../../teburu-wasm/pkg/teburu_wasm_bg.wasm?url'

type Search = {
    action: 'search'
    id: number
    sheet: string
    term: string
    formulas: boolean
    page?: number
    index?: number
}
export type Command =
    | Search
    | { action: 'view'; sheet: string; range: string }
    | { action: 'background' }
    | MacroCommand
    | { action: 'open'; file: File; module?: WebAssembly.Module }
    | { action: 'edit'; sheet: string; address: string; text: string }
    | { action: 'source'; module: string; password: string }
    | { action: 'compile'; module: string; source: string; password: string }
    | { action: 'calculate' }
    | { action: 'download' }

type MacroCommand =
    | { action: 'run'; name: string; args: VbaArgument[]; host: VbaHostOptions; password: string }
    | { action: 'resume'; value: string }
    | { action: 'decline' }
    | { action: 'cancel' }

function describe(project: VbaProject) {
    const summary = project.summary()
    let forms: ReturnType<VbaProject['forms']> = []
    let formsError: string | undefined
    try {
        forms = project.forms()
    } catch (error) {
        if (isFatal(error)) throw error
        formsError = error instanceof Error ? error.message : String(error)
    }
    return {
        summary,
        procedures: summary.programParsed ? project.procedures() : [],
        forms,
        formsError,
        warnings: project.warnings(),
        metadata: project.metadata(),
    }
}

type GridStyle = ReturnType<typeof gridStyles>[number]
const styles = new Map<number, GridStyle | undefined>()
let styleWarning = false
let view = { sheet: '', range: viewport() }
let memory: WebAssembly.Memory

// Read each used format once. Never allocate a sparse array indexed by an input ID.
function resolveStyles(ids: number[]) {
    if (styleWarning) return
    const missing = ids.filter((id) => !styles.has(id))
    if (!missing.length) return
    try {
        for (let i = 0; i < missing.length; i += 1024) {
            const chunk = missing.slice(i, i + 1024)
            const batch = gridStyles(book.cellStylesFor(Uint32Array.from(chunk)))
            chunk.forEach((id, j) => styles.set(id, batch[j]))
        }
    } catch (error) {
        if (isFatal(error)) throw error
        styleWarning = true
    }
}

function pad2(n: number) {
    return String(n).padStart(2, '0')
}

function scalarDisplay(value: RangeCell[1]): string | number | boolean {
    switch (value.kind) {
        case 'empty':
            return ''
        case 'matrix':
            return value.values.length ? scalarDisplay(value.values[0]) : ''
        case 'date':
            return `${String(value.year).padStart(4, '0')}-${pad2(value.month)}-${pad2(value.day)}`
        case 'date_time':
            return `${String(value.year).padStart(4, '0')}-${pad2(value.month)}-${pad2(value.day)} ${pad2(value.hour)}:${pad2(value.minute)}:${pad2(value.second)}`
        default:
            return 'value' in value ? value.value : JSON.stringify(value)
    }
}

function formatCellNumber(raw: number, code: string | undefined): string | undefined {
    if (!code) return undefined
    if (code === 'General') {
        const fast = formatGeneralFast(raw)
        if (fast !== undefined) return fast
    }
    return book.formatNumber(raw, code)
}

function display([address, value, rawFormula, styleIndex]: RangeCell) {
    const style = styleIndex ?? 0
    const code = styles.get(style)?.code
    const raw = scalarDisplay(value)
    return {
        address,
        style,
        value: String(raw),
        numeric: typeof raw === 'number',
        type: rawFormula != null ? 'formula' : value.kind,
        display: typeof raw === 'number' ? formatCellNumber(raw, code) : undefined,
        formula: rawFormula == null ? '' : '=' + rawFormula.replace(/^=/, ''),
    }
}

function readView() {
    const start = performance.now()
    const rows = view.sheet ? book.readCells(view.sheet, view.range) : []
    const ids = [...new Set([0, ...rows.map((row) => row[3] ?? 0)])]
    const beforeStyles = performance.now()
    resolveStyles(ids)
    const css: Record<number, GridStyle['css']> = {}
    for (const id of ids) {
        const style = styles.get(id)
        if (style) css[id] = style.css
    }
    const stylesMs = performance.now() - beforeStyles
    const cells = rows.map(display)
    return {
        ...view,
        cells,
        styles: css,
        styleWarning,
        stylesMs,
        pageMs: performance.now() - start,
        memory: memory.buffer.byteLength,
    }
}

function inspect() {
    const info = book.info()
    view = { sheet: info.sheets[0]?.name ?? '', range: viewport() }
    let vba, warning
    if (info.hasVbaProject) {
        try {
            project = book.vbaProject()
            if (project) vba = describe(project)
            else warning = 'The VBA project is unavailable.'
        } catch (error) {
            if (isFatal(error)) throw error
            warning = 'Teburu could not read this VBA project.'
        }
    }
    return {
        info,
        ...readView(),
        importProfile: book.importProfile(),
        vba,
        warning,
    }
}

function calculate() {
    results = undefined
    const start = performance.now()
    let calculation, calculationError
    try {
        calculation = book.recalculateProfiled({ incremental: true })
    } catch (error) {
        if (isFatal(error)) throw error
        calculationError = (error as Error).message || 'Recalculation failed.'
    }
    return { calculation, calculationError, calculationMs: performance.now() - start }
}

export type Inspection = ReturnType<typeof inspect> & Partial<ReturnType<typeof calculate>>

// Cache only addresses for one search. Never transfer the entire sheet to Vue.
let results: { key: string; addresses: string[] } | undefined
function search(request: Search) {
    const { sheet, term, formulas, page, index, id } = request
    const key = JSON.stringify([sheet, term, formulas])
    const start = performance.now()
    const fresh = results?.key !== key
    if (!results || fresh) {
        const addresses: string[] = []
        let after: string | undefined
        while (sheet) {
            const batch = book.readCells(sheet, 'A1:XFD1048576', after)
            if (term) resolveStyles([...new Set(batch.map((row) => row[3] ?? 0))])
            for (const row of batch) {
                if (formulas && row[2] == null) continue
                if (term) {
                    const [address, value, rawFormula, styleIndex] = row
                    const raw = scalarDisplay(value)
                    const text = String(raw)
                    const formula = rawFormula == null ? '' : '=' + rawFormula.replace(/^=/, '')
                    const matched =
                        address.toLowerCase().includes(term) ||
                        text.toLowerCase().includes(term) ||
                        formula.toLowerCase().includes(term) ||
                        (typeof raw === 'number' &&
                            (formatCellNumber(raw, styles.get(styleIndex ?? 0)?.code)
                                ?.toLowerCase()
                                .includes(term) ??
                                false))
                    if (!matched) continue
                }
                addresses.push(row[0])
            }
            if (batch.length < 1024) break
            after = batch.at(-1)![0]
        }
        results = { key, addresses }
    }
    const { addresses } = results
    const count = addresses.length
    const selected = index == null || !count ? -1 : ((index % count) + count) % count
    const rows =
        page == null
            ? []
            : addresses.slice(page * 50, page * 50 + 50).map((address) => {
                  const cell = book.cell(sheet, address)
                  resolveStyles([cell.styleIndex ?? 0])
                  return display([address, cell.value, cell.formula, cell.styleIndex])
              })
    return {
        id,
        count,
        rows,
        selected,
        address: addresses[selected],
        searchMs: fresh ? performance.now() - start : undefined,
    }
}
export type SearchResult = ReturnType<typeof search>

let project: VbaProject | undefined
let session: VbaSession | undefined

function execute(command: MacroCommand) {
    if (!project) throw Error('No VBA project.')
    if (command.action === 'run') {
        session?.free()
        session = undefined
        session = project.createSession({
            password: command.password || undefined,
            enableObjectModel: true,
            initEventsEnabled: false,
            limits: {
                maxSteps: 100000,
                maxCallDepth: 64,
                maxArrayCells: 100000,
                maxStringBytes: 1048576,
            },
            host: {
                deferInputs: true,
                deferMessages: true,
                deferForms: true,
                deferPickers: true,
                deferHttp: true,
                ...command.host,
            },
        })
        return session.runMacro(command.name, command.args)
    }
    if (!session) throw Error('No active VBA session.')
    if (command.action === 'cancel') return session.cancelPending()
    if (command.action === 'decline') return session.decline()
    const request = session.pending()
    if (!request) throw Error('No pending request.')
    const id = String(request.id)
    if (request.kind === 'input') return session.provideInput(id, command.value)
    if (request.kind === 'message') return session.provideMessage(id, parseMessageButton(command.value))
    return session.provideCapability(id, JSON.parse(command.value))
}

function edit(book: Workbook, sheet: string, address: string, text: string) {
    if (!text) return book.clearCell(sheet, address)
    if (text.startsWith('=')) return book.setFormula(sheet, address, text)
    if (text.startsWith("'")) return book.setValue(sheet, address, text.slice(1))
    if (/^(true|false)$/i.test(text))
        return book.setValue(sheet, address, text.toLowerCase() === 'true')
    const number = Number(text)
    return book.setValue(sheet, address, text.trim() && Number.isFinite(number) ? number : text)
}

// One dedicated worker owns one workbook. Closing it releases the entire WASM instance.
let book: Workbook
self.onmessage = async ({ data }: MessageEvent<Command>) => {
    try {
        switch (data.action) {
            case 'open': {
                const start = performance.now()
                memory = (await init({ module_or_path: data.module ?? wasm })).memory
                const ready = performance.now()
                const bytes = new Uint8Array(await data.file.arrayBuffer())
                const loaded = performance.now()
                book = Workbook.importProfiled(bytes, { limits: importLimits })
                const imported = performance.now()
                const initial = inspect()
                self.postMessage({
                    book: initial,
                    // The page has another time origin, so send absolute times.
                    startedAt: performance.timeOrigin + start,
                    postedAt: performance.timeOrigin + performance.now(),
                    timings: {
                        initialStylesMs: initial.stylesMs,
                        initMs: ready - start,
                        fileMs: loaded - ready,
                        importMs: imported - loaded,
                        metadataMs: performance.now() - imported - initial.pageMs,
                    },
                })
                return
            }
            case 'view':
                view = { sheet: data.sheet, range: data.range }
                self.postMessage({ view: readView() })
                return
            case 'search':
                self.postMessage({ search: search(data) })
                return
            case 'background':
                self.postMessage({ background: calculate(), view: readView() })
                return
            case 'source':
                if (!project) throw Error('No VBA project.')
                self.postMessage({
                    module: data.module,
                    source: project.moduleSource(data.module, data.password),
                })
                return
            case 'compile': {
                if (!project) throw Error('No VBA project.')
                if (session?.pending()) throw Error('Finish the current run first.')
                const next = project.withModuleSource(data.module, data.source, data.password)
                try {
                    const vba = describe(next)
                    self.postMessage({ module: data.module, source: data.source, vba })
                } catch (error) {
                    next.free()
                    throw error
                }
                session?.free()
                session = undefined
                project.free()
                project = next
                return
            }
            case 'edit':
                edit(book, data.sheet, data.address, data.text)
                break
            case 'calculate':
                break
            case 'download':
                self.postMessage({ bytes: book.emitWorkbook() })
                return
            default:
                self.postMessage({ report: execute(data) })
                return
        }
        self.postMessage({ update: { ...calculate(), ...readView(), info: book.info() } })
    } catch (error) {
        if (isFatal(error)) {
            // A throw outside this async handler reaches worker.onerror on the page.
            setTimeout(() => {
                throw error
            })
            return
        }
        const message = (error as Error)?.message
        self.postMessage({
            action: data.action,
            id: data.action === 'search' ? data.id : undefined,
            error: message || 'Teburu could not complete this operation.',
        })
    }
}
