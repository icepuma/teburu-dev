<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'
import {
    Moon,
    Sun,
    FolderOpen,
    Download,
    X,
    Search,
    ArrowRight,
    ChevronUp,
    ChevronDown,
    Table2,
    Play,
} from '@lucide/vue'
import PerformancePanel, { type Timings } from './PerformancePanel.vue'
import { resolveCompiledMacroIndex } from './helpers'
import { maxWorkbookBytes, maxWorkbookMiB, openTimeoutMs } from './limits'
import { viewport } from './viewport'
import wasm from '../../teburu-wasm/pkg/teburu_wasm_bg.wasm?url'
import type { Command, Inspection, SearchResult } from './engine'
import type { VbaExecutionReport } from '../../teburu-wasm'
import demo from './Stationery.xlsm?url'
import Grid from './Grid.vue'
import Sandbox from './Sandbox.vue'
import SourceEditor from './SourceEditor.vue'

const picker = ref<HTMLInputElement>()
const generation = ref(0)
const book = shallowRef<Inspection>()
const report = shallowRef<VbaExecutionReport>()
const name = ref('')
const example = ref(false)
const error = ref('')
const busy = ref(false)
const dragging = ref(false)
let worker: Worker | undefined
const opening = ref('')
let pending: Worker | undefined
let spare: Worker | undefined
let sampleRequest: AbortController | undefined
let timer: number
const edited = ref(false)
let editing = false
const sourceEditor = ref<InstanceType<typeof SourceEditor>>()
const password = ref('')
const tab = ref('Sheet')
const macros = computed(() => tab.value === 'Macros')
const macrosOpened = ref(false)
watch(
    tab,
    (value) => {
        if (value === 'Macros') macrosOpened.value = true
    },
    { immediate: true },
)
const showCells = ref(false)
const macroIndex = ref(0)
const selected = computed(() => book.value?.vba?.procedures[macroIndex.value])
const diagnosticCount = computed(() => book.value?.calculation?.diagnostics.length ?? 0)
const detailsOpen = ref(false)
watch(
    [tab, diagnosticCount],
    ([currentTab, count]) => {
        if (currentTab === 'Details') {
            detailsOpen.value = count > 0 && count <= 50
        } else {
            detailsOpen.value = false
        }
    },
)
const detailsJson = computed(() => {
    if (!detailsOpen.value) return ''
    const calc = book.value?.calculation
    const total = calc?.diagnostics.length ?? 0
    const calculation =
        calc && total > 100
            ? {
                  ...calc,
                  diagnostics: calc.diagnostics.slice(0, 100),
                  diagnosticsTruncated: { shown: 100, total },
              }
            : calc
    return JSON.stringify({ info: book.value?.info, calculation }, null, 2)
})
let runAfterCompile: Extract<Command, { action: 'run' }> | undefined
function allowDiscard() {
    if (sourceEditor.value?.changed) {
        return window.confirm(
            'Discard VBA and workbook edits? Download edited modules separately before closing.',
        )
    }
    return (
        (!edited.value && !editing) ||
        window.confirm('Discard your edits? Download a copy first to keep them.')
    )
}
const sheet = ref('')
const inGrid = computed(() => tab.value === 'Sheet' || macros.value)
const query = ref('')
const page = ref(0)
const search = ref<HTMLInputElement>()
const grid = ref<InstanceType<typeof Grid>>()
const views = { Sheet: Table2, Macros: Play }
const result = ref(-1)
const matches = shallowRef<SearchResult['rows']>([])
const matchCount = ref(0)
const searching = ref(false)
const calculating = ref(false)
const timings = ref<Timings>()
let searchId = 0
let navigateOnResult = false
let searchTimer: number
let preload: Promise<WebAssembly.Module | undefined>
let preloadMs: number | undefined
let requestedRange = viewport()
let requestedSheet = ''

function requestView(range: string) {
    requestedSheet = sheet.value
    requestedRange = range
    worker?.postMessage({ action: 'view', sheet: sheet.value, range })
}
watch(sheet, () => {
    if (book.value && requestedSheet !== sheet.value) requestView(viewport())
})

function lookup(index?: number) {
    clearTimeout(searchTimer)
    if (!worker || !book.value || (!query.value && inGrid.value)) return
    searching.value = true
    navigateOnResult = index != null
    worker.postMessage({
        action: 'search',
        id: ++searchId,
        sheet: sheet.value,
        term: query.value.toLowerCase(),
        formulas: tab.value === 'Formulas',
        page: inGrid.value ? undefined : page.value,
        index,
    } satisfies Command)
}
function refreshSearch() {
    clearTimeout(searchTimer)
    searchId++
    matches.value = []
    matchCount.value = 0
    searching.value = false
    if (!book.value || tab.value === 'Details' || tab.value === 'Performance') return
    if (query.value) {
        searching.value = true
        searchTimer = window.setTimeout(lookup, 150)
    } else if (!inGrid.value) lookup()
}
watch([sheet, query, tab, page], refreshSearch)
function acceptSearch(data: SearchResult) {
    if (data.id !== searchId) return
    searching.value = false
    matches.value = data.rows
    matchCount.value = data.count
    result.value = navigateOnResult ? data.selected : -1
    if (data.searchMs != null && timings.value) timings.value.searchMs = data.searchMs
    if (navigateOnResult && data.address) grid.value?.go(data.address, false)
}
function startWorker() {
    return new Worker(new URL('./engine.ts', import.meta.url), { type: 'module' })
}
// Load the engine script before it is needed. Each workbook uses a new worker.
function prepareWorker() {
    if (spare) return
    try {
        const next = startWorker()
        spare = next
        // After a failed download, open() starts a worker itself.
        next.onerror = () => {
            next.terminate()
            if (spare === next) spare = undefined
        }
    } catch {
        // open() tries again and reports the error.
    }
}
function cancelOpen() {
    clearTimeout(timer)
    sampleRequest?.abort()
    sampleRequest = undefined
    if (pending) {
        pending.onmessage = pending.onerror = null
        pending.terminate()
        prepareWorker()
    }
    pending = undefined
    opening.value = ''
    busy.value = false
}
function close() {
    cancelOpen()
    clearTimeout(searchTimer)
    searchId++
    calculating.value = false
    timings.value = undefined
    requestedRange = viewport()
    edited.value = editing = false
    if (worker) {
        worker.onmessage = worker.onerror = null
        worker.terminate()
    }
    worker = undefined
    error.value = query.value = ''
    page.value = 0
    result.value = -1
    macroIndex.value = 0
    runAfterCompile = undefined
    showCells.value = false
    password.value = ''
    tab.value = 'Sheet'
    macrosOpened.value = false
    book.value = report.value = undefined
}
onUnmounted(close)

function send(command: Command) {
    if (opening.value || busy.value) return
    if (command.action === 'run' && sourceEditor.value?.dirty) {
        if (report.value?.pending) return
        runAfterCompile = command
        sourceEditor.value.compile()
        return
    }
    editing = command.action === 'edit'
    busy.value = true
    error.value = ''
    if (command.action === 'run') report.value = undefined
    worker!.postMessage(command)
}
function open(file: File, sample = false) {
    if (busy.value) return
    if (!/\.xl[st][xm]$/i.test(file.name)) {
        error.value = 'Choose an .xlsx, .xlsm, .xltx or .xltm file.'
        return
    }
    if (!file.size) {
        error.value = 'This file is empty. Choose another workbook.'
        return
    }
    if (file.size > maxWorkbookBytes) {
        error.value = `Choose a workbook of ${maxWorkbookMiB} MiB or less.`
        return
    }
    if (!allowDiscard()) return
    error.value = ''
    busy.value = true
    const start = performance.now()
    opening.value = file.name
    let waitMs = 0
    function fail(message: string) {
        cancelOpen()
        error.value = message
    }
    // Keep the current worker and edits until the replacement passes inspection.
    let candidate: Worker
    try {
        candidate = spare ?? startWorker()
        spare = undefined
    } catch {
        fail('Could not start the workbook engine. Reload the page and try again.')
        return
    }
    pending = candidate
    timer = window.setTimeout(
        () => fail('Opening took too long. Try a smaller workbook.'),
        openTimeoutMs,
    )
    candidate.onerror = () => fail('The workbook engine stopped. Try a smaller workbook.')
    candidate.onmessage = ({ data }) => {
        if (pending !== candidate) return
        const received = performance.now()
        if (!data.book) {
            fail('Could not open ' + file.name + '. ' + data.error)
            return
        }
        pending = undefined
        close()
        generation.value++
        worker = candidate
        name.value = file.name
        example.value = sample
        sheet.value = data.book.info.sheets[0]?.name ?? ''
        requestedSheet = sheet.value
        book.value = data.book
        const origin = performance.timeOrigin
        timings.value = {
            ...data.timings,
            preloadMs,
            waitMs,
            startupMs: Math.max(0, data.startedAt - origin - start - waitMs),
            transferMs: Math.max(0, origin + received - data.postedAt),
            initialPageMs: data.book.pageMs,
        }
        calculating.value = true
        worker.onmessage = receive
        // Let the browser paint cached results before starting calculation.
        requestAnimationFrame(() =>
            requestAnimationFrame(() => {
                if (worker !== candidate || !timings.value) return
                const painted = performance.now()
                timings.value.paintMs = painted - start
                timings.value.renderMs = painted - received
                candidate.postMessage({ action: 'background' })
                prepareWorker()
            }),
        )
        worker.onerror = () => {
            close()
            error.value = 'The workbook engine stopped. Reopen your workbook.'
        }
    }
    preload
        .then((module) => {
            if (pending !== candidate) return
            waitMs = performance.now() - start
            try {
                candidate.postMessage({ action: 'open', file, module })
            } catch (error) {
                if (!module || !(error instanceof DOMException) || error.name !== 'DataCloneError')
                    throw error
                candidate.postMessage({ action: 'open', file })
            }
        })
        .catch(() => {
            if (pending === candidate) fail('Could not initialize the workbook engine.')
        })
}
function receive({ data }: MessageEvent) {
    // These worker responses are independent of edits, downloads and macro commands.
    if (data.search) return acceptSearch(data.search)
    if (data.view && book.value) {
        if (data.background) {
            calculating.value = false
            book.value = { ...book.value, ...data.background }
            // The worker replies in order. A pending search will use the new values.
            if (!searching.value) refreshSearch()
        }
        if (data.view.sheet === sheet.value && data.view.range === requestedRange) {
            book.value = { ...book.value, ...data.view }
        }
        return
    }
    if (data.error && ['search', 'view', 'background'].includes(data.action)) {
        if (data.action === 'search') {
            if (data.id !== searchId) return
            searching.value = false
        }
        if (data.action === 'background') calculating.value = false
        error.value = data.error
        return
    }
    const requested = runAfterCompile
    runAfterCompile = undefined
    const wasEditing = editing
    editing = false
    busy.value = false
    if (data.error) {
        error.value = data.error
    } else if (typeof data.source === 'string') {
        sourceEditor.value?.accept(data.module, data.source)
        if (data.vba && book.value) {
            report.value = undefined
            const old = selected.value
            book.value = { ...book.value, vba: data.vba }
            const procedures = book.value.vba!.procedures
            const index = procedures.findIndex(
                (p) => p.module === old?.module && p.name === old.name && p.kind === old.kind,
            )
            macroIndex.value = resolveCompiledMacroIndex(
                procedures,
                book.value.vba!.summary.modules,
                old,
                data.module,
            )
            if (requested) {
                if (
                    index < 0 ||
                    JSON.stringify(old?.parameters) !==
                        JSON.stringify(procedures[index]?.parameters)
                ) {
                    error.value =
                        'Code applied. The macro or its inputs changed. Check your selection before running.'
                } else {
                    send(requested)
                }
            }
        }
    } else if (data.update && book.value) {
        if (wasEditing) edited.value = true
        resetSearch()
        book.value = { ...book.value, ...data.update }
        refreshSearch()
    } else if (data.bytes) {
        const link = document.createElement('a')
        link.href = URL.createObjectURL(new Blob([data.bytes]))
        link.download = 'edited-' + name.value
        link.click()
        edited.value = editing = false
        setTimeout(() => URL.revokeObjectURL(link.href), 10000)
    } else report.value = data.report
}
function select(files: FileList | null) {
    if (busy.value || !files) return
    if (files.length !== 1) {
        error.value = 'Choose one workbook at a time.'
        return
    }
    open(files[0])
}
function pick() {
    if (!picker.value) return
    select(picker.value.files)
    picker.value.value = ''
}
function drag(event: DragEvent) {
    if (!event.dataTransfer?.types.includes('Files')) return
    event.preventDefault()
    dragging.value = !busy.value
    event.dataTransfer.dropEffect = busy.value ? 'none' : 'copy'
}
function leave(event: DragEvent) {
    if (!event.relatedTarget) dragging.value = false
}
function drop(event: DragEvent) {
    dragging.value = false
    if (!event.dataTransfer?.types.includes('Files')) return
    event.preventDefault()
    select(event.dataTransfer.files)
}
const dark = ref(false)
let systemTheme: MediaQueryList
function syncTheme() {
    const mode = document.documentElement.style.colorScheme
    dark.value = mode ? mode === 'dark' : systemTheme.matches
}
function toggleTheme() {
    const mode = dark.value ? 'light' : 'dark'
    document.documentElement.style.colorScheme = mode
    syncTheme()
    try {
        localStorage.setItem('teburu-theme', mode)
    } catch {
        // The current page can still change theme without storage.
    }
}
onMounted(() => {
    const start = performance.now()
    // A module is shareable. Each workbook still has its own memory and worker.
    preload = Promise.resolve()
        .then(() => WebAssembly.compileStreaming(fetch(wasm)))
        .then((module) => {
            preloadMs = performance.now() - start
            return module
        })
        .catch(() => undefined)
    prepareWorker()
    systemTheme = window.matchMedia('(prefers-color-scheme: dark)')
    syncTheme()
    systemTheme.addEventListener('change', syncTheme)
    window.addEventListener('dragover', drag)
    window.addEventListener('dragleave', leave)
    window.addEventListener('drop', drop)
})
onUnmounted(() => {
    spare?.terminate()
    systemTheme.removeEventListener('change', syncTheme)
    window.removeEventListener('dragover', drag)
    window.removeEventListener('dragleave', leave)
    window.removeEventListener('drop', drop)
})
function chooseTab(item: string) {
    result.value = -1
    tab.value = item
    page.value = 0
}
function resetSearch() {
    page.value = 0
    result.value = -1
}
function find(step: number) {
    if (query.value) lookup(result.value < 0 ? (step < 0 ? -1 : 0) : result.value + step)
}
function selectSheet(name: string) {
    if (name === sheet.value) return
    sheet.value = name
    resetSearch()
}
function showSheet(name: string) {
    sheet.value = name
    chooseTab('Sheet')
}
async function showCell(address: string) {
    chooseTab('Sheet')
    await nextTick()
    grid.value?.go(address)
}
async function sample() {
    const request = new AbortController()
    sampleRequest = request
    error.value = ''
    busy.value = true
    opening.value = 'Stationery.xlsm'
    try {
        const response = await fetch(demo, { signal: request.signal })
        if (!response.ok) throw Error()
        const file = new File([await response.blob()], 'Stationery.xlsm')
        if (request.signal.aborted) return
        cancelOpen()
        open(file, true)
    } catch {
        if (request.signal.aborted) return
        cancelOpen()
        error.value = 'Could not load the sample. Try again.'
    }
}
</script>

<template>
    <section>
        <input hidden ref="picker" type="file" accept=".xlsx,.xlsm,.xltx,.xltm" @change="pick" />
        <header :class="{ viewer: book }">
            <h1 class="row">
                <img src="/mark.svg" width="27" height="27" alt="" />Teburu<small v-if="book"
                    >Playground</small
                >
            </h1>
            <template v-if="book">
                <div class="filename">
                    <strong :title="name">{{ name }}</strong>
                    <span v-if="edited">Unsaved edits</span>
                    <span v-else-if="example">Sample</span>
                </div>
                <button
                    class="open-file"
                    aria-label="Open another workbook"
                    title="Open another workbook"
                    :disabled="busy"
                    @click="picker?.click()"
                >
                    <FolderOpen :size="17" /><span>Open</span>
                </button>
                <button class="download" :disabled="busy" @click="send({ action: 'download' })">
                    <Download :size="16" />Download copy
                </button>
                <button
                    aria-label="Close workbook"
                    title="Close workbook"
                    @click="allowDiscard() && close()"
                >
                    <X :size="18" />
                </button>
            </template>
            <slot v-else name="links" />
            <button
                class="theme"
                aria-label="Dark mode"
                :aria-pressed="dark"
                :title="dark ? 'Switch to light mode' : 'Switch to dark mode'"
                @click="toggleTheme"
            >
                <Sun v-if="dark" :size="19" />
                <Moon v-else :size="19" />
            </button>
        </header>
        <div v-if="!book && !opening" class="landing">
            <div class="hero">
                <slot name="intro" />
                <img src="/landscape.svg" width="540" height="360" alt="" draggable="false" />
            </div>
            <section class="playground" aria-labelledby="playground-title">
                <div>
                    <h2 id="playground-title">Browser playground</h2>
                    <p>
                        Try the engine in this demo. Edit cells, recalculate formulas and run
                        macros. Your file stays on this device.
                    </p>
                </div>
                <div>
                    <div class="actions">
                        <button class="sample" @click="sample">
                            Try the sample workbook<ArrowRight :size="16" />
                        </button>
                        <button
                            class="open-demo"
                            aria-describedby="formats"
                            @click="picker?.click()"
                        >
                            <FolderOpen :size="18" />Choose file
                        </button>
                    </div>
                    <p id="formats">
                        <span class="drop-hint">Or drop a file anywhere · </span>XLSX, XLSM, XLTX or
                        XLTM · {{ maxWorkbookMiB }} MiB max
                    </p>
                    <p v-if="error" role="alert">{{ error }}</p>
                </div>
            </section>
            <slot />
        </div>
        <div v-if="dragging" class="drop-overlay">
            {{ book ? 'Drop to open another workbook' : 'Drop to open' }}
        </div>
        <div v-if="opening" class="opening">
            <span role="status">Opening {{ opening }}…</span>
            <button @click="cancelOpen">Cancel</button>
        </div>
        <p v-if="error && (book || opening)" role="alert">{{ error }}</p>
        <div v-if="book" :key="generation" :inert="!!opening">
            <nav class="tabs" aria-label="Workbook views">
                <template v-for="(icon, item) in views" :key="item">
                    <button
                        v-if="item === 'Sheet' || book.info.hasVbaProject"
                        :disabled="busy && item === 'Macros' && !macros"
                        :aria-pressed="tab === item"
                        @click="chooseTab(item)"
                    >
                        <component :is="icon" :size="16" />{{ item }}
                        <span
                            v-if="item === 'Macros' && (report?.pending || sourceEditor?.changed)"
                            aria-hidden="true"
                            >●</span
                        >
                    </button>
                </template>
                <select
                    aria-label="More views"
                    title="All cells, formulas, file details and performance"
                    :value="tab in views ? '' : tab"
                    @change="chooseTab(($event.target as HTMLSelectElement).value)"
                >
                    <option disabled value="">More</option>
                    <option value="Cells">All cells</option>
                    <option value="Formulas">Formulas</option>
                    <option value="Details">File details</option>
                    <option value="Performance">Performance</option>
                </select>
            </nav>
            <PerformancePanel
                v-if="tab === 'Performance' && timings"
                :timings="timings"
                :book="book"
            />
            <div v-if="tab === 'Details'">
                <h3>Workbook sheets</h3>
                <div class="scroll">
                    <table>
                        <thead>
                            <tr>
                                <th>Sheet</th>
                                <th>Cells</th>
                                <th>Visibility</th>
                            </tr>
                        </thead>
                        <tbody>
                            <tr v-for="s in book.info.sheets" :key="s.id">
                                <td>
                                    <button class="cell-link" @click="showSheet(s.name)">
                                        {{ s.name }}
                                    </button>
                                </td>
                                <td>{{ s.cellCount }}</td>
                                <td>{{ s.visibility }}</td>
                            </tr>
                        </tbody>
                    </table>
                </div>
                <p v-if="diagnosticCount > 50" role="status">
                    {{
                        diagnosticCount > 100
                            ? `${diagnosticCount} calculation diagnostics (showing first 100 in JSON below).`
                            : `${diagnosticCount} calculation diagnostics.`
                    }}
                </p>
                <details
                    :open="detailsOpen"
                    @toggle="detailsOpen = ($event.target as HTMLDetailsElement).open"
                >
                    <summary>Workbook and calculation data (JSON)</summary>
                    <pre v-if="detailsOpen">{{ detailsJson }}</pre>
                </details>
            </div>
            <div class="workspace" :class="{ split: macros }">
                <SourceEditor
                    v-if="book.vba && macrosOpened"
                    v-show="macros"
                    :active="macros"
                    v-model:macro-index="macroIndex"
                    @update:macro-index="report = undefined"
                    ref="sourceEditor"
                    @clear-error="error = ''"
                    :vba="book.vba"
                    :busy="busy"
                    :pending="!!report?.pending"
                    :password="password"
                    @send="send"
                />
                <div
                    class="worksheet"
                    v-show="tab !== 'Details' && tab !== 'Performance' && (!macros || showCells)"
                >
                    <div class="sheet-tools">
                        <span v-if="calculating" role="status">Updating saved results…</span>
                        <span class="tip" v-else-if="inGrid">{{
                            example && !edited
                                ? 'Double-click B2 to change the quantity. Press Enter to update the total.'
                                : 'Double-click a cell to edit it.'
                        }}</span>
                        <span v-else>{{ matchCount }} matches</span>
                        <div class="find">
                            <Search :size="16" />
                            <input
                                ref="search"
                                type="search"
                                placeholder="Find in sheet"
                                aria-label="Search cells"
                                v-model="query"
                                @input="resetSearch"
                                @keydown.enter.prevent="inGrid && find($event.shiftKey ? -1 : 1)"
                            />
                            <template v-if="query && inGrid">
                                <span role="status">{{
                                    searching
                                        ? 'Searching…'
                                        : result >= 0
                                          ? result + 1 + ' / ' + matchCount
                                          : matchCount + ' found'
                                }}</span>
                                <button
                                    aria-label="Previous match"
                                    :disabled="!searching && !matchCount"
                                    @click="find(-1)"
                                >
                                    <ChevronUp :size="16" />
                                </button>
                                <button
                                    aria-label="Next match"
                                    :disabled="!searching && !matchCount"
                                    @click="find(1)"
                                >
                                    <ChevronDown :size="16" />
                                </button>
                            </template>
                        </div>
                    </div>
                    <p v-if="book.calculationError" role="alert">
                        Results may be out of date. {{ book.calculationError }}
                    </p>
                    <div
                        v-show="inGrid"
                        @keydown.ctrl.f.prevent="search?.select()"
                        @keydown.meta.f.prevent="search?.select()"
                    >
                        <Grid
                            ref="grid"
                            @view="requestView"
                            @interact="navigateOnResult = false"
                            :key="sheet"
                            :sheet="sheet"
                            :book="book"
                            :busy="busy"
                            @send="send"
                        />
                    </div>
                    <nav class="sheet-tabs" :class="{ detached: !inGrid }" aria-label="Sheets">
                        <template v-for="s in book.info.sheets" :key="s.id">
                            <button
                                v-if="s.visibility === 'visible' || s.name === sheet"
                                :aria-pressed="s.name === sheet"
                                :title="s.visibility === 'visible' ? s.name : s.name + ' (hidden)'"
                                @click="selectSheet(s.name)"
                            >
                                {{ s.name }}
                            </button>
                        </template>
                    </nav>
                    <template v-if="tab === 'Cells' || tab === 'Formulas'">
                        <div class="scroll">
                            <table>
                                <thead>
                                    <tr>
                                        <th>Cell</th>
                                        <th>Type</th>
                                        <th>Value</th>
                                        <th>Formula</th>
                                    </tr>
                                </thead>
                                <tbody>
                                    <tr v-for="c in matches" :key="c.address">
                                        <td>
                                            <button class="cell-link" @click="showCell(c.address)">
                                                {{ c.address }}
                                            </button>
                                        </td>
                                        <td>{{ c.type }}</td>
                                        <td>{{ c.value }}</td>
                                        <td>{{ c.formula }}</td>
                                    </tr>
                                </tbody>
                            </table>
                        </div>
                        <div class="spread">
                            <button :disabled="!page" @click="page--">Previous</button>
                            <span>{{
                                matchCount
                                    ? page * 50 +
                                      1 +
                                      '–' +
                                      Math.min(page * 50 + 50, matchCount) +
                                      ' of ' +
                                      matchCount
                                    : 'No matching cells'
                            }}</span>
                            <button :disabled="(page + 1) * 50 >= matchCount" @click="page++">
                                Next
                            </button>
                        </div>
                    </template>
                </div>
                <aside v-show="macros" aria-label="VBA sandbox">
                    <p v-if="book.warning">{{ book.warning }}</p>
                    <Sandbox
                        v-if="book.vba"
                        :vba="book.vba"
                        v-model:password="password"
                        :draft="!!sourceEditor?.dirty"
                        :cell="grid?.selection"
                        :selected="selected"
                        v-model:show-cells="showCells"
                        :sample="example"
                        :modified="!!sourceEditor?.changed"
                        :report="report"
                        :busy="busy"
                        @send="send"
                    />
                </aside>
            </div>
        </div>
    </section>
</template>
