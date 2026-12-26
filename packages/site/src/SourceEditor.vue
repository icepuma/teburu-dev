<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { Download, Undo2, CodeXml } from '@lucide/vue'
import { highlightVba } from './vbaHighlight'
import type { Command, Inspection } from './engine'

const props = defineProps<{
    vba: NonNullable<Inspection['vba']>
    active: boolean
    busy: boolean
    pending: boolean
    password: string
}>()
const emit = defineEmits<{ send: [command: Command]; clearError: [] }>()
const modules = reactive(new Map<string, { original: string; compiled: string; draft: string }>())
const macroIndex = defineModel<number>('macroIndex', { required: true })
const filter = ref('')
const unlistedModules = computed(() => {
    const listed = new Set(props.vba.procedures.map((p) => p.module))
    return props.vba.summary.modules.filter((m) => !listed.has(m.name))
})
const totalOptions = computed(() => props.vba.procedures.length + unlistedModules.value.length)
const showFilter = computed(() => totalOptions.value > 40)
const normalizedFilter = computed(() => filter.value.trim().toLowerCase())
const groupedProcedures = computed(() => {
    const query = normalizedFilter.value
    const groups = new Map<string, { index: number; label: string }[]>()
    props.vba.procedures.forEach((p, index) => {
        const label = `${p.module}.${p.name}`
        if (query && index !== macroIndex.value && !label.toLowerCase().includes(query)) return
        let entries = groups.get(p.module)
        if (!entries) {
            entries = []
            groups.set(p.module, entries)
        }
        entries.push({ index, label })
    })
    return [...groups.entries()].map(([module, items]) => ({ module, items }))
})
const filteredUnlisted = computed(() => {
    const query = normalizedFilter.value
    const base = props.vba.procedures.length
    const items: { index: number; name: string; label: string }[] = []
    unlistedModules.value.forEach((m, offset) => {
        const index = base + offset
        const label = `${m.name} (module)`
        if (query && index !== macroIndex.value && !label.toLowerCase().includes(query)) return
        items.push({ index, name: m.name, label })
    })
    return items
})
const useOptgroups = computed(
    () => groupedProcedures.value.length > 1 || filteredUnlisted.value.length > 0,
)
const filterMatchCount = computed(() => {
    const query = normalizedFilter.value
    if (!query) return totalOptions.value
    let count = 0
    for (const p of props.vba.procedures) {
        if (`${p.module}.${p.name}`.toLowerCase().includes(query)) count += 1
    }
    for (const m of unlistedModules.value) {
        if (`${m.name} (module)`.toLowerCase().includes(query)) count += 1
    }
    return count
})
watch(
    () => props.vba,
    () => {
        filter.value = ''
    },
)
const macro = computed(() => props.vba.procedures[macroIndex.value])
const name = computed(
    () =>
        macro.value?.module ??
        unlistedModules.value[macroIndex.value - props.vba.procedures.length]?.name ??
        '',
)
const declaration = computed(() => macro.value?.startLine ?? 1)
const current = computed(() => modules.get(name.value))
const dirty = computed(() => current.value?.draft !== current.value?.compiled)
const changed = computed(() =>
    [...modules.values()].some((m) => m.draft !== m.original || m.compiled !== m.original),
)
const locked = computed(() => props.busy || props.pending)
const editor = ref<HTMLTextAreaElement>()
const line = ref(1)
const scrollTop = ref(0)
const lineHeight = 22
const offsets = computed(() => {
    const source = current.value?.draft ?? ''
    const result = [0]
    for (let i = source.indexOf('\n'); i !== -1; i = source.indexOf('\n', i + 1)) result.push(i + 1)
    return result
})
// Include the partially visible line above the padding and cover the maximum editor height.
const visibleRows = Math.ceil(960 / lineHeight) + 2
const first = computed(() => Math.max(0, Math.floor(scrollTop.value / lineHeight) - 1))
const shiftY = computed(() => first.value * lineHeight - scrollTop.value)
const scrollLeft = ref(0)
const composing = ref(false)
const syntax = computed(() => {
    if (!current.value || composing.value) return null
    const source = current.value.draft
    const start = offsets.value[first.value] ?? 0
    const end = offsets.value[first.value + visibleRows] ?? source.length
    // Keep native text for unusually long lines to bound the number of spans.
    return end - start > 32768 ? null : highlightVba(source.slice(start, end))
})
function syncScroll() {
    scrollTop.value = editor.value?.scrollTop ?? 0
    scrollLeft.value = editor.value?.scrollLeft ?? 0
}
const numbers = computed(() =>
    Array.from(
        { length: Math.min(visibleRows, offsets.value.length - first.value) },
        (_, i) => first.value + i + 1,
    ).join('\n'),
)
watch(name, () => {
    scrollTop.value = 0
    scrollLeft.value = 0
})
function discard() {
    if (current.value) current.value.draft = current.value.compiled
    emit('clearError')
}
function locate() {
    const position = editor.value?.selectionStart ?? 0
    let low = 0
    let high = offsets.value.length
    while (low < high) {
        const mid = Math.floor((low + high) / 2)
        if (offsets.value[mid]! <= position) low = mid + 1
        else high = mid
    }
    line.value = low
}
function goToLine() {
    const input = editor.value
    const start = offsets.value[line.value - 1]
    if (!input || start === undefined) {
        locate()
        return
    }
    const top = Math.max(0, (line.value - 4) * lineHeight)
    input.focus()
    input.setSelectionRange(start, start)
    input.scrollTop = top
    input.scrollLeft = 0
}
watch(
    [() => props.active, name, declaration, () => !!current.value, macroIndex],
    () => {
        if (!props.active || dirty.value) return
        if (!current.value) {
            if (!props.vba.summary.protected || props.password) load()
            return
        }
        const input = editor.value
        if (!input) return
        line.value = declaration.value
        const start = offsets.value[line.value - 1] ?? 0
        input.setSelectionRange(start, start)
        input.scrollTop = Math.max(0, (line.value - 2) * lineHeight)
        input.scrollLeft = 0
    },
    { flush: 'post', immediate: true },
)
function load() {
    if (!name.value || modules.has(name.value) || props.busy) return
    emit('send', { action: 'source', module: name.value, password: props.password })
}
function accept(module: string, text: string) {
    const source = text.replace(/\r\n?/g, '\n')
    const original = modules.get(module)?.original ?? source
    modules.set(module, { original, compiled: source, draft: source })
}
function compile() {
    if (!current.value || !dirty.value || locked.value) return
    emit('send', {
        action: 'compile',
        module: name.value,
        source: current.value.draft,
        password: props.password,
    })
}
function download() {
    if (!current.value) return
    const a = document.createElement('a')
    a.href = URL.createObjectURL(
        new Blob([current.value.draft], { type: 'text/plain;charset=utf-8' }),
    )
    a.download = name.value + '.bas'
    a.click()
    setTimeout(() => URL.revokeObjectURL(a.href), 10000)
}
defineExpose({ accept, dirty, changed, compile })
</script>
<template>
    <div class="source">
        <div class="tools">
            <label class="picker"
                >Macro
                <select v-model="macroIndex" :disabled="locked || dirty" aria-label="Macro">
                    <template v-if="useOptgroups">
                        <optgroup
                            v-for="group in groupedProcedures"
                            :key="group.module"
                            :label="group.module"
                        >
                            <option
                                v-for="item in group.items"
                                :key="item.index"
                                :value="item.index"
                            >
                                {{ item.label }}
                            </option>
                        </optgroup>
                        <optgroup
                            v-if="filteredUnlisted.length"
                            label="Modules without procedures"
                        >
                            <option
                                v-for="item in filteredUnlisted"
                                :key="item.name"
                                :value="item.index"
                            >
                                {{ item.label }}
                            </option>
                        </optgroup>
                    </template>
                    <template v-else>
                        <option
                            v-for="item in groupedProcedures[0]?.items ?? []"
                            :key="item.index"
                            :value="item.index"
                        >
                            {{ item.label }}
                        </option>
                    </template>
                </select>
            </label>
            <input
                v-if="showFilter"
                v-model="filter"
                class="macro-filter"
                type="search"
                aria-label="Filter macros"
                placeholder="Filter macros…"
                :disabled="locked || dirty"
            />
            <span
                v-if="showFilter && normalizedFilter"
                class="filter-status"
                role="status"
                aria-live="polite"
            >
                {{
                    filterMatchCount
                        ? filterMatchCount + (filterMatchCount === 1 ? ' match' : ' matches')
                        : 'No matches'
                }}
            </span>
            <button v-if="!current && !busy" :disabled="busy || !name" @click="load">
                Load source
            </button>
            <template v-else>
                <button v-if="dirty" :disabled="locked" @click="discard">
                    <Undo2 :size="15" />Discard draft
                </button>
                <button @click="download"><Download :size="15" />Download code</button>
            </template>
        </div>
        <template v-if="current">
            <div class="code" :style="{ '--line': lineHeight + 'px' }">
                <div class="gutter" aria-hidden="true">
                    <div :style="{ transform: 'translateY(' + shiftY + 'px)' }">
                        {{ numbers }}
                    </div>
                </div>
                <div class="editor-body">
                    <textarea
                        :style="
                            !dirty && macro
                                ? { '--declaration': (declaration - 1) * lineHeight + 14 + 'px' }
                                : {}
                        "
                        :class="{ marked: !dirty && !!macro, highlighted: !!syntax }"
                        @scroll="syncScroll"
                        @compositionstart="composing = true"
                        @compositionend="composing = false"
                        ref="editor"
                        :key="name"
                        v-model="current.draft"
                        aria-label="VBA source"
                        :readonly="locked"
                        spellcheck="false"
                        autocorrect="off"
                        autocapitalize="off"
                        wrap="off"
                        @input="locate"
                        @select="locate"
                        @click="locate"
                        @keyup="locate"
                        @keydown.ctrl.enter.prevent="compile"
                        @keydown.meta.enter.prevent="compile"
                    />
                    <div
                        v-if="syntax"
                        class="syntax"
                        aria-hidden="true"
                        :style="{ transform: 'translate(' + -scrollLeft + 'px, ' + shiftY + 'px)' }"
                    >
                        <span v-for="(run, index) in syntax" :key="index" :class="run.kind">{{
                            run.text
                        }}</span>
                    </div>
                </div>
            </div>
            <div class="tools">
                <div class="location">
                    <label
                        >Line
                        <input
                            aria-label="Go to line"
                            type="number"
                            min="1"
                            :max="offsets.length"
                            v-model.number="line"
                            @keydown.enter.prevent="goToLine"
                            @blur="locate"
                    /></label>
                    <span role="status"
                        >·
                        {{
                            dirty
                                ? 'Changes pending'
                                : current.compiled === current.original
                                  ? 'Original'
                                  : 'Changes applied'
                        }}</span
                    >
                </div>
                <button
                    v-if="current.compiled !== current.original && !dirty"
                    :disabled="locked"
                    @click="current.draft = current.original"
                >
                    Restore original text
                </button>
                <button v-if="dirty" class="primary" :disabled="locked" @click="compile">
                    <CodeXml :size="16" />Apply changes
                </button>
            </div>
        </template>
        <p v-else-if="vba.summary.protected">Enter the project password and select Load source.</p>
        <p>Download code saves a .bas file. Workbook copies keep the original VBA.</p>
    </div>
</template>
<style scoped>
.source {
    min-width: 0;
}
.tools {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 12px;
    margin-bottom: 12px;
}
.tools > :first-child {
    margin-right: auto;
}
.picker {
    display: flex;
    gap: 10px;
    align-items: center;
    font-weight: 600;
    min-width: 0;
    max-width: 100%;
}
.picker select {
    min-width: 0;
}
.macro-filter {
    width: 18ch;
    max-width: 100%;
}
.marked {
    background: linear-gradient(
            to bottom,
            transparent var(--declaration),
            var(--selected) var(--declaration),
            var(--selected) calc(var(--declaration) + var(--line)),
            transparent calc(var(--declaration) + var(--line))
        )
        local;
}
@media (max-width: 940px) {
    .code textarea {
        height: clamp(180px, 25dvh, 280px);
    }
    .tools {
        font-size: 13px;
        gap: 8px;
    }
    .picker {
        flex: 1 1 175px;
    }
    .picker select {
        width: 100%;
    }
    .source p {
        font-size: 12px;
    }
}
.location input {
    width: 7ch;
    padding: 4px;
    font-variant-numeric: tabular-nums;
}
.location,
.tools span,
p {
    font-size: 13px;
    color: var(--colors-muted);
}
.code {
    background: var(--surface);
    display: flex;
    margin-bottom: 12px;
    overflow: hidden;
    border: 1px solid var(--colors-line);
    border-radius: 6px;
}
.code:focus-within {
    outline: 2px solid var(--focus);
}
.gutter,
.syntax,
textarea {
    font:
        13px/var(--line) 'IBM Plex Mono',
        monospace;
    font-variant-ligatures: none;
}
.gutter {
    width: 7ch;
    flex-shrink: 0;
    background: var(--panel);
    color: var(--colors-muted);
    white-space: pre;
    text-align: right;
    user-select: none;
    padding: 14px 8px 0 0;
    contain: size;
    overflow: hidden;
}
.editor-body {
    flex: 1;
    min-width: 0;
    position: relative;
    overflow: hidden;
}
.syntax,
textarea {
    padding: 14px;
    tab-size: 4;
    white-space: pre;
}
.syntax {
    position: absolute;
    top: 0;
    left: 0;
    pointer-events: none;
    user-select: none;
}
.keyword {
    color: light-dark(#7336a1, #d7adff);
}
.procedure {
    color: light-dark(#1257a0, #8fcaff);
}
.type {
    color: light-dark(#9d2350, #ffa8c7);
}
.literal {
    color: light-dark(#a4400b, #ffc080);
}
.string {
    color: light-dark(#006955, #91e3bf);
}
.comment {
    color: light-dark(#586e60, #a9bca8);
}
@media (forced-colors: none) {
    .highlighted {
        color: transparent;
        caret-color: var(--colors-ink);
    }
    .highlighted::selection {
        color: transparent;
        background: light-dark(#cbe3ff, #264e69);
    }
}
@media (forced-colors: active) {
    .syntax {
        display: none;
    }
}
textarea {
    display: block;
    width: 100%;
    height: clamp(320px, 100dvh - 334px, 960px);
    border: none;
    resize: none;
    outline: none;
}
</style>
