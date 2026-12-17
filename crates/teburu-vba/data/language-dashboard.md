# VBA language coverage dashboard

> Generated deterministically from `crates/teburu-vba/data/language-inventory.json` (schema `teburu.vba.language-inventory.v1`). Do not edit by hand; regenerate with `cargo run -p teburu-vba --bin vba-inventory -- render`.
> Detailed coverage notes: [language-coverage.md](../../../docs/vba/language-coverage.md). JSON inventory: [language-inventory.json](language-inventory.json).

## Source baseline

- **Title:** Microsoft Learn VBA language reference (language reference index, functions/statements concepts, ICU/VBA semantics docs via ADR-0022)
- **Retrieved:** 2026-12-15
- **Baseline:** Microsoft Learn VBA language reference index and linked function/statement pages (page updated_at 2024-02-01T20:12:00Z); retrieved live 2026-12-15.
- **Source set SHA-256:** `ae6c20b9dcbed2c260ff9bde19c2188c0ed190fb7f2056ed7d6861832a4eb3c9`
- **Source URLs:**
  - <https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications>
  - <https://learn.microsoft.com/en-us/office/vba/language/reference/functions-visual-basic-for-applications>
  - <https://learn.microsoft.com/en-us/office/vba/language/reference/user-interface-help/format-function-visual-basic-for-applications>
- **Retrieval notes:** Live retrieval succeeded 2026-12-15 for the Microsoft Learn functions index, Format function page, and Excel object-model overview. Statement/operator/type entries are derived from the Microsoft VBA language reference scope and this repository ADR-0007/0018/0022; per-statement pages were not individually fetched, so status notes are repository-derived, not Excel-validated parity. source_set_sha256 hashes this canonical source manifest.

## Status totals

| Status | Count |
|---|---:|
| `supported` | 112 |
| `input_or_capability_request` | 3 |
| `sandbox_blocked_by_adr` | 3 |
| `not_started` | 0 |
| `conformance_pending` | 0 |
| **total** | **118** |

## Family / category counts

| Category | Total | supported | input_or_capability_request | sandbox_blocked_by_adr | not_started | conformance_pending | Detail |
|---|---:|---:|---:|---:|---:|---:|---|
| `arrays` | 1 | 1 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `classes` | 1 | 1 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `constants` | 1 | 1 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `declarations` | 1 | 1 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `errors` | 2 | 2 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `events` | 3 | 3 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `math` | 1 | 1 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `modules` | 2 | 2 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `operators` | 28 | 28 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `options` | 8 | 8 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `preprocessor` | 1 | 1 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `procedures` | 5 | 5 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `runtime` | 3 | 3 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `security` | 2 | 2 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `statements` | 34 | 28 | 3 | 3 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `syntax` | 1 | 1 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |
| `types` | 24 | 24 | 0 | 0 | 0 | 0 | [detail](../../../docs/vba/language-coverage.md) |

## Entries by family

### Family `arrays`

Entries: 1 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Arrays: fixed/dynamic/multi-dimensional, Option Base, ReDim Preserve, Erase | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Bounds, option base 0/1, trailing-dimension Preserve, error 9 behavior tested. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `classes`

Entries: 1 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Class modules, Me, Class_Initialize/Terminate | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Fields, methods, properties, default members, Me, lifecycle events; best-effort reference scan noted in ADR-0022. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `constants`

Entries: 1 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Intrinsic VBA constants (vb*) | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | String/type/MsgBox/Form/Compare/Tristate constants plus common Excel enum constants supported. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `declarations`

Entries: 1 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Dim As New auto-instantiation | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | First read creates a class or Collection instance for a local, module variable or class field. Set to Nothing permits creation on the next read. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/user-interface-help/dim-statement) |

### Family `errors`

Entries: 2 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Error handling On Error Resume Next/GoTo/0, Resume, Err, CVErr | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Resume Next/Retry/Label/0, Err properties/methods, catchable error numbers, handler reentrancy. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| On Error GoTo -1 | feature | `supported` | - | deterministic | - | - | - | Clear the active error and Resume location. Keep the configured handler enabled. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `events`

Entries: 3 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| WithEvents module-level event sinks | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Module variables bind to class instances on Set. Reassignment removes the prior binding. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| WithEvents class-field/local variables | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Each class instance has separate event bindings. Local, array and As New declarations with WithEvents are invalid. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/user-interface-help/dim-statement) |
| RaiseEvent custom events | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Class Public Event + RaiseEvent with sink ordering and depth limits. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `math`

Entries: 1 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Derived math functions (Sec/Cosec/Cot/...) | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Microsoft documents derived math as formulas in terms of built-in functions rather than separate runtime functions; built-in primitives are implemented. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `modules`

Entries: 2 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Standard/class/document/form modules | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Module header attributes, standard/class/document/form kinds, document code-name resolution supported. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Attributes (VB_Name, VB_Base, etc.) | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Attribute lines parsed and module metadata exposed. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `operators`

Entries: 28 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| TypeOf ... Is / New / object identity Is/IsNot | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Object/class/interface matching and Nothing identity tested. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| + | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Addition and string coercion rules. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| - | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Subtraction and unary negation. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| * | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Multiplication. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| / | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Floating-point division producing Double; division by zero error 11. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| \ | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Integer division with banker rounding/overflow checks. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Mod | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Integer remainder with VBA sign rules. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| ^ | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Exponentiation producing Double. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| & | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | String concatenation with Null propagation. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| = | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Equality/assignment with type ordering and Null propagation. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| <> | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Inequality with Null propagation. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| < | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Less-than comparison. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| <= | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Less-than-or-equal comparison. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| > | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Greater-than comparison. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| >= | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Greater-than-or-equal comparison. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Like | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Pattern matching with Option Compare Text/Binary. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Is | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Object reference identity. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| IsNot | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Object reference identity negation. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Not | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Logical/bitwise complement with three-valued Null. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| And | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Eager logical/bitwise with Null semantics. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Or | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Eager logical/bitwise with Null semantics. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Xor | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Logical/bitwise exclusive-or. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Eqv | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Logical equivalence. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Imp | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Logical implication. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| AndAlso | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Short-circuit logical extension. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| OrElse | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Short-circuit logical extension. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| TypeOf ... Is | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Runtime object type test. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| New | operator | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Object instantiation expression. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `options`

Entries: 8 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Implicit/explicit variable typing and Option Explicit | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Option Explicit diagnostics and default Variant/dynamic typing supported. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Option Compare Binary/Text/Database | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Binary scalar order and Text Unicode lowercase; Database mode follows Text deterministically with documented conformance caveat. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Option Explicit | option | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Require declared variables; diagnostics with spans. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Option Base 0/1 | option | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Array lower-bound default. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Option Compare Binary/Text | option | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | String comparison mode. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Option Private Module | option | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Module visibility from host. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Attribute declarations | option | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Module header metadata attributes. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| #Const / #If conditional compilation | option | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Basic conditional compilation support. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `preprocessor`

Entries: 1 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Conditional compilation #If/#Const | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Project constants and module overrides select branches in analysis and execution. Bounded VBA expressions include dates, Like, arithmetic, bitwise operations and comparisons. Platform constants use the sandbox profile. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/openspecs/microsoft_general_purpose_programming_languages/ms-vbal/efd3d84d-0d78-4456-882e-8422cf2938a5) |

### Family `procedures`

Entries: 5 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Procedures Sub/Function/Property Get/Let/Set | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Including parameterized/default properties, visibility, recursion, ByRef/ByVal copy-out. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Optional parameters and IsMissing | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Defaults, omission, IsMissing, and required-argument diagnostics tested. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| ParamArray variadic parameters | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Typed Variant array binding and copy semantics tested. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Implements interfaces | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Typed assignments and parameters check the class. Explicit interface variables and With blocks dispatch declared methods and properties to matching prefixed implementations, including private members. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Default member resolution and parameterized properties | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Default properties and indexed/default member dispatch across classes and host objects. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `runtime`

Entries: 3 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Resumable input/capability suspension | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | VbaSession pending requests, journal replay, snapshot/restore, cancellation/timeouts tested. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Fuel/step/call-depth/array/string/object limits | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Deterministic typed limit diagnostics; no panics on hostile inputs. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Deterministic injected clock/RNG/locale/host services | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | No ambient time, RNG, locale, filesystem, network, threads, or UI. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `security`

Entries: 2 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| No auto-run policy and read-only vbaProject.bin | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Macros run only via explicit host invocation/event triggers; project bytes are never modified. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Protected VBA project execution with host password | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | MS-OVBA DPB hash verification over project code page; wrong/missing password rejected without cracking. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `statements`

Entries: 34 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Dim | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Local/static variable declarations with types, arrays, initializers. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Private/Public/Global declarations | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Module-level visibility and globals with persistence. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Static | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Persistent procedure-static locals. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Const | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Compile-time constant declarations. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| ReDim | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Dynamic array allocation and ReDim Preserve. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Erase | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Array reset/clear. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Let | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Value assignment including default member assignment. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Set | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Object reference assignment including Nothing/default member set. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Call | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Call statement and bare procedure invocation forms. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| If ... Then ... ElseIf ... Else ... End If | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Block and single-line If. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Select Case | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Multi-pattern Case clauses including ranges/comparisons. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| For ... Next | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Numeric For loops with Step and Exit For. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| For Each ... Next | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Collection/array/host-collection iteration. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Do ... Loop | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Pre/post-condition While/Until loops and Exit Do. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| While ... Wend | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Legacy While loop. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| With ... End With | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Object context blocks with nested With. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Exit Sub/Function/Property/For/Do | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Early exits with loop cleanup. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| GoTo | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Label and line-number jumps. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| GoSub ... Return | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Bounded subroutine jumps with return stack. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| On Error | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Resume Next, GoTo label/0, and handler modes. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Resume | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Resume, Resume Next, Resume label, Resume 0. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Stop | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Execution halt returning Empty for function. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| End | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Terminate execution. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Error statement | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Raise VBA runtime error by number. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| RaiseEvent | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Raise declared class event to WithEvents sinks. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Load/Unload/Hide/Show UserForm | statement | `input_or_capability_request` | capability | deterministic / form | form_show | ADR-0014 | - | Synthetic designer forms via capability bridge. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Print/Write/Input/Line Input/Get/Put/Seek/Close/Open/Reset file statements | statement | `input_or_capability_request` | capability | deterministic / vfs | vfs | ADR-0014 | - | Structured VFS-backed file statements with Access/Len/modes. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Kill/MkDir/RmDir/ChDir/ChDrive/FileCopy/Name file statements | statement | `input_or_capability_request` | capability | deterministic / vfs | vfs | ADR-0014 | - | VFS-backed file/directory management statements. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| SaveSetting/DeleteSetting registry statements | statement | `sandbox_blocked_by_adr` | os_sandbox | deterministic | - | ADR-0007 | - | Blocked statically and at runtime with a typed sandbox diagnostic. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| SendKeys/AppActivate UI automation statements | statement | `sandbox_blocked_by_adr` | ui_automation | deterministic | - | ADR-0007 | - | Blocked statically and at runtime with a typed sandbox diagnostic. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Lock/Unlock file statements | statement | `supported` | - | deterministic | vfs | ADR-0014 | - | Session-local byte, record and whole-file locks on open VBA file handles with matching unlock and automatic release on close. No operating system locks. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| DefInt/DefLng/DefBool type-declaration statements | statement | `supported` | - | deterministic | - | - | - | Module defaults apply to declarations, implicit variables, parameters and function results. Explicit types and suffixes take precedence. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Label and numeric line-number statements | statement | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Labels/line numbers for GoTo/GoSub/Resume. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Declare (Win32/DLL external calls) | statement | `sandbox_blocked_by_adr` | os_sandbox | deterministic | - | ADR-0007 | - | Declare statements parse with metadata and are denied statically and at runtime with vba.sandbox.declare_blocked (no native FFI/DLL calls). | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `syntax`

Entries: 1 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| Line continuations, comments, labels, line numbers | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Lexer/parser support with source spans and diagnostics. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

### Family `types`

Entries: 24 · [family detail notes](../../../docs/vba/language-coverage.md) · [JSON inventory](language-inventory.json)

| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |
|---|---|---|---|---|---|---|---|---|---|
| User-defined types (Type) | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Field records with copy semantics, UDT arrays/fields, ByRef copy-out. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Enum declarations | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Module enum member constants resolved at compile time. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Variant Empty/Null/Error/Bool/numeric/string/date/Currency/Decimal | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Three-valued logic, Null propagation, CVErr data semantics, conversions. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Decimal arithmetic | feature | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Fixed-size decimal intermediates cover all 96-bit products and aligned sums. Round ties to even. Mixed floating-point operations use Double. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Boolean | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | -1 True / 0 False semantics with numeric coercion. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Byte | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | 8-bit unsigned integer 0..255 with checked overflow. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Integer | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | 16-bit signed integer with overflow error 6. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Long | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | 32-bit signed integer. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| LongLong | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | 64-bit signed integer. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| LongPtr | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Pointer-sized integer (64-bit deterministic value model). | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Single | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | IEEE-754 f32 arithmetic. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Double | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | IEEE-754 f64 arithmetic. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Currency | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Fixed 4-decimal scaled i64 currency. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Decimal | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Base-10 coefficient/scale storage; arithmetic promotes via f64. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Date | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | OLE Automation serial, epoch 1899-12-30, Gregorian 0100..9999. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| String | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Unicode scalar string with deterministic byte/ANSI code-page variants. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Variant | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Typed dynamic value including Empty/Null/Error/arrays/objects. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Object | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Object reference or Nothing. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Empty | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Uninitialized Variant value. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Null | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | SQL Null propagation semantics. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Nothing | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Null object reference. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Error (CVErr) | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | VBA error value data with Excel error mapping. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| Collection | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Ordered keyed/1-based keyless Collection object. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |
| UDT Type declarations | type | `supported` | - | deterministic | - | ADR-0007, ADR-0018, ADR-0022 | - | Named field records with copy semantics. | [json](language-inventory.json) [detail](../../../docs/vba/language-coverage.md) [source](https://learn.microsoft.com/en-us/office/vba/language/reference/language-reference-visual-basic-for-applications) |

