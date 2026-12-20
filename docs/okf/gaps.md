---
type: Gap Register
title: "Coverage gaps and capability requirements"
description: "The capability-gated and excluded worksheet functions in Teburu, their required host capabilities, and the remaining verification gaps."
tags: ["functions", "gaps", "capabilities", "exclusions"]
status: stable
generated: { by: "process:teburu-xtask", at: "2026-12-20T00:00:00Z" }
verified: { by: "process:teburu-xtask-functions-check", at: "2026-12-20T00:00:00Z" }
sources:
  - id: "inventory"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/functions/inventory.json"
    title: "Teburu worksheet-function inventory"
  - id: "adr-0025"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/adr/0025-function-exclusions-and-capability-gating.md"
    title: "ADR-0025: Function exclusions, capability gating, and 1.0 conformance policy"
  - id: "parity"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/UNVERIFIED-PARITY.md"
    title: "Unverified Excel/VBA parity register"
---

# Summary

The 2026-12-15 catalog snapshot has 526 entries: 507 `supported`, 16 `capability_gated`, 3 `excluded_by_adr`, 0 `conformance_pending`, and 0 `not_started`.

This page separates two kinds of gap:

* **Host capability gaps** — the function is implemented, but needs a capability supplied by the embedding host.
* **Verification gaps** — the function is implemented and tested against specifications and synthetic fixtures, but has not been checked against desktop Excel.

# Capability-gated functions

These functions are registered and deterministic. When the required capability is absent or denied they return the documented Excel error and emit a `TB-CALC-CAPABILITY-UNAVAILABLE` diagnostic. The engine never performs ambient network, filesystem, UI or service calls. See [how to use functions](usage.md) for capability injection examples.

| Function | Family | Capabilities | Behavior without the capability | ADR |
| :--- | :--- | :--- | :--- | :--- |
| [`CUBEKPIMEMBER`](https://support.microsoft.com/en-us/excel/functions/cubekpimember-function) | Cube and OLAP | `cube` | Capability-gated cube/OLAP function: requires host capability cube; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic injected mock payload values. | — |
| [`CUBEMEMBER`](https://support.microsoft.com/en-us/excel/functions/cubemember-function) | Cube and OLAP | `cube` | Capability-gated cube/OLAP function: requires host capability cube; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic injected mock payload values. | — |
| [`CUBEMEMBERPROPERTY`](https://support.microsoft.com/en-us/excel/functions/cubememberproperty-function) | Cube and OLAP | `cube` | Capability-gated cube/OLAP function: requires host capability cube; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic injected mock payload values. | — |
| [`CUBERANKEDMEMBER`](https://support.microsoft.com/en-us/excel/functions/cuberankedmember-function) | Cube and OLAP | `cube` | Capability-gated cube/OLAP function: requires host capability cube; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic injected mock payload values. | — |
| [`CUBESET`](https://support.microsoft.com/en-us/excel/functions/cubeset-function) | Cube and OLAP | `cube` | Capability-gated cube/OLAP function: requires host capability cube; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic injected mock payload values. | — |
| [`CUBESETCOUNT`](https://support.microsoft.com/en-us/excel/functions/cubesetcount-function) | Cube and OLAP | `cube` | Capability-gated cube/OLAP function: requires host capability cube; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic injected mock payload values. | — |
| [`CUBEVALUE`](https://support.microsoft.com/en-us/excel/functions/cubevalue-function) | Cube and OLAP | `cube` | Capability-gated cube/OLAP function: requires host capability cube; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic injected mock payload values. | — |
| [`DETECTLANGUAGE`](https://support.microsoft.com/en-us/excel/functions/detectlanguage-function) | Text | `ai` | Microsoft 365 service-backed AI language-detection function; requires injected host capability 'ai' with deterministic mock payloads; absent capability returns #N/A plus TB-CALC-CAPABILITY-UNAVAILABLE; no ambient network (ADR-0025, PARITY-NOTES.md NEW-007). | — |
| [`ENTITY`](https://support.microsoft.com/en-us/excel/functions/entity-function) | Lookup and reference | `linked-data` | Requires injected host linked-data capability; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic mock payload values. | — |
| [`FIELDVALUE`](https://support.microsoft.com/en-us/excel/functions/fieldvalue-function) | Lookup and reference | `linked-data` | Requires injected host linked-data capability; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic mock payload values. | — |
| [`GETPIVOTDATA`](https://support.microsoft.com/en-us/excel/functions/getpivotdata-function) | Lookup and reference | `pivot` | Requires injected host pivot capability; returns #REF! with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic mock payload values. | — |
| [`IMAGE`](https://support.microsoft.com/en-us/excel/functions/image-function) | Lookup and reference | `image` | Requires injected host image capability; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic mock payload values (calc engine has no host image rendering). | — |
| [`RTD`](https://support.microsoft.com/en-us/excel/functions/rtd-function) | Lookup and reference | `rtd` | Requires injected host rtd capability; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic mock payload values. | — |
| [`STOCKHISTORY`](https://support.microsoft.com/en-us/excel/functions/stockhistory-function) | Information | `linked-data`, `network` | Requires injected host linked-data and network capabilities; returns #N/A with a capability diagnostic when absent, #GETTING_DATA while pending, or deterministic mock payload values. | — |
| [`TRANSLATE`](https://support.microsoft.com/en-us/excel/functions/translate-function) | Text | `transform` | Microsoft 365 service-backed translation function; requires injected host capability 'transform' with deterministic mock payloads; absent capability returns #N/A plus TB-CALC-CAPABILITY-UNAVAILABLE; no ambient network (ADR-0025, PARITY-NOTES.md NEW-007). | — |
| [`WEBSERVICE`](https://support.microsoft.com/en-us/excel/functions/webservice-function) | Web | `network` | Requires injected host network capability with URL validation, optional network.allowlist, request/response size caps, and simulated latency/timeout; returns #N/A with diagnostic when absent, #GETTING_DATA while pending, #VALUE! for invalid/denied/timeout responses. | — |

# Excluded by ADR

These entries are deliberately outside the built-in worksheet-function scope. They are not silent stubs: each has an explicit reason and ADR reference in the inventory.

| Function | Family | ADR | Reason |
| :--- | :--- | :--- | :--- |
| [`CALL`](https://support.microsoft.com/en-us/excel/functions/call-function) | Add-in and automation | ADR-0004 | Add-in/automation surface; not a worksheet built-in per ADR-0004 and docs/plan/README.md. |
| [`EUROCONVERT`](https://support.microsoft.com/en-us/excel/functions/euroconvert-function) | Add-in and automation | ADR-0004 | Add-in function; excluded by ADR-0004. |
| [`REGISTER.ID`](https://support.microsoft.com/en-us/excel/functions/register-id-function) | Add-in and automation | ADR-0004 | Add-in/automation registration surface; excluded by ADR-0004. |

# Verification gaps

No real desktop Excel or VBA oracle run has been executed. Every mapped function is tested with specification-derived, closed-form, independent-reference or synthetic fixtures; none is labeled Excel-validated. The main open areas are coercion and locale corners, binary-boundary rounding, financial conventions, forecasting and pivot layout, regex dialect limits, capability-backed host behavior, and native/WASM numerical equality.

Read the [verification notes](verification.md) for the parity areas and links to the full registers. The canonical sources are the [unverified parity register](https://github.com/icepuma/teburu-dev/blob/main/docs/UNVERIFIED-PARITY.md) and [function parity notes](https://github.com/icepuma/teburu-dev/blob/main/docs/functions/PARITY-NOTES.md).

# Related

* [Bundle index](index.md)
* [Using worksheet functions](usage.md)
* [Verification notes](verification.md)
