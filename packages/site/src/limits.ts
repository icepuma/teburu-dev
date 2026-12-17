export const maxWorkbookMiB = 50
export const maxWorkbookBytes = maxWorkbookMiB * 1024 * 1024
export const openTimeoutMs = 120_000
export const importLimits = {
    maxArchiveBytes: maxWorkbookBytes,
    maxUncompressedBytes: 512 * 1024 * 1024,
    maxCells: 1_000_000,
}
