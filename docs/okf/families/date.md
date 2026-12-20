---
type: Function Family
title: "Date and time"
description: "25 catalog entries in the Date and time family: 25 supported, 0 capability-gated, 0 excluded by ADR."
tags: ["functions", "date"]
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
x-teburu-family: "date"
x-teburu-counts: { total: 25, supported: 25, capability_gated: 0, excluded_by_adr: 0 }
---

# Functions

25 catalog entries in the Date and time family. 25 are `supported`, 0 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`DATE`](https://support.microsoft.com/en-us/excel/functions/date-function) | `supported` | 3 | — | — | Returns the serial number of a particular date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`DATEDIF`](https://support.microsoft.com/en-us/excel/functions/datedif-function) | `supported` | 3 | — | — | Calculates the number of days, months, or years between two dates. This function is useful in formulas where you need to calculate an age. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`DATEVALUE`](https://support.microsoft.com/en-us/excel/functions/datevalue-function) | `supported` | 1 | — | — | Converts a date in the form of text to a serial number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`DAY`](https://support.microsoft.com/en-us/excel/functions/day-function) | `supported` | 1 | — | — | Converts a serial number to a day of the month | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`DAYS`](https://support.microsoft.com/en-us/excel/functions/days-function) | `supported` | 2 | — | — | Returns the number of days between two dates | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`DAYS360`](https://support.microsoft.com/en-us/excel/functions/days360-function) | `supported` | 2–3 | — | — | Calculates the number of days between two dates based on a 360-day year | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`EDATE`](https://support.microsoft.com/en-us/excel/functions/edate-function) | `supported` | 2 | — | — | Returns the serial number of the date that is the indicated number of months before or after the start date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`EOMONTH`](https://support.microsoft.com/en-us/excel/functions/eomonth-function) | `supported` | 2 | — | — | Returns the serial number of the last day of the month before or after a specified number of months | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`HOUR`](https://support.microsoft.com/en-us/excel/functions/hour-function) | `supported` | 1 | — | — | Converts a serial number to an hour | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`ISOWEEKNUM`](https://support.microsoft.com/en-us/excel/functions/isoweeknum-function) | `supported` | 1 | — | — | Returns the number of the ISO week number of the year for a given date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`MINUTE`](https://support.microsoft.com/en-us/excel/functions/minute-function) | `supported` | 1 | — | — | Converts a serial number to a minute | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`MONTH`](https://support.microsoft.com/en-us/excel/functions/month-function) | `supported` | 1 | — | — | Converts a serial number to a month | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`NETWORKDAYS`](https://support.microsoft.com/en-us/excel/functions/networkdays-function) | `supported` | 2–3 | — | — | Returns the number of whole workdays between two dates | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`NETWORKDAYS.INTL`](https://support.microsoft.com/en-us/excel/functions/networkdays-intl-function) | `supported` | 2–4 | — | — | Returns the number of whole workdays between two dates using parameters to indicate which and how many days are weekend days | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`NOW`](https://support.microsoft.com/en-us/excel/functions/now-function) · volatile | `supported` | 0 | — | — | Returns the serial number of the current date and time | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`SECOND`](https://support.microsoft.com/en-us/excel/functions/second-function) | `supported` | 1 | — | — | Converts a serial number to a second | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`TIME`](https://support.microsoft.com/en-us/excel/functions/time-function) | `supported` | 3 | — | — | Returns the serial number of a particular time | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`TIMEVALUE`](https://support.microsoft.com/en-us/excel/functions/timevalue-function) | `supported` | 1 | — | — | Converts a time in the form of text to a serial number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`TODAY`](https://support.microsoft.com/en-us/excel/functions/today-function) · volatile | `supported` | 0 | — | — | Returns the serial number of today's date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`WEEKDAY`](https://support.microsoft.com/en-us/excel/functions/weekday-function) | `supported` | 1–2 | — | — | Converts a serial number to a day of the week | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`WEEKNUM`](https://support.microsoft.com/en-us/excel/functions/weeknum-function) | `supported` | 1–2 | — | — | Converts a serial number to a number representing where the week falls numerically with a year | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`WORKDAY`](https://support.microsoft.com/en-us/excel/functions/workday-function) | `supported` | 2–3 | — | — | Returns the serial number of the date before or after a specified number of workdays | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`WORKDAY.INTL`](https://support.microsoft.com/en-us/excel/functions/workday-intl-function) | `supported` | 2–4 | — | — | Returns the serial number of the date before or after a specified number of workdays using parameters to indicate which and how many days are weekend days | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`YEAR`](https://support.microsoft.com/en-us/excel/functions/year-function) | `supported` | 1 | — | — | Converts a serial number to a year | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |
| [`YEARFRAC`](https://support.microsoft.com/en-us/excel/functions/yearfrac-function) | `supported` | 2–3 | — | — | Returns the year fraction representing the number of whole days between start_date and end_date | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/date.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
