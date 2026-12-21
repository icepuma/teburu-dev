# Resource limits, torture tests, and OOM guidance

**Status:** defaults and enforcement are implemented and exercised by deterministic
limit/adversarial tests in CI and the nightly `deterministic fuzz/property/limit smoke`
job (`.github/workflows/nightly.yml`). This document records the layer-by-layer
limits, test evidence, and the host behavior expected when an allocation fails.

Teburu treats workbooks, bundles, manifests, requests, and macros as untrusted input.
Limits are checked before or during bounded work and return typed errors/diagnostics;
they are not advisory. Hosts may lower limits per call/session but cannot raise them
past the configured defaults without opting into a larger resource envelope.

## Default limits by layer

| Layer | Defaults / caps | Enforcement evidence |
|---|---|---|
| Core archive/package (`teburu-core::Limits`) | archive 256 MiB; 16,384 entries; entry 128 MiB; uncompressed total 512 MiB; XML depth 256; cells 2,000,000; formula depth 256; formula AST 16,384 nodes; array cells 1,000,000; eval steps 10,000,000; VBA steps 10,000,000; inputs 10,000; input bytes 16 MiB; network requests 100; request 1 MiB; response 16 MiB; file 64 MiB; VFS total 256 MiB; export 512 MiB. Zero/invalid limits are rejected. | `crates/teburu-core/src/limits.rs` unit tests; `crates/teburu-core/tests/{model,public_api}.rs`; `crates/teburu/tests/e2e_scenarios.rs` invalid-limit checks. |
| OOXML/ZIP/XML (`teburu-ooxml`) | Archive/entry/uncompressed/XML-depth/cell limits above; shared text copied into styled cells and formula caches counts against `max_uncompressed_bytes`, separately from the package total; token diff caps (`max_tokens` 100,000, LCS 4,000,000) fail closed with typed diagnostics. | `crates/teburu-ooxml/tests/{adversarial_fixtures,part_store,matrix_conformance}.rs`; `src/validate.rs` limit tests; ZIP-bomb/path-traversal/DTD/entity fixtures. |
| Formula/binder/evaluator (`teburu-formula`, `teburu-calc`) | Source length, AST nodes, nesting depth, array cells, eval fuel, recursion depth, spill/stabilization passes, regex pattern/input/step/depth/group limits, matrix 128-dimension cap, ETS 10,000-point cap. | `crates/teburu-formula/tests/{parser_ast,fuzz_no_panic,lexer_tokens}.rs`; `crates/teburu-calc/tests/binder.rs`, `crates/teburu-functions/tests/{engine,incremental,spills,iterative,dynamic}.rs`; `functions_accuracy_completion.rs` resource-budget checks. |
| Runtime sessions/bindings/input requests (`teburu-runtime`, `teburu-wire`) | Runtime input count/bytes, workflow iterations/messages, manifest bytes/depth, batch atomic validation, request/response/message/form bounds, session snapshots, wire JSON 256 MiB/128 depth, NDJSON 64 MiB lines, bundle node/edge/entry/blob/ZIP/core limits. | `crates/teburu-runtime/tests/{fuzz_smoke,runtime_session,requests_workflows,binding_value}.rs`; `crates/teburu/tests/{runtime_facade,e2e_scenarios}.rs`; `crates/teburu-wire/tests/{json,ndjson,base64,bundle,runtime_wire}.rs`; `crates/teburu/tests/codec_properties.rs`. |
| VBA project/interpreter/capabilities (`teburu-vba`) | CFB/OVBA stream/entry/directory bounds; parser source 16 MiB, 1,000,000 tokens, nesting 128, 200,000 nodes; execution 10,000,000 steps, call depth 256 (a native stack budget can stop nested calls earlier), 1,024 chained operators per expression, value nesting 64, arrays 1,000,000 cells, strings 16 MiB, all macro values 256 MiB, collections/objects 100,000; event depth/handler/reentrancy caps; resume cap 1,024; VFS file 8 MiB/files 1,024/total 32 MiB; HTTP request/response/redirect/allowlist/SSRF/time caps. | `crates/teburu-vba/tests/{project_roundtrip,vba_security,vba_resume,vba_events,vba_capabilities,vba_vfs,vba_network,vba_object_model,vba_object_model_v3}.rs`; `crates/teburu/tests/vba_runtime_integration.rs` fuel/event/message limits. |
| Example webservice (`teburu-webservice`) | Body 16 MiB, headers 16 KiB, 64 sessions, 15 s request timeout by default; request/response envelopes fail closed with typed JSON errors. | `crates/teburu-webservice/tests/smoke.rs` (`request_limits_and_error_envelopes`, `malformed_http_requests_and_header_limits`). |
| Browser/WASM (`teburu-wasm`) | Core limits accepted per handle/options and validated at construction; JS boundary returns typed `teburu.limit_exceeded` errors instead of Wasm traps where possible. | `crates/teburu-wasm/tests/parity_golden.rs`; `packages/teburu-wasm/scripts/{smoke.test.ts,worker-smoke.test.ts,browser-e2e.test.ts}`; `docs/WASM.md` §5–§6. |

## Running the torture/limit suite

The nightly workflow runs deterministic fuzz/property/adversarial/limit tests across
the workspace:

```bash
cargo nextest run --workspace --all-features --locked --profile ci \
  -E 'test(/fuzz|property|malformed|adversarial|limit|exhaust|quota|torture/)'
```

Focused local runs:

```bash
cargo test --locked --package teburu-ooxml --test adversarial_fixtures
cargo test --locked --package teburu-formula --test fuzz_no_panic
cargo test --locked --package teburu-functions --test engine limit
cargo test --locked --package teburu-runtime --test fuzz_smoke
cargo test --locked --package teburu-wire --test bundle limits
cargo test --locked --package teburu-vba --test vba_security
cargo test --locked --package teburu-webservice --test smoke limits
```

## Allocation/OOM and Wasm memory-failure behavior

- **Native:** Teburu crates forbid `unsafe` and do not install a custom allocator or
  catch allocation failure. Rust aborts the process on an allocation failure (OOM),
  so untrusted input must be bounded by the limits above before large allocations;
  a host that needs hard isolation should run untrusted work in a worker process or
  container and treat an abort as fatal. Panics/aborts on untrusted input are bugs
  covered by fuzz/adversarial tests; the API returns typed errors for normal limit
  exhaustion.
- **WASM/browser:** linear memory growth can fail when the host/browser memory ceiling
  is reached. Rust/Wasm allocator failure aborts/traps the Wasm instance; hosts must
  treat a worker/instance death as fatal, discard all handles from that instance,
  and recreate a fresh worker/instance rather than reusing it. Normal limit checks
  (`teburu.limit_exceeded`, `EvalError`, `BundleError::LimitExceeded`, VBA
  `vba.runtime.limit_*`/fuel diagnostics) are returned before allocation failure.
- **Host guidance:** set per-workbook/session limits to the smallest values the
  application needs; process one large workbook per worker; release handles with
  `free()`/`dispose()`; terminate/recreate workers after a trap or large-memory
  workload (Wasm linear memory is not returned to the OS until termination); do not
  retry the same oversized input without lowering limits or chunking/streaming.
  See `docs/WASM.md` §6 for browser lifecycle/peak-memory notes and
  `docs/RUNTIME.md` for runtime limits/session guidance.

## Known non-goals

- No ambient resource discovery, memory quotas, or OS-level sandboxing are provided
  by the library; hosts/containers own those controls.
- Allocator-level peak RSS and 1M-cell dense memory profiling remain tracked in
  `docs/PERFORMANCE.md`/`docs/benchmarks/REPORT.md` (structural proxies are reported
  because workspace crates forbid `unsafe`).
