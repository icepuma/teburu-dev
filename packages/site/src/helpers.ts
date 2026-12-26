import type { VbaProcedureSummary, VbaProjectSummary } from '../../teburu-wasm'

// Matches crates/teburu-calc/src/coerce.rs `format_number_general`:
// integers with |value| < 1e11 (exponent in 0..=10, plus +-0 -> "0") render identically
// to decimal String(value) without crossing the WASM boundary.
export function formatGeneralFast(value: number): string | undefined {
    if (Number.isInteger(value) && Math.abs(value) < 1e11) {
        return value === 0 ? '0' : String(value)
    }
    return undefined
}

export function parseMessageButton(value: string | number): number {
    const text = String(value).trim()
    if (!/^\d+$/.test(text)) {
        throw new Error('Enter a whole button number (for example 1 for OK or 2 for Cancel).')
    }
    const button = Number(text)
    if (!Number.isSafeInteger(button) || button > 0xffffffff) {
        throw new Error('Button number is out of range.')
    }
    return button
}

export function resolveCompiledMacroIndex(
    procedures: readonly Pick<VbaProcedureSummary, 'module' | 'name' | 'kind'>[],
    modules: readonly Pick<VbaProjectSummary['modules'][number], 'name'>[],
    previous: Pick<VbaProcedureSummary, 'module' | 'name' | 'kind'> | undefined,
    editedModule: string,
): number {
    const exact = previous
        ? procedures.findIndex(
              (p) =>
                  p.module === previous.module &&
                  p.name === previous.name &&
                  p.kind === previous.kind,
          )
        : -1
    if (exact >= 0) return exact
    const sameModule = procedures.findIndex((p) => p.module === editedModule)
    if (sameModule >= 0) return sameModule
    const listed = new Set(procedures.map((p) => p.module))
    const unlisted = modules.filter((m) => !listed.has(m.name))
    const unlistedIndex = unlisted.findIndex((m) => m.name === editedModule)
    return unlistedIndex >= 0 ? procedures.length + unlistedIndex : 0
}
