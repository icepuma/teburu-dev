# Teburu threat model and abuse cases

**Scope:** the Teburu workspace/runtime (OOXML/OPC import/emission, formula/calculation engine, bundle codecs, runtime bindings/requests/validation, VBA parser/interpreter/object model/forms/capabilities, browser/WASM facade, CLI, and optional example webservice wrapper) when processing **untrusted workbooks, bundles, manifests, macros, requests, and host inputs**.

Teburu assumes workbook/macro files, bundles, JSON manifests/runtime responses, and JS host inputs are attacker-controlled. Hosts are trusted to configure capabilities/allowlists/quotas and to render UI/messages; a host must never grant ambient filesystem/network/process/COM permissions implicitly. Real Excel/VBA parity is unverified; this document covers safety/isolation/resource boundaries, not semantic correctness.

## Trust boundaries and assets

- **Untrusted input bytes:** `.xlsx/.xlsm/.xltx/.xltm` archives, `vbaProject.bin` CFB streams, bundle JSON/NDJSON/ZIP blobs, manifests/responses, VBA source/designer streams.
- **Protected assets:** host filesystem/network/environment/clipboard/credentials, browser origin/DOM/local storage, process/OS resources, other workbooks/sessions, macro project bytes (`vbaProject.bin` read-only), lossless workbook fidelity, computation integrity/determinism, AGPL/source-availability and license compliance.
- **Capability boundary:** VFS mounts, HTTP(S) transport, environment map, clipboard, file pickers/forms/UI prompts, host object factories, and external data/cube/RTD/web capabilities are explicit allowlisted host services; everything else is denied with typed diagnostics.

## Abuse cases and mitigations

### Archive/OPC/OOXML and XML parsing

| Threat | Abuse case | Mitigation / evidence |
|---|---|---|
| ZIP bombs / decompression bombs | Tiny archive expanding to huge XML/parts or enormous entry counts | Hardened OPC reader: entry/total-size/compression-ratio limits, bounded part reads, CRC verification, ZIP64 handling (`teburu-ooxml` package/adversarial tests). |
| Path traversal / duplicate / case-conflicting entries | `../`, absolute paths, backslashes, duplicate/case-colliding names overwriting parts | Normalized/rejected before any filesystem extraction; no filesystem extraction ever occurs; duplicate/case-conflict rejection; adversarial fixtures (`fixtures::adversarial`, `adversarial_fixtures.rs`). |
| DTD/XXE/billion-laughs | External entity expansion, DTD/parameter entities, entity bombs in XML | Quick-xml DTD/entity rejection, depth/attribute/size limits, no network/file resolution; hardened XML tests/mutations (`xml.rs`, `validate.rs`). |
| Malformed UTF/encodings/XML | Unsupported encodings, invalid UTF-16/UTF-8, malformed spans causing panics/overwrites | Typed `UnsupportedXmlEncoding`/parse errors, fail-closed patcher, bounded token diff, transactional emission; only validated span edits. |
| Corrupt relationships/content types | Missing targets, duplicate IDs, wrong owner/source | OPC resolver/own validators reject with typed diagnostics; emission blockers for signed/encrypted guards. |
| Signature/encryption/IRM stripping | Editing a signed/encrypted workbook silently invalidates protection | Capability detection/guardrails refuse edits by default; F0 pass-through byte-identical for pristine/signed content. |
| OLE/CFB wrapper phishing/encryption | Encrypted `.xlsx` OLE wrapper or malformed CFB | Format detection returns typed encrypted-ole/unsupported errors; VBA CFB reader validates header/FAT/directory/stream bounds/duplicates/cycles. |
| Macro auto-execution | Opening a workbook runs macros/`Auto_Open`/`Workbook_Open`/events/ActiveX | Never auto-run on import/open; VBA events explicit-only; wild macros parse-only in tests; trust/auto-run policy documented (`docs/vba/events-trust.md`, ADR-0007). |

### Formula, calculation, and bindings

| Threat | Abuse case | Mitigation / evidence |
|---|---|---|
| Formula/AST bombs | Deep nesting, huge formulas, pathological shared/structured/array formulas | Parser source/length/depth/AST-node limits; malformed/hand-built IR returns values/errors not panics; pseudo-fuzz tests (`teburu-formula`, `teburu-calc`). |
| Huge ranges/arrays/spills | Whole-column materialization, giant dynamic arrays, spill floods | Sparse reference iteration, bounded array cells, total spill-cell budget, stabilization pass cap, deterministic `#SPILL!`/limit diagnostics; fuel/steps. |
| Recursive lambdas/defined names | Infinite recursion/cycles exhausting stack/time | Call-depth/recursion limits, SCC cycle detection/iterative mode caps, fuel metering; diagnostics separate from error values. |
| Regex complexity / ReDoS | Catastrophic backtracking in `REGEX*` | In-house bounded backtracking VM with pattern/input/step/depth/group/instruction/repeat caps mapped to typed limit errors (ADR-0023). |
| Resource exhaustion in runtime | Huge sessions/snapshots/messages/error explanations, endless workflows | Per-call fuel/limits, bounded messages/explanations/traces, workflow/request caps, deterministic state machine. |
| Malicious binding manifests | Duplicate/reserved names, out-of-bounds/huge ranges, overwriting formulas, invalid defaults/shapes/constraints, unknown/newer schema | Manifest validation and wire DTO fail-closed decode/version checks; explicit overwrite policy; field-level diagnostics; fuzz/mutation tests. |
| Hostile input values/responses | Non-finite numbers, huge matrices/blobs, mismatched types/shapes, extra/duplicate/invalid request responses | Explicit typed conversions/constraints/shape checks; atomic batch/response validation; idempotent/exact request-id matching; blobs bounded; no panic on arbitrary mutation. |
| XML/capability outbound (`FILTERXML`, `WEBSERVICE`, cube/web) | XML parser bombs, SSRF/allowlist bypass, oversized/slow responses | Bounded XML parser (DTD/entity rejection, size/depth/node limits), URL validation/allowlists/consent/size/time/redirect/rate limits, deterministic mock transport, no ambient network; capability absence diagnostics. |

### Lossless export/import and bundle codecs

| Threat | Abuse case | Mitigation / evidence |
|---|---|---|
| Bundle import bombs | Huge JSON/NDJSON/ZIP, deep nesting, huge blobs, path traversal container names | Wire/import limits (entries/bytes/depth/counts), streaming NDJSON with line limits, ZIP validation, typed errors before partial state; fuzz/mutation non-panic tests. |
| Blob corruption/substitution | SHA-256 mismatch, missing/unreferenced blobs, truncated ZIP/base64 | Content-addressed blobs validated on decode/restore/pre-emit; missing/corrupt blob fails closed; graph-only read-only emit refusal. |
| Schema smuggling | Unknown fields, duplicate IDs/entries, newer/unsupported schema versions | Fail-closed DTO decoding (`deny_unknown_fields`), duplicate checks, version/migration policy rejecting newer versions; graph-only read-only flag. |
| Lossless integrity loss | Untouched parts/tokens/`vbaProject.bin` rewritten or dropped | Raw-span patching/token whitelist checks, untouched-part byte hash comparison, raw part copy, F0 exact bytes, fail-closed on unprovable layouts; validators/wild round-trips. |
| Signature/encrypted guardrails | Silent edit breaks signatures or strips protection | Emit blockers and typed unsupported errors; no silent fallback. |

### VBA runtime, object model, forms, and capabilities

| Threat | Abuse case | Mitigation / evidence |
|---|---|---|
| OS escape / sandbox bypass | `Declare` Win32/DLL, `Shell`, process spawn, registry, arbitrary COM/`CreateObject`/`GetObject`, ActiveX, UI automation, macOS `MacScript` | Static symbol diagnostics and runtime denial with typed sandbox diagnostics; only allowlisted host object factories/VFS/transport/env/clipboard/picker capabilities; `GetObject` always denied; adversarial tests (`vba_security.rs`). |
| Ambient I/O via file/network functions | `Open`/`Dir`/`FileCopy`/`FSO`/`XMLHTTP` reaching host filesystem/network | All file statements/FSO map to sandboxed in-memory VFS mounts with confinement/case/quotas/read-only checks; HTTP requires policy allowlist/consent/limits and injected mock/host transport; no raw sockets/DNS/processes; tests for traversal/device paths/quota/SSRF/denials. |
| Unbounded execution/allocation | Infinite loops, deep recursion, huge strings/arrays/collections/events, infinite event recursion | Fuel/steps, call depth, array/string/object limits, event `EnableEvents`, reentrancy suppression, depth/handler caps, deterministic limit diagnostics; pseudo-fuzz malformed source never panics. |
| Prompt/form/input abuse | Fake/malformed/mismatched responses, state corruption across resume, hidden blocking UI | Typed request/response protocol, journal/replay deterministic resume, atomic invalid/mismatched response rejection, decline/cancel/timeout, snapshot/reset invalidation, bounded messages/forms; no blocking UI or ambient sleeps (`Wait` through capability). |
| Macro persistence tampering | Editing/adding modules or mutating `vbaProject.bin`, structural edits bypassing guardrails | `vbaProject.bin` read-only/byte-preserved; module editing unsupported; macro document edits flow through host/document APIs with fail-closed unsupported structural/V3 persistence until wired. |
| Protected project cracking | Brute force/wrong password execution/modify bytes | Host-supplied password verification (MS-OVBA hash/SHA-1) only; wrong/missing typed error; no cracking/brute force; bytes preserved. |
| Privilege via host object factories | Malicious ProgID/COM object or property invoking OS features | Explicit allowlisted factories only (Dictionary/VFS FSO/ADODB.Stream/transport XMLHTTP etc.), typed member dispatch/errors, no arbitrary COM; limits/tests. |
| Excel object model state escape | Out-of-bounds Range/Sheets/writes, unsupported actions silently succeed | Typed/validated indexes/addresses/bounds; fail-closed `vba.object.unrepresentable` for unmodeled V3 metadata/structural ops; no silent no-ops. |
| Form designer parsing | Malformed/oversized binary/text designer streams | Bounded synthetic designer parser with typed errors; binary VB6 designer streams unsupported/fail closed. |

### Browser/WASM and example webservice

| Threat | Abuse case | Mitigation / evidence |
|---|---|---|
| JS boundary panics/XSS/eval | Interpreter traps on untrusted bytes, `eval`/`new Function` violating CSP, unbounded JS handles/memory | No unwrap/expect on untrusted input, typed JS errors (`code`/`message`/`details`), dev-only panic hook, no eval/new Function requirement, explicit `free`/dispose/lifecycle, no SharedArrayBuffer/COOP-COEP requirement, input-provider isolation/no ambient secrets; WASM tests/smoke. |
| Host callback abuse | JS callbacks blocking/re-entering/throwing, ambient fetch/fs via library | Synchronous host provider contract with typed errors; library never performs ambient network/fs/UI; browser provides fetch/files only through explicit callbacks; worker cancellation via limits/termination. |
| Webservice wrapper exposure | Unbounded uploads/requests, path traversal, calculation logic in wrapper, missing AGPL source offer | Example-only thin wrapper: request/size/time limits, no calculation logic, typed errors, source-offer endpoint/page linking repository; not release-gating. |

### Supply chain, licensing, wild corpus

| Threat | Abuse case | Mitigation / evidence |
|---|---|---|
| Malicious/unsafe fixtures | Committed malware/PII/archive bombs/non-redistributable wild files, auto-run macros | Wild corpus manifest/hash/license/terms/screening/quarantine governance (ADR-0010), `xtask fixtures verify`/`wild verify`, parse-only tests, adversarial fixtures quarantined and fail-closed. |
| Dependency/license compromise | Non-AGPL-compatible dependency, duplicate crates, wildcard/unknown registry source | `deny.toml`/`cargo-deny`, dependency allowlist per crate (`xtask deps check`), from-scratch engine policy, Dependabot updates, audit. |
| CI/release compromise | Unpinned actions, excessive token permissions, untrusted PR code, stale artifacts | Actions pinned by commit SHA, least-privilege permissions, concurrency/timeouts, `--locked`, release dry-run/provenance/checksums/AGPL notices. |

## Residual risks and deferred acceptance

- **No real Excel/VBA oracle:** semantic parity/safety of edge behaviors is derived from docs/synthetic tests and tracked in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md) and [EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md).
- **VBA resume uses deterministic journal replay:** hosts must be deterministic for first-time interaction resolution; malformed/non-deterministic hosts can cause replay mismatch, which is rejected atomically.
- **V3 object-model metadata persistence:** in-memory host effects only until OOXML persistence/round-trip integration; Core/Document hosts fail closed rather than dropping edits.
- **Capability transports are host-mediated:** real filesystem/network safety ultimately depends on host adapters honoring allowlists/quotas; Teburu provides the policy/enforcement types, mocks, and fail-closed absence behavior.
- **Performance/resource budgets** must be validated by the benchmark/fuzz campaigns (`M12-02`, `M12-04`, `M12-08`) before 1.0; limits are configurable and can be lowered by hosts.
- **Coverage-guided fuzzing:** nightly deterministic fuzz/property/limit smoke runs across the workspace, and the scheduled `fuzz` job runs bounded `cargo-fuzz` campaigns across 13 targets for OOXML/ZIP/XML import + patched emission, formula parse/bind/evaluate, runtime manifests/session/protocol JSON, bundle JSON/ZIP/NDJSON codecs, VBA CFB/MS-OVBA project parsing, VBA source/form-designer/URL/range parsing, sandboxed VBA interpreter/object-model/session execution, and VBA wire/session/report/inventory DTOs using synthetic + screened wild-corpus seeds (`fuzz/`, `scripts/seed_fuzz_corpus.sh`). Miri covers `teburu-core`, `teburu-formula`, and `teburu-runtime`/`teburu-vba` unit tests, and ASan runs native crate tests with overflow checks. UBSan is unavailable in rustc nightly (documented in `docs/RELEASE.md`/`docs/THREAT-MODEL.md`).

## Reporting and triage

Follow [SECURITY.md](../SECURITY.md): private GitHub vulnerability reporting, no public issues for vulnerabilities, sanitized minimal repros. Triage against this threat model and the checklist risk register; fixes add regression tests/fixtures and update this document and `UNVERIFIED-PARITY.md` when behavior changes.

## M12-01 security audit evidence (2026-12-15)

Re-ran the threat model against the implemented system (runtime input/capability
protocol, wild corpus/demo-set-1, bundle codecs, browser/WASM bridge, VBA
sandbox/forms/VFS/network/host objects, example webservice, supply chain/licensing):

- `cargo deny check bans licenses sources advisories` — advisories, bans, licenses,
  and sources all `ok` (workspace dependency graph, AGPL-compatible allowlist,
  crates.io-only sources).
- `python3 scripts/release_artifacts.py check` and `all --output-dir ...` —
  workspace/npm version + `AGPL-3.0-or-later` metadata alignment, deterministic
  CycloneDX SBOM (128 components), `SOURCE-OFFER.md` pointing to
  `https://github.com/icepuma/teburu-dev`, `LICENSE`/`LICENSE.npm`, and
  `SHA256SUMS` generated.
- Webservice source offer verified at `GET /`/`GET /source-offer` and
  `GET /v1/schema` (`source_offer` = repository URL); example-only limits and
  no-calculation-logic boundary documented in `docs/schema/webservice-v1.md`.
- Miri surfaced a target-dependent rounding discrepancy in
  `teburu-vba` `Decimal::to_f64` (`powi` under Miri produced
  `12.339999999999995` vs `12.34`); fixed by using exact decimal power literals
  for scales 0–28 so native/Miri/WASM paths agree. Miri and ASan jobs were
  expanded in `.github/workflows/nightly.yml`.
- Reporting/triage process and sandbox limitations remain documented in
  [SECURITY.md](../SECURITY.md), [RESOURCE-LIMITS.md](RESOURCE-LIMITS.md), and the
  residual-risk section above; no open P0/P1 findings from this audit. Real
  Excel/VBA parity remains deferred/unverified as recorded in
  [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md).
