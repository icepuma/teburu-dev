# Project decisions, license, governance, and support policy

This document records the M0-10 project decisions and the operating policies for Teburu. It complements [ADR-0008](adr/0008-license-and-webservice.md) (AGPL/webservice source offer) and [CONTRIBUTING.md](../CONTRIBUTING.md).

## Project identity

- **Name:** `teburu`
- **Repository:** <https://github.com/icepuma/teburu-dev> (`git@github.com:icepuma/teburu-dev.git`)
- **License:** `AGPL-3.0-or-later` for the original work and all crates/packages in this repository.
- **Maintainer/decision-maker:** repository owner (@icepuma) until a broader maintainer group is established; changes to ADRs/scope are recorded in `docs/adr/` and reviewed via pull request.
- **Crates/npx naming:** workspace crates use `teburu*`; the published Rust crates and npm package use the `teburu`/`teburu-wasm` naming with `teburu` repository links. Availability was checked on 2026-12-15: crates.io metadata API returned 404 (available) for `teburu`, `teburu-core`, `teburu-formula`, `teburu-graph`, `teburu-calc`, `teburu-functions`, `teburu-runtime`, `teburu-vba`, `teburu-ooxml`, `teburu-wire`, `teburu-wasm`, `teburu-testkit`; npm registry returned 404 (available) for `teburu` and `@teburu/wasm`. Re-confirm during the pre-publish dry-run (M12-15) before the first release.

## AGPL §13 source-availability policy

Teburu may be embedded in or exposed through a network service (including the example-only webservice wrapper). If you modify Teburu and let users interact with it over a network, AGPL-3.0-or-later §13 requires offering those users the Corresponding Source of the version you run.

- **Source offer URL:** <https://github.com/icepuma/teburu-dev> (using the exact commit/tag deployed or a written offer to provide it).
- The example webservice wrapper exposes an obvious “Source” page/endpoint linking to the repository URL at the deployed revision and links to `LICENSE` and third-party notices.
- Distributed binaries/npm packages include `LICENSE` and a source link in README/metadata. Modifications to Teburu itself must remain AGPL-3.0-or-later; the separate example wrapper may carry its own compatible license but must preserve the source-offer behavior for Teburu.
- Third-party dependency license compatibility is enforced by `deny.toml`/`cargo-deny` (AGPL-compatible allowlist) and reviewed on dependency additions. Notices/attribution files are generated for release artifacts.

## Engineering and dependency policy

- **From-scratch engines:** formula evaluation/functions, VBA runtime/interpreter, OOXML lossless patching, graph/runtime, and export/import engines are implemented in-house; prior-art projects are reference/benchmark/fixture sources only (ADR-0013). Basic plumbing crates (`serde`, `serde_json`, `base64`, `sha2`, `zip`, `quick-xml`, `cfb`, `codepage`, `encoding_rs`, `wasm-bindgen`, etc.) are allowed and owned by one crate per concern (ADR-0015); no duplicate JSON/SHA/Base64/helper implementations.
- **No DB/storage adapters:** lossless export/import only (ADR-0011). No SQL/database drivers/store traits are added to the workspace.
- **MSRV:** Rust **1.89** (workspace `rust-version`); CI pins toolchain 1.100.1 and checks MSRV 1.89 separately. MSRV bumps require a review and documented reason (e.g. required dependency).
- **Edition/lints:** Rust 2024, `unsafe` forbidden in logic crates, workspace lints, clippy `-D warnings`, `cargo fmt --check`, rustdoc `-D warnings`.
- **Testing:** `cargo-nextest` profiles in `.config/nextest.toml`, doctests separately, synthetic fixtures for spec-derived expectations, own validators first, curated wild corpus for robustness/round-trips only (never a semantic oracle; macros never auto-run). Validation status is tracked in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md) and [EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md).

## Versioning, compatibility, and support

- **1.0 and later:** semver applies to published crates and the npm package; pre-1.0 (`0.x`) snapshots had no compatibility guarantee and migration notes are in [MIGRATION.md](MIGRATION.md). Schema documents (`graph-v1`, `bundle-v1`, `runtime-v1`, `vba-v1`) carry explicit schema versions and fail-closed decoding/migration policies.
- **Release gates:** public API snapshot and `cargo-semver-checks`/TypeScript declaration checks gate releases; `teburu` Rust API is the primary native target (no native C FFI), browser TypeScript/WASM is the primary browser target, native CLI is optional.
- **Support:** latest `main` and latest published release line are supported; older snapshots/forks are not. Security fixes are coordinated through [SECURITY.md](../SECURITY.md) and GitHub private vulnerability reporting.
- **Release cadence:** 1.0 is released from a verified `v1.0.0` tag after the release dry-run; after 1.0, patch releases as needed and scheduled minor releases with periodic Excel function baseline refreshes (see `docs/functions/README.md`, `docs/MAINTENANCE.md`, and `docs/ROADMAP.md`) and wild-corpus/dependency reviews.
- **Deprecation policy:** after 1.0, deprecate public Rust APIs with `#[deprecated(note = "...")]` and TypeScript/npm exports with `@deprecated` JSDoc plus [CHANGELOG.md](../CHANGELOG.md)/[MIGRATION.md](MIGRATION.md) notes at least one minor release before removal. Wire schemas never remove fields in place: additive changes stay in the same schema family only where documented, otherwise a new `*.vN` schema id/version is introduced and the old version remains fail-closed readable/migratable for at least one minor release. Security fixes may shorten deprecation windows with explicit release-note disclosure. Support covers the latest published release line and the previous minor line during its deprecation window.
- **Publish configuration:** 1.0 enables Cargo publish metadata for the publishable workspace crates (`teburu-bench`, `teburu-webservice`, and `xtask` stay internal); crates/npm publishing remains opt-in through release-workflow variables/secrets and trusted-publishing/OIDC configuration at release time (see `docs/RELEASE.md`).

## Decision process

- Architectural or scope changes require an ADR in `docs/adr/` (template/index there), updated checklist evidence, and reviewer sign-off.
- Conventional signed-off commits (`git commit -s -m "type(scope): summary"`) are required (DCO, see CONTRIBUTING).
- Checklist tasks are marked complete with linked tests/evidence; unresolved parity/ambiguity is recorded rather than hidden. Generated artifacts (function/VBA dashboards, schema docs) must be refreshed and CI-checked.
