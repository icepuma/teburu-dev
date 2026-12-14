# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
The project is licensed under `AGPL-3.0-or-later`.

## [Unreleased]

### Added

- Architecture, delivery checklist, prior-art research, and wild-corpus planning documents.
- Pinned wild corpus `demo-set-1` (93 files across 9 upstream projects) with hashes, licenses, and verification scripts.
- Rust 2024 workspace skeleton for all planned crates, workspace lints, and AGPL-3.0-or-later licensing.
- `nextest`-based GitHub Actions CI (Linux/macOS/Windows, MSRV 1.88, clippy, docs, WASM check, cargo-deny, fixture integrity).
- `xtask` commands for fixture verification and workspace dependency-rule enforcement.
- Core primitives, sparse workbook/package/document models (`teburu-core`), formula front end (`teburu-formula`), deterministic property graph and traversals (`teburu-graph`), `serde_json`/`base64` wire codecs (`teburu-wire`), and validated wild-corpus testkit loader (`teburu-testkit`).
- Lossless OPC package detection/read/emit with F0 byte-identical pass-through and raw-copy untouched parts (`teburu-ooxml`).
- Architecture decision records (0001–0016) and contributor/security/governance documentation.
- Foundation-crate policy (ADR-0015): latest `sha2`, `serde`, `serde_json`, `base64`, `zip`, `quick-xml`, and `crc32fast` replace hand-rolled plumbing; MSRV raised to Rust 1.89.

### Changed

- CI uses latest pinned action releases and adds a nextest+llvm-cov coverage job.
