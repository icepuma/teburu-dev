# Teburu Property Graph Schema — `teburu.graph.v2`

- **Status:** Normative for schema `teburu.graph.v2`
- **Schema tag:** `teburu.graph.v2` (included in every node/edge ID derivation)
- **Implementation:** `crates/teburu-graph`
- **Related:** [ADR-0003](../adr/0003-graph-bundle-shape.md), [ADR-0027](../adr/0027-structural-graph-ids-and-threadless-graph.md), [docs/plan/README.md §2.3, §2.9](../plan/README.md)
- **File name:** this file keeps the name `graph-v1.md` so that existing links work. Version 2 differs from version 1 only in the ID rules of §4.1.

This document is the normative specification of the deterministic workbook property graph produced by `teburu-graph` from a `WorkbookDocument` plus parsed `teburu-formula` ASTs. The Rust types in `teburu-graph` implement this schema; the future bundle/wire layer encodes the same records as canonical JSON/NDJSON.

---

## 1. Logical model

The graph is an immutable set of records:

```text
Node {
  id: NodeId,                              // nd_<64 lowercase hex>, deterministic
  kind: NodeKind,                          // one of §2
  label: String,                           // deterministic human-readable label (not unique)
  properties: BTreeMap<String, GraphValue> // sorted by key
}

Edge {
  id: EdgeId,                              // ed_<64 lowercase hex>, deterministic
  from: NodeId,
  to: NodeId,
  kind: EdgeKind,                          // one of §3
  ordinal: u32,                            // multi-edge discriminator / occurrence ordinal
  properties: BTreeMap<String, GraphValue> // sorted by key
}
```

Multi-edges are allowed when they differ in `ordinal` (or endpoints/kind). An edge ID always includes source, target, edge kind, and ordinal, so parallel edges are distinct records.

### 1.1 Deterministic property values (`GraphValue`)

`GraphValue` is a typed portable value that maps to canonical JSON later:

| Variant | Meaning | Canonical JSON shape (future wire) |
|---|---|---|
| `Null` | explicit null | `null` |
| `Bool(bool)` | boolean | `true` / `false` |
| `Int(i64)` | signed 64-bit integer (counts, indexes, ordinals) | JSON integer |
| `Number(f64)` | finite IEEE-754 number; `NaN`/`±Infinity` forbidden | JSON number, no `NaN`/`Infinity` |
| `String(String)` | UTF-8 string | JSON string |
| `Array(Vec<GraphValue>)` | ordered array of property values | JSON array |
| `Map(BTreeMap<String, GraphValue>)` | string-keyed map in sorted key order | JSON object in sorted key order |

Invariants:

- Numeric values must be finite (`GraphValue::number` rejects non-finite; `validate_graph` rejects directly constructed non-finite numbers).
- Property maps are sorted by string key (`BTreeMap`); arrays preserve their semantic order (e.g. sorted function-name lists).
- Empty cells, Excel errors, and computed values are encoded with explicit `*_kind` discriminator strings next to the typed value; no implicit string/number coercion is performed by the graph.

---

## 2. Node kinds

Every node kind has a stable lowercase tag used in ID derivation. Node IDs are `nd_...` values derived by §4. Labels are deterministic strings and are not required to be unique.

### 2.1 `Workbook`

One root node per document.

- **Label:** workbook title when present and non-empty, otherwise the canonical `WorkbookId` string.
- **Required properties:**
  - `workbook_id: String` — canonical `wb_<64 hex>` supplied by the workbook/document.
  - `revision: String` — canonical base-10 `Revision` at projection time.
  - `calc_mode: String` — `automatic` | `manual` | `automatic_except_tables`.
  - `iterate: Bool`.
  - `iterate_count: Int`.
  - `iterate_delta: Number` (or `Null` only if a directly constructed invalid model contains a non-finite delta).
  - `full_calc_on_load: Bool`.
  - `date_system: String` — `1900` | `1904`.
  - `sheet_count: Int`.
  - `cell_count: Int` — total present stored cells across sheets.
  - `defined_name_count: Int`.
  - `table_count: Int`.
  - `external_workbook_count: Int` — declared external links.
- **Optional properties:** `title: String`, `creator: String`.

### 2.2 `Sheet`

One node per workbook sheet (worksheet, chart sheet, dialog sheet, or macro sheet), including empty sheets.

- **Label:** sheet name.
- **Required properties:**
  - `sheet_id: String` — canonical `sh_<64 hex>`.
  - `name: String` — raw sheet name.
  - `kind: String` — `worksheet` | `chart_sheet` | `dialog_sheet` | `macro_sheet`.
  - `visibility: String` — `visible` | `hidden` | `very_hidden`.
  - `tab_index: Int` — zero-based workbook tab order.
  - `cell_count: Int` — number of stored cells on the sheet.

### 2.3 `Cell`

One node per **present** stored cell (value cell, formula cell, or styled/metadata blank cell). Blank cells are never materialized; references to blank cells create compact `Range` nodes only.

- **Label:** `<sheet name>!<canonical A1 address>`.
- **Required properties:**
  - `sheet_id: String`.
  - `sheet_name: String`.
  - `address: String` — canonical A1 address (uppercase column, no `$`).
  - `content_kind: String` — `value` | `formula`.
- **Value-cell properties** (when `content_kind = value`):
  - `value_kind: String` — `empty` | `number` | `text` | `bool` | `error` (projection uses `non_finite` + `Null` if a directly constructed invalid `CellValue::Number` is non-finite).
  - `value: GraphValue` — `Null` for empty; `Number` for number; `String` for text; `Bool` for bool; canonical Excel error literal string (e.g. `#DIV/0!`) for error.
- **Formula-cell properties** (when `content_kind = formula`):
  - `formula_raw: String` — raw formula text exactly as stored on the cell (leading `=` preserved if present).
  - `formula_kind: String` — `normal` | `shared` | `array` | `data_table` | `dynamic_array`.
  - `formula_parse_status: String` — `parsed` | `unparseable` | `empty` (shared-formula members may have empty raw text).
  - `formula_opaque: Bool` — `true` when parse status is not `parsed`.
  - `formula_dynamic: Bool` — `true` when the parsed AST contains an `INDIRECT`/`OFFSET` call.
  - `formula_volatile: Bool` — `true` when the parsed AST calls a function in the projection's volatile list (`NOW`, `TODAY`, `RAND`, `RANDBETWEEN`, `RANDARRAY`, `OFFSET`, `INDIRECT`, `INFO`, `CELL`).
  - `formula_reference_count: Int` — number of `references` edges emitted for the cell.
  - Conditional parse-error properties when `formula_parse_status != parsed`: `formula_parse_error: String`, `formula_parse_error_code: String` (stable `teburu-formula` error code).
  - Conditional formula-metadata properties: `formula_shared_index: Int`, `formula_shared_master: String` (A1), `formula_range: String` (canonical core `RangeRef` display), `formula_data_table_2d: Bool`, `formula_data_table_row_input: Bool`.
  - Conditional cached-value properties when a cached value exists: `cached_value_kind: String`, `cached_value: GraphValue` (same encoding as value-cell properties).
  - Conditional function metadata arrays when non-empty: `dynamic_functions: Array<String>`, `volatile_functions: Array<String>` (case-normalized function base names, sorted lexicographically).
- **Optional cell metadata properties:** `style_index: Int`, `metadata_cm: Int`, `metadata_vm: Int`.
- **Opaque formulas:** unparseable/empty formula text preserves `formula_raw`, sets `formula_opaque = true`, emits no `references` edges, records a `TB-GRAPH-FORMULA-OPAQUE` warning diagnostic, and sets `formula_parse_status`/`formula_parse_error*`.

### 2.4 `Range`

An interned reference region, bounds, whole-row/column span, structured reference, 3D span, external reference, dynamic marker, or unresolved-name marker. Identical `RangeKey`s share one node (§5). Range nodes never expand blank cells and never become per-cell collections.

- **Label / `display`:** canonical display string (e.g. `Sheet1!A1:B2`, `Sheet1!A:C`, `Sheet1!1:3`, `Sheet1:Sheet3!A1`, `[Book.xlsx]Sheet1!A1`, `Table1[Amount]`, `INDIRECT("A1")`, `Sheet1!missingname`).
- **Required common properties:**
  - `form: String` — `cell` | `bounds` | `whole_columns` | `whole_rows` | `structured` | `three_d` | `external` | `dynamic` | `unresolved_name`.
  - `range_key: String` — canonical key string (`<form>|<scope>|<bounds or ->|<detail or ->`).
  - `display: String` — canonical display string.
  - `resolution: String` — `resolved` | `unresolved` | `external` | `dynamic`.
- **Form-specific required properties:**
  - `cell` / `bounds` / `whole_columns` / `whole_rows`:
    - `sheet: String` — canonical workbook sheet name when resolved; case-folded name when unresolved.
    - `bounds: String` — canonical normalized A1 bounds without `$` flags.
    - `top_left: String`, `bottom_right: String`, `row_count: Int`, `col_count: Int`, `cell_count: Int`.
    - Optional `sheet_id: String` when the sheet resolves.
  - `three_d`:
    - `start_sheet: String`, `end_sheet: String` (canonical when resolved, case-folded when missing).
    - `bounds: String`, `top_left: String`, `bottom_right: String`, `row_count: Int`, `col_count: Int`, `cell_count: Int`.
    - Optional when resolved: `start_sheet_id: String`, `end_sheet_id: String`, `sheet_ids: Array<String>` (all sheets in the resolved inclusive tab-order span).
  - `external`:
    - `workbook: String` — workbook qualifier as written without brackets (e.g. `1` or `Book.xlsx`).
    - `sheets: String` — sheet qualifier text (`Sheet1` or `Sheet1:Sheet3`).
    - Optional when bounds form: `bounds`, `top_left`, `bottom_right`, `row_count`, `col_count`, `cell_count`.
    - Optional for external defined names: `name: String` (case-folded name).
  - `structured`:
    - `specifier: String` — canonical specifier text (e.g. `[Amount]`, `[[#Headers],[Amount]]`).
    - `structured: String` — canonical full structured reference text (resolved canonical table name when the table is known).
    - Optional `sheet: String`, `sheet_id: String`, `table: String`, `table_id: Int`, `bounds`/bounds count properties when resolved, `anchor_row: Int | Null` for this-row references (`Null` when no formula cell anchor exists), `resolution_reason: String` when unresolved.
  - `dynamic`:
    - `dynamic_function: String` — `INDIRECT` or `OFFSET`.
    - `call: String` — canonical call expression text.
  - `unresolved_name`:
    - `name: String` — case-folded defined name text.
    - Optional scope fields: `sheet: String` for single-sheet/unqualified scope, or `start_sheet`/`end_sheet` for a 3D qualifier.

`Range` resolution and forms are produced deterministically from the referencing context and workbook model; no runtime value lookup or external workbook access occurs during projection. External and dynamic ranges are terminal and are never expanded into cells.

### 2.5 `DefinedName`

One node per workbook- or sheet-scoped defined name, including hidden/built-in names.

- **Label:** `name` for workbook scope; `<sheet name>!<name>` for sheet scope.
- **Required properties:**
  - `name: String` — raw defined name.
  - `scope: String` — `workbook` | `sheet`.
  - `refers_to: String` — raw formula/reference text preserved verbatim.
  - `refers_to_status: String` — `reference` (parsed with at least one definition target), `constant` (parsed with no reference targets), or `opaque` (parse failed; raw text preserved).
  - `defines_count: Int` — number of `defines` edges emitted.
  - `hidden: Bool`, `builtin: Bool`.
  - `has_dynamic_reference: Bool`, `has_volatile_reference: Bool`.
- **Conditional properties:**
  - Sheet scope: `scope_sheet_id: String`, `scope_sheet_name: String`.
  - Opaque `refers_to`: `refers_to_parse_error: String`, `refers_to_parse_error_code: String` and a `TB-GRAPH-NAME-OPAQUE` warning diagnostic.
  - Dynamic/volatile references present: `dynamic_functions: Array<String>`, `volatile_functions: Array<String>` (sorted).
- **Optional properties:** `comment: String`.

Defined-name `refers_to` text is parsed with `teburu_formula::parse_formula` (leading `=` accepted). Unqualified references in a sheet-scoped name use that sheet as context; unqualified references in a workbook-scoped name use the first sheet in tab order as context (deterministic).

### 2.6 `Table`

One node per worksheet table (`ListObject`).

- **Label:** table name.
- **Required properties:**
  - `table_id: Int` — model table id (`u32` as integer).
  - `name: String`.
  - `sheet_id: String`, `sheet_name: String`.
  - `range: String` — canonical core `RangeRef` display (e.g. `A1:B3`).
  - `header_row_count: Int`, `totals_row_count: Int`.
  - `column_count: Int`.
  - `has_header_row: Bool`, `has_totals_row: Bool`.

### 2.7 `TableColumn`

One node per table column, ordered by table column index.

- **Label:** `<table name>[<column name>]`.
- **Required properties:**
  - `table_id: Int`, `table_name: String`.
  - `column_id: Int` — model column id.
  - `name: String`.
  - `column_index: Int` — zero-based column position.
  - `has_calculated_formula: Bool`.
- **Optional properties:**
  - `calculated_column_formula: String` (raw text), `calculated_column_formula_kind: String` (formula kind name).
  - `totals_row_function: String`, `totals_row_label: String`.

### 2.8 `ExternalWorkbook`

One node per declared workbook external link and per undeclared external workbook qualifier referenced by formulas/names. External targets are recorded but never followed implicitly.

- **Label:** target/qualifier string (`target` property).
- **Required properties:**
  - `target: String` — declared link target exactly as stored, or case-folded qualifier for an undeclared synthetic node.
  - `declared: Bool`.
  - `status: String` — `declared` | `undeclared`.
  - `sheet_names: Array<String>` — cached external sheet names from the declared link; empty for undeclared nodes.
- **Conditional/optional properties:**
  - Declared links: required `index: Int` (1-based external link index); optional `relationship_id: String`, `target_mode: String` (`internal` | `external`).

---

## 3. Edge kinds

All edges are directed. Edge IDs are derived by §4 including `ordinal`.

### 3.1 `contains`

Structural containment; no properties.

| From | To | Ordinal |
|---|---|---|
| `Workbook` | `Sheet` | zero-based sheet `tab_index` |
| `Sheet` | `Cell` | `0` (unique per target cell) |
| `Workbook` | `DefinedName` (workbook scope) | `0` |
| `Sheet` | `DefinedName` (sheet scope) | `0` |
| `Sheet` | `Table` | `0` |
| `Table` | `TableColumn` | zero-based column index |
| `Workbook` | `ExternalWorkbook` (declared or undeclared) | `0` |

### 3.2 `references`

Formula cell → referenced target (`Range` or `DefinedName` node). Static formula references and dynamic markers are emitted in deterministic AST traversal pre-order; occurrence ordinals start at `0` per source formula cell and increase by one per emitted occurrence.

- **Target selection:**
  - Cell/range/whole-column/whole-row/3D/external/structured/dynamic/unresolved-name syntax targets a `Range` node.
  - A resolved defined-name reference targets the `DefinedName` node (whose `defines` edges reach its targets).
  - An unresolved defined-name reference targets a `Range` node with `form = unresolved_name`.
- **Required properties:**
  - `reference_kind: String` — `cell` | `range` | `whole_columns` | `whole_rows` | `structured` | `three_d` | `external` | `defined_name` | `dynamic`.
  - `marker: String` — `static` | `dynamic`.
  - `resolution: String` — `resolved` | `unresolved` | `external` | `dynamic`.
- **Optional properties:** `spill: Bool` (`true` for references inside a spill `#` operand).
- **Occurrence rules:**
  - `A1:B2` (range operator combining compatible operands) is one combined reference occurrence; union/intersection operands are emitted as separate occurrences; `@`/unary/percent wrappers traverse their operand; array constants contain no references.
  - `INDIRECT`/`OFFSET` calls emit a `dynamic` marker occurrence for the call (before traversing arguments); static arguments (e.g. `OFFSET`'s base reference) are still emitted as static occurrences.
  - Function callee names are never treated as defined-name references. `LET`/`LAMBDA` bound names and any `_xlpm.`-prefixed names are skipped as locals.
  - Absolute `$` flags do not affect the target `Range` key. Unqualified references use the formula cell's sheet; sheet-qualified names resolve sheet-scoped names first then workbook-scoped names.
  - Structured references resolve against the named table, or the unique table containing the formula cell for table-less `[@...]`/column forms; this-row references require the formula cell row as anchor (the anchor row participates in the `RangeKey`).
  - Subtotal/compound structured specifiers resolve to a single rectangular range when row/column intervals are contiguous; unresolved/unknown tables, columns, missing headers/totals, non-contiguous compounds, or out-of-table this-row anchors become unresolved structured ranges with `resolution_reason`.
  - Multi-edges: the same formula may reference the same target multiple times; occurrences are distinguished by `ordinal`.

### 3.3 `defines`

Defined name → target (`Range` or another `DefinedName` node). Occurrence ordinals start at `0` per defined name in AST traversal pre-order. Properties are the same required/optional reference-occurrence properties as `references` (`reference_kind`, `marker`, `resolution`, optional `spill`). Constant names emit no `defines` edges. Defined-name cycles are represented faithfully and handled safely by traversal.

### 3.4 `table_region`

`Table` → `Range` covering the table's full normalized bounds (including header/totals rows when present). Ordinal `0`, no properties. The range node uses the same interning key/form as an equivalent ordinary single-sheet range.

### 3.5 `column_region`

`TableColumn` → `Range` covering the full table rows of that column (header through totals rows when present). Ordinal `0`, no properties.

### 3.6 `structured_table`

`Range` (form `structured`, table resolved) → `Table`. Ordinal `0`, no properties. This links the structured reference range to its table even when the specifier itself is unresolved (e.g. unknown column), because the table was identified.

### 3.7 `external`

`Range` (form `external`) → `ExternalWorkbook`. Ordinal `0`.

- **Required properties:** `declared: Bool` — whether the external qualifier matched a declared workbook external link.
- **Matching rule:** a numeric qualifier matching a declared 1-based link index, or a qualifier matching (case-insensitively) a declared target or target basename. Undeclared external references create a deterministic synthetic `ExternalWorkbook` (`declared = false`, target case-folded) and emit a `TB-GRAPH-EXTERNAL-UNDECLARED` warning.

### 3.8 `spill` (additive computation-overlay edge kind)

Emitted only by the calc-aware computation overlay merge (§6.1); base projection never emits it.

| From | To | Ordinal | Meaning |
|---|---|---|---|
| `Cell` (spill anchor) | `Range` (spill bounds, including anchor) | `0` | Intended/actual spill rectangle and status (`spilled`/`obstructed`/`limit_exceeded`). |
| `Cell` (spill anchor) | synthetic computed `Cell` (owned spill child) | `1 + child_index` | Direct anchor↔child relationship in row-major child order. |

- **Required properties (both roles):** `spill_role: String` (`range` | `child`), `spill_status: String` (`spilled` | `obstructed` | `limit_exceeded`), `calc_overlay: Bool` (`true` marks overlay-added properties/edges for idempotent incremental updates).
- **Range edge optional properties:** `sheet_id`, `sheet_name`, `anchor` (A1), `bounds` (normalized A1), `rows: Int`, `cols: Int`, `child_count: Int`, `obstructed_by: String` when obstructed.
- **Child edge optional properties:** `spill_owner` (anchor A1), `row_offset: Int`, `col_offset: Int`, `child_index: Int`.
- **Synthetic child cells:** overlay-created `Cell` nodes carry the normal cell required properties (`content_kind = "value"` with the computed scalar as `value_kind`/`value`, or empty when computed values are omitted), plus `calc_overlay = true`, `calc_provenance = "computed"`, `calc_authored = false`, `calc_computed = true`, `calc_flags` including `spill_child`, and spill-owner properties. They are contained by their `Sheet` via a `contains` edge marked `calc_overlay = true`.

### 3.9 Dynamic resolved dependency edges (computation overlay)

After evaluation, resolved `INDIRECT`/`OFFSET` references are added as additional `references` edges with `marker = "dynamic"`, `resolution = "resolved"`, `dynamic_function`, `resolved_by_evaluation = true`, and `calc_overlay = true`. Their ordinals start after the formula's static `references` edges in deterministic order `(dependent, function, target sheet id, target sheet name, bounds)`. `formula_reference_count` is updated to include them and `calc_dynamic_reference_count` records the added count. Base static/dynamic-marker edges are unchanged.

---

## 4. Deterministic identifiers and ordering

### 4.1 ID derivation

An ID is 32 bytes. Its text form is `nd_` or `ed_` followed by 64 lowercase hexadecimal digits. Most IDs are a digest. The most numerous records have a structural ID that needs no digest per record.

#### Hashed IDs

Hashed IDs use the core domain-separated SHA-256 helpers:

- `NodeId::derive_typed(kind_tag, parts)` (domain `teburu.id.v1.node`, prefix `nd_`)
- `EdgeId::derive_typed(edge_kind_tag, parts)` (domain `teburu.id.v1.edge`, prefix `ed_`)

The core framing length-prefixes every domain/part; each graph derivation passes `teburu.graph.v2` as the first hashed part after the kind tag. All parts are UTF-8 canonical strings:

| Record | Kind tag | Parts after `teburu.graph.v2` |
|---|---|---|
| `Workbook` node | `workbook` | workbook ID string |
| `Sheet` node | `sheet` | workbook ID, sheet ID string |
| `Range` node (not a point, see below) | `range` | workbook ID, `form`, `sheet_scope.canonical_string()`, bounds A1 or empty, `detail` or empty |
| `DefinedName` node | `defined_name` | workbook ID, `workbook` \| `sheet`, (sheet ID for sheet scope), case-folded name |
| `Table` node | `table` | workbook ID, case-folded table name |
| `TableColumn` node | `table_column` | workbook ID, case-folded table name, case-folded column name |
| `ExternalWorkbook` (declared) | `external_workbook` | workbook ID, `declared`, decimal link index, target |
| `ExternalWorkbook` (undeclared) | `external_workbook` | workbook ID, `undeclared`, case-folded target |
| Edge other than `contains` and `references` | edge kind tag (`defines`, `table_region`, `column_region`, `structured_table`, `external`, `spill`) | source `NodeId`, target `NodeId`, decimal `ordinal` |

#### Structural IDs

A structural ID has four fields:

```text
scope[0..16] || u32_be(row) || u32_be(col) || u32_be(ordinal) || 00 00 00 00
```

`scope` is the first 16 bytes of one digest per scope. The digest uses the same framing, kind tag and `teburu.graph.v2` part as a hashed ID. IDs of one scope sort by row, column and ordinal.

| Record | Scope digest: kind tag, parts after `teburu.graph.v2` | Row and column | Ordinal |
|---|---|---|---|
| `Cell` node | `cell`: workbook ID, sheet ID string | cell address | `0` |
| `Range` node for a point | `range`: workbook ID, `cell`, `sheet_scope.canonical_string()` | cell address | `0` |
| `contains` edge | `contains`: source `NodeId` bytes, bytes 0 to 15 of the target `NodeId` | bytes 16 to 23 of the target `NodeId` | edge `ordinal` |
| `references` edge | `references`: bytes 0 to 15 of the source `NodeId` | bytes 16 to 23 of the source `NodeId` | edge `ordinal` |

- A point is a `Range` with `form = cell`, a `Single` sheet scope, one cell as bounds and no `detail`.
- The edge scope digests take raw ID bytes as parts, not ID text.
- A `references` edge ID does not contain its target. Source and ordinal identify the edge, because ordinals are unique per source cell (§3.3, §3.8).
- A `contains` edge to a cell takes the row and column of that cell. For other targets, the same bytes are part of the target digest.

Rules and stability:

- The document's user-supplied `WorkbookId` is part of every derivation; identical semantic inputs under the same workbook ID derive identical IDs.
- Re-importing identical document bytes produces identical IDs.
- IDs depend only on semantic identity, not on cell/table/name insertion order or hash-map iteration.
- Editing a cell value or replacing a formula in the same cell keeps that cell node ID and all unrelated node IDs stable. A `references` edge keeps its ID when the formula edit changes its target. Range nodes that are no longer referenced after rebuild are removed, while surviving semantic entities retain IDs.
- `Range` IDs ignore `$` absolute flags and use resolved canonical sheet/table names; unresolved sheet/name/table tokens are case-folded for identity. Structured references include the formula anchor row in the key only for this-row specifiers.
- Changing any derivation rule or the graph schema tag requires a new schema version (`teburu.graph.v3`); v2 IDs must not silently drift.
- Schema `teburu.graph.v1` hashed every ID, including the records in the structural table, and included the target in every edge ID. Its records stay valid in a version 1 bundle. See [ADR-0027](../adr/0027-structural-graph-ids-and-threadless-graph.md).

### 4.2 Ordering

- `nodes` are stored in strictly ascending `NodeId` order; `edges` in strictly ascending `EdgeId` order.
- Property maps are `BTreeMap`s. Internal indexes preserve deterministic output order.
- Outgoing adjacency lists are sorted by `(to NodeId, edge kind declaration order, ordinal, edge id)`; incoming adjacency lists by `(from NodeId, edge kind declaration order, ordinal, edge id)`.
- Diagnostics are sorted by `teburu_core::Diagnostic` ordering (code, severity, category, primary, message, related, notes) and deduplicated.
- Traversal outputs are sorted by ascending `NodeId` unless documented otherwise (topological order uses deterministic `NodeId` tie-break).
- Sheet order is semantically meaningful (`tab_index`, 3D spans) and follows workbook tab order; insertion order of cells, tables, and defined names does not affect graph content.

---

## 5. Range key and interning

`RangeKey` is the stable interning key:

```text
RangeKey {
  form: RangeForm,
  sheet_scope: RangeSheetScope,
  bounds: Option<RangeBounds>,
  detail: Option<String>,
}
```

- `RangeBounds` is normalized and `$`-flag independent: `Cells { top_left, bottom_right }` (ascending, min/max normalized), `WholeColumns { first_col, last_col }`, or `WholeRows { first_row, last_row }`. Single-cell bounds use `form = cell`; multi-cell rectangles use `form = bounds`; whole columns/rows have their own forms.
- `RangeSheetScope` is one of:
  - `Single(name)` — canonical workbook sheet name when resolved, otherwise case-folded unresolved name;
  - `ThreeD { start, end }` — canonical/folded sheet names;
  - `External { workbook, sheets }` — qualifier text as written;
  - `None` — no sheet scope (table-less unresolved structured reference or dynamic marker).
- `detail` carries:
  - structured: canonical structured reference text plus `@row=<N>` (or `@row=none` when no anchor) for this-row specifiers;
  - external: `name:<folded>` for external defined names;
  - dynamic: canonical call expression text;
  - unresolved_name: case-folded name;
  - otherwise absent.
- `sheet_scope.canonical_string()` formats as `single:<name>`, `3d:<start>:<end>`, `external:<workbook>!<sheets>`, or `none`.
- `RangeKey::canonical_string()` formats as `<form>|<scope>|<bounds or ->|<detail or ->` and is stored in the node's `range_key` property.

Identical keys always resolve to one `Range` node with identical properties (properties are derived solely from the key, workbook model metadata, and deterministic resolution). Range nodes are compact: a range spanning `A1:XFD1048576` is one node with computed counts, never per-cell nodes or per-cell edges. Table/column regions and ordinary references to identical single-sheet regions share the same node when their normalized bounds/form/scope match.

---

## 6. Projection rules

`WorkbookGraph::from_document(&WorkbookDocument)` returns `GraphBuildResult { graph, diagnostics }` (also exposed as `build_workbook_graph`).

1. Create the `Workbook` node from document/workbook metadata and settings.
2. For each sheet in tab order: create `Sheet`, `contains` from workbook with ordinal `tab_index`, and for each stored cell in row-major order create `Cell` with `contains` from the sheet; index cells by `(sheet_id, address)`.
3. Create `DefinedName`, `Table`, `TableColumn`, and declared `ExternalWorkbook` nodes and structural `contains` edges.
4. For each table/column, intern the table-region/column-region `Range` nodes and add `table_region`/`column_region` edges.
5. For each defined name, parse `refers_to` with `teburu_formula::parse_formula`, extract static/dynamic references with the name's sheet context (sheet-scoped sheet, or first sheet for workbook scope), add `defines` edges, and set `refers_to_status`, `defines_count`, dynamic/volatile properties. Parse failures produce `opaque` status and a `TB-GRAPH-NAME-OPAQUE` warning.
6. For each formula cell, parse `formula_raw` with `teburu_formula::parse_formula` (leading `=` accepted), extract references with the formula cell's sheet and address anchor, intern/create target `Range`/`DefinedName` nodes and `references` edges, and set formula parse/dynamic/volatile/reference-count properties. Parse failures/empty text produce opaque properties and a `TB-GRAPH-FORMULA-OPAQUE` warning; raw text is always preserved.
7. Resolve structured references against the workbook table model:
   - `[Column]` resolves to the column's data rows (header and totals excluded).
   - `[[#Headers],...]`, `[[#Totals],...]`, `[[#Data],...]`, `[[#All],...]`, and `[#This Row]`/`@` resolve to the corresponding table/column rectangle when contiguous; this-row forms use the formula cell row anchor.
   - Unknown tables/columns or non-contiguous/resolvable-impossible forms remain `unresolved` with a deterministic `resolution_reason` and warning.
8. External references create `external` ranges linked to declared or synthetic `ExternalWorkbook` nodes; undeclared links warn (`TB-GRAPH-EXTERNAL-UNDECLARED`).
9. Unresolved static references (missing sheet, reversed/missing 3D span, unknown defined name/table/column, out-of-table anchor) emit `TB-GRAPH-REFERENCE-UNRESOLVED` warnings and unresolved target nodes; dynamic `INDIRECT`/`OFFSET` references emit dynamic markers without warnings.
10. Finalize deterministic sorted node and edge vectors. Build indexes,
    adjacency lists and derived cell dependencies on demand. Implementations
    can combine cell creation and reference extraction in a single pass.
    The [native row batches](../PERFORMANCE.md#full-size-checks) share the
    same range interning and ordering rules.

### 6.1 Calc-aware computation overlay merge (`M7-01`/`M7-02`)

`teburu-graph` exposes `GraphComputationOverlay` and `WorkbookGraph::apply_computation_overlay(workbook, overlay)` plus `build_workbook_graph_with_overlay`, `build_workbook_graph_from_workbook_with_overlay`, and `WorkbookGraph::{from_workbook, from_workbook_with_revision}`. `teburu-calc` constructs overlays from bound dependencies and `WorkbookEvaluation`/`WorkbookSession` (`computation_overlay_from_evaluation`, `computation_overlay_from_session`).

The merge is deterministic and **incremental/idempotent**: it strips any prior overlay (`calc_*` properties except base `calc_mode`, nodes/edges marked `calc_overlay = true`) and re-applies the supplied overlay, so updating an existing enriched graph after edits/recalc produces exactly the same nodes/edges as rebuilding from a fresh base projection. Base graph records, IDs, range interning, ordering, and traversal semantics are unchanged.

Overlay data is additive within `teburu.graph.v2`:

- **Workbook node properties:** `calc_revision: Int`, `calc_epoch: Int`, `calc_dirty: Bool`, `calc_values_persisted: Bool`, `calc_overlay_version: Int` (`1`).
- **Cell node properties (stored cells):** `calc_authored: Bool`, `calc_computed: Bool`, `calc_dirty: Bool`, `calc_provenance: String` (`authored` | `computed` | `authored_and_computed` | `none`), `calc_revision: Int`, `calc_epoch: Int`, `calc_flags: Array<String>` (sorted subset of `dynamic`, `volatile`, `capability`, `host`, `external`, `unresolved`, `spill_anchor`, `spill_child`, `error`, `dirty`), optional `calc_computed_value_kind: String` + `calc_computed_value: GraphValue` (only when computed values are persisted), optional sorted function arrays `calc_dynamic_functions`, `calc_volatile_functions`, `calc_capability_functions`, `calc_host_functions`, optional `calc_unresolved_references: Int`, optional spill-owner/anchor fields (`calc_spill_owner_sheet_id`, `calc_spill_owner_address`, `calc_spill_bounds`, `calc_spill_rows`, `calc_spill_cols`, `calc_spill_status`, `calc_spill_child_count`, `calc_spill_obstructed_by`).
- **New edge kind:** `spill` (§3.8).
- **Resolved dynamic references:** extra `references` edges (§3.9).

Overlay-added nodes/edges carry `calc_overlay = true`; all other additive properties use the `calc_` prefix (the pre-existing base `calc_mode` property is never treated as overlay state). Consumers must ignore unknown `calc_*` properties additively. When optimizing persisted output, `GraphComputationOverlay::without_computed_values()` omits `calc_computed_value*` (and spill-child values) but retains provenance, markers, dirty flags, revision/epoch, dynamic edges, and spill links. Adding required properties, changing ID derivation, or changing `spill`/overlay ordinal rules requires a new graph schema version; v1 readers of bundles fail closed on unknown edge kinds/structural fields, while additive property keys remain forward-compatible inside property maps.

### 6.2 Diagnostics (stable codes)

All projection diagnostics have category `graph` (`DiagnosticCategory::Graph`) and severity `warning`:

| Code | Meaning | Primary location |
|---|---|---|
| `TB-GRAPH-FORMULA-OPAQUE` | Formula raw text could not be parsed or was empty; no static references extracted. | Formula cell |
| `TB-GRAPH-NAME-OPAQUE` | Defined name `refers_to` text could not be parsed. | Context sheet |
| `TB-GRAPH-REFERENCE-UNRESOLVED` | Static reference target could not be resolved (sheet/name/table/column/3D/structured). | Formula cell or context sheet |
| `TB-GRAPH-EXTERNAL-UNDECLARED` | External reference did not match a declared workbook external link. | Formula cell or context sheet |

---

## 7. Indexes, views, memory, and complexity

`WorkbookGraph` is immutable and exposes:

- **Nodes/edges:** `nodes()`, `edges()` (ID-sorted slices); `node(&NodeId)`, `edge(&EdgeId)` (binary search, O(log N)); `nodes_of_kind`, `node_ids_of_kind`, `edges_of_kind`.
- **Domain lookups:** `workbook_node`, `sheet_node(&SheetId)`, `sheet_node_by_name(&str)` (case-insensitive), `cell_node(&SheetId, CellAddr)`, `cell_node_id`, `cell_node_by_name`, `cell_node_by_a1`, `range_node(&RangeKey)`, `range_node_id`, `range_keys()` (sorted key iteration), `range_key_for_node(&NodeId)` (O(log R)).
- **Adjacency:** `outgoing_edges(&NodeId)` / `incoming_edges(&NodeId)` iterate deterministic sorted adjacency slices; `neighbors(&NodeId)` returns sorted deduplicated adjacent node IDs; unknown node IDs yield empty results.
- **Range membership:** resolved range nodes store compact `(sheet_ids, bounds)` coverage. Present cells are queried through per-sheet `BTreeMap<CellAddr, NodeId>` address indexes; blank cells are never stored or expanded.
- **Derived cell dependency indexes:** compact sorted vectors of precedent/dependent present-cell indices for each cell, built from `references` edges, resolved range membership, and `defines` chains. They are internal indexes, not graph nodes/edges, and only contain links between present cells.

Nodes and edges use sorted vectors. A prefix directory narrows the search
for a node during traversal. The lookup compares the full ID even when only
one node has that prefix. Incoming and outgoing edges each use a flat vector
of edge positions and an offset per node. These indexes use O(N + E) space.
Range membership uses O(R) records. Derived dependency links can be dense
but only connect present cells. `memory_estimate_bytes()` estimates the
storage in use without forcing construction of the traversal indexes.

`PackedGraph` is an alternative in-memory representation of v1. It stores
the full SHA-256 digests, typed cell and point data, shared sheet metadata,
edge positions and occurrence ordinals. Both adjacency directions and ID
order are ready at construction. The borrowed record views expose this
layout. Conversion to owned records formats labels, IDs and property maps
without parsing formulas again. General projections keep their v1 records
and diagnostics. The wire format is unchanged.


Complexity summary:

- Graph construction: O((N_cells + N_refs + N_tables + N_names) log N + range cell-coverage queries log N_cells + dependency links). Range-to-cell resolution uses `BTreeMap` range scans filtered to bounds, touching only present cells in bounds.
- Lookups: O(log N) by ID/range key/sheet/cell; kind iteration O(k); adjacency iteration O(degree).
- Direct precedents/dependents: precomputed cell dependency adjacency for cells (O(degree) plus output clone); non-cell range/name/table queries proportional to covered present cells/degree.
- Transitive precedents/dependents and impact: O(V + E) over the reachable cell dependency subgraph using iterative BFS with visited sets (output sorted O(V log V) due `BTreeSet`).
- SCC (`strongly_connected_components`) and cycles (`cycles`/`has_cycle`): iterative Kosaraju O(V + E) over present cells; deterministic ordering; safe on deep graphs.
- Topological order: Kahn's algorithm with a min-heap keyed by `NodeId` order, O((V + E) log V); returns `TopologicalOrderError { cycles }` on cyclic graphs.
- Neighborhood: O(V_depth + E_depth + k log k) over all graph edge kinds; induced subgraph O(N_selected log N + E_selected); `subgraph(seeds, None)` induced by seeds, `subgraph(seeds, Some(d))` induced by both-direction neighborhood up to depth `d`.

---

## 8. Traversal semantics

### 8.1 Dependency edges and range resolution

Semantic dependency traversal follows `references` and `defines` edges and resolves targets to **present `Cell` nodes**:

- A formula cell `references` edge to a resolved `Range` (cell, bounds, whole column/row, resolved 3D span, resolved structured range) resolves to all present cells whose `(sheet, address)` lies inside the range's resolved `(sheet_ids, bounds)`.
- A `references` edge to a `DefinedName` follows its `defines` edges (cycle-safe) to target ranges/names and then to present cells.
- External, dynamic, unresolved, and blank-only targets contribute no present cells.
- Table/column region links and structural `contains` edges are **not** cell-dependency edges; they are available through raw adjacency/neighborhood/subgraph traversal.

### 8.2 APIs

- `direct_precedents(node)`:
  - Cell → present precedent cells;
  - Range/Table/TableColumn → present cells covered by resolved region;
  - DefinedName → present cells reached via `defines`;
  - others/unknown → empty. Result sorted by `NodeId`.
- `direct_dependents(node)`:
  - Cell → formula cells whose resolved direct precedents include the cell;
  - Range/Table/TableColumn → formula cells with a direct `references` edge to the node plus formula cells depending on present cells in its region;
  - DefinedName → formula cells with a `references` edge to the name;
  - others/unknown → empty. Result sorted by `NodeId`.
- `transitive_precedents(node)` / `transitive_dependents(node)`: all reachable cells excluding the starting node itself (even in cycles), sorted by `NodeId`; iterative BFS, cycle-safe.
- `impact_set(inputs)`: all cells that depend directly or transitively on any input, excluding input nodes, deduplicated and sorted by `NodeId`.
- `strongly_connected_components()`: all present cells partitioned into SCCs; components and members sorted deterministically.
- `cycles()`: cyclic SCCs (size > 1 or self-reference); sorted deterministically. `has_cycle()` reports whether any exist.
- `topological_order()`: deterministic topological ordering of all present cells with dependencies before dependents; ready cells selected by ascending `NodeId`. Returns `Err(TopologicalOrderError { cycles })` when cycles exist.
- `neighborhood(seeds, depth, direction)`: BFS over all graph edge kinds (`outgoing`, `incoming`, or `both`) up to `depth`; unknown seeds ignored; sorted `NodeId`s.
- `induced_subgraph(nodes)`: nodes/edges induced by selected nodes (unknown ignored), sorted by IDs.
- `subgraph(seeds, depth)`: `None` = induced by seeds; `Some(d)` = induced subgraph of the both-direction neighborhood of depth `d`.

All traversal methods handle unknown node IDs, cycles, and empty graphs without panicking or looping indefinitely.

---

## 9. Validation invariants

`validate_graph(nodes, edges)` (and `WorkbookGraph::validate()`) checks:

1. Node IDs are unique and sorted strictly ascending; edge IDs are unique and sorted strictly ascending.
2. Every edge endpoint (`from`, `to`) refers to an existing node.
3. Every property value is a valid `GraphValue` (finite numbers, recursively valid arrays/maps).
4. Required schema properties listed in §2 are present with the expected `GraphValue` type, including value/formula discriminator fields, defined-name scope fields, form-specific range geometry/classifier fields, reference metadata on `references`/`defines`, `declared` on `external` edges, and `spill_status`/`spill_role` on `spill` edges.

Violations are returned deterministically as `GraphInvariantError` values (`DuplicateNodeId`, `DuplicateEdgeId`, `NodesNotSorted`, `EdgesNotSorted`, `MissingEdgeEndpoint`, `InvalidPropertyValue`, `MissingRequiredProperty`, `PropertyTypeMismatch`).

Projection guarantees all invariants for valid `WorkbookDocument`s; malformed formula text, missing sheets/names/tables, unusual structured references, or invalid external links never panic and are represented deterministically with opaque/dynamic/unresolved markers and diagnostics.

---

## 10. Versioning and compatibility

- Schema version `teburu.graph.v2` is identified by `GRAPH_SCHEMA_ID = "teburu.graph.v2"` and is included in every ID derivation.
- Within v1, optional properties may be added additively; consumers must tolerate unknown properties (canonical wire encoding sorts property keys and preserves all values). Existing property names, types, node/edge kinds, ordinal rules, and ID derivation inputs are frozen for v1. The computation overlay adds the additive `spill` edge kind and `calc_*` properties without changing existing IDs, required properties, or base projection output; older bundle readers that do not know `spill` fail closed, while newer readers validate and preserve it.
- Any change to required properties, ID derivation inputs, range interning keys, or traversal/ordinal semantics requires a new schema version and new schema tag; v1 bundles remain readable under v1 rules.
- User-supplied workbook IDs are preserved in node properties and in all derived IDs; re-importing identical bytes derives identical graph IDs, and graph equality is structural over sorted nodes/edges and diagnostics.
