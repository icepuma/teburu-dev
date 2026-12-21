# ADR-0027: Structural graph IDs (graph schema v2) and a graph crate without threads

- **Status:** Proposed
- **Date:** 2026-12-21
- **Deciders:** Teburu project owner (@icepuma)
- **Related:** [ADR-0003](0003-graph-bundle-shape.md) · [ADR-0005](0005-targets-and-determinism.md) · [ADR-0012](0012-performance-first.md) · [ADR-0015](0015-foundation-crates-and-module-ownership.md) · [ADR-0024](0024-wasm-ts-facade-and-target-matrix.md) · [graph-v1.md](../schema/graph-v1.md) · [bundle-v1.md](../schema/bundle-v1.md) · [MIGRATION.md](../MIGRATION.md)

## Context

`teburu-graph` starts its own threads in four places: the row-band projection, two sorts of nodes and edges by ID, and the release of a large graph. All four are compiled out on `wasm32`. The thread counts are fixed in the code. A host cannot set them.

This causes three problems.

- **WebAssembly cannot use them.** Wasmtime does not implement shared-everything threads and has removed the older `wasi-threads` option. A graph export on WASI was about ten times slower than native before this work.
- **Hosts cannot control them.** A Spark task or a server request already owns one core. Extra threads per call oversubscribe the machine. Other resources in Teburu are injected by the host ([ADR-0005](0005-targets-and-determinism.md)).
- **They hide the real costs.** Every node and edge ID is a SHA-256 digest. Digests are in random order, so the graph must be sorted by ID afterwards. Sorting, adjacency and record reads then move through memory in random order.

A cell is already identified by its sheet and address. An edge from a cell is identified by its source cell, kind and ordinal. Hashing these values adds no information.

### Measurements

All figures are from one machine (Apple M4 Pro, 12 cores, wasmtime 52) and one workload: the dense benchmark workbook with one sheet. The scale example in `teburu-bench` produced them. "Before" is schema v1 with threads on native. "After" is this decision as implemented, with no threads.

| Operation | Native before | Native after | WASI before | WASI after |
|---|---:|---:|---:|---:|
| Packed graph, all records and indexes, 5 MB | 202 ms | 155–174 ms | 1,259 ms | 174–183 ms |
| Dependency graph and two lookups, 5 MB | 81 ms | 54–58 ms | 144 ms | 73 ms |
| Owned graph with all property records, 1 MB | 142 ms | 140 ms | 632 ms | 213 ms |
| Owned graph with records and traversal indexes, 1 MB | 185 ms | 182 ms | 673 ms | 265 ms |

A range gives the lowest and the highest of the runs.

A second workbook has 8 sheets of 4,000 rows. Each sheet has a table, references to the next sheet, row ranges and structured references. It takes the general projection.

| Operation | Native before | Native after | WASI before | WASI after |
|---|---:|---:|---:|---:|
| Owned graph with all property records | 875 ms | 464 ms | 1,646 ms | 687 ms |
| Packed graph, all records read | 1,250 ms | 563 ms | 2,083 ms | 865 ms |

One case was slow in the v1 code. When every row of a table reads a whole column, the dependency index listed each pair of cells, so time and memory grew with the square of the row count. With 8 sheets of 2,000 such rows, the packed graph took 5.0 s. Section 6 of the decision removes this. The same graph now takes 245 ms on native and 369 ms on WASI.

Removing the threads alone made the owned graph slower on native (242 ms for the third row). A profile showed that about half of its time was allocating and releasing strings: one label, six property keys and five string values per cell. Section 5 of the decision removes most of these allocations.

A bundle ZIP of the same workbook shrank from 18 MB to 5.7 MB, because structural IDs compress well.

Other options were measured on the same workload and are listed under Alternatives.

## Decision

### 1. No threads in `teburu-graph`

`teburu-graph` does not start threads. It has no `std::thread` use and no code that differs between `wasm32` and other targets. A graph call uses the thread that called it.

This decision removes no functionality. Graph content, queries, traversals, record order rules and export formats stay the same. Only ID values change, as described below.

The project owner chose to remove all four threaded sites at once.

### 2. Graph schema `teburu.graph.v2` with structural IDs

`graph-v1.md` requires a new schema version for any change to an ID rule. This ADR introduces `teburu.graph.v2`.

An ID keeps its type and its text form. It is still 32 bytes, written as `nd_` or `ed_` followed by 64 lowercase hexadecimal digits. Parsers, DTOs and JSON Schemas for the ID text do not change.

For the records below, the 32 bytes are built from fields. They are not a digest of the whole identity.

| Record | Bytes 0–15 | Bytes 16–31 |
|---|---|---|
| `Cell` node | Scope prefix for `cell`, workbook ID and sheet ID | Row, column, zero ordinal, zero padding |
| `Range` node for one cell on a named sheet | Scope prefix for `range`, workbook ID, form and sheet scope | Row, column, zero ordinal, zero padding |
| `contains` edge | Scope prefix for `contains`, the source ID and bytes 0–15 of the target ID | Bytes 16–23 of the target ID, ordinal, zero padding |
| `references` edge | Scope prefix for `references` and bytes 0–15 of the source ID | Bytes 16–23 of the source ID, ordinal, zero padding |

- A **scope prefix** is the first 16 bytes of a SHA-256 digest over the kind tag, `teburu.graph.v2` and the listed parts. It uses the existing domain-separated framing. One digest is computed per scope, not per record.
- Row, column and ordinal are unsigned 32-bit integers in big-endian order.
- For a cell, bytes 16–23 of the ID are its row and column. A `contains` or `references` edge of a cell therefore carries that row and column.
- All other nodes and edges keep the v1 derivation with the schema tag `teburu.graph.v2`. These are workbook, sheet, defined name, table, table column and external workbook nodes, other range forms, and `defines`, table, external and spill edges. They are few.

The normative rules are in [graph-v1.md §4.1](../schema/graph-v1.md#41-id-derivation).

A `references` edge ID no longer contains its target. Source, kind and ordinal already identify it within a schema version. When a formula edit changes the target of an occurrence, the edge keeps its ID and its target field changes. Under v1 that edit produced a new ID.

The 16-byte prefix carries 128 bits of the digest. A structural ID can equal a fully hashed ID only if that hashed ID starts with the same 16 bytes.

### 3. Ordering

The rules in `graph-v1.md` section 4.2 stay as written. Nodes are stored in ascending `NodeId` order and edges in ascending `EdgeId` order, compared as bytes.

With structural IDs, the records of one scope are adjacent and in row-major order. That is the order in which the projection reads cells. The implementation groups records by scope and sorts each group with a stable sort. The sort returns after one pass over a group that is already in order.

### 4. Bundles and compatibility

- Writers emit `teburu.graph.v2` records in a bundle with schema `teburu.bundle.v2` and `schema_version = 2`. The structure of the bundle is unchanged.
- Readers accept version 1 and version 2 bundles.
- A version 1 bundle is read as it is. It keeps its version, its records and its canonical bytes. Export its restored document again to get a version 2 bundle. This keeps the rule that export, import and export give identical bytes.
- A graph-only version 1 bundle has no document. It stays version 1.
- IDs that a host stored outside Teburu change when it moves to v2. This is a breaking change for those hosts. It is recorded in [MIGRATION.md](../MIGRATION.md).

### 5. Shared text in graph records

A label, a property key and a string property value are a `Text`. A `Text` holds a constant, text that records share, or short text stored inside the value. None of these needs an allocation per record.

- Property keys and kind names are constants.
- All records of a sheet share one copy of the sheet name and the sheet ID.
- A cell address and most cell labels fit inside the value.
- A range node is built once and moved into the graph. Single-cell ranges of one sheet share one ID scope digest.

`Node`, `Edge` and `GraphValue` keep their shape. Their string fields change type from `String` to `Text`. This is a breaking change for code that builds records or needs an owned `String`. It is recorded in [MIGRATION.md](../MIGRATION.md).

### 6. Dependency lists per reference target

The dependency index of `WorkbookGraph` holds one list per node. The list of a cell holds the cells that its formula reads. A reference target that covers several cells is listed as its own node, and that node lists the cells once. A column that every row reads is stored once.

The queries return the same cells in the same order as before. This includes the tie-break of the topological order.

### 7. Follow-up work

1. Update the figures in the benchmark report.

## Consequences

- WASI export of the packed graph is within 15% of native (174 ms against 155 ms).
- Native export of the packed graph without threads is faster than the v1 code with threads.
- The owned graph without threads is as fast as the v1 code with threads on native, within the spread of the runs. It is about 3 times faster on WASI.
- A host controls all parallelism. It can run several workbooks on several threads, because `ImportedWorkbook` is `Send + Sync`.
- Output stays deterministic without merging results from workers in a fixed order.
- Every cell, cell-range, `contains` and cell `references` ID changes. Tests, golden files and stored hashes that contain these IDs must be regenerated.
- The ID bytes for these records reveal row, column and ordinal. They were never secret, since the same record carries the address.
- No dependency is added.

## Alternatives considered

- **Keep v1 and share the hashed prefix per sheet.** Already implemented. It halved WASI export time (2,516 ms to 1,259 ms) with identical IDs. Hashing was still about 80% of the WASI packed build.
- **A v2 scheme with BLAKE3 and fixed-width fields.** Measured at 508 ms on WASI and 215 ms native. It adds a dependency, and the IDs stay in random order, so the sort and its memory cost remain.
- **A v2 scheme with SHA-256 and one hash block per ID.** Measured at 901 ms on WASI and 192 ms native. It changes every ID for a smaller gain.
- **Derive IDs lazily.** A full export needs every ID, so it gains nothing there.
- **Batch the hasher input, or replace the WASI allocator.** Both were measured and gave no gain.
- **Readable variable-length IDs such as a sheet prefix plus `B12`.** Rejected. It changes the ID text form, its parsers and the schemas. The fixed 32-byte form gives the same ordering.
- **Store properties in a sorted vector instead of a B-tree map.** Measured on 330,000 property sets of six entries. Both took about 40 ms to build, so the map stays.
- **Keep threads and let the host set the count.** Rejected. It keeps two code paths and does nothing for WebAssembly.
