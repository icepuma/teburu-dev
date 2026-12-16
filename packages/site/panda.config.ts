import { defineConfig } from '@pandacss/dev'

export default defineConfig({
    preflight: true,
    include: ['./src/**/*.{astro,vue,ts}'],
    outdir: 'styled-system',
    theme: {
        extend: {
            tokens: {
                colors: {
                    ink: { value: 'light-dark(#202c33, #f3eddf)' },
                    pine: { value: 'light-dark(#216160, #8fd7cd)' },
                    muted: { value: 'light-dark(#58605e, #b0bec5)' },
                    paper: { value: 'light-dark(#f4efdf, #101e2b)' },
                    line: { value: 'light-dark(#d5d0bf, #354959)' },
                },
            },
        },
    },
    globalCss: {
        body: {
            background: 'token(colors.paper)',
            color: 'token(colors.ink)',
            fontFamily: 'var(--font-teburu)',
        },
        button: { cursor: 'pointer' },
        'button:disabled': { cursor: 'default', opacity: 0.5 },
        'a:hover': { color: 'token(colors.pine)' },
        'button, a': { transition: 'background .15s, color .15s' },
        'a, button, .row': { display: 'inline-flex', alignItems: 'center', gap: '8px' },
        'small, .mono': { fontFamily: '"IBM Plex Mono", monospace', fontSize: '13px' },
        p: { color: 'token(colors.muted)', lineHeight: 1.6 },
    },
})
