# Public API and semver gate

The `api-semver` CI job records a deterministic `cargo public-api` snapshot for
the published-facing crates (`teburu-core`, `teburu-formula`, `teburu-graph`,
`teburu-calc`, `teburu-functions`, `teburu-runtime`, `teburu-vba`,
`teburu-ooxml`, `teburu-wire`, and `teburu`) and uploads it as the
`public-api-snapshot` artifact for reviewers.

Once the first release tag (`vX.Y.Z`) exists, the same job runs
`cargo-semver-checks` against that tag as the baseline and fails on any
breaking API change that is not accompanied by a major/minor version bump per
the policy in [GOVERNANCE.md](GOVERNANCE.md) and [RELEASE.md](RELEASE.md).
Pre-1.0 (no `v*` tag yet), the snapshot is still recorded and the semver
comparison prints an explicit skip message rather than passing a missing
baseline.

## Running locally

`cargo public-api` builds rustdoc JSON with the nightly toolchain, so install
it once (`rustup toolchain install nightly --profile minimal`) and install the
subcommands (`cargo install cargo-public-api cargo-semver-checks --locked`).

```bash
# Snapshot only (no tag needed):
bash scripts/semver_gate.sh

# With a baseline tag present:
PUBLIC_API_DIR=target/public-api bash scripts/semver_gate.sh
```

The baseline for a release is the previous `v*` tag reachable from `HEAD`. When
adding public items, prefer additive changes and `#[non_exhaustive]` on public
enums/structs per the Rust API Guidelines; update [MIGRATION.md](MIGRATION.md)
and [CHANGELOG.md](../CHANGELOG.md) when a pre-1.0 breaking change is
intentional. See [API-REVIEW.md](API-REVIEW.md) for the M12-09 guideline review,
thread-safety/ownership contract, and extension-trait policy.
