<script setup lang="ts">
import { RotateCw, ChevronLeft, ChevronRight, ChevronUp, ChevronDown } from '@lucide/vue'
import { computed, nextTick, ref, watch } from 'vue'
import { viewport, letter, pageRows, pageColumns } from './viewport'
import type { Command, Inspection } from './engine'
const props = defineProps<{ book: Inspection; sheet: string; busy: boolean }>()
const emit = defineEmits<{ send: [command: Command]; view: [range: string]; interact: [] }>()
const address = ref('A1')
const entry = ref('A1')
const text = ref('')
const inline = ref(false)
const table = ref<HTMLTableElement>()
const invalid = ref(false)
const row = ref(1)
const column = ref(1)
const range = computed(() => viewport(row.value, column.value))
const loading = computed(() => props.sheet !== props.book.sheet || range.value !== props.book.range)
const cells = computed(
    () => new Map((loading.value ? [] : props.book.cells).map((c) => [c.address, c])),
)
watch(range, (next) => emit('view', next))
const columns = computed(() =>
    Array.from({ length: Math.min(pageColumns, 16385 - column.value) }, (_, i) =>
        letter(i + column.value),
    ),
)
const rows = computed(() =>
    Array.from({ length: Math.min(pageRows, 1048577 - row.value) }, (_, i) => i + row.value),
)
const gridRows = computed(() => {
    const sheetStyles = props.book.styles
    const plainFormula = !sheetStyles[0]
    return rows.value.map((r) => ({
        row: r,
        cells: columns.value.map((c) => {
            const key = c + r
            const cell = cells.value.get(key)
            const label = cell?.display ?? cell?.value ?? ''
            return {
                key,
                label,
                ariaLabel: label ? key + ', ' + label : key,
                title: cell?.formula || cell?.value || undefined,
                style: sheetStyles[cell?.style ?? 0],
                formula: Boolean(cell?.formula && plainFormula),
                numeric: Boolean(cell?.numeric),
            }
        }),
    }))
})
function select(key: string) {
    emit('interact')
    inline.value = false
    invalid.value = false
    address.value = entry.value = key
    const cell = cells.value.get(key)
    text.value = cell?.formula || cell?.value || ''
}
// Show the stored value after an edit, including any input conversion.
watch(
    () => props.book.info.revision,
    () => select(address.value),
)
watch(
    cells,
    (current, previous) => {
        // Background calculation must not discard a draft or close the editor.
        const before = previous?.get(address.value)
        if (inline.value || text.value !== (before?.formula || before?.value || '')) return
        const active = current.get(address.value)
        text.value = active?.formula || active?.value || ''
    },
    { immediate: true },
)
function coordinates(key: string) {
    const parts = /^([A-Z]{1,3})([1-9]\d{0,6})$/.exec(key.toUpperCase().trim())
    if (!parts) return
    const x = [...parts[1]!].reduce((n, c) => 26 * n + c.charCodeAt(0) - 64, 0)
    const y = Number(parts[2])
    if (x <= 16384 && y <= 1048576) return { x, y }
}
const position = computed(() => coordinates(address.value)!)
async function move(x: number, y: number, focus = true) {
    if (x < 1 || x > 16384 || y < 1 || y > 1048576) return
    if (x < column.value || x >= column.value + pageColumns)
        column.value = x - ((x - 1) % pageColumns)
    if (y < row.value || y >= row.value + pageRows) row.value = y - ((y - 1) % pageRows)
    select(letter(x) + y)
    await nextTick()
    const active = table.value?.querySelector<HTMLButtonElement>('[aria-pressed="true"]')
    if (focus) active?.focus({ preventScroll: true })
    active?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
}
function go(key: string, focus = true) {
    const point = coordinates(key)
    if (point) move(point.x, point.y, focus)
    else invalid.value = true
}
const selection = computed(() => cells.value.get(address.value))
defineExpose({ go, selection })
const directions: Record<string, [number, number]> = {
    ArrowLeft: [-1, 0],
    ArrowRight: [1, 0],
    ArrowUp: [0, -1],
    ArrowDown: [0, 1],
}
function copyCell(event: ClipboardEvent) {
    if (!event.clipboardData || window.getSelection()?.toString()) return
    event.preventDefault()
    event.clipboardData.setData('text/plain', cells.value.get(address.value)?.value ?? '')
}
async function editHere(replacement?: string) {
    if (props.busy || loading.value) return
    emit('interact')
    inline.value = true
    if (replacement !== undefined) text.value = replacement
    await nextTick()
    const editor = table.value?.querySelector<HTMLInputElement>('.cell-editor')
    editor?.focus()
    if (replacement === undefined) editor?.select()
}
function finishInline(event: FocusEvent) {
    if (!inline.value) return
    inline.value = false
    if ((event.relatedTarget as Element | null)?.closest('.bar')) return
    apply(false)
}
function typeInCell(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey) return
    const delta = directions[event.key]
    if (Array.isArray(delta)) {
        event.preventDefault()
        move(position.value.x + delta[0], position.value.y + delta[1])
    } else if (props.busy) {
        return
    } else if (event.key === 'Enter' || event.key === 'F2') {
        event.preventDefault()
        editHere()
    } else if (event.key === 'Delete' || event.key === 'Backspace' || event.key.length === 1) {
        event.preventDefault()
        editHere(event.key.length === 1 ? event.key : '')
    }
}
function resetEntry() {
    entry.value = address.value
    invalid.value = false
}
function apply(focus = true) {
    inline.value = false
    const current = cells.value.get(address.value)
    if (text.value === (current?.formula || current?.value || '')) {
        if (focus) go(address.value)
        return
    }
    if (!props.busy && !loading.value)
        emit('send', {
            action: 'edit',
            sheet: props.sheet,
            address: address.value,
            text: text.value,
        })
    if (focus)
        table.value
            ?.querySelector<HTMLButtonElement>('[aria-pressed="true"]')
            ?.focus({ preventScroll: true })
}
</script>
<template>
    <form class="bar" @submit.prevent="apply()">
        <input
            aria-label="Go to cell"
            v-model="entry"
            title="Go to cell (e.g. D7)"
            :aria-invalid="invalid"
            @focus="(inputAddress) => (inputAddress.target as HTMLInputElement).select()"
            @keydown.enter.prevent="go(entry)"
            @keydown.esc="resetEntry"
            @blur="resetEntry"
        />
        <i>ƒx</i>
        <input
            aria-label="Cell value or formula"
            v-model="text"
            :disabled="busy || loading"
            @input="emit('interact')"
            placeholder="Value or =formula"
            @keydown.esc="go(address)"
        />
        <button
            v-if="text !== (selection?.formula || selection?.value || '')"
            class="apply"
            :disabled="busy || loading"
        >
            Apply
        </button>
        <button
            type="button"
            aria-label="Recalculate"
            title="Recalculate"
            :disabled="busy || loading"
            @click="emit('send', { action: 'calculate' })"
        >
            <RotateCw :size="15" />
        </button>
    </form>
    <p v-if="book.styleWarning" role="status">
        Teburu could not read the cell styles. The grid shows plain values.
    </p>
    <p v-if="invalid" role="alert">Enter a cell address from A1 to XFD1048576.</p>
    <div class="scroll" :key="row + '-' + column">
        <table ref="table" class="grid" aria-label="Workbook cells">
            <thead>
                <tr>
                    <th></th>
                    <th v-for="c in columns" :key="c" :class="{ active: c === letter(position.x) }">
                        {{ c }}
                    </th>
                </tr>
            </thead>
            <tbody>
                <tr v-for="entry in gridRows" :key="entry.row">
                    <th :class="{ active: entry.row === position.y }">{{ entry.row }}</th>
                    <td v-for="cell in entry.cells" :key="cell.key">
                        <button
                            :data-cell="cell.key"
                            :aria-label="cell.ariaLabel"
                            :tabindex="address === cell.key ? 0 : -1"
                            :aria-pressed="address === cell.key"
                            :title="cell.title"
                            :style="cell.style"
                            :class="{
                                formula: cell.formula,
                                number: cell.numeric,
                            }"
                            @focus="select(cell.key)"
                            @keydown="typeInCell"
                            @copy="copyCell"
                            @click="select(cell.key)"
                            @dblclick="editHere()"
                        >
                            {{ cell.label }}
                        </button>
                        <input
                            v-if="inline && address === cell.key"
                            class="cell-editor"
                            :aria-label="'Edit ' + address"
                            v-model="text"
                            @blur="finishInline"
                            @keydown.enter.prevent="apply()"
                            @keydown.esc.prevent="go(address)"
                        />
                    </td>
                </tr>
            </tbody>
        </table>
    </div>
    <div class="paging">
        <div>
            <button
                aria-label="Previous columns"
                :disabled="column === 1"
                @click="move(column - pageColumns, position.y, false)"
            >
                <ChevronLeft :size="16" />
            </button>
            {{ columns[0] }}–{{ columns.at(-1) }}
            <button
                aria-label="Next columns"
                :disabled="column + pageColumns > 16384"
                @click="move(column + pageColumns, position.y, false)"
            >
                <ChevronRight :size="16" />
            </button>
        </div>
        <div>
            <button
                aria-label="Previous rows"
                :disabled="row === 1"
                @click="move(position.x, row - pageRows, false)"
            >
                <ChevronUp :size="16" />
            </button>
            {{ row }}–{{ rows.at(-1) }}
            <button
                aria-label="Next rows"
                :disabled="row + pageRows > 1048576"
                @click="move(position.x, row + pageRows, false)"
            >
                <ChevronDown :size="16" />
            </button>
        </div>
        <span role="status">{{
            loading
                ? 'Reading cells…'
                : busy
                  ? 'Working…'
                  : 'Press Enter to apply an edit or Esc to cancel.'
        }}</span>
    </div>
    <p v-if="book.calculation?.diagnostics.length" role="status">
        Select More → File details for calculation warnings.
    </p>
</template>
<style scoped>
.bar,
.scroll {
    background: var(--surface);
}
.bar {
    display: flex;
    align-items: center;
    margin: 0;
    border: 1px solid var(--colors-line);
    border-bottom: 0;
    border-radius: 8px 8px 0 0;
}
.bar input {
    min-width: 0;
    flex: 1;
    border: none;
    font-family: 'IBM Plex Mono', monospace;
}
.bar input:first-child {
    max-width: 76px;
    text-align: center;
    border-right: 1px solid var(--colors-line);
}
.bar i {
    padding-left: 12px;
    color: var(--colors-muted);
}
.bar .apply {
    color: var(--accent);
    font-weight: 700;
}
.bar button {
    padding: 10px;
}
.scroll {
    height: clamp(300px, 100dvh - 322px, 960px);
    max-height: none;
    scroll-padding: 32px 0 0 52px;
    margin: 0;
    border: 1px solid var(--colors-line);
}
.grid td {
    height: 32px;
    position: relative;
}
.grid .cell-editor {
    position: absolute;
    inset: 0;
    width: 100%;
    padding: 3px 8px;
    background: var(--surface);
    border-radius: 0;
    border: 2px solid var(--focus);
    outline: none;
}
.grid td,
.grid th {
    padding: 0;
    border: 1px solid var(--colors-line);
}
.grid th {
    text-align: center;
    min-width: 42px;
    position: sticky;
    top: 0;
    padding: 4px;
    font-size: 12px;
    font-weight: 500;
    z-index: 1;
}
.grid tbody th {
    left: 0;
    z-index: 0;
}
.grid button {
    display: block;
    width: 100%;
    min-height: 32px;
    height: 100%;
    line-height: 1.25;
    padding: 4px 10px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 220px;
    min-width: 120px;
    color: inherit;
    font-weight: 400;
    text-align: left;
}
.grid button.number,
.grid button.formula {
    text-align: right;
    font-variant-numeric: tabular-nums;
}
.grid button.formula {
    color: light-dark(#155d64, #92dacf);
    font-weight: 600;
}
.grid button:hover {
    text-decoration: none;
    background: var(--panel);
}
.grid button[aria-pressed='true'] {
    box-shadow: inset 0 0 0 2px var(--focus);
    background: var(--selected);
}
.grid th.active {
    background: var(--selected);
    color: var(--alert);
    font-weight: 700;
}
.grid thead th:first-child {
    left: 0;
    z-index: 2;
}
.paging,
.paging div {
    display: flex;
    align-items: center;
    gap: 8px;
}
.paging {
    font-size: 13px;
    padding: 4px 8px;
    border: 1px solid var(--colors-line);
    border-top: 0;
    background: var(--panel);
}
.paging button {
    padding: 8px;
}
.paging span {
    margin-left: auto;
}
@media (max-width: 720px) {
    .paging {
        justify-content: space-between;
    }
    .paging span {
        display: none;
    }
}
@media (max-width: 600px) {
    .grid td {
        min-width: 0;
    }
    .grid button {
        font-size: 13px;
        width: clamp(72px, calc((100vw - 68px) / 4), 120px);
        min-width: 0;
        padding: 4px;
    }
    .grid th {
        min-width: 28px;
    }
    .bar input:first-child {
        max-width: 52px;
    }
}
</style>
