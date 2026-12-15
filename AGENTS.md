# AGENTS.md

Teburu is a deterministic Rust 2024 workspace (MSRV 1.89, pinned 1.100.1) with
no `unsafe` in logic crates. Read `CONTRIBUTING.md`, `docs/plan/README.md`, and
`docs/adr/README.md` before significant changes. Keep patches small, typed, and
tested; preserve AGPL-3.0-or-later metadata and the repository source URL.

## Quick verification

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`
- `cargo nextest run --workspace --all-features --profile ci`
- `cargo test --workspace --all-features --doc`
- Full local gate: `cargo run --locked -p xtask -- ci`

## Hard project rules

- No `unsafe`; no ambient I/O, clock, RNG, locale, or network in logic crates.
- No panics/silent fallbacks for untrusted input; use typed errors and limits.
- Keep dependencies minimal and approved (`[workspace.dependencies]`); do not add
  a crate just to save boilerplate.
- No database/storage adapters, no prior-art engine wrapping, and no duplicate
  JSON/SHA/Base64/ZIP/XML plumbing outside its owning crate.
- Do not auto-run macros from wild workbooks.

## Rust style: shorter, clearer, better organized

### Prefer `#[expect]` over `#[allow]`

Use `#[expect(..., reason = "...")]` for intentional lint suppressions. If the
lint stops firing, `unfulfilled_lint_expectations` catches the stale attribute.
Migrate touched `#[allow]` attributes; never suppress `unsafe_code`.

```rust
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the Excel function argument list"
)]
```

### Collapse control flow with modern Rust idioms

Use the shortest form that keeps the happy path obvious:

- `let Some(x) = value else { return Err(...); };` instead of nested matches.
- `if let Some(a) = x && let Some(b) = y` let-chains (edition 2024).
- `?`, `matches!`, or-patterns, `Option::is_some_and` / `is_none_or`,
  `map_or`, `then_some` / `then`.
- Prefer `if let ... else` over single-arm `match` when matching one pattern.
- Keep nesting shallow; extract a small helper or `let ... else` guard instead.

### Keep functions and helpers small

- Prefer focused private helpers over adding `#[allow(clippy::too_many_lines)]`.
  Long match/dispatch tables are acceptable when splitting obscures the mapping;
  add a `reason` when suppressing the lint.
- Group repeated parameters into a small private struct/options struct instead
  of suppressing `clippy::too_many_arguments`.
- Declare helper items/types before statements (`items_after_statements`), close
  to their first use.
- Put code in the owning crate; use `pub(crate)` for internals and re-export the
  intended public surface with `pub use` at the crate boundary.

### File and module organization

- Keep module docs (`//!`) at the top of each file.
- Within a file: imports, public types/constants, inherent impls, trait impls,
  private helpers, then `#[cfg(test)] mod tests`.
- For new module trees, prefer `foo.rs` + `foo/bar.rs` (self-named modules) over
  adding new `foo/mod.rs`; do not churn existing `mod.rs` layouts only for style.
- Unit tests live in-module under `#[cfg(test)]`; integration tests live in
  `tests/`; use `teburu-testkit` helpers and fixtures.

### Public API expectations

- Public fallible functions document `# Errors`; panicking ones document
  `# Panics`. (`unsafe` is forbidden, so no `# Safety` section is expected.)
- Use `From`/`TryFrom`/`AsRef`/`AsMut` for standard conversions and keep
  constructors as inherent methods. Derive common traits eagerly (`Debug`,
  `Clone`, `Copy`, `PartialEq`, `Eq`, `Hash`, `Default` when valid).
- Mark pure value-returning methods/constructors `#[must_use]` where helpful.

### Clippy lint selection

Do not enable all of `clippy::pedantic` or `clippy::nursery`; cherry-pick lints
as recommended by Clippy. These high-value, low-noise lints are enabled and
enforced in root `[workspace.lints.clippy]`:

- `match_same_arms`
- `map_unwrap_or`
- `redundant_closure_for_method_calls`
- `single_match_else`
- `unnested_or_patterns`
- `uninlined_format_args`
- `manual_let_else`
- `items_after_statements`
- `needless_pass_by_value`
- `elidable_lifetime_names`
- `semicolon_if_nothing_returned`

All crates must keep `[lints] workspace = true` and inherit the root lint table.
