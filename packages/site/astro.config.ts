import { defineConfig, fontProviders } from 'astro/config'
import vue from '@astrojs/vue'
import { fileURLToPath } from 'node:url'

export default defineConfig({
    site: 'https://teburu.dev',
    integrations: [vue()],
    fonts: [
        {
            provider: fontProviders.local(),
            name: 'Bricolage Grotesque',
            cssVariable: '--font-teburu',
            options: {
                variants: [
                    {
                        src: ['@fontsource-variable/bricolage-grotesque/files/bricolage-grotesque-latin-standard-normal.woff2'],
                        weight: '200 800',
                    },
                ],
            },
        },
    ],
    vite: {
        server: { fs: { allow: [fileURLToPath(new URL('../../', import.meta.url))] } },
        build: { assetsInlineLimit: 0 },
    },
})
