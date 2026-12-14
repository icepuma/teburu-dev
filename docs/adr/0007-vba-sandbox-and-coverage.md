# ADR-0007: VBA sandbox contract and all-layer coverage

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §1 VBA execution contract, §2.6](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-06`, `M0-21`, `M10`, `G0-03`

## Context

VBA macros are powerful, untrusted, and often carry malware or destructive side effects. At the same time, users want real workbook automation across the full documented VBA surface in both native and browser/WASM environments. The runtime cannot shell out to Excel/COM or execute native code, and the OLE/CFB `vbaProject.bin` container is fragile and must be preserved byte-for-byte.

## Decision

All three VBA layers are **required in 1.0** and are executed by a **sandboxed, resumable, deterministic interpreter** in `teburu-vba` (no JIT, no native code):

- **V1 — Pure VBA:** read-only MS-OVBA/CFB parsing of `vbaProject.bin`; modules (standard, class, document, form); `Sub`/`Function`/`Property`; all documented value types, arrays, UDTs, collections; `ByRef`/`ByVal`/`Optional`/`ParamArray`; `WithEvents`/`Implements`; error handling; full documented VBA runtime-library inventory; host-callable macros, UDFs, and fuel/limits.
- **V2 — Excel object bridge and events:** `Application`, `Workbook(s)`, `Worksheet(s)`, `Range`/`Cells`/`Areas`, `Names`, `ListObjects`, `WorksheetFunction`, `Application.Run`, `Evaluate`, document/runtime reads and writes, and workbook/sheet/application events with `EnableEvents`, ordering, and re-entrancy guards.
- **V3 — Full automation surface:** tables, validation, conditional formatting, cell formatting, sorting/filtering, protection, shapes/charts/drawings (where representable), windows/panes, comments, UserForms/controls/dialogs via API inputs, host-registered external object capabilities, and complete runtime-library coverage.

Coverage is governed like the worksheet-function catalog: documentation-derived inventories for the VBA language/runtime library and relevant Excel object-model members are maintained with a dashboard and CI gate accounting for every entry as **supported**, **exposed as an input/capability request**, or **sandbox-blocked by ADR**. No silent gaps or no-op members.

Safety rules:

- **Never auto-run macros** on import, open, or any implicit path. The host invokes procedures/UDFs or enables events explicitly.
- **`vbaProject.bin` is read-only** and preserved byte-for-byte; no editing, adding/removing modules, or persisting source changes.
- **Password-protected projects** execute only when the host supplies the project password and verification succeeds; otherwise execution is rejected with a typed diagnostic. No cracking or brute force.
- **OS-specific calls are unsupported** with typed diagnostics: Win32/DLL `Declare`, arbitrary COM/`CreateObject`/`GetObject` activation, ActiveX, `Shell`/process creation, registry access, and UI automation.
- Capabilities that fit the WASM model are sandboxed per ADR-0014; inputs/UI follow ADR-0009; structural workbook operations return defined unsupported-member diagnostics until F3 exists.
- Resource limits (fuel/steps, recursion, allocations, string/array sizes, event depth) produce deterministic diagnostics; a failed macro reports precisely and follows documented side-effect/checkpoint rules.

## Consequences

- Full V1–V3 delivery is the largest schedule risk and is mitigated by coverage inventories, wave-based M10 delivery, and feasibility spikes.
- Parsing and execution are fuzzed and adversarially tested; sandbox escapes are in scope for SECURITY.md.
- Real Excel VBA cross-validation remains deferred and tracked in the unverified-parity register.
