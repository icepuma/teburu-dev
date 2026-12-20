---
type: Function Family
title: "Lookup and reference"
description: "42 catalog entries in the Lookup and reference family: 37 supported, 5 capability-gated, 0 excluded by ADR."
tags: ["functions", "lookup"]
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
x-teburu-family: "lookup"
x-teburu-counts: { total: 42, supported: 37, capability_gated: 5, excluded_by_adr: 0 }
---

# Functions

42 catalog entries in the Lookup and reference family. 37 are `supported`, 5 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`ADDRESS`](https://support.microsoft.com/en-us/excel/functions/address-function) | `supported` | 2–5 | — | — | Returns a reference as text to a single cell in a worksheet | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`AREAS`](https://support.microsoft.com/en-us/excel/functions/areas-function) | `supported` | 1 | — | — | Returns the number of areas in a reference | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`CHOOSE`](https://support.microsoft.com/en-us/excel/functions/choose-function) | `supported` | 2+ | — | — | Chooses a value from a list of values | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`CHOOSECOLS`](https://support.microsoft.com/en-us/excel/functions/choosecols-function) | `supported` | 2+ | _xlfn. | — | Returns the specified columns from an array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`CHOOSEROWS`](https://support.microsoft.com/en-us/excel/functions/chooserows-function) | `supported` | 2+ | _xlfn. | — | Returns the specified rows from an array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`COLUMN`](https://support.microsoft.com/en-us/excel/functions/column-function) | `supported` | 0–1 | — | — | Returns the column number of a reference | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/math.rs) |
| [`COLUMNS`](https://support.microsoft.com/en-us/excel/functions/columns-function) | `supported` | 1 | — | — | Returns the number of columns in a reference | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/math.rs) |
| [`DROP`](https://support.microsoft.com/en-us/excel/functions/drop-function) | `supported` | 2–3 | _xlfn. | — | Excludes a specified number of rows or columns from the start or end of an array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`ENTITY`](https://support.microsoft.com/en-us/excel/functions/entity-function) | `capability_gated` | 1 | — | `linked-data` | Returns an entity with the display text and fields you specify | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |
| [`EXPAND`](https://support.microsoft.com/en-us/excel/functions/expand-function) | `supported` | 2–4 | _xlfn. | — | Expands or pads an array to specified row and column dimensions | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`FIELDVALUE`](https://support.microsoft.com/en-us/excel/functions/fieldvalue-function) | `capability_gated` | 2 | — | `linked-data` | Returns the value of a field from a linked data type or an entity | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |
| [`FILTER`](https://support.microsoft.com/en-us/excel/functions/filter-function) | `supported` | 2–3 | _xlfn._xlws. | — | Filters a range of data based on criteria you define | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`FORMULATEXT`](https://support.microsoft.com/en-us/excel/functions/formulatext-function) | `supported` | 1 | — | — | Returns the formula at the given reference as text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`GETPIVOTDATA`](https://support.microsoft.com/en-us/excel/functions/getpivotdata-function) | `capability_gated` | 2+ | — | `pivot` | Returns data stored in a PivotTable report | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |
| [`GROUPBY`](https://support.microsoft.com/en-us/excel/functions/groupby-function) | `supported` | 3–8 | _xlfn. | — | Helps a user group, aggregate, sort, and filter data based on the fields you specify | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/grouping.rs) |
| [`HLOOKUP`](https://support.microsoft.com/en-us/excel/functions/hlookup-function) | `supported` | 3–4 | — | — | Looks in the top row of an array and returns the value of the indicated cell | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`HSTACK`](https://support.microsoft.com/en-us/excel/functions/hstack-function) | `supported` | 1+ | _xlfn. | — | Appends arrays horizontally and in sequence to return a larger array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`HYPERLINK`](https://support.microsoft.com/en-us/excel/functions/hyperlink-function) | `supported` | 1–2 | — | — | Creates a shortcut or jump that opens a document stored on a network server, an intranet, or the Internet | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |
| [`IMAGE`](https://support.microsoft.com/en-us/excel/functions/image-function) | `capability_gated` | 1–5 | _xlfn. | `image` | Returns an image from a given source | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |
| [`INDEX`](https://support.microsoft.com/en-us/excel/functions/index-function) | `supported` | 2–4 | — | — | Uses an index to choose a value from a reference or array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`INDIRECT`](https://support.microsoft.com/en-us/excel/functions/indirect-function) · volatile | `supported` | 1–2 | — | — | Returns a reference indicated by a text value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`LOOKUP`](https://support.microsoft.com/en-us/excel/functions/lookup-function) | `supported` | 2–3 | — | — | Looks up values in a vector or array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`MATCH`](https://support.microsoft.com/en-us/excel/functions/match-function) | `supported` | 2–3 | — | — | Looks up values in a reference or array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`OFFSET`](https://support.microsoft.com/en-us/excel/functions/offset-function) · volatile | `supported` | 3–5 | — | — | Returns a reference offset from a given reference | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`PIVOTBY`](https://support.microsoft.com/en-us/excel/functions/pivotby-function) | `supported` | 4–11 | _xlfn. | — | Helps a user group, aggregate, sort, and filter data based on the row and column fields that you specify | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/grouping.rs) |
| [`ROW`](https://support.microsoft.com/en-us/excel/functions/row-function) | `supported` | 0–1 | — | — | Returns the row number of a reference | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/math.rs) |
| [`ROWS`](https://support.microsoft.com/en-us/excel/functions/rows-function) | `supported` | 1 | — | — | Returns the number of rows in a reference | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/math.rs) |
| [`RTD`](https://support.microsoft.com/en-us/excel/functions/rtd-function) | `capability_gated` | 3+ | — | `rtd` | Retrieves real-time data from a program that supports COM automation | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/capability_web.rs) |
| [`SORT`](https://support.microsoft.com/en-us/excel/functions/sort-function) | `supported` | 1–4 | _xlfn._xlws. | — | Sorts the contents of a range or array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`SORTBY`](https://support.microsoft.com/en-us/excel/functions/sortby-function) | `supported` | 2+ | _xlfn._xlws. | — | Sorts the contents of a range or array based on the values in a corresponding range or array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`TAKE`](https://support.microsoft.com/en-us/excel/functions/take-function) | `supported` | 2–3 | _xlfn. | — | Returns a specified number of contiguous rows or columns from the start or end of an array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`TOCOL`](https://support.microsoft.com/en-us/excel/functions/tocol-function) | `supported` | 1–3 | _xlfn. | — | Returns the array in a single column | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`TOROW`](https://support.microsoft.com/en-us/excel/functions/torow-function) | `supported` | 1–3 | _xlfn. | — | Returns the array in a single row | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`TRANSPOSE`](https://support.microsoft.com/en-us/excel/functions/transpose-function) | `supported` | 1 | — | — | Returns the transpose of an array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`TRIMRANGE`](https://support.microsoft.com/en-us/excel/functions/trimrange-function) | `supported` | 1–3 | — | — | Scans in from the edges of a range or array until it finds a non-blank cell (or value), it then excludes those blank rows or columns | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/grouping.rs) |
| [`UNIQUE`](https://support.microsoft.com/en-us/excel/functions/unique-function) | `supported` | 1–3 | _xlfn._xlws. | — | Returns a list of unique values in a list or range | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`VLOOKUP`](https://support.microsoft.com/en-us/excel/functions/vlookup-function) | `supported` | 3–4 | — | — | Looks in the first column of an array and moves across the row to return the value of a cell | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`VSTACK`](https://support.microsoft.com/en-us/excel/functions/vstack-function) | `supported` | 1+ | _xlfn. | — | Appends arrays vertically and in sequence to return a larger array | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`WRAPCOLS`](https://support.microsoft.com/en-us/excel/functions/wrapcols-function) | `supported` | 2–3 | _xlfn. | — | Wraps the provided row or column of values by columns after a specified number of elements | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`WRAPROWS`](https://support.microsoft.com/en-us/excel/functions/wraprows-function) | `supported` | 2–3 | _xlfn. | — | Wraps the provided row or column of values by rows after a specified number of elements | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/array.rs) |
| [`XLOOKUP`](https://support.microsoft.com/en-us/excel/functions/xlookup-function) | `supported` | 3–6 | _xlfn. | — | Searches a range or an array, and returns an item corresponding to the first match it finds. If a match doesn't exist, then XLOOKUP can return the closest (approximate) match. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |
| [`XMATCH`](https://support.microsoft.com/en-us/excel/functions/xmatch-function) | `supported` | 2–4 | _xlfn. | — | Returns the relative position of an item in an array or range of cells. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/lookup.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
