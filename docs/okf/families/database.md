---
type: Function Family
title: "Database"
description: "12 catalog entries in the Database family: 12 supported, 0 capability-gated, 0 excluded by ADR."
tags: ["functions", "database"]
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
x-teburu-family: "database"
x-teburu-counts: { total: 12, supported: 12, capability_gated: 0, excluded_by_adr: 0 }
---

# Functions

12 catalog entries in the Database family. 12 are `supported`, 0 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`DAVERAGE`](https://support.microsoft.com/en-us/excel/functions/daverage-function) | `supported` | 3 | — | — | Returns the average of selected database entries | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DCOUNT`](https://support.microsoft.com/en-us/excel/functions/dcount-function) | `supported` | 3 | — | — | Counts the cells that contain numbers in a database | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DCOUNTA`](https://support.microsoft.com/en-us/excel/functions/dcounta-function) | `supported` | 3 | — | — | Counts nonblank cells in a database | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DGET`](https://support.microsoft.com/en-us/excel/functions/dget-function) | `supported` | 3 | — | — | Extracts from a database a single record that matches the specified criteria | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DMAX`](https://support.microsoft.com/en-us/excel/functions/dmax-function) | `supported` | 3 | — | — | Returns the maximum value from selected database entries | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DMIN`](https://support.microsoft.com/en-us/excel/functions/dmin-function) | `supported` | 3 | — | — | Returns the minimum value from selected database entries | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DPRODUCT`](https://support.microsoft.com/en-us/excel/functions/dproduct-function) | `supported` | 3 | — | — | Multiplies the values in a particular field of records that match the criteria in a database | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DSTDEV`](https://support.microsoft.com/en-us/excel/functions/dstdev-function) | `supported` | 3 | — | — | Estimates the standard deviation based on a sample of selected database entries | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DSTDEVP`](https://support.microsoft.com/en-us/excel/functions/dstdevp-function) | `supported` | 3 | — | — | Calculates the standard deviation based on the entire population of selected database entries | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DSUM`](https://support.microsoft.com/en-us/excel/functions/dsum-function) | `supported` | 3 | — | — | Adds the numbers in the field column of records in the database that match the criteria | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DVAR`](https://support.microsoft.com/en-us/excel/functions/dvar-function) | `supported` | 3 | — | — | Estimates variance based on a sample from selected database entries | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |
| [`DVARP`](https://support.microsoft.com/en-us/excel/functions/dvarp-function) | `supported` | 3 | — | — | Calculates variance based on the entire population of selected database entries | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/database.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
