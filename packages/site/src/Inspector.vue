<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, shallowRef } from 'vue'
import { FolderOpen, Download, X, Search } from '@lucide/vue'
import { css } from '../styled-system/css'
import type { Command, Inspection } from './engine'
import type { VbaExecutionReport } from '../../teburu-wasm'
import demo from '../../../crates/teburu-wasm/tests/fixtures/macro.xlsm?url'
import Grid from './Grid.vue'
import Sandbox from './Sandbox.vue'

const picker = ref<HTMLInputElement>()
const book = shallowRef<Inspection>()
const report = shallowRef<VbaExecutionReport>()
const name = ref('')
const example = ref(false)
const error = ref('')
const busy = ref(false)
const dragging = ref(false)
let worker: Worker | undefined
let timer: number
let edited = false
function allowDiscard() {
    return !edited || window.confirm('Discard your edits? Download a copy first to keep them.')
}
const sheet = ref('')
const tab = ref('Grid')
const query = ref('')
const page = ref(0)
const matches = computed(() => {
    const term = query.value.toLowerCase()
    return (
        book.value?.cells.filter(
            (c) =>
                c.sheet === sheet.value &&
                (tab.value !== 'Formulas' || c.formula) &&
                [c.address, c.value, c.formula].some((v) => v.toLowerCase().includes(term)),
        ) ?? []
    )
})
function close() {
    edited = false
    worker?.terminate()
    worker = undefined
    clearTimeout(timer)
    busy.value = false
    error.value = query.value = ''
    page.value = 0
    tab.value = 'Grid'
    book.value = report.value = undefined
}
onUnmounted(close)

function send(command: Command) {
    if (command.action === 'edit') edited = true
    busy.value = true
    error.value = ''
    if (command.action === 'run') report.value = undefined
    if (command.action === 'open')
        timer = window.setTimeout(() => {
            close()
            error.value = 'Processing took too long. Try a smaller workbook.'
        }, 30000)
    worker!.postMessage(command)
}
function open(file?: File, sample = false) {
    dragging.value = false
    if (!file || (busy.value && !sample)) return
    if (!/\.xl[st][xm]$/i.test(file.name)) {
        error.value = 'Choose an .xlsx, .xlsm, .xltx or .xltm file.'
        return
    }
    if (file.size > 25 * 1024 * 1024) {
        error.value = 'Choose a workbook of 25 MiB or less.'
        return
    }
    if (!allowDiscard()) return
    close()
    example.value = sample
    name.value = file.name
    worker = new Worker(new URL('./engine.ts', import.meta.url), { type: 'module' })
    worker.onerror = () => {
        close()
        error.value = 'The workbook engine stopped. Try a smaller workbook.'
    }
    worker.onmessage = ({ data }) => {
        clearTimeout(timer)
        busy.value = false
        if (data.error) {
            if (!book.value) close()
            error.value = data.error
        } else if (data.book) {
            if (!book.value) sheet.value = data.book.info.sheets[0]?.name ?? ''
            book.value = data.book
        } else if (data.bytes) {
            const link = document.createElement('a')
            link.href = URL.createObjectURL(new Blob([data.bytes]))
            link.download = 'edited-' + name.value
            link.click()
            edited = false
            setTimeout(() => URL.revokeObjectURL(link.href), 10000)
        } else report.value = data.report
    }
    send({ action: 'open', file, sample })
}
function pick() {
    if (!picker.value) return
    open(picker.value.files?.[0])
    picker.value.value = ''
}
function chooseTab(item: string) {
    tab.value = item
    page.value = 0
}
async function sample() {
    busy.value = true
    try {
        const response = await fetch(demo)
        if (!response.ok) throw Error()
        open(new File([await response.blob()], 'Stationery.xlsm'), true)
    } catch {
        busy.value = false
        error.value = 'Could not load the sample. Try again.'
    }
}
onMounted(sample)
</script>

<template>
    <section
        :class="{ dragging }"
        @dragover.prevent="dragging = true"
        @dragleave="dragging = false"
        @drop.prevent="open($event.dataTransfer?.files[0])"
    >
        <div class="toolbar">
            <input
                hidden
                ref="picker"
                type="file"
                accept=".xlsx,.xlsm,.xltx,.xltm"
                @change="pick"
            />
            <button class="primary" :disabled="busy" @click="picker?.click()">
                <FolderOpen :size="17" />Open workbook
            </button>
            <span class="filename" v-if="book">{{ name }}<span v-if="example"> (sample)</span></span>
            <button v-if="book" aria-label="Close workbook" @click="allowDiscard() && close()">
                <X :size="16" />
            </button>
            <button v-else-if="!busy" @click="sample">Open sample</button>
            <span v-else>Opening workbook…</span>
            <button v-if="book" class="download" :disabled="busy" @click="send({ action: 'download' })">
                <Download :size="16" />Download copy
            </button>
        </div>
        <p
            v-if="error"
            role="alert"
            :class="css({ color: '#92291a', marginBlock: '16px', overflowWrap: 'anywhere' })"
        >
            {{ error }}
        </p>
        <div v-if="book">
            <div class="tabs">
                <button
                    v-for="item in [
                        'Grid',
                        'Cells',
                        'Formulas',
                        'Details',
                        ...(book.info.hasVbaProject ? ['VBA'] : []),
                    ]"
                    :key="item"
                    :aria-pressed="tab === item"
                    @click="chooseTab(item)"
                >
                    {{ item }}
                </button>
                <select aria-label="Sheet" v-model="sheet" @change="page = 0">
                    <option v-for="s in book.info.sheets" :value="s.name" :key="s.id">
                        {{ s.name }}
                    </option>
                </select>
            </div>
            <pre v-if="tab === 'Details'">{{
                JSON.stringify({ info: book.info, calculation: book.calculation }, null, 2)
            }}</pre>
            <div v-else-if="tab !== 'VBA'">
                <label v-if="tab !== 'Grid'" class="row"
                    ><Search :size="18" /><input
                        type="search"
                        placeholder="Search cells"
                        aria-label="Search cells"
                        v-model="query"
                        @input="page = 0"
                /></label>
                <p v-if="book.calculationError" role="alert">
                    Results may be out of date. {{ book.calculationError }}
                </p>
                <Grid
                    v-if="tab === 'Grid'"
                    :key="sheet"
                    :sheet="sheet"
                    :book="book"
                    :busy="busy"
                    @send="send"
                />
                <template v-else>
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
                                <tr
                                    v-for="c in matches.slice(page * 50, page * 50 + 50)"
                                    :key="c.address"
                                >
                                    <td>{{ c.address }}</td>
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
                            matches.length
                                ? page * 50 +
                                  1 +
                                  '–' +
                                  Math.min(page * 50 + 50, matches.length) +
                                  ' of ' +
                                  matches.length
                                : 'No matching cells'
                        }}</span>
                        <button :disabled="(page + 1) * 50 >= matches.length" @click="page++">
                            Next
                        </button>
                    </div>
                </template>
            </div>
            <div v-show="tab === 'VBA'">
                <p v-if="book.warning">{{ book.warning }}</p>
                <Sandbox v-if="book.vba" :vba="book.vba" :report="report" :busy="busy" @send="send" />
            </div>
        </div>
        <p class="note">
            Files stay in your browser. Open or drop an .xlsx, .xlsm, .xltx or .xltm file up to 25 MiB.
        </p>
    </section>
</template>
