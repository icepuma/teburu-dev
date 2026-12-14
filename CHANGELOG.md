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
- Core primitives (`teburu-core`), formula front end (`teburu-formula`), and canonical wire codecs (`teburu-wire`).
- Architecture decision records and contributor/security/governance documentation.
