import init, { Workbook } from '../../teburu-wasm'
import type { VbaProject, VbaSession, VbaArgument, VbaHostOptions } from '../../teburu-wasm'
import wasm from '../../teburu-wasm/pkg/teburu_wasm_bg.wasm?url'

export type Command =
    | MacroCommand
    | { action: 'open'; file: File; sample?: boolean }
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
    return {
        summary,
        procedures: summary.programParsed ? project.procedures() : [],
        forms: project.forms(),
        warnings: project.warnings(),
        metadata: project.metadata(),
    }
}

function value(book: Workbook, sheet: string, address: string) {
    const result = book.computedValue(sheet, address)
    if (result.kind === 'empty') return ''
    return 'value' in result ? String(result.value) : JSON.stringify(result)
}

function inspect(book: Workbook) {
    let calculation, calculationError
    try {
        calculation = book.recalculate()
    } catch (error) {
        calculationError = (error as Error).message || 'Recalculation failed.'
    }
    const info = book.info()
    const cells = book
        .nodes()
        .filter((n) => n.kind === 'cell')
        .map(({ properties: p }) => ({
            sheet: String(p.sheet_name),
            address: String(p.address),
            type: String(p.value_kind ?? p.content_kind),
            value:
                p.content_kind === 'formula'
                    ? value(book, String(p.sheet_name), String(p.address))
                    : String(p.value ?? ''),
            formula: p.formula_raw == null ? '' : '=' + String(p.formula_raw).replace(/^=/, ''),
        }))
    const order = new Intl.Collator('en', { numeric: true })
    cells.sort((a, b) => order.compare(a.address, b.address))
    let vba, warning
    if (info.hasVbaProject) {
        try {
            project ??= book.vbaProject()
            if (project) vba = describe(project)
            else warning = 'The VBA project is unavailable.'
        } catch {
            warning = 'Teburu could not read this VBA project.'
        }
    }
    return { info, cells, vba, warning, calculation, calculationError }
}
export type Inspection = ReturnType<typeof inspect>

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
    if (request.kind === 'message') return session.provideMessage(id, Number(command.value))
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
            case 'open':
                await init({ module_or_path: wasm })
                book = new Workbook(new Uint8Array(await data.file.arrayBuffer()), {
                    limits: {
                        maxArchiveBytes: 25 * 1024 * 1024,
                        maxUncompressedBytes: 128 * 1024 * 1024,
                        maxCells: 100000,
                    },
                })
                if (data.sample) {
                    const items = [
                        ['Notebook', 3, 12],
                        ['Pencil', 8, 2],
                        ['Folder', 4, 5],
                        ['Eraser', 6, 1],
                        ['Ruler', 2, 4],
                    ] as const
                    for (const [i, label] of [
                        'Item',
                        'Quantity',
                        'Unit price',
                        'Amount',
                    ].entries()) {
                        book.setValue('Sheet1', 'ABCD'.charAt(i) + '1', label)
                    }
                    for (const [i, [item, quantity, price]] of items.entries()) {
                        const row = i + 2
                        book.setValue('Sheet1', 'A' + row, item)
                        book.setValue('Sheet1', 'B' + row, quantity)
                        book.setValue('Sheet1', 'C' + row, price)
                        book.setFormula('Sheet1', 'D' + row, '=B' + row + '*C' + row)
                    }
                    book.setValue('Sheet1', 'A7', 'Total')
                    book.setFormula('Sheet1', 'D7', '=SUM(D2:D6)')
                }
                break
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
        self.postMessage({ book: inspect(book) })
    } catch (error) {
        const message = (error as Error)?.message
        self.postMessage({ error: message || 'Teburu could not complete this operation.' })
    }
}
