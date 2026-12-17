# VBA language coverage

> Companion to [language-dashboard.md](../../crates/teburu-vba/data/language-dashboard.md) and [language-inventory.json](../../crates/teburu-vba/data/language-inventory.json). Built from the Microsoft Learn VBA language reference (retrieved 2026-12-15; baseline pages updated 2024-02-01) plus repository ADR-0007/0018/0022. Statuses are repository-derived and not Excel-validated parity.

## Summary

The language inventory accounts for **118** entries across `feature`, `type`, `statement`, `operator`, and `option` kinds. Each entry records status, reason (for non-supported states), volatility, host dependency, ADR references, and notes. The dashboard renders per-category/status counts and per-entry links.

## Supported surface

- `parse_project_modules` and `Program::from_project` use the same project
  constants. For example, set `mode = 2 : tag = "r:7"` with
  `VbaProjectBuilder::with_constants`. A module can override `mode` with
  `#Const mode = 0`. Other modules still see 2. A standalone module has no
  project arguments. The sandbox defines VBA6 and VBA7 as true and Win32,
  Win64 and Mac as false.
- `#If` and `#ElseIf` require `Then`. The interpreter evaluates only eligible
  branches. The expression limit is 32 nested parentheses or the configured
  lower limit. The source byte budget also limits cumulative text expansion.
- `Like` accepts patterns up to 65,536 bytes. For patterns containing `*`,
  the product of text and pattern byte lengths cannot exceed 16,777,216.
  Exceeding these bounds raises VBA error 7 at runtime.

- `On Error GoTo -1` clears the active error and the saved Resume location. The configured handler stays enabled. `On Error GoTo 0` disables the handler.
- `DefInt`, `DefLng` and `DefBool` apply to declared and implicit names, parameters and function results. Type suffixes and explicit types take precedence.

- **Modules and declarations:** standard/class/document/form modules, `VB_*` attributes, `Dim`/`Private`/`Public`/`Global`/`Static`/`Const`, `Type` UDTs, `Enum`, fixed/dynamic/multi-dimensional arrays, `Option Explicit`, `Option Base 0/1`, `Option Compare Binary/Text` (Database follows deterministic Text with caveat), `Option Private Module`, module state persistence, and `#If`/`#Const` basic conditional compilation.
- **Procedures and OOP:** `Sub`, `Function`, `Property Get/Let/Set` (including parameterized and `Default` properties), `ByRef`/`ByVal`, `Optional` defaults/`IsMissing`, `ParamArray`, recursion, `Static` locals, class fields/methods/`Me`, `Class_Initialize`/`Class_Terminate`, object identity `Is`/`IsNot`, `TypeOf ... Is`, `New`, `With`, lazy `As New`, module and class-field `WithEvents` + `RaiseEvent`, `Implements` prefixed-method fallback.
- **Statements:** `Let`/`Set`/`Call`, `If`, `Select Case`, `For Next`, `For Each`, `Do Loop`, `While Wend`, `With`, `Exit`, `GoTo`, `GoSub`/`Return`, labels/line numbers, `On Error Resume Next`/`GoTo`/`0`, `Resume` variants, `Stop`, `End`, `Error`, `RaiseEvent`, `Load`/`Unload`/`Hide`/`Show`, VFS-backed `Open`/`Close`/`Print #`/`Write #`/`Input #`/`Line Input #`/`Get`/`Put`/`Seek`/`Kill`/`MkDir`/`RmDir`/`ChDir`/`ChDrive`/`FileCopy`/`Name`/`Reset`.
- **Operators:** arithmetic `+ - * / \ Mod ^`, concatenation `&`, comparison `= <> < <= > >= Like`, object identity `Is`/`IsNot`, logical/bitwise `Not And Or Xor Eqv Imp`, short-circuit `AndAlso`/`OrElse` extension, `TypeOf ... Is`, `New`.
- **Types/errors:** `Boolean`, `Byte`, `Integer`, `Long`, `LongLong`, `LongPtr`, `Single`, `Double`, `Currency`, `Decimal` storage/parse/coercion, `Date` (OLE serial epoch 1899-12-30, Gregorian 0100–9999), `String`, `Variant`/`Empty`/`Null`/`Nothing`/`Error(CVErr)`, `Object`, `Collection`, arrays/UDTs with deterministic defaults and catchable error numbers.
- **Runtime safety:** fuel/step/call-depth/array/string/object limits; deterministic diagnostics for malformed/unsupported syntax; bounded expression recursion; no panics on untrusted source.

## Sandbox-blocked or partial language entries

| Entry | Status | Notes |
|---|---|---|
| `Declare (Win32/DLL external calls)` | `sandbox_blocked_by_adr` | Parsed and denied statically and at runtime (`vba.sandbox.declare_blocked`); no native FFI. |
| `SaveSetting/DeleteSetting registry statements` | `sandbox_blocked_by_adr` | Registry access denied (`vba.sandbox.registry_blocked`). |
| `SendKeys/AppActivate UI automation statements` | `sandbox_blocked_by_adr` | UI automation denied (`vba.sandbox.ui_automation_blocked`). |
| `Lock/Unlock file statements` | `supported` | Session-local byte, record and whole-file locks on open VBA file handles with matching unlock and automatic release on close. No operating system locks. |
| `Decimal arithmetic` | `supported` | Fixed-size decimal intermediates cover all 96-bit products and aligned sums. Round ties to even. Mixed floating-point operations use Double. |
| `Implements interfaces` | `supported` | Typed assignments and parameters check the class. Explicit interface variables and With blocks dispatch declared methods and properties to matching prefixed implementations, including private members. |

## Parser/lexer limits and diagnostics

Lexer/parser limits cover source bytes, token count, nesting depth, identifier/literal length, and AST node count. Errors carry spans and stable codes (`vba.lex.*`, `vba.parse.*`, `vba.compile.*`). Symbol analysis provides `Option Explicit` undeclared-identifier diagnostics, duplicate/ambiguous procedure diagnostics, and static sandbox denial diagnostics. See [diagnostics.md](diagnostics.md).

## Tests

- Language/parser/interpreter tests: `crates/teburu-vba/tests/vba_language.rs`, `runtime_smoke.rs`, `vba_events.rs`, `vba_resume.rs`, `vba_security.rs`, `vba_capabilities.rs`.
- Coverage validation/freshness and completeness audit: `crates/teburu-vba/tests/vba_coverage.rs`; see [coverage-audit.md](coverage-audit.md) for the M10-46 100% accounting audit (118 language entries, 0 `not_started`).
- Pseudo-fuzz safety tests generate random sources/expressions and assert no panics.
