# Teburu documentation

## Start here

**First run.** Follow the [workbook example](../README.md#quick-start). It uses a local file.
You can check the result without Excel or a registry account.

| Goal | Read first | Check your result |
|---|---|---|
| Run a model from a script | [Calculate a quote and trace an error](CLI.md#calculate-a-quote-and-trace-an-error) | Check the exit code and the JSON report. Exit 3 means the workflow needs a response. |
| Build a Rust service | [Native service example](../crates/teburu/examples/native_service.rs) | Compare outputs before and after a batch of inputs. See [runtime sessions](RUNTIME.md). |
| Run the workbook viewer | [Site tasks](../CONTRIBUTING.md#workbook-viewer) | Run `cuenv t site-check`. Pushes to `main` deploy the site after the site checks pass. |
| Use a browser Worker | [Browser guide](WASM.md) | Run `bun run test:e2e` in [the package](../packages/teburu-wasm/README.md). |
| Save or restore a workbook | [Fidelity levels](FIDELITY.md) | Compare bytes for an unchanged file. For an edit, check the emission report and reopen the output. |
| Check feature support | [Functions](functions/dashboard.md), [VBA](VBA.md), [formats](FAQ.md) | Read [unverified cases](UNVERIFIED-PARITY.md) before relying on Excel compatibility. |
| Fix a defect | [Change and test map](#change-and-test-map) | Use [contributor checks](../CONTRIBUTING.md). Agents must also read [AGENTS.md](../AGENTS.md). |

## Troubleshooting

| Symptom | First check | Next action |
|---|---|---|
| The CLI exits with 2 | Read `error.kind` and `error.message` on standard error. | Check [arguments](CLI.md), [schemas](schema/README.md) and [limits](RESOURCE-LIMITS.md). |
| An input changes but the saved file does not | Runtime inputs are temporary. | Check the [emission and checkpoint steps](../crates/teburu/RUST-EMBEDDING.md#9-emission-and-session-checkpoints) and [edit restrictions](FIDELITY.md). |
| A cell shows an Excel error | Use `teburu explain` with the same model inputs. | Check the [error codes](ERROR-CODES.md) and [function notes](functions/PARITY-NOTES.md). |
| A binary lookup gives an unexpected result | Check the [order of the keys](PERFORMANCE.md#sorted-lookup-measurements). | Use mode `2` for ascending keys or `-2` for descending keys. Use `1` for unsorted data. |
| A workflow stops for input | Check the pending request ID and type. | Supply the requested [input or capability result](RUNTIME.md) before resuming. |

## Change and test map

For GitHub Actions, edit the [cuenv pipelines](../CONTRIBUTING.md#github-actions) and verify the [required check](BRANCH-PROTECTION.md).

Run commands from the repository root. Replace the two placeholders in
`cargo test --locked --all-features -p PACKAGE --test TEST` with one row below.
For example, run `cargo test --locked --all-features -p teburu-functions --test functions_more binary_lookup` to check binary search.

| Problem | Package | Test | What to check |
|---|---|---|---|
| A file fails to load | `teburu-ooxml` | [import](../crates/teburu-ooxml/tests/import.rs) | Reduce the case to a worksheet or package. Check the typed error. |
| An edit changes other XML | `teburu-ooxml` | [matrix_conformance](../crates/teburu-ooxml/tests/matrix_conformance.rs) | Compare untouched parts and reopen the file. |
| A formula parses incorrectly | `teburu-formula` | [parser_ast](../crates/teburu-formula/tests/parser_ast.rs) | Check tokens, precedence and source spans. |
| A lookup gives the wrong position | `teburu-functions` | [functions_more](../crates/teburu-functions/tests/functions_more.rs) | Test arrays and cell ranges with the same keys. |
| A result is stale after an edit | `teburu-calc` | [incremental](../crates/teburu-functions/tests/incremental.rs) | Compare incremental and full calculation. |
| An input affects the wrong output | `teburu-runtime` | [incremental_bindings](../crates/teburu-runtime/tests/incremental_bindings.rs) | Check the binding target and reset behavior. |
| A macro stops or resumes incorrectly | `teburu-vba` | [vba_resume](../crates/teburu-vba/tests/vba_resume.rs) | Use synthetic VBA and a mock host. Never run downloaded macros. |
| A bundle loses data | `teburu` | [bundle_lossless](../crates/teburu/tests/bundle_lossless.rs) | Check blobs, hashes and restored bytes in all three formats. |

Use [synthetic fixtures](TESTKIT.md) for expected results. Use [public workbooks](WILD-CORPUS-HOWTO.md)
for import, rejection and preservation tests. Run `cargo run --locked -p xtask -- ci` or [`cuenv t ci`](../CONTRIBUTING.md#cuenv-tasks) for workspace changes.

## Tutorials and quickstarts

- [Root README quick start](../README.md#quick-start) — inspect, export, restore and compare a sample workbook.
- [Native Rust embedding guide](../crates/teburu/RUST-EMBEDDING.md) — import, bind, recalc, emit, bundles, VBA, and limits.
- [Browser TypeScript/WASM guide](WASM.md) — install, initialize, use `Workbook`/`WorkbookRuntime`/VBA, and run in a Worker.
- [CLI guide](CLI.md) — `validate`, `run`, `explain`, `info`, `emit`, and bundle commands.
- [Worksheet function docs on teburu.dev](https://teburu.dev/docs/) — browse mapped functions, usage examples, capability requirements and verification gaps. The source is the generated [OKF v0.3 bundle](okf/index.md).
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
| Public Rust API | [Public API and semver](API.md), [Rust API Guidelines review](API.md#rust-api-guidelines-review-m12-09), [API snapshot](api/public-api.txt) |
| Wire schemas | [Schema index](schema/README.md), [bundle-v1](schema/bundle-v1.md), [graph-v1](schema/graph-v1.md), [runtime-v1](schema/runtime-v1.md), [vba-v1](schema/vba-v1.md), [webservice-v1](schema/webservice-v1.md) |
| CLI | [CLI guide](CLI.md) |
| Errors and limits | [Error codes](ERROR-CODES.md), [Resource limits](RESOURCE-LIMITS.md) |
| Worksheet functions | [Website docs](https://teburu.dev/docs/), [OKF bundle](okf/index.md), [Functions README](functions/README.md), [Coverage dashboard](functions/dashboard.md), [Number-format engine](functions/FORMAT-ENGINE.md), [Custom functions](functions/CUSTOM-FUNCTIONS.md) |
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

- [Conformance report](CONFORMANCE.md) and [tests for open cases](CONFORMANCE.md#tests-for-open-cases) — results, test commands and remaining Excel checks.
- [Stress campaign](STRESS.md) — generated large/feature-rich workbooks and wild-corpus results.
- [Unverified parity register](UNVERIFIED-PARITY.md) — implemented behavior awaiting real Excel/VBA checks.
- [Deferred Excel/VBA acceptance pack](EXCEL-ACCEPTANCE.md) and [VBA acceptance pack](vba/excel-acceptance-vba.md).
- [Performance budgets](PERFORMANCE.md) and [measured benchmark report](benchmarks/REPORT.md).
- [Prepare a release PR and publish the tested files](RELEASE.md).
- [1.0 readiness audit](READINESS.md) — gate evidence matrix and explicit waivers.
- [Changes for 0.5.0](MIGRATION.md#changes-since-040), [for 0.4.0](MIGRATION.md#changes-since-030) and [for 0.3.0](MIGRATION.md#calculation-profiles-are-non-exhaustive).
- [0.1.0 release notes](RELEASE-NOTES-0.1.0.md) and [CHANGELOG](../CHANGELOG.md).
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
