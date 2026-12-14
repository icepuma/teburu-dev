# ADR-0013: From-scratch implementation and prior-art usage policy

- **Status:** Accepted (clarified by [ADR-0015](0015-foundation-crates-and-module-ownership.md): from-scratch applies to engines/runtimes, not generic plumbing crates)
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §3, D18](../plan/README.md) · [docs/plan/PRIOR-ART.md](../plan/PRIOR-ART.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-27`, `G0-03`

## Context

Mature Rust/WASM spreadsheet engines and VBA subsets exist (Formualizer, IronCalc, OpenCalc, Elixcee, WolfXL, calamine/umya, and others). Adopting or copying them would conflict with the project owner’s confirmed requirement for a complete from-scratch implementation, could import architectural limits or incompatible licensing/notices, and would not deliver teburu’s combined lossless/graph/runtime/all-layer-VBA/wicked-fast contract.

## Decision

Teburu is a **complete from-scratch implementation** of every engine/runtime layer:

- Formula lexer/parser/binder, calculation engine, function library, VBA project parser/interpreter/Excel object bridge, lossless OOXML patcher/emitter, graph and runtime, and export/import codecs are implemented in-house.
- **No wrapping, vendoring, or copying of prior-art engines/runtimes** or their code (Formualizer, IronCalc, OpenCalc, Elixcee, WolfXL, or similar spreadsheet/formula/VBA/OOXML-editing libraries).
- Prior-art projects are used only as: (a) high-level reference material and design lessons, (b) public benchmark baselines and performance targets, and (c) licensed fixture data (for example `fixtures/wild/demo-set-1/`). Fixture data remains under upstream licenses with notices; no engine code enters teburu.
- **General-purpose infrastructure crates remain allowed** (ZIP/compression/XML/hash/codecs/CLI/testing utilities) subject to AGPL-compatible licensing (ADR-0008) and dependency policy. They must not be spreadsheet/formula/VBA/OOXML-editing engines.
- Dependencies and code review enforce this policy; copied code from prior-art engines is rejected in review.

## Consequences

- Building 400–500+ functions and a full V1–V3 VBA runtime in-house is the largest schedule risk; budget and coverage inventory gates make progress visible.
- M0 benchmarks record external public performance claims as baselines; M4–M6 and M10 plan in-house delivery.
- The allowed dependency allowlist must distinguish infrastructure from domain engines and is enforced by `cargo-deny` plus review.

## Alternatives considered

- **Adopt an existing formula engine or VBA subset:** rejected by the confirmed from-scratch requirement and architectural mismatch.
- **Vendor/fork a prior-art runtime:** rejected; inherited limitations and license/notice coupling.
