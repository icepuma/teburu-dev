<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Play, ArrowDownToLine } from '@lucide/vue'
import type { Command, Inspection } from './engine'
import type { VbaExecutionReport, VbaProcedureSummary } from '../../teburu-wasm'

const props = defineProps<{
    vba: NonNullable<Inspection['vba']>
    cell?: Inspection['cells'][number]
    report?: VbaExecutionReport
    busy: boolean
    draft: boolean
    selected?: VbaProcedureSummary
    sample: boolean
    modified: boolean
}>()
const emit = defineEmits<{ send: [command: Command] }>()
const showCells = defineModel<boolean>('showCells', { required: true })
const selected = computed(() => props.selected)
const sampleAdd = computed(
    () => props.sample && selected.value?.name === 'Add' && selected.value.parameters.length === 2,
)
const args = ref('[]')
const advanced = ref(false)
const fields = ref<string[]>([])
const request = computed(
    () => props.report?.pending?.request as Record<string, unknown> | undefined,
)
const host = ref('{}')
const password = defineModel<string>('password', { required: true })
const error = ref('')
const reply = ref('')
const lastRun = ref('')
const runDetailsOpen = ref(false)
const projectDetailsOpen = ref(false)
const projectJsonOpen = ref(false)
const openForms = ref<Record<string, boolean>>({})
const pending = computed(() => props.report?.pending)
const projectJson = computed(() => {
    if (!projectJsonOpen.value) return ''
    const total = props.vba.procedures.length
    const vba =
        total > 100
            ? {
                  ...props.vba,
                  procedures: props.vba.procedures.slice(0, 100),
                  proceduresTruncated: { shown: 100, total },
              }
            : props.vba
    return JSON.stringify(vba, null, 2)
})
watch(
    () => props.report,
    (value) => {
        if (!value) runDetailsOpen.value = false
    },
)
watch(
    () => props.vba,
    () => {
        projectDetailsOpen.value = false
        projectJsonOpen.value = false
        openForms.value = {}
    },
)
watch(pending, (request) => {
    reply.value = request?.kind === 'message' ? '1' : request?.kind === 'capability' ? '{}' : ''
})
watch(
    () =>
        JSON.stringify([
            props.selected?.module,
            props.selected?.name,
            props.selected?.kind,
            props.selected?.parameters,
        ]),
    () => {
        args.value = '[]'
        fields.value = sampleAdd.value ? ['2', '3'] : []
        error.value = ''
        advanced.value = !!selected.value?.parameters.some((p) => p.paramArray || p.isArray)
    },
    { immediate: true },
)

function argumentsFromFields() {
    const values = []
    for (const [i, parameter] of (selected.value?.parameters ?? []).entries()) {
        const raw = fields.value[i] ?? ''
        if (!raw && parameter.optional && !fields.value.slice(i + 1).some(Boolean)) break
        if (!raw && parameter.typeName?.toLowerCase() !== 'string') {
            error.value = 'Enter a value for ' + parameter.name + '.'
            return
        }
        if (parameter.typeName?.toLowerCase() === 'string') values.push(raw)
        else if (/^(true|false)$/i.test(raw)) values.push(raw.toLowerCase() === 'true')
        else if (raw.trim() && Number.isFinite(Number(raw))) values.push(Number(raw))
        else values.push(raw)
    }
    return values
}

function run() {
    if (!selected.value || props.busy || pending.value) return
    error.value = ''
    try {
        const values = advanced.value ? JSON.parse(args.value) : argumentsFromFields()
        if (error.value) return
        const options = JSON.parse(host.value)
        if (
            !Array.isArray(values) ||
            !options ||
            typeof options !== 'object' ||
            Array.isArray(options)
        )
            throw Error()
        lastRun.value = selected.value!.module + '.' + selected.value!.name
        emit('send', {
            action: 'run',
            name: lastRun.value,
            args: values,
            host: options,
            password: password.value,
        })
    } catch {
        error.value =
            'Check the JSON in Advanced options. Use an array for arguments and an object for host settings.'
    }
}
</script>
<template>
    <h2>{{ pending ? 'Reply to the macro' : selected?.name || 'VBA' }}</h2>
    <p v-if="!pending">Runs in this browser without changing the sheet.</p>
    <p v-for="(warning, index) in vba.warnings" :key="index">{{ warning.message }}</p>
    <p v-if="vba.summary.programError">{{ vba.summary.programError }}</p>
    <label v-if="vba.summary.protected"
        >Project password<input v-model="password" type="password" autocomplete="off"
    /></label>
    <p v-if="!selected">No procedures available.</p>
    <form v-else v-show="!pending" @submit.prevent="run">
        <fieldset :disabled="busy || !!pending">
            <p v-if="sampleAdd && !advanced && !modified && !draft">
                Run this macro to add two numbers.
            </p>
            <label v-if="selected.parameters.length && !advanced" class="mode">
                <input type="checkbox" v-model="showCells" />Use sheet values
            </label>
            <div
                v-for="(param, index) in advanced ? [] : selected.parameters"
                :key="index"
                class="parameter"
            >
                <span>{{ param.name }} {{ param.optional ? '(optional)' : '' }}</span>
                <input
                    v-model="fields[index]"
                    :aria-label="param.name"
                    :placeholder="
                        param.typeName === 'Long' ? 'Whole number' : param.typeName || 'Value'
                    "
                />
                <button
                    type="button"
                    v-if="showCells"
                    :disabled="!cell"
                    :aria-label="'Use selected cell for ' + param.name"
                    @click="fields[index] = cell?.value ?? ''"
                >
                    <ArrowDownToLine :size="14" />Use {{ cell?.address || 'cell' }}
                </button>
            </div>
            <label v-if="advanced"
                >Arguments as a JSON array<input v-model="args" spellcheck="false"
            /></label>
            <button class="primary" :disabled="!vba.summary.executable && !vba.summary.protected">
                <Play :size="15" />{{ draft ? 'Apply and run' : 'Run macro' }}
            </button>
            <details class="advanced">
                <summary>Advanced options</summary>
                <label class="mode"
                    ><input type="checkbox" v-model="advanced" />JSON arguments</label
                >
                <code
                    >{{ selected.kind }} {{ selected.name }}({{
                        selected.parameters
                            .map((p) => p.name + (p.typeName ? ' As ' + p.typeName : ''))
                            .join(', ')
                    }})</code
                >
                <details>
                    <summary>Simulated host settings</summary>
                    <p>
                        Set virtual files, clock, environment or mock HTTP routes with
                        <a
                            href="https://github.com/icepuma/teburu-dev/blob/main/packages/teburu-wasm/index.d.ts"
                            target="_blank"
                            rel="noopener noreferrer"
                            referrerpolicy="no-referrer"
                            >VbaHostOptions</a
                        >. For example, {"environment":{"MODE":"test"}}.
                    </p>
                    <textarea v-model="host" aria-label="Host settings" rows="4" />
                </details>
            </details>
        </fieldset>
        <p role="alert" v-if="error">{{ error }}</p>
    </form>
    <section class="report" v-if="report && !draft" aria-live="polite">
        <div v-if="!pending" class="outcome">
            <p>Last run · {{ lastRun }}</p>
            <strong v-if="report.error">{{ report.error.message }}</strong>
            <strong v-else-if="report.result"
                >Result
                {{
                    typeof report.result.value === 'string'
                        ? report.result.value
                        : JSON.stringify(report.result.value)
                }}</strong
            >
            <strong v-else>{{ report.state === 'completed' ? 'Finished' : report.state }}</strong>
        </div>
        <form v-if="pending" @submit.prevent="emit('send', { action: 'resume', value: reply })">
            <strong v-if="request?.prompt">{{ request.prompt }}</strong>
            <pre v-else>{{ JSON.stringify(pending.request, null, 2) }}</pre>
            <label
                >{{
                    pending.kind === 'capability'
                        ? 'Simulated response (JSON)'
                        : pending.kind === 'message'
                          ? 'Button number (1 for OK, 2 for Cancel)'
                          : 'Your reply'
                }}
                <input
                    v-model="reply"
                    :type="pending.kind === 'message' ? 'number' : 'text'"
                    :min="pending.kind === 'message' ? 1 : undefined"
                    :step="pending.kind === 'message' ? 1 : undefined"
                />
            </label>
            <div class="spread">
                <button class="primary" :disabled="busy">Resume</button>
                <button type="button" :disabled="busy" @click="emit('send', { action: 'decline' })">
                    Decline
                </button>
                <button type="button" :disabled="busy" @click="emit('send', { action: 'cancel' })">
                    Cancel run
                </button>
            </div>
        </form>
        <p
            v-if="
                report.fileEffects.length || report.networkEffects.length || report.messages.length
            "
        >
            {{ report.fileEffects.length }} file actions ·
            {{ report.networkEffects.length }} network actions ·
            {{ report.messages.length }} messages
        </p>
        <details @toggle="runDetailsOpen = ($event.target as HTMLDetailsElement).open">
            <summary>Run details</summary>
            <pre v-if="runDetailsOpen">{{ JSON.stringify(report, null, 2) }}</pre>
        </details>
    </section>
    <details @toggle="projectDetailsOpen = ($event.target as HTMLDetailsElement).open">
        <summary>
            Project details · {{ vba.summary.modules.length }}
            {{ vba.summary.modules.length === 1 ? 'module' : 'modules' }} ·
            {{ vba.procedures.length }}
            {{ vba.procedures.length === 1 ? 'procedure' : 'procedures' }}
            <template v-if="vba.forms.length">
                · {{ vba.forms.length }} {{ vba.forms.length === 1 ? 'form' : 'forms' }}
            </template>
        </summary>
        <template v-if="projectDetailsOpen">
            <p v-if="vba.formsError">{{ vba.formsError }}</p>
            <p v-for="m in vba.summary.modules" :key="m.name">
                {{ m.name }} · {{ m.kind }} · {{ m.procedureCount }} procedures
            </p>
            <details
                v-for="form in vba.forms"
                :key="form.name"
                @toggle="openForms[form.name] = ($event.target as HTMLDetailsElement).open"
            >
                <summary>{{ form.name }} · {{ form.controls.length }} controls</summary>
                <pre v-if="openForms[form.name]">{{ JSON.stringify(form, null, 2) }}</pre>
            </details>
            <details @toggle="projectJsonOpen = ($event.target as HTMLDetailsElement).open">
                <summary>Project data (JSON)</summary>
                <pre v-if="projectJsonOpen">{{ projectJson }}</pre>
            </details>
        </template>
    </details>
    <p v-if="busy" role="status">Working…</p>
</template>

<style scoped>
form,
fieldset,
details,
h3 {
    margin: 12px 0;
}
fieldset {
    gap: 14px;
}
fieldset details {
    margin: 0;
}
label {
    gap: 5px;
    margin: 0;
    font-weight: 500;
}
p,
summary {
    font-size: 13px;
}
summary {
    color: var(--colors-muted);
}
code {
    white-space: pre-wrap;
}
.parameter {
    display: grid;
    grid-template-columns: minmax(40px, 22%) minmax(0, 1fr) auto;
    gap: 6px;
    align-items: center;
}

.parameter button {
    padding: 8px;
    background: var(--raised);
    border-radius: 5px;
}
.mode {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
}
.mode input {
    appearance: auto;
    accent-color: var(--focus);
}
.primary {
    justify-content: center;
    width: 100%;
    padding: 11px 15px;
}
.report {
    border-top: 1px solid var(--colors-line);
}
.outcome {
    padding-top: 12px;
}
.outcome strong {
    display: block;
    font-size: 20px;
    margin: 4px 0;
}
.advanced > *:not(summary) {
    margin-top: 12px;
    display: block;
}
.advanced > .mode {
    display: flex;
}
h2 {
    font-size: 21px;
    font-weight: 700;
    margin-bottom: 4px;
}
</style>
