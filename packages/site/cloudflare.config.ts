import { defineConfig } from 'cf/config'

export default defineConfig({
    worker: {
        name: 'teburu-dev',
        compatibilityDate: '2026-12-15',
        domains: ['teburu.dev'],
        workersDev: false,
    },
})
