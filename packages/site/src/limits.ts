export const maxWorkbookMiB = 50
export const maxWorkbookBytes = maxWorkbookMiB * 1024 * 1024
export const openTimeoutMs = 120_000
const maxExpandedBytes = 512 * 1024 * 1024

export const importLimits = {
    maxArchiveBytes: maxWorkbookBytes,
    // A single worksheet can account for almost the entire expanded workbook.
    maxEntryBytes: maxExpandedBytes,
    maxUncompressedBytes: maxExpandedBytes,
    maxCells: 5_000_000,
    maxEvalSteps: 50_000_000,
}
