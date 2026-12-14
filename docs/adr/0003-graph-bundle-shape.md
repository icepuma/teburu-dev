# ADR-0003: Property graph and portable WorkbookBundle shape

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §2.3, §2.5](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-23`, `M2-10`–`M2-18`, `M2-23`, `M2-25`, `M7`

## Context

Apps need to query workbook structure and formula dependencies and exchange a workbook losslessly with a host without coupling teburu to any database or storage system. Storing every blank cell in a huge range is infeasible, and IDs must be deterministic across imports and edits for canonical exports.

## Decision

Model the workbook as a **deterministic property graph** with node kinds `Workbook`, `Sheet`, `Cell`, `Range`, `DefinedName`, `Table`, `TableColumn`, and `ExternalWorkbook`. Edges include `contains`, `references` (with occurrence ordinal, reference kind, static/dynamic marker, resolution status), `defines`, table/column links, and spill/external relationships. Interned `Range` nodes keep references such as `SUM(A1:A1000000)` compact; range expansion is on demand and never materializes blank cells as nodes. Node and edge IDs are derived deterministically from stable semantic identity (SHA-256 based, string-serialized), stable across revisions of the same bundle; identical bytes re-import to identical IDs, and user-supplied workbook IDs are supported. Normative schemas land in `docs/schema/graph-v1.md` and `docs/schema/bundle-v1.md` (M2).

Export/import uses a portable **`WorkbookBundle`** with five logical tables:

- `manifest` — schema version, workbook ID, revision, source format + hash, capabilities, fidelity flags, counts, content hashes.
- `package_entries` — part name, content-type/relationship view, entry order, offsets, compression metadata, blob hash, original-archive flag.
- `nodes` — id, kind, label, typed canonical JSON properties.
- `edges` — src, dst, kind, ordinal, typed properties.
- `blobs` — SHA-256, media type, size, and raw bytes (OPC parts + original archive).

The bundle uses portable types only (UTF-8 text, booleans, finite IEEE-754 numbers, null, arrays, string-keyed maps); errors, empty values, dates, and non-finite cases use explicit tagged encodings and JSON never contains `NaN`/`Infinity`. v1 normative encodings are (a) self-contained single-file canonical JSON with embedded content-addressed blobs and (b) streaming NDJSON tables plus blob files/container. Any optional CBOR/binary encoding must decode to the identical logical model. Full bundles support lossless round-trips: export → import → export is canonical-identical and emission reproduces F0 bytes or the committed edited state (F1/F2). A **graph-only projection** (nodes/edges without blobs) is read-only for workbook emission. The graph is authoritative for modeled cells/formulas/overlays; raw package parts are authoritative for unmodeled content. Malformed, truncated, or newer-schema bundles fail closed.

## Consequences

- The bundle is self-contained and storage-agnostic; revision increments on every committed change.
- Runtime binding manifests are separate app-owned documents and are not stored in the workbook package.
- Conformance tests must cover canonical equality, blob hashing, graph-only read-only behavior, and missing-blob failure.
