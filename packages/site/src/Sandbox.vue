<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { Command, Inspection } from './engine'
import type { VbaExecutionReport } from '../../teburu-wasm'

const props = defineProps<{
    vba: NonNullable<Inspection['vba']>
    report?: VbaExecutionReport
    busy: boolean
}>()
const emit = defineEmits<{ send: [command: Command] }>()
const procedure = ref(0)
const selected = computed(() => props.vba.procedures[procedure.value])
const args = ref('[]')
const host = ref('{}')
const password = ref('')
const error = ref('')
const reply = ref('')
const lastRun = ref('')
const pending = computed(() => props.report?.pending)
watch(pending, (request) => {
    reply.value = request?.kind === 'message' ? '1' : request?.kind === 'capability' ? '{}' : ''
})
watch(procedure, () => {
    args.value = '[]'
})

function run() {
    error.value = ''
    try {
        const values = JSON.parse(args.value)
        const options = JSON.parse(host.value)
        if (!Array.isArray(values) || !options || typeof options !== 'object' || Array.isArray(options))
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
        error.value = 'Enter a JSON array for arguments and a JSON object for host settings.'
    }
}
</script>
<template>
    <h2>VBA sandbox</h2>
    <p>
        {{ vba.summary.name }} · {{ vba.summary.modules.length }} modules ·
        {{ vba.procedures.length }} procedures · {{ vba.forms.length }} forms
    </p>
    <details>
        <summary>Modules, procedures, forms and warnings</summary>
        <pre>{{ JSON.stringify(vba, null, 2) }}</pre>
    </details>
    <p v-if="vba.summary.programError">{{ vba.summary.programError }}</p>
    <form v-if="selected" @submit.prevent="run">
        <p>
            Each run uses a new session. Files, network responses and clipboard data are simulated. The
            original workbook stays unchanged.
        </p>
        <fieldset :disabled="busy || !!pending">
            <label
                >Procedure
                <select v-model="procedure">
                    <option v-for="(p, i) in vba.procedures" :value="i" :key="i">
                        {{ p.module }}.{{ p.name }}
                    </option>
                </select>
            </label>
            <code
                >{{ selected.kind }} {{ selected.name }}({{
                    selected.parameters
                        .map((p) => p.name + (p.typeName ? ' As ' + p.typeName : ''))
                        .join(', ')
                }})</code
            >
            <label
                >Arguments as a JSON array, for example [2, 3]<input v-model="args" spellcheck="false"
            /></label>
            <label v-if="vba.summary.protected"
                >Project password<input v-model="password" type="password" autocomplete="off"
            /></label>
            <details>
                <summary>Simulated host settings</summary>
                <p>
                    Set virtual files, clock, environment or mock HTTP routes with
                    <a
                        href="https://github.com/icepuma/teburu-dev/blob/main/packages/teburu-wasm/index.d.ts"
                        >VbaHostOptions</a
                    >. For example, {"environment":{"MODE":"test"}}.
                </p>
                <textarea v-model="host" aria-label="Host settings" rows="4" />
            </details>
            <button class="primary" :disabled="!vba.summary.executable && !vba.summary.protected">
                Run macro
            </button>
        </fieldset>
        <p role="alert" v-if="error">{{ error }}</p>
    </form>
    <section v-if="report" aria-live="polite">
        <h3>{{ lastRun }} · {{ report.state }} · {{ report.steps }} steps</h3>
        <p v-if="report.result">
            Result ({{ report.result.type }}) {{ JSON.stringify(report.result.value) }}
        </p>
        <p v-if="report.error">{{ report.error.message }}</p>
        <form v-if="pending" @submit.prevent="emit('send', { action: 'resume', value: reply })">
            <pre>{{ JSON.stringify(pending.request, null, 2) }}</pre>
            <label
                >{{
                    pending.kind === 'capability'
                        ? 'Simulated response (JSON)'
                        : pending.kind === 'message'
                          ? 'Button number (1 for OK, 2 for Cancel)'
                          : 'Your reply'
                }}
                <input v-model="reply" :type="pending.kind === 'message' ? 'number' : 'text'" />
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
        <details>
            <summary>Execution report and effects</summary>
            <pre>{{ JSON.stringify(report, null, 2) }}</pre>
        </details>
    </section>
    <p v-if="busy" role="status">Running… Close the workbook to stop.</p>
</template>
