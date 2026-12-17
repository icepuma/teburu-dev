# ADR-0022: VBA language and runtime-library semantics

- **Status:** Accepted
- **Date:** 2026-12-15
- **Deciders:** Teburu project owner (@icepuma), VBA runtime review
- **Related:** [ADR-0005](0005-targets-and-determinism.md) · [ADR-0007](0007-vba-sandbox-and-coverage.md) · [ADR-0018](0018-vba-resumable-interpreter.md) · [UNVERIFIED-PARITY.md](../UNVERIFIED-PARITY.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-09`, `M10-11`–`M10-18`, `M10-33`

## Implementation update

The original numeric policy below describes the initial implementation.
The [Decimal tests](../../crates/teburu-vba/tests/vba_runtime_gaps.rs) now
check base-10 arithmetic and comparisons for Decimal operands with integers,
Currency or Decimal. Fixed decimal digits retain wide products and aligned sums until rounding. This includes division. Float mixtures and powers still
use floating point. See [language coverage](../vba/language-coverage.md)
for the remaining precision limits.

## Context

VBA has many documented-but-subtle rules (integer widths/overflow, banker's rounding, `Option Compare`, OLE dates, `Err`/`CVErr`, `Variant`/`Empty`/`Null`/`Nothing`, `ByRef` copy-out, locale-dependent formatting) and some behaviors that are only fully pinned down by real Excel VBA. The interpreter must be deterministic across native/WASM, safe on untrusted input, and explicit about what remains unverified.

## Decision

1. **Integer and conversion rules.** `Byte`, 16-bit `Integer`, 32-bit `Long`, and 64-bit `LongLong`/`LongPtr` use checked arithmetic at the promoted result type; overflow raises catchable VBA error 6 rather than wrapping. Conversions to integer types use banker's rounding (`round_ties_even`). `/` and `^` produce `Double`; `Single` arithmetic uses `f32`, `Double` uses `f64`. `Currency` stores four fixed decimal places in `i64`. `Decimal` stores base-10 coefficient/scale for parse/store/conversion, while arithmetic currently converts through `f64` (documented limitation).
2. **Boolean/Null/Empty/Error semantics.** `Variant` carries `Empty`, `Null`, `Bool`, numeric/string/date/Currency/Decimal, `Error` (`CVErr`), arrays, UDTs, and objects (`Nothing`). Three-valued logic and `Null` propagation follow documented VBA rules; `Error` values stay data for `IsError`/`TypeName`/`VarType`/`CVar`/comparison and raise type-mismatch (error 13) when used in arithmetic/non-error conversions.
3. **Strings and `Option Compare`.** `Option Compare Binary` compares by deterministic scalar/UTF-8 order; `Option Compare Text` compares Unicode lowercase forms. Character functions operate on Unicode scalar/UTF-16 units as documented; `*B` variants operate deterministically on UTF-8 bytes (splitting multi-byte sequences yields U+FFFD rather than panicking), not system ANSI code pages. Locale-sensitive collation is not read from the host.
4. **Arrays and UDTs.** Fixed/dynamic single- and multi-dimensional arrays honor `Option Base` (0/1), `LBound`/`UBound`, and `ReDim Preserve` (only trailing dimension may resize, matching VBA rules); out-of-range produces error 9. UDTs are named field records with copy semantics in the interpreter.
5. **Procedures, classes, and errors.** `ByRef` aliases/copies out on return, `ByVal` copies in, `Optional` defaults and `IsMissing`, `ParamArray`, recursion, `Static` locals/module state within a session, `Property Get/Let/Set` (including parameterized/default), class fields/methods/`Me`/`Class_Initialize`/`Class_Terminate`, `With`, and `GoTo`/`GoSub`/`Return` follow documented semantics. `Err` exposes `Number`/`Description`/`Source`/`Raise`/`Clear`; `On Error Resume Next`/`GoTo`/`0` and `Resume` variants propagate context-aware errors; `CVErr` values map to Excel error numbers (`2007` `#DIV/0!`, `2015` `#VALUE!`, `2023` `#REF!`, `2029` `#NAME?`, `2036` `#NUM!`, `2042` `#N/A`, `2045` `#GETTING_DATA`).
6. **Dates, clock, RNG, locale.** VBA `Date` is an OLE Automation day count with epoch **1899-12-30**, pure Gregorian civil range `0100-01-01..9999-12-31`, independent of workbook 1900/1904 systems. `DateSerial` normalizes month/day overflow and applies the two-digit year rule (`0..29 -> 2000..2029`, `30..99 -> 1930..1999`). Clock/RNG/locale/environment are injected through `HostServices`; missing clock returns `vba.capability.clock_unavailable`; `Rnd` uses deterministic in-house SplitMix64 (not Excel's historical generator); formatting defaults to deterministic invariant/en-US patterns.
7. **Runtime library scope.** The current slice implements conversion/type/info, strings, common `Format` patterns, math, financial, date/time, and misc functions with typed errors for unsupported patterns/modes (e.g. `vba.runtime.unsupported_format`) rather than silently wrong output. `DDB` requires integer periods; `DateDiff`/`DatePart`/`WeekdayName` week rules are deterministic approximations. Full format/edge-semantics gaps remain tracked for M10-38.
8. **Sandbox capability errors.** `MsgBox`/`InputBox`/`Environ` use injected host services or surface typed capability/pending-request errors; file statements/functions return typed `vba.capability.file_unavailable` until the VFS bridge lands. OS-specific calls are denied statically and at runtime. No ambient I/O/clock/RNG/locale.
9. **Parity tracking.** Every ambiguity/approximation above (Decimal arithmetic, mixed-type promotion, `Like` details, string-number comparisons, date display/regional week rules, `*B` byte semantics, `Rnd` algorithm, `Format` subset, `Class_Terminate` reference-scan behavior, deferred events/capability suspension) is recorded in `UNVERIFIED-PARITY.md` and awaits real Excel/VBA acceptance via `docs/EXCEL-ACCEPTANCE.md`. Synthetic fixtures in `crates/teburu-vba/tests/vba_language.rs` are the current evidence.

## Consequences

- Interpreter/runtime behavior is deterministic, WASM-compatible, and independent of host locale/clock/RNG.
- Future fixes for parity can be made behind documented tests without changing the AST/interpreter architecture.
- `Decimal` arithmetic, full `Format*` inventory closure, `Dim As New` auto-instantiation, event sinking, and in-flight checkpoint suspension remain explicit follow-up work rather than silent assumptions.
