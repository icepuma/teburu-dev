//! Worksheet-function inventory, dashboard, scaffold, and CI consistency checks.
//!
//! The inventory is the checked-in M6 baseline snapshot
//! (`docs/functions/inventory.json`). The registry built by `teburu-functions` is the
//! implementation authority: every registered built-in must appear in the
//! inventory with compatible metadata, and every inventory entry that claims a
//! registry implementation must still be registered.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use serde::{Deserialize, Serialize};

mod okf;

const INVENTORY_PATH: &str = "docs/functions/inventory.json";
const DASHBOARD_JSON_PATH: &str = "docs/functions/dashboard.json";
const DASHBOARD_MD_PATH: &str = "docs/functions/dashboard.md";

const VALID_STATES: &[&str] = &[
    "not_started",
    "pilot",
    "implemented",
    "conformance_pending",
    "supported",
    "capability_gated",
    "excluded_by_adr",
];

const IMPLEMENTED_STATES: &[&str] = &["pilot", "implemented", "conformance_pending", "supported"];

#[derive(Debug, Clone, Deserialize, Serialize)]
struct Inventory {
    schema_version: u32,
    source: Source,
    state_values: Vec<String>,
    review_log: Vec<ReviewEntry>,
    functions: Vec<InventoryFunction>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct Source {
    title: String,
    publisher: String,
    url: String,
    retrieved: String,
    retrieval_method: String,
    baseline: String,
    raw_page_sha256: String,
    catalog_functions: usize,
    limitations: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct ReviewEntry {
    date: String,
    reviewer: String,
    note: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct InventoryFunction {
    name: String,
    category: String,
    family: String,
    description: String,
    documentation_url: String,
    documentation_note: Option<String>,
    introduced: Option<String>,
    min_args: Option<usize>,
    max_args: Option<usize>,
    prefix: Option<String>,
    aliases: Vec<String>,
    volatile: bool,
    capabilities: Vec<String>,
    state: String,
    implementation: String,
    module: Option<String>,
    reason: Option<String>,
    adr: Option<String>,
}

fn load_inventory(root: &Path) -> Result<Inventory, Vec<String>> {
    let path = root.join(INVENTORY_PATH);
    let text = fs::read_to_string(&path).map_err(|error| {
        vec![format!(
            "{}: cannot read inventory: {error}",
            path.display()
        )]
    })?;
    serde_json::from_str(&text).map_err(|error| {
        vec![format!(
            "{}: invalid inventory JSON/schema: {error}",
            path.display()
        )]
    })
}

fn valid_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '.' || ch == '_')
}

fn validate_inventory(inventory: &Inventory) -> Vec<String> {
    let mut errors = Vec::new();
    if inventory.schema_version != 1 {
        errors.push(format!(
            "inventory schema_version must be 1, found {}",
            inventory.schema_version
        ));
    }
    if inventory.source.title.trim().is_empty() {
        errors.push("source.title must not be empty".to_owned());
    }
    if inventory.source.publisher.trim().is_empty() {
        errors.push("source.publisher must not be empty".to_owned());
    }
    if !inventory.source.url.starts_with("https://") {
        errors.push("source.url must be an https URL".to_owned());
    }
    if !valid_date(&inventory.source.retrieved) {
        errors.push("source.retrieved must be YYYY-MM-DD".to_owned());
    }
    if inventory.source.retrieval_method.trim().is_empty() {
        errors.push("source.retrieval_method must not be empty".to_owned());
    }
    if inventory.source.baseline.trim().is_empty() {
        errors.push("source.baseline must not be empty".to_owned());
    }
    if inventory.source.raw_page_sha256.len() != 64
        || !inventory
            .source
            .raw_page_sha256
            .chars()
            .all(|ch| ch.is_ascii_hexdigit())
    {
        errors.push("source.raw_page_sha256 must be a 64-character hex digest".to_owned());
    }
    if inventory.review_log.is_empty() {
        errors.push("review_log must contain at least one review entry".to_owned());
    }
    if inventory.state_values != VALID_STATES {
        errors.push(format!(
            "state_values must be exactly {VALID_STATES:?} in order"
        ));
    }
    if inventory.source.catalog_functions != inventory.functions.len() {
        errors.push(format!(
            "source.catalog_functions ({}) does not match inventory functions ({})",
            inventory.source.catalog_functions,
            inventory.functions.len()
        ));
    }
    if inventory.functions.is_empty() {
        errors.push("inventory must contain functions".to_owned());
    }
    let mut names = BTreeSet::new();
    let mut aliases = BTreeMap::new();
    for entry in &inventory.functions {
        if !valid_name(&entry.name) {
            errors.push(format!(
                "{}: name must be uppercase A-Z/0-9/./_",
                entry.name
            ));
        }
        if entry.name.contains("_xlfn") || entry.name.contains("_xlws") {
            errors.push(format!(
                "{}: prefix must be recorded in the prefix field, not the name",
                entry.name
            ));
        }
        if !names.insert(entry.name.clone()) {
            errors.push(format!("{}: duplicate inventory entry", entry.name));
        }
        if !VALID_STATES.contains(&entry.state.as_str()) {
            errors.push(format!("{}: invalid state {:?}", entry.name, entry.state));
        }
        if entry.category.trim().is_empty() || entry.family.trim().is_empty() {
            errors.push(format!("{}: category/family must not be empty", entry.name));
        }
        if !entry
            .documentation_url
            .starts_with("https://support.microsoft.com/")
        {
            errors.push(format!(
                "{}: documentation_url must be an https://support.microsoft.com/ link",
                entry.name
            ));
        }
        if entry
            .documentation_note
            .as_deref()
            .is_some_and(|note| note.trim().is_empty())
        {
            errors.push(format!(
                "{}: documentation_note must not be empty when present",
                entry.name
            ));
        }
        if let Some(prefix) = &entry.prefix
            && prefix != "_xlfn."
            && prefix != "_xlfn._xlws."
        {
            errors.push(format!(
                "{}: unsupported prefix {:?} (expected _xlfn. or _xlfn._xlws.)",
                entry.name, prefix
            ));
        }
        if let (Some(min), Some(max)) = (entry.min_args, entry.max_args)
            && min > max
        {
            errors.push(format!(
                "{}: min_args ({min}) exceeds max_args ({max})",
                entry.name
            ));
        }
        if entry.implementation != "registry"
            && entry.implementation != "evaluator"
            && entry.implementation != "none"
        {
            errors.push(format!(
                "{}: implementation must be registry/evaluator/none, found {:?}",
                entry.name, entry.implementation
            ));
        }
        if IMPLEMENTED_STATES.contains(&entry.state.as_str()) && entry.implementation == "none" {
            errors.push(format!(
                "{}: state {:?} requires implementation registry/evaluator",
                entry.name, entry.state
            ));
        }
        if entry.state == "not_started" && entry.implementation != "none" {
            errors.push(format!(
                "{}: not_started entry must not claim an implementation",
                entry.name
            ));
        }
        if entry.state == "conformance_pending" && entry.reason.is_none() {
            errors.push(format!(
                "{}: conformance_pending requires a documented reason",
                entry.name
            ));
        }
        if entry.state == "capability_gated" {
            if entry.capabilities.is_empty() {
                errors.push(format!(
                    "{}: capability_gated requires capabilities",
                    entry.name
                ));
            }
            if entry.reason.is_none() {
                errors.push(format!(
                    "{}: capability_gated requires a documented reason",
                    entry.name
                ));
            }
        }
        if entry.state == "excluded_by_adr" {
            if entry.adr.as_deref().is_none_or(str::is_empty) {
                errors.push(format!(
                    "{}: excluded_by_adr requires an ADR reference",
                    entry.name
                ));
            }
            if entry.reason.is_none() {
                errors.push(format!(
                    "{}: excluded_by_adr requires a documented reason",
                    entry.name
                ));
            }
        }
        if entry.state != "excluded_by_adr" && entry.adr.is_some() {
            errors.push(format!(
                "{}: adr reference is only valid for excluded_by_adr",
                entry.name
            ));
        }
        for alias in &entry.aliases {
            if !valid_name(alias) {
                errors.push(format!("{}: invalid alias {alias:?}", entry.name));
            }
            if alias == &entry.name {
                errors.push(format!("{}: alias duplicates canonical name", entry.name));
            }
            if let Some(existing) = aliases.insert(alias.clone(), entry.name.clone()) {
                errors.push(format!(
                    "{}: alias {alias:?} already owned by {existing}",
                    entry.name
                ));
            }
        }
    }
    for (alias, owner) in &aliases {
        if names.contains(alias) {
            errors.push(format!(
                "alias {alias:?} (owned by {owner}) collides with a canonical inventory entry"
            ));
        }
    }
    errors
}

fn validate_registry(inventory: &Inventory) -> Vec<String> {
    let mut errors = Vec::new();
    let registry = teburu::teburu_functions::builtin_registry();
    let mut registered = BTreeSet::new();
    for function in registry.functions() {
        let metadata = function.metadata();
        let name = metadata.canonical_name.clone();
        registered.insert(name.clone());
        let Some(entry) = inventory.functions.iter().find(|entry| entry.name == name) else {
            errors.push(format!(
                "registry function {name} is missing from the inventory"
            ));
            continue;
        };
        let capability_entry =
            entry.state == "capability_gated" && !metadata.capabilities.is_empty();
        if !IMPLEMENTED_STATES.contains(&entry.state.as_str()) && !capability_entry {
            errors.push(format!(
                "registry function {name} has inventory state {:?}; expected an implemented or capability_gated state with capabilities",
                entry.state
            ));
        }
        if entry.implementation != "registry" {
            errors.push(format!(
                "registry function {name} must use implementation=registry"
            ));
        }
        if entry.min_args != Some(metadata.min_args) {
            errors.push(format!(
                "registry function {name}: inventory min_args {:?} != metadata {}",
                entry.min_args, metadata.min_args
            ));
        }
        if entry.max_args != metadata.max_args {
            errors.push(format!(
                "registry function {name}: inventory max_args {:?} != metadata {:?}",
                entry.max_args, metadata.max_args
            ));
        }
        let mut expected_aliases = metadata.aliases.clone();
        expected_aliases.sort();
        let mut actual_aliases = entry.aliases.clone();
        actual_aliases.sort();
        if actual_aliases != expected_aliases {
            errors.push(format!(
                "registry function {name}: inventory aliases {:?} != metadata {:?}",
                entry.aliases, metadata.aliases
            ));
        }
        if entry.prefix != metadata.prefix {
            errors.push(format!(
                "registry function {name}: inventory prefix {:?} != metadata {:?}",
                entry.prefix, metadata.prefix
            ));
        }
        if metadata.volatility == teburu_calc::Volatility::Volatile && !entry.volatile {
            errors.push(format!(
                "registry function {name}: metadata is volatile but inventory is not"
            ));
        }
        if !metadata.capabilities.is_empty() {
            let mut expected = metadata.capabilities.clone();
            expected.sort();
            let mut actual = entry.capabilities.clone();
            actual.sort();
            if actual != expected {
                errors.push(format!(
                    "registry function {name}: inventory capabilities {:?} != metadata {:?}",
                    entry.capabilities, metadata.capabilities
                ));
            }
        }
    }
    for entry in &inventory.functions {
        if entry.implementation == "registry" && !registered.contains(&entry.name) {
            errors.push(format!(
                "inventory function {} claims implementation=registry but is not registered",
                entry.name
            ));
        }
        if entry.implementation == "evaluator" && !matches!(entry.name.as_str(), "LET" | "LAMBDA") {
            errors.push(format!(
                "inventory function {} uses implementation=evaluator but is not a documented special form",
                entry.name
            ));
        }
    }
    errors
}

fn counts_by_state(inventory: &Inventory) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for state in VALID_STATES {
        counts.insert((*state).to_owned(), 0);
    }
    for entry in &inventory.functions {
        *counts.entry(entry.state.clone()).or_insert(0) += 1;
    }
    counts
}

fn counts_by_family(inventory: &Inventory) -> BTreeMap<String, BTreeMap<String, usize>> {
    let mut families: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for entry in &inventory.functions {
        let family = families.entry(entry.family.clone()).or_default();
        for state in VALID_STATES {
            family.entry((*state).to_owned()).or_insert(0);
        }
        *family.entry(entry.state.clone()).or_insert(0) += 1;
    }
    families
}

fn render_dashboard_json(inventory: &Inventory) -> String {
    #[derive(Serialize)]
    struct Dashboard<'a> {
        schema_version: u32,
        generated_from: GeneratedFrom<'a>,
        state_values: &'a [String],
        state_model: StateModel,
        counts: BTreeMap<String, usize>,
        families: BTreeMap<String, FamilyView<'a>>,
        functions: Vec<FunctionView<'a>>,
    }
    #[derive(Serialize)]
    struct GeneratedFrom<'a> {
        source_title: &'a str,
        source_url: &'a str,
        source_retrieved: &'a str,
        baseline: &'a str,
        inventory: &'static str,
    }
    #[derive(Serialize)]
    struct StateModel {
        promotion_order: &'static [&'static str],
        terminal_states: &'static [&'static str],
    }
    #[derive(Serialize)]
    struct FamilyView<'a> {
        counts: &'a BTreeMap<String, usize>,
        functions: Vec<FunctionView<'a>>,
    }
    #[derive(Serialize)]
    struct FunctionView<'a> {
        name: &'a str,
        state: &'a str,
        module: Option<&'a str>,
        reason: Option<&'a str>,
    }
    let family_counts = counts_by_family(inventory);
    let mut families: BTreeMap<String, FamilyView<'_>> = BTreeMap::new();
    for entry in &inventory.functions {
        let family = families
            .entry(entry.family.clone())
            .or_insert_with(|| FamilyView {
                counts: family_counts
                    .get(&entry.family)
                    .expect("family counts were collected"),
                functions: Vec::new(),
            });
        family.functions.push(FunctionView {
            name: &entry.name,
            state: &entry.state,
            module: entry.module.as_deref(),
            reason: entry.reason.as_deref(),
        });
    }
    let dashboard = Dashboard {
        schema_version: 1,
        generated_from: GeneratedFrom {
            source_title: &inventory.source.title,
            source_url: &inventory.source.url,
            source_retrieved: &inventory.source.retrieved,
            baseline: &inventory.source.baseline,
            inventory: INVENTORY_PATH,
        },
        state_values: &inventory.state_values,
        state_model: StateModel {
            promotion_order: &[
                "not_started",
                "pilot",
                "implemented",
                "conformance_pending",
                "supported",
            ],
            terminal_states: &["capability_gated", "excluded_by_adr"],
        },
        counts: counts_by_state(inventory),
        families,
        functions: inventory
            .functions
            .iter()
            .map(|entry| FunctionView {
                name: &entry.name,
                state: &entry.state,
                module: entry.module.as_deref(),
                reason: entry.reason.as_deref(),
            })
            .collect(),
    };
    serde_json::to_string_pretty(&dashboard).expect("dashboard serializes") + "\n"
}

fn render_dashboard_markdown(inventory: &Inventory) -> String {
    let counts = counts_by_state(inventory);
    let families = counts_by_family(inventory);
    let mut output = String::new();
    output.push_str("# Teburu worksheet-function coverage dashboard\n\n");
    output.push_str(
        "Generated from [`inventory.json`](inventory.json) by `cargo xtask functions dashboard`.\n",
    );
    output.push_str("Do not edit this file by hand; run the generator and commit both files.\n\n");
    output.push_str(&format!(
        "- **Source:** [{}]({}) ({})\n- **Retrieved:** {}\n- **Baseline:** {}\n- **Functions:** {}\n\n",
        inventory.source.title,
        inventory.source.url,
        inventory.source.publisher,
        inventory.source.retrieved,
        inventory.source.baseline,
        inventory.functions.len()
    ));
    output.push_str("## State totals\n\n| State | Count |\n|---|---:|\n");
    for (state, count) in &counts {
        output.push_str(&format!("| `{state}` | {count} |\n"));
    }
    output.push_str("\n## By family\n\n| Family | Functions |");
    for state in VALID_STATES {
        output.push_str(&format!(" `{state}` |"));
    }
    output.push('\n');
    output.push_str("|---|---:|");
    for _ in VALID_STATES {
        output.push_str("---:|");
    }
    output.push('\n');
    for (family, family_counts) in &families {
        let total: usize = family_counts.values().sum();
        output.push_str(&format!("| `{family}` | {total} |"));
        for state in VALID_STATES {
            output.push_str(&format!(
                " {} |",
                family_counts.get(*state).copied().unwrap_or(0)
            ));
        }
        output.push('\n');
    }
    output.push_str("\n## Functions\n\n");
    output.push_str(
        "Implemented entries link to their source module. Entries without a module are\n",
    );
    output.push_str("`not_started`, `capability_gated`, or `excluded_by_adr`; see the inventory\n");
    output.push_str("reason/ADR fields.\n\n");
    for family in families.keys() {
        output.push_str(&format!("### {family}\n\n"));
        for entry in inventory
            .functions
            .iter()
            .filter(|entry| &entry.family == family)
        {
            output.push_str("- **");
            if let Some(module) = &entry.module {
                output.push_str(&format!("[{}](../../{})", entry.name, module));
            } else {
                output.push_str(&format!("[{}](inventory.json)", entry.name));
            }
            output.push_str("** — `");
            output.push_str(&entry.state);
            output.push('`');
            if let Some(reason) = &entry.reason {
                output.push_str(" — ");
                output.push_str(reason);
            }
            if let Some(adr) = &entry.adr {
                output.push_str(&format!(" ({adr})"));
            }
            output.push('\n');
        }
        output.push('\n');
    }
    output.push_str("## Review log\n\n");
    for review in &inventory.review_log {
        output.push_str(&format!(
            "- **{}** ({}) — {}\n",
            review.date, review.reviewer, review.note
        ));
    }
    output.push('\n');
    output.push_str("## State model\n\n");
    output.push_str(
        "`not_started` → `pilot` → `implemented` → `conformance_pending` → `supported`; \
         `capability_gated` and `excluded_by_adr` are terminal dispositions that require a \
         capability list or ADR reference. See `AUTHORING.md` and `DEFINITION-OF-DONE.md`.\n",
    );
    output
}

fn dashboard_files(inventory: &Inventory) -> (String, String) {
    (
        render_dashboard_json(inventory),
        render_dashboard_markdown(inventory),
    )
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), Vec<String>> {
    let path = root.join(relative);
    if let Some(parent) = path.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return Err(vec![format!(
            "{}: cannot create directory: {error}",
            parent.display()
        )]);
    }
    fs::write(&path, contents)
        .map_err(|error| vec![format!("{}: cannot write: {error}", path.display())])
}

fn print_errors(errors: &[String]) {
    for error in errors {
        eprintln!("error: {error}");
    }
}

pub(crate) fn check(root: &Path) -> ExitCode {
    let inventory = match load_inventory(root) {
        Ok(inventory) => inventory,
        Err(errors) => {
            print_errors(&errors);
            return ExitCode::FAILURE;
        }
    };
    let mut errors = validate_inventory(&inventory);
    errors.extend(validate_registry(&inventory));
    let (json, markdown) = dashboard_files(&inventory);
    for (relative, expected) in [(DASHBOARD_JSON_PATH, json), (DASHBOARD_MD_PATH, markdown)] {
        match fs::read_to_string(root.join(relative)) {
            Ok(actual) if actual == expected => {}
            Ok(_) => errors.push(format!(
                "{relative} is stale; run `cargo xtask functions dashboard`"
            )),
            Err(error) => errors.push(format!(
                "{relative} is missing or unreadable ({error}); run `cargo xtask functions dashboard`"
            )),
        }
    }
    errors.extend(okf::check_errors(root, &inventory));
    if errors.is_empty() {
        let registered = teburu::teburu_functions::builtin_registry().len();
        let counts = counts_by_state(&inventory);
        println!(
            "function inventory: OK ({} entries; {} registered; supported={}, conformance_pending={}, capability_gated={}, excluded_by_adr={}, not_started={})",
            inventory.functions.len(),
            registered,
            counts.get("supported").copied().unwrap_or(0),
            counts.get("conformance_pending").copied().unwrap_or(0),
            counts.get("capability_gated").copied().unwrap_or(0),
            counts.get("excluded_by_adr").copied().unwrap_or(0),
            counts.get("not_started").copied().unwrap_or(0),
        );
        ExitCode::SUCCESS
    } else {
        print_errors(&errors);
        ExitCode::FAILURE
    }
}

pub(crate) fn dashboard(root: &Path, check_only: bool) -> ExitCode {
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
    let (json, markdown) = dashboard_files(&inventory);
    if check_only {
        let mut errors = Vec::new();
        for (relative, expected) in [(DASHBOARD_JSON_PATH, json), (DASHBOARD_MD_PATH, markdown)] {
            match fs::read_to_string(root.join(relative)) {
                Ok(actual) if actual == expected => {}
                Ok(_) => errors.push(format!(
                    "{relative} is stale; run `cargo xtask functions dashboard`"
                )),
                Err(error) => errors.push(format!(
                    "{relative} is missing or unreadable ({error}); run `cargo xtask functions dashboard`"
                )),
            }
        }
        if errors.is_empty() {
            println!("function dashboard: up to date");
            ExitCode::SUCCESS
        } else {
            print_errors(&errors);
            ExitCode::FAILURE
        }
    } else {
        match write_file(root, DASHBOARD_JSON_PATH, &json)
            .and_then(|()| write_file(root, DASHBOARD_MD_PATH, &markdown))
        {
            Ok(()) => {
                println!("wrote {DASHBOARD_JSON_PATH} and {DASHBOARD_MD_PATH}");
                ExitCode::SUCCESS
            }
            Err(errors) => {
                print_errors(&errors);
                ExitCode::FAILURE
            }
        }
    }
}

pub(crate) fn okf_bundle(root: &Path, check_only: bool) -> ExitCode {
    okf::run(root, check_only)
}

pub(crate) fn list(root: &Path) -> ExitCode {
    let inventory = match load_inventory(root) {
        Ok(inventory) => inventory,
        Err(errors) => {
            print_errors(&errors);
            return ExitCode::FAILURE;
        }
    };
    let counts = counts_by_state(&inventory);
    for (state, count) in counts {
        println!("{state}: {count}");
    }
    ExitCode::SUCCESS
}

fn valid_family(family: &str) -> bool {
    matches!(
        family,
        "logical"
            | "information"
            | "math"
            | "text"
            | "date"
            | "lookup"
            | "array"
            | "statistical"
            | "financial"
            | "engineering"
            | "database"
            | "compatibility"
            | "cube"
            | "web"
    )
}

pub(crate) fn scaffold(root: &Path, family: &str, name: &str, force: bool) -> ExitCode {
    if !valid_family(family) {
        eprintln!("error: unknown function family {family:?}");
        return ExitCode::FAILURE;
    }
    let name = name.to_ascii_uppercase();
    if !valid_name(&name) {
        eprintln!("error: function name must be uppercase A-Z/0-9/./_");
        return ExitCode::FAILURE;
    }
    let relative = format!("docs/functions/scaffolds/{family}/{name}.md");
    let path = root.join(&relative);
    if path.exists() && !force {
        eprintln!(
            "error: {} already exists (pass --force to overwrite)",
            path.display()
        );
        return ExitCode::FAILURE;
    }
    let template = format!(
        "# {name} ({family}) implementation scaffold\n\n\
         Use this checklist with `docs/functions/AUTHORING.md` and\n\
         `docs/functions/DEFINITION-OF-DONE.md`. Do not mark the inventory\n\
         `supported` until every item below is complete.\n\n\
         ## Inventory\n\n\
         - [ ] Inventory entry `{name}` exists with category/family, documented arity,\n\
           prefix/alias metadata, volatility, and capability needs.\n\
         - [ ] State is `pilot` while the implementation lands; promote deliberately.\n\n\
         ## Implementation\n\n\
         ```rust\n\
         // crates/teburu-functions/src/builtins/{family}.rs\n\
         // register_native(\n\
         //     registry,\n\
         //     meta(\"{name}\", MIN_ARGS, Some(MAX_ARGS), FunctionCategory::...,)\n\
         //         .with_array_behavior(ArrayBehavior::...),\n\
         //     \"{name}\",\n\
         //     fn_{lower},\n\
         // )?;\n\
         ```\n\n\
         - [ ] Implementation returns Excel error values, never panics on bad input.\n\
         - [ ] Omitted arguments, errors, arrays, references, and coercion handled.\n\
         - [ ] Locale/date-system behavior is injected, not read from the host.\n\
         - [ ] Deterministic and wasm32-compatible (no ambient I/O).\n\n\
         ## Tests and docs\n\n\
         - [ ] Happy-path, edge, error, coercion, array, omitted-argument, and locale tests.\n\
         - [ ] Values derived from Microsoft documentation or independent references.\n\
         - [ ] Rustdoc and the inventory reason/limitations updated.\n\
         - [ ] Numeric tolerance (if applicable) and unverified-parity notes recorded.\n\
         - [ ] Hot-path performance sanity check (if applicable).\n\
         - [ ] `cargo xtask functions dashboard` regenerated; `functions check` passes.\n",
        lower = name.to_ascii_lowercase()
    );
    match write_file(root, &relative, &template) {
        Ok(()) => {
            println!("wrote {relative}");
            ExitCode::SUCCESS
        }
        Err(errors) => {
            print_errors(&errors);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_and_name_validation() {
        assert!(valid_date("2026-12-15"));
        assert!(!valid_date("2026-2-15"));
        assert!(!valid_date("2026/12/15"));
        assert!(valid_name("TEXTSPLIT"));
        assert!(valid_name("ISO.CEILING"));
        assert!(!valid_name("text"));
        assert!(!valid_name("A B"));
        assert!(!valid_name("_xlfn.XLOOKUP"));
    }

    #[test]
    fn family_validation() {
        assert!(valid_family("math"));
        assert!(valid_family("text"));
        assert!(!valid_family("unknown"));
    }

    #[test]
    fn checked_in_inventory_is_consistent() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace root");
        let inventory = load_inventory(root).expect("inventory loads");
        assert!(validate_inventory(&inventory).is_empty());
        assert!(validate_registry(&inventory).is_empty());
    }

    #[test]
    fn dashboard_is_fresh() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace root");
        let inventory = load_inventory(root).expect("inventory loads");
        let (json, markdown) = dashboard_files(&inventory);
        assert_eq!(
            fs::read_to_string(root.join(DASHBOARD_JSON_PATH)).expect("dashboard json"),
            json
        );
        assert_eq!(
            fs::read_to_string(root.join(DASHBOARD_MD_PATH)).expect("dashboard md"),
            markdown
        );
    }

    #[test]
    fn duplicate_and_missing_metadata_are_rejected() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace root");
        let mut inventory = load_inventory(root).expect("inventory loads");
        inventory.functions.push(inventory.functions[0].clone());
        assert!(
            validate_inventory(&inventory)
                .iter()
                .any(|error| error.contains("duplicate inventory entry"))
        );
        let mut inventory = load_inventory(root).expect("inventory loads");
        inventory.source.url = "http://example.com".to_owned();
        assert!(
            validate_inventory(&inventory)
                .iter()
                .any(|error| error.contains("https"))
        );
        let mut inventory = load_inventory(root).expect("inventory loads");
        inventory.functions[0].documentation_url = "https://example.com/abs".to_owned();
        assert!(
            validate_inventory(&inventory)
                .iter()
                .any(|error| error.contains("documentation_url"))
        );
    }
}
