//! Boundary cases for statistics functions.
use super::*;

#[test]
fn conditional_sums_only_propagate_selected_errors() {
    let mut f = Fixture::new(&["S"]);
    f.set_number("S", "A1", 1.);
    f.set_value("S", "B1", CellValue::Error(ExcelError::Na));
    f.set_text("S", "B2", "ignored");
    numbers(
        &f,
        &[
            ("=SUMIFS({3,5,#N/A,7},{1,1,0,1},1,{0,1,1,1},1)", 12.),
            ("=SUMIF({1,2,3},\">1\")", 5.),
            ("=SUMIF({1,0,1},1,{3,#N/A,\"text\"})", 3.),
            ("=SUMIF(A1:A2,0,B1:B2)", 0.),
            ("=SUMIFS(B1:B2,A1:A2,0)", 0.),
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=SUMIF(A1:A2,1,B1:B2)",
            "=SUMIFS(B1:B2,A1:A2,1)",
            "=SUMIF({1,2},1,{#N/A,2})",
            "=SUMIFS({1,#N/A},{1,2},2)",
            "=SUMIF(#N/A,1)",
            "=SUMIFS(#N/A,A1,1)",
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            "=SUMIFS({1,2},{1;2},1)",
            "=SUMPRODUCT({1,2},{1;2})",
            "=COUNTIFS({1,2},1,{1;2},2)",
        ],
    );
}

#[test]
fn numeric_coercion_and_extreme_precision() {
    let f = Fixture::new(&["S"]);
    numbers(
        &f,
        &[
            ("=PRODUCT(A1:A3)", 0.),
            ("=MIN(A1:A3)", 0.),
            ("=MAX(A1:A3)", 0.),
            ("=PRODUCT(TRUE,3)", 3.),
            ("=SIGN(4)", 1.),
            ("=ROUND(5,400)", 5.),
            ("=ROUND(5,-400)", 0.),
        ],
    );
    for name in [
        "SIGN",
        "ABS",
        "INT",
        "TRUNC",
        "MOD",
        "SUMPRODUCT",
        "PRODUCT",
    ] {
        let tail = if name == "MOD" { ",2" } else { "" };
        errors(&f, ExcelError::Na, &[&format!("={name}(#N/A{tail})")]);
    }
    errors(
        &f,
        ExcelError::Value,
        &[
            "=SIGN(\"x\")",
            "=INT(\"x\")",
            "=TRUNC(\"x\")",
            "=TRUNC(2,\"x\")",
            "=MOD(\"x\",3)",
        ],
    );
    errors(&f, ExcelError::Na, &["=SUMPRODUCT({1,#N/A},{1,0})"]);
}

#[test]
fn probability_densities_at_zero_depend_on_shape() {
    let f = Fixture::new(&["S"]);
    numbers(
        &f,
        &[
            ("=GAMMA.DIST(0,2,4,FALSE)", 0.),
            ("=GAMMA.DIST(0,1,4,FALSE)", 0.25),
            ("=BETA.DIST(0,2,3,FALSE)", 0.),
            ("=BETA.DIST(0,1,3,FALSE)", 3.),
            ("=BETA.DIST(1,3,2,FALSE)", 0.),
            ("=BETA.DIST(1,3,1,FALSE)", 3.),
            ("=CHISQ.DIST(0,3,FALSE)", 0.),
            ("=CHISQ.DIST(0,2,FALSE)", 0.5),
            ("=F.DIST(0,2,5,FALSE)", 1.),
            ("=F.DIST(0,3,5,FALSE)", 0.),
            ("=F.DIST(0,3,5,TRUE)", 0.),
            ("=F.DIST.RT(0,3,5)", 1.),
            ("=WEIBULL.DIST(0,1,4,FALSE)", 0.25),
            ("=WEIBULL.DIST(0,2,4,FALSE)", 0.),
            ("=WEIBULL.DIST(0,2,4,TRUE)", 0.),
            ("=T.DIST.2T(0,3)", 1.),
            ("=T.INV.2T(1,5)", 0.),
        ],
    );
    errors(
        &f,
        ExcelError::Num,
        &[
            "=GAMMA.DIST(0,0.5,4,FALSE)",
            "=BETA.DIST(0,0.5,2,FALSE)",
            "=BETA.DIST(1,2,0.5,FALSE)",
            "=CHISQ.DIST(0,1,FALSE)",
            "=F.DIST(0,1,5,FALSE)",
            "=WEIBULL.DIST(0,0.5,4,FALSE)",
            "=F.DIST(-1,2,3,FALSE)",
            "=F.DIST.RT(-1,2,3)",
            "=F.INV.RT(2,2,3)",
            "=CHISQ.DIST.RT(-1,2)",
            "=CHISQ.INV(2,2)",
            "=T.DIST(1,0,FALSE)",
        ],
    );
}

#[test]
fn predictions_accept_both_observation_orientations() {
    let f = Fixture::new(&["S"]);
    // y = 1 + 2x + 3z at the four corners of a unit square.
    array(
        &f,
        "=TREND({1,3,4,6},{0,1,0,1;0,0,1,1},{2;3})",
        (1, 1),
        &[14.],
    );
    array(
        &f,
        "=TREND({1;3;4;6},{0,0;1,0;0,1;1,1},{2,3;3,2})",
        (2, 1),
        &[14., 13.],
    );
    array(&f, "=TREND({3,5,7})", (1, 3), &[3., 5., 7.]);
    array(&f, "=GROWTH({2,4,8})", (1, 3), &[2., 4., 8.]);
    array(&f, "=LINEST({2,4,6},{1,2,3},FALSE)", (1, 2), &[2., 0.]);
    errors(
        &f,
        ExcelError::Na,
        &[
            "=TREND({1;3;4;6},{0,0;1,0;0,1;1,1},{2,3,4})",
            "=TREND({1,2,3},{1,2})",
            "=FORECAST(#N/A,{1,2},{3,4})",
            "=TREND({1,2,3},,{#N/A,2})",
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            "=TREND({1,2,3},,{\"x\",2})",
            "=TREND({1,3,4,6},{0,1,0,1;0,0,1,1},{2;\"x\"})",
        ],
    );
    errors(
        &f,
        ExcelError::Div0,
        &[
            "=RSQ({1},{2})",
            "=STEYX({1,2},{1,2})",
            "=FORECAST(3,{1,2},{1,1})",
        ],
    );
}

#[test]
fn aggregate_handles_empty_samples_and_invalid_ranks() {
    let f = Fixture::new(&["S"]);
    numbers(
        &f,
        &[
            ("=AGGREGATE(4,6,A1:A3)", 0.),
            ("=AGGREGATE(5,6,A1:A3)", 0.),
            ("=AGGREGATE(6,6,A1:A3)", 0.),
            ("=AGGREGATE(3,4,{1,\"x\",#N/A})", 3.),
            ("=AGGREGATE(16,6,{1,2,3},0.25)", 1.5),
            ("=AGGREGATE(17,6,{1,2,3},2)", 2.),
            ("=AGGREGATE(18,6,{1,2,3},0.5)", 2.),
            ("=AGGREGATE(19,6,{1,2,3},3)", 3.),
        ],
    );
    errors(
        &f,
        ExcelError::Div0,
        &[
            "=AGGREGATE(1,6,A1:A3)",
            "=AGGREGATE(7,6,{1})",
            "=AGGREGATE(10,6,{1})",
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=AGGREGATE(13,6,{1,2,3})",
            "=AGGREGATE(13,6,A1:A2)",
            "=AGGREGATE(9,4,{1,#N/A})",
        ],
    );
    errors(
        &f,
        ExcelError::Num,
        &[
            "=AGGREGATE(12,6,A1:A3)",
            "=AGGREGATE(14,6,{1,2},0)",
            "=AGGREGATE(15,6,{1,2},3)",
            "=AGGREGATE(16,6,{1,2},2)",
            "=AGGREGATE(17,6,{1,2},5)",
            "=AGGREGATE(18,6,{1,2},0.1)",
            "=AGGREGATE(19,6,{1,2},4)",
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &["=SUBTOTAL(100,A1:A2)", "=AGGREGATE(14,6,{1,2})"],
    );
}

#[test]
fn forecasts_combine_duplicate_observations_before_fitting() {
    let f = Fixture::new(&["S"]);
    // Each aggregation restores the series 2, 4, 6, 8.
    numbers(
        &f,
        &[
            ("=FORECAST.ETS(5,{1,2,4,6,8},{1,1,2,3,4},0,1,4)", 10.),
            ("=FORECAST.ETS(5,{3,1,4,6,8},{1,1,2,3,4},0,1,5)", 10.),
            ("=FORECAST.ETS(5,{3,2,4,6,8},{1,1,2,3,4},0,1,6)", 10.),
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            "=FORECAST.ETS(5,{2,4,6,8},{1,2,3,4},0,0.5)",
            "=FORECAST.ETS(5,{2,4,6,8},{1,2,3,4},0,1,1.5)",
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &["=FORECAST.ETS(5,{2,4,6,8},{1,2,3,4},0,#N/A)"],
    );
}

#[test]
fn database_aggregates_handle_empty_results_and_overflow() {
    let f = Fixture::new(&["S"]);
    numbers(
        &f,
        &[
            (r#"=DSUM({"x"},1,{"x";">0"})"#, 0.),
            (r#"=DSUM({"x";1;2},1,{"x"})"#, 0.),
            (r#"=DPRODUCT({"x";1;2},1,{"x";">5"})"#, 0.),
            (r#"=DSUM({"x","v";1,"text";2,3},"v",{"x","";">0",""})"#, 3.),
        ],
    );
    errors(
        &f,
        ExcelError::Num,
        &[
            r#"=DPRODUCT({"x";1E200;1E200},1,{"x";">0"})"#,
            r#"=DSUM({"x";1E308;1E308},1,{"x";">0"})"#,
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &[r#"=DSUM(#N/A,1,{"x";1})"#, r#"=DSUM({"x";1},#N/A,{"x";1})"#],
    );
}

#[test]
fn counting_and_averaging_distinguish_blanks_from_text() {
    let f = Fixture::new(&["S"]);
    numbers(
        &f,
        &[
            (r#"=COUNTA({"",1,#N/A})"#, 3.),
            (r#"=COUNTBLANK({"",1,""})"#, 2.),
            (r#"=COUNTBLANK("")"#, 1.),
            ("=COUNTBLANK(0)", 0.),
            (r#"=COUNTIF(A1:A5,"")"#, 5.),
            ("=COUNTIF(2,2)", 1.),
            (r#"=AVERAGEIF({1,1},1,{2,"x"})"#, 2.),
            (r#"=AVERAGEIFS({2,"x"},{1,1},1)"#, 2.),
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=COUNTBLANK(#N/A)",
            "=COUNTIF(#N/A,1)",
            "=AVERAGEIFS({2,#N/A},{1,1},1)",
        ],
    );
    errors(&f, ExcelError::Div0, &["=AVERAGEIFS({1,2},{1,2},3)"]);
    errors(
        &f,
        ExcelError::Value,
        &["=AVERAGEIF({1,2},1,{2;3})", "=AVERAGEIFS({1,2},{1;2},1)"],
    );
}

#[test]
fn constrained_regressions_and_invalid_predictors() {
    let f = Fixture::new(&["S"]);
    array(&f, "=LOGEST({2,4,8},{1,2,3},FALSE)", (1, 2), &[2., 1.]);
    let Value::Array(stats) = f.eval("S", "=LINEST({2,4,7},{1,2,3},FALSE,TRUE)").value else {
        panic!("expected regression statistics")
    };
    assert_eq!((stats.rows(), stats.cols()), (5, 2));
    assert_eq!(stats.get(1, 1), Some(&Value::Error(ExcelError::Na)));
    assert_eq!(stats.get(3, 1), Some(&Value::Number(2.)));
    errors(
        &f,
        ExcelError::Num,
        &["=LINEST({1,2},{1,2},TRUE,TRUE)", "=GROWTH({2,4,8},,{2000})"],
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=TREND({1,2,3},,#N/A)",
            "=FORECAST({1,#N/A},{1,2},{1,2})",
            "=TREND({1,3,4,6},{0,1,0,1;0,0,1,1},{2;#N/A})",
            "=TREND({1,3,4,6},{0,1,0,1;0,0,1,1},{2,#N/A})",
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            r#"=FORECAST({1,"x"},{1,2},{1,2})"#,
            r#"=TREND({1,3,4,6},{0,1,0,1;0,0,1,1},{2,"x"})"#,
        ],
    );
}
