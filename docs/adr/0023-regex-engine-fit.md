# ADR-0023: Bounded in-house regex engine fit for `REGEX*` functions

- **Status:** Accepted
- **Date:** 2026-12-15
- **Deciders:** Teburu calculation-engine review
- **Related:** [ADR-0004](0004-formula-calc-abi.md) · [ADR-0005](0005-targets-and-determinism.md) · [ADR-0013](0013-from-scratch-policy.md) · [ADR-0019](0019-calc-coercion-locale-number-format.md) · [PARITY-NOTES](../functions/PARITY-NOTES.md) `REGEX-*` · [CHECKLIST](../plan/CHECKLIST.md) `M6-07`

## Context

The M6-07 text wave includes the Microsoft 365 worksheet functions `REGEXTEST`,
`REGEXEXTRACT`, and `REGEXREPLACE`. Excel's regex functions use a PCRE2-like
dialect, but the calculation engine must remain a from-scratch, WASM-safe,
deterministic runtime with no ambient I/O, no new external crates, and bounded
resources. A general-purpose backtracking engine with unrestricted recursion or
unbounded pattern repetition is a ReDoS hazard on untrusted formulas/workbooks.
The engine must also integrate with Excel error values (`#VALUE!` for invalid
patterns/arguments, `#N/A` for no match) and with the engine's typed resource
limit diagnostics (`TB-CALC-RESOURCE-LIMIT`) rather than hanging or panicking.

**Baseline source:** the M6-01 alphabetical Microsoft Support function catalog
(`docs/functions/inventory.json`, retrieved 2026-12-15) lists `REGEXTEST`,
`REGEXEXTRACT`, and `REGEXREPLACE` as Microsoft 365 `_xlfn.` entries; their
argument modes/case flags are derived from the public Microsoft 365 function
documentation and recorded in `PARITY-NOTES.md` `REGEX-001`. No PCRE2/Excel
oracle output was recorded.

## Decision

Implement a purpose-built bounded regex engine in `teburu-calc::regex` (no
third-party regex crate or FFI) and use it for `REGEXTEST`, `REGEXEXTRACT`, and
`REGEXREPLACE`.

### Semantics

- **Scopes and positions:** matching operates on Unicode scalar values (`char`),
  with zero-based character spans in the public `RegexMatch` API and
  Excel-style 1-based character positions where applicable. Case-insensitive
  mode uses simple Unicode lowercase comparison; ranges in character classes
  use ASCII case folding. Full locale/culture collation and multi-character
  case-fold expansions (for example `ß`) are deliberately out of scope.
- **Supported dialect:** literals, `.` (any character except `\n`/`\r`),
  escaped metacharacters, `\n`, `\r`, `\t`, `\f`, `\v`, `\0`, `\xHH`, `\uHHHH`;
  negated/positive character classes with ranges and `\d`, `\D`, `\w`, `\W`,
  `\s`, `\S` (Unicode-aware predicates); anchors `^`, `$`, `\A`, `\z`;
  word boundaries `\b`, `\B`; capturing groups `(...)`, non-capturing
  `(?:...)`, alternation `|`, backreferences `\1`–`\9`; greedy and lazy
  quantifiers `*`, `+`, `?`, `{m}`, `{m,}`, `{m,n}`. Unbounded repeats include
  a zero-width progress guard so nullable bodies (for example `(a?)*`) cannot
  spin forever.
- **Unsupported syntax:** look-around, atomic/possessive quantifiers, inline
  flags, named captures, conditionals, and `\Q...\E` are rejected with a syntax
  error (`#VALUE!` at the worksheet boundary) rather than silently guessed.
- **Functions:**
  - `REGEXTEST(text, pattern, [case_sensitivity])` returns `TRUE`/`FALSE`.
  - `REGEXEXTRACT(text, pattern, [return_mode], [case_sensitivity])` supports
    mode `0` (first match text), `1` (all non-overlapping matches as a bounded
    column array), and `2` (capture groups of the first match as a bounded row
    array); no match yields `#N/A`.
  - `REGEXREPLACE(text, pattern, replacement, [occurrence], [case_sensitivity])`
    replaces all matches for `occurrence=0` (default) or the nth positive match;
    replacement templates support `$0`/`$&`, `$1`–`$9`, `${n}`, and `$$`.
  - `case_sensitivity` accepts `0` (case-sensitive, default) or `1`
    (case-insensitive); other values yield `#VALUE!`.
- **Pattern/precedence:** Excel's function metadata carries the `_xlfn.` prefix
  for these functions; the registry resolves prefixed and unprefixed names
  through the shared canonical-name path.

### Deterministic resource limits and typed errors

All caps are constants in `teburu_calc::regex` and return a typed
`RegexError`; worksheet wrappers map syntax errors to `#VALUE!` and limit
errors to `EvalError::ResourceLimitExceeded { resource, limit }` (stable code
`TB-CALC-RESOURCE-LIMIT`):

| Cap | Value | Resource name |
|---|---:|---|
| Pattern length (characters) | 4,096 | `regex_pattern_length` |
| Input text length (characters) | 32,767 | `regex_input_length` |
| Backtracking VM steps per call | 200,000 | `regex_steps` |
| Parse/VM recursion depth | 512 | `regex_steps` (bounded failure) |
| Capturing groups / repeat slots | 64 | `regex_pattern_complexity` |
| Compiled instructions | 20,000 | `regex_pattern_complexity` |
| Bounded repetition maximum | 1,000 | `regex_pattern_complexity` |

The VM is a small Thompson-style instruction sequence interpreted by a
recursive backtracking matcher; every instruction charges the step budget and
recursion depth is capped. Patterns such as `(a+)+$` on adversarial input
therefore fail deterministically with `RegexError::LimitExceeded` instead of
exponential blowup. Worksheet wrappers also consume shared evaluation fuel
proportional to input length. Matching is a pure function of the pattern,
input, case flag, and constants: there is no global state, cache, thread,
clock, or host-locale dependency, so native and wasm32 builds use the same code
path.

## Consequences

- The engine has a small, auditable surface and no new dependencies, satisfying
  ADR-0013 and ADR-0005.
- Some PCRE2 features are unavailable; patterns using look-around, named
  captures, or advanced Unicode case-folding return `#VALUE!` and are tracked in
  `docs/functions/PARITY-NOTES.md` (`REGEX-*`) for a later dialect extension or
  explicit compatibility decision.
- The backtracking VM is intentionally bounded rather than a full NFA
  simulation; worst-case time is capped by `regex_steps`, and pathological
  patterns surface a typed resource-limit diagnostic. Future profiling may
  replace it with a Pike VM if typical formulas show step-budget pressure.
- `REGEXEXTRACT` array orientation (column for all matches, row for capture
  groups) and replacement-template syntax are documented implementation choices
  and remain unverified against a real Excel oracle.

## Alternatives considered

- **Add an external regex crate (for example `regex`/`fancy-regex`):** rejected
  because the slice forbids new dependencies, `fancy-regex` backtracking can be
  exponential without a fuel hook, and a crate would complicate deterministic
  limits and WASM footprint review.
- **Bind PCRE2/OS regex through FFI:** rejected by ADR-0005/ADR-0013 and the
  `forbid(unsafe_code)`/WASM constraints.
- **Unbounded in-house backtracking:** rejected because adversarial workbook
  formulas could hang calculation; the explicit step/depth/pattern/input caps
  and typed limit errors are required.
- **Reject regex functions entirely:** rejected because the M6-07 baseline
  expects `REGEXTEST`/`REGEXEXTRACT`/`REGEXREPLACE`; a documented bounded subset
  delivers useful behavior without silent stubs.
