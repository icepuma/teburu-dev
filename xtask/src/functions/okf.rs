//! Generates and checks the OKF v0.3 worksheet-function knowledge bundle.
//!
//! The bundle lives in `docs/okf/` and is rendered by the website at `/docs/`.
//! It is generated from the checked-in function inventory so the website, the
//! OKF concepts, and the coverage dashboard cannot drift apart.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use serde::Serialize;

use super::{
    Inventory, InventoryFunction, counts_by_state, load_inventory, print_errors,
    validate_inventory, write_file,
};

const OKF_ROOT: &str = "docs/okf";
const INVENTORY_URL: &str =
    "https://github.com/icepuma/teburu-dev/blob/main/docs/functions/inventory.json";
const REPO_URL: &str = "https://github.com/icepuma/teburu-dev";
const OKF_VERSION: &str = "0.3";

struct FamilySpec {
    id: &'static str,
    title: &'static str,
    description: &'static str,
}

const FAMILIES: &[FamilySpec] = &[
    FamilySpec {
        id: "logical",
        title: "Logical",
        description: "Boolean logic, conditional branches, error handling and lambda helpers.",
    },
    FamilySpec {
        id: "information",
        title: "Information",
        description: "Cell and environment inspection, type checks and reference metadata.",
    },
    FamilySpec {
        id: "math",
        title: "Math and trigonometry",
        description: "Arithmetic, rounding, trigonometry, matrices, arrays and combinatorics.",
    },
    FamilySpec {
        id: "text",
        title: "Text",
        description: "Text extraction, formatting, search, regex and locale-aware conversion.",
    },
    FamilySpec {
        id: "date",
        title: "Date and time",
        description: "Date arithmetic, calendars, workdays, parsing and time values.",
    },
    FamilySpec {
        id: "lookup",
        title: "Lookup and reference",
        description: "Lookup, reference construction, dynamic arrays and reshaping functions.",
    },
    FamilySpec {
        id: "statistical",
        title: "Statistical",
        description: "Aggregates, distributions, hypothesis tests, regression and forecasting.",
    },
    FamilySpec {
        id: "financial",
        title: "Financial",
        description: "Time value of money, cash flows, securities, coupons and depreciation.",
    },
    FamilySpec {
        id: "engineering",
        title: "Engineering",
        description: "Radix conversion, bitwise operations, complex numbers, Bessel and units.",
    },
    FamilySpec {
        id: "database",
        title: "Database",
        description: "Criteria-based aggregation over database ranges.",
    },
    FamilySpec {
        id: "compatibility",
        title: "Compatibility",
        description: "Legacy Excel names kept as distinct canonical functions.",
    },
    FamilySpec {
        id: "cube",
        title: "Cube and OLAP",
        description: "Host-capability-backed cube and OLAP member functions.",
    },
    FamilySpec {
        id: "web",
        title: "Web",
        description: "URL, XML, linked-data, image and network capability functions.",
    },
    FamilySpec {
        id: "addin",
        title: "Add-in and automation",
        description: "Add-in and automation surfaces deliberately excluded from the engine.",
    },
];

fn yaml_string(value: &str) -> String {
    serde_json::to_string(value).expect("string serializes as JSON/YAML")
}

fn yaml_list(values: &[String]) -> String {
    let items: Vec<String> = values.iter().map(|value| yaml_string(value)).collect();
    format!("[{}]", items.join(", "))
}

fn generated_at(inventory: &Inventory) -> String {
    let date = inventory
        .review_log
        .iter()
        .map(|review| review.date.as_str())
        .max()
        .unwrap_or(inventory.source.retrieved.as_str());
    format!("{date}T00:00:00Z")
}

fn generated_line(inventory: &Inventory) -> String {
    let at = generated_at(inventory);
    format!(
        "generated: {{ by: \"process:teburu-xtask\", at: \"{at}\" }}\nverified: {{ by: \"process:teburu-xtask-functions-check\", at: \"{at}\" }}"
    )
}

fn source_entry(id: &str, resource: &str, title: &str) -> String {
    format!(
        "  - id: {}\n    resource: {}\n    title: {}",
        yaml_string(id),
        yaml_string(resource),
        yaml_string(title)
    )
}

fn markdown_cell(value: &str) -> String {
    value.replace('|', "\\|").replace(['\n', '\r'], " ")
}

fn arity(entry: &InventoryFunction) -> String {
    match (entry.min_args, entry.max_args) {
        (Some(min), Some(max)) if min == max => min.to_string(),
        (Some(min), Some(max)) => format!("{min}–{max}"),
        (Some(min), None) => format!("{min}+"),
        (None, Some(max)) => format!("0–{max}"),
        (None, None) => "—".to_owned(),
    }
}

fn capabilities(entry: &InventoryFunction) -> String {
    if entry.capabilities.is_empty() {
        "—".to_owned()
    } else {
        entry
            .capabilities
            .iter()
            .map(|capability| format!("`{capability}`"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn module_url(module: &str) -> String {
    format!("{REPO_URL}/blob/main/{module}")
}

fn function_link(entry: &InventoryFunction) -> String {
    let mut label = format!("[`{}`]({})", entry.name, entry.documentation_url);
    if !entry.aliases.is_empty() {
        let aliases = entry
            .aliases
            .iter()
            .map(|alias| format!("`{alias}`"))
            .collect::<Vec<_>>()
            .join(", ");
        label.push_str(&format!(" (alias: {aliases})"));
    }
    if entry.volatile {
        label.push_str(" · volatile");
    }
    label
}

fn source_link(entry: &InventoryFunction) -> String {
    let target = entry
        .module
        .as_deref()
        .map_or_else(|| INVENTORY_URL.to_owned(), module_url);
    format!("[source]({target})")
}

fn family_counts<'a>(
    inventory: &'a Inventory,
    family: &str,
) -> (usize, BTreeMap<String, usize>, Vec<&'a InventoryFunction>) {
    let mut counts = BTreeMap::new();
    let mut entries = Vec::new();
    for entry in &inventory.functions {
        if entry.family == family {
            *counts.entry(entry.state.clone()).or_insert(0) += 1;
            entries.push(entry);
        }
    }
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    (entries.len(), counts, entries)
}

fn family_title(family: &str) -> &'static str {
    FAMILIES
        .iter()
        .find(|spec| spec.id == family)
        .map_or("Other", |spec| spec.title)
}

fn family_description(inventory: &Inventory, spec: &FamilySpec) -> String {
    let (total, counts, _) = family_counts(inventory, spec.id);
    let supported = counts.get("supported").copied().unwrap_or(0);
    let gated = counts.get("capability_gated").copied().unwrap_or(0);
    let excluded = counts.get("excluded_by_adr").copied().unwrap_or(0);
    format!(
        "{total} catalog entries in the {} family: {supported} supported, {gated} capability-gated, {excluded} excluded by ADR.",
        spec.title
    )
}

fn family_concept(inventory: &Inventory, spec: &FamilySpec) -> String {
    let (total, counts, entries) = family_counts(inventory, spec.id);
    let supported = counts.get("supported").copied().unwrap_or(0);
    let gated = counts.get("capability_gated").copied().unwrap_or(0);
    let excluded = counts.get("excluded_by_adr").copied().unwrap_or(0);
    let mut output = String::new();
    output.push_str("---\n");
    output.push_str("type: Function Family\n");
    output.push_str(&format!("title: {}\n", yaml_string(spec.title)));
    output.push_str(&format!(
        "description: {}\n",
        yaml_string(&family_description(inventory, spec))
    ));
    output.push_str(&format!(
        "tags: {}\n",
        yaml_list(&["functions".to_owned(), spec.id.to_owned()])
    ));
    output.push_str("status: stable\n");
    output.push_str(&generated_line(inventory));
    output.push('\n');
    output.push_str("sources:\n");
    output.push_str(&source_entry(
        "inventory",
        INVENTORY_URL,
        "Teburu worksheet-function inventory",
    ));
    output.push('\n');
    output.push_str(&source_entry(
        "excel-reference",
        &inventory.source.url,
        &inventory.source.title,
    ));
    output.push('\n');
    output.push_str(&format!("x-teburu-family: {}\n", yaml_string(spec.id)));
    output.push_str(&format!(
        "x-teburu-counts: {{ total: {total}, supported: {supported}, capability_gated: {gated}, excluded_by_adr: {excluded} }}\n"
    ));
    output.push_str("---\n\n");
    output.push_str("# Functions\n\n");
    output.push_str(&format!(
        "{total} catalog entries in the {} family. {supported} are `supported`, {gated} are `capability_gated`, and {excluded} are `excluded_by_adr`.\n\n",
        spec.title
    ));
    output.push_str(
        "See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.\n\n",
    );
    output
        .push_str("| Function | State | Arity | Prefix | Capabilities | Description | Source |\n");
    output.push_str("| :--- | :--- | :--- | :--- | :--- | :--- | :--- |\n");
    for entry in entries {
        let mut description = markdown_cell(&entry.description);
        if let Some(note) = &entry.documentation_note {
            description.push_str(&format!(" ({})", markdown_cell(note)));
        }
        output.push_str(&format!(
            "| {} | `{}` | {} | {} | {} | {} | {} |\n",
            function_link(entry),
            entry.state,
            arity(entry),
            entry
                .prefix
                .as_deref()
                .map_or_else(|| "—".to_owned(), markdown_cell),
            capabilities(entry),
            description,
            source_link(entry),
        ));
    }
    output.push_str("\n# Related\n\n");
    output.push_str(
        "- [Bundle index](../index.md)\n- [Usage guide](../usage.md)\n- [Gap register](../gaps.md)\n- [Verification notes](../verification.md)\n",
    );
    output
}

fn index_concept(inventory: &Inventory) -> String {
    let counts = counts_by_state(inventory);
    let mut output = String::new();
    output.push_str("---\n");
    output.push_str(&format!("okf_version: {}\n", yaml_string(OKF_VERSION)));
    output.push_str("title: \"Teburu worksheet functions\"\n");
    output.push_str("description: \"Which Excel worksheet functions Teburu maps, how to call them in Rust, TypeScript/WASM and the CLI, and where the remaining gaps are.\"\n");
    output.push_str("license: \"AGPL-3.0-or-later\"\n");
    output.push_str("---\n\n");
    output.push_str("# Start here\n\n");
    output.push_str(
        "* [Using worksheet functions](usage.md) - Evaluate mapped functions in Rust, TypeScript/WASM and the CLI, choose feature packs, and inject host capabilities.\n",
    );
    output.push_str(&format!(
        "* [Gap register](gaps.md) - The {} capability-gated functions, the {} functions excluded by ADR, and the host behaviour when a capability is absent.\n",
        counts.get("capability_gated").copied().unwrap_or(0),
        counts.get("excluded_by_adr").copied().unwrap_or(0),
    ));
    output.push_str(
        "* [Verification notes](verification.md) - Parity areas that remain unverified against desktop Excel, plus the local support decisions.\n",
    );
    output.push_str("\n# Function families\n\n");
    for spec in FAMILIES {
        output.push_str(&format!(
            "* [{}](families/{}.md) - {}\n",
            spec.title, spec.id, spec.description
        ));
    }
    output.push_str("\n# Assets\n\n");
    output.push_str(
        "* [Structured function index](functions.json) - Machine-readable view of the same catalog, counts, and family metadata.\n",
    );
    output.push_str("\n# Maintenance\n\n");
    output.push_str("* [Update log](log.md) - Chronological history of this bundle.\n\n");
    output.push_str(&format!(
        "Generated from [the worksheet-function inventory]({INVENTORY_URL}) and the [Microsoft Excel functions reference]({}). The inventory baseline was retrieved on {}.\n",
        inventory.source.url, inventory.source.retrieved
    ));
    output
}

fn usage_concept(inventory: &Inventory) -> String {
    let at = generated_at(inventory);
    format!(
        r#"---
type: Guide
title: "Using worksheet functions"
description: "How to evaluate Teburu's mapped functions in Rust, TypeScript/WASM and the CLI, choose feature packs, and inject host capabilities."
tags: ["functions", "usage", "rust", "wasm", "cli"]
status: stable
generated: {{ by: "process:teburu-xtask", at: "{at}" }}
verified: {{ by: "process:teburu-xtask-functions-check", at: "{at}" }}
sources:
  - id: "rust-guide"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/crates/teburu/RUST-EMBEDDING.md"
    title: "Native Rust embedding guide"
  - id: "wasm-guide"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/WASM.md"
    title: "Browser TypeScript/WASM guide"
  - id: "cli-guide"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/CLI.md"
    title: "Teburu CLI guide"
  - id: "function-guide"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/functions/README.md"
    title: "Worksheet-function governance"
---

# Evaluation model

Teburu evaluates formulas with the built-in registry compiled into the current feature set. Evaluation is deterministic: the clock, RNG, locale, date system and host capabilities are injected by the caller. No calculation reads ambient network, filesystem, locale or time state.

# Rust

Use `teburu_functions::builtin_registry()` for one-off evaluation with `teburu_calc::evaluate_formula`. For a bound workbook service, `Runtime` and `WorkbookRuntime` use `builtin_registry()` internally; use `WorkbookRuntime::with_environment` when you need a custom `CalcEnvironment` with injected capabilities. The snippet below assumes `workbook` is a `teburu_core::Workbook` and `sheet` is a sheet handle from that workbook.

```rust
use teburu::teburu_calc::{{Limits, MockEnvironment, evaluate_formula}};
use teburu::teburu_functions::builtin_registry;

let registry = builtin_registry();
let mut environment = MockEnvironment::default();
let evaluation = evaluate_formula(
    workbook,
    &registry,
    &mut environment,
    &Limits::default(),
    sheet.id(),
    "=SUM(A1:A3)",
)?;
println!("{{:?}}", evaluation.value);
```

For a long-lived service, build a `Runtime` with a manifest and options, then call `set_inputs` and `recalculate`. See the [native Rust embedding guide](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu/RUST-EMBEDDING.md) for the complete flow.

Inject a host capability with `MockEnvironment::with_capability`:

```rust
let mut environment = MockEnvironment::default()
    .with_capability("ai", "text:en")
    .with_capability("transform.TRANSLATE", "text:bonjour");
```

# TypeScript and WASM

`@teburu/wasm` exposes `Workbook` and `WorkbookRuntime`. Call `recalculate` after edits, then read typed values. Excel errors are data, not thrown exceptions.

```ts
import init, {{ Workbook }} from '@teburu/wasm';

await init();
const workbook = new Workbook(bytes);
workbook.recalculate();
console.log(workbook.getValue('Sheet1', 'A3'));
```

Pass a deterministic environment to `Workbook.recalculate` or `WorkbookRuntime.fromBytes`:

```ts
import {{ WorkbookRuntime }} from '@teburu/wasm';

const runtime = WorkbookRuntime.fromBytes(bytes, manifest, {{
  environment: {{
    locale: 'de-DE',
    capabilities: {{
      ai: 'text:en',
      'transform.TRANSLATE': 'text:bonjour',
    }},
  }},
}});
```

The capability map uses the same payload grammar as Rust. The [WASM guide](https://github.com/icepuma/teburu-dev/blob/main/docs/WASM.md) covers the worker protocol, limits, errors and package exports.

# CLI

The optional CLI evaluates the same workbook engine from the command line:

```sh
cargo run --locked -p teburu-cli -- run model.xlsx --manifest bindings.json --inputs inputs.json
cargo run --locked -p teburu-cli -- explain model.xlsx --manifest bindings.json --inputs inputs.json --target output:total
```

`run` applies typed inputs and recalculates. `explain` traces an error cell or output back to its root cause. See the [CLI guide](https://github.com/icepuma/teburu-dev/blob/main/docs/CLI.md) for exit codes and schemas.

# Feature packs

`teburu-functions` defaults to `family-all`. `teburu` defaults to `full-functions`, which enables every worksheet-function family. Select individual families for smaller builds:

| Feature | Scope |
| :--- | :--- |
| `logical` | Boolean logic, error handling, `LET`/`LAMBDA` special forms and lambda helpers |
| `information` | `CELL`, `INFO`, type and reference checks |
| `math` | Arithmetic, rounding, trigonometry, matrices and combinatorics |
| `text` | Text, regex, byte functions and the `format` feature |
| `date` | Date and time functions |
| `lookup` | Lookup, reference, dynamic arrays and reshaping |
| `statistical` | Aggregates, distributions, tests, regression and forecasting |
| `financial` | Time value of money, cash flows, securities and depreciation |
| `engineering` | Radix, bitwise, complex, Bessel and units |
| `database` | Criteria-based database aggregates |
| `cube` | Host-capability cube and OLAP functions |
| `web` | URL, XML, linked-data, image and network capability functions |

For the browser package, `TEBURU_WASM_FEATURES=full-functions` selects the full worksheet-function set. `array`, `lambda` and `format` are also exposed as additive Cargo features in `teburu-functions`; the catalog groups array and lambda functions under their Excel reference families.

# Excel names, aliases and volatility

Each function entry links to Microsoft's official Excel function reference. The three supplemental Teburu distributions (`LOGISTIC.DIST`, `LAPLACE.DIST`, and `UNIFORM.DIST`) are not listed on Microsoft's alphabetical page; their entries link to the official reference index and carry an extension note.

The catalog records canonical uppercase names. Excel formula metadata prefixes such as `_xlfn.` and `_xlfn._xlws.` are stored separately from the canonical name; edited formulas are normalized with the required prefix. Legacy aliases are explicit: for example `CONCATENATE` resolves to `CONCAT`.

Volatile functions such as `NOW`, `TODAY`, `RAND`, `RANDBETWEEN`, `RANDARRAY`, `OFFSET`, `INDIRECT`, `CELL` and `INFO` read the injected clock, RNG or environment. They are deterministic under a fixed environment and do not read host state.

# Host capabilities

Capability-gated functions never perform ambient I/O. The host injects a capability value; when it is absent or denied, the function returns its documented Excel error (`#N/A`, or `#REF!` for `GETPIVOTDATA`) and records `TB-CALC-CAPABILITY-UNAVAILABLE`. The shared payload grammar is:

* `<capability>.<FUNCTION>.<args>` (arguments joined by `|`)
* `<capability>.<FUNCTION>`
* `<capability>`

Values parse as plain numbers/text, `num:`, `text:`/`str:`, `bool:`, `array:r1c1,r1c2;r2c1,r2c2`, or Excel error literals. State tokens `pending`/`enabled`/`ready`/`mock` produce `#GETTING_DATA`; `blocked`/`denied` produce `#BLOCKED!`.

See the [gap register](gaps.md) for every capability-gated function and its required capabilities.
"#
    )
}

fn gap_rows(inventory: &Inventory, state: &str) -> String {
    let mut entries: Vec<&InventoryFunction> = inventory
        .functions
        .iter()
        .filter(|entry| entry.state == state)
        .collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    let mut output = String::new();
    for entry in entries {
        if state == "capability_gated" {
            output.push_str(&format!(
                "| {} | {} | {} | {} | {} |\n",
                function_link(entry),
                family_title(&entry.family),
                capabilities(entry),
                markdown_cell(entry.reason.as_deref().unwrap_or("—")),
                markdown_cell(entry.adr.as_deref().unwrap_or("—")),
            ));
        } else {
            output.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                function_link(entry),
                family_title(&entry.family),
                markdown_cell(entry.adr.as_deref().unwrap_or("—")),
                markdown_cell(entry.reason.as_deref().unwrap_or("—")),
            ));
        }
    }
    output
}

fn gaps_concept(inventory: &Inventory) -> String {
    let counts = counts_by_state(inventory);
    let total = inventory.functions.len();
    let supported = counts.get("supported").copied().unwrap_or(0);
    let gated = counts.get("capability_gated").copied().unwrap_or(0);
    let excluded = counts.get("excluded_by_adr").copied().unwrap_or(0);
    let pending = counts.get("conformance_pending").copied().unwrap_or(0);
    let not_started = counts.get("not_started").copied().unwrap_or(0);
    format!(
        r#"---
type: Gap Register
title: "Coverage gaps and capability requirements"
description: "The capability-gated and excluded worksheet functions in Teburu, their required host capabilities, and the remaining verification gaps."
tags: ["functions", "gaps", "capabilities", "exclusions"]
status: stable
generated: {{ by: "process:teburu-xtask", at: "{at}" }}
verified: {{ by: "process:teburu-xtask-functions-check", at: "{at}" }}
sources:
  - id: "inventory"
    resource: "{inventory_url}"
    title: "Teburu worksheet-function inventory"
  - id: "adr-0025"
    resource: "{repo}/blob/main/docs/adr/0025-function-exclusions-and-capability-gating.md"
    title: "ADR-0025: Function exclusions, capability gating, and 1.0 conformance policy"
  - id: "parity"
    resource: "{repo}/blob/main/docs/UNVERIFIED-PARITY.md"
    title: "Unverified Excel/VBA parity register"
---

# Summary

The {retrieved} catalog snapshot has {total} entries: {supported} `supported`, {gated} `capability_gated`, {excluded} `excluded_by_adr`, {pending} `conformance_pending`, and {not_started} `not_started`.

This page separates two kinds of gap:

* **Host capability gaps** — the function is implemented, but needs a capability supplied by the embedding host.
* **Verification gaps** — the function is implemented and tested against specifications and synthetic fixtures, but has not been checked against desktop Excel.

# Capability-gated functions

These functions are registered and deterministic. When the required capability is absent or denied they return the documented Excel error and emit a `TB-CALC-CAPABILITY-UNAVAILABLE` diagnostic. The engine never performs ambient network, filesystem, UI or service calls. See [how to use functions](usage.md) for capability injection examples.

| Function | Family | Capabilities | Behavior without the capability | ADR |
| :--- | :--- | :--- | :--- | :--- |
{gated_rows}
# Excluded by ADR

These entries are deliberately outside the built-in worksheet-function scope. They are not silent stubs: each has an explicit reason and ADR reference in the inventory.

| Function | Family | ADR | Reason |
| :--- | :--- | :--- | :--- |
{excluded_rows}
# Verification gaps

No real desktop Excel or VBA oracle run has been executed. Every mapped function is tested with specification-derived, closed-form, independent-reference or synthetic fixtures; none is labeled Excel-validated. The main open areas are coercion and locale corners, binary-boundary rounding, financial conventions, forecasting and pivot layout, regex dialect limits, capability-backed host behavior, and native/WASM numerical equality.

Read the [verification notes](verification.md) for the parity areas and links to the full registers. The canonical sources are the [unverified parity register]({repo}/blob/main/docs/UNVERIFIED-PARITY.md) and [function parity notes]({repo}/blob/main/docs/functions/PARITY-NOTES.md).

# Related

* [Bundle index](index.md)
* [Using worksheet functions](usage.md)
* [Verification notes](verification.md)
"#,
        at = generated_at(inventory),
        inventory_url = INVENTORY_URL,
        repo = REPO_URL,
        retrieved = inventory.source.retrieved,
        gated_rows = gap_rows(inventory, "capability_gated"),
        excluded_rows = gap_rows(inventory, "excluded_by_adr"),
    )
}

fn verification_concept(inventory: &Inventory) -> String {
    let at = generated_at(inventory);
    let repo = REPO_URL;
    format!(
        r#"---
type: Reference
title: "Verification and parity notes"
description: "What Teburu verifies for worksheet functions, which behaviours remain unverified against desktop Excel, and where the detailed registers live."
tags: ["functions", "verification", "parity", "excel"]
status: stable
generated: {{ by: "process:teburu-xtask", at: "{at}" }}
verified: {{ by: "process:teburu-xtask-functions-check", at: "{at}" }}
sources:
  - id: "parity-register"
    resource: "{repo}/blob/main/docs/UNVERIFIED-PARITY.md"
    title: "Unverified Excel/VBA parity register"
  - id: "parity-notes"
    resource: "{repo}/blob/main/docs/functions/PARITY-NOTES.md"
    title: "Function-wave parity notes"
  - id: "acceptance"
    resource: "{repo}/blob/main/docs/EXCEL-ACCEPTANCE.md"
    title: "Deferred Excel acceptance pack"
  - id: "conformance"
    resource: "{repo}/blob/main/docs/CONFORMANCE.md"
    title: "Conformance report"
---

# Status

Real desktop Excel and VBA acceptance has **not** been executed. No Teburu output is labeled Excel-validated. Functions are implemented from Microsoft documentation, closed-form mathematics and independent reference values, and are covered by synthetic and wild-corpus tests. The [unverified parity register]({repo}/blob/main/docs/UNVERIFIED-PARITY.md) is the canonical risk record.

# Parity areas

| Area | What is tested | Remaining risk | Register IDs |
| :--- | :--- | :--- | :--- |
| Coercion, precision, dates, locale | Operators, blanks, errors, date systems, injected locale matrix | Excel internal precision cleanup, culture-specific grammar, alternate calendars, Turkish case rules | `CALC-001`–`CALC-010`, `LOCALE-001` |
| Text, regex and byte functions | Delimiters, formatting, bounded regex VM, width policy | Full Unicode/culture folding, Excel regex dialect, legacy codepages | `TEXT-001`–`TEXT-005`, `REGEX-001` |
| Math and rounding | Rounding families, combinatorics, matrices, reciprocal trig | Binary-boundary rounding, ill-conditioned pivots, preview coercion corners | `MATH-001`–`MATH-003`, `NEW-005`, `NEW-008` |
| Financial | TVM, cash flows, securities, coupons, depreciation | Multiple IRR roots, day-count corners, odd coupons, depreciation conventions | `FIN-001` |
| Engineering | Radix, bitwise, complex, Bessel, units | Boundary places, suffix selection, asymptotic accuracy, unit factors | `ENG-001` |
| Statistical | Aggregates, criteria, distributions, tests, regression, ETS | Extreme tails, one-tailed conventions, normal-equation stability, ETS solver approximation | `STAT-001`–`STAT-014`, `NEW-004` |
| Dynamic arrays and grouping | Spills, reshaping, `TRIMRANGE`, `GROUPBY`, `PIVOTBY` | Excel layout, captions, automatic headers and spill metadata corners | `CALC-008`, `NEW-001`–`NEW-003` |
| Capability functions | Mock payloads, allowlists, size/time caps, pending/denied states | Real network, cube, pivot, image and service transports are host responsibilities | `WEB-001`–`WEB-002`, `NEW-007`, `ADR-0025` |
| Lossless I/O and WASM | F0/F1 emission, bundle round-trips, native/WASM golden parity | Desktop Excel open-without-repair, full wild matrix, future toolchain libm differences | `OOXML-001`–`OOXML-011`, `WASM-001`–`WASM-002`, `AUDIT-002` |

# Local support decisions

On 2026-12-17 the last 15 worksheet implementations were classified as supported for their documented local behaviour: odd-coupon financial conventions, `VDB` and `AMORDEGRC` depreciation, ETS trend/seasonality handling, `GROUPBY`/`PIVOTBY` headers and totals, and the four-argument `LOGISTIC.DIST`/`LAPLACE.DIST`/`UNIFORM.DIST` extensions. Excel comparisons for these decisions remain open. See [local support]({repo}/blob/main/docs/functions/PARITY-NOTES.md#local-support).

# Checks

The repository gates that keep this bundle and its claims current:

```sh
cargo run --locked -p xtask -- functions check
cargo run --locked -p xtask -- functions okf --check
cargo run --locked -p xtask -- conformance check
cargo run --locked -p xtask -- ci
```

See the [bundle index](index.md), [usage guide](usage.md), and [gap register](gaps.md).
"#
    )
}

fn log_concept() -> String {
    r#"# Bundle update log

## 2026-12-20
* **Creation**: Generated the OKF v0.3 worksheet-function bundle from `docs/functions/inventory.json`.
* **Update**: Added per-function Microsoft documentation links and extension notes for the supplemental distributions.
"#
    .to_owned()
}

#[derive(Serialize)]
struct GeneratedFrom<'a> {
    inventory: &'static str,
    source_title: &'a str,
    source_url: &'a str,
    source_retrieved: &'a str,
    baseline: &'a str,
}

#[derive(Serialize)]
struct FunctionView<'a> {
    name: &'a str,
    family: &'a str,
    category: &'a str,
    description: &'a str,
    documentation_url: &'a str,
    documentation_note: Option<&'a str>,
    state: &'a str,
    min_args: Option<usize>,
    max_args: Option<usize>,
    prefix: Option<&'a str>,
    aliases: &'a [String],
    volatile: bool,
    capabilities: &'a [String],
    implementation: &'a str,
    module: Option<&'a str>,
    reason: Option<&'a str>,
    adr: Option<&'a str>,
    introduced: Option<&'a str>,
}

#[derive(Serialize)]
struct FamilyView {
    id: &'static str,
    title: &'static str,
    summary: &'static str,
    description: String,
    total: usize,
    counts: BTreeMap<String, usize>,
    concept: String,
}

#[derive(Serialize)]
struct FunctionIndex<'a> {
    schema: &'static str,
    okf_version: &'static str,
    generated_from: GeneratedFrom<'a>,
    counts: BTreeMap<String, usize>,
    families: Vec<FamilyView>,
    functions: Vec<FunctionView<'a>>,
}

fn functions_json(inventory: &Inventory) -> String {
    let mut functions: Vec<&InventoryFunction> = inventory.functions.iter().collect();
    functions.sort_by(|left, right| left.name.cmp(&right.name));
    let families: Vec<FamilyView> = FAMILIES
        .iter()
        .map(|spec| {
            let (total, counts, _) = family_counts(inventory, spec.id);
            FamilyView {
                id: spec.id,
                title: spec.title,
                summary: spec.description,
                description: family_description(inventory, spec),
                total,
                counts,
                concept: format!("families/{}.md", spec.id),
            }
        })
        .collect();
    let index = FunctionIndex {
        schema: "teburu.okf.functions.v1",
        okf_version: OKF_VERSION,
        generated_from: GeneratedFrom {
            inventory: "docs/functions/inventory.json",
            source_title: &inventory.source.title,
            source_url: &inventory.source.url,
            source_retrieved: &inventory.source.retrieved,
            baseline: &inventory.source.baseline,
        },
        counts: counts_by_state(inventory),
        families,
        functions: functions
            .iter()
            .map(|entry| FunctionView {
                name: &entry.name,
                family: &entry.family,
                category: &entry.category,
                description: &entry.description,
                documentation_url: &entry.documentation_url,
                documentation_note: entry.documentation_note.as_deref(),
                state: &entry.state,
                min_args: entry.min_args,
                max_args: entry.max_args,
                prefix: entry.prefix.as_deref(),
                aliases: &entry.aliases,
                volatile: entry.volatile,
                capabilities: &entry.capabilities,
                implementation: &entry.implementation,
                module: entry.module.as_deref(),
                reason: entry.reason.as_deref(),
                adr: entry.adr.as_deref(),
                introduced: entry.introduced.as_deref(),
            })
            .collect(),
    };
    serde_json::to_string_pretty(&index).expect("function index serializes") + "\n"
}

fn okf_files(inventory: &Inventory) -> Vec<(String, String)> {
    let mut files = vec![
        (format!("{OKF_ROOT}/index.md"), index_concept(inventory)),
        (format!("{OKF_ROOT}/usage.md"), usage_concept(inventory)),
        (format!("{OKF_ROOT}/gaps.md"), gaps_concept(inventory)),
        (
            format!("{OKF_ROOT}/verification.md"),
            verification_concept(inventory),
        ),
        (format!("{OKF_ROOT}/log.md"), log_concept()),
        (
            format!("{OKF_ROOT}/functions.json"),
            functions_json(inventory),
        ),
    ];
    for spec in FAMILIES {
        files.push((
            format!("{OKF_ROOT}/families/{}.md", spec.id),
            family_concept(inventory, spec),
        ));
    }
    files
}

fn collect_errors(root: &Path, inventory: &Inventory) -> Vec<String> {
    let mut errors = Vec::new();
    for (relative, expected) in okf_files(inventory) {
        match fs::read_to_string(root.join(&relative)) {
            Ok(actual) if actual == expected => {}
            Ok(_) => errors.push(format!(
                "{relative} is stale; run `cargo xtask functions okf`"
            )),
            Err(error) => errors.push(format!(
                "{relative} is missing or unreadable ({error}); run `cargo xtask functions okf`"
            )),
        }
    }
    errors
}

pub(super) fn check_errors(root: &Path, inventory: &Inventory) -> Vec<String> {
    collect_errors(root, inventory)
}

pub(super) fn run(root: &Path, check_only: bool) -> ExitCode {
    let inventory = match load_inventory(root) {
        Ok(inventory) => inventory,
        Err(errors) => {
            print_errors(&errors);
            return ExitCode::FAILURE;
        }
    };
    let errors = validate_inventory(&inventory);
    if !errors.is_empty() {
        print_errors(&errors);
        return ExitCode::FAILURE;
    }
    if check_only {
        let errors = collect_errors(root, &inventory);
        if errors.is_empty() {
            println!("function OKF bundle: up to date");
            ExitCode::SUCCESS
        } else {
            print_errors(&errors);
            ExitCode::FAILURE
        }
    } else {
        let files = okf_files(&inventory);
        for (relative, contents) in &files {
            if let Err(errors) = write_file(root, relative, contents) {
                print_errors(&errors);
                return ExitCode::FAILURE;
            }
        }
        println!("wrote {} OKF files under {OKF_ROOT}", files.len());
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace root")
    }

    #[test]
    fn okf_bundle_is_fresh_and_conformant() {
        let root = root();
        let inventory = load_inventory(root).expect("inventory loads");
        assert!(validate_inventory(&inventory).is_empty());
        assert!(collect_errors(root, &inventory).is_empty());
        let index = fs::read_to_string(root.join("docs/okf/index.md")).expect("index");
        assert!(index.starts_with("---\n"));
        assert!(index.contains("okf_version: \"0.3\""));
        for (relative, contents) in okf_files(&inventory) {
            if relative.ends_with(".md")
                && !relative.ends_with("/index.md")
                && !relative.ends_with("/log.md")
            {
                assert!(
                    contents.starts_with("---\ntype: "),
                    "{relative} has OKF type frontmatter"
                );
            }
        }
        let json = functions_json(&inventory);
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(value["okf_version"], "0.3");
        assert_eq!(
            value["functions"].as_array().map(Vec::len),
            Some(inventory.functions.len())
        );
        assert_eq!(
            value["families"].as_array().map(Vec::len),
            Some(FAMILIES.len())
        );
        assert!(value["functions"].as_array().is_some_and(|entries| {
            entries.iter().all(|entry| {
                entry["documentation_url"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("https://support.microsoft.com/"))
            })
        }));
    }
}
