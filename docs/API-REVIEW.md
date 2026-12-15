# Rust API Guidelines Review (M12-09)

Scope: `teburu` facade, `teburu-runtime` binding/input/request/runtime API, and
`teburu-vba` host/object-model/session APIs. Review date: 2026-12-15.

## Findings and fixes

| Area | Guideline / convention | Finding | Resolution |
|---|---|---|---|
| Naming | Clear noun/verb names; no stuttering; stable IDs | Public IDs are distinct newtypes (`WorkbookId`, `SheetId`, `NodeId`, `EdgeId`); manifest/target/value types use domain nouns and `with_*` builders | No rename needed; ID internals now share `Arc<str>` without changing API semantics |
| `#[non_exhaustive]` | Additive evolution for public error enums | `FacadeError`, `RuntimeError`, `ConversionError`, and `VbaError` were exhaustive | Added `#[non_exhaustive]`; internal exhaustive matches in CLI, webservice, and WASM mapping add explicit `_ => "unknown"` fallback arms |
| Error conventions | Typed errors, `Display`, `std::error::Error`, `# Errors` docs; Excel errors are data | Errors implement `Display`/`Error`; fallible public methods document `# Errors`; Excel errors stay in `Value::Error`/`OutputValue::Error` | Verified; added `Send + Sync + 'static` error assertion in `crates/teburu/tests/api_guidelines.rs` |
| Trait sealing | Seal traits not intended for downstream implementation | `HostProvider`, `Workflow`, `WorkbookHost`, `HostServices`, `ProjectPasswordVerifier`, and `Transport` are deliberate host/extension points | **Waiver:** keep open for external host/workflow/network/VFS implementations; document that adding required methods is a breaking change and new behavior must be added through defaulted methods or new traits |
| Ownership / `Send`/`Sync` | Document thread-safety; assert where relevant | Value-owned facade types and errors are `Send + Sync`; `Runtime`, `WorkbookRuntime`, and VBA sessions own single-threaded host/calc/VBA handles (`Rc<RefCell<_>>`, boxed non-`Send` trait objects) | Assert `Send + Sync` for `ImportedWorkbook`, `WorkbookBundle`, and `FacadeError`; document `Runtime`/`WorkbookRuntime`/VBA sessions as single-threaded (no ambient threads; move across threads by rebuilding/serializing) |
| Builders | Consistent `with_*` consumption for options/manifests | `RuntimeOptions`, `BindingManifest`, `InputBinding`, and runtime session options expose consuming `with_*` builders; public option structs retain documented fields | Verified; no breaking field removals |
| Docs / examples | Crate-level docs, doctested examples, runnable examples | Facade/runtime/VBA crate docs include examples; `crates/teburu/examples/{native_service,vba_embedding,workflow_inputs,memory_profile}.rs` cover embedding, VBA, typed workflow input, and memory profiling | Verified; `missing_docs`/`missing_debug_implementations` remain warnings to avoid churning internal public modules before the 1.0 snapshot |

## Verification

```bash
cargo test --locked -p teburu --test api_guidelines
cargo check --locked --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

The ownership assertions live in `crates/teburu/tests/api_guidelines.rs` and
run in normal workspace `nextest` (zero skipped tests).

## 1.0 snapshot and release gates (M12-10)

The 1.0 public API snapshot is checked in at
[`docs/api/public-api-1.0.0.txt`](api/public-api-1.0.0.txt) and diffed by
`scripts/semver_gate.sh` in CI. See [API.md](API.md) for the checked-in
snapshot, feature-powerset, MSRV, JSON Schema/TypeScript codegen, dependency
review, and Cargo/npm AGPL metadata checks. Evidence summaries live in
[DEPENDENCIES.md](DEPENDENCIES.md) and [schema/README.md](schema/README.md).
