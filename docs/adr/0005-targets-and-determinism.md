# ADR-0005: Embedding targets and deterministic execution

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §2.7, §2.8](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-08`, `M0-20`, `M0-22`, `M1-13`, `M11`, `G0-01`

## Context

Teburu must run inside native application processes and in browsers. Users need reproducible results, tests need stable outputs, and hosted/background execution cannot depend on ambient machine state. Native FFI and MCU/`no_std` targets are not 1.0 requirements.

## Decision

Support two confirmed 1.0 embedding targets and two auxiliary surfaces:

- **Native Rust API (primary):** the `teburu` facade embedded in-process in Rust applications; `teburu-cli` exposes the same capabilities for scripting and diagnostics. **No C ABI or other non-Rust native FFI bindings.**
- **Browser TypeScript/WASM (primary):** `wasm32-unknown-unknown` + `wasm-bindgen` in `teburu-wasm`, exposing opaque handles with explicit lifecycle, `Uint8Array` bytes, typed JS errors with stable codes, batch APIs, Worker-friendly usage, and TypeScript types mirrored from Rust with no business logic in the shim.
- **Optional example-only webservice wrapper** and CLI; no `no_std`/MCU, WIT components, or database/storage integrations in 1.0.

All logic crates are deterministic and target-agnostic:

- Same input bytes + same environment (clock, RNG seed, locale, host services, macro policy) + same library version yields identical values, graph, diagnostics, macro results, and canonical bundle bytes on native and WASM.
- Environment inputs (time, randomness, locale, capabilities, host services, input values, limits) are **injected** through explicit traits/values. No ambient filesystem, network, clock, global RNG, locale, or environment access; no blocking UI.
- No randomized-map iteration in outputs; deterministic interning, topological tie-breaking, event ordering, and VBA dispatch.
- No fast-math. Basic IEEE-754 operations are exact; transcendental/statistical math and VBA rounding use target-independent implementations for native/WASM agreement. Documented approximate Excel semantics are tolerance-checked; ambiguities are logged as unverified.

## Consequences

- Native/WASM golden outputs must match; tests use fake clock/RNG/locale/host services.
- Public calls never panic or unwind across the WASM boundary; API errors are typed and distinct from Excel error values.
- A host app owns storage and synchronization; runtime sessions are single-owner (native) and single-threaded (browser).
