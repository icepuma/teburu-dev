---
type: Function Family
title: "Add-in and automation"
description: "3 catalog entries in the Add-in and automation family: 0 supported, 0 capability-gated, 3 excluded by ADR."
tags: ["functions", "addin"]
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
x-teburu-family: "addin"
x-teburu-counts: { total: 3, supported: 0, capability_gated: 0, excluded_by_adr: 3 }
---

# Functions

3 catalog entries in the Add-in and automation family. 0 are `supported`, 0 are `capability_gated`, and 3 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`CALL`](https://support.microsoft.com/en-us/excel/functions/call-function) | `excluded_by_adr` | — | — | — | Calls a procedure in a dynamic link library or code resource | [source](https://github.com/icepuma/teburu-dev/blob/main/docs/functions/inventory.json) |
| [`EUROCONVERT`](https://support.microsoft.com/en-us/excel/functions/euroconvert-function) | `excluded_by_adr` | — | — | — | Converts a number to euros, converts a number from euros to a euro member currency, or converts a number from one euro member currency to another by using the euro as an intermediary (triangulation). | [source](https://github.com/icepuma/teburu-dev/blob/main/docs/functions/inventory.json) |
| [`REGISTER.ID`](https://support.microsoft.com/en-us/excel/functions/register-id-function) | `excluded_by_adr` | — | — | — | Returns the register ID of the specified dynamic link library (DLL) or code resource that has been previously registered | [source](https://github.com/icepuma/teburu-dev/blob/main/docs/functions/inventory.json) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
