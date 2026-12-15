# ADR-0010: Wild-corpus governance and provenance

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §1 Verification](../plan/README.md) · [docs/WILD-CORPUS-HOWTO.md](../WILD-CORPUS-HOWTO.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-12`, `M0-13`, `M1-19`, `G0-04`

## Context

Real-world workbooks exercise parser robustness, unusual OOXML constructs, lossless round-trips, and performance far beyond synthetic fixtures. Public internet workbooks also introduce license, privacy, malware, archive-bomb, and supply-chain risks. They cannot be treated as semantic oracles and their macros must never run implicitly.

## Decision

The wild corpus is a curated, separately governed robustness/fidelity corpus:

- **Provenance manifest:** every fixture is recorded in `manifest.json` with source project/URL, pinned commit or URL, fetch date, SHA-256 hash, byte size, license/terms status, category (`demo`, `vba`, `adversarial`, `raw`), observed features, inspection/PII/security notes, and redistribution/`FetchPolicy`. License texts and notices live under `LICENSES/`.
- **Pinned and verifiable:** commits/URLs are pinned and hashes are validated by checked-in scripts (`fixtures/wild/verify_demo_set_1.py`, `fixtures/wild/fetch_demo_set_1.py`) and `xtask fixtures verify` / `xtask wild verify`. The first dataset `fixtures/wild/demo-set-1/` contains **100 files (2.09 MB) from 9 sources** (Formualizer, IronCalc, OpenCalc, Elixcee, WolfXL, umya-spreadsheet, calamine, Apache POI, excelize), split across demo, vba, adversarial, and raw categories, with a manifest, license texts, and reproducible fetch script.
- **Screening:** before acceptance, review license/terms, screen for PII and secrets, scan/check for malware and archive/XML bombs, enforce size/compression limits, and quarantine `adversarial/` fixtures for fail-closed tests only.
- **Redistribution policy:** files whose license/terms permit redistribution may be committed with notices; files that do not are kept hash-pinned as external fixtures fetched on demand by the fetch script or used locally only, never committed without permission. Only compact seeds are checked in; generated fixtures are built at test time.
- **Usage rules:** wild workbooks test parser robustness, feature coverage, performance, F1 lossless round-trips, and fail-closed behavior. They are **never a semantic oracle** (expected values come from synthetic/spec-derived fixtures), and **wild macros are never auto-run** — macro-enabled fixtures are parse-only unless explicitly invoked in the sandbox by a dedicated test with no host capabilities.
- **Expansion/quarantine:** additions follow the same manifest/screening/review process; questionable files stay quarantined or external. The wild-corpus manifest schema is validated in CI.

## Consequences

- Pull requests adding or changing wild fixtures must include manifest entries, hashes, license evidence, and inspection notes.
- CI never depends on network fetching for committed fixtures; external fetches are explicit, hash-verified, and optional.
- Wild-corpus results are reported as robustness/round-trip outcomes, never as “Excel-validated” or semantic truth.
