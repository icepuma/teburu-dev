# Post-1.0 backlog and roadmap

This backlog is groomed for publication after 1.0 (M12-17). Items are ordered
by expected user impact and risk; none are part of the 1.0 compatibility
promise unless explicitly stated in [RELEASE-NOTES-1.0.md](RELEASE-NOTES-1.0.md).
Maintenance cadence and triage process are in [MAINTENANCE.md](MAINTENANCE.md).

## 1. Calculation and performance follow-ups

- **Compiled formula execution for 100k full recalc (M6-19/M12-08):** current
  4,000-formula full recalc is ~5.68 ms (projected ~142 ms/100k vs ≤100 ms SLO);
  add a simple-formula/bytecode fast path while preserving fuel/depth/error
  semantics.
- **Import/graph throughput:** property graph build ~2.5 MiB/s and large dense
  import ~7.3 MiB/s vs the 10 MB/s SLO; add 1–5 MB workbook and 10 MB
  bundle/ZIP workloads, profile graph projection/XML scanning, and keep the
  native/WASM latency, memory, and noise-aware benchmark gates current.
- **WASM size trimming:** close remaining core/full pack deviations from the
  original 2 MB/800 KB and 8 MB/3 MB targets while retaining feature packs and
  the hard regression budgets in `docs/benchmarks/wasm-sizes.json`.
- **Prior-art benchmark automation:** run comparable local workloads for
  Formualizer/IronCalc/calamine/Elixcee/WolfXL where licenses and build
  reproducibility permit, publishing methodology and caveats alongside
  `docs/benchmarks/REPORT.md`.
- **Parallel calculation / streaming:** bounded parallel evaluation for
  independent DAG components, streaming import/export for multi-hundred-MB
  workbooks, and larger runtime-model benchmarks (≤50k populated cells).

## 2. Workbook format and mutation scope

- **F3 structural edits:** row/column insertion/deletion, sheet moves, and
  table/defined-name restructuring with fail-closed guardrails and lossless
  OOXML preservation (post-1.0, see ADR-0001/FIDELITY.md).
- **Additional formats:** `.xlsb`, legacy BIFF8 `.xls`, ODS/CSV import/export
  (CSV remains explicitly out of 1.0 scope); each format requires its own
  fidelity/schema/security design and tests.
- **Optional compact binary bundle encoding:** revisit ADR-0026 only if a
  measured 10 MB workload justifies it; JSON/NDJSON/ZIP remain normative and
  fail-closed.
- **Streaming and very large workbooks:** bounded-memory package/XML/graph
  pipelines beyond current limit profiles.

## 3. VBA and capability expansion

- **Additional VBA host-capability plugins/providers:** richer host-object
  factories, custom VFS/network providers, and provider SDK documentation
  beyond the 1.0 sandbox.
- **OS-specific VBA remains unsupported:** Win32/DLL `Declare`, arbitrary
  COM/ActiveX, shell/process/registry, and UI automation stay out of scope
  unless a future ADR changes the sandbox/security contract.
- **Real Excel/VBA acceptance automation:** execute the deferred Office.js/COM
  harnesses on a real Excel environment, record reviewed evidence, and close
  `docs/UNVERIFIED-PARITY.md` items (see `docs/EXCEL-ACCEPTANCE.md` and
  `docs/vba/excel-acceptance-vba.md`).

## 4. Platform, locale, and integration

- **Locale expansion:** additional locales for number/date/text/function
  formatting and parsing with native↔WASM parity fixtures.
- **Optional WIT component / `no_std` exploration:** revisit only after 1.0
  with a new ADR; native FFI/C ABI remains out of scope (ADR-0024).
- **Example webservice hardening:** production-auth/rate-limit/TLS guidance,
  connection hardening, and deployment examples while keeping the wrapper
  example-only and AGPL §13 source-offer compliant.
- **Catalog refresh automation:** scheduled Microsoft function/VBA inventory
  refresh with diff reports, review queue, and CI-checked dashboards.

## 5. Release and maintenance automation

- Scheduled dependency/wild-corpus/fuzz/benchmark review jobs and release
  notes generation; keep trusted crates.io/npm publishing and provenance
  enabled when repository variables/credentials are configured.
- Broader cross-platform performance baselines and allocator-level profiling
  where `unsafe`-free constraints permit.
