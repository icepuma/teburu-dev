// Grid pages and worker range requests must use the same bounds.
export const pageRows = 30
export const pageColumns = 12

export function letter(n: number): string {
    return n > 0 ? letter(Math.floor((n - 1) / 26)) + String.fromCharCode(65 + ((n - 1) % 26)) : ''
}

export function viewport(row = 1, column = 1) {
    const right = Math.min(16384, column + pageColumns - 1)
    const bottom = Math.min(1048576, row + pageRows - 1)
    return letter(column) + row + ':' + letter(right) + bottom
}
