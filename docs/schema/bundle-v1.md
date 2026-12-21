# Teburu WorkbookBundle Schema — `teburu.bundle.v2`

- **Status:** Normative for schema `teburu.bundle.v2` (`SCHEMA_VERSION = 2`). Version 1 bundles are still read (§8).
- **Schema tag:** `teburu.bundle.v2` (`SCHEMA_ID`)
- **Implementation:** `crates/teburu-wire/src/bundle` (`teburu_wire::bundle`)
- **Related:** [ADR-0003](../adr/0003-graph-bundle-shape.md), [ADR-0011](../adr/0011-export-import-only.md), [ADR-0015](../adr/0015-foundation-crates-and-module-ownership.md), [graph-v1.md](./graph-v1.md), [bundle-export-import.schema.json](./bundle-export-import.schema.json), [docs/plan/README.md §2.3, §2.9](../plan/README.md)
- **File name:** this file keeps the name `bundle-v1.md` so that existing links work. Version 2 has the structure of version 1 and carries `teburu.graph.v2` records.
- **Storage scope:** Export/import values only. There is no database, storage adapter, ORM, SQL DDL, or persistence client in this schema or crate (ADR-0011). Hosts decide where exported bytes live.

This document is the normative specification of the lossless `WorkbookBundle`. The Rust DTOs in `teburu_wire::bundle::dto` implement this schema; conversions to/from domain types in `teburu-core` and `teburu-graph` are explicit and separate from wire types.

---

## 1. Logical model

A bundle is a versioned, self-contained representation of a workbook's complete state:

```text
WorkbookBundle {
  manifest          BundleManifestDto
  package_entries   Vec<PackageEntryDto>   // ordered OPC package parts
  nodes             Vec<NodeRecordDto>     // graph-v1 nodes, sorted by id
  edges             Vec<EdgeRecordDto>     // graph-v1 edges, sorted by id
  blobs             Vec<BundleBlob>        // content-addressed bytes, sorted by sha256
}
```

`manifest`, `package_entries`, `nodes`, `edges`, and `blobs` are the five logical tables of ADR-0003. The manifest carries the `document` section (canonical semantic workbook + document state) because graph node/edge properties alone do not encode every core `Workbook`/`WorkbookDocument` field losslessly (for example sheet cell metadata index variants, formula-kind details, defined-name order/comments, table column totals labels, external-link relationship metadata, document limits, committed edits, and overlays).

Three normative v1 encodings decode to this identical logical bundle:

1. **Canonical single-file JSON** (Section 7.1) with blobs embedded as strict Base64.
2. **NDJSON tables + raw blob files** (Section 7.2): `manifest.json`, `nodes.ndjson`, `edges.ndjson`, `package_entries.ndjson`, `blobs/<sha256>` (directory map or equivalent files).
3. **Deterministic ZIP container** (Section 7.3) containing the same NDJSON layout. Any future optional compact binary/CBOR encoding must decode to the identical logical model; JSON/NDJSON is normative. Per **ADR-0026**, no optional binary/CBOR encoding is added in v1: canonical JSON, NDJSON+blobs, and deterministic ZIP remain the normative encodings (the evaluation and future-encoding requirements are recorded in `docs/adr/0026-optional-binary-encoding.md`).

### 1.1 Bundle kinds

| `kind` | Meaning | Contents |
|---|---|---|
| `full` | Full lossless workbook state for export/import and restore (F0/F1/F2 prerequisite) | `document` required; `package_entries`, `blobs`, original archive blob optional/required as referenced; graph records required |
| `graph_only` | Read-only graph projection for query/transport | `nodes`/`edges` only; `document = null`, `package_entries = []`, `blobs = []`, `blob_descriptors = []`; no archive references |

A **graph-only** bundle round-trips nodes/edges losslessly but is explicitly read-only for workbook emission: restore returns `read_only = true` and no `Package`, `Workbook`, or `WorkbookDocument`; operations that claim workbook emission (`restore.require_emittable()`, `package()`, `workbook()`, `document()`, `into_document()`, `rebuild_graph()`) fail with `BundleError::GraphOnlyReadOnly`.

### 1.2 Portable values and canonical JSON rules

All wire values use portable JSON types only: UTF-8 strings, booleans, finite IEEE-754 numbers, null, arrays, and string-keyed objects. There are no DB-specific types, binary extension types, or language-specific values.

- **Backing implementation:** `teburu-wire`'s `serde_json`-backed canonical JSON helpers. No hand-rolled JSON/Base64/SHA-256 codecs exist.
- **Canonical output:** compact JSON (no insignificant whitespace), object keys sorted by UTF-8 byte order (`serde_json::Map` backed by `BTreeMap`), no trailing newline for single-file JSON or `manifest.json`, one `\n`-terminated line per NDJSON record.
- **Numbers:** every number is finite. `NaN`, `+Infinity`, and `-Infinity` are rejected during encoding and are not valid JSON on decoding.
- **Integer/float distinction:** bundle canonical encoding uses `teburu_wire::json::to_canonical_string_exact` / `write_canonical_exact`, which preserve the distinction between integer zero (`0`) and floating-point zero (`0.0`): float zero is emitted as `0.0` (and `-0.0` is normalized to `0.0`), so typed values such as `GraphValue::Int(0)` and `GraphValue::Number(0.0)` round-trip losslessly. The generic wire helper `to_canonical_string` retains its documented behavior of collapsing numeric zero to integer `0`; bundle code always uses the exact variant.
- **Strings:** standard RFC 8259 escaping by `serde_json`; invalid UTF-8/escapes/surrogates are rejected at parse time.
- **Duplicate JSON object keys:** follow `serde_json` semantics (last value wins). Uniqueness invariants are enforced on the decoded structures (node/edge IDs, blob digests, package entry names/orders, change/overlay coordinates, graph records).
- **Unknown fields:** fail closed. Every v1 structural DTO denies unknown fields (`#[serde(deny_unknown_fields)]`). Additive structural changes require a new schema version, except the two explicitly optional M7-02 fields added to `document` (`computation`) and `manifest` (`persist_computed_values`), which are omitted from legacy/default canonical output and default to absent on decode (old v1 manifests/bundles remain byte-canonical; new bundles carrying computation still use schema tag `teburu.bundle.v2`, and old readers that lack these fields fail closed). **Exception:** graph node/edge `properties` are arbitrary string-keyed maps of canonical JSON values and are preserved verbatim, so additive property keys within `teburu.graph.v2` (including `calc_*` overlay properties) round-trip untouched.
- **Tagged values:** Excel errors, empty values, and graph property type variants use explicit `kind` tags (Section 3.3). Dates in Excel are finite numeric serials paired with workbook `calc_settings.date_system` (`"1900"` or `"1904"`); core has no separate date cell-value variant, so no lossy conversion is introduced.

---

## 2. Manifest

The manifest is the `manifest` object in single-file JSON and the contents of `manifest.json` in the NDJSON/ZIP layout.

| Field | Type | Required | Meaning |
|---|---|---|---|
| `schema` | string | yes | `"teburu.bundle.v2"`. Readers also accept `"teburu.bundle.v1"` with `schema_version = 1`. |
| `schema_version` | integer | yes | `2` (`SCHEMA_VERSION`). Readers also accept `1`. Newer versions are rejected with `UnsupportedSchemaVersion`. |
| `kind` | string | yes | `"full"` or `"graph_only"` (Section 1.1). |
| `workbook_id` | string | yes | Canonical `wb_<64 lowercase hex>` workbook identifier; must match `document.workbook.id` (full) and the graph `Workbook` node `workbook_id` property when present. |
| `revision` | integer (`u64`) | yes | Committed document revision preserved by export/import. Bumped by committed edits in core; never re-derived from content hashes. |
| `source_format` | string \| null | yes | Optional descriptive source format tag (for example `"xlsx"`). Empty string is rejected. |
| `source_sha256` | string \| null | yes | SHA-256 of the original source archive; present iff `original_archive_blob` is present and equal to it. |
| `original_archive_blob` | string \| null | yes | Blob digest of original archive bytes retained for F0 byte-identical pass-through. |
| `counts` | object | yes | Section counts (Section 2.1). |
| `hashes` | object | yes | Section content hashes (Section 2.2). |
| `blob_descriptors` | array | yes | Blob metadata in strictly ascending `sha256` order (Section 5). Empty for graph-only. |
| `capabilities` | object | yes | `WorkbookCapabilities` flags (Section 6.1). |
| `fidelity` | object | yes | Fidelity report (Section 6.2). |
| `diagnostics` | array | yes | Diagnostic records (Section 6.3). |
| `document` | object \| null | yes | Full document state (Section 3); required for `full`, must be `null` for `graph_only`. |
| `persist_computed_values` | bool \| null | no (additive) | Optional M7-02 export option flag. Absent in legacy v1/default exports; when present it must equal `document.computation.computed_values_persisted`, and both fields must be present or both absent. |

### 2.1 `counts`

| Field | Type | Meaning |
|---|---|---|
| `package_entries` | integer | Must equal `package_entries.len()`. |
| `nodes` | integer | Must equal `nodes.len()`. |
| `edges` | integer | Must equal `edges.len()`. |
| `blobs` | integer | Must equal `blobs.len()` (and `blob_descriptors.len()`). |

Any mismatch fails closed with `BundleError::CountMismatch`.

### 2.2 `hashes`

Canonical section byte definitions:

- **NDJSON section bytes** for a record list: for each record in array order, canonical exact JSON of the record followed by one `\n`; empty list = zero bytes.
- **`nodes`**: `sha256_hex(NDJSON bytes of nodes)`.
- **`edges`**: `sha256_hex(NDJSON bytes of edges)`.
- **`package_entries`**: `sha256_hex(NDJSON bytes of package_entries)`.
- **`document`**: `sha256_hex(canonical exact JSON bytes of document with no newline)` for `full`; `null` for `graph_only`.
- **`blobs`**: `sha256_hex(NDJSON bytes of manifest.blob_descriptors in order)`.

All hashes are 64 lowercase hexadecimal characters. On decode, counts and all section hashes are recomputed and compared; any mismatch fails closed with `BundleError::HashMismatch` (or `InvalidField` if a required document hash is missing/present inconsistently).

---

## 3. `document` section (full bundles)

```text
DocumentStateDto {
  baseline_revision: u64
  limits: LimitsDto
  workbook: WorkbookDto
  changes: Vec<CellChangeDto>
  overlays: Vec<OverlayDto>
}
```

### 3.1 `workbook`

Canonical semantic workbook model (`WorkbookDto`):

| Field | Type | Meaning |
|---|---|---|
| `id` | string | Canonical `WorkbookId` (`wb_...`). |
| `metadata` | object | `{ "title": string\|null, "creator": string\|null }`. |
| `calc_settings` | object | `{ "mode": "automatic"\|"manual"\|"automatic_except_tables", "iterate": bool, "iterate_count": u32, "iterate_delta": f64, "full_calc_on_load": bool, "date_system": "1900"\|"1904" }`. `iterate_delta` must be finite and non-negative and validates core calculation invariants. |
| `sheets` | array | Tab-order sheets (Section 3.1.1). |
| `defined_names` | array | Insertion-order defined names (Section 3.1.2). |
| `tables` | array | Insertion-order tables (Section 3.1.3). |
| `external_links` | array | Insertion-order external links (Section 3.1.4). |

#### 3.1.1 `SheetDto`

| Field | Type | Meaning |
|---|---|---|
| `id` | string | Canonical `SheetId` (`sh_...`). |
| `name` | string | Raw sheet name (validated via `SheetName`). |
| `kind` | string | `worksheet` \| `chart_sheet` \| `dialog_sheet` \| `macro_sheet`. |
| `visibility` | string | `visible` \| `hidden` \| `very_hidden`. |
| `cells` | array | Stored cells in **strictly ascending row-major `(row, col)` order**. Each entry is `{ "address": "<canonical A1>", "cell": CellStateDto }`. |

`CellStateDto`:

| Field | Type | Meaning |
|---|---|---|
| `content` | object | Tagged `CellContentDto` (below). |
| `style_index` | integer \| null | Optional `s` style index (`u32`). |
| `metadata_cm` | integer \| null | Optional `cm` cell metadata index (`u32`). |
| `metadata_vm` | integer \| null | Optional `vm` value metadata index (`u32`). |

`CellContentDto` (tagged by `kind`):

```json
{ "kind": "value", "value": { "kind": "number", "value": 1.5 } }
{ "kind": "formula", "formula": { "raw_text": "=SUM(A1:A3)", "kind": { "kind": "normal" }, "cached": { "kind": "number", "value": 3.5 } } }
```

`CellValueDto` (tagged by `kind`):

| Variant | JSON shape | Notes |
|---|---|---|
| Empty | `{"kind":"empty"}` | A stored cell cannot be blank value with no style/metadata (core invariant; rejected on decode). |
| Number | `{"kind":"number","value":1.5}` | Finite only. |
| Text | `{"kind":"text","value":"..."}` | UTF-8. |
| Bool | `{"kind":"bool","value":true}` | |
| Error | `{"kind":"error","value":"#DIV/0!"}` | Exact canonical `ExcelError` literal; unknown literals rejected. |

`FormulaDto`:

| Field | Type | Meaning |
|---|---|---|
| `raw_text` | string | Formula text exactly as stored, including optional leading `=`. Shared members may have empty text. |
| `kind` | object | Tagged `FormulaKindDto`. |
| `cached` | CellValueDto \| null | Optional cached result. |

`FormulaKindDto` (tagged by `kind`):

| Variant | Fields |
|---|---|
| `normal` | none |
| `shared` | `index: u32`, `master: string\|null` (canonical A1), `range: string\|null` (`RangeRef` display) |
| `array` | `range: string\|null` |
| `data_table` | `range: string\|null`, `two_dimensional: bool`, `row_input: bool` |
| `dynamic_array` | `range: string\|null` |

Addresses/ranges in wire text must be canonical: cell addresses use uppercase A1 with no `$`, and range strings must equal `RangeRef` canonical display output.

#### 3.1.2 `DefinedNameDto`

`{ "name": string, "scope": "workbook"|"sheet", "scope_sheet_id": string|null, "hidden": bool, "builtin": bool, "refers_to": string, "comment": string|null }`.

`scope_sheet_id` is required for `sheet` scope and must be `null` for `workbook` scope.

#### 3.1.3 `TableDto` / `TableColumnDto`

`TableDto`: `{ "id": u32, "name": string, "sheet_id": string, "reference": string, "header_row_count": u32, "totals_row_count": u32, "columns": [TableColumnDto] }`.

`TableColumnDto`: `{ "id": u32, "name": string, "calculated_column_formula": FormulaDto|null, "totals_row_function": string|null, "totals_row_label": string|null }`.

#### 3.1.4 `ExternalLinkDto`

`{ "index": u32, "target": string, "relationship_id": string|null, "target_mode": "internal"|"external"|null, "sheet_names": [string] }`.

### 3.1.5 `computation` section (optional M7-02 calculation/provenance state)

`DocumentStateDto` has an optional `computation` field (omitted from canonical output when absent; see §1.2). When present it is covered by `hashes.document` and carries:

```text
ComputationStateDto {
  calculation_revision: u64,
  calculation_epoch: u64,
  dirty: bool,
  computed_values_persisted: bool,
  cells: [CellComputationDto],          // strictly sorted by (sheet_id, address)
  dynamic_edges: [DynamicDependencyDto],
  spills: [SpillStateDto]
}
```

- `CellComputationDto`: `{sheet_id, address, authored: bool, computed: bool, dirty: bool, computed_value: CellValueDto | null, flags: [string], dynamic_functions: [string], volatile_functions: [string], capability_functions: [string], host_functions: [string], unresolved_references: u64, spill_owner_sheet_id: string | null, spill_owner_address: string | null, spill_anchor: SpillAnchorDto | null}`. `flags` entries are from the sorted graph computation flag set (`dynamic`, `volatile`, `capability`, `host`, `external`, `unresolved`, `spill_anchor`, `spill_child`, `error`, `dirty`).
- `SpillAnchorDto`: `{bounds, rows, cols, status, obstructed_by: string | null, child_count}`.
- `DynamicDependencyDto`: `{dependent_sheet_id, dependent_address, function, target_sheet_id, target_sheet_name, bounds}`.
- `SpillStateDto`: `{sheet_id, sheet_name, anchor, bounds, rows, cols, status, obstructed_by: string | null, children: [{address, value: CellValueDto | null}]}`; children are strictly sorted by canonical address.

Semantics:

- `computed_value` is a tagged scalar (`empty`/`number`/`text`/`bool`/`error`, same shape as `CellValueDto`); `null` means omitted (for example `persist_computed_values = false`). When `computed_values_persisted = false`, all cell/spill-child values must be `null` and `computed_values_persisted` must match `manifest.persist_computed_values`.
- Graph nodes/edges requested with the computation overlay carry the additive `calc_*` properties and `spill` edges documented in [graph-v1.md](./graph-v1.md). With `persist_computed_values = false`, the exporter omits `calc_computed_value`/`calc_computed_value_kind` node properties while preserving provenance, dirty flags, revision/epoch, spill links, and dynamic dependency edges.
- Restoring a full bundle with persisted values yields a clean runtime session that can read outputs without recomputation (`WorkbookRuntime::restore_computation_state`); restoring without values (or with `dirty = true`) leaves the runtime stale and requires recalculation. The session inputs/env are not part of the workbook bundle; callers apply inputs separately.
- Validation is fail-closed even after document hashes are recomputed: unknown flags, non-finite values, non-canonical addresses/ranges, unsorted/duplicate cells/children, unknown spill statuses, and unknown sheet references fail closed with `InvalidField`/`InvalidDocument`. Legacy bundles without `document.computation`/`manifest.persist_computed_values` decode exactly as before.

### 3.2 Document edits, overlays, and limits

`CellChangeDto` (committed edit relative to imported baseline):

`{ "sheet_id": string, "address": "<canonical A1>", "baseline": CellStateDto|null, "current": CellStateDto|null }`.

- Array entries must be **strictly sorted and unique by `(sheet_id, address)`** (same order as core `ChangeSet`, comparing `SheetId` then row-major `CellAddr`) and must differ (`baseline != current`).
- Every referenced sheet must exist in `document.workbook`.
- Restore reconstructs the baseline workbook by substituting each `baseline` cell (or removing when null) into a clone of `workbook`, creates a `WorkbookDocument` at `baseline_revision`, and replays each change via core `DocumentEdit` (`SetValue`, `SetFormula`, or `Clear`). The replayed `ChangeSet` and resulting workbook must match the canonical values exactly, otherwise decode fails closed with `InvalidDocument`. Stored cells with blank value and no style/metadata, and edits to styled blank cells, are rejected.

`OverlayDto` (runtime/calculation overlay):

`{ "sheet_id": string, "address": "<canonical A1>", "kind": "runtime_input"|"calculation_result", "value": CellValueDto }`.

- Array entries must be **strictly sorted and unique by `(sheet_id, address)`**; referenced sheets must exist.
- Overlays never mutate the package or document revision; authored vs computed provenance is preserved by `kind`.

`LimitsDto` mirrors all 19 `teburu_core::Limits` fields (all must be non-zero):
`max_archive_bytes`, `max_archive_entries`, `max_entry_bytes`, `max_uncompressed_bytes`, `max_xml_depth`, `max_cells`, `max_formula_depth`, `max_formula_ast_nodes`, `max_array_cells`, `max_eval_steps`, `max_vba_steps`, `max_inputs`, `max_input_bytes`, `max_network_requests`, `max_network_request_bytes`, `max_network_response_bytes`, `max_file_bytes`, `max_vfs_total_bytes`, `max_export_bytes`.

### 3.3 Revision and baseline semantics

- `manifest.revision` is authoritative and preserved on restore. It must satisfy `revision >= baseline_revision + changes.len()`.
- `baseline_revision` is an inferred/explicit replay base stored for lossless change-set reconstruction. `WorkbookDocument` does not expose its private baseline revision; exporters set `baseline_revision = revision - changes.len()` when changes exist and `revision` when empty. Restore creates the document at `baseline_revision`, replays changes, and applies `with_revision(manifest.revision)` only if replayed revision differs. Consequently `revision`, `changes`, `overlays`, `workbook`, `capabilities`, `fidelity`, diagnostics, and limits restore exactly; the private baseline revision field can differ from the original only in documents that applied multiple edits to the same cell or reverted edits while keeping an advanced revision. That distinction does not alter exported data or F0/F1 eligibility for unmodified workbooks.

---

## 4. `package_entries` section

Ordered OPC package parts. Array position and `order` must both equal the zero-based index (`0..n-1`).

`PackageEntryDto`:

| Field | Type | Meaning |
|---|---|---|
| `order` | integer | Zero-based package/archive order; must equal array index. |
| `name` | string | Canonical package-relative `PartName` (no leading slash, no traversal, no backslash/colon/forbidden characters). |
| `role` | string \| null | Semantic `PartRole` tag (Section 4.1). |
| `content_type` | string \| null | Optional content type view. |
| `blob` | string | SHA-256 digest referencing a blob in `blobs` (raw part payload bytes). |
| `dirty` | bool | Preserved part dirty flag. |
| `metadata` | object | ZIP entry metadata (Section 4.2). |

### 4.1 Role string encoding

Known roles use their stable tag: `content_types`, `relationships`, `workbook`, `worksheet`, `shared_strings`, `styles`, `theme`, `table`, `vba_project`, `calc_chain`, `metadata`, `drawing`, `chart`, `custom_xml`. `PartRole::Other(tag)` encodes as `"other:<tag>"`; decoding strips a single `other:` prefix. Unknown strings fail closed.

### 4.2 ZIP entry metadata

`{ "crc32": u32, "compressed_size": u64, "uncompressed_size": u64, "compression_method": u16, "dos_time": u16, "dos_date": u16, "flags": u16, "comment_base64": string|null, "extra_base64": string|null }`.

- `compression_method` is the raw ZIP method code (`0` stored, `8` deflated, any other code preserved as `Other(code)`).
- Optional `comment` and `extra` raw byte arrays are encoded with strict standard padded RFC 4648 Base64 and decoded with Base64 limits. They are not interpreted as text and preserve arbitrary bytes.
- Metadata is preserved verbatim for F1 raw-copy re-emission; no CRC/size recomputation is performed by the bundle layer.

### 4.3 Original archive

`manifest.original_archive_blob` references a blob containing the exact original archive bytes (media type `"application/zip"`), used for F0 byte-identical pass-through and as `Package::original_archive()`. When present, `manifest.source_sha256` equals this blob digest. When absent, both fields are `null`. The archive is not a `package_entries` row; package entries always correspond one-to-one and in order with `Package::parts()`.

---

## 5. `blobs` section

Blobs are content-addressed by SHA-256 using `teburu_core::sha256_hex`; identical bytes are stored once regardless of how many package parts or archive references use them.

Logical blob record: `{ sha256: "<64 lowercase hex>", size: u64, media_type: string, bytes: Vec<u8> }`.

- `size` must equal `bytes.len()`.
- `sha256` must equal `sha256_hex(bytes)`.
- Blobs are sorted **strictly ascending by `sha256`** and unique.
- Every blob must be referenced by at least one `package_entries[].blob` or `manifest.original_archive_blob`; unreferenced blobs and missing referenced blobs fail closed.
- Media type assignment on export is deterministic: the original archive blob uses `"application/zip"`; each part payload uses its `content_type` if present, otherwise `"application/octet-stream"`; when identical bytes are shared, the first assigned media type (archive first, then package part order) wins.

Physical representations:

- **Single-file JSON:** top-level array `blobs` entries are `{ "sha256", "size", "media_type", "data_base64" }`, where `data_base64` is strict standard padded Base64 of `bytes`. Entries are in ascending `sha256` order.
- **NDJSON/ZIP layout:** raw bytes live in `blobs/<sha256>` files; metadata lives in `manifest.blob_descriptors` entries `{ "sha256", "size", "media_type" }` in ascending `sha256` order. Descriptor set and blob file set must match exactly. Graph-only bundles have no blob files or descriptors.

Blob descriptors in the manifest and embedded/raw blob records must agree on `sha256`, `size`, and `media_type`; mismatch fails closed (`BlobMetadataMismatch`).

---

## 6. `nodes`, `edges`, and metadata sections

### 6.1 Graph records

`nodes` and `edges` follow [graph-v1.md](./graph-v1.md) (`teburu.graph.v2`):

- `NodeRecordDto`: `{ "id": "nd_...", "kind": <node kind tag>, "label": string, "properties": { string: canonical JSON value } }`.
- `EdgeRecordDto`: `{ "id": "ed_...", "from": "nd_...", "to": "nd_...", "kind": <edge kind tag>, "ordinal": u32, "properties": { string: canonical JSON value } }`.
- Node kinds: `workbook`, `sheet`, `cell`, `range`, `defined_name`, `table`, `table_column`, `external_workbook`.
- Edge kinds: `contains`, `references`, `defines`, `table_region`, `column_region`, `structured_table`, `external`.

`GraphValue` mapping to canonical JSON:

| `GraphValue` | JSON value |
|---|---|
| `Null` | `null` |
| `Bool` | boolean |
| `Int(i64)` | JSON integer (signed 64-bit) |
| `Number(f64)` | finite JSON number (float zero encoded `0.0`; distinct from `Int(0)`) |
| `String` | JSON string |
| `Array` | JSON array preserving order |
| `Map(BTreeMap)` | JSON object with keys sorted by UTF-8 byte order |

Decoding rejects non-finite numbers, integers outside `i64`, unknown node/edge kinds, invalid IDs, duplicate IDs, unsorted records, missing edge endpoints, and property type/invariant violations. Nodes and edges are validated with `teburu_graph::validate_graph`; full-bundle graph `Workbook` node `workbook_id` must match `manifest.workbook_id` when present, and graph-only bundles require exactly one `Workbook` node whose `workbook_id` matches the manifest. `RestoredBundle` exposes validated domain `Node`/`Edge` records; exact imported records are authoritative for round-trip fidelity, and `rebuild_graph()` can re-project a `WorkbookGraph` from the restored document for full bundles.

### 6.2 `capabilities`

Boolean flags matching `teburu_core::WorkbookCapabilities`: `has_vba_project`, `has_external_links`, `has_tables`, `has_defined_names`, `has_shared_formulas`, `has_array_formulas`, `has_dynamic_array_formulas`, `has_data_table_formulas`, `has_non_worksheet_sheets`, `has_hidden_sheets`.

### 6.3 `fidelity`

`{ "opaque_features": [string], "edit_blockers": [string], "notes": [string] }`. `opaque_features` and `edit_blockers` must not contain duplicates (core deduplicates); notes preserve order.

### 6.4 `diagnostics`

`{ "code": string, "severity": "error"|"warning"|"info", "category": string, "message": string, "primary": DiagnosticLocationDto, "related": [DiagnosticLocationDto], "notes": [string] }`.

Categories: `binding`, `formula`, `graph`, `calculation`, `runtime`, `capability`, `vba`, `limit`, `io`, `format`, `validation`, `configuration`, `other`.

`DiagnosticLocationDto` is tagged by `kind`:

| `kind` | Fields |
|---|---|
| `part` | `part: string`, `offset: u64\|null` |
| `sheet` | `sheet: string` |
| `cell` | `sheet: string\|null`, `cell: "<canonical A1>"` |
| `range` | `sheet: string\|null`, `range: "<canonical RangeRef>"` |
| `formula_span` | `sheet: string\|null`, `cell: string\|null`, `start: u32`, `end: u32` |
| `input` | `name: string` |
| `capability` | `name: string` |
| `vba` | `module: string\|null`, `procedure: string\|null`, `line: u32\|null` |

---

## 7. Encodings

### 7.1 Canonical single-file JSON

Top-level object (`BundleJsonDto`) with exactly five keys:

```json
{
  "manifest": { ... },
  "package_entries": [ ... ],
  "nodes": [ ... ],
  "edges": [ ... ],
  "blobs": [
    {
      "sha256": "64 lowercase hex",
      "size": 123,
      "media_type": "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
      "data_base64": "PHdvcmtzaGVldC8+"
    }
  ]
}
```

- Canonical encoding: compact, sorted keys, exact float-zero rules, UTF-8, no trailing newline.
- Decoder: parses with `teburu_wire::json` limits (strict RFC 8259, no trailing data, input size and nesting depth bounds), checks `schema_version` / migrations before DTO deserialization, denies unknown structural fields, decodes Base64 with strict limits, validates integrity/limits/domain state atomically. Graph-only bundles have empty `package_entries` and `blobs` arrays.

### 7.2 Streaming NDJSON tables + blob files

Directory/directory-map layout (`BTreeMap<String, Vec<u8>>` in the in-memory helper):

```text
manifest.json             canonical JSON of BundleManifestDto, no trailing newline
nodes.ndjson              one canonical JSON NodeRecordDto per line, each terminated by \n
edges.ndjson              one canonical JSON EdgeRecordDto per line, each terminated by \n
package_entries.ndjson    one canonical JSON PackageEntryDto per line, each terminated by \n
blobs/<sha256>            raw blob bytes (full bundles only)
```

- All four table files are required even when empty (empty table = zero-byte file). Empty graph-only bundles still include `nodes.ndjson`/`edges.ndjson` (possibly empty) and empty `package_entries.ndjson`.
- Unknown container keys, path traversal (`..`, absolute paths, backslashes, empty segments, control/NUL characters, colon), malformed blob digest paths (`blobs/` not followed by exactly 64 lowercase hex chars), missing required files, and extra blob files fail closed (`InvalidEntryPath`, `UnexpectedEntry`, `MissingEntry`, `DuplicateEntry`).
- NDJSON readers accept LF or CRLF line endings and a missing final newline; blank lines, malformed JSON, unknown DTO fields, and lines exceeding `NdjsonLimits` fail with line-numbered errors. Writers always emit canonical exact JSON plus `\n`.
- `teburu_wire::bundle::BundleNdjsonWriter` / `BundleNdjsonReader` provide streaming `Write`/`BufRead` APIs for `NodeRecordDto`, `EdgeRecordDto`, and `PackageEntryDto`; `encode_ndjson_records`/`decode_ndjson_records` handle in-memory tables.
- JSON and NDJSON/ZIP layouts decode to the identical logical `WorkbookBundle` and therefore identical canonical single-file JSON.

### 7.3 Deterministic ZIP container

`WorkbookBundle::to_zip_bytes()` / `from_zip_bytes()` wrap the NDJSON layout in a ZIP archive with fixed deterministic metadata:

- Entry order is fixed: `manifest.json`, `nodes.ndjson`, `edges.ndjson`, `package_entries.ndjson`, then `blobs/<sha256>` in ascending `sha256` order.
- Fixed timestamp `1980-01-01 00:00:00` (`zip::DateTime`), Unix system, permissions `0o644`, no entry comments or extra fields.
- Text entries (`manifest.json`, tables) use Deflate compression level 6; blob entries use Stored (raw) compression to avoid recompressing already-compressed OPC payloads.
- Repeated exports of the same bundle produce byte-identical archives.
- Decoding checks archive size, entry count, duplicate names, unsafe/unexpected names, encryption refusal, per-entry and total uncompressed limits, declared/read size equality, plus all logical-bundle validation. Truncated or corrupt archives fail closed.

---

## 8. Versioning, migrations, and compatibility

- Current version: `SCHEMA_VERSION = 2`, schema tag `"teburu.bundle.v2"`.
- Version 1 (`"teburu.bundle.v1"`) has the same structure. Its graph records carry `teburu.graph.v1` IDs. A reader accepts a version 1 bundle as it is: the bundle keeps its version, its records and its canonical bytes. Export the restored document again to get a version 2 bundle. A version 1 graph-only bundle has no document and stays version 1.
- Decoders inspect `manifest.schema_version` before DTO decoding:
  - version `> 2` → `BundleError::UnsupportedSchemaVersion { found, supported: 2 }`.
  - version `0` or no migration path → `UnsupportedSchemaVersion`.
  - mismatched `schema` string → `UnsupportedSchema`.
- `teburu_wire::bundle::migrate` provides an ordered `SchemaMigration` registry (`from_version`, `to_version`, `apply`). No version needs a migration yet (`MIGRATIONS = []`); future versions append ordered steps. Migration output must itself validate as the target version.
- **Downgrade policy:** not supported. Exporters always emit the current schema version; older readers are expected to reject newer schemas cleanly.
- **Forward compatibility policy:** v1 rejects unknown structural fields fail-closed. To add other structural fields, bump `SCHEMA_VERSION`/`SCHEMA_ID` and add a migration. The only additive optional fields within v1 are `document.computation` and `manifest.persist_computed_values` (M7-02), which are omitted when unused so legacy canonical bytes and the v1 golden hash are unchanged; old readers reject them fail-closed. Additive graph properties inside `properties` maps remain forward-compatible without a bundle version bump (preserved as arbitrary JSON values).
- Releases must keep canonical bytes deterministic across platforms for the same logical data and versions; canonical ordering, fixed ZIP metadata, and `BTreeMap` iteration avoid randomized-order drift.

---

## 9. Lossless invariants, preservation, and restore behavior

1. **Canonical equality:** `export → import → export` produces byte-identical canonical JSON for the same data; repeated exports are byte-deterministic for JSON, directory map, and ZIP.
2. **Package fidelity:** all package part payload bytes, part order, part names, content types, roles, dirty flags, ZIP metadata (compression method/sizes/CRC/time/date/flags/raw comment/extra bytes), and original archive bytes round-trip exactly. Identical blobs are deduplicated and content-addressed.
3. **Workbook model fidelity:** metadata, calculation settings/date system, sheets/visibility/kinds, every stored cell (values, formulas, formula kinds including shared/array/data-table/dynamic metadata, cached values, style/metadata indexes), defined names and scopes/comments/flags, tables/columns/calculated formulas/totals metadata, and external links round-trip exactly (`Workbook` equality).
4. **Graph fidelity:** node/edge IDs, kinds, labels, typed properties (including integer vs float zero), endpoints, edge ordinals, and deterministic ID-sorted ordering round-trip exactly (`Node`/`Edge` equality).
5. **Document fidelity:** revision, committed changes relative to baseline, runtime/calculation overlays and provenance, optional persisted calculation state (`document.computation`), capabilities, fidelity report, diagnostics, and document limits are preserved; restore replays edits through core APIs and verifies the resulting workbook/change set matches the canonical document. Optional computation state round-trips exactly with computed values persisted (or omitted with markers/provenance retained).
6. **F0 emission:** original archive bytes are stored as a blob and restored as `Package::original_archive()`. For unmodified packages `is_f0_eligible()` remains true after restore. `teburu-wire` has no `teburu-ooxml` dependency; a higher layer emits F0 bytes from the restored package/archive and modified output from the restored `WorkbookDocument`/`Package`.
7. **Source of truth on restore:** graph records are preserved verbatim and validated against `teburu.graph.v2`; the canonical `document.workbook` + `changes` + `overlays` are authoritative for restoring core `Workbook`/`WorkbookDocument` state because graph properties do not carry every core field. Raw package parts/blobs are authoritative for unmodeled OPC content. Cross-consistency checked by the wire layer includes `workbook_id`; graph invariants and workbook/document invariants are validated independently.
8. **Graph-only read-only:** graph-only projections round-trip nodes/edges losslessly but have no package/workbook/document; emission claims are rejected with `GraphOnlyReadOnly`.

### 9.1 Known core-API representation limits

- `teburu_core::Package` does not expose setters for its package-level dirty flag or `removed_parts` list; bundles preserve all current parts, per-part dirty flags, and the original archive, which are the inputs required for lossless emission. Removed-part history is not part of the package payload state.
- `teburu_core::WorkbookDocument` does not expose its private baseline revision or a direct `ChangeSet` constructor; restore replays documented edits as described in Section 3.3. Revision, final workbook, change set entries, overlays, capabilities, fidelity, diagnostics, and limits are restored exactly; only multiple-edits-per-cell/reverted-history baseline bookkeeping can differ, without affecting exported bundle data or emission eligibility for untouched workbooks.

---

## 10. Fail-closed validation and limits

Decoding and restore are atomic: on any error no partially constructed state is returned.

### 10.1 Rejection conditions (`BundleError`)

- Malformed/oversized JSON, NDJSON framing/line errors, malformed/oversized Base64.
- Newer/unsupported schema version, wrong schema tag, missing/malformed manifest.
- Unknown structural fields (all DTOs deny unknown fields).
- Duplicate node/edge IDs, unsorted graph records, invalid IDs/kinds/properties, dangling edge endpoints, graph schema violations.
- Duplicate/misordered package entries, case-conflicting part names, invalid or path-traversal part names, non-canonical names.
- Duplicate/unsorted blobs, blob digest/size/media mismatch, missing referenced blob, unreferenced blob, malformed hash strings.
- Manifest count or section hash mismatch.
- Invalid document limits, invalid workbook model, invalid changes/overlays (unknown sheet, unsorted/duplicate coordinates, blank stored cell, replay mismatch), invalid diagnostics/fidelity.
- Graph-only bundle carrying document/package/blob sections; full bundle missing document; archive/reference inconsistencies.
- Container/directory: unsafe paths, traversal, absolute paths, backslashes, unknown entries, missing required entries, duplicate ZIP entries, truncated/corrupt/encrypted ZIP, declared/read size mismatch.
- Exceeded limits.

### 10.2 Resource limits (`BundleLimits`)

Defaults (all configurable via builder methods; zero limits rejected with `InvalidLimit`):

| Limit | Default |
|---|---|
| `max_bundle_bytes` | 256 MiB (single-file JSON or ZIP input/output bytes) |
| `max_zip_entries` | 65,536 |
| `max_zip_uncompressed_bytes` | 512 MiB |
| `max_nodes` | 4,000,000 |
| `max_edges` | 8,000,000 |
| `max_package_entries` | 16,384 |
| `max_blobs` | 16,385 |
| `max_blob_bytes` | 256 MiB |
| `max_total_blob_bytes` | 768 MiB |
| `json` | `JsonLimits::DEFAULT` (256 MiB input, depth 128) |
| `ndjson` | `NdjsonLimits::DEFAULT` (64 MiB line, JSON defaults per line) |
| `base64` | `Base64Limits::DEFAULT` (512 MiB encoded / 384 MiB decoded) |
| `core` | `teburu_core::Limits::default()` (archive entries/sizes, cells, etc.) |

The core limits additionally bound package entry count, archive/entry/uncompressed bytes, cell count, and stored document limits validation.

---

## 11. Examples (structural; illustrative)

### 11.1 Single-file JSON (abridged, pretty-printed for readability only)

Normative output is compact canonical JSON with sorted keys and no newlines. Logical shape:

```json
{
  "manifest": {
    "schema": "teburu.bundle.v2",
    "schema_version": 2,
    "kind": "full",
    "workbook_id": "wb_<64hex>",
    "revision": 4,
    "source_format": "xlsx",
    "source_sha256": "<archive sha256>",
    "original_archive_blob": "<archive sha256>",
    "counts": { "package_entries": 2, "nodes": 3, "edges": 2, "blobs": 3 },
    "hashes": {
      "nodes": "<sha256 of nodes.ndjson bytes>",
      "edges": "<sha256 of edges.ndjson bytes>",
      "package_entries": "<sha256 of package_entries.ndjson bytes>",
      "document": "<sha256 of canonical document JSON>",
      "blobs": "<sha256 of blob_descriptor NDJSON bytes>"
    },
    "blob_descriptors": [
      { "sha256": "<archive sha256>", "size": 1234, "media_type": "application/zip" }
    ],
    "capabilities": { "has_vba_project": false, "has_external_links": false, "has_tables": false, "has_defined_names": false, "has_shared_formulas": false, "has_array_formulas": false, "has_dynamic_array_formulas": false, "has_data_table_formulas": false, "has_non_worksheet_sheets": false, "has_hidden_sheets": false },
    "fidelity": { "opaque_features": [], "edit_blockers": [], "notes": [] },
    "diagnostics": [],
    "document": {
      "baseline_revision": 0,
      "limits": { "max_archive_bytes": 268435456, "max_archive_entries": 16384, "max_entry_bytes": 134217728, "max_uncompressed_bytes": 536870912, "max_xml_depth": 256, "max_cells": 2000000, "max_formula_depth": 256, "max_formula_ast_nodes": 16384, "max_array_cells": 1000000, "max_eval_steps": 10000000, "max_vba_steps": 10000000, "max_inputs": 10000, "max_input_bytes": 16777216, "max_network_requests": 100, "max_network_request_bytes": 1048576, "max_network_response_bytes": 16777216, "max_file_bytes": 67108864, "max_vfs_total_bytes": 268435456, "max_export_bytes": 536870912 },
      "workbook": {
        "id": "wb_<64hex>",
        "metadata": { "title": "Example", "creator": null },
        "calc_settings": { "mode": "automatic", "iterate": false, "iterate_count": 100, "iterate_delta": 0.001, "full_calc_on_load": false, "date_system": "1900" },
        "sheets": [
          {
            "id": "sh_<64hex>",
            "name": "Sheet1",
            "kind": "worksheet",
            "visibility": "visible",
            "cells": [
              { "address": "A1", "cell": { "content": { "kind": "value", "value": { "kind": "number", "value": 0.0 } }, "style_index": null, "metadata_cm": null, "metadata_vm": null } },
              { "address": "B1", "cell": { "content": { "kind": "formula", "formula": { "raw_text": "=A1+1", "kind": { "kind": "normal" }, "cached": { "kind": "number", "value": 1.0 } } }, "style_index": null, "metadata_cm": null, "metadata_vm": null } }
            ]
          }
        ],
        "defined_names": [],
        "tables": [],
        "external_links": []
      },
      "changes": [],
      "overlays": []
    }
  },
  "package_entries": [
    {
      "order": 0,
      "name": "xl/workbook.xml",
      "role": "workbook",
      "content_type": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
      "blob": "<part sha256>",
      "dirty": false,
      "metadata": { "crc32": 0, "compressed_size": 0, "uncompressed_size": 0, "compression_method": 0, "dos_time": 0, "dos_date": 0, "flags": 0, "comment_base64": null, "extra_base64": null }
    }
  ],
  "nodes": [
    { "id": "nd_<64hex>", "kind": "workbook", "label": "Example", "properties": { "workbook_id": "wb_<64hex>", "revision": "0" } }
  ],
  "edges": [],
  "blobs": [
    { "sha256": "<archive sha256>", "size": 1234, "media_type": "application/zip", "data_base64": "<strict base64>" }
  ]
}
```

### 11.2 NDJSON + blob files

```text
manifest.json
  {"blob_descriptors":[...],"capabilities":{...},"counts":{...},"diagnostics":[],"document":{...},
   "fidelity":{...},"hashes":{...},"kind":"full","original_archive_blob":"<sha>",
   "revision":4,"schema":"teburu.bundle.v2","schema_version":2,"source_format":"xlsx",
   "source_sha256":"<sha>","workbook_id":"wb_<64hex>"}
nodes.ndjson
  {"id":"nd_<64hex>","kind":"workbook","label":"Example","properties":{"revision":"0","workbook_id":"wb_<64hex>"}}\n
edges.ndjson
  (empty file when no edges)
package_entries.ndjson
  {"blob":"<part sha256>","content_type":"...","dirty":false,"metadata":{...},"name":"xl/workbook.xml","order":0,"role":"workbook"}\n
blobs/<archive sha256>
  <raw archive bytes>
blobs/<part sha256>
  <raw part payload bytes>
```

### 11.3 Graph-only projection

`kind = "graph_only"`, `document = null`, `hashes.document = null`, `package_entries = []`, `blobs = []`, `blob_descriptors = []`, `original_archive_blob = null`, `source_sha256 = null`. Only `nodes.ndjson`, `edges.ndjson`, `manifest.json`, and an empty `package_entries.ndjson` exist in directory/ZIP encodings. Restoring yields `read_only = true` and graph node/edge records; `require_emittable()` and workbook-state accessors fail with `BundleError::GraphOnlyReadOnly`.

### 11.4 Rust API sketch

```rust
use teburu_wire::bundle::{WorkbookBundle, BundleLimits};

// Full lossless export/import (no OOXML or storage dependency in teburu-wire).
let bundle = WorkbookBundle::from_document(&document, &graph)?;
let json = bundle.to_canonical_json_string()?;
let restored = WorkbookBundle::from_json_str(&json)?.restore()?;
let package = restored.package()?;          // original archive available for F0
let doc = restored.document()?;              // semantic model/edits/overlays preserved

// Streaming NDJSON tables + deterministic ZIP container.
let map = bundle.to_directory_map()?;        // BTreeMap<String, Vec<u8>>
let zip_bytes = bundle.to_zip_bytes()?;
let from_zip = WorkbookBundle::from_zip_bytes(&zip_bytes)?;

// Computation/provenance persistence (M7-02): export with computed values,
// then restore a fresh runtime without recomputation.
let bundle = teburu_wire::bundle::WorkbookBundle::from_document_with_computation(
    &document,
    &enriched_graph,
    &computation_overlay,
    true, // persist_computed_values; false omits values but keeps markers
)?;
let restored = teburu_wire::bundle::WorkbookBundle::from_json_str(
    &bundle.to_canonical_json_string()?,
)?.restore()?;
assert_eq!(restored.computation_state(), Some(&computation_overlay));

// Graph-only projection (nodes/edges only, read-only for emission).
let graph_only = WorkbookBundle::from_graph(&graph)?;
let imported = WorkbookBundle::from_json_str(&graph_only.to_canonical_json_string()?)?.restore()?;
assert!(imported.read_only);
assert!(imported.require_emittable().is_err());
Ok::<(), teburu_wire::BundleError>(())
```

---

## 12. Host storage guidance

The host owns persistence, transport, optimistic concurrency, and serving. Teburu produces and consumes self-contained bytes or values:

- Store canonical single-file JSON when simplicity/transport is prioritized.
- Store NDJSON tables + blob files (or the deterministic ZIP container) for large workbooks or streaming-friendly storage; blobs are content-addressed and deduplicated, so hosts may also store blobs in their own content-addressed object store keyed by `sha256` while persisting the table/manifest files separately.
- Revision travels in the manifest; enforcing compare-and-swap or concurrency is the host’s responsibility.
- Never treat graph-only bundles as emittable workbooks; full bundles with missing/corrupt blobs fail closed on import.
