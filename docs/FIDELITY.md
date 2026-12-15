# Lossless fidelity contract, mutation modes, and recovery

## Fidelity levels

- **F0 — byte-identical pass-through:** an imported workbook with no committed edits/overlays emits the exact original archive bytes (original ZIP/OPC payload, metadata, comments, entry order). Runtime-only what-if overlays do not dirty the package.
- **F1 — lossless package edit:** edits patch only target XML spans; untouched parts are raw-copied with original entry order/metadata/payloads. Original XML declaration/whitespace/comments/PIs/CDATA/entities/attribute order/quotes/prefixes/unknown attributes/`extLst` and unmodeled features survive outside edited spans. `vbaProject.bin` is never modified and is copied byte-for-byte. Signed/encrypted/IRM-guarded workbooks refuse edits by default.
- **F2 — calculation fidelity:** formula bind/evaluate semantics, coercions, errors, dates, spills, dynamic refs, iterative calculation, and functions target documented Excel behavior; ambiguities are tracked in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md). Excel recalculation parity is unverified until deferred acceptance.
- **F3 — structural edits (post-1.0):** row/column/sheet structural mutations are out of 1.0 scope; unsupported edits fail closed with typed diagnostics.

## Mutation and emission modes

- **Runtime overlays / what-if:** `WorkbookRuntime` inputs live in overlays; no package/document mutation; reset restores base.
- **Committed document edits:** set formula/value/clear cell on the semantic model/document; `emit_document` (`teburu_ooxml`) patches worksheets losslessly, adds inline strings (never rewriting `sharedStrings.xml`), preserves existing cell style/metadata attributes, and handles calculation metadata:
  - `CachedValueMode::PreserveCached` (default) preserves original cached `<v>` values but marks recalculation (`fullCalcOnLoad`/`forceFullCalc` only when required) and safely removes stale `calcChain.xml` plus matching relationships/content-type overrides when present.
  - `CachedValueMode::WriteComputed` writes caller-supplied computed caches when safe (blocked on cells carrying `cm`/`vm` metadata and on unsupported formula forms).
  - `CachedValueMode::MarkRecalc` keeps/preserves caches and forces recalc metadata.
- **F0 emission:** `emit_package_only`/pristine detection returns original archive bytes exactly; limits are validated before F0 short-circuit.
- **Bundle export/import emission:** export full `WorkbookBundle` (canonical JSON, NDJSON + blobs, deterministic ZIP) or graph-only projection. Restore full bundles to package/workbook/document and emit F0 exact bytes or edited F1 output; graph-only bundles are read-only (`RestoredBundle::require_emittable` refuses emit). Missing/corrupt required blobs fail closed on import and pre-emit.

## Fail-closed edit matrix (current)

- Shared formulas, array formulas, data-table formulas, dynamic-array formula conversion, spill-child management, `metadata.xml` rewrites: fail closed until dedicated implementations; other cells in the same sheet can still be edited losslessly (formula XML preserved verbatim).
- Cells with `cm`/`vm` metadata: preserve/read; cached computed writes fail closed.
- Unsupported XML encodings, malformed/out-of-order rows/cells or implicit `r` conflicts, DTDs, signed-workbook edit blockers, missing worksheet/workbook parts/relationships, export/entry/depth limits: typed errors before any bytes are produced.
- Emission is transactional: operates on a clone; failures leave the document unchanged and return no partial bytes.
- V3 VBA object-model metadata (formatting/validation/CF/comments/protection/shapes/charts/tables/names/sort/filter) is currently in-memory on the VBA host with fail-closed `vba.object.unrepresentable` on document hosts; persistence wiring is a follow-up.
- `vbaProject.bin` is read-only by design; module/project editing is unsupported; protected projects execute only with host-supplied verified password.

## Fidelity report

`emit_document` returns `EmittedWorkbook { bytes, report }`. `EmissionReport` records:

- modified/added/removed parts with before/after SHA-256 hashes; changed cell addresses;
- `is_f0`/pass-through status; original/output archive hashes; preserved opaque features; warnings/notes;
- VBA preservation/hash (untouched, never rewritten);
- calc metadata changes, `calcChain` removal, recalc flags;
- `excel_acceptance_verified: false` — own validators/token checks are not desktop Excel validation.

`teburu_ooxml::validate` adds own structural validators (OPC/content types/relationships, XML well-formedness, basic SpreadsheetML schema-order), semantic workbook summaries/diffs, untouched-part hash diffing, and token-level XML diff with change whitelist.

## Verification and recovery guidance

- **Before/after validation:** run `validate_bytes`/`validate_package` and `verify_untouched_parts`/`verify_xml_diff` on emitted output; re-import should produce the intended semantic diff and no unintended changes.
- **Recovery:** emission errors are typed (`OoxmlError::*`); the source document/package and original archive remain untouched, so callers can fix the edit/options and retry, or fall back to F0 original bytes. Missing blobs/broken bundle imports return typed `BundleError` with no partial state; re-export from the original workbook or restore a complete blob set.
- **Excel acceptance remains deferred:** "opens without repair" and recalculation fidelity are unexecuted; see [EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md) and [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md). Never present own-validator/wild-corpus results as Excel-validated.
- **Wild corpus:** parse-only robustness/round-trip tests; macros never auto-run; wild files are not semantic truth.
