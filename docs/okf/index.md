---
okf_version: "0.3"
title: "Teburu worksheet functions"
description: "Which Excel worksheet functions Teburu maps, how to call them in Rust, TypeScript/WASM and the CLI, and where the remaining gaps are."
license: "AGPL-3.0-or-later"
---

# Start here

* [Using worksheet functions](usage.md) - Evaluate mapped functions in Rust, TypeScript/WASM and the CLI, choose feature packs, and inject host capabilities.
* [Gap register](gaps.md) - The 16 capability-gated functions, the 3 functions excluded by ADR, and the host behaviour when a capability is absent.
* [Verification notes](verification.md) - Parity areas that remain unverified against desktop Excel, plus the local support decisions.

# Function families

* [Logical](families/logical.md) - Boolean logic, conditional branches, error handling and lambda helpers.
* [Information](families/information.md) - Cell and environment inspection, type checks and reference metadata.
* [Math and trigonometry](families/math.md) - Arithmetic, rounding, trigonometry, matrices, arrays and combinatorics.
* [Text](families/text.md) - Text extraction, formatting, search, regex and locale-aware conversion.
* [Date and time](families/date.md) - Date arithmetic, calendars, workdays, parsing and time values.
* [Lookup and reference](families/lookup.md) - Lookup, reference construction, dynamic arrays and reshaping functions.
* [Statistical](families/statistical.md) - Aggregates, distributions, hypothesis tests, regression and forecasting.
* [Financial](families/financial.md) - Time value of money, cash flows, securities, coupons and depreciation.
* [Engineering](families/engineering.md) - Radix conversion, bitwise operations, complex numbers, Bessel and units.
* [Database](families/database.md) - Criteria-based aggregation over database ranges.
* [Compatibility](families/compatibility.md) - Legacy Excel names kept as distinct canonical functions.
* [Cube and OLAP](families/cube.md) - Host-capability-backed cube and OLAP member functions.
* [Web](families/web.md) - URL, XML, linked-data, image and network capability functions.
* [Add-in and automation](families/addin.md) - Add-in and automation surfaces deliberately excluded from the engine.

# Assets

* [Structured function index](functions.json) - Machine-readable view of the same catalog, counts, and family metadata.

# Maintenance

* [Update log](log.md) - Chronological history of this bundle.

Generated from [the worksheet-function inventory](https://github.com/icepuma/teburu-dev/blob/main/docs/functions/inventory.json) and the [Microsoft Excel functions reference](https://support.microsoft.com/en-us/office/excel-functions-alphabetical-b3944572-255d-4efb-bb96-c6d90033e188). The inventory baseline was retrieved on 2026-12-15.
