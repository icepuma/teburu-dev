# ADR-0009: Typed input and capability API with suspend/resume

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §1 Workbook-to-app runtime, §2.5](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-07`, `M0-20`, `M2-17`, `M9`

## Context

Workbooks used inside apps and browsers must be driven headlessly, deterministically, and without hidden modal dialogs. Inputs appear as cell/range values, workflow/macro arguments, `InputBox` prompts, `MsgBox` button choices, UserForm fields, and host-dependent capability values (files, network, environment, clipboard, host objects). Blocking the thread or rendering OS UI inside the library would break WASM, batch execution, and reproducibility.

## Decision

**Every input is a typed API input/request**, and the library never renders UI or blocks on hidden prompts.

- Bindings are an app-owned, versioned manifest separate from the workbook package: input/output name, kind, target (sheet + address, range, defined name, table region, workflow/procedure parameter, prompt/form field, host value), shape, value type (`number`, `integer`, `boolean`, `text`, `date`, `any`, matrix, blob/file handle, structured form data), constraints/defaults, and overwrite policies.
- The protocol uses typed schemas: **`InputSpec`** (declared input schema), **`InputRequest`** (runtime request with id, kind, schema, prompt/label, default, constraints), **`InputResponse`** (supplied values), and **`CapabilityRequest`** covering VFS file operations, HTTP(S) requests, environment lookups, clipboard access, host-object factories, and form/prompt interactions.
- Inputs can be pre-filled in the manifest or via API. When execution needs an unspecified value, external response, or capability, the runtime returns an **`InputRequired`** state containing pending requests; execution state (including VBA locals, call stack, event context, and fuel) is preserved/serializable. The host supplies answers via `provide_input`/`provide_inputs` or host handles, and execution resumes. A missing required input yields a typed diagnostic/state, never a hang.
- **Messages are outputs/events:** `MsgBox` text/buttons/icons, notifications, and diagnostics are emitted as structured message events for the host to render; button choices are resolved as input requests.
- UserForms/dialogs are exposed as structured form input specifications (fields, control types, defaults, validation, events); submitted values enter through the same input path.
- Typed value boundary conversions between host values and Excel scalars/arrays/dates/blobs are explicit; Excel error values are data, distinct from API/limit/conversion errors.
- Batch semantics: setting N inputs triggers at most one recalculation; what-if sessions are deterministic; reset discards overlays without mutating the stored package.

## Consequences

- Native Rust and TypeScript/WASM APIs mirror the same concepts, request/response schemas, diagnostics, and error codes; suspension must be serializable and tested across both targets.
- Bindings and input/capability schemas are wire types separate from domain types and versioned with the bundle/wire schema work.
- Request state must be handled safely (limits, timeout determinism) and is covered by fuzzing and Worker pause/resume tests.
