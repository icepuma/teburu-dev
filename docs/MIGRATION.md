# Migration and compatibility guide

The first section describes changes since 0.5.0. The next one describes changes from 0.4.0 to 0.5.0. The one after it describes changes from 0.3.0 to 0.4.0. The next describes changes from 0.2.0 to 0.3.0. The sections after it describe changes from 0.1.0 to 0.2.0. The public Rust and TypeScript APIs can change before 1.0. The wire schemas keep their own versions. This guide covers schema compatibility, changes from pre-1.0 snapshots, and the 1.0 stability commitments.

## Changes since 0.5.0

The Rust and TypeScript signatures stay compatible.

- `CalculationProfile::is_reusable` can return `true` for workbooks with spills
  or random functions. If you keep a `WorkbookSession` while it does, give the
  session a new environment before each recalculation: call `detach`, then
  `attach`. Otherwise `RAND`, `RANDARRAY` and `RANDBETWEEN` continue the old
  random numbers and differ from a new calculation.

## Changes since 0.4.0

The Rust and TypeScript signatures stay compatible. VBA macros can give other
results:

- `xlCalculationManual` now selects manual calculation. Without
  `Option Explicit`, it was an undefined name and selected automatic
  calculation. Formulas that depend on later edits keep their old results until
  the macro calls `Calculate` or selects automatic calculation.
- A formula written in manual mode gets a result at once, as in Excel. It reads
  the results that other formulas show at that time. A new dynamic array shows
  its first value until the next recalculation.
- Changing from manual to another calculation mode recalculates the workbook.

## Changes since 0.3.0

The Rust and TypeScript signatures stay compatible. These results and rules change:

- `CellEdit::Clear`, `CellEdit::SetValue(CellValue::Empty)` and `clearCell` keep
  the style of a cell. Use `WorkbookDocument::remove_cell` to drop it too.
- `setValue` rejects `NaN` and infinite numbers. Callers that passed `NaN` to
  clear a cell must use `clearCell` or `null`.
- Import rejects a worksheet part that two sheets use. Cell strings contain the
  decoded character of an `_xHHHH_` escape.
- `parse_formula` returns `NestingLimitExceeded` for formula trees over 1,024
  levels. Repeated `#` operators and repeated calls count toward the nesting
  limit.
- Defined names that compute a reference, such as `OFFSET(...)`, are now
  `DefinedNameDefinition::Value`. Their `dynamic_functions` can contain
  volatile function names and `:`.
- Circular formulas without iteration can show other values when a workbook
  opens. They now match the values after an edit.
- Most workbooks with `INDIRECT` or `OFFSET` report one pass.
- VBA arrays and user-defined types copy on assignment and `ByVal`. Macros that
  relied on shared contents need `ByRef`.
- A VBA error or prompt in an automatic `Change` or `Calculate` handler now
  fails or suspends the macro that made the change. It was dropped before.
- VBA `Collection` keys that differ only in the case of non-ASCII letters now
  collide with error 457.
- One VBA expression can have at most 1,024 chained operators, member accesses
  or calls. Prefix operators, `^` and `TypeOf` count toward the nesting limit.
- `NetworkRuntime` calls the new `Transport::resolve` for host names and blocks
  names that resolve to a private address. Custom transports must implement it,
  or requests to host names fail. Hosts that answer pending HTTP requests must
  check the resolved addresses themselves.
- A macro stops with `vba.runtime.memory_limit_exceeded` when its values use more
  than 256 MiB in total. `On Error` cannot catch this error.
- An indexed lookup charges 16 evaluation steps instead of the cost of a scan.
  Calculations that failed at `max_eval_steps` can now succeed.
- After an edit or a failed calculation, `getValue`, `computedValue` and
  `readCells` return the last calculated results. They returned the values
  saved in the file before. `snapshot().evaluated` is still false then.
- `readCells` also returns cells that hold only a spilled value. Their formula
  and style index are null.

## Calculation profiles are non-exhaustive

`CalculationProfile` is now `#[non_exhaustive]` and has a new field,
`lookup_refusals`. It counts lookups that scanned the range instead of using
an index, keyed by reason. Code outside `teburu-calc` can no longer build the
profile with a struct literal. Start from `CalculationProfile::default()` and
assign fields. Patterns that match the profile need `..`. Later profile fields
will not break callers. TypeScript test doubles need `lookupRefusals`.

## Graph schema v2 and bundle schema v2

The graph now uses schema `teburu.graph.v2`. The ID of every cell node, of
every single-cell range node and of every `contains` and `references` edge
has a new value. An ID keeps its form: `nd_` or `ed_` and 64 hexadecimal
digits. Look IDs up again if your application stored them. Graph content,
queries, traversals and export formats are unchanged. See
[graph-v1.md §4.1](schema/graph-v1.md#41-id-derivation) and
[ADR-0027](adr/0027-structural-graph-ids-and-threadless-graph.md).

- A `references` edge ID no longer depends on the target of the edge.
- Records are still stored in ascending ID order. For the cells of one
  sheet, that is now row and column order.
- New bundles carry `"schema": "teburu.bundle.v2"` and `"schema_version": 2`.
  Version 1 bundles still decode. They keep their version, their records and
  their bytes. Export the restored document again to get version 2 IDs.
- `teburu-graph` no longer starts threads. Run several workbooks on several
  threads in the host if you need parallel work.

## Graph records use shared text

`Node::label`, every property key and `GraphValue::String` now hold a
`teburu_graph::Text` instead of a `String`. `Node::properties`,
`Edge::properties` and `GraphValue::Map` have the type
`teburu_graph::Properties`, which is `BTreeMap<Text, GraphValue>`.

- Reading is unchanged. A `Text` dereferences to `str`, and
  `properties.get("address")` still works.
- Use `text.to_string()` where you need an owned `String`.
- Use `"key".into()` or `Text::from_static("key")` where you build a key or
  a string value. `GraphValue::string("x")` and `GraphValue::from("x")`
  still work.

## Identifiers store raw digests

`WorkbookId`, `SheetId`, `NodeId` and `EdgeId` now hold the 32-byte digest
instead of the hex text. The text form, the derived values and the sort
order are unchanged. Replace `id.as_str()` and `id.as_ref()` with
`id.to_text()`, which returns an inline `IdText` that dereferences to `str`.
Bind it to a variable when the `&str` must outlive the statement. Use
`id.digest()` for the raw bytes and `id.to_string()` for an owned `String`.

## Packed property graphs

Use `ImportedWorkbook::packed_graph()` to read a complete graph while the
workbook stays immutable. Iterate with `node_records()` and `edge_records()`
for borrowed records. Use `nodes()` and `edges()` for owned values.
These methods return iterators. Collect them if you need arrays that
outlive the workbook. Existing calls to `graph()` still work unchanged.
See the [scale checks](benchmarks/REPORT.md#scale-checks) for the cost of each layout.

## VBA and calculation changes

Native hosts can opt into [Application services](vba/object-model-matrix.md#application-services).
Existing hosts keep the default denials. Review saved results for fractional
depreciation, seasonal forecasts, automatic group headers and small-scale
distribution tails. See the [worksheet rules](functions/PARITY-NOTES.md#local-support).

For native file output, start a [presentation transaction](vba/object-model-matrix.md#native-presentation-export).
Custom hosts inherit a disabled `WorkbookHost::presentation` method.
Calculation hosts can implement `CalcEnvironment::prefer_number_format`.
Use `teburu::presentation::evaluate` to collect display preferences and read cell metadata.
Save the returned plan with `plan.emit(&document, document.limits())?`.
Existing evaluation calls keep their original return types.

Update exhaustive matches on `HostObject` for `OtherBook`, `SelectedSheets`, `Nodes` and `SearchFormat`.
For struct literals, initialize `ShapeInfo.nodes` to an empty vector, `ShapeInfo.fill_source`
and `ConditionalFormatRule.color_scale_points` to `None`.
Custom hosts inherit a disabled `WorkbookHost::local_edits` hook.
See the [object model matrix](vba/object-model-matrix.md) for output grants and limits.

Use `WorkbookDocument::has_committed_edits` to include changes to existing name formulas.
The cell change set excludes these edits. Rebuild the dependency graph after a name edit.
Emit the workbook and reload it before bundle export. The current bundle schema stores cell edits only.

Match the new `FileStmt::Lock`, `HostObject::Hyperlink`, `VfsOperation::SetAttributes`
and `FileEffectKind::SetAttributes` variants in exhaustive Rust matches. Add
`attributes` to VFS metadata and `hyperlink` to shape literals. The wire DTOs
also carry the attribute mask. Update readers before sending new messages.
A host can implement `cell_visible`, `rule_ranges` and `filter_rows` to expose
its selection and filtering state. Implement `group_shapes` and `group_items` for shape groups.

`INFO("origin")` now returns `$A:$A$1` by default. The calculation mode comes
from workbook settings. Inject `INFO.SYSTEM`, `INFO.OSVERSION`, `INFO.RELEASE`
and `INFO.DIRECTORY` when needed. Missing host values return `#N/A`.

## Calculation profiles

Rust callers that construct `CalculationProfile` with a struct literal must
add `invalidation_ms`, `scheduling_ms`, `evaluation_ms` and `merge_ms`, or use
`..Default::default()`. Use `..` when matching selected fields. TypeScript
test doubles need the four new camelCase fields. See the [timing definitions](PERFORMANCE.md#incremental-calculation-in-the-browser).

## Worksheet function registries

The high-level `teburu` API still loads the default functions. Direct users
of `teburu-calc` must select a registry when they create a session.

- Move family features from `teburu-calc` to `teburu-functions`. Use the same
  version for both crates. Disable default features to select individual families.
- Replace `FunctionRegistry::default()` and `FunctionRegistry::with_builtins()`
  with `teburu_functions::builtin_registry()`. Use `FunctionRegistry::new()`
  for an empty registry. The facade re-exports `teburu_functions`.
- Import `register_builtin_functions` and `builtins` from `teburu_functions`.
- Pass the registry by value to `workbook_session_builder` or
  `WorkbookSessionBuilder::new`. Remove the `.with_registry(&registry)` call.
  Clone the registry first if you need it again.

```rust
let registry = teburu_functions::builtin_registry();
let mut session = teburu_calc::workbook_session_builder(workbook, registry).build();
```

## Worksheet sort objects

Add `Sort`, `SortFields` and `SortField` to exhaustive matches on `HostObject`.
See the [object model matrix](vba/object-model-matrix.md) for supported settings.
The sort settings stay in the interpreter. Only the sorted cells persist in the memory workbook.

## Shape settings and XML namespaces

Use `ShapeInfo::new(name, shape_type)` for the default line and arrowheads.
Rust code that uses struct literals must supply `line_style`, `dash_style`,
`inset_pen`, `begin_arrowhead` and `end_arrowhead`. Set `ShapePaint.pattern`
to `None` for solid paint or use `..ShapePaint::default()`.

`FILTERXML` now rejects undeclared prefixes and duplicate attributes with
the same namespace and local name. Namespace declarations no longer appear
in `@*`. See the [function examples](functions/README.md).

## Schema and data compatibility

| Schema | Version | Evolution policy | Migration/refusal behavior |
|---|---|---|---|
| Cell/range/address/value core types | Rust API | Semver at 1.0; error variants may gain new values (exhaustive matching discouraged for non-exhaustive enums) | — |
| Property graph (`docs/schema/graph-v1.md`) | `teburu.graph.v2` | Additive optional fields/properties where documented; structural changes require new version | Graph readers reject/flag newer unsupported structural versions; unknown additive properties preserved by bundle graph layer |
| Lossless bundle (`docs/schema/bundle-v1.md`) | `teburu.bundle.v2` (reads `teburu.bundle.v1`) | Explicit manifest schema version; ordered migration registry; newer versions refused; downgrade unsupported | Fail-closed unknown fields/counts/blob hashes; graph-only read-only projection |
| Runtime/binding/request/report wire (`docs/schema/runtime-v1.md`) | `teburu.runtime.*.v1` | Manifest/protocol/session/report schema ids/versions; ordered manifest migrations; newer version refusal | Unknown fields rejected, canonical JSON, limits; runtime manifest structural validation + migration hook; Rust builders remain source of truth |
| VBA wire schemas ([`docs/schema/vba-v1.md`](schema/vba-v1.md)) | `teburu.vba.*.v1` | Same fail-closed versioned policy | Unknown/newer versions rejected; session snapshots/requests round-trip |
| Function/VBA coverage inventories | Checked-in JSON + dashboards | Schema validated by `xtask functions check` / `vba-inventory check`; regeneration required on changes | Invalid/missing source/status/reason/duplicate entries fail CI |
| WASM/TS package (`@teburu/wasm`) | Aligned with the Rust workspace | Hand-written `index.d.ts` + generated `.d.ts` sync compile-checked; breaking changes require a major release after 1.0 | JS errors are stable objects (`code`/`message`/`details`); runtime wire DTOs follow runtime-v1 policy |

## Pre-1.0 changes and migration notes

For Rust callers that use an earlier snapshot, update exhaustive matches for
`TokenKind::TrimRange`, `OnErrorAction::GoToMinusOne`, `CollectionKind::Comments`,
`CollectionKind::Filters` and `HostObject::Filter`. In manual `Module` literals,
supply `default_types: Default::default()` for a module without type directives.
Use `ChartInfo::new(name)` to initialize the new source and plot direction fields.

Update matches for `HostObject::ShapeRange` and `HostObject::ShapePaint`.
Supply the `scope` field for `HostObject::Name`. Use `None` for workbook
names and `Some(sheet_name)` for local names. Use `ShapeInfo::new` to
initialize solid line and fill data. A custom host can implement `shape` for
single-record reads and `delete_name_full` for scoped deletion. The default
rejects local deletion. Keep a name intact if its new definition fails.

Pivot headers now keep each column field on a separate row. Numeric keys
remain numbers. Allow one more header row for multiple measures.

Custom `WorkbookHost` implementations can implement `merged_area`, `set_merge`
and `comment_shape_name`. The defaults reject these operations. The memory
host lists note shapes in `Worksheet.Shapes`. Use a shape name when the index
can change after note edits.

Custom `WorkbookHost` implementations can opt into note enumeration, cell
protection flags and atomic replacement. The default methods return errors.
Validate the full batch before writing any cell in `apply_replacements`.

- **MSRV raised to 1.89** (from earlier 1.88 draft) because `zip 9.9.0` requires it; toolchain pin is Rust 1.100.1 with an MSRV 1.89 CI check.
- **Dependency policy:** plumbing helpers use latest basic crates (`serde`, `serde_json`, `base64`, `sha2`, `zip`, `quick-xml`, `cfb`, `codepage`, `encoding_rs`, `wasm-bindgen`, `js-sys`/`serde-wasm-bindgen`); hand-rolled JSON/SHA/Base64 helpers were replaced by the owning crates. No DB/storage adapters exist.
- **OOXML emission determinism:** rewritten ZIP entries always use Unix creator system/0644 attributes/timestamp from preserved metadata so emitted bytes/hashes are cross-platform deterministic (`teburu-ooxml`); untouched entries remain raw-copied.
- **Runtime snapshots:** `SessionSnapshotDto` captures observable session state and omits derived evaluator caches; restoring cancels active runs/pending requests. Full offline reconstruction and in-flight workflow snapshot restore semantics are documented in `docs/RUNTIME.md`/`docs/schema/runtime-v1.md`; wire/snapshot formats are versioned before evolving.
- **WASM/TS package:** `Workbook`/`WorkbookRuntime`/`VbaProject`/`VbaSession` handles require explicit `free()` (or JS `using`/`Symbol.dispose`); multiple handles per JS object are represented by distinct instances; workers hold one active handle per class. Sync host callbacks vs suspend/resume requests is a permanent boundary; async host I/O uses request/resume, not blocking promises.
- **Coverage inventories:** function/VBA inventories track `not_started`/`conformance_pending`/`capability_gated`/`excluded_by_adr` states; upgrading a function/entry may require fixture/parity updates. Do not treat support status as Excel/VBA validation—see [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md).
- **VBA V3 object model:** mutations currently work in-memory on `MemoryWorkbook` with deterministic effect logs; `CoreWorkbookHost`/`DocumentWorkbookHost` fail closed with `vba.object.unrepresentable` for unmodeled V3 metadata/structural operations until persistence/round-trip integration lands. V1/V2 cell/range/name/table/value/formula edits flow through document/emission guardrails. `vbaProject.bin` remains read-only.

## Updating from a pre-1.0 snapshot

1. Pin a commit/tag and review [CHANGELOG.md](../CHANGELOG.md) for API/schema/behavior changes (documents schema versions and migration notes).
2. Re-run the workspace/WASM gates and regenerate checked-in artifacts (function/VBA dashboards via `xtask functions dashboard` / `vba-inventory render docs/vba`; parity/golden vectors only after review).
3. Re-export any persisted bundles/manifests/sessions through the current schema codecs; older supported schema versions migrate via ordered migrations, newer versions are refused fail-closed.
4. For browser apps, rebuild/copy the new WASM package (`packages/teburu-wasm/scripts/build.ts`), update TypeScript declarations/call sites, and verify Worker message protocol versions (`docs/WASM.md`).
5. Re-run deferred Excel/VBA acceptance checks if real Excel becomes available; otherwise keep parity/acceptance items marked unverified in release notes.

## 1.0 stability commitments

In 1.0 and later: semver applies to published crates and the npm package; public API snapshots, semver checks, and TypeScript declaration checks gate releases; schema version policy remains fail-closed/newer-refused/downgrade-unsupported; `no_std`/WIT and native non-Rust FFI remain post-1.0/out-of-scope; structural F3 edits remain post-1.0 (unsupported operations fail closed).
