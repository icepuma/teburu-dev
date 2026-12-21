import { expect, test } from 'bun:test'
import type { CellStyles } from '../teburu-wasm'
import { gridStyles } from './src/styles'

test('resolve theme colors, tints, and built-in formats without accepting CSS from a workbook', () => {
    const table: CellStyles = {
        theme: [0xffffff, 0x000000, 0x003366],
        numbers: { 164: '# ?/??????' },
        fonts: [{
            name: 'url(https://example.invalid/font)',
            size: 10,
            bold: false,
            italic: true,
            strike: true,
            underline: true,
            color: { rgb: null, theme: null, indexed: 9, tint: null },
        }],
        fills: [{ rgb: null, theme: 2, indexed: null, tint: -0.5 }],
        borders: [[{ style: 'url(bad)', color: null }]],
        formats: [10, 14, 164, 0].map((number) => ({
            number, font: 0, border: 0, fill: 0, wrap: true,
            horizontal: 'var(--bad)', vertical: 'bottom',
        })),
    }
    const styles = gridStyles(table)
    expect(styles.map((s) => s.code)).toEqual(['0.00%', 'm/d/yy', undefined, 'General'])
    expect(styles[0]?.css).toEqual({
        backgroundColor: '#001a33',
        color: '#ffffff',
        fontSize: '10pt',
        fontStyle: 'italic',
        textDecorationLine: 'underline line-through',
        whiteSpace: 'pre-wrap',
        overflowWrap: 'anywhere',
        alignContent: 'end',
    })
})
