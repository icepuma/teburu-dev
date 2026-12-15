import { defineConfig } from 'astro/config'
import vue from '@astrojs/vue'
import { fileURLToPath } from 'node:url'

export default defineConfig({
    site: 'https://teburu.dev',
    integrations: [vue()],
    vite: {
        server: { fs: { allow: [fileURLToPath(new URL('../../', import.meta.url))] } },
        build: { assetsInlineLimit: 0 },
    },
})
