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
- Lossless OPC package detection/read/emit with F0 byte-identical pass-through and raw-copy untouched parts (`teburu-ooxml`), semantic import (sheets/cells/shared strings/formulas/tables/names/external links), and lossless raw-span XML patching/edited-workbook emission with calc metadata handling.
- Lossless `WorkbookBundle` export/import (`teburu-wire`): canonical single-file JSON, streaming NDJSON + blobs, deterministic ZIP container, graph-only read-only projection, content-addressed blobs, schema/migration framework, and normative `docs/schema/bundle-v1.md`.
- Formula binder, resolved IR, dependency extraction, and shared-formula translation (`teburu-calc`), plus evaluator core (values/coercions/operators, lazy arguments, function ABI/registry/authoring kit, pilot logical/math/text/date/lookup/lambda functions, workbook evaluation with overlays and cycle detection).
- Read-only VBA project parser (`teburu-vba`): hardened CFB container access, MS-OVBA compression/decompression, `dir`/`PROJECT`/`PROJECTwm` metadata and protection state, module/procedure metadata, span-carrying lexer, and synthetic `vbaProject.bin`/`.xlsm` fixture builders.
- Own OOXML structural validators, semantic summary/diff tooling, token-level XML diff whitelisting, deterministic synthetic/adversarial fixture builders, wild-corpus parse-only matrix tests, and a machine-readable unexecuted Excel acceptance pack (`teburu-ooxml`, `teburu-testkit`).
- Calculation-engine expansion (`teburu-calc`): dynamic arrays/spills (`#SPILL!`, spill ownership, `A1#`), dynamic `INDIRECT`/`OFFSET` dependency updates, deterministic dependency graph/SCC scheduler, incremental workbook session with revision/epoch tracking, iterative circular calculation, bounded evaluation traces, and additional pilot functions (`FILTER`, `SORT`, `SORTBY`, `UNIQUE`, `SEQUENCE`, `RANDARRAY`, `XMATCH`, `INDIRECT`, `OFFSET`, `ADDRESS`, `AREAS`, `SHEET`, `SHEETS`, `FORMULATEXT`, `TIME`, `WEEKDAY`, `WEEKNUM`).
- Facade, runtime wire schemas, and CLI integration: `teburu` high-level workbook/bundle/runtime/VBA APIs with lossless synthetic + wild-corpus F0/F1 conformance tests; versioned `teburu-wire::runtime` JSON schemas/codecs for binding manifests, input/capability protocols, session exports/snapshots/summaries, validation reports/error explanations with fail-closed validation/migrations; native `teburu` CLI with `validate`/`run`/`explain`/`info`/`emit` and JSON/NDJSON/ZIP `bundle export|import`, built-in deterministic request workflows and input/capability response automation; docs `runtime-v1` and CLI guide.
- Function governance and waves: shared number-format engine (`teburu_calc::format`) powering `TEXT`/`DOLLAR`/`FIXED`/`VALUE`/`NUMBERVALUE`; text wave (`CHAR`/`CODE`/`CLEAN`/`REPT`/`T`/`UNICHAR`/`UNICODE`/`TEXTSPLIT`/`TEXTBEFORE`/`TEXTAFTER`/`VALUETOTEXT`/`ARRAYTOTEXT`), math/trig/rounding/combinatorics/base/Roman/`SUBTOTAL`/`AGGREGATE` wave, and date wave (`DATEDIF`/`DAYS`/`DAYS360`/`YEARFRAC`/`ISOWEEKNUM`/`NETWORKDAYS*`/`WORKDAY*`/`DATEVALUE`/`TIMEVALUE`/`HOUR`/`MINUTE`/`SECOND`); checked-in 523-entry Microsoft function inventory, deterministic coverage dashboard, DoD/authoring/reviewer guides, function scaffolds, additive family features, and `xtask functions check` registry↔inventory/dashboard CI gate.
- VBA language front end and interpreter core (`teburu-vba`): span-carrying parser/AST (options, declarations, types/enums, procedures/properties, events, all statement forms, precedence expressions, labels/line numbers, conditional compilation), procedure/event/UDF symbol index with Option Explicit and static sandbox denials, VBA value/type system (checked integers, Currency/Decimal types, arrays with Option Base/ReDim Preserve, UDTs, objects, CVErr), resumable-ready interpreter (frames, ByRef/ByVal/Optional/ParamArray, recursion, classes/properties/Initialize/Terminate, With, loops, GoTo/GoSub, Err/On Error/Resume, fuel/depth/array/string limits), broad runtime library (conversions/info, strings/formatting, math/financial/date-time, misc/Collection/RNG/color, host-backed MsgBox/InputBox), and synthetic host services.
- Application runtime slice (`teburu-runtime`): typed binding manifests, boundary values/date conversions, workbook sessions with overlays/what-if/reset/snapshot, typed input/capability suspend-resume workflows, mock host providers, static validation, reference-consistency lints, error analysis/attribution, and stable diagnostic codes.
- Architecture decision records (0001–0018) and contributor/security/governance documentation.
- Foundation-crate policy (ADR-0015): latest `sha2`, `serde`, `serde_json`, `base64`, `zip`, `quick-xml`, and `crc32fast` replace hand-rolled plumbing; MSRV raised to Rust 1.89.

### Changed

- CI uses latest pinned action releases and adds a nextest+llvm-cov coverage job.
