# Teburu schema specifications

Normative wire-format specifications and machine-readable JSON Schemas. All
documents are export/import values owned by the host; there is no database or
storage adapter in any schema family (ADR-0011).

## Normative Markdown specifications

- [bundle-v1.md](./bundle-v1.md) — lossless workbook export/import bundle (`teburu.bundle.v1`).
- [graph-v1.md](./graph-v1.md) — property graph records (`teburu.graph.v1`).
- [runtime-v1.md](./runtime-v1.md) — binding manifests, input/capability protocol, sessions, validation (`teburu.runtime.*.v1`).
- [vba-v1.md](./vba-v1.md) — VBA protocol, snapshots, execution reports, inventory (`teburu.vba.*.v1`).
- [webservice-v1.md](./webservice-v1.md) — example HTTP wrapper contract (`teburu.webservice.*.v1`).

## JSON Schemas (draft 2020-12)

- [binding-manifest.schema.json](./binding-manifest.schema.json) — `teburu.runtime.manifest.v1` binding manifest.
- [input-request.schema.json](./input-request.schema.json) — `teburu.runtime.protocol.v1` input-request envelope.
- [bundle-export-import.schema.json](./bundle-export-import.schema.json) — `teburu.bundle.v1` single-file JSON export/import.

Examples are validated in CI by `scripts/schema_check.py` (also invoked by
`cargo run --locked --package xtask -- schema check`), which additionally
generates and diff-checks `packages/teburu-wasm/schema.generated.d.ts`.

```bash
python3 scripts/schema_check.py check
python3 scripts/schema_check.py write-ts
cargo run --locked --package xtask -- schema check
```
