// A WebAssembly trap skips Rust cleanup. The workbook stays borrowed, so later calls fail too.
export function isFatal(error: unknown) {
    if (error instanceof WebAssembly.RuntimeError) return true
    if (!(error instanceof Error)) return false
    return (
        // Chromium and Safari throw RangeError. Firefox throws InternalError.
        /call stack size exceeded|too much recursion/i.test(error.message) ||
        error.message.startsWith('recursive use of an object detected')
    )
}
