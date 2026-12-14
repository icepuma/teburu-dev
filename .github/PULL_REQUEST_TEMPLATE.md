## Summary

<!-- What changed and why? Reference checklist IDs (for example M0-24, M3-12), ADRs, or issues. -->

## Checklist

- [ ] `cargo nextest run --workspace --all-features --profile ci` passes (and `--locked` in CI-equivalent runs)
- [ ] `cargo test --workspace --all-features --doc` passes (doctests)
- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` passes
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked` passes
- [ ] Fixture/wild-corpus checks pass when fixtures changed (`python3 fixtures/wild/verify_demo_set_1.py`, `cargo xtask fixtures verify` when available)
- [ ] Commits follow Conventional Commits (`feat`/`fix`/`docs`/`test`/`chore`/`refactor`/`perf`/`ci`/`build`)
- [ ] Commits are DCO signed off (`git commit -s`); contribution is licensed under AGPL-3.0-or-later
- [ ] No `unsafe` added to logic crates (or documented crate-scoped exception with ADR reference)
- [ ] No wild-corpus macro is auto-run; no unverified workbooks or unmanifested fixtures committed
- [ ] Relevant docs/ADRs updated; new hard-to-reverse decisions recorded in `docs/adr/`
- [ ] No database/storage adapter code added; prior-art engine code was not wrapped, vendored, or copied
- [ ] Benchmarks updated/checked for hot-path performance changes

## Verification evidence

<!-- Commands run, test links, benchmark numbers, validator output, or deferred/unverified-parity notes. -->
