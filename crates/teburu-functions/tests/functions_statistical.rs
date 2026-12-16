#![cfg(feature = "family-all")]

//! M6-10 statistical aggregate, conditional, ranking, and descriptive tests.
//!
//! Expected values are derived from Microsoft documentation, standard
//! statistical definitions, and independent arithmetic; tolerances are
//! explicit (`1e-9` relative for floating-point aggregates unless noted).

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_core::value::ExcelError;

fn array_parts(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn average_ignores_text_and_logicals_in_references() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 2.0);
    fixture.set_text("Sheet1", "A2", "10");
    fixture.set_bool("Sheet1", "A3", true);
    fixture.set_number("Sheet1", "A4", 4.0);
    assert_close(fixture.eval_number("Sheet1", "=AVERAGE(A1:A4)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=AVERAGE(2,4)"), 3.0);
}

#[test]
fn average_coerces_direct_text_and_logicals() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=AVERAGE(1,\"2\",TRUE)"),
        4.0 / 3.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AVERAGE(\"not a number\")"),
        ExcelError::Value
    );
}

#[test]
fn average_empty_and_error_cases() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=AVERAGE(1/0)"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AVERAGE(\"x\")"),
        ExcelError::Value
    );
    let mut empty = Fixture::new(&["Sheet1"]);
    empty.set_text("Sheet1", "A1", "text");
    assert_eq!(empty.eval_error("Sheet1", "=AVERAGE(A1)"), ExcelError::Div0);
}

#[test]
fn averagea_counts_text_as_zero_and_logicals_as_bits() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=AVERAGEA({1,\"text\",TRUE,FALSE})"),
        0.5,
    );
    assert_close(fixture.eval_number("Sheet1", "=AVERAGEA(1,TRUE)"), 1.0);
}

#[test]
fn count_counta_and_countblank_semantics() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_text("Sheet1", "A2", "2");
    fixture.set_bool("Sheet1", "A3", true);
    fixture.set_number("Sheet1", "A4", 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNT(A1:A4)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNT(1,\"2\",TRUE)"), 3.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNT(\"x\",1/0)"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTA(A1:A4)"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTA(\"\",1,NA())"), 3.0);
    // A5 and A6 are blank; A7 holds empty text and counts as blank for COUNTBLANK.
    fixture.set_text("Sheet1", "A7", "");
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTBLANK(A1:A7)"), 3.0);
}

#[test]
fn countblank_counts_sparse_blank_cells_without_materializing() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A4", 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTBLANK(A1:A4)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTBLANK({1,2})"), 0.0);
}

#[test]
fn countif_operators_wildcards_and_blanks() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    fixture.set_number("Sheet1", "A4", 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTIF(A1:A4,\">2\")"), 2.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=COUNTIF(A1:A4,\"<>2\")"),
        3.0
    );
    assert_eq!(
        fixture.eval_number(
            "Sheet1",
            "=COUNTIF({\"apple\",\"apricot\",\"banana\"},\"a*\")"
        ),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COUNTIF({\"apple\",\"apricot\"},\"a?ricot\")"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COUNTIF({\"a*b\",\"axb\"},\"a~*b\")"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COUNTIF({\"A\",\"a\",\"b\"},\"a\")"),
        2.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTIF(A1:A6,\"\")"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTIF(A1:A6,\"<>\")"), 4.0);
}

#[test]
fn countif_propagates_error_criteria() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=COUNTIF({1,2},1/0)"),
        ExcelError::Div0
    );
}

#[test]
fn countifs_multiple_ranges_and_criteria() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number("Sheet1", "=COUNTIFS({1,2,3,4},\">1\",{1,2,3,4},\"<4\")"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COUNTIFS({1,2,3},\">1\",{4,5,6},\">10\")"),
        0.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=COUNTIFS({1,2,3},\">1\",{4,5},\">1\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=COUNTIFS({1,2},\">1\",{1;2},\">0\")"),
        ExcelError::Value
    );
}

#[test]
fn averageif_and_averageifs_filter_values() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=AVERAGEIF({1,2,3,4},\">2\",{10,20,30,40})"),
        35.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AVERAGEIF({1,2,3},\">0\")"),
        2.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AVERAGEIF({1,2},\">5\")"),
        ExcelError::Div0
    );
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=AVERAGEIFS({10,20,30,40},{1,2,3,4},\">1\",{5,5,6,6},6)",
        ),
        35.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AVERAGEIFS({10,20},{1,2},\">0\",{3;4},\">0\")"),
        ExcelError::Value
    );
}

#[test]
fn maxifs_and_minifs_filter_and_default_to_zero() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=MAXIFS({5,2,9,4},{1,2,1,2},1)"),
        9.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=MINIFS({5,2,9,4},{1,2,1,2},1)"),
        5.0,
    );
    assert_eq!(fixture.eval_number("Sheet1", "=MAXIFS({5,2},{1,2},3)"), 0.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=_xlfn.MAXIFS({5,2,9},{1,2,1},1)"),
        9.0,
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=_xlfn.MINIFS({5,2,9},{1,2,1},1)"),
        5.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MAXIFS({5,2},{1,2})"),
        ExcelError::Value
    );
}

#[test]
fn conditional_aggregates_propagate_matched_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=AVERAGEIF({1,2},1,{#DIV/0!,2})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MAXIFS({#DIV/0!,2},{1,2},1)"),
        ExcelError::Div0
    );
}

#[test]
fn median_handles_odd_even_and_empty_cases() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=MEDIAN(3,1,2)"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=MEDIAN(1,2,3,4)"), 2.5);
    assert_close(
        fixture.eval_number("Sheet1", "=MEDIAN({1,\"x\",TRUE,5})"),
        3.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MEDIAN(\"x\")"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_error("Sheet1", "=MEDIAN(Z1)"), ExcelError::Num);
}

#[test]
fn mode_sngl_legacy_and_multiple_modes() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=MODE.SNGL({1,1,2,2,3})"),
        1.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=MODE({1,1,2,2,3})"), 1.0);
    let (rows, cols, values) =
        array_parts(&fixture.eval("Sheet1", "=MODE.MULT({1,1,2,2,3})").value);
    assert_eq!((rows, cols), (2, 1));
    assert_eq!(values, vec![Value::Number(1.0), Value::Number(2.0)]);
    let (rows, cols, values) =
        array_parts(&fixture.eval("Sheet1", "=MODE.MULT({4,4,5,5,6})").value);
    assert_eq!((rows, cols), (2, 1));
    assert_eq!(values, vec![Value::Number(4.0), Value::Number(5.0)]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MODE.SNGL({1,2,3})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MODE.MULT({1,2,3})"),
        ExcelError::Na
    );
}

#[test]
fn large_and_small_rankings() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=LARGE({4,1,9,3},2)"), 4.0);
    assert_close(fixture.eval_number("Sheet1", "=SMALL({4,1,9,3},2)"), 3.0);
    assert_close(
        fixture.eval_number("Sheet1", "=LARGE({4,\"x\",9;TRUE,1,3},2)"),
        4.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LARGE({1,2},0)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SMALL({1,2},3)"),
        ExcelError::Num
    );
}

#[test]
fn rank_eq_avg_and_legacy_ties() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number("Sheet1", "=RANK.EQ(20,{10,20,20,30})"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=RANK.EQ(20,{10,20,20,30},1)"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=RANK.AVG(20,{10,20,20,30},0)"),
        2.5
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=RANK.AVG(10,{10,20,20,30},0)"),
        4.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=RANK(20,{10,20,20,30})"),
        2.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=RANK.EQ(5,{10,20})"),
        ExcelError::Na
    );
}

#[test]
fn percentile_inc_and_exc_values() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTILE.INC({1,2,3,4,5,6,7,8,9,10},0.25)"),
        3.25,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTILE({1,2,3,4,5,6,7,8,9,10},0.5)"),
        5.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTILE.EXC({1,2,3,4,5,6,7,8,9,10},0.25)"),
        2.75,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTILE.EXC({1,2,3,4,5,6,7,8,9,10},0.5)"),
        5.5,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PERCENTILE.INC({1,2,3},1.1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PERCENTILE.EXC({1,2,3},0)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PERCENTILE.EXC({1,2,3,4,5,6,7,8,9,10},0.05)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PERCENTILE.EXC({1,2,3,4,5,6,7,8,9,10},0.95)"),
        ExcelError::Num
    );
}

#[test]
fn quartile_inc_and_exc_values() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=QUARTILE.INC({1,2,3,4,5,6,7,8},1)"),
        2.75,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=QUARTILE({1,2,3,4,5,6,7,8},3)"),
        6.25,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=QUARTILE.EXC({1,2,3,4,5,6,7,8},2)"),
        4.5,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=QUARTILE.INC({1,2,3},5)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=QUARTILE.EXC({1,2,3,4,5,6,7,8},0)"),
        ExcelError::Num
    );
}

#[test]
fn percentrank_inc_and_exc_with_significance() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTRANK.INC({1,2,3,4},2.5)"),
        0.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTRANK.INC({1,2,3,4},2)"),
        0.333,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTRANK.INC({1,2,3,4},2,5)"),
        0.33333,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTRANK.EXC({1,2,3,4},2.5)"),
        0.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTRANK.EXC({1,2,3,4},1)"),
        0.2,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PERCENTRANK.INC({1,2,3},0)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PERCENTRANK.INC({1,2,3},2,0)"),
        ExcelError::Num
    );
}

#[test]
fn stdev_and_var_modern_and_legacy_families() {
    let fixture = Fixture::new(&["Sheet1"]);
    let data = "{2,4,4,4,5,5,7,9}";
    assert_close(
        fixture.eval_number("Sheet1", &format!("=STDEV.P({data})")),
        2.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=STDEVP({data})")),
        2.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=VAR.P({data})")),
        4.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=VARP({data})")),
        4.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=STDEV.S({data})")),
        (32.0_f64 / 7.0).sqrt(),
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=STDEV({data})")),
        (32.0_f64 / 7.0).sqrt(),
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=VAR.S({data})")),
        32.0 / 7.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=VAR({data})")),
        32.0 / 7.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=_xlfn.STDEV.S({data})")),
        (32.0_f64 / 7.0).sqrt(),
    );
}

#[test]
fn stdeva_and_vara_include_text_and_logicals() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=STDEVA({1,2,1})"),
        0.577_350_269_189_625_8,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=VARA({1,2,TRUE})"),
        1.0 / 3.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=STDEVPA({1,TRUE})"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=VARPA({1,TRUE})"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=STDEV.S({1})"),
        ExcelError::Div0
    );
    assert_eq!(fixture.eval_error("Sheet1", "=VAR.P(Z1)"), ExcelError::Div0);
}

#[test]
fn correl_covar_and_pearson_relationships() {
    let fixture = Fixture::new(&["Sheet1"]);
    let expected_corr = 11.0 / 130.0_f64.sqrt();
    assert_close(
        fixture.eval_number("Sheet1", "=CORREL({1,2,3,4},{2,4,5,9})"),
        expected_corr,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PEARSON({1,2,3,4},{2,4,5,9})"),
        expected_corr,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=COVARIANCE.P({1,2,3,4},{2,4,5,9})"),
        2.75,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=COVAR({1,2,3,4},{2,4,5,9})"),
        2.75,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=COVARIANCE.S({1,2,3,4},{2,4,5,9})"),
        11.0 / 3.0,
    );
}

#[test]
fn correl_errors_and_ignored_pairs() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=CORREL({1,2,3},{1,2})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CORREL({1,1,1},{1,2,3})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=COVARIANCE.S({1},{2})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CORREL({1,#DIV/0!},{2,3})"),
        ExcelError::Div0
    );
}

#[test]
fn devsq_avedev_geomean_and_harmean() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=DEVSQ(2,4,6)"), 8.0);
    assert_close(fixture.eval_number("Sheet1", "=AVEDEV(2,4,6)"), 4.0 / 3.0);
    assert_close(
        fixture.eval_number("Sheet1", "=GEOMEAN(2,4,6)"),
        48.0_f64.cbrt(),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=HARMEAN(2,4,6)"),
        36.0 / 11.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=GEOMEAN(1,0)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=HARMEAN(1,-2)"),
        ExcelError::Num
    );
}

#[test]
fn trimmean_skew_skewp_and_kurt() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=TRIMMEAN({1,2,3,4,5,6,7,8,9,10},0.2)"),
        5.5,
    );
    assert_close(fixture.eval_number("Sheet1", "=SKEW({1,2,3,4,5})"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=SKEW.P({1,2,3,4,5})"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=KURT({1,2,3,4})"), -1.2);
    assert_eq!(
        fixture.eval_error("Sheet1", "=TRIMMEAN({1,2},1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SKEW({1,2})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=KURT({1,2,3})"),
        ExcelError::Div0
    );
}

#[test]
fn maxa_and_mina_treat_text_as_zero() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=MAXA({1,\"x\",TRUE})"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=MINA({1,\"x\",TRUE})"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=MAXA({-3,-2})"), -2.0);
    assert_close(fixture.eval_number("Sheet1", "=MINA({-3,-2})"), -3.0);
}

#[test]
fn frequency_counts_bins_and_overflow() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=FREQUENCY({1,2,3,4,5},{2,4})")
            .value,
    );
    assert_eq!((rows, cols), (3, 1));
    assert_eq!(
        values,
        vec![Value::Number(2.0), Value::Number(2.0), Value::Number(1.0)]
    );
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=FREQUENCY({1,2},0)").value);
    assert_eq!((rows, cols), (2, 1));
    assert_eq!(values, vec![Value::Number(0.0), Value::Number(2.0)]);
}

#[test]
fn statistical_metadata_arity_aliases_and_prefixes() {
    let registry = teburu_functions::builtin_registry();
    assert_eq!(registry.metadata("AVERAGE").expect("meta").min_args, 1);
    assert_eq!(
        registry.metadata("COUNTIF").expect("meta").max_args,
        Some(2)
    );
    assert_eq!(
        registry
            .metadata("STDEV.S")
            .expect("meta")
            .prefix
            .as_deref(),
        Some("_xlfn.")
    );
    assert_eq!(registry.metadata("STDEVP").expect("meta").prefix, None);
    assert_eq!(
        registry.metadata("MAXIFS").expect("meta").prefix.as_deref(),
        Some("_xlfn.")
    );
    for name in [
        "AVERAGE",
        "AVERAGEA",
        "COUNT",
        "COUNTA",
        "COUNTBLANK",
        "COUNTIF",
        "COUNTIFS",
        "AVERAGEIF",
        "AVERAGEIFS",
        "MAXIFS",
        "MINIFS",
        "MEDIAN",
        "MODE.SNGL",
        "MODE.MULT",
        "LARGE",
        "SMALL",
        "RANK.EQ",
        "RANK.AVG",
        "PERCENTILE.INC",
        "PERCENTILE.EXC",
        "QUARTILE.INC",
        "QUARTILE.EXC",
        "PERCENTRANK.INC",
        "PERCENTRANK.EXC",
        "STDEV.S",
        "STDEV.P",
        "STDEVA",
        "STDEVPA",
        "VAR.S",
        "VAR.P",
        "VARA",
        "VARPA",
        "CORREL",
        "PEARSON",
        "COVAR",
        "COVARIANCE.P",
        "COVARIANCE.S",
        "DEVSQ",
        "AVEDEV",
        "GEOMEAN",
        "HARMEAN",
        "TRIMMEAN",
        "SKEW",
        "SKEW.P",
        "KURT",
        "FREQUENCY",
        "MAXA",
        "MINA",
    ] {
        assert!(registry.contains(name), "missing {name}");
    }
}

#[test]
fn statistical_functions_handle_arity_and_sparse_ranges() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    assert_close(fixture.eval_number("Sheet1", "=AVERAGE(A1:A3)"), 2.0);
    assert_close(
        fixture.eval_number("Sheet1", "=STDEV.S(A1:A3)"),
        2.0_f64.sqrt(),
    );
    assert_eq!(fixture.eval_number("Sheet1", "=COUNT(A1:A1000)"), 2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=AVERAGE()"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LARGE({1,2})"),
        ExcelError::Value
    );
}

#[test]
fn percentile_singleton_and_quartile_ties() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTILE.INC({5},0.3)"),
        5.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=QUARTILE.INC({1,1,1,1},2)"),
        1.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=RANK.EQ(2,{2,2,1})"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=RANK.AVG(2,{2,2,1})"), 1.5);
}

#[test]
fn countif_criteria_on_blank_range_cells_and_non_blank() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_text("Sheet1", "A2", "");
    fixture.set_number("Sheet1", "A3", 3.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTIF(A1:A5,\"\")"), 3.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNTIF(A1:A5,\"<>\")"), 2.0);
}

#[test]
fn streaming_aggregations_do_not_materialize_whole_columns() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 10.0);
    fixture.set_number("Sheet1", "A1048576", 20.0);
    // The default max_array_cells budget is 1,000,000, so a whole-column
    // materialization (1,048,576 cells) would fail the array limit. Sparse
    // streaming aggregations must still succeed without allocating an array.
    assert_close(fixture.eval_number("Sheet1", "=AVERAGE(A1:A1048576)"), 15.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COUNT(A1:A1048576)"), 2.0);
    assert_close(
        fixture.eval_number("Sheet1", "=COUNTIF(A1:A1048576,\">0\")"),
        2.0,
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COUNTBLANK(A1:A1048576)"),
        1_048_574.0
    );
    assert_close(
        fixture.eval_number("Sheet1", "=STDEV.S(A1:A1048576)"),
        50.0_f64.sqrt(),
    );
}
