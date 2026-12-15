# Teburu documentation

This page is the index for all Teburu documentation. Start with the [root README](../README.md) for the project overview and quick start, then pick the section that matches what you need.

Documentation is grouped by purpose:

- **Tutorials and quickstarts** help you get a working result for the first time.
- **How-to guides** answer "how do I do X?" for specific tasks.
- **Reference** states contracts, formats, APIs, and limits.
- **Explanation and design** covers architecture, decisions, and trade-offs.
- **Validation and release status** records what has been tested and what remains unverified.
- **Project and contribution** covers process, governance, and maintenance.

## Start here

| If you are... | Start with |
|---|---|
| New to the project | [Root README](../README.md), [Product brief](PRODUCT.md), [FAQ](FAQ.md) |
| Embedding Teburu in Rust | [Native Rust embedding guide](../crates/teburu/RUST-EMBEDDING.md), [Runtime guide](RUNTIME.md) |
| Building a browser app | [WASM guide](WASM.md), [WASM package README](../packages/teburu-wasm/README.md) |
| Using the CLI | [CLI guide](CLI.md) |
| Working on formulas or functions | [Functions README](functions/README.md), [Authoring guide](functions/AUTHORING.md), [Parity notes](functions/PARITY-NOTES.md) |
| Working on VBA | [VBA guide](VBA.md), [VBA reference](vba/) |
| Contributing code | [CONTRIBUTING.md](../CONTRIBUTING.md), [AGENTS.md](../AGENTS.md), [Architecture](ARCHITECTURE.md) |

## Tutorials and quickstarts

- [Root README quick start](../README.md#quick-start) — build/test commands for the workspace and WASM package.
- [Native Rust embedding guide](../crates/teburu/RUST-EMBEDDING.md) — import, bind, recalc, emit, bundles, VBA, and limits.
- [Browser TypeScript/WASM guide](WASM.md) — install, initialize, use `Workbook`/`WorkbookRuntime`/VBA, and run in a Worker.
- [CLI guide](CLI.md) — `validate`, `run`, `explain`, `info`, `emit`, and bundle commands.
- [Example webservice](../crates/teburu-webservice/README.md) — run the example HTTP wrapper locally or in Docker.

## How-to guides

| Task | Guide |
|---|---|
| Define workbook inputs, outputs, and bindings | [Runtime guide](RUNTIME.md) |
| Handle input, form, message, and capability requests | [Runtime guide](RUNTIME.md), [VBA forms and messages](vba/forms-inputs-messages.md) |
| Validate a model and explain broken references or errors | [Runtime guide](RUNTIME.md), [Error codes](ERROR-CODES.md) |
| Edit cells and emit a workbook without losing data | [Fidelity contract](FIDELITY.md), [CLI guide](CLI.md) |
| Export or import a `WorkbookBundle` | [Bundle schema](schema/bundle-v1.md), [Runtime guide](RUNTIME.md) |
| Invoke VBA macros, UDFs, or events safely | [VBA guide](VBA.md), [Invoking macros](vba/invoking-macros.md) |
| Configure VBA filesystem, network, environment, or host capabilities | [VBA capabilities and security](vba/capabilities-security.md) |
| Add a worksheet function | [Authoring guide](functions/AUTHORING.md), [Definition of done](functions/DEFINITION-OF-DONE.md) |
| Add or refresh a wild-corpus fixture | [Wild-corpus how-to](WILD-CORPUS-HOWTO.md), [demo-set-1 dataset](../fixtures/wild/demo-set-1/README.md) |
| Run benchmarks and size checks | [Performance policy](PERFORMANCE.md), [Benchmark report](benchmarks/REPORT.md), [xtask](XTASK.md) |
| Release a version | [Release procedure](RELEASE.md), [Maintenance](MAINTENANCE.md) |
| Write or move documentation | [Documentation maintenance](#documentation-maintenance) |

## Reference

| Area | Documents |
|---|---|
| Public Rust API | [Public API and semver](API.md), [Rust API Guidelines review](API.md#rust-api-guidelines-review-m12-09), [API snapshot](api/public-api-1.0.0.txt) |
| Wire schemas | [Schema index](schema/README.md), [bundle-v1](schema/bundle-v1.md), [graph-v1](schema/graph-v1.md), [runtime-v1](schema/runtime-v1.md), [vba-v1](schema/vba-v1.md), [webservice-v1](schema/webservice-v1.md) |
| CLI | [CLI guide](CLI.md) |
| Errors and limits | [Error codes](ERROR-CODES.md), [Resource limits](RESOURCE-LIMITS.md) |
| Worksheet functions | [Functions README](functions/README.md), [Coverage dashboard](functions/dashboard.md), [Number-format engine](functions/FORMAT-ENGINE.md), [Custom functions](functions/CUSTOM-FUNCTIONS.md) |
| VBA | [VBA guide](VBA.md), [Language coverage](vba/language-coverage.md), [Runtime library](vba/runtime-library-coverage.md), [Object model](vba/object-model-matrix.md), [Diagnostics](vba/diagnostics.md), [Events and trust](vba/events-trust.md) |
| Testing and automation | [Testkit](TESTKIT.md), [xtask](XTASK.md), [Coverage](COVERAGE.md), [Fuzz targets](../fuzz/README.md) |
| Dependencies | [Dependency review](DEPENDENCIES.md) |
| Example webservice | [Webservice README](../crates/teburu-webservice/README.md), [Webservice schema](schema/webservice-v1.md) |
| Browser package | [WASM guide](WASM.md), [npm package README](../packages/teburu-wasm/README.md) |

## Explanation and design

- [Architecture overview](ARCHITECTURE.md) — crate layers, boundaries, and data flow.
- [Architecture and delivery plan](plan/README.md) — full scope, contracts, and design rationale.
- [Architecture Decision Records](adr/README.md) — accepted decisions, one file per decision.
- [Product brief](PRODUCT.md) and [FAQ](FAQ.md) — personas, use cases, and common questions.
- [Lossless fidelity contract](FIDELITY.md) — F0/F1/F2/F3 guarantees and fail-closed edit rules.
- [Threat model](THREAT-MODEL.md) — untrusted workbook, bundle, VBA, and capability threats.
- [Prior art](plan/PRIOR-ART.md) — comparable projects and lessons.
- [Wild-corpus how-to](WILD-CORPUS-HOWTO.md) and [demo-set-1 dataset](../fixtures/wild/demo-set-1/README.md) — fixture policy, provenance, and dataset overview.
- [Governance](GOVERNANCE.md) — license, source-offer policy, versioning, and support.

## Validation, performance, and release status

- [Conformance report](CONFORMANCE.md) — synthetic conformance campaign and coverage totals.
- [Stress campaign](STRESS.md) — generated large/feature-rich workbooks and wild-corpus results.
- [Unverified parity register](UNVERIFIED-PARITY.md) — implemented behavior awaiting real Excel/VBA checks.
- [Deferred Excel/VBA acceptance pack](EXCEL-ACCEPTANCE.md) and [VBA acceptance pack](vba/excel-acceptance-vba.md).
- [Performance budgets](PERFORMANCE.md) and [measured benchmark report](benchmarks/REPORT.md).
- [1.0 readiness audit](READINESS.md) — gate evidence matrix and explicit waivers.
- [1.0 release notes](RELEASE-NOTES-1.0.md) and [CHANGELOG](../CHANGELOG.md).
- [Post-1.0 roadmap](ROADMAP.md) and [maintenance workflow](MAINTENANCE.md).
- [Migration and compatibility guide](MIGRATION.md).

## Project and contribution

- [Contributing guide](../CONTRIBUTING.md) — setup, checks, code rules, commits, and PRs.
- [Agent guide](../AGENTS.md) — operational instructions for coding agents.
- [Code of conduct](../CODE_OF_CONDUCT.md), [support](../SUPPORT.md), [security policy](../SECURITY.md).
- [Delivery checklist](plan/CHECKLIST.md) — task and gate history with evidence.
- [Branch protection](BRANCH-PROTECTION.md) — required checks and merge queue.
- [Release procedure](RELEASE.md) — dry-run, publish, provenance, and rollback/yank.

## Documentation maintenance

Keep the docs easy to scan and hard to misread:

1. **Put each fact in one place.** Usage lives in the relevant guide, contracts live in reference pages, rationale lives in ADRs or the plan, and gate evidence lives in [READINESS.md](READINESS.md) and [CHECKLIST.md](plan/CHECKLIST.md). Link instead of copying.
2. **Match the document to the reader.** User guides should not carry milestone history or internal audit notes. Reference pages should state current behavior, not plans. Design pages explain why.
3. **Keep the entry points current.** New documents must be linked from this index. If a command, path, or version changes, update [README.md](../README.md), [AGENTS.md](../AGENTS.md), and this index in the same change.
4. **Write plain English.** Short sentences, concrete commands, relative links, and descriptive link text. Avoid status walls, repeated bold emphasis, and unexplained checklist IDs outside the plan and readiness records.
5. **State uncertainty honestly.** Never describe synthetic, own-validator, or dry-run results as Excel-validated or published. Record deferred checks in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md).
