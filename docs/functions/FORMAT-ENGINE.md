# Number-format engine (`teburu_calc::format`)

`teburu-calc` owns one shared Excel format-code engine used by text coercion and
the formatting functions (`TEXT`, `DOLLAR`, `FIXED`, `VALUE`/`NUMBERVALUE` text
parsing, and `FORMATNUMBER` code validation). It is deterministic,
injected-locale/date-system aware, and does not read host locale, clock, or
environment state. `Locale` provides the `en-US`/`de-DE`/`fr-FR`/`es-ES`/`ja-JP`
matrix for separators, currency symbols, month/weekday names, and numeric date
order; custom locales default to English names.

## API

```rust
pub fn format_number_code(
    value: f64,
    code: &str,
    locale: &Locale,
    date_system: DateSystem,
) -> Result<String, FormatError>;

pub fn format_value_code(
    value: &Value,
    code: &str,
    locale: &Locale,
    date_system: DateSystem,
) -> Result<String, FormatError>;

pub fn format_text_code(code: &str, text: &str, locale: &Locale) -> String;
pub fn is_date_format(code: &str) -> bool;
```

`FormatError::excel_error()` maps engine errors to the worksheet-facing error
(`#VALUE!`, or `#NUM!` for non-finite input). Functions must not panic on
malformed codes.

## Grammar scope

- Up to four `;` sections: positive/zero, negative, zero, text.
- Conditions in brackets: `[>100]`, `[>=100]`, `[<0]`, `[<=0]`, `[=0]`,
  `[<>0]`. Conditioned sections are matched in order; the first unconditioned
  section is the fallback.
- Digit placeholders `0`, `#`, `?`; `.` decimal; `,` grouping and trailing
  scaling (each trailing comma divides by 1000; commas after decimals scale too).
- Percent `%` (multiplies by 100 per token and prints `%`).
- Scientific `E+`/`E-` with placeholder-width exponent padding.
- Simple fractions: `# ?/?`, `# ??/??`, fixed denominators, whole+fraction;
  denominator search is deterministic and fractions are reduced when the
  denominator is not fixed.
- Date/time: `y/yy/yyyy`, `m/mm/mmm/mmmm/mmmmm`, `d/dd/ddd/dddd`, `h/hh`,
  `n/nn`, `s/ss`, `AM/PM`, `A/P`, elapsed `[h]`/`[m]`/`[s]`. `m` is a minute
  after an hour token or before a second token; otherwise it is a month.
- Currency/locale tokens: `$`, `€`, `£`, `¥`; `[$€-407]` emits the symbol;
  `[$-409]` is accepted and ignored. `_x` emits one space; `*x` emits one fill
  character (no column width in formula results). `\x` escapes; `"..."` quotes.
- Colors (`[Red]`, `[Color10]`), `DBNum*`, and unknown bracket metadata are
  accepted and ignored for text output.
- `General` renders the existing 15-significant-digit General path;
  `@` substitutes text in the text section.

## Section/sign rules

- One section: negatives are formatted from their magnitude and receive an
  automatic leading minus.
- Explicit negative/conditioned sections format the magnitude; the section text
  (parentheses, minus, red, etc.) controls the sign.
- Three/four sections select positive, negative, zero, and text respectively.
- A text value uses the fourth section when present, otherwise the section that
  contains `@`; with no `@` the text is unchanged.

## Dates and serials

`y` uses four digits; `yy` two; `yyyy` four. Serial `60` in the 1900 system
renders as the fictional `1900-02-29`; serial `0` renders as the Excel day-zero
`1900-01-00`. Negative/out-of-range serials return
`FormatError::DateOutOfRange` (functions map to `#VALUE!`). Month and weekday
names come from the injected locale matrix (short width 3, long width 4,
narrow width 5); full CLDR variations remain out of scope (`LOCALE-001`).

## Precision

Fixed-decimal output uses deterministic Rust formatting after a 15-significant-
digit display cleanup so ties such as `2.675 → 2.68` behave like the decimal
literal users see. Excel's internal pre-display precision cleanup is not
emulated globally; see `PARITY-NOTES.md` (`FMT-001`, `FMT-002`).

## Unsupported/approximate (typed/fallback behavior)

| Token/feature | Behavior |
|---|---|
| `*x` fill | Emits one `x` (no column width available). |
| `_x` spacing | Emits one space regardless of `x` width. |
| Full CLDR month/weekday variants/locale calendar | Documented five-locale names only; custom locales use English; non-Gregorian calendars unsupported. |
| `DBNum` digit substitution | Ignored. |
| Condition with no matching section | Empty string (no fabricated value). |
| Negative/out-of-range date serial | `FormatError::DateOutOfRange` → `#VALUE!`. |
| Malformed quote/bracket/section count | Typed `FormatError` → `#VALUE!`. |

## Golden tests

Engine tests live in `crates/teburu-calc/src/format.rs` (sections, conditions,
decimals, grouping/scaling, percentages, scientific, fractions, literals,
dates/serials, elapsed, locale separators, malformed codes). Formula-level tests
live in `crates/teburu-functions/tests/functions_wave.rs`. All expected values are
hand-authored from Microsoft documentation and date-system invariants.
