# VBA language coverage

> Companion to [language-dashboard.md](../../crates/teburu-vba/data/language-dashboard.md) and [language-inventory.json](../../crates/teburu-vba/data/language-inventory.json). Built from the Microsoft Learn VBA language reference (retrieved 2026-12-15; baseline pages updated 2024-02-01) plus repository ADR-0007/0018/0022. Statuses are repository-derived and not Excel-validated parity.

## Summary

The language inventory accounts for **118** entries across `feature`, `type`, `statement`, `operator`, and `option` kinds. Each entry records status, reason (for non-supported states), volatility, host dependency, ADR references, and notes. The dashboard renders per-category/status counts and per-entry links.

## Supported surface

- **Modules and declarations:** standard/class/document/form modules, `VB_*` attributes, `Dim`/`Private`/`Public`/`Global`/`Static`/`Const`, `Type` UDTs, `Enum`, fixed/dynamic/multi-dimensional arrays, `Option Explicit`, `Option Base 0/1`, `Option Compare Binary/Text` (Database follows deterministic Text with caveat), `Option Private Module`, module state persistence, and `#If`/`#Const` basic conditional compilation.
- **Procedures and OOP:** `Sub`, `Function`, `Property Get/Let/Set` (including parameterized and `Default` properties), `ByRef`/`ByVal`, `Optional` defaults/`IsMissing`, `ParamArray`, recursion, `Static` locals, class fields/methods/`Me`, `Class_Initialize`/`Class_Terminate`, object identity `Is`/`IsNot`, `TypeOf ... Is`, `New`, `With`, module-level `WithEvents` + `RaiseEvent`, `Implements` prefixed-method fallback.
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
| `Lock/Unlock file statements` | `conformance_pending` | Parsed as unsupported file statements; typed `vba.capability.file_unavailable`; VFS record locking not modelled. |
| `Decimal arithmetic` | `conformance_pending` | Base-10 storage/parse/conversion implemented; arithmetic currently promotes through `f64` (ADR-0022). |
| `Dim As New auto-instantiation` | `conformance_pending` | `As New` type refs parse; automatic instantiation semantics not implemented. |
| `WithEvents class-field/local variables` | `conformance_pending` | Only module-level `WithEvents` variables are sunk. |
| `Implements interfaces` | `conformance_pending` | Prefixed-method fallback works; full interface type identity is missing. |
| `Conditional compilation #If/#Const` | `conformance_pending` | Basic conditionals supported; full expression/definitions matrix partial. |
| `On Error GoTo -1` | `conformance_pending` | Partial: `On Error GoTo 0`/`Resume Next`/`GoTo label` work; distinct active-handler disable mode is not modelled and fails closed. |
| `DefInt/DefLng/DefBool type-declaration statements` | `conformance_pending` | Partial: legacy default-type statements are inventoried; explicit `As` type declarations are supported and default-type application remains partial. |

## Parser/lexer limits and diagnostics

Lexer/parser limits cover source bytes, token count, nesting depth, identifier/literal length, and AST node count. Errors carry spans and stable codes (`vba.lex.*`, `vba.parse.*`, `vba.compile.*`). Symbol analysis provides `Option Explicit` undeclared-identifier diagnostics, duplicate/ambiguous procedure diagnostics, and static sandbox denial diagnostics. See [diagnostics.md](diagnostics.md).

## Tests

- Language/parser/interpreter tests: `crates/teburu-vba/tests/vba_language.rs`, `runtime_smoke.rs`, `vba_events.rs`, `vba_resume.rs`, `vba_security.rs`, `vba_capabilities.rs`.
- Coverage validation/freshness and completeness audit: `crates/teburu-vba/tests/vba_coverage.rs`; see [coverage-audit.md](coverage-audit.md) for the M10-46 100% accounting audit (118 language entries, 0 `not_started`).
- Pseudo-fuzz safety tests generate random sources/expressions and assert no panics.
