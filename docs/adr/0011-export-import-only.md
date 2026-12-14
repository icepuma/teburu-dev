# ADR-0011: Lossless export/import only — no database access

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §2.3, D3, D16](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-23`, `M2-16`, `M2-21`, `M2-22`, `M2-25`, `G2-02`

## Context

The workbook graph and raw package parts need a portable, versioned representation that apps can store, transmit, and restore losslessly. Adding database drivers, ORMs, SQL DDL, or storage adapters would expand scope, couple teburu to persistence choices, and risk serialization drift between database schemas and the canonical model.

## Decision

Teburu provides **lossless export/import only** and contains **no database access, storage adapters, SQL DDL, ORM, or persistence clients** (no SQLite, Postgres, IndexedDB, or similar).

- The export unit is the portable `WorkbookBundle` (manifest, `package_entries`, nodes, edges, blobs) described in ADR-0003.
- Public APIs are pure encode/decode functions operating on bytes or caller-provided reader/writer streams, with canonical JSON and streaming NDJSON + blob container encodings (ADR-0003). There is no `BundleStore` or storage-adapter trait. An in-memory helper exists only for tests.
- The host decides where exported bytes live and how they are persisted. Teburu only consumes/produces self-contained values.
- **Graph-only projection** (nodes/edges without package blobs) exports/imports the graph but is explicitly read-only for workbook emission; full bundle export/import preserves lossless workbook ↔ bundle ↔ workbook round-trips (F0 bytes or committed F1/F2 edits).
- Malformed, truncated, missing-blob, or newer-schema inputs fail closed; schema versioning and ordered migrations are defined in `teburu-wire` and `docs/schema/bundle-v1.md`.

## Consequences

- Workspace dependency and code review gates reject database/storage crates and adapter APIs.
- Conformance tests cover canonical export → import → export equality, graph/property/blob equality, graph-only read-only flags, and missing-blob failure.
- Hosts own optimistic concurrency, persistence, and serving; revisions travel in the bundle but are not enforced by storage.
