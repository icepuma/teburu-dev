---
type: Function Family
title: "Text"
description: "50 catalog entries in the Text family: 48 supported, 2 capability-gated, 0 excluded by ADR."
tags: ["functions", "text"]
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
x-teburu-family: "text"
x-teburu-counts: { total: 50, supported: 48, capability_gated: 2, excluded_by_adr: 0 }
---

# Functions

50 catalog entries in the Text family. 48 are `supported`, 2 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`ARRAYTOTEXT`](https://support.microsoft.com/en-us/excel/functions/arraytotext-function) | `supported` | 1–2 | _xlfn. | — | Returns an array of text values from any specified range | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`ASC`](https://support.microsoft.com/en-us/excel/functions/asc-function) | `supported` | 1 | — | — | Changes full-width (double-byte) English letters or katakana within a character string to half-width (single-byte) characters | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`BAHTTEXT`](https://support.microsoft.com/en-us/excel/functions/bahttext-function) | `supported` | 1 | — | — | Converts a number to text, using the ß (baht) currency format | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`CHAR`](https://support.microsoft.com/en-us/excel/functions/char-function) | `supported` | 1 | — | — | Returns the character specified by the code number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`CLEAN`](https://support.microsoft.com/en-us/excel/functions/clean-function) | `supported` | 1 | — | — | Removes all nonprintable characters from text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`CODE`](https://support.microsoft.com/en-us/excel/functions/code-function) | `supported` | 1 | — | — | Returns a numeric code for the first character in a text string | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`CONCAT`](https://support.microsoft.com/en-us/excel/functions/concat-function) (alias: `CONCATENATE`) | `supported` | 1+ | _xlfn. | — | Combines the text from multiple ranges and/or strings, but it doesn't provide the delimiter or IgnoreEmpty arguments. | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`DBCS`](https://support.microsoft.com/en-us/excel/functions/dbcs-function) | `supported` | 1 | — | — | Changes half-width (single-byte) English letters or katakana within a character string to full-width (double-byte) characters | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`DETECTLANGUAGE`](https://support.microsoft.com/en-us/excel/functions/detectlanguage-function) | `capability_gated` | 1 | _xlfn. | `ai` | Identifies the language of a specified text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`DOLLAR`](https://support.microsoft.com/en-us/excel/functions/dollar-function) | `supported` | 1–2 | — | — | Converts a number to text, using the $ (dollar) currency format | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`EXACT`](https://support.microsoft.com/en-us/excel/functions/exact-function) | `supported` | 2 | — | — | Checks to see if two text values are identical | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`FIND`](https://support.microsoft.com/en-us/topic/c7912941-af2a-4bdf-a553-d0d89b0a0628) | `supported` | 2–3 | — | — | Finds one text value within another (case-sensitive) | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`FINDB`](https://support.microsoft.com/en-us/topic/c7912941-af2a-4bdf-a553-d0d89b0a0628) | `supported` | 2–3 | — | — | Finds one text value within another (case-sensitive) | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`FIXED`](https://support.microsoft.com/en-us/excel/functions/fixed-function) | `supported` | 1–3 | — | — | Formats a number as text with a fixed number of decimals | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`FORMATNUMBER`](https://support.microsoft.com/en-us/excel/functions/formatnumber-function) | `supported` | 1–2 | _xlfn. | — | Returns a value with the number format you specify | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`JIS`](https://support.microsoft.com/en-us/excel/functions/jis-function) | `supported` | 1 | — | — | Changes half-width (single-byte) characters within a string to full-width (double-byte) characters | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`LEFT`](https://support.microsoft.com/en-us/excel/functions/left-function) | `supported` | 1–2 | — | — | Returns the leftmost characters from a text value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`LEFTB`](https://support.microsoft.com/en-us/excel/functions/left-function) | `supported` | 1–2 | — | — | Returns the leftmost characters from a text value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`LEN`](https://support.microsoft.com/en-us/excel/functions/len-function) | `supported` | 1 | — | — | Returns the number of characters in a text string | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`LENB`](https://support.microsoft.com/en-us/excel/functions/len-function) | `supported` | 1 | — | — | Returns the number of characters in a text string | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`LOWER`](https://support.microsoft.com/en-us/excel/functions/lower-function) | `supported` | 1 | — | — | Converts text to lowercase | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`MID`](https://support.microsoft.com/en-us/excel/functions/mid-function) | `supported` | 3 | — | — | Returns a specific number of characters from a text string starting at the position you specify | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`MIDB`](https://support.microsoft.com/en-us/excel/functions/mid-function) | `supported` | 3 | — | — | Returns a specific number of characters from a text string starting at the position you specify | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`NUMBERVALUE`](https://support.microsoft.com/en-us/excel/functions/numbervalue-function) | `supported` | 1–3 | — | — | Converts text to number in a locale-independent manner | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`PHONETIC`](https://support.microsoft.com/en-us/excel/functions/phonetic-function) | `supported` | 1 | — | — | Extracts the phonetic (furigana) characters from a text string | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`PROPER`](https://support.microsoft.com/en-us/excel/functions/proper-function) | `supported` | 1 | — | — | Capitalizes the first letter in each word of a text value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`REGEXEXTRACT`](https://support.microsoft.com/en-us/excel/functions/regexextract-function) | `supported` | 2–4 | _xlfn. | — | Extracts strings within the provided text that matches the pattern | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`REGEXREPLACE`](https://support.microsoft.com/en-us/excel/functions/regexreplace-function) | `supported` | 3–5 | _xlfn. | — | Replaces strings within the provided text that matches the pattern with replacement | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`REGEXTEST`](https://support.microsoft.com/en-us/excel/functions/regextest-function) | `supported` | 2–3 | _xlfn. | — | Determines whether any part of text matches the pattern | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`REPLACE`](https://support.microsoft.com/en-us/excel/functions/replace-function) | `supported` | 4 | — | — | Replaces characters within text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`REPLACEB`](https://support.microsoft.com/en-us/excel/functions/replace-function) | `supported` | 4 | — | — | Replaces characters within text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`REPT`](https://support.microsoft.com/en-us/excel/functions/rept-function) | `supported` | 2 | — | — | Repeats text a given number of times | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`RIGHT`](https://support.microsoft.com/en-us/excel/functions/right-function) | `supported` | 1–2 | — | — | Returns the rightmost characters from a text value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`RIGHTB`](https://support.microsoft.com/en-us/excel/functions/right-function) | `supported` | 1–2 | — | — | Returns the rightmost characters from a text value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`SEARCH`](https://support.microsoft.com/en-us/excel/functions/search-function) | `supported` | 2–3 | — | — | Finds one text value within another (not case-sensitive) | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`SEARCHB`](https://support.microsoft.com/en-us/excel/functions/search-function) | `supported` | 2–3 | — | — | Finds one text value within another (not case-sensitive) | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`SUBSTITUTE`](https://support.microsoft.com/en-us/excel/functions/substitute-function) | `supported` | 3–4 | — | — | Substitutes new text for old text in a text string | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`T`](https://support.microsoft.com/en-us/excel/functions/t-function) | `supported` | 1 | — | — | Converts its arguments to text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`TEXT`](https://support.microsoft.com/en-us/excel/functions/text-function) | `supported` | 2 | — | — | Formats a number and converts it to text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`TEXTAFTER`](https://support.microsoft.com/en-us/excel/functions/textafter-function) | `supported` | 2–6 | _xlfn. | — | Returns text that occurs after given character or string | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`TEXTBEFORE`](https://support.microsoft.com/en-us/excel/functions/textbefore-function) | `supported` | 2–6 | _xlfn. | — | Returns text that occurs before a given character or string | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`TEXTJOIN`](https://support.microsoft.com/en-us/excel/functions/textjoin-function) | `supported` | 3+ | _xlfn. | — | Combines the text from multiple ranges and/or strings | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`TEXTSPLIT`](https://support.microsoft.com/en-us/excel/functions/textsplit-function) | `supported` | 2–6 | _xlfn. | — | Splits text strings by using column and row delimiters | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`TRANSLATE`](https://support.microsoft.com/en-us/excel/functions/translate-function) | `capability_gated` | 1–3 | — | `transform` | Translates a text from one language to another | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`TRIM`](https://support.microsoft.com/en-us/excel/functions/trim-function) | `supported` | 1 | — | — | Removes spaces from text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`UNICHAR`](https://support.microsoft.com/en-us/excel/functions/unichar-function) | `supported` | 1 | — | — | Returns the Unicode character that is references by the given numeric value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`UNICODE`](https://support.microsoft.com/en-us/excel/functions/unicode-function) | `supported` | 1 | — | — | Returns the number (code point) that corresponds to the first character of the text | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`UPPER`](https://support.microsoft.com/en-us/excel/functions/upper-function) | `supported` | 1 | — | — | Converts text to uppercase | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`VALUE`](https://support.microsoft.com/en-us/excel/functions/value-function) | `supported` | 1 | — | — | Converts a text argument to a number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |
| [`VALUETOTEXT`](https://support.microsoft.com/en-us/excel/functions/valuetotext-function) | `supported` | 1–2 | _xlfn. | — | Returns text from any specified value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/text.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
