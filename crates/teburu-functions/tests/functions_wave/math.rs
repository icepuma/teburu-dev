use super::*;

#[test]
fn trigonometry_identities() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=SIN(PI()/2)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=COS(0)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=TAN(0)"), 0.0);
    assert_close(
        fixture.eval_number("Sheet1", "=ASIN(1)"),
        std::f64::consts::FRAC_PI_2,
    );
    assert_close(fixture.eval_number("Sheet1", "=ACOS(1)"), 0.0);
    assert_close(
        fixture.eval_number("Sheet1", "=ATAN(1)"),
        std::f64::consts::FRAC_PI_4,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=ATAN2(1,1)"),
        std::f64::consts::FRAC_PI_4,
    );
}

#[test]
fn trigonometry_domain_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_error("Sheet1", "=ASIN(2)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=ACOS(-2)"), ExcelError::Num);
    assert_eq!(
        fixture.eval_error("Sheet1", "=ATAN2(0,0)"),
        ExcelError::Div0
    );
}

#[test]
fn hyperbolic_and_angle_conversions() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=SINH(0)"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=COSH(0)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=TANH(0)"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=ASINH(0)"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=ACOSH(1)"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=ATANH(0)"), 0.0);
    assert_eq!(fixture.eval_error("Sheet1", "=ACOSH(0)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=ATANH(1)"), ExcelError::Num);
    assert_close(fixture.eval_number("Sheet1", "=DEGREES(PI())"), 180.0);
    assert_close(
        fixture.eval_number("Sheet1", "=RADIANS(180)"),
        std::f64::consts::PI,
    );
}

#[test]
fn ceiling_and_floor_compatibility() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=CEILING(2.5,1)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=CEILING(-2.5,-2)"), -4.0);
    assert_close(fixture.eval_number("Sheet1", "=CEILING(4.3,2)"), 6.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=CEILING(2.5,-1)"),
        ExcelError::Num
    );
    assert_close(fixture.eval_number("Sheet1", "=FLOOR(2.5,1)"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=FLOOR(-2.5,-2)"), -2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FLOOR(2.5,-1)"),
        ExcelError::Num
    );
}

#[test]
fn ceiling_and_floor_math_and_precise() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=CEILING.MATH(-2.5)"), -3.0);
    assert_close(
        fixture.eval_number("Sheet1", "=CEILING.MATH(-2.5,1,1)"),
        -2.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=FLOOR.MATH(-2.5)"), -2.0);
    assert_close(fixture.eval_number("Sheet1", "=FLOOR.MATH(-2.5,1,1)"), -3.0);
    assert_close(
        fixture.eval_number("Sheet1", "=CEILING.PRECISE(-2.5)"),
        -2.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=FLOOR.PRECISE(-2.5)"), -3.0);
    assert_close(fixture.eval_number("Sheet1", "=ISO.CEILING(-2.5)"), -2.0);
}

#[test]
fn mround_even_odd_and_quotient() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=MROUND(10,3)"), 9.0);
    assert_close(fixture.eval_number("Sheet1", "=MROUND(-10,-3)"), -9.0);
    assert_close(fixture.eval_number("Sheet1", "=MROUND(1.3,0.2)"), 1.4);
    assert_close(fixture.eval_number("Sheet1", "=MROUND(1,0)"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MROUND(1,-2)"),
        ExcelError::Num
    );
    assert_close(fixture.eval_number("Sheet1", "=EVEN(1.5)"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=EVEN(-1.5)"), -2.0);
    assert_close(fixture.eval_number("Sheet1", "=ODD(2)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=ODD(-2)"), -3.0);
    assert_close(fixture.eval_number("Sheet1", "=ODD(0)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=QUOTIENT(7,2)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=QUOTIENT(-7,2)"), -3.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=QUOTIENT(1,0)"),
        ExcelError::Div0
    );
}

#[test]
fn combinatorics_and_factorials() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=COMBIN(5,2)"), 10.0);
    assert_close(fixture.eval_number("Sheet1", "=COMBINA(4,3)"), 20.0);
    assert_close(fixture.eval_number("Sheet1", "=PERMUT(5,2)"), 20.0);
    assert_close(fixture.eval_number("Sheet1", "=PERMUTATIONA(3,2)"), 9.0);
    assert_close(fixture.eval_number("Sheet1", "=FACT(5)"), 120.0);
    assert_close(fixture.eval_number("Sheet1", "=FACTDOUBLE(6)"), 48.0);
    assert_close(fixture.eval_number("Sheet1", "=FACTDOUBLE(5)"), 15.0);
    assert_eq!(fixture.eval_error("Sheet1", "=FACT(-1)"), ExcelError::Num);
    assert_eq!(
        fixture.eval_error("Sheet1", "=COMBIN(5,6)"),
        ExcelError::Num
    );
}

#[test]
fn gcd_lcm_base_and_decimal() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=GCD(12,18)"), 6.0);
    assert_close(fixture.eval_number("Sheet1", "=GCD(12,18,24)"), 6.0);
    assert_close(fixture.eval_number("Sheet1", "=LCM(4,6)"), 12.0);
    assert_close(fixture.eval_number("Sheet1", "=LCM(0,5)"), 0.0);
    assert_eq!(fixture.eval_error("Sheet1", "=GCD(-1,2)"), ExcelError::Num);
    assert_eq!(fixture.eval_text("Sheet1", "=BASE(255,16)"), "FF");
    assert_eq!(fixture.eval_text("Sheet1", "=BASE(7,2,8)"), "00000111");
    assert_close(fixture.eval_number("Sheet1", "=DECIMAL(\"FF\",16)"), 255.0);
    assert_close(fixture.eval_number("Sheet1", "=DECIMAL(\"111\",2)"), 7.0);
    assert_close(fixture.eval_number("Sheet1", "=DECIMAL(\"Z\",36)"), 35.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=DECIMAL(\"2\",2)"),
        ExcelError::Num
    );
    assert_eq!(fixture.eval_error("Sheet1", "=BASE(1,37)"), ExcelError::Num);
}

#[test]
fn roman_and_arabic_forms() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(499)"), "CDXCIX");
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(499,1)"), "LDVLIV");
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(499,2)"), "XDIX");
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(499,4)"), "ID");
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(0)"), "");
    assert_close(
        fixture.eval_number("Sheet1", "=ARABIC(\"MCMXCIX\")"),
        1999.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=ARABIC(\"\")"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=ARABIC(\"ABC\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=ROMAN(4000)"),
        ExcelError::Value
    );
}

#[test]
fn multinomial_seriessum_and_pairwise_sums() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=MULTINOMIAL(2,3)"), 10.0);
    assert_close(fixture.eval_number("Sheet1", "=MULTINOMIAL(1,1,1)"), 6.0);
    assert_close(
        fixture.eval_number("Sheet1", "=SERIESSUM(2,1,1,{1,2,3})"),
        34.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=SUMX2MY2({1,2},{3,4})"),
        -20.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=SUMX2PY2({1,2},{3,4})"),
        30.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=SUMXMY2({1,2},{3,4})"), 8.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUMX2MY2({1,2},{3})"),
        ExcelError::Na
    );
}

#[test]
fn subtotal_function_numbers() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(9,{1,2,3})"), 6.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(1,{1,2,3})"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(4,{1,5,3})"), 5.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(5,{1,5,3})"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(6,{1,2,3})"), 6.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(103,{1,2,3})"), 3.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUBTOTAL(0,{1,2,3})"),
        ExcelError::Value
    );
}

#[test]
fn aggregate_function_numbers_and_options() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(9,6,{1,2,3})"),
        6.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(14,6,{1,5,3},2)"),
        3.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(15,6,{1,5,3},2)"),
        3.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(16,6,{1,2,3,4},0.5)"),
        2.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(17,6,{1,2,3,4},1)"),
        1.75,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(13,6,{1,1,2,2})"),
        1.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(12,6,{1,3,2})"),
        2.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AGGREGATE(9,8,{1,2})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AGGREGATE(14,6,{1,2})"),
        ExcelError::Value
    );
}

#[test]
fn aggregate_ignores_or_propagates_errors_by_option() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=1/0");
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    assert_close(fixture.eval_number("Sheet1", "=AGGREGATE(9,6,A1:A3)"), 5.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=AGGREGATE(9,0,A1:A3)"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUBTOTAL(9,A1:A3)"),
        ExcelError::Div0
    );
}

#[test]
fn datedif_units() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"Y\")"),
        4.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"M\")"),
        48.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"D\")"),
        1461.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"YM\")"),
        0.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"MD\")"),
        0.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"YD\")"),
        0.0,
    );
}
