# Maintenance workflow

This document establishes the post-1.0 maintenance workflow (M12-18). All
changes follow [CONTRIBUTING.md](../CONTRIBUTING.md), [GOVERNANCE.md](GOVERNANCE.md),
and the release procedure in [RELEASE.md](RELEASE.md).

## Excel function baseline refresh

- **Cadence:** quarterly, and before each minor release; emergency refresh only
  when Microsoft publishes a breaking catalog correction.
- **Process:** update the checked-in Microsoft function inventory/source data,
  regenerate `docs/functions/dashboard.{md,json}`/`inventory.json` via
  `cargo run --locked -p xtask -- functions dashboard`, review new/removed
  entries and parity/capability states, add spec-derived tests for newly
  supported functions, and update [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md)
  and [PARITY-NOTES.md](functions/PARITY-NOTES.md).
- **Gate:** `cargo run --locked -p xtask -- functions check` plus the
  conformance campaign and full workspace tests must pass.

## VBA inventories and language updates

- **Cadence:** quarterly with Excel/VBA baseline review, and whenever VBA
  syntax/runtime-library/object-model behavior changes.
- **Process:** update the language/runtime-library/object-model inventories,
  run `cargo run --locked -p teburu-vba --bin vba-inventory -- render docs/vba`,
  review coverage statuses (`supported`/`capability`/`sandbox`/`excluded`/
  `conformance_pending`/`not_started`), add synthetic tests and capability/security
  coverage, and record unverified Excel behavior in
  [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md) and `docs/vba/`.
- **Gate:** `cargo run --locked -p teburu-vba --bin vba-inventory -- check` and
  the VBA conformance suites must pass; wild macros remain parse-only and never
  auto-executed.

## Security response

- Follow [SECURITY.md](../SECURITY.md): report vulnerabilities through GitHub
  private vulnerability reporting, never public issues.
- Triage P0/P1 reports within best-effort maintainer capacity, prepare a
  private fix with regression tests/fuzz reproducers, publish a coordinated
  advisory, and release a patched version. Bad releases follow the yank/rollback
  procedure in [RELEASE.md](RELEASE.md). Never mutate published tags; disclose
  affected versions and mitigations in release notes.

## Release cadence and deprecation

- **Patch releases:** as needed for security, correctness, or regressions.
- **Minor releases:** scheduled when a coherent feature set or baseline refresh
  is ready; run the full release dry-run and update changelog/migration notes.
- **Major releases:** only for intentional breaking semver changes; follow the
  deprecation policy in [GOVERNANCE.md](GOVERNANCE.md) (at least one minor
  release of `#[deprecated]`/`@deprecated` notice before removal; wire schema
  versions use new `*.vN` ids with migration/refusal policy).
- **Release checklist:** `.github/workflows/release.yml` uses dry-run mode by default for manual runs; publish only with repository variables/credentials and
  trusted publishing/provenance configured. Update [RELEASE-NOTES-1.0.md](RELEASE-NOTES-1.0.md)
  or create the next release-notes file, including deferred Excel/VBA
  disclosure until real acceptance evidence exists.

## Issue triage and roadmap review

- Triage new issues using the issue templates, labels, and reproduction/
  environment details; prioritize security and correctness regressions, then
  performance and feature backlog items in [ROADMAP.md](ROADMAP.md).
- Review the post-1.0 backlog quarterly and before each minor release; update
  ADRs/checklists/roadmap for accepted scope changes and record owner decisions.
- Keep dependency review (`python3 scripts/dependency_review.py`,
  `cargo-deny`), wild-corpus integrity (`xtask wild verify`), fuzz/Miri/ASan
  nightly jobs, and benchmark/browser baselines on the maintenance calendar.
