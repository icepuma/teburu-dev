---
type: Function Family
title: "Information"
description: "22 catalog entries in the Information family: 21 supported, 1 capability-gated, 0 excluded by ADR."
tags: ["functions", "information"]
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
x-teburu-family: "information"
x-teburu-counts: { total: 22, supported: 21, capability_gated: 1, excluded_by_adr: 0 }
---

# Functions

22 catalog entries in the Information family. 21 are `supported`, 1 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`CELL`](https://support.microsoft.com/en-us/excel/functions/cell-function) · volatile | `supported` | 1–2 | — | `environment` | Returns information about the formatting, location, or contents of a cellThis function is not available in Excel for the web. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ERROR.TYPE`](https://support.microsoft.com/en-us/excel/functions/error-type-function) | `supported` | 1 | — | — | Returns a number corresponding to an error type | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`INFO`](https://support.microsoft.com/en-us/excel/functions/info-function) · volatile | `supported` | 1 | — | `environment` | Returns information about the current operating environmentThis function is not available in Excel for the web. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISBLANK`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the value is blank | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISERR`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the value is any error value except #N/A | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISERROR`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the value is any error value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISEVEN`](https://support.microsoft.com/en-us/excel/functions/iseven-function) | `supported` | 1 | — | — | Returns TRUE if the number is even | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISFORMULA`](https://support.microsoft.com/en-us/excel/functions/isformula-function) | `supported` | 1 | — | — | Returns TRUE if there is a reference to a cell that contains a formula | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISLOGICAL`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the value is a logical value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISNA`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the value is the #N/A error value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISNONTEXT`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the value is not text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISNUMBER`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the value is a number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISODD`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the number is odd | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISOMITTED`](https://support.microsoft.com/en-us/excel/functions/isomitted-function) | `supported` | 1 | _xlfn. | — | Checks whether the value in a LAMBDA is missing and returns TRUE or FALSE | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISREF`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the value is a reference | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`ISTEXT`](https://support.microsoft.com/en-us/excel/is-functions) | `supported` | 1 | — | — | Returns TRUE if the value is text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`N`](https://support.microsoft.com/en-us/excel/functions/n-function) | `supported` | 1 | — | — | Returns a value converted to a number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`NA`](https://support.microsoft.com/en-us/excel/functions/na-function) | `supported` | 0 | — | — | Returns the error value #N/A | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |
| [`SHEET`](https://support.microsoft.com/en-us/excel/functions/sheet-function) | `supported` | 0–1 | — | — | Returns the sheet number of the referenced sheet | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`SHEETS`](https://support.microsoft.com/en-us/excel/functions/sheets-function) | `supported` | 0–1 | — | — | Returns the number of sheets in a reference | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`STOCKHISTORY`](https://support.microsoft.com/en-us/excel/functions/stockhistory-function) | `capability_gated` | 2+ | _xlfn. | `linked-data`, `network` | Retrieves historical data about a financial instrument and loads it as an array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |
| [`TYPE`](https://support.microsoft.com/en-us/excel/functions/type-function) | `supported` | 1 | — | — | Returns a number indicating the data type of a value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/logical.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
