# Architecture Decision Records

Architecture decisions for **teburu**. Accepted records are normative for 1.0 scope unless superseded by a later ADR. Each record states its own status and date. ADR-0027 is proposed and not yet normative.

- **Architecture & delivery plan:** [docs/plan/README.md](../plan/README.md)
- **Delivery checklist:** [docs/plan/CHECKLIST.md](../plan/CHECKLIST.md) (ADR task `M0-24`; index task `M1-21`)
- **Prior art:** [docs/plan/PRIOR-ART.md](../plan/PRIOR-ART.md)

## Index

| ADR | Title | Checklist references |
|---|---|---|
| [0001](0001-preserve-then-patch.md) | Preserve then patch — lossless OOXML package preservation | M0-02, M0-05, M0-15, M0-16, M3-07, M3-08, M3-12, M8 |
| [0002](0002-workspace-boundaries.md) | Workspace boundaries and crate dependency rules | M0-08, M1-03, M1-04 |
| [0003](0003-graph-bundle-shape.md) | Property graph and portable `WorkbookBundle` shape | M0-23, M2-10, M2-11, M2-16, M2-21 |
| [0004](0004-formula-calc-abi.md) | Formula pipeline and metadata-driven function ABI | M0-24, M4-01, M4-12, M5-19, M5-20 |
| [0005](0005-targets-and-determinism.md) | Embedding targets and deterministic execution | M0-08, M0-20, M0-22, M2-08 |
| [0006](0006-validation-policy.md) | Validation policy — own validators, synthetic fixtures, wild corpus | M0-12, M0-18, M3-28, M5-27 |
| [0007](0007-vba-sandbox-and-coverage.md) | VBA sandbox contract and all-layer coverage | M0-06, M0-21, M10 |
| [0008](0008-license-and-webservice.md) | AGPL-3.0-or-later, dependency licensing, and webservice source offer | M0-10, M1-06, M1-09, M1-16 |
| [0009](0009-input-and-capability-api.md) | Typed input and capability API with suspend/resume | M0-07, M0-20, M9 |
| [0010](0010-wild-corpus-governance.md) | Wild-corpus governance and provenance | M0-12, M0-13, M1-19 |
| [0011](0011-export-import-only.md) | Lossless export/import only — no database access | M0-23, M2-16, M2-21, M2-25 |
| [0012](0012-performance-first.md) | Performance-first architecture and release-gating budgets | M0-11, M0-26, M1-23, M12 |
| [0013](0013-from-scratch-policy.md) | From-scratch implementation and prior-art usage policy | M0-27, G0-03 |
| [0014](0014-vba-capability-sandbox.md) | Sandboxed VBA host capabilities | M0-06, M0-21, M10, G0-03 |
| [0015](0015-foundation-crates-and-module-ownership.md) | Foundation crates and module ownership (use basic crates, no duplicate plumbing) | M0-24, M1-09, M2-17, M2-18, M2-24 |
| [0016](0016-r1c1-front-end-scope.md) | R1C1 notation scope for the formula front end | M4-08 |
| [0017](0017-lossless-xml-span-patching.md) | Lossless XML patching via raw-span splicing | M3-09, M3-10, M3-12, M8 |
| [0018](0018-vba-resumable-interpreter.md) | VBA resumable AST interpreter with metering | M10-08, M10-10, M10-43 |
| [0019](0019-calc-coercion-locale-number-format.md) | Coercion, precision, locale, and number-format scope | M5-02, M5-03, M5-30 |
| [0020](0020-dynamic-arrays-spills-iterative-calc.md) | Dynamic arrays, spills, dynamic references, and iterative order | M5-08–M5-18, M5-28, M5-30 |
| [0021](0021-workbook-runtime-sessions-and-bindings.md) | Workbook runtime sessions, bindings, and suspend/resume protocol | M9-01, M9-29 |
| [0022](0022-vba-language-and-runtime-semantics.md) | VBA language and runtime-library semantics | M0-09, M10-11–M10-18, M10-33 |
| [0023](0023-regex-engine-fit.md) | Regex engine fit for REGEXTEST/REGEXEXTRACT/REGEXREPLACE | M6-07 |
| [0024](0024-wasm-ts-facade-and-target-matrix.md) | WASM/TS facade, target matrix, packaging, and post-1.0 WIT/no_std scope | M11-01, M11-06, M11-24 |
| [0025](0025-function-exclusions-and-capability-gating.md) | Worksheet-function exclusions, capability gating, and conformance policy | M6-20, M6-14 |
| [0026](0026-optional-binary-encoding.md) | Optional compact binary encoding evaluation (deferred; JSON/NDJSON/ZIP normative v1) | M7-07 |
| [0027](0027-structural-graph-ids-and-threadless-graph.md) | Proposed: structural graph IDs (graph schema v2) and a graph crate without threads | none yet |

## Process

1. Decisions that are hard to reverse, change public scope, or alter crate boundaries require an ADR.
2. Copy the structure used by existing records: title, status, date, deciders, related docs, Context, Decision, Consequences, and Alternatives where useful.
3. Number ADRs sequentially (`NNNN-kebab-case-title.md`) and add them to the index above.
4. Propose ADRs in a pull request; once accepted, mark **Status: Accepted** and set the date. Supersede rather than rewrite accepted decisions — link both ways.
5. Keep ADRs consistent with [docs/plan/README.md](../plan/README.md) and the checklist. When an implementation decision changes, update the ADR and the plan together or record a superseding ADR.

## Deciders

All ADRs 0001–0026 record **Deciders:** Teburu project owner (@icepuma), with review in milestone M0. Individual implementation details added later list their PR reviewers in the change history.
