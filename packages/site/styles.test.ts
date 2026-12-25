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

test('mask high RGB bits and clamp out-of-range tints and channels', () => {
    const table: CellStyles = {
        theme: [],
        numbers: {},
        fonts: [{
            name: null,
            size: null,
            bold: false,
            italic: false,
            strike: false,
            underline: false,
            color: { rgb: 0xff123456, theme: null, indexed: null, tint: null },
        }],
        fills: [
            { rgb: 0xff123456, theme: null, indexed: null, tint: 2.5 },
            { rgb: 0x80ff0080, theme: null, indexed: null, tint: -2.5 },
            { rgb: 0xaa336699, theme: null, indexed: null, tint: Number.NaN },
            { rgb: 0xff336699, theme: null, indexed: null, tint: 0 },
        ],
        borders: [[]],
        formats: [0, 1, 2, 3].map((fill) => ({
            number: 0, font: 0, border: 0, fill, wrap: false,
            horizontal: null, vertical: null,
        })),
    }
    const styles = gridStyles(table)
    expect(styles[0]?.css.color).toBe('#123456')
    expect(styles[0]?.css.backgroundColor).toBe('#ffffff')
    expect(styles[1]?.css.backgroundColor).toBe('#000000')
    expect(styles[2]?.css.backgroundColor).toBe('#336699')
    expect(styles[3]?.css.backgroundColor).toBe('#336699')
})
