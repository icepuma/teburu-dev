---
type: Function Family
title: "Financial"
description: "55 catalog entries in the Financial family: 55 supported, 0 capability-gated, 0 excluded by ADR."
tags: ["functions", "financial"]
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
x-teburu-family: "financial"
x-teburu-counts: { total: 55, supported: 55, capability_gated: 0, excluded_by_adr: 0 }
---

# Functions

55 catalog entries in the Financial family. 55 are `supported`, 0 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`ACCRINT`](https://support.microsoft.com/en-us/excel/functions/accrint-function) | `supported` | 6–8 | — | — | Returns the accrued interest for a security that pays periodic interest | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`ACCRINTM`](https://support.microsoft.com/en-us/excel/functions/accrintm-function) | `supported` | 4–5 | — | — | Returns the accrued interest for a security that pays interest at maturity | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`AMORDEGRC`](https://support.microsoft.com/en-us/excel/functions/amordegrc-function) | `supported` | 6–7 | — | — | Returns the depreciation for each accounting period by using a depreciation coefficient | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`AMORLINC`](https://support.microsoft.com/en-us/excel/functions/amorlinc-function) | `supported` | 6–7 | — | — | Returns the depreciation for each accounting period | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`COUPDAYBS`](https://support.microsoft.com/en-us/excel/functions/coupdaybs-function) | `supported` | 3–4 | — | — | Returns the number of days from the beginning of the coupon period to the settlement date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`COUPDAYS`](https://support.microsoft.com/en-us/excel/functions/coupdays-function) | `supported` | 3–4 | — | — | Returns the number of days in the coupon period that contains the settlement date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`COUPDAYSNC`](https://support.microsoft.com/en-us/excel/functions/coupdaysnc-function) | `supported` | 3–4 | — | — | Returns the number of days from the settlement date to the next coupon date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`COUPNCD`](https://support.microsoft.com/en-us/excel/functions/coupncd-function) | `supported` | 3–4 | — | — | Returns the next coupon date after the settlement date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`COUPNUM`](https://support.microsoft.com/en-us/excel/functions/coupnum-function) | `supported` | 3–4 | — | — | Returns the number of coupons payable between the settlement date and maturity date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`COUPPCD`](https://support.microsoft.com/en-us/excel/functions/couppcd-function) | `supported` | 3–4 | — | — | Returns the previous coupon date before the settlement date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`CUMIPMT`](https://support.microsoft.com/en-us/excel/functions/cumipmt-function) | `supported` | 6 | — | — | Returns the cumulative interest paid between two periods | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`CUMPRINC`](https://support.microsoft.com/en-us/excel/functions/cumprinc-function) | `supported` | 6 | — | — | Returns the cumulative principal paid on a loan between two periods | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`DB`](https://support.microsoft.com/en-us/excel/functions/db-function) | `supported` | 4–5 | — | — | Returns the depreciation of an asset for a specified period by using the fixed-declining balance method | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`DDB`](https://support.microsoft.com/en-us/excel/functions/ddb-function) | `supported` | 4–5 | — | — | Returns the depreciation of an asset for a specified period by using the double-declining balance method or some other method that you specify | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`DISC`](https://support.microsoft.com/en-us/excel/functions/disc-function) | `supported` | 4–5 | — | — | Returns the discount rate for a security | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`DOLLARDE`](https://support.microsoft.com/en-us/excel/functions/dollarde-function) | `supported` | 2 | — | — | Converts a dollar price, expressed as a fraction, into a dollar price, expressed as a decimal number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`DOLLARFR`](https://support.microsoft.com/en-us/excel/functions/dollarfr-function) | `supported` | 2 | — | — | Converts a dollar price, expressed as a decimal number, into a dollar price, expressed as a fraction | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`DURATION`](https://support.microsoft.com/en-us/excel/functions/duration-function) | `supported` | 5–6 | — | — | Returns the annual duration of a security with periodic interest payments | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`EFFECT`](https://support.microsoft.com/en-us/excel/functions/effect-function) | `supported` | 2 | — | — | Returns the effective annual interest rate | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`FV`](https://support.microsoft.com/en-us/excel/functions/fv-function) | `supported` | 3–5 | — | — | Returns the future value of an investment | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`FVSCHEDULE`](https://support.microsoft.com/en-us/excel/functions/fvschedule-function) | `supported` | 2 | — | — | Returns the future value of an initial principal after applying a series of compound interest rates | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`INTRATE`](https://support.microsoft.com/en-us/excel/functions/intrate-function) | `supported` | 4–5 | — | — | Returns the interest rate for a fully invested security | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`IPMT`](https://support.microsoft.com/en-us/excel/functions/ipmt-function) | `supported` | 4–6 | — | — | Returns the interest payment for an investment for a given period | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`IRR`](https://support.microsoft.com/en-us/excel/functions/irr-function) | `supported` | 1–2 | — | — | Returns the internal rate of return for a series of cash flows | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`ISPMT`](https://support.microsoft.com/en-us/excel/functions/ispmt-function) | `supported` | 4 | — | — | Calculates the interest paid during a specific period of an investment | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`MDURATION`](https://support.microsoft.com/en-us/excel/functions/mduration-function) | `supported` | 5–6 | — | — | Returns the Macauley modified duration for a security with an assumed par value of $100 | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`MIRR`](https://support.microsoft.com/en-us/excel/functions/mirr-function) | `supported` | 3 | — | — | Returns the internal rate of return where positive and negative cash flows are financed at different rates | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`NOMINAL`](https://support.microsoft.com/en-us/excel/functions/nominal-function) | `supported` | 2 | — | — | Returns the annual nominal interest rate | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`NPER`](https://support.microsoft.com/en-us/excel/functions/nper-function) | `supported` | 3–5 | — | — | Returns the number of periods for an investment | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`NPV`](https://support.microsoft.com/en-us/excel/functions/npv-function) | `supported` | 2+ | — | — | Returns the net present value of an investment based on a series of periodic cash flows and a discount rate | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`ODDFPRICE`](https://support.microsoft.com/en-us/excel/functions/oddfprice-function) | `supported` | 8–9 | — | — | Returns the price per $100 face value of a security with an odd first period | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`ODDFYIELD`](https://support.microsoft.com/en-us/excel/functions/oddfyield-function) | `supported` | 8–9 | — | — | Returns the yield of a security with an odd first period | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`ODDLPRICE`](https://support.microsoft.com/en-us/excel/functions/oddlprice-function) | `supported` | 7–8 | — | — | Returns the price per $100 face value of a security with an odd last period | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`ODDLYIELD`](https://support.microsoft.com/en-us/excel/functions/oddlyield-function) | `supported` | 7–8 | — | — | Returns the yield of a security with an odd last period | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`PDURATION`](https://support.microsoft.com/en-us/excel/functions/pduration-function) | `supported` | 3 | — | — | Returns the number of periods required by an investment to reach a specified value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`PMT`](https://support.microsoft.com/en-us/excel/functions/pmt-function) | `supported` | 3–5 | — | — | Returns the periodic payment for an annuity | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`PPMT`](https://support.microsoft.com/en-us/excel/functions/ppmt-function) | `supported` | 4–6 | — | — | Returns the payment on the principal for an investment for a given period | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`PRICE`](https://support.microsoft.com/en-us/excel/functions/price-function) | `supported` | 6–7 | — | — | Returns the price per $100 face value of a security that pays periodic interest | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`PRICEDISC`](https://support.microsoft.com/en-us/excel/functions/pricedisc-function) | `supported` | 4–5 | — | — | Returns the price per $100 face value of a discounted security | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`PRICEMAT`](https://support.microsoft.com/en-us/excel/functions/pricemat-function) | `supported` | 5–6 | — | — | Returns the price per $100 face value of a security that pays interest at maturity | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`PV`](https://support.microsoft.com/en-us/excel/functions/pv-function) | `supported` | 3–5 | — | — | Returns the present value of an investment | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`RATE`](https://support.microsoft.com/en-us/excel/functions/rate-function) | `supported` | 3–6 | — | — | Returns the interest rate per period of an annuity | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`RECEIVED`](https://support.microsoft.com/en-us/excel/functions/received-function) | `supported` | 4–5 | — | — | Returns the amount received at maturity for a fully invested security | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`RRI`](https://support.microsoft.com/en-us/excel/functions/rri-function) | `supported` | 3 | — | — | Returns an equivalent interest rate for the growth of an investment | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`SLN`](https://support.microsoft.com/en-us/excel/functions/sln-function) | `supported` | 3 | — | — | Returns the straight-line depreciation of an asset for one period | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`SYD`](https://support.microsoft.com/en-us/excel/functions/syd-function) | `supported` | 4 | — | — | Returns the sum-of-years' digits depreciation of an asset for a specified period | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`TBILLEQ`](https://support.microsoft.com/en-us/excel/functions/tbilleq-function) | `supported` | 3 | — | — | Returns the bond-equivalent yield for a Treasury bill | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`TBILLPRICE`](https://support.microsoft.com/en-us/excel/functions/tbillprice-function) | `supported` | 3 | — | — | Returns the price per $100 face value for a Treasury bill | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`TBILLYIELD`](https://support.microsoft.com/en-us/excel/functions/tbillyield-function) | `supported` | 3 | — | — | Returns the yield for a Treasury bill | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`VDB`](https://support.microsoft.com/en-us/excel/functions/vdb-function) | `supported` | 5–7 | — | — | Returns the depreciation of an asset for a specified or partial period by using a declining balance method | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`XIRR`](https://support.microsoft.com/en-us/excel/functions/xirr-function) | `supported` | 2–3 | — | — | Returns the internal rate of return for a schedule of cash flows that is not necessarily periodic | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`XNPV`](https://support.microsoft.com/en-us/excel/functions/xnpv-function) | `supported` | 3 | — | — | Returns the net present value for a schedule of cash flows that is not necessarily periodic | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`YIELD`](https://support.microsoft.com/en-us/excel/functions/yield-function) | `supported` | 6–7 | — | — | Returns the yield on a security that pays periodic interest | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`YIELDDISC`](https://support.microsoft.com/en-us/excel/functions/yielddisc-function) | `supported` | 4–5 | — | — | Returns the annual yield for a discounted security; for example, a Treasury bill | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |
| [`YIELDMAT`](https://support.microsoft.com/en-us/excel/functions/yieldmat-function) | `supported` | 5–6 | — | — | Returns the annual yield of a security that pays interest at maturity | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/financial.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
