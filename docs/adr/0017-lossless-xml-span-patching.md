# ADR-0017: Lossless XML patching via raw-span splicing

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), OOXML implementation review
- **Related:** [ADR-0001](0001-preserve-then-patch.md) · [ADR-0015](0015-foundation-crates-and-module-ownership.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M3-09`, `M3-10`, `M3-12`, `M8`

## Context

ADR-0001 requires F1 lossless package edits: untouched parts keep identical payloads and patched XML preserves all unrelated tokens, attributes, namespaces, comments, and extension lists. Serializing a parsed DOM back to XML inevitably normalizes whitespace, attribute order/quotes, namespace prefixes, entity/CDATA spellings, processing instructions, or unknown elements, which can break Excel or drop information.

quick-xml gives hardened, namespace-aware event scanning with byte positions, but it is an event reader, not a round-trip-preserving XML tree.

## Decision

1. **Patch raw bytes by spans.** For a target XML part, scan with hardened quick-xml events (DTD/external entities rejected, depth/size/part limits) to locate the byte spans of elements to modify. Modified spans are replaced with correctly encoded XML; every byte outside those spans is copied verbatim. The original XML declaration, BOM/encoding, whitespace, comments, PIs, CDATA/entity spellings, attribute order/quotes, namespace prefixes, and unknown children/extensions remain byte-identical.
2. **Namespace-aware targeting by local name + namespace URI** supports transitional and strict SpreadsheetML with arbitrary prefixes. Edits never rename or re-declare unrelated prefixes.
3. **Worksheet edits** target individual `<c>` elements inside `<sheetData>`: replace/add/remove cells and add missing `<row>`/`<c>` elements in schema-sorted order. Existing cell attributes (`s`, `cm`, `vm`, unknown attributes/children) are preserved; existing sharedStrings/style parts are not rewritten (new strings use inline strings).
4. **Workbook calculation metadata edits** (`calcPr`, only when calculation-affecting edits occur) and **calcChain invalidation** use the same span-splice principle: modify only the target attributes/elements, or remove only the calcChain part plus its own relationship/content-type override.
5. **Untouched parts are raw-copied** through the OPC writer. If the document is F0-eligible (pristine, no committed changes/overlays), emission returns the original archive bytes exactly; runtime-only overlays do not dirty the package.
6. **Fail closed on unprovable layouts:** malformed/duplicate/out-of-order rows or cells whose order cannot be proven, unsupported XML encodings, DTDs, missing parts/relationships, signed-workbook edit blockers, shared/array/data-table/dynamic-array formula conversions, and cached writes onto metadata-bearing cells (`cm`/`vm`) return typed errors before any output is produced. Emission works on a clone and is transactional.
7. **Verification is deferred-Excel-aware:** tests assert byte-range preservation outside edited spans, unchanged part payload equality, structural validity, and re-import equivalence. Desktop Excel "no repair" acceptance remains tracked as unverified/deferred until an Excel environment is available.

## Consequences

- The patcher is small, testable, and independent of a full XML DOM; quick-xml handles scanning/decoding/limits while teburu owns lossless span splicing and SpreadsheetML semantics.
- Complex formula kinds, spill-child management, metadata.xml rewrites, and structural row/column edits remain fail-closed until dedicated implementations land (F3 for structural edits).
- New rows/cells use inline strings, leaving sharedStrings untouched; this trades a little file-size efficiency for losslessness and simplicity.
- Tests must cover XML edge cases (BOM, UTF-16, CDATA, comments/PIs, prefixes, strict namespaces, missing `r`, malformed layouts) to keep the fail-closed boundary honest.

## Alternatives considered

- **Full lossless DOM / event tree:** more memory and complexity; serialization still risks normalization unless every token is retained, which converges back to span splicing.
- **Reserialize parsed sheets via quick-xml writer:** rejected; loses unrelated formatting/tokens/extensions and violates F1.
- **Regenerate via a third-party xlsx writer:** rejected by ADR-0013 and cannot guarantee preservation of unknown parts.
