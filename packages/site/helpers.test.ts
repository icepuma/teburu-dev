import { expect, test } from 'bun:test'
import fs from 'node:fs'
import path from 'node:path'
import { initSync, Workbook } from '../teburu-wasm/index.js'
import {
    formatGeneralFast,
    parseMessageButton,
    resolveCompiledMacroIndex,
} from './src/helpers'

test('formatGeneralFast matches teburu-calc General formatting for safe integers and defers edge cases', () => {
    const wasmBytes = fs.readFileSync(
        path.resolve(import.meta.dir, '../teburu-wasm/pkg/teburu_wasm_bg.wasm'),
    )
    initSync({ module: wasmBytes })
    const sampleBytes = fs.readFileSync(
        path.resolve(import.meta.dir, 'src/Stationery.xlsm'),
    )
    const book = new Workbook(sampleBytes)
    try {
        // Verify cellStyles() serializes non-empty custom number format tables cleanly.
        const styles = book.cellStyles()
        expect(styles.formats.length).toBeGreaterThan(0)
        expect(Object.keys(styles.numbers).length).toBeGreaterThan(0)
        for (const value of [0, -0, 1, -1, 42, -42, 99_999_999_999, -99_999_999_999]) {
            const fast = formatGeneralFast(value)
            expect(fast).toBe(book.formatNumber(value, 'General'))
        }
    } finally {
        book.free()
    }
    // Exponent >= 11 switches to scientific notation in format_number_general.
    expect(formatGeneralFast(1e11)).toBeUndefined()
    expect(formatGeneralFast(-1e11)).toBeUndefined()
    // Non-integers and non-finite values defer to formatNumber.
    expect(formatGeneralFast(1.5)).toBeUndefined()
    expect(formatGeneralFast(0.00001)).toBeUndefined()
    expect(formatGeneralFast(Number.NaN)).toBeUndefined()
    expect(formatGeneralFast(Number.POSITIVE_INFINITY)).toBeUndefined()
    expect(formatGeneralFast(Number.NEGATIVE_INFINITY)).toBeUndefined()
})

test('parseMessageButton accepts exact u32 integers and rejects invalid inputs', () => {
    expect(parseMessageButton('1')).toBe(1)
    expect(parseMessageButton(6)).toBe(6)
    expect(parseMessageButton(' 0 ')).toBe(0)
    expect(parseMessageButton('4294967295')).toBe(4294967295)
    for (const invalid of ['', '   ', '-1', '1.5', 'NaN', 'abc', '4294967296', '1e3', -1, 1.5]) {
        expect(() => parseMessageButton(invalid)).toThrow()
    }
})

test('resolveCompiledMacroIndex keeps unlisted modules selected after edits', () => {
    const procedures = [
        { module: 'ModA', name: 'Add', kind: 'Function' },
        { module: 'ModA', name: 'Sub1', kind: 'Sub' },
    ]
    const modules = [{ name: 'ModA' }, { name: 'ConstOnly' }, { name: 'Helpers' }]
    // Exact procedure match stays selected.
    expect(resolveCompiledMacroIndex(procedures, modules, procedures[1], 'ModA')).toBe(1)
    // Editing an unlisted module without procedures stays on that unlisted module's index.
    expect(resolveCompiledMacroIndex(procedures, modules, undefined, 'Helpers')).toBe(3)
    expect(resolveCompiledMacroIndex(procedures, modules, undefined, 'ConstOnly')).toBe(2)
    // Adding a procedure to a previously unlisted module jumps to its first procedure.
    const expanded = [...procedures, { module: 'Helpers', name: 'Ping', kind: 'Sub' }]
    expect(resolveCompiledMacroIndex(expanded, modules, undefined, 'Helpers')).toBe(2)
})
