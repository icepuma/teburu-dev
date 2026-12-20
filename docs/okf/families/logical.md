---
type: Function Family
title: "Logical"
description: "19 catalog entries in the Logical family: 19 supported, 0 capability-gated, 0 excluded by ADR."
tags: ["functions", "logical"]
status: stable
generated: { by: "process:teburu-xtask", at: "2026-12-20T00:00:00Z" }
verified: { by: "process:teburu-xtask-functions-check", at: "2026-12-20T00:00:00Z" }
sources:
  - id: "inventory"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/functions/inventory.json"
    title: "Teburu worksheet-function inventory"
  - id: "excel-reference"
    resource: "https://support.microsoft.com/en-us/office/excel-functions-alphabetical-b3944572-255d-4efb-bb96-c6d90033e188"
    title: "Excel functions (alphabetical)"
x-teburu-family: "logical"
x-teburu-counts: { total: 19, supported: 19, capability_gated: 0, excluded_by_adr: 0 }
---

# Functions

19 catalog entries in the Logical family. 19 are `supported`, 0 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`AND`](https://support.microsoft.com/en-us/excel/functions/and-function) | `supported` | 1+ | — | — | Returns TRUE if all of its arguments are TRUE | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`BYCOL`](https://support.microsoft.com/en-us/excel/functions/bycol-function) | `supported` | 2 | _xlfn. | — | Applies a LAMBDA to each column and returns an array of the results | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lambda.rs) |
| [`BYROW`](https://support.microsoft.com/en-us/excel/functions/byrow-function) | `supported` | 2 | _xlfn. | — | Applies a LAMBDA to each row and returns an array of the results | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lambda.rs) |
| [`FALSE`](https://support.microsoft.com/en-us/excel/functions/false-function) | `supported` | 0 | — | — | Returns the logical value FALSE | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`IF`](https://support.microsoft.com/en-us/excel/functions/if-function) | `supported` | 2–3 | — | — | Specifies a logical test to perform | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`IFERROR`](https://support.microsoft.com/en-us/excel/functions/iferror-function) | `supported` | 2 | — | — | Returns a value you specify if a formula evaluates to an error; otherwise, returns the result of the formula | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`IFNA`](https://support.microsoft.com/en-us/excel/functions/ifna-function) | `supported` | 2 | _xlfn. | — | Returns the value you specify if the expression resolves to #N/A, otherwise returns the result of the expression | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`IFS`](https://support.microsoft.com/en-us/excel/functions/ifs-function) | `supported` | 2+ | _xlfn. | — | Checks whether one or more conditions are met and returns a value that corresponds to the first TRUE condition. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`LAMBDA`](https://support.microsoft.com/en-us/excel/functions/lambda-function) | `supported` | 1+ | _xlfn. | — | Create custom, reusable and call them by a friendly name | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-calc/src/eval.rs) |
| [`LET`](https://support.microsoft.com/en-us/excel/functions/let-function) | `supported` | 1+ | _xlfn. | — | Assigns names to calculation results | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-calc/src/eval.rs) |
| [`MAKEARRAY`](https://support.microsoft.com/en-us/excel/functions/makearray-function) | `supported` | 3 | _xlfn. | — | Returns a calculated array of a specified row and column size, by applying a LAMBDA | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lambda.rs) |
| [`MAP`](https://support.microsoft.com/en-us/excel/functions/map-function) | `supported` | 2+ | _xlfn. | — | Returns an array formed by mapping each value in the array(s) to a new value by applying a LAMBDA to create a new value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lambda.rs) |
| [`NOT`](https://support.microsoft.com/en-us/excel/functions/not-function) | `supported` | 1 | — | — | Reverses the logic of its argument | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`OR`](https://support.microsoft.com/en-us/excel/functions/or-function) | `supported` | 1+ | — | — | Returns TRUE if any argument is TRUE | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`REDUCE`](https://support.microsoft.com/en-us/excel/functions/reduce-function) | `supported` | 3 | _xlfn. | — | Reduces an array to an accumulated value by applying a LAMBDA to each value and returning the total value in the accumulator | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lambda.rs) |
| [`SCAN`](https://support.microsoft.com/en-us/excel/functions/scan-function) | `supported` | 3 | _xlfn. | — | Scans an array by applying a LAMBDA to each value and returns an array that has each intermediate value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lambda.rs) |
| [`SWITCH`](https://support.microsoft.com/en-us/excel/functions/switch-function) | `supported` | 3+ | _xlfn. | — | Evaluates an expression against a list of values and returns the result corresponding to the first matching value. If there is no match, an optional default value may be returned. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`TRUE`](https://support.microsoft.com/en-us/excel/functions/true-function) | `supported` | 0 | — | — | Returns the logical value TRUE | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`XOR`](https://support.microsoft.com/en-us/excel/functions/xor-function) | `supported` | 1+ | — | — | Returns a logical exclusive OR of all arguments | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
