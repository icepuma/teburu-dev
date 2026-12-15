# VBA runtime-library coverage

> Companion to [runtime-library-dashboard.md](runtime-library-dashboard.md) and [runtime-library-inventory.json](runtime-library-inventory.json). Source baseline: Microsoft Learn VBA Functions index and Format function page (retrieved 2026-12-15; page `updated_at` 2024-02-01T20:12:00Z), plus repository ADR-0007/0009/0014/0022.

## Summary

The inventory accounts for **169** runtime/baseline entries: all **167** runtime builtins handled by `crates/teburu-vba/src/stdlib.rs` plus baseline notes (`Erl` not started; `InStrRev` has no `InStrRevB` in the Microsoft VBA baseline). `teburu_vba::coverage::validate_embedded_inventories()` fails if any builtin is absent or any `supported` function entry is unknown to the runtime. The dashboard lists counts by status/family and links every entry to its source, inventory JSON, and detail notes.

Non-supported states are explicit:

- **`input_or_capability_request`** — host-mediated capabilities: `MsgBox`, `InputBox`, `DoEvents`, `Beep`, `Wait`, `Environ`, `WEBSERVICE`, `Clipboard`, and all VFS-backed file functions/statements. Default hosts deny; `SandboxHost`/`FixedHost` provide deterministic mocks.
- **`sandbox_blocked_by_adr`** — `Shell`, arbitrary `CreateObject`/`GetObject`, registry (`SaveSetting`/`GetSetting`/`DeleteSetting`/`GetAllSettings`), UI automation (`SendKeys`/`AppActivate`), OS/IME platform calls (`IMEStatus`/`MacID`/`MacScript`) with precise typed denial codes.
- **`not_started`** — explicitly typed `vba.runtime.function_not_implemented`: `CallByName`, `FileAttr`, `Loc`, `Spc`, `Tab`, plus baseline `Erl`.
- **`conformance_pending`** — `SetAttr` returns typed `vba.capability.file_attributes_unsupported` (VFS attributes unmodelled).
- **`supported`** — deterministic, tested implementations including conversion/type/info, strings and `*B` variants, Format family, math, financial, date/time, RNG, control/misc functions, `Command`, and `Error`.

## Gap closure delivered (M10-38)

### `Format` / `FormatNumber` / `FormatPercent` / `FormatCurrency` / `FormatDateTime`

- Named formats: `General Number`/`General`, `Fixed`, `Standard`, `Percent`, `Currency`, `Scientific`, `Yes/No`, `True/False`, `On/Off`, `General Date`, `Long/Medium/Short Date`, `Long/Medium/Short Time`.
- User-defined numeric patterns: `0`, `#`, `?` (space for insignificant digits), `.`, `,` grouping and trailing scaling commas, `%`, `E+`/`E-`/`e+`/`e-` scientific, four sections (positive; negative; zero; Null), literal/quote/backslash escapes, currency/locale bracket tags (`[$$-409]`, `[$€-407]`), color tags (`[Red]`, `[Color10]`) ignored for plain text, conditional sections (`[>=100]`, `[<0]`, `[=0]`, `[<>0]`, etc. with first-match selection), and literal-only sections.
- String patterns: `@`, `&`, `<` lowercase, `>` uppercase, `!` left-to-right fill, right-to-left default fill, two string sections.
- Date/time symbols: `d/dd/ddd/dddd/ddddd/dddddd`, `m/mm/mmm/mmmm` (month vs minute context), `y` day-of-year, `yy`/`yyyy`, `w`/`ww`, `q`, `h`/`hh` (12h with AM/PM, 24h otherwise), `n`/`nn`, `s`/`ss`, `AM/PM`, `am/pm`, `A/P`, `a/p`, `AMPM`, `c`, `t`, locale separators, and `firstdayofweek`/`firstweekofyear` arguments.
- Locale injection through `HostServices`: month/weekday names (English/fr/de/es/ja defaults plus overridable methods), decimal/thousands/date/time separators, currency symbol, short/long date and time patterns. No host process locale is read.
- Explicit typed failures (`vba.runtime.unsupported_format`) for unsupported patterns: `DBNum` tags, elapsed-time `[h]` tags, fill `*`/space `_` alignment directives, unknown bracket tags, unbalanced quotes/brackets, >4 numeric sections, >2 string sections, and unmatched conditional formats. `FormatNumber`/`FormatPercent`/`FormatCurrency` validate digit/option arguments; `FormatDateTime` validates format `0..=4`.

### Byte-string `*B` functions and deterministic code-page policy

- `LenB`, `LeftB`, `RightB`, `MidB`, `InStrB`, `AscB`, `ChrB` operate on encoded bytes in an **injected host code page** (`HostServices::code_page`, default UTF-8 `65001`; `FixedHost::with_code_page`/`SandboxHost::with_code_page` for tests/embedders). No ambient system ANSI code page is used.
- Default UTF-8 mode splits bytes safely: decoding a split multi-byte sequence yields U+FFFD, never a panic. `InStrB` returns byte offsets; `ChrB` maps bytes to Unicode code points in UTF-8 mode and decodes bytes through the legacy code page otherwise.
- `StrConv` supports `vbUpperCase=1`, `vbLowerCase=2`, `vbProperCase=3`, `vbUnicode=64` (byte-preserving 0..255 chars decoded through the injected code page) and `vbFromUnicode=128` (encode through injected code page and return byte-preserving chars). Unsupported wide/narrow/kana flags (4/8/16/32) fail typed VBA error 5; unrepresentable text or invalid code pages fail typed VBA error 5.
- `InStrRev` is character-based; the baseline has no `InStrRevB` variant (recorded in inventory notes).

### Other edges

- Financial functions validate domain/overflow/non-convergence and bounds (`DDB` integer periods, `IPmt`/`PPmt` period bounds, `IRR` sign-change/convergence, `MIRR` flow signs, `NPV` rate `-1`, `SLN` zero life, `SYD` period range).
- Dates normalize two-digit years (`0..29 -> 2000..2029`, `30..99 -> 1930..1999`), month/day overflow (`DateSerial(2020,13,1)`, day 0), month clamping for `DateAdd`, interval validation, injected clock unavailability, and deterministic weekday/week rules.
- Conversion edge cases cover banker's rounding, integer overflow error 6, type-mismatch error 13, `Val` prefixes/suffixes, `Hex`/`Oct` negatives, `VarType`/`TypeName`, `IsNumeric`, `IsDate`, `IsMissing`/`Optional`.
- Collections validate duplicate keys (error 457), missing keys (error 5), index removal, and default call indexing.
- `MsgBox`/`InputBox` route through message/input events and suspendable requests; `DoEvents`/`Beep`/`Wait` route through `CapabilityKind::HostControl` with `ExecutionEvent::HostControl` effects (`DefaultHost` allows `DoEvents`, denies `Beep`/`Wait`; `SandboxHost`/`FixedHost` acknowledge all three deterministically).
- `Environ` reads only the injected bounded map; `Command` returns a deterministic empty command line; `Error(n)` maps deterministic VBA error descriptions.

## Determinism, WASM, and tests

No clock, RNG, locale, filesystem, network, or environment access exists outside injected host services. All runtime tests run natively and under `wasm32-unknown-unknown` compilation. Coverage tests in `crates/teburu-vba/tests/vba_coverage.rs` enforce inventory/builtin consistency and dashboard freshness; `crates/teburu-vba/tests/vba_runtime_gaps.rs` exercises every Format category, code-page modes, host controls, sandbox denials, and edge semantics.

## CI gate suggestion (for xtask owner)

No `xtask` changes are made by this slice. Wire a coverage gate by invoking the crate's deterministic binary after compiling `teburu-vba`:

```sh
cargo run --locked --package teburu-vba --bin vba-inventory -- check
```

`check` validates all three embedded inventories (schema, source metadata/date/hash, duplicate names, statuses/reasons/ADRs, required object-model scope, runtime builtin consistency) and compares each checked-in Markdown dashboard byte-for-byte with deterministic render output. `render` regenerates dashboards; `summary` prints status JSON for dashboards/reports. The same checks are available through `teburu_vba::coverage::{validate_embedded_inventories, check_checked_in_dashboards}`.
