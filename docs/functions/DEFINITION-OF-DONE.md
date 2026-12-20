# Definition of Done for a worksheet function

A function is only `supported` in `docs/functions/inventory.json` when **all**
applicable items below are true. Items that cannot be met must be recorded as a
documented limitation (`conformance_pending`) or a capability/exclusion
disposition—never hidden.

## 1. Catalog and metadata

- [ ] Inventory entry exists with canonical uppercase name, official category,
      family, description, version marker, documented arity, and a
      `documentation_url` pointing to the official Microsoft Support function
      page (or the official reference index with a `documentation_note` for a
      Teburu extension).
- [ ] Registry metadata uses the same canonical name and arity, declares
      aliases/legacy names, `_xlfn`/`_xlws` prefix metadata where applicable,
      volatility, array behavior, and capability requirements.
- [ ] Name collisions (canonical/alias) are impossible; registration tests still
      pass.
- [ ] If the function is a wrapper/alias, behavior and metadata are identical to
      the canonical function (or intentionally documented).

## 2. Semantics

- [ ] Argument coercion follows the shared `coerce` matrix; no ad-hoc number or
      text parsing.
- [ ] Blank vs empty-string, boolean, text-number, error, and reference coercion
      are explicitly decided from documentation.
- [ ] Error values propagate as Excel values where Excel propagates them; errors
      consumed by inspection functions are documented.
- [ ] Omitted arguments and zero/negative/out-of-range arguments are handled.
- [ ] Arrays/references are dereferenced, lifted, or rejected exactly as the
      declared `ArrayBehavior` says; shape errors are deterministic.
- [ ] Locale-sensitive behavior uses the injected `Locale` (and date system uses
      `FunctionContext::date_system`), never host locale/environment state.
- [ ] Volatile/environment functions use injected clock/RNG/capability hooks.
- [ ] No `todo!`, `unimplemented!`, panic, index-out-of-bounds, or unwrap on
      untrusted input; numeric overflow returns `#NUM!`, division by zero
      returns `#DIV/0!`, impossible conversions return `#VALUE!`.
- [ ] wasm32-compatible: no ambient I/O, threads, time, randomness, or locale.

## 3. Documentation

- [ ] Rustdoc on the public function/module explains documented behavior,
      coercions, errors, and known limitations.
- [ ] `docs/functions/inventory.json` reason/limitations updated.
- [ ] `docs/functions/PARITY-NOTES.md` (and eventually
      `docs/UNVERIFIED-PARITY.md` via its owner) records ambiguous corners.
- [ ] Any approximation (sorting/collation, date basis, hidden rows, locale
      month names, regex dialect, precision ties) is named explicitly.
- [ ] No claim of Excel validation without a real Excel oracle run.

## 4. Tests

- [ ] Happy-path examples derived from Microsoft documentation.
- [ ] Edge cases: zero, negative, boundaries, empty/blank, max/min serials,
      overflow/underflow where applicable.
- [ ] Error cases: wrong types, invalid arguments, propagation, capability
      absence.
- [ ] Coercion cases: text-number, booleans, blanks, locale separators.
- [ ] Array/reference cases: scalar, 2D array, reference, shape mismatch,
      omitted/empty arrays.
- [ ] Omitted-argument cases (defaults, empty placeholder `,,`).
- [ ] Locale/date-system cases when the function is locale/date sensitive.
- [ ] Numeric tolerance tests for floating-point functions, with documented
      absolute/relative tolerance.
- [ ] No expected value was produced by blindly recording this implementation's
      output.

## 5. Performance and verification

- [ ] Hot-path functions have a sane algorithmic complexity and a benchmark or
      profiling note where the plan requires it (lookup indexes, text/array ops,
      numeric kernels).
- [ ] No unbounded allocation from untrusted lengths; fuel/array limits honored.
- [ ] `cargo nextest run --workspace --all-features --profile ci` passes.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings`
      passes.
- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo +1.89.0 check -p teburu-calc -p teburu-functions --all-features`
      passes.
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc -p teburu-calc -p teburu-functions
      --no-deps --all-features` passes.
- [ ] `cargo check -p teburu-functions --all-features --target
      wasm32-unknown-unknown` passes.
- [ ] `cargo run --locked --package xtask -- functions check` passes and the
      dashboard is regenerated.

## 6. Promotion

- [ ] State moves `not_started → pilot → implemented → conformance_pending →
      supported` (or directly to the appropriate terminal disposition).
- [ ] Reviewer signs off using `REVIEWER-GUIDE.md`.
- [ ] Dashboard regenerated in the same change.
