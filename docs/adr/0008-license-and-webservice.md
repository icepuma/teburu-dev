# ADR-0008: AGPL-3.0-or-later licensing and webservice source offer

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §2.2, §2.7, §3, D15](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-10`, `M1-06`, `M1-07`, `M1-09`, `M1-16`, `G1-02`

## Context

Teburu is confirmed as an open-source project that may also run as a network service, including an optional example HTTP wrapper. The GNU Affero General Public License v3.0-or-later imposes network-use source-availability obligations, and dependencies or fixtures must not conflict with that license. The repository URL is confirmed as `https://github.com/icepuma/teburu-dev`.

## Decision

- **Project license:** `AGPL-3.0-or-later` across the workspace (Cargo metadata, npm metadata where applicable, source headers as chosen, and the root `LICENSE` file). Contributions are accepted under AGPL-3.0-or-later alongside the DCO sign-off (see `CONTRIBUTING.md`).
- **Dependencies:** only AGPL-compatible licenses are allowed. `deny.toml` + `cargo-deny` enforce the license allowlist, crates.io-only sources, advisory checks, and bans on duplicate/wildcard versions. Every dependency needs a reason and active maintenance; npm/SBOM/license notices are checked in CI and release artifacts.
- **Repository URL:** `https://github.com/icepuma/teburu-dev` is the canonical source location, package metadata repository, license notice, and source offer target.
- **Optional webservice:** the HTTP/REST wrapper is an **example-only** deliverable (not 1.0-gating) and contains no calculation logic. Whenever the software or a derivative is offered to users over a network, the operator must expose the **Corresponding Source** as required by AGPL section 13. Teburu documents and templates this as a visible source-availability link pointing to the git repository URL `https://github.com/icepuma/teburu-dev` (or the deployed fork’s corresponding source repository), plus license/notice retention and build/source artifacts in releases.
- **Compliance artifacts:** release process includes AGPL license/notice/source-compliance artifacts, a webservice source-offer template using the git URL, and checks that license metadata is present.

## Consequences

- AGPL-incompatible dependencies or copied prior-art engine code are prohibited; prior-art fixture data remains under upstream licenses with notices in `fixtures/wild/demo-set-1/LICENSES/`.
- Hosted deployments of teburu or derivatives carry source-offer obligations; the example wrapper and documentation must show the source link.
- Counsel review of source-offer wording remains an optional tracked follow-up, not a blocker.

## Alternatives considered

- **Permissive license (MIT/Apache-2.0):** rejected by the project owner.
- **No license or delayed licensing:** rejected; blocks contributions and distribution.
- **Hosted-service exception or custom license:** rejected; AGPL-3.0-or-later matches the project intent.
