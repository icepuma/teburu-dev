//! Static validation, lints, and post-calc error analysis tests.

mod common;

use common::{TestWorkbook, addr, runtime};
use teburu_core::diagnostic::Severity;
use teburu_core::value::ExcelError;
use teburu_core::workbook::CalcSettings;
use teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, ErrorKind, InputBinding, LintConfig, LintRule,
    MAX_EXPLAIN_DEPTH, MAX_EXPLAIN_ROOTS, OutputBinding, ValidationMode, ValidationOptions,
    ValidationPolicy, codes,
};

fn static_lints() -> ValidationOptions {
    ValidationOptions::static_only().with_lints(LintConfig::none())
}

#[test]
fn static_validation_reports_parse_and_opaque_formulas() {
    let doc = TestWorkbook::new("opaque")
        .formula("Sheet1", "A1", "=SUM(")
        .formula("Sheet1", "A2", "=1+")
        .build_document();
    let mut rt = runtime(doc, BindingManifest::new());
    let report = rt.validate_with(static_lints()).expect("static validation");
    assert_eq!(report.mode, ValidationMode::StaticOnly);
    assert!(!report.ok);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| { d.code.starts_with("TB-CALC-FORMULA") && d.severity == Severity::Error })
    );
    assert!(rt.is_dirty(), "static validation must not recalculate");
    assert!(report.error_analysis.is_none());
}

#[test]
fn static_validation_reports_unknown_name_and_function() {
    let doc = TestWorkbook::new("unknown")
        .formula("Sheet1", "A1", "=NoSuchName+1")
        .formula("Sheet1", "A2", "=NO_SUCH_FN(1)")
        .build_document();
    let mut rt = runtime(doc, BindingManifest::new());
    let report = rt.validate_with(static_lints()).expect("static");
    assert!(report.has_code("TB-CALC-NAME-UNKNOWN"));
    assert!(report.has_code("TB-CALC-FUNCTION-UNKNOWN"));
}

#[test]
fn static_validation_reports_missing_sheet_and_bad_structured_reference() {
    let doc = TestWorkbook::new("refs")
        .formula("Sheet1", "A1", "=Sheet9!A1")
        .formula("Sheet1", "A2", "=NoTable[Amount]")
        .build_document();
    let mut rt = runtime(doc, BindingManifest::new());
    let report = rt.validate_with(static_lints()).expect("static");
    assert!(report.has_code("TB-CALC-REF-UNRESOLVED"));
    assert!(report.has_code("TB-CALC-STRUCTURED-UNRESOLVED"));
}

#[test]
fn static_validation_reports_external_links_capability_volatile_and_huge_ranges() {
    let doc = TestWorkbook::new("warnings")
        .number("Sheet1", "A1", 1.0)
        .formula("Sheet1", "B1", "=TODAY()")
        .formula("Sheet1", "B2", "=INDIRECT(\"A1\")")
        .formula("Sheet1", "B3", "=WEBSERVICE(\"https://example.com\")")
        .formula("Sheet1", "B4", "=SUM(A:A)")
        .external_link("other.xlsx")
        .build_document();
    let mut rt = runtime(doc, BindingManifest::new());
    let report = rt.validate_with(static_lints()).expect("static");
    assert!(report.has_code(codes::VAL_VOLATILE_DYNAMIC));
    assert!(report.has_code(codes::VAL_CAPABILITY_FUNCTION));
    assert!(report.has_code(codes::VAL_HUGE_RANGE));
    assert!(report.has_code(codes::VAL_EXTERNAL_LINK));
}

#[test]
fn static_validation_detects_cycles_and_iterative_settings() {
    let doc = TestWorkbook::new("cycle")
        .formula("Sheet1", "A1", "=B1+1")
        .formula("Sheet1", "B1", "=A1+1")
        .build_document();
    let mut rt = runtime(doc, BindingManifest::new());
    let report = rt.validate_with(static_lints()).expect("static");
    let cycles: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == codes::VAL_CYCLE)
        .collect();
    assert_eq!(cycles.len(), 1);
    assert_eq!(cycles[0].severity, Severity::Error);

    let iterative_doc = TestWorkbook::new("cycle-iter")
        .calc_settings(CalcSettings::default().with_iterate(true))
        .formula("Sheet1", "A1", "=B1+1")
        .formula("Sheet1", "B1", "=A1+1")
        .build_document();
    let mut iterative_rt = runtime(iterative_doc, BindingManifest::new());
    let report = iterative_rt.validate_with(static_lints()).expect("static");
    let cycle = report
        .diagnostics
        .iter()
        .find(|d| d.code == codes::VAL_CYCLE)
        .expect("cycle warning");
    assert_eq!(cycle.severity, Severity::Warning);
}

#[test]
fn static_validation_warns_unused_input_and_blank_output() {
    let doc = TestWorkbook::new("unused")
        .number("Sheet1", "A1", 1.0)
        .build_document();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "unused",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "blank_out",
            BindingTarget::cell("Sheet1", "C5").expect("target"),
            BindingType::Number,
        ));
    let mut rt = runtime(doc, manifest);
    let report = rt.validate_with(static_lints()).expect("static");
    assert!(report.has_code(codes::BIND_UNUSED));
    assert!(report.has_code(codes::BIND_OUTPUT_SANITY));
}

#[test]
fn lint_empty_cell_reference_true_positive_and_input_suppression() {
    let doc = TestWorkbook::new("lint-empty")
        .formula("Sheet1", "A1", "=Z9+1")
        .build_document();
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "result",
        BindingTarget::cell("Sheet1", "A1").expect("target"),
        BindingType::Number,
    ));
    let config = LintConfig::none().with_rule(LintRule::EmptyCellReference);
    let mut rt = runtime(doc.clone(), manifest.clone());
    let report = rt
        .validate_with(ValidationOptions::static_only().with_lints(config.clone()))
        .expect("static");
    let lints: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == codes::LINT_EMPTY_CELL_REFERENCE)
        .collect();
    assert_eq!(lints.len(), 1);
    assert_eq!(lints[0].severity, Severity::Warning);
    assert!(
        lints[0]
            .notes
            .iter()
            .any(|note| note.contains("confidence: medium"))
    );

    // Z9 is an explicit input binding target: suppress the false positive.
    let manifest_with_input = manifest.with_input(InputBinding::new(
        "blank_input",
        BindingTarget::cell("Sheet1", "Z9").expect("target"),
        BindingType::Number,
    ));
    let mut rt2 = runtime(doc, manifest_with_input);
    let report2 = rt2
        .validate_with(ValidationOptions::static_only().with_lints(config))
        .expect("static");
    assert!(!report2.has_code(codes::LINT_EMPTY_CELL_REFERENCE));
}

#[test]
fn lint_outside_used_range_true_positive_and_whole_column_skipped() {
    let doc = TestWorkbook::new("lint-outside")
        .number("Sheet1", "A1", 1.0)
        .formula("Sheet1", "A2", "=Z99+1")
        .build_document();
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "result",
        BindingTarget::cell("Sheet1", "A2").expect("target"),
        BindingType::Number,
    ));
    let config = LintConfig::none().with_rule(LintRule::OutsideUsedRange);
    let mut rt = runtime(doc.clone(), manifest.clone());
    let report = rt
        .validate_with(ValidationOptions::static_only().with_lints(config.clone()))
        .expect("static");
    assert!(report.has_code(codes::LINT_OUTSIDE_USED_RANGE));

    let manifest_with_input = manifest.with_input(InputBinding::new(
        "far_input",
        BindingTarget::cell("Sheet1", "Z99").expect("target"),
        BindingType::Number,
    ));
    let mut rt2 = runtime(doc, manifest_with_input);
    let report2 = rt2
        .validate_with(ValidationOptions::static_only().with_lints(config.clone()))
        .expect("static");
    assert!(!report2.has_code(codes::LINT_OUTSIDE_USED_RANGE));

    let whole_col_doc = TestWorkbook::new("lint-outside-col")
        .number("Sheet1", "A1", 1.0)
        .formula("Sheet1", "B1", "=SUM(A:A)")
        .build_document();
    let mut rt3 = runtime(whole_col_doc, BindingManifest::new());
    let report3 = rt3
        .validate_with(ValidationOptions::static_only().with_lints(config))
        .expect("static");
    assert!(!report3.has_code(codes::LINT_OUTSIDE_USED_RANGE));

    // BOUNDS: inside used range no lint.
    let inside_doc = TestWorkbook::new("lint-inside")
        .number("Sheet1", "A1", 1.0)
        .formula("Sheet1", "A2", "=A1+1")
        .build_document();
    let mut rt4 = runtime(inside_doc, BindingManifest::new());
    let report4 = rt4
        .validate_with(ValidationOptions::static_only().with_lints(LintConfig::none()))
        .expect("static");
    assert!(!report4.has_code(codes::LINT_OUTSIDE_USED_RANGE));
}

#[test]
fn lint_inconsistent_formula_pattern_true_positive_and_false_positive_controls() {
    let doc = TestWorkbook::new("lint-pattern")
        .number("Sheet1", "A1", 1.0)
        .number("Sheet1", "B1", 2.0)
        .number("Sheet1", "C1", 3.0)
        .formula("Sheet1", "A2", "=A1*2")
        .formula("Sheet1", "B2", "=B1*2")
        .formula("Sheet1", "C2", "=C1+1")
        .build_document();
    let config = LintConfig::none().with_rule(LintRule::InconsistentFormulaPattern);
    let mut rt = runtime(doc, BindingManifest::new());
    let report = rt
        .validate_with(ValidationOptions::static_only().with_lints(config.clone()))
        .expect("static");
    let lints: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == codes::LINT_INCONSISTENT_PATTERN)
        .collect();
    assert_eq!(lints.len(), 1);
    assert_eq!(
        lints[0].primary,
        teburu_core::DiagnosticLocation::sheet_cell("Sheet1", addr("C2"))
    );

    // Two adjacent differing formulas are ambiguous, not a majority: no lint.
    let two_cell_doc = TestWorkbook::new("lint-pattern-two")
        .formula("Sheet1", "A1", "=C1*2")
        .formula("Sheet1", "B1", "=D1+1")
        .build_document();
    let mut rt2 = runtime(two_cell_doc, BindingManifest::new());
    let report2 = rt2
        .validate_with(ValidationOptions::static_only().with_lints(config.clone()))
        .expect("static");
    assert!(!report2.has_code(codes::LINT_INCONSISTENT_PATTERN));

    // Three consistent formulas: no lint.
    let consistent_doc = TestWorkbook::new("lint-pattern-consistent")
        .formula("Sheet1", "A1", "=C1*2")
        .formula("Sheet1", "B1", "=D1*2")
        .formula("Sheet1", "C1", "=E1*2")
        .build_document();
    let mut rt3 = runtime(consistent_doc, BindingManifest::new());
    let report3 = rt3
        .validate_with(ValidationOptions::static_only().with_lints(config))
        .expect("static");
    assert!(!report3.has_code(codes::LINT_INCONSISTENT_PATTERN));
}

#[test]
fn lint_fingerprints_long_operator_chains_on_a_small_stack() {
    let check = || {
        let sum = |last: &str| format!("={}+{last}", vec!["1"; 1_000].join("+"));
        let doc = TestWorkbook::new("lint-chain")
            .formula("Sheet1", "A2", &sum("1"))
            .formula("Sheet1", "B2", &sum("1"))
            .formula("Sheet1", "C2", &sum("2"))
            .formula("Sheet1", "A4", &format!("=1{}", "%".repeat(1_000)))
            // Copies of a formula take their references from the one above.
            .formula("Sheet1", "E1", &format!("={}", vec!["D1"; 1_000].join("+")))
            .formula("Sheet1", "E2", &format!("={}", vec!["D2"; 1_000].join("+")))
            .build_document();
        let config = LintConfig::none().with_rule(LintRule::InconsistentFormulaPattern);
        let report = runtime(doc, BindingManifest::new())
            .validate_with(ValidationOptions::static_only().with_lints(config))
            .expect("static");
        let lints: Vec<_> = report
            .diagnostics
            .iter()
            .filter(|d| d.code == codes::LINT_INCONSISTENT_PATTERN)
            .collect();
        assert_eq!(lints.len(), 1);
        assert_eq!(
            lints[0].primary,
            teburu_core::DiagnosticLocation::sheet_cell("Sheet1", addr("C2"))
        );
    };
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(check)
        .expect("thread")
        .join()
        .expect("no panic");
}

#[test]
fn fingerprint_text_nests_operators_from_the_left() {
    let workbook = TestWorkbook::new("lint-text");
    let sheet = workbook.sheet_id("Sheet1");
    let bound = teburu_calc::binder::bind_formula(
        &workbook.build_workbook(),
        &sheet,
        "=(TRUE+FALSE)%-TRUE*FALSE%&SUM(TRUE%)",
        &teburu_calc::binder::BindOptions::default(),
    )
    .bound
    .expect("bound");
    assert_eq!(
        teburu_runtime::formula_fingerprint(&bound),
        "bin(Concat,bin(Sub,pct(bin(Add,b(true),b(false))),bin(Mul,b(true),pct(b(false)))),\
         call(SUM,,pct(b(true))))"
    );
}

#[test]
fn lint_self_reference_true_positive_and_clean_false_positive() {
    let doc = TestWorkbook::new("lint-self")
        .formula("Sheet1", "A1", "=A1+1")
        .formula("Sheet1", "B1", "=1+2")
        .build_document();
    let config = LintConfig::none().with_rule(LintRule::SelfReference);
    let mut rt = runtime(doc, BindingManifest::new());
    let report = rt
        .validate_with(ValidationOptions::static_only().with_lints(config))
        .expect("static");
    let lints: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == codes::LINT_SELF_REFERENCE)
        .collect();
    assert_eq!(lints.len(), 1);
    assert_eq!(
        lints[0].primary,
        teburu_core::DiagnosticLocation::sheet_cell("Sheet1", addr("A1"))
    );
    // Static cycle validation is still the authoritative error.
    assert!(report.has_code(codes::VAL_CYCLE));
}

#[test]
fn lint_hard_coded_constant_true_positive_and_referenced_false_positive() {
    let suspicious = TestWorkbook::new("lint-constant")
        .formula("Sheet1", "A1", "=C1*2")
        .formula("Sheet1", "A2", "=C2*2")
        .number("Sheet1", "B1", 10.0)
        .number("Sheet1", "B2", 20.0)
        .number("Sheet1", "C1", 1.0)
        .number("Sheet1", "C2", 2.0)
        .build_document();
    let config = LintConfig::none().with_rule(LintRule::HardCodedConstant);
    let mut rt = runtime(suspicious, BindingManifest::new());
    let report = rt
        .validate_with(ValidationOptions::static_only().with_lints(config.clone()))
        .expect("static");
    assert!(report.has_code(codes::LINT_HARD_CODED_CONSTANT));

    let intentional = TestWorkbook::new("lint-constant-ok")
        .formula("Sheet1", "A1", "=B1*2")
        .formula("Sheet1", "A2", "=B2*2")
        .number("Sheet1", "B1", 10.0)
        .number("Sheet1", "B2", 20.0)
        .build_document();
    let mut rt2 = runtime(intentional, BindingManifest::new());
    let report2 = rt2
        .validate_with(ValidationOptions::static_only().with_lints(config))
        .expect("static");
    assert!(!report2.has_code(codes::LINT_HARD_CODED_CONSTANT));
}

#[test]
fn lint_config_enable_disable_and_severity() {
    let doc = TestWorkbook::new("lint-config")
        .formula("Sheet1", "A1", "=Z9+1")
        .build_document();
    let mut rt = runtime(doc, BindingManifest::new());
    let disabled = rt
        .validate_with(ValidationOptions::static_only().with_lints(LintConfig::none()))
        .expect("disabled");
    assert!(!disabled.has_code(codes::LINT_EMPTY_CELL_REFERENCE));

    let config = LintConfig::none()
        .with_rule(LintRule::EmptyCellReference)
        .with_severity(LintRule::EmptyCellReference, Severity::Error);
    let enabled = rt
        .validate_with(ValidationOptions::static_only().with_lints(config))
        .expect("enabled");
    let diagnostic = enabled
        .diagnostics
        .iter()
        .find(|d| d.code == codes::LINT_EMPTY_CELL_REFERENCE)
        .expect("lint");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(LintConfig::recommended().is_enabled(LintRule::HardCodedConstant));
}

#[test]
fn static_only_vs_full_validation_and_strict_lenient_policies() {
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "value",
        BindingTarget::cell("Sheet1", "A1").expect("target"),
        BindingType::Number,
    ));
    let doc = TestWorkbook::new("policy")
        .formula("Sheet1", "A1", "=1/0")
        .build_document();
    let mut rt = runtime(doc, manifest.clone());

    let static_report = rt
        .validate_with(ValidationOptions::static_only().with_lints(LintConfig::none()))
        .expect("static");
    assert!(static_report.ok);
    assert!(static_report.error_analysis.is_none());
    assert!(rt.is_dirty());
    assert!(!static_report.has_code(codes::ERR_ROOT_CAUSE));

    let strict = rt
        .validate_with(
            ValidationOptions::new()
                .with_mode(ValidationMode::Full)
                .with_policy(ValidationPolicy::Strict)
                .with_lints(LintConfig::none()),
        )
        .expect("full strict");
    assert!(!strict.ok);
    assert!(!strict.outputs_allowed);
    assert_eq!(strict.exit_code, 1);
    assert!(strict.has_code(codes::ERR_ROOT_CAUSE));
    assert!(strict.has_code(codes::ERR_OUTPUT));
    assert!(!rt.is_dirty());

    let lenient = rt
        .validate_with(
            ValidationOptions::new()
                .with_mode(ValidationMode::Full)
                .with_policy(ValidationPolicy::Lenient)
                .with_lints(LintConfig::none()),
        )
        .expect("full lenient");
    assert!(!lenient.ok);
    assert!(lenient.outputs_allowed);
    assert_eq!(lenient.exit_code, 1);

    let healthy_doc = TestWorkbook::new("healthy")
        .formula("Sheet1", "A1", "=1+1")
        .build_document();
    let mut healthy = runtime(healthy_doc, manifest);
    let report = healthy.validate().expect("healthy full");
    assert!(report.ok);
    assert!(report.outputs_allowed);
    assert_eq!(report.exit_code, 0);
    assert!(report.summary.error_cells == 0);
}

#[test]
fn post_calc_error_analysis_root_vs_propagated_and_explain() {
    let manifest = BindingManifest::new()
        .with_output(OutputBinding::new(
            "bad",
            BindingTarget::cell("Sheet1", "A3").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "root",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "safe",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        ));
    let doc = TestWorkbook::new("errors")
        .formula("Sheet1", "A1", "=1/0")
        .formula("Sheet1", "A2", "=A1+1")
        .formula("Sheet1", "A3", "=A2*2")
        .formula("Sheet1", "B1", "=IFERROR(A3,0)")
        .build_document();
    let mut rt = runtime(doc, manifest);
    rt.recalculate().expect("recalc");
    let analysis = rt.error_analysis().expect("analysis");
    assert_eq!(analysis.error_cells.len(), 3);
    let a1 = rt
        .error_analysis()
        .expect("a")
        .error_at("Sheet1", addr("A1"))
        .expect("A1");
    assert!(a1.is_root_cause);
    assert_eq!(a1.kind, ErrorKind::DivisionByZero);
    assert!(a1.propagated_from.is_none());
    assert!(a1.affected_outputs.contains(&"root".to_owned()));
    assert!(a1.affected_outputs.contains(&"bad".to_owned()));

    let a2 = analysis.error_at("Sheet1", addr("A2")).expect("A2");
    assert!(!a2.is_root_cause);
    assert_eq!(a2.propagated_from, Some(a1.location.clone()));
    assert_eq!(a2.root_causes, vec![a1.location.clone()]);

    let a3 = analysis.error_at("Sheet1", addr("A3")).expect("A3");
    assert!(!a3.is_root_cause);
    assert_eq!(a3.root_causes, vec![a1.location.clone()]);
    assert!(a3.affected_outputs.contains(&"bad".to_owned()));
    assert_eq!(analysis.root_causes().len(), 1);
    assert_eq!(analysis.cycle_cells.len(), 0);

    assert_eq!(analysis.output_errors.len(), 2);
    let bad_state = analysis.output_state("bad").expect("bad state");
    assert_eq!(bad_state.excel_error, Some(ExcelError::Div0));
    assert_eq!(bad_state.root_causes, vec![a1.location.clone()]);
    let safe_state = analysis.output_state("safe").expect("safe state");
    assert!(!safe_state.has_error());
    assert!(
        !rt.output_errors()
            .iter()
            .any(|state| state.output == "safe")
    );

    let cell_explanation = rt
        .explain_error("Sheet1", addr("A3"))
        .expect("explain cell");
    assert_eq!(cell_explanation.error, Some(ExcelError::Div0));
    assert_eq!(cell_explanation.kind, Some(ErrorKind::DivisionByZero));
    assert!(!cell_explanation.is_root_cause);
    assert_eq!(cell_explanation.root_causes.len(), 1);
    assert_eq!(cell_explanation.root_causes[0].location, a1.location);
    assert_eq!(
        cell_explanation.precedent_path,
        vec![
            a3.location.clone(),
            a2.location.clone(),
            a1.location.clone()
        ]
    );
    assert!(
        cell_explanation
            .affected_outputs
            .contains(&"bad".to_owned())
    );
    assert!(rt.explain_error("Sheet1", addr("B1")).is_none());

    let output_explanation = rt.explain_output("bad").expect("explain output");
    assert_eq!(output_explanation.error, Some(ExcelError::Div0));
    assert_eq!(output_explanation.root_causes[0].location, a1.location);
    assert!(!output_explanation.precedent_path.is_empty());
    assert!(rt.explain_output("missing").is_none());

    let affected = rt.error_to_affected_outputs();
    assert!(
        affected
            .get("Sheet1!A1")
            .is_some_and(|outputs| outputs.contains(&"bad".to_owned()))
    );
}

#[test]
fn post_calc_cycle_error_analysis_and_explain() {
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "cyc",
        BindingTarget::cell("Sheet1", "A1").expect("target"),
        BindingType::Number,
    ));
    let doc = TestWorkbook::new("cycle-errors")
        .formula("Sheet1", "A1", "=B1+1")
        .formula("Sheet1", "B1", "=A1+1")
        .build_document();
    let mut rt = runtime(doc, manifest);
    let report = rt.validate().expect("full validation");
    assert!(report.has_code(codes::VAL_CYCLE));
    let analysis = rt.error_analysis().expect("analysis");
    assert_eq!(analysis.cycle_cells.len(), 2);
    assert!(!analysis.error_cells.is_empty());
    for cell in &analysis.error_cells {
        assert!(cell.in_cycle);
        assert_eq!(cell.kind, ErrorKind::Cycle);
        assert!(cell.is_root_cause);
    }
    let a1 = analysis.error_at("Sheet1", addr("A1")).expect("A1 error");
    assert!(a1.affected_outputs.contains(&"cyc".to_owned()));
    let explanation = rt.explain_error("Sheet1", addr("A1")).expect("explain");
    assert!(explanation.in_cycle);
    assert_eq!(explanation.kind, Some(ErrorKind::Cycle));
    assert!(
        explanation
            .notes
            .iter()
            .any(|note| note.contains("circular"))
    );
    assert!(analysis.output_state("cyc").expect("state").has_error());
}

#[test]
fn post_calc_output_conversion_state_and_spill_obstruction() {
    let manifest = BindingManifest::new()
        .with_output(OutputBinding::new(
            "num",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "spill",
            BindingTarget::cell("Sheet1", "C1").expect("target"),
            BindingType::Any,
        ));
    let doc = TestWorkbook::new("conversion-spill")
        .text("Sheet1", "A1", "hello")
        .formula("Sheet1", "C1", "=SEQUENCE(2,2)")
        .number("Sheet1", "D2", 99.0)
        .build_document();
    let mut rt = runtime(doc, manifest);
    let report = rt.validate().expect("full validation");
    assert!(report.has_code(codes::ERR_OUTPUT_CONVERSION));
    let analysis = rt.error_analysis().expect("analysis");
    let num_state = analysis.output_state("num").expect("num state");
    assert!(num_state.conversion_error.is_some());
    assert_eq!(num_state.excel_error, None);
    let spill_error = analysis
        .error_at("Sheet1", addr("C1"))
        .expect("spill error cell");
    assert_eq!(spill_error.error, ExcelError::Spill);
    assert_eq!(spill_error.kind, ErrorKind::Spill);
    assert!(spill_error.is_root_cause);
    assert!(
        analysis
            .output_state("spill")
            .expect("spill state")
            .has_error()
    );
}

#[test]
fn error_diagnostics_codes_and_report_are_machine_readable() {
    let doc = TestWorkbook::new("machine-report")
        .formula("Sheet1", "A1", "=SUM(")
        .formula("Sheet1", "A2", "=Sheet9!A1")
        .number("Sheet1", "A3", 1.0)
        .formula("Sheet1", "A4", "=A3+1")
        .build_document();
    let mut rt = runtime(doc, BindingManifest::new());
    let report = rt.validate_with(static_lints()).expect("static");
    assert!(report.has_code("TB-CALC-FORMULA-PARSE"));
    assert!(report.has_code("TB-CALC-REF-UNRESOLVED"));
    let eq = |code: &str| report.diagnostics_with_code(code).len();
    assert!(eq("TB-CALC-FORMULA-PARSE") >= 1);
    let errors = report
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warnings = report
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();
    assert_eq!(report.summary.errors, errors);
    assert_eq!(report.summary.warnings, warnings);
    assert_eq!(report.exit_code, if report.ok { 0 } else { 1 });
    assert!(report.diagnostics.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[test]
fn long_chain_explanations_are_bounded() {
    let mut builder = TestWorkbook::new("long-chain").formula("Sheet1", "A1", "=1/0");
    for row in 2..=25 {
        builder = builder.formula("Sheet1", &format!("A{row}"), &format!("=A{}+1", row - 1));
    }
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "end",
        BindingTarget::cell("Sheet1", "A25").expect("target"),
        BindingType::Number,
    ));
    let mut rt = runtime(builder.build_document(), manifest);
    rt.recalculate().expect("recalc");
    let explanation = rt.explain_error("Sheet1", addr("A25")).expect("explain");
    assert!(explanation.precedent_path.len() <= MAX_EXPLAIN_DEPTH);
    assert!(explanation.root_causes.len() <= MAX_EXPLAIN_ROOTS);
    assert!(!explanation.affected_outputs.is_empty());
    let output_explanation = rt.explain_output("end").expect("explain output");
    assert!(output_explanation.precedent_path.len() <= MAX_EXPLAIN_DEPTH);
    assert!(output_explanation.root_causes.len() <= MAX_EXPLAIN_ROOTS);
}

#[test]
fn error_scan_applies_overlays_to_stored_and_missing_cells() {
    use teburu_runtime::InputValue;
    let doc = TestWorkbook::new("error-overlays")
        .set(
            "Sheet1",
            "A1",
            teburu_core::CellValue::Error(ExcelError::Div0),
        )
        .formula("Sheet1", "B1", "=A1+1")
        .build_document();
    let mut rt = runtime(doc, BindingManifest::new());
    rt.recalculate().expect("initial calculation");
    assert_eq!(rt.error_analysis().unwrap().error_cells.len(), 2);
    rt.set_cell_input("Sheet1", addr("A1"), InputValue::Integer(1))
        .expect("replace error");
    rt.set_cell_input("Sheet1", addr("C1"), InputValue::error(ExcelError::Value))
        .expect("new error");
    rt.recalculate().expect("overlay calculation");
    let analysis = rt.error_analysis().unwrap();
    assert_eq!(analysis.error_cells.len(), 1);
    assert_eq!(
        analysis.error_at("Sheet1", addr("C1")).unwrap().error,
        ExcelError::Value
    );
}

#[test]
fn plus_shaped_overlapping_ranges_do_not_warn_bind_unused() {
    let doc = TestWorkbook::new("plus-overlap")
        .number("Sheet1", "B1", 1.0)
        .number("Sheet1", "B2", 2.0)
        .number("Sheet1", "B3", 3.0)
        .formula("Sheet1", "D1", "=SUM(A2:C2)")
        .build_document();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "col_input",
            BindingTarget::range("Sheet1", "B1:B3").expect("range"),
            BindingType::matrix(BindingType::Number),
        ))
        .with_output(OutputBinding::new(
            "sum_out",
            BindingTarget::cell("Sheet1", "D1").expect("out"),
            BindingType::Number,
        ));
    let mut rt = runtime(doc, manifest);
    let report = rt.validate_with(static_lints()).expect("static");
    assert!(
        !report.has_code(codes::BIND_UNUSED),
        "plus-shaped overlap at B2 must mark col_input used: {:?}",
        report.diagnostics
    );
}

#[test]
fn error_analysis_attributes_dynamic_edge_propagation() {
    let doc = TestWorkbook::new("dynamic-err")
        .formula("Sheet1", "A1", "=1/0")
        .formula("Sheet1", "B1", r#"=INDIRECT("A1")"#)
        .build_document();
    let mut rt = runtime(doc, BindingManifest::new());
    rt.recalculate().expect("recalc");
    let analysis = rt.error_analysis().expect("analysis");
    let root = analysis.error_at("Sheet1", addr("A1")).expect("A1 error");
    assert!(root.is_root_cause);
    let propagated = analysis.error_at("Sheet1", addr("B1")).expect("B1 error");
    assert!(!propagated.is_root_cause);
    assert_eq!(
        propagated.propagated_from.as_ref().map(|loc| loc.cell),
        Some(addr("A1"))
    );
    assert!(
        analysis
            .diagnostics
            .iter()
            .any(|diag| diag.code == codes::ERR_PROPAGATED)
    );
}
