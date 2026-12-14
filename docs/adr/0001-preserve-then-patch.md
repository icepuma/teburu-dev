# ADR-0001: Preserve then patch — lossless OOXML package preservation

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §1 Fidelity contract, §2.1, §2.3](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-02`, `M0-03`, `M0-05`, `M0-15`–`M0-17`, `M3-07`, `M3-08`, `M3-12`, `M8`

## Context

Excel workbooks contain charts, pivots, drawings, conditional formatting, data validation, extensions, unknown future parts, and VBA projects that teburu does not fully model — and must not lose. Regenerating a workbook from a typed object model is a proven route to silent data loss and repair prompts. Real Excel is not available as an oracle during development, so losslessness must be proven by our own structural checks and fixtures.

## Decision

Adopt a **preserve-then-patch** architecture with four explicit fidelity levels:

- **F0 — Pass-through:** emitting a document with no committed mutations or overlays returns the original archive bytes exactly, including encrypted and digitally signed files.
- **F1 — Lossless package edit:** untouched OPC parts retain identical payload bytes; patched XML preserves all unrelated tokens, attributes, namespaces, comments, processing instructions, and extension lists; unknown parts and features are retained; content types, relationships, and macro/template status stay valid; edits that cannot be proven lossless fail closed and leave the document unchanged.
- **F2 — Calculation fidelity:** evaluated values, errors, arrays, spills, and optional cached-result overlays are written without corrupting the workbook.
- **F3 — Structural editing:** row/column insertion/deletion, sheet moves, and table/name restructuring are **post-1.0** and not promised by 1.0.

`WorkbookDocument` owns the ordered raw package (parts, payloads, ZIP metadata, original archive bytes, read-only `vbaProject.bin`), a sparse semantic model, intended edits, and a revision. Emission writes only intended cell/formula/calculation changes through surgical XML patching, raw-copies untouched entries, and never rewrites `vbaProject.bin`. F1 guarantees payload and token preservation, not identical ZIP central-directory bytes. Editing encrypted/IRM workbooks is refused with a typed error; editing a signed workbook invalidates its signature and must be explicit.

## Consequences

- Unmodeled content survives edits and is reported through a capabilities/fidelity report rather than dropped silently.
- Shared/array/data-table/spill formula mutation follows a documented, fail-closed support matrix (`M0-17`).
- Verification relies on token/byte diffs, OPC/content-type/relationship/schema-order validators, re-import equivalence, and synthetic plus wild-corpus fixtures. “Opens in Excel without repair” remains a tracked, deferred acceptance criterion.
- Structural edits (F3) and `.xlsb`/`.xls` support require a future ADR.

## Alternatives considered

- **Regenerate workbooks from a semantic model:** rejected; loses unmodeled parts and extensions.
- **Patch ZIP/XML in place without an explicit F0/F1/F2 contract:** rejected; cannot state or test guarantees clearly.
- **Require real Excel acceptance before shipping edits:** deferred as an acceptance pack because no Excel environment is available now.
