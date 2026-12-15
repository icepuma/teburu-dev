# VBA coverage completeness audit (M10-46)

> **Audit date:** 2026-12-15
> **Inventories (embedded via `include_str!` and CI-checked):**
> [language-inventory.json](../../crates/teburu-vba/data/language-inventory.json) · [runtime-library-inventory.json](../../crates/teburu-vba/data/runtime-library-inventory.json) · [object-model-inventory.json](../../crates/teburu-vba/data/object-model-inventory.json)
> **Dashboards:** [language-dashboard.md](../../crates/teburu-vba/data/language-dashboard.md) · [runtime-library-dashboard.md](../../crates/teburu-vba/data/runtime-library-dashboard.md) · [object-model-dashboard.md](../../crates/teburu-vba/data/object-model-dashboard.md)
> **Parity register:** [docs/UNVERIFIED-PARITY.md](../UNVERIFIED-PARITY.md) · **Deferred real-Excel acceptance:** [excel-acceptance-vba.md](excel-acceptance-vba.md) · [docs/EXCEL-ACCEPTANCE.md](../EXCEL-ACCEPTANCE.md)

## Method

The audit is deterministic and runs offline in `teburu_vba::coverage::audit_embedded_inventories()` /
`crates/teburu-vba/tests/vba_coverage.rs`:

1. Validate every embedded inventory (schema, source metadata/URLs/retrieval date/source-set SHA-256,
   duplicate case-insensitive names, allowed statuses/reasons/ADRs, non-empty notes, required
   object-model categories/entries, representability matrix rows) and runtime inventory ↔ builtin
   consistency (`validate_embedded_inventories`).
2. Reject any embedded `not_started` entry as `CoverageError::UnexplainedNotStarted` (the allowed
   status enum remains for schema compatibility/migrations, but 1.0 embedded inventories must have 0).
3. Require every `sandbox_blocked_by_adr` entry to cite ADR-0007 and document its denial; require
   every `input_or_capability_request` entry to record capability/host metadata and notes; require
   every non-supported entry to record a reason from the allowed reason set and explicit limitations.
4. Take a fixed-seed (LCG, no ambient randomness) deterministic sample of 20 entries across all three
   inventories (6 language, 6 runtime-library, 8 object-model) and verify name/source/status/reason/
   capability/ADR/notes invariants; repeated runs must be identical.
5. Verify checked-in dashboards match deterministic render output byte-for-byte
   (`vba-inventory render docs/vba` + `vba-inventory check`).
6. Exercise representative OS/COM/UI and conformance-pending diagnostics in native runtime tests
   (`vba_object_model_v3.rs`, `vba_language.rs`, `vba_capabilities.rs`).

Reproduce locally:

```sh
cargo run -p teburu-vba --bin vba-inventory -- check
cargo run -p teburu-vba --bin vba-inventory -- summary
cargo test -p teburu-vba --test vba_coverage --test vba_object_model_v3
```

## Inventory totals (100% accounted for)

| Inventory | Total | `supported` | `input_or_capability_request` | `sandbox_blocked_by_adr` | `conformance_pending` | `not_started` |
|---|---:|---:|---:|---:|---:|---:|
| Language | 118 | 104 | 3 | 3 | 8 | **0** |
| Runtime library | 169 | 130 | 26 | 12 | 1 | **0** |
| Object model | 410 | 304 | 17 | 16 | 73 | **0** |
| **Total** | **697** | **538** | **46** | **31** | **82** | **0** |

There are no silent stubs or unexplained `not_started` placeholders. Every entry has non-empty
notes; `conformance_pending` rows carry explicit reasons (`parity_unverified`, `partial`,
`bridge_unsupported`, `not_implemented`, `structural_f3`) and limitations; capability entries name
the host capability; sandbox-blocked entries cite ADR-0007 and describe the typed denial.

## Status changes made by this audit

- `Worksheet.PrintOut` (object model): `not_started` → `conformance_pending` (`bridge_unsupported`,
  capability `print`) with explicit note: printing/rendering is host UI/emission work; the headless
  sandbox fails closed with typed `vba.object.print_unsupported`. Host print capability remains a
  follow-up (documented in [object-model-matrix.md](object-model-matrix.md)).
- `On Error GoTo -1` (language): `not_started` → `conformance_pending` (`partial`); `On Error GoTo 0`,
  `Resume Next`, and `GoTo label` are implemented; active-handler disable mode is not modelled and
  fails closed.
- `DefInt/DefLng/DefBool type-declaration statements` (language): `not_started` →
  `conformance_pending` (`partial`); explicit `As` type declarations are supported and legacy
  default-type application remains documented partial behavior.
- Added precise member diagnostics and tests:
  - `Application.Quit` → `vba.sandbox.quit_blocked`;
  - `Application.SendKeys`/`AppActivate`/`OnKey` and `Application.CommandBars`/`FileDialog` →
    `vba.sandbox.ui_automation_blocked`;
  - `Application.Shell` → `vba.sandbox.shell_blocked`;
  - `Application.ExecuteExcel4Macro`/`RegisterXLL` → `vba.sandbox.os_platform_blocked`;
  - `Application.DDEInitiate`/`DDEExecute` → `vba.sandbox.com_blocked`;
  - `Worksheet/Workbook/Range.PrintOut` → `vba.object.print_unsupported`;
  - `Worksheet/Workbook/Range.ExportAsFixedFormat` → `vba.object.export_unsupported`.
  New static codes are in the wire allowlist (`teburu-wire/src/vba/convert.rs`) so execution reports
  stay fail-closed on unknown codes.

## Doc/spec sample audit

The deterministic 20-entry sample (recorded in the test output) covers language, runtime-library, and
object-model families across supported/capability/sandbox/conformance states. Each sampled entry's
name, status, reason, capability, ADR references, source URL, and notes are present and internally
consistent; representative entries (`Worksheet.PrintOut`, `Application.Quit`, `Application.SendKeys`,
`Application.Shell`, `CreateObject`, `GetObject`, `Declare`, `Shell`, `SendKeys`, `Environ`,
`Scripting.FileSystemObject`, HTTP objects, forms) are additionally exercised by synthetic runtime
tests. Semantics remain documentation/spec-derived; no real desktop Excel/VBA oracle was executed.

## Unverified parity and deferred acceptance links

- Per-feature semantics/parity risks and statuses: [docs/UNVERIFIED-PARITY.md](../UNVERIFIED-PARITY.md)
  (`VBA-001`–`VBA-015`, including V1 language/runtime, capabilities, V2/V3 object model,
  representability limits, and the M10-46 audit row).
- Deferred real desktop Excel/VBA acceptance scenarios (unexecuted): [excel-acceptance-vba.md](excel-acceptance-vba.md)
  and [docs/EXCEL-ACCEPTANCE.md](../EXCEL-ACCEPTANCE.md). These remain marked **unexecuted** until a
  real Excel/VBA harness is available; synthetic tests are not Excel validation.
- V3 representability/round-trip matrix and host fail-closed behavior: [object-model-matrix.md](object-model-matrix.md).
