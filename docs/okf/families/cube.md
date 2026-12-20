---
type: Function Family
title: "Cube and OLAP"
description: "7 catalog entries in the Cube and OLAP family: 0 supported, 7 capability-gated, 0 excluded by ADR."
tags: ["functions", "cube"]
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
x-teburu-family: "cube"
x-teburu-counts: { total: 7, supported: 0, capability_gated: 7, excluded_by_adr: 0 }
---

# Functions

7 catalog entries in the Cube and OLAP family. 0 are `supported`, 7 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`CUBEKPIMEMBER`](https://support.microsoft.com/en-us/excel/functions/cubekpimember-function) | `capability_gated` | 3–4 | — | `cube` | Returns a key performance indicator (KPI) name, property, and measure, and displays the name and property in the cell. A KPI is a quantifiable measurement, such as monthly gross profit or quarterly employee turnover, used to monitor an organization's performance. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_cube.rs) |
| [`CUBEMEMBER`](https://support.microsoft.com/en-us/excel/functions/cubemember-function) | `capability_gated` | 2–3 | — | `cube` | Returns a member or tuple in a cube hierarchy. Use to validate that the member or tuple exists in the cube. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_cube.rs) |
| [`CUBEMEMBERPROPERTY`](https://support.microsoft.com/en-us/excel/functions/cubememberproperty-function) | `capability_gated` | 3 | — | `cube` | Returns the value of a member property in the cube. Use to validate that a member name exists within the cube and to return the specified property for this member. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_cube.rs) |
| [`CUBERANKEDMEMBER`](https://support.microsoft.com/en-us/excel/functions/cuberankedmember-function) | `capability_gated` | 3–4 | — | `cube` | Returns the nth, or ranked, member in a set. Use to return one or more elements in a set, such as the top sales performer or top 10 students. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_cube.rs) |
| [`CUBESET`](https://support.microsoft.com/en-us/excel/functions/cubeset-function) | `capability_gated` | 2–5 | — | `cube` | Defines a calculated set of members or tuples by sending a set expression to the cube on the server, which creates the set, and then returns that set to Microsoft Office Excel. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_cube.rs) |
| [`CUBESETCOUNT`](https://support.microsoft.com/en-us/excel/functions/cubesetcount-function) | `capability_gated` | 1 | — | `cube` | Returns the number of items in a set. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_cube.rs) |
| [`CUBEVALUE`](https://support.microsoft.com/en-us/excel/functions/cubevalue-function) | `capability_gated` | 1+ | — | `cube` | Returns an aggregated value from a cube. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_cube.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
