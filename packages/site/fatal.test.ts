import { expect, test } from 'bun:test'
import { isFatal } from './src/fatal'

test('stop the worker after a trap but keep it after a reported error', () => {
    // (module (func (export "f") unreachable))
    const trap = Uint8Array.of(
        0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 3, 2, 1, 0, 7, 5, 1, 1, 102, 0, 0, 10, 5, 1,
        3, 0, 0, 11,
    )
    const { f } = new WebAssembly.Instance(new WebAssembly.Module(trap)).exports
    const recurse = (): number => recurse() + 1
    const reused = () => {
        throw new Error(
            'recursive use of an object detected which would lead to unsafe aliasing in rust',
        )
    }
    for (const run of [f as () => void, recurse, reused]) {
        let error: unknown
        try {
            run()
        } catch (caught) {
            error = caught
        }
        expect(error).toBeDefined()
        expect(isFatal(error)).toBe(true)
    }
    const reported = Object.assign(new Error('evaluation recursion depth exceeds limit 256'), {
        code: 'teburu.limit_exceeded',
    })
    for (const error of [reported, new RangeError('Invalid array length'), 'text', undefined])
        expect(isFatal(error)).toBe(false)
})
