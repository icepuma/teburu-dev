<script setup lang="ts">
import { ref } from 'vue'
import type { Inspection } from './engine'
export interface Timings {
    preloadMs?: number
    waitMs: number
    startupMs: number
    initMs: number
    fileMs: number
    importMs: number
    metadataMs: number
    initialPageMs: number
    initialStylesMs: number
    transferMs: number
    renderMs?: number
    paintMs?: number
    searchMs?: number
}
defineProps<{ timings: Timings; book: Inspection }>()
function ms(n: number | undefined) {
    return n == null ? '—' : n.toFixed(1) + ' ms'
}
// Keys come from teburu-calc's lookup index. Unknown keys show as they are.
const refusalLabels: Record<string, string> = {
    too_small: 'fewer than 16 rows',
    too_large: 'range too large',
    evaluation_state: 'cycle or spill in progress',
    unsupported_lookup_value: 'lookup value cannot be indexed',
    build_budget: 'index budget used up',
    missing_sheet: 'sheet not found',
    pending_formula: 'formula in table not calculated yet',
    unsupported_key: 'error in key column',
    too_much_text: 'too much key text',
    untraced_formulas: 'formula dependencies not traced',
    blank_approximate: 'blank value in approximate match',
}
const metrics = ref<HTMLElement>()
const copyStatus = ref('')
async function copy() {
    const labels = metrics.value?.querySelectorAll('dt')
    if (!labels) return
    const text = Array.from(
        labels,
        (label) => label.textContent + '  ' + label.nextElementSibling?.textContent,
    ).join('\n')
    try {
        await navigator.clipboard.writeText(text)
        copyStatus.value = 'Measurements copied.'
    } catch {
        copyStatus.value = 'Select the measurements to copy them manually.'
    }
}
</script>

<template>
    <section class="performance" aria-labelledby="performance-title">
        <h3 id="performance-title">Performance</h3>
        <p>
            These measurements stay in this tab. They contain no file names, cell values or
            formulas.
        </p>
        <div ref="metrics" class="metrics">
            <div>
                <h4>Opening</h4>
                <dl>
                    <dt>First grid display</dt>
                    <dd>{{ ms(timings.paintMs) }}</dd>
                    <dt>Wait for WebAssembly</dt>
                    <dd>{{ ms(timings.waitMs) }}</dd>
                    <dt>Worker startup</dt>
                    <dd>{{ ms(timings.startupMs) }}</dd>
                    <dt>Worker initialization</dt>
                    <dd>{{ ms(timings.initMs) }}</dd>
                    <dt>File read</dt>
                    <dd>{{ ms(timings.fileMs) }}</dd>
                    <dt>Workbook import</dt>
                    <dd>{{ ms(timings.importMs) }}</dd>
                    <dt>Metadata</dt>
                    <dd>{{ ms(timings.metadataMs) }}</dd>
                    <dt>First page styles</dt>
                    <dd>{{ ms(timings.initialStylesMs) }}</dd>
                    <dt>First page with styles</dt>
                    <dd>{{ ms(timings.initialPageMs) }}</dd>
                    <dt>Result transfer</dt>
                    <dd>{{ ms(timings.transferMs) }}</dd>
                    <dt>Rendering</dt>
                    <dd>{{ ms(timings.renderMs) }}</dd>
                </dl>
            </div>
            <div>
                <h4>Workbook</h4>
                <dl>
                    <dt>Sheets</dt>
                    <dd>{{ book.info.sheetCount }}</dd>
                    <dt>Stored cells</dt>
                    <dd>{{ book.info.cellCount.toLocaleString('en-US') }}</dd>
                    <dt>WebAssembly memory</dt>
                    <dd>{{ (book.memory / 1048576).toFixed(1) }} MiB</dd>
                    <dt>Latest calculation</dt>
                    <dd>{{ ms(book.calculationMs) }}</dd>
                    <dt>Latest page read</dt>
                    <dd>{{ ms(book.pageMs) }}</dd>
                    <dt>Latest search</dt>
                    <dd>{{ ms(timings.searchMs) }}</dd>
                    <dt>WebAssembly preload</dt>
                    <dd>{{ ms(timings.preloadMs) }}</dd>
                </dl>
            </div>
            <div v-if="book.importProfile">
                <h4>Import</h4>
                <dl>
                    <dt>ZIP reads and checks</dt>
                    <dd>{{ ms(book.importProfile.zipMs) }}</dd>
                    <dt>Cells decoded directly</dt>
                    <dd>{{ book.importProfile.directCells }}</dd>
                    <dt>Finish cell storage</dt>
                    <dd>{{ ms(book.importProfile.compactMs) }}</dd>
                    <dt>Shared strings</dt>
                    <dd>{{ ms(book.importProfile.sharedStringsMs) }}</dd>
                    <template v-for="(elapsed, i) in book.importProfile.worksheetsMs" :key="i">
                        <dt>Worksheet {{ i + 1 }} XML</dt>
                        <dd>{{ ms(elapsed) }}</dd>
                    </template>
                </dl>
            </div>
            <div v-if="book.calculation">
                <h4>{{ book.calculation.profile.incremental ? 'Incremental calculation' : 'Full calculation' }}</h4>
                <dl>
                    <dt>Formulas</dt>
                    <dd>{{ book.calculation.profile.formulas }}</dd>
                    <dt>Formulas marked for calculation</dt>
                    <dd>{{ book.calculation.profile.dirtyCells }}</dd>
                    <dt>Formulas evaluated</dt>
                    <dd>{{ book.calculation.profile.evaluatedFormulas }}</dd>
                    <dt>Results reused from the previous calculation</dt>
                    <dd>{{ book.calculation.profile.formulas - book.calculation.profile.evaluatedFormulas }}</dd>
                    <dt>Static dependencies</dt>
                    <dd>{{ book.calculation.profile.dependencies }}</dd>
                    <dt>Passes</dt>
                    <dd>{{ book.calculation.profile.passes }}</dd>
                    <template v-if="book.calculation.profile.incremental">
                        <dt>Find affected formulas</dt>
                        <dd>{{ ms(book.calculation.profile.invalidationMs) }}</dd>
                        <dt>Prepare evaluation order and cache</dt>
                        <dd>{{ ms(book.calculation.profile.schedulingMs) }}</dd>
                        <dt>Evaluate formulas</dt>
                        <dd>{{ ms(book.calculation.profile.evaluationMs) }}</dd>
                        <dt>Update results and dependencies</dt>
                        <dd>{{ ms(book.calculation.profile.mergeMs) }}</dd>
                    </template>
                    <template v-else>
                        <dt>Binding and graph</dt>
                        <dd>{{ ms(book.calculation.profile.prepareMs) }}</dd>
                        <dt>Formula parsing</dt>
                        <dd>{{ ms(book.calculation.profile.parseMs) }}</dd>
                        <dt>Other preparation (estimated)</dt>
                        <dd>
                            {{ ms(Math.max(0, book.calculation.profile.prepareMs
                                - book.calculation.profile.parseMs
                                - book.calculation.profile.graphMs)) }}
                        </dd>
                        <dt>Graph construction</dt>
                        <dd>{{ ms(book.calculation.profile.graphMs) }}</dd>
                        <dt>Reused bindings</dt>
                        <dd>{{ book.calculation.profile.templateHits }}</dd>
                    </template>
                    <dt>Lookup indexes built</dt>
                    <dd>{{ book.calculation.profile.lookupBuilds }}</dd>
                    <dt>Lookup index hits</dt>
                    <dd>{{ book.calculation.profile.lookupHits }}</dd>
                    <template v-for="(count, reason) in book.calculation.profile.lookupRefusals" :key="reason">
                        <dt>Index skipped: {{ refusalLabels[reason] ?? reason }}</dt>
                        <dd>{{ count }}</dd>
                    </template>
                    <dt>Reused sums</dt>
                    <dd>{{ book.calculation.profile.sumHits }}</dd>
                    <dt>Cells copied into arrays</dt>
                    <dd>{{ book.calculation.profile.arrayCells }}</dd>
                    <template v-for="([elapsed, reused, dynamic, spill], i) in book.calculation.profile.passStats" :key="i">
                        <dt>Pass {{ i + 1 }}</dt>
                        <dd>{{ ms(elapsed) }}</dd>
                        <dt>Results reused</dt>
                        <dd>{{ reused }}</dd>
                        <dt>References changed</dt>
                        <dd>{{ dynamic ? 'Yes' : 'No' }}</dd>
                        <dt>Spills changed</dt>
                        <dd>{{ spill ? 'Yes' : 'No' }}</dd>
                    </template>
                </dl>
            </div>
            <div v-if="book.calculation">
                <h4>Function time</h4>
                <dl>
                    <template
                        v-for="([calls, elapsed], name) in book.calculation.profile.functions"
                        :key="name"
                    >
                        <dt>{{ name }} × {{ calls }}</dt>
                        <dd>{{ ms(elapsed) }}</dd>
                        <dt>{{ name }} alone</dt>
                        <dd>{{ ms(book.calculation.profile.exclusiveMs[name]) }}</dd>
                    </template>
                </dl>
            </div>
        </div>
        <p>
            Worksheet times exclude ZIP reads. Each function total includes nested calls.
            The second time excludes those calls. A range counts as one dependency.
        </p>
        <button class="primary" @click="copy">Copy measurements</button>
        <span role="status">{{ copyStatus }}</span>
        <p>
            First display includes the time from file selection to the first grid frame. Preloading
            starts when the site opens. Only the remaining wait counts toward first display.
        </p>
        <p>
            Memory shows WebAssembly capacity after the latest page read. Browser memory is
            separate. A dash means no measurement is available.
        </p>
    </section>
</template>
<style scoped>
.performance {
    max-width: 860px;
    margin: auto;
}
.performance p {
    color: var(--colors-muted);
    font-size: 14px;
    margin: 12px 0;
}
.metrics {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 310px), 1fr));
    gap: 16px;
    margin: 22px 0;
}
.metrics > div {
    border: 1px solid var(--colors-line);
    border-radius: 8px;
    background: var(--surface);
    padding: 16px;
}
h4 {
    margin-bottom: 10px;
    font-weight: 600;
}
dl {
    display: grid;
    grid-template-columns: 1fr auto;
    font-size: 14px;
}
dt,
dd {
    border-top: 1px solid var(--colors-line);
    padding: 9px 0;
}
dd {
    text-align: right;
    font-variant-numeric: tabular-nums;
}
</style>
