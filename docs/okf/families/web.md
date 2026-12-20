---
type: Function Family
title: "Web"
description: "3 catalog entries in the Web family: 2 supported, 1 capability-gated, 0 excluded by ADR."
tags: ["functions", "web"]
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
x-teburu-family: "web"
x-teburu-counts: { total: 3, supported: 2, capability_gated: 1, excluded_by_adr: 0 }
---

# Functions

3 catalog entries in the Web family. 2 are `supported`, 1 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`ENCODEURL`](https://support.microsoft.com/en-us/excel/functions/encodeurl-function) | `supported` | 1 | — | — | Returns a URL-encoded stringThis function is not available in Excel for the web. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |
| [`FILTERXML`](https://support.microsoft.com/en-us/excel/functions/filterxml-function) | `supported` | 2 | — | — | Returns specific data from the XML content by using the specified XPathThis function is not available in Excel for the web. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |
| [`WEBSERVICE`](https://support.microsoft.com/en-us/excel/functions/webservice-function) | `capability_gated` | 1 | — | `network` | Returns data from a web service.This function is not available in Excel for the web. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
