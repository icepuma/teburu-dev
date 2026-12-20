---
type: Reference
title: "Verification and parity notes"
description: "What Teburu verifies for worksheet functions, which behaviours remain unverified against desktop Excel, and where the detailed registers live."
tags: ["functions", "verification", "parity", "excel"]
status: stable
generated: { by: "process:teburu-xtask", at: "2026-12-20T00:00:00Z" }
verified: { by: "process:teburu-xtask-functions-check", at: "2026-12-20T00:00:00Z" }
sources:
  - id: "parity-register"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/UNVERIFIED-PARITY.md"
    title: "Unverified Excel/VBA parity register"
  - id: "parity-notes"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/functions/PARITY-NOTES.md"
    title: "Function-wave parity notes"
  - id: "acceptance"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/EXCEL-ACCEPTANCE.md"
    title: "Deferred Excel acceptance pack"
  - id: "conformance"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/CONFORMANCE.md"
    title: "Conformance report"
---

# Status

Real desktop Excel and VBA acceptance has **not** been executed. No Teburu output is labeled Excel-validated. Functions are implemented from Microsoft documentation, closed-form mathematics and independent reference values, and are covered by synthetic and wild-corpus tests. The [unverified parity register](https://github.com/icepuma/teburu-dev/blob/main/docs/UNVERIFIED-PARITY.md) is the canonical risk record.

# Parity areas

| Area | What is tested | Remaining risk | Register IDs |
| :--- | :--- | :--- | :--- |
| Coercion, precision, dates, locale | Operators, blanks, errors, date systems, injected locale matrix | Excel internal precision cleanup, culture-specific grammar, alternate calendars, Turkish case rules | `CALC-001`–`CALC-010`, `LOCALE-001` |
| Text, regex and byte functions | Delimiters, formatting, bounded regex VM, width policy | Full Unicode/culture folding, Excel regex dialect, legacy codepages | `TEXT-001`–`TEXT-005`, `REGEX-001` |
| Math and rounding | Rounding families, combinatorics, matrices, reciprocal trig | Binary-boundary rounding, ill-conditioned pivots, preview coercion corners | `MATH-001`–`MATH-003`, `NEW-005`, `NEW-008` |
| Financial | TVM, cash flows, securities, coupons, depreciation | Multiple IRR roots, day-count corners, odd coupons, depreciation conventions | `FIN-001` |
| Engineering | Radix, bitwise, complex, Bessel, units | Boundary places, suffix selection, asymptotic accuracy, unit factors | `ENG-001` |
| Statistical | Aggregates, criteria, distributions, tests, regression, ETS | Extreme tails, one-tailed conventions, normal-equation stability, ETS solver approximation | `STAT-001`–`STAT-014`, `NEW-004` |
| Dynamic arrays and grouping | Spills, reshaping, `TRIMRANGE`, `GROUPBY`, `PIVOTBY` | Excel layout, captions, automatic headers and spill metadata corners | `CALC-008`, `NEW-001`–`NEW-003` |
| Capability functions | Mock payloads, allowlists, size/time caps, pending/denied states | Real network, cube, pivot, image and service transports are host responsibilities | `WEB-001`–`WEB-002`, `NEW-007`, `ADR-0025` |
| Lossless I/O and WASM | F0/F1 emission, bundle round-trips, native/WASM golden parity | Desktop Excel open-without-repair, full wild matrix, future toolchain libm differences | `OOXML-001`–`OOXML-011`, `WASM-001`–`WASM-002`, `AUDIT-002` |

# Local support decisions

On 2026-12-17 the last 15 worksheet implementations were classified as supported for their documented local behaviour: odd-coupon financial conventions, `VDB` and `AMORDEGRC` depreciation, ETS trend/seasonality handling, `GROUPBY`/`PIVOTBY` headers and totals, and the four-argument `LOGISTIC.DIST`/`LAPLACE.DIST`/`UNIFORM.DIST` extensions. Excel comparisons for these decisions remain open. See [local support](https://github.com/icepuma/teburu-dev/blob/main/docs/functions/PARITY-NOTES.md#local-support).

# Checks

The repository gates that keep this bundle and its claims current:

```sh
cargo run --locked -p xtask -- functions check
cargo run --locked -p xtask -- functions okf --check
cargo run --locked -p xtask -- conformance check
cargo run --locked -p xtask -- ci
```

See the [bundle index](index.md), [usage guide](usage.md), and [gap register](gaps.md).
