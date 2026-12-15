# ADR-0018: VBA resumable AST interpreter with metering

- **Status:** Accepted
- **Date:** 2026-12-15
- **Deciders:** Teburu project owner (@icepuma), VBA runtime implementation review
- **Related:** [ADR-0005](0005-targets-and-determinism.md) · [ADR-0007](0007-vba-sandbox-and-coverage.md) · [ADR-0009](0009-input-and-capability-api.md) · [ADR-0014](0014-vba-capability-sandbox.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M10-08`, `M10-10`, `M10-43`

## Context

VBA macros must run deterministically in native Rust and browser/WASM builds, never auto-run, never touch ambient OS resources, and pause/resume when an `InputBox`, `MsgBox`, UserForm, VFS, or HTTP(S) capability request needs host data. The runtime cannot block, spawn threads, JIT-compile native code, or capture host state in closures that cannot survive serialization between HTTP requests or JS calls. Workbooks are untrusted input, so malformed source, runaway loops, deep recursion, and huge allocations must produce typed diagnostics rather than panics or hangs.

## Decision

1. **Parse modules to an owned AST with spans.** Lexer output from `teburu-vba` feeds a recursive-descent/Pratt-style parser that produces module/procedure/statement/expression AST nodes with source spans and a typed procedure/symbol index. Unsupported or malformed constructs fail with located diagnostics rather than being partially executed.
2. **Execute with an explicit frame machine, not host recursion where avoidable.** An `Interpreter` owns module state, the call stack of frames (procedure, locals, argument bindings, static locals, `With` contexts, `On Error` state, loop iterators, `GoSub`/`Return` stacks, class instances, and fuel counters). Host-language recursion may be used only inside bounded expression evaluation and must be capped by call-depth/expression limits.
3. **Resumable suspension as serializable state.** Input-request and capability-request boundaries (prompts, message responses, forms, VFS operations, HTTP(S), environment/clipboard, host-object factories) suspend the interpreter by returning a typed request and retaining the complete frame/state snapshot. Resumption consumes a validated response and continues at the same instruction; pre-filled execution without suspension must match paused/resumed execution. Engine APIs are synchronous: the host loop is `run → inspect pending request/messages → provide response → resume`. No blocking UI or runtime waits.
4. **Meter every step.** Each instruction/expression step consumes fuel; calls, loops, string/array growth, class instances, and dynamic passes are metered against configured limits (`max_steps`, call depth, frame/call count, string/array bytes, errors/events). Limit exhaustion returns a deterministic typed diagnostic with location and partial execution state, never an infinite loop or panic.
5. **Deterministic host boundary.** Time, RNG, locale, message output, and capability providers are injected through explicit traits/objects with deterministic mocks (fixed clock, seeded RNG). No ambient clock, filesystem, network, environment, clipboard, or locale access exists in the crate.
6. **Static and runtime sandbox enforcement.** `Declare`/Win32/DLL calls, `Shell`/process creation, arbitrary COM/`CreateObject`/`GetObject`, registry, and UI automation are rejected by the parser/static pass and checked again at execution with precise diagnostics. File/network/environment/clipboard/UI interactions route only through the capability-request layer (ADR-0014); host-allowlisted object factories model sandbox-safe `CreateObject` targets.
7. **Error model.** VBA runtime errors (`Err` object, `On Error Resume Next`/`GoTo`/`0`, `Resume` variants, `CVErr`) are distinct from engine/API errors (parse, sandbox denial, limit, unsupported construct). Engine errors stop execution with typed diagnostics; VBA errors flow through the VBA error-handling semantics unless unhandled, in which case they surface as an execution failure report.
8. **Read-only project boundary.** `vbaProject.bin` is never rewritten; adding/removing/editing modules is unsupported. Macro-driven document edits happen through the runtime/document APIs and obey their lossless guardrails and checkpoint/rollback rules.
9. **Verification without Excel.** Behavior is driven by MS-OVBA/VBA documentation and synthetic fixtures. Unresolved parity questions (integer overflow corners, rounding, locale formatting, error ordering, events/forms) are tracked in `docs/UNVERIFIED-PARITY.md`; real Excel/VBA acceptance stays deferred per `docs/EXCEL-ACCEPTANCE.md`.

## Consequences

- Suspension/resumption and state preservation are designed into frame representation from the start; serializing pending requests and paused state is a direct extension rather than a rewrite.
- Fuel/limit overhead is paid on every step; the implementation keeps counters cheap and benchmarks overhead in M10-35.
- AST interpretation trades some raw speed for determinism, WASM compatibility, safety, and resumability. Hot loops can later be compiled to a simple internal bytecode/IR without changing language semantics if benchmarks require it.
- Full object-model/forms/events integration builds on the same frame machine; unsupported members return precise diagnostics instead of silent no-ops.
