import { defineConfig } from '@pandacss/dev'

export default defineConfig({
    preflight: true,
    include: ['./src/**/*.{astro,vue,ts}'],
    outdir: 'styled-system',
    theme: {
        extend: {
            tokens: {
                colors: {
                    ink: { value: '#1c2026' },
                    pine: { value: '#195aba' },
                    muted: { value: '#626974' },
                    paper: { value: '#ffffff' },
                    line: { value: '#dee1e6' },
                },
            },
        },
    },
    globalCss: {
        body: {
            background: 'token(colors.paper)',
            color: 'token(colors.ink)',
            fontFamily: '"DM Sans Variable", sans-serif',
        },
        button: { cursor: 'pointer' },
        'button:disabled': { cursor: 'default', opacity: 0.5 },
        'a:hover': { color: 'token(colors.pine)', textDecoration: 'underline' },
        'button, a': { transition: 'background .15s, color .15s' },
        'a, button, .row': { display: 'inline-flex', alignItems: 'center', gap: '8px' },
        'small, .mono': { fontFamily: '"IBM Plex Mono", monospace', fontSize: '13px' },
        p: { color: 'token(colors.muted)', lineHeight: 1.6 },
    },
})
