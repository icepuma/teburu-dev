# ADR-0026: Optional compact binary encoding evaluation (M7-07)

- **Status:** Accepted
- **Date:** 2026-12-15
- **Deciders:** Teburu project owner (@icepuma), export/import review
- **Related:** [ADR-0003](0003-graph-bundle-shape.md) · [ADR-0011](0011-export-import-only.md) · [ADR-0015](0015-foundation-crates-and-module-ownership.md) · [bundle-v1.md](../schema/bundle-v1.md) · [CHECKLIST](../plan/CHECKLIST.md) `M7-07`

## Context

`WorkbookBundle` v1 defines three encodings of the same logical model: canonical single-file JSON with Base64 content-addressed blobs, NDJSON tables plus raw blob files, and a deterministic ZIP container wrapping that layout. M7-07 asks whether to add an optional compact binary encoding (for example CBOR, MessagePack, FlatBuffers, or another binary container) while keeping JSON/NDJSON normative and requiring any binary encoding to decode to the identical logical model with deterministic canonicalization.

The workspace dependency policy (ADR-0015, D10) allows mature basic plumbing crates but forbids new engine/runtime libraries and requires locked, licensed, MSRV-compatible dependencies. The current slice also runs without adding any external crate.

## Decision

**Do not add a new binary encoding in v1.** Canonical JSON, NDJSON tables + raw blobs, and the deterministic ZIP container remain the normative `teburu.bundle.v1` encodings.

Rationale:

1. **No measured need yet:** the existing deterministic ZIP container already provides compact transport (raw blobs are stored uncompressed and text tables are Deflate-compressed), streaming NDJSON supports large workloads, and canonical JSON is simple to store/debug/hash. No benchmark or user requirement currently shows JSON/NDJSON/ZIP failing throughput, size, or memory budgets.
2. **Avoid dependency and surface-area cost:** CBOR/MessagePack would add a new external codec crate and a second encode/decode path to audit, fuzz, canonicalize, version, and keep bit-equivalent across native and wasm32. That conflicts with the minimal-dependency and fail-closed principles (D10, D7) without a demonstrated payoff.
3. **Canonicalization risks:** self-describing binary formats permit multiple encodings of the same logical value (map ordering, indefinite-length items, integer/float widths, tags). Guaranteeing one canonical byte representation and rejecting non-canonical input adds subtle validation complexity comparable to a schema change, whereas the existing exact-JSON canonicalizer already handles integer-vs-float zero and sorted keys explicitly.
4. **ZIP covers binary payloads:** the dominant size in real workbooks is raw OPC part payloads and the original archive, which are already content-addressed raw bytes inside the ZIP container rather than Base64-inflated JSON. A CBOR envelope would not materially shrink those bytes.

If a future host/transport demonstrates a concrete requirement (for example constrained WASM boundary size budgets or a mobile IPC channel), a binary encoding may be added as an **optional versioned encoding** in a later ADR. Any such encoding must:

- decode to the identical logical `WorkbookBundle` model as the canonical JSON decoder and produce identical domain `RestoredBundle` state;
- encode deterministically with one canonical representation, reject non-canonical/truncated/over-limit input fail-closed, and preserve integer/float-zero distinction and graph property unknown-field tolerance;
- share the same limits surface (`BundleLimits`) and validation/rejection rules as v1 JSON/NDJSON/ZIP;
- carry round-trip, malformed-input, and fuzz/property tests proving JSON → binary → JSON canonical equality, plus cross-target wasm32 determinism checks; and
- never become the only way to read/write a bundle: JSON/NDJSON remain normative.

## Consequences

- v1 has one fewer codec dependency and one fewer parser to fuzz; `Cargo.toml`/`Cargo.lock` are unchanged for M7-07.
- `docs/schema/bundle-v1.md` continues to state that JSON, NDJSON, and deterministic ZIP are the normative encodings; the bundle `BundleFormat` enum stays `Json` / `ZipContainer`.
- A future optional binary encoding decision is explicitly deferred and documented here rather than silently implied by a custom binary blob inside graph properties.

## Alternatives considered

- **Add CBOR via an external crate now:** rejected; introduces a new dependency and canonicalization/fuzz surface without a measured need, and leaves the crate unable to guarantee deterministic encodings without custom canonicalization rules.
- **Hand-roll a binary format:** rejected by ADR-0013/0015 (do not hand-roll generic codecs when JSON/NDJSON/ZIP plumbing already exists) and increases maintenance/fuzz burden.
- **Replace JSON with a binary default:** rejected; contradicts D11 and would break canonical readability, debugging, and backward compatibility for v1 hosts.
