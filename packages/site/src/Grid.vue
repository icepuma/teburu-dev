<script setup lang="ts">
import { RotateCw } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import type { Command, Inspection } from './engine'
const props = defineProps<{ book: Inspection; sheet: string; busy: boolean }>()
const emit = defineEmits<{ send: [command: Command] }>()
const cells = computed(
    () => new Map(props.book.cells.filter((c) => c.sheet === props.sheet).map((c) => [c.address, c])),
)
const address = ref('A1')
const entry = ref('A1')
const text = ref('')
const input = ref<HTMLInputElement>()
const row = ref(1)
const column = ref(1)
function letter(n: number): string {
    return n > 0 ? letter(Math.floor((n - 1) / 26)) + String.fromCharCode(65 + ((n - 1) % 26)) : ''
}
const columns = computed(() =>
    Array.from({ length: Math.min(12, 16385 - column.value) }, (_, i) => letter(i + column.value)),
)
const rows = computed(() =>
    Array.from({ length: Math.min(30, 1048577 - row.value) }, (_, i) => i + row.value),
)
function select(key: string) {
    address.value = entry.value = key
    const cell = cells.value.get(key)
    text.value = cell?.formula || cell?.value || ''
}
watch(cells, () => select(address.value), { immediate: true })
function jump() {
    const parts = /^([A-Z]{1,3})([1-9]\d{0,6})$/.exec(entry.value.toUpperCase())
    const x = parts ? [...parts[1]!].reduce((n, c) => 26 * n + c.charCodeAt(0) - 64, 0) : 0
    const y = Number(parts?.[2])
    if (!x || x > 16384 || y > 1048576) {
        entry.value = address.value
        return
    }
    row.value = y
    column.value = x
    select(letter(x) + y)
}
function typeInCell(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey || props.busy) return
    if (event.key === 'Enter' || event.key === 'F2') {
        event.preventDefault()
        input.value?.select()
    } else if (event.key === 'Delete' || event.key === 'Backspace' || event.key.length === 1) {
        event.preventDefault()
        text.value = event.key.length === 1 ? event.key : ''
        input.value?.focus()
    }
}
function apply() {
    const current = cells.value.get(address.value)
    if (text.value === (current?.formula || current?.value || '')) return
    if (!props.busy)
        emit('send', { action: 'edit', sheet: props.sheet, address: address.value, text: text.value })
}
</script>
<template>
    <form class="bar" @submit.prevent="apply">
        <input
            aria-label="Go to cell"
            v-model="entry"
            @keydown.enter.prevent="jump"
            @blur="entry !== address && jump()"
        />
        <i>ƒx</i>
        <input
            aria-label="Cell value or formula"
            ref="input"
            v-model="text"
            :disabled="busy"
            placeholder="Value or =formula"
            @keydown.esc="select(address)"
        />
        <button :disabled="busy">Apply</button>
        <button
            type="button"
            aria-label="Recalculate"
            title="Recalculate"
            :disabled="busy"
            @click="emit('send', { action: 'calculate' })"
        >
            <RotateCw :size="15" />
        </button>
    </form>
    <div class="scroll" :key="row + '-' + column">
        <table class="grid" aria-label="Workbook cells">
            <thead>
                <tr>
                    <th></th>
                    <th v-for="c in columns" :key="c">{{ c }}</th>
                </tr>
            </thead>
            <tbody>
                <tr v-for="r in rows" :key="r">
                    <th>{{ r }}</th>
                    <td v-for="c in columns" :key="c">
                        <button
                            :aria-label="c + r"
                            :aria-pressed="address === c + r"
                            :title="cells.get(c + r)?.formula || cells.get(c + r)?.value"
                            :class="{
                                formula: cells.get(c + r)?.formula,
                                number: cells.get(c + r)?.type === 'number',
                            }"
                            @focus="select(c + r)"
                            @keydown="typeInCell"
                            @click="select(c + r)"
                            @dblclick="input?.select()"
                        >
                            {{ cells.get(c + r)?.value }}
                        </button>
                    </td>
                </tr>
            </tbody>
        </table>
    </div>
    <div class="spread paging">
        <button :disabled="column === 1" @click="column = Math.max(1, column - 12)">← Columns</button>
        <button :disabled="row === 1" @click="row = Math.max(1, row - 30)">↑ Rows</button>
        <button :disabled="row + 30 > 1048576" @click="row += 30">Rows ↓</button>
        <button :disabled="column + 12 > 16384" @click="column += 12">Columns →</button>
    </div>
    <p role="status" class="hint">
        {{ busy ? 'Working…' : 'Select a cell to edit it. Press Enter to recalculate.' }}
        {{ book.calculation?.diagnostics.length ? 'See Details for calculation warnings.' : '' }}
    </p>
</template>
<style scoped>
.bar {
    display: flex;
    align-items: center;
    margin: 0;
    border: 1px solid var(--colors-line);
    border-bottom: 0;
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
.bar button {
    padding: 10px;
}
.scroll {
    height: clamp(300px, 44vh, 540px);
    margin: 0;
    border: 1px solid var(--colors-line);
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
    height: 32px;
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
    color: var(--colors-pine);
}
.grid button:hover {
    text-decoration: none;
    background: #f4f6fb;
}
.grid button[aria-pressed='true'] {
    box-shadow: inset 0 0 0 2px var(--colors-pine);
    background: #eff5ff;
}
.hint {
    order: 1;
    font-size: 13px;
    margin: 10px 0;
}
.paging {
    font-size: 12px;
    margin: 10px 0;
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
