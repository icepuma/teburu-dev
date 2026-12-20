<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { RotateCcw, Search } from '@lucide/vue'
import type { FamilyInfo, FunctionEntry, FunctionState } from './okf-types'

const props = defineProps<{
    functions: FunctionEntry[]
    families: FamilyInfo[]
    counts: Record<string, number>
    rawBase: string
    repo: string
}>()

const query = ref('')
const family = ref('all')
const state = ref('all')
const visibleLimit = ref(30)

const stateLabels: Record<FunctionState, string> = {
    supported: 'supported',
    capability_gated: 'capability-gated',
    excluded_by_adr: 'excluded by ADR',
    conformance_pending: 'conformance pending',
    not_started: 'not started',
    implemented: 'implemented',
    pilot: 'pilot',
}
const stateOrder: FunctionState[] = [
    'supported',
    'capability_gated',
    'excluded_by_adr',
    'conformance_pending',
    'not_started',
    'implemented',
    'pilot',
]

const stateOptions = computed(() =>
    stateOrder
        .filter((key) => (props.counts[key] ?? 0) > 0)
        .map((key) => ({
            state: key,
            label: stateLabels[key],
            count: props.counts[key] ?? 0,
        })),
)

const familyTitles = computed(
    () => new Map(props.families.map((entry) => [entry.id, entry.title])),
)

const hasFilters = computed(
    () => query.value.trim() !== '' || family.value !== 'all' || state.value !== 'all',
)

const filtered = computed(() => {
    const term = query.value.trim().toLowerCase()
    return props.functions.filter((entry) => {
        if (family.value !== 'all' && entry.family !== family.value) return false
        if (state.value !== 'all' && entry.state !== state.value) return false
        if (!term) return true
        const haystack = [
            entry.name,
            entry.description,
            entry.family,
            entry.category,
            entry.prefix ?? '',
            entry.reason ?? '',
            entry.adr ?? '',
            ...entry.aliases,
            ...entry.capabilities,
        ]
            .join(' ')
            .toLowerCase()
        return haystack.includes(term)
    })
})

const visible = computed(() => filtered.value.slice(0, visibleLimit.value))

watch([query, family, state], () => {
    visibleLimit.value = 30
})

function reset() {
    query.value = ''
    family.value = 'all'
    state.value = 'all'
}

function stateLabel(value: string): string {
    return stateLabels[value as FunctionState] ?? value
}

function arity(entry: FunctionEntry): string {
    if (entry.min_args == null && entry.max_args == null) return '—'
    if (entry.min_args != null && entry.max_args != null) {
        return entry.min_args === entry.max_args
            ? String(entry.min_args)
            : `${entry.min_args}–${entry.max_args}`
    }
    if (entry.min_args != null) return `${entry.min_args}+`
    return `0–${entry.max_args}`
}

function familyTitle(id: string): string {
    return familyTitles.value.get(id) ?? id
}

function sourceUrl(entry: FunctionEntry): string {
    return entry.module
        ? `${props.repo}/blob/main/${entry.module}`
        : `${props.repo}/blob/main/docs/functions/inventory.json`
}

function adrUrl(adr: string): string {
    const known: Record<string, string> = {
        'ADR-0004': '0004-formula-calc-abi.md',
        'ADR-0025': '0025-function-exclusions-and-capability-gating.md',
    }
    return `${props.repo}/blob/main/docs/adr/${known[adr] ?? ''}`
}

function familyBar(entry: FamilyInfo) {
    const total = entry.total || 1
    return (
        [
            { state: 'supported', count: entry.counts.supported ?? 0 },
            { state: 'capability_gated', count: entry.counts.capability_gated ?? 0 },
            { state: 'excluded_by_adr', count: entry.counts.excluded_by_adr ?? 0 },
        ] as const
    )
        .filter((segment) => segment.count > 0)
        .map((segment) => ({ state: segment.state, width: (segment.count / total) * 100 }))
}
</script>

<template>
    <div class="catalog">
        <aside class="family-rail" aria-label="Filter by function family">
            <h3>Families</h3>
            <button
                type="button"
                class="family-button"
                :aria-pressed="family === 'all'"
                @click="family = 'all'"
            >
                <span class="family-name">All functions</span>
                <span class="family-count">{{ functions.length }}</span>
            </button>
            <button
                v-for="entry in families"
                :key="entry.id"
                type="button"
                class="family-button"
                :aria-pressed="family === entry.id"
                :title="entry.summary"
                @click="family = entry.id"
            >
                <span class="family-name">{{ entry.title }}</span>
                <span class="family-count">{{ entry.total }}</span>
                <span class="family-bar" aria-hidden="true">
                    <span
                        v-for="segment in familyBar(entry)"
                        :key="segment.state"
                        :class="segment.state"
                        :style="{ width: segment.width + '%' }"
                    ></span>
                </span>
            </button>
        </aside>

        <div class="catalog-main">
            <div class="catalog-toolbar" role="search">
                <label class="search-field">
                    <span class="sr-only">Search functions</span>
                    <Search :size="16" aria-hidden="true" />
                    <input
                        v-model="query"
                        type="search"
                        placeholder="Search name, description, capability…"
                        autocomplete="off"
                        spellcheck="false"
                    />
                </label>
                <label class="select-field">
                    <span class="sr-only">Filter by state</span>
                    <select v-model="state" aria-label="Filter by state">
                        <option value="all">All states ({{ functions.length }})</option>
                        <option
                            v-for="option in stateOptions"
                            :key="option.state"
                            :value="option.state"
                        >
                            {{ option.label }} ({{ option.count }})
                        </option>
                    </select>
                </label>
            </div>

            <div class="catalog-summary">
                <p role="status" aria-live="polite">
                    Showing <strong>{{ visible.length }}</strong> of
                    <strong>{{ filtered.length }}</strong> matching functions
                    <span v-if="hasFilters"> · {{ functions.length }} total</span>
                </p>
                <button v-if="hasFilters" type="button" class="clear-button" @click="reset">
                    <RotateCcw :size="13" aria-hidden="true" /> Clear filters
                </button>
            </div>

            <div v-if="filtered.length" class="catalog-table-wrap">
                <table class="catalog-table">
                    <caption class="sr-only">
                        Worksheet functions mapped by Teburu
                    </caption>
                    <thead>
                        <tr>
                            <th scope="col">Function</th>
                            <th scope="col">State</th>
                            <th scope="col">Details</th>
                            <th scope="col" class="col-source">Source</th>
                        </tr>
                    </thead>
                    <tbody>
                        <tr v-for="entry in visible" :key="entry.name">
                            <td class="fn-name">
                                <a
                                    :href="entry.documentation_url"
                                    :title="`Open Microsoft docs for ${entry.name}`"
                                    target="_blank"
                                    rel="noopener noreferrer"
                                    referrerpolicy="no-referrer"
                                >
                                    <code>{{ entry.name }}</code>
                                </a>
                                <span v-if="entry.prefix" class="meta-tag">{{ entry.prefix }}</span>
                                <span v-if="entry.volatile" class="meta-tag">volatile</span>
                                <span v-if="entry.aliases.length" class="fn-alias">
                                    alias {{ entry.aliases.join(', ') }}
                                </span>
                            </td>
                            <td class="fn-state">
                                <span
                                    class="state-badge"
                                    :data-state="entry.state"
                                    :title="entry.state"
                                >
                                    {{ stateLabel(entry.state) }}
                                </span>
                            </td>
                            <td class="fn-details">
                                <p class="fn-desc">{{ entry.description }}</p>
                                <p v-if="entry.documentation_note" class="fn-doc-note">
                                    {{ entry.documentation_note }}
                                </p>
                                <p class="fn-meta">
                                    <span>{{ familyTitle(entry.family) }}</span>
                                    <span>arity {{ arity(entry) }}</span>
                                    <span v-if="entry.capabilities.length" class="fn-caps">
                                        needs
                                        <code
                                            v-for="capability in entry.capabilities"
                                            :key="capability"
                                            class="cap-chip"
                                        >
                                            {{ capability }}
                                        </code>
                                    </span>
                                    <span v-if="entry.prefix">
                                        formula {{ entry.prefix }}{{ entry.name }}
                                    </span>
                                </p>
                                <p v-if="entry.reason" class="fn-reason">
                                    <span>gap</span>
                                    {{ entry.reason }}
                                    <a
                                        v-if="entry.adr"
                                        :href="adrUrl(entry.adr)"
                                        target="_blank"
                                        rel="noopener noreferrer"
                                        referrerpolicy="no-referrer"
                                        >{{ entry.adr }}</a
                                    >
                                </p>
                            </td>
                            <td class="fn-source col-source">
                                <a
                                    :href="sourceUrl(entry)"
                                    target="_blank"
                                    rel="noopener noreferrer"
                                    referrerpolicy="no-referrer"
                                    >Source</a
                                >
                            </td>
                        </tr>
                    </tbody>
                </table>
            </div>

            <div v-else class="catalog-empty">
                <p>
                    No functions match
                    <strong v-if="query">“{{ query }}”</strong>
                    <template v-if="query && (family !== 'all' || state !== 'all')">
                        with the current filters
                    </template>
                    .
                </p>
                <button type="button" class="clear-button" @click="reset">
                    <RotateCcw :size="13" aria-hidden="true" /> Reset filters
                </button>
            </div>

            <div v-if="filtered.length > visible.length" class="catalog-more">
                <button type="button" @click="visibleLimit += 60">Show 60 more</button>
                <span>{{ filtered.length - visible.length }} remaining</span>
            </div>
        </div>
    </div>
</template>

<style scoped>
.catalog {
    display: grid;
    grid-template-columns: 228px minmax(0, 1fr);
    gap: clamp(20px, 3vw, 38px);
    align-items: start;
}
.family-rail {
    position: sticky;
    top: 64px;
    max-height: calc(100dvh - 84px);
    overflow-y: auto;
    padding-top: 10px;
    border-top: 2px solid var(--docs-ink);
    scrollbar-width: thin;
}
.family-rail h3 {
    margin: 0 0 8px;
    color: var(--docs-muted);
    font: 600 11px var(--docs-mono);
    letter-spacing: 0.04em;
    text-transform: uppercase;
}
.family-button {
    width: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: baseline;
    gap: 4px 10px;
    padding: 9px 0;
    border: 0;
    border-top: 1px solid var(--docs-line);
    background: transparent;
    color: var(--docs-ink);
    text-align: left;
    font-size: 13px;
    line-height: 1.3;
    transition: color 150ms ease-out;
}
.family-button:hover {
    color: var(--docs-accent);
}
.family-button[aria-pressed='true'] {
    color: var(--docs-accent);
    font-weight: 680;
}
.family-name {
    overflow-wrap: anywhere;
}
.family-count {
    color: var(--docs-muted);
    font: 12px var(--docs-mono);
    font-variant-numeric: tabular-nums;
}
.family-button[aria-pressed='true'] .family-count {
    color: var(--docs-accent);
}
.family-bar {
    grid-column: 1 / -1;
    display: flex;
    gap: 1px;
    height: 3px;
    margin-top: 2px;
    overflow: hidden;
    border-radius: 1px;
}
.family-bar span {
    display: block;
    height: 100%;
}
.family-bar .supported {
    background: var(--docs-ok);
}
.family-bar .capability_gated {
    background: var(--docs-warn);
}
.family-bar .excluded_by_adr {
    background: var(--docs-bad);
}
.catalog-main {
    min-width: 0;
}
.catalog-toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    padding: 12px;
    border: 1px solid var(--docs-line);
    border-radius: 10px;
    background: var(--docs-panel);
}
.search-field {
    position: relative;
    flex: 1 1 240px;
    min-width: 0;
    display: flex;
    align-items: center;
}
.search-field > svg {
    position: absolute;
    left: 11px;
    color: var(--docs-muted);
    pointer-events: none;
}
.search-field input {
    width: 100%;
    height: 38px;
    padding: 0 12px 0 34px;
    border: 1px solid var(--docs-control-line);
    border-radius: 6px;
    background: var(--docs-surface);
    color: var(--docs-ink);
    font: 14px var(--font-teburu), var(--font-fallback);
    appearance: none;
}
.search-field input::placeholder {
    color: var(--docs-muted);
}
.select-field {
    flex: 0 1 auto;
    min-width: 0;
}
.select-field select {
    height: 38px;
    max-width: 100%;
    padding: 0 12px;
    border: 1px solid var(--docs-control-line);
    border-radius: 6px;
    background: var(--docs-surface);
    color: var(--docs-ink);
    font: 13px var(--font-teburu), var(--font-fallback);
    cursor: pointer;
}
.catalog-summary {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px 16px;
    padding: 12px 2px;
    color: var(--docs-muted);
    font: 12px var(--docs-mono);
}
.catalog-summary p {
    margin: 0;
}
.catalog-summary strong {
    color: var(--docs-ink);
    font-weight: 600;
}
.clear-button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 0;
    border: 0;
    background: transparent;
    color: var(--docs-pine);
    font: 600 12px var(--docs-mono);
    text-decoration: underline;
    text-underline-offset: 0.2em;
}
.clear-button:hover {
    color: var(--docs-accent);
}
.catalog-table-wrap {
    overflow-x: auto;
    border: 1px solid var(--docs-line);
    border-radius: 10px;
    background: var(--docs-surface);
}
.catalog-table {
    width: 100%;
    min-width: 760px;
    border-collapse: collapse;
    font-size: 13.5px;
    line-height: 1.5;
}
.catalog-table th {
    padding: 10px 12px;
    border-bottom: 1px solid var(--docs-line);
    background: var(--docs-panel);
    color: var(--docs-muted);
    font: 600 11px var(--docs-mono);
    letter-spacing: 0.03em;
    text-align: left;
    text-transform: uppercase;
    white-space: nowrap;
}
.catalog-table td {
    padding: 11px 12px;
    border-top: 1px solid var(--docs-line);
    vertical-align: top;
    overflow-wrap: anywhere;
}
.catalog-table tbody tr:first-child td {
    border-top: 0;
}
.catalog-table tbody tr {
    transition: background-color 140ms ease-out;
}
.catalog-table tbody tr:hover {
    background: color-mix(in srgb, var(--docs-panel) 52%, transparent);
}
.fn-name {
    width: 21%;
    white-space: normal;
}
.fn-name a,
.fn-name a code {
    text-decoration: underline;
    text-underline-offset: 0.2em;
}
.fn-name code {
    display: inline-block;
    padding: 2px 6px;
    border-radius: 4px;
    background: var(--docs-panel);
    color: var(--docs-ink);
    font-size: 12.5px;
    font-weight: 500;
    white-space: nowrap;
    overflow-wrap: normal;
}
.fn-name a:hover code {
    color: var(--docs-accent);
}
.meta-tag,
.fn-alias {
    display: inline-block;
    margin: 3px 0 0 3px;
    color: var(--docs-muted);
    font: 10.5px var(--docs-mono);
}
.meta-tag {
    padding: 1px 5px;
    border: 1px solid var(--docs-line);
    border-radius: 3px;
}
.fn-alias {
    flex-basis: 100%;
    margin-left: 0;
}
.fn-state {
    width: 12%;
}
.state-badge {
    display: inline-block;
    padding: 3px 7px;
    border: 1px solid currentColor;
    border-radius: 4px;
    font: 600 10.5px/1.35 var(--docs-mono);
    letter-spacing: 0.01em;
    white-space: nowrap;
    color: var(--docs-muted);
    background: color-mix(in srgb, currentColor 9%, transparent);
}
.state-badge[data-state='supported'] {
    color: var(--docs-ok);
}
.state-badge[data-state='capability_gated'] {
    color: var(--docs-warn);
}
.state-badge[data-state='excluded_by_adr'] {
    color: var(--docs-bad);
}
.fn-desc {
    margin: 0;
    color: var(--docs-ink);
    line-height: 1.5;
}
.fn-doc-note {
    margin: 5px 0 0;
    color: var(--docs-muted);
    font-size: 12px;
    font-style: italic;
    line-height: 1.5;
}
.fn-meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
    margin: 6px 0 0;
    color: var(--docs-muted);
    font: 11px/1.5 var(--docs-mono);
}
.fn-meta span {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
}
.cap-chip {
    padding: 1px 5px;
    border: 1px solid var(--docs-line);
    border-radius: 3px;
    background: var(--docs-panel);
    color: var(--docs-ink);
    font-size: 10.5px;
}
.fn-reason {
    margin: 7px 0 0;
    padding-top: 7px;
    border-top: 1px dashed var(--docs-line);
    color: var(--docs-muted);
    font-size: 12px;
    line-height: 1.55;
}
.fn-reason > span {
    display: inline-block;
    margin-right: 7px;
    padding: 1px 5px;
    border: 1px solid var(--docs-warn);
    border-radius: 3px;
    color: var(--docs-warn);
    font: 600 10px var(--docs-mono);
    text-transform: uppercase;
}
.fn-reason a {
    color: var(--docs-pine);
    white-space: nowrap;
}
.fn-source {
    width: 9%;
    white-space: nowrap;
    font: 12px var(--docs-mono);
}
.fn-source a {
    color: var(--docs-muted);
}
.fn-source a:hover {
    color: var(--docs-accent);
}
.catalog-empty {
    padding: 28px 20px;
    border: 1px dashed var(--docs-line);
    border-radius: 10px;
    text-align: center;
    color: var(--docs-muted);
}
.catalog-empty p {
    margin: 0 0 10px;
    color: var(--docs-ink);
}
.catalog-more {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 12px;
    margin-top: 16px;
    color: var(--docs-muted);
    font: 12px var(--docs-mono);
}
.catalog-more button {
    padding: 8px 14px;
    border: 1px solid var(--docs-control-line);
    border-radius: 6px;
    background: var(--docs-surface);
    color: var(--docs-ink);
    font: 600 13px var(--font-teburu), var(--font-fallback);
    transition: border-color 150ms ease-out, color 150ms ease-out;
}
.catalog-more button:hover {
    border-color: var(--docs-accent);
    color: var(--docs-accent);
}
@media (max-width: 900px) {
    .catalog {
        grid-template-columns: minmax(0, 1fr);
    }
    .family-rail {
        position: static;
        display: flex;
        gap: 8px;
        max-height: none;
        overflow-x: auto;
        overflow-y: hidden;
        padding: 0 0 10px;
        border-top: 0;
        border-bottom: 1px solid var(--docs-line);
        scrollbar-width: thin;
    }
    .family-rail h3 {
        display: none;
    }
    .family-button {
        flex: 0 0 auto;
        width: auto;
        display: inline-flex;
        align-items: center;
        gap: 7px;
        padding: 6px 10px;
        border: 1px solid var(--docs-line);
        border-radius: 999px;
        white-space: nowrap;
    }
    .family-button[aria-pressed='true'] {
        border-color: var(--docs-accent);
        background: var(--docs-selected);
    }
    .family-bar {
        display: none;
    }
}
@media (max-width: 640px) {
    .catalog-table-wrap {
        overflow-x: visible;
        border: 0;
        border-radius: 0;
        background: transparent;
    }
    .catalog-table {
        min-width: 0;
    }
    .catalog-table thead {
        display: none;
    }
    .catalog-table,
    .catalog-table tbody,
    .catalog-table tr,
    .catalog-table td {
        display: block;
        width: auto;
    }
    .catalog-table tr {
        padding: 14px 0;
        border-top: 1px solid var(--docs-line);
    }
    .catalog-table tbody tr:first-child {
        border-top: 0;
    }
    .catalog-table td {
        padding: 0;
        border: 0;
    }
    .fn-name {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 4px;
    }
    .fn-name .meta-tag,
    .fn-name .fn-alias {
        margin: 0;
    }
    .fn-state {
        margin-top: 8px;
    }
    .fn-details {
        margin-top: 9px;
    }
    .catalog-table .col-source {
        display: none;
    }
    .select-field {
        flex: 1 1 100%;
    }
    .select-field select {
        width: 100%;
    }
}
</style>
