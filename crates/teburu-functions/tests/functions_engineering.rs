#![cfg(feature = "family-all")]

//! M6-13 engineering tests: base conversions, bitwise limits, complex
//! functions, Bessel/error functions, DELTA/GESTEP, and CONVERT unit tables.

mod common;

use common::Fixture;
use teburu_core::value::ExcelError;

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "expected {expected}, got {actual} (tolerance {tolerance})"
    );
}

fn num(fixture: &Fixture, formula: &str) -> f64 {
    fixture.eval_number("Sheet1", formula)
}

fn text(fixture: &Fixture, formula: &str) -> String {
    fixture.eval_text("Sheet1", formula)
}

fn err(fixture: &Fixture, formula: &str) -> ExcelError {
    fixture.eval_error("Sheet1", formula)
}

#[test]
fn bin2dec_signed_and_invalid() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=BIN2DEC(\"101\")"), 5.0, 1e-12);
    close(num(&fixture, "=BIN2DEC(\"1111111111\")"), -1.0, 1e-12);
    close(num(&fixture, "=BIN2DEC(\"1000000000\")"), -512.0, 1e-12);
    close(num(&fixture, "=BIN2DEC(101)"), 5.0, 1e-12);
    assert_eq!(err(&fixture, "=BIN2DEC(\"102\")"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BIN2DEC(\"11111111111\")"), ExcelError::Num);
}

#[test]
fn bin2hex_and_bin2oct_places_and_negative() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=BIN2HEX(\"101\")"), "5");
    assert_eq!(text(&fixture, "=BIN2HEX(\"101\",4)"), "0005");
    assert_eq!(text(&fixture, "=BIN2HEX(\"1111111111\")"), "FFFFFFFFFF");
    assert_eq!(text(&fixture, "=BIN2HEX(\"1111111111\",2)"), "FFFFFFFFFF");
    assert_eq!(text(&fixture, "=BIN2OCT(\"101\")"), "5");
    assert_eq!(text(&fixture, "=BIN2OCT(\"1111111111\")"), "7777777777");
    assert_eq!(text(&fixture, "=BIN2OCT(\"111111111\",3)"), "777");
    assert_eq!(err(&fixture, "=BIN2HEX(\"101\",0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BIN2HEX(\"100000000\",2)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BIN2HEX(\"101\",11)"), ExcelError::Num);
}

#[test]
fn dec2bin_hex_oct_signed_ranges() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=DEC2BIN(10)"), "1010");
    assert_eq!(text(&fixture, "=DEC2BIN(10,6)"), "001010");
    assert_eq!(text(&fixture, "=DEC2BIN(-1)"), "1111111111");
    assert_eq!(text(&fixture, "=DEC2BIN(-512)"), "1000000000");
    assert_eq!(text(&fixture, "=DEC2HEX(255)"), "FF");
    assert_eq!(text(&fixture, "=DEC2HEX(-1)"), "FFFFFFFFFF");
    assert_eq!(text(&fixture, "=DEC2OCT(8)"), "10");
    assert_eq!(text(&fixture, "=DEC2OCT(-1)"), "7777777777");
    assert_eq!(err(&fixture, "=DEC2BIN(512)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=DEC2BIN(-513)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=DEC2OCT(536870912)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=DEC2HEX(549755813888)"), ExcelError::Num);
}

#[test]
fn hex_and_oct_conversions() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=HEX2DEC(\"FFFFFFFFFF\")"), -1.0, 1e-12);
    close(num(&fixture, "=HEX2DEC(\"A5\")"), 165.0, 1e-12);
    close(num(&fixture, "=OCT2DEC(\"7777777777\")"), -1.0, 1e-12);
    close(num(&fixture, "=OCT2DEC(\"10\")"), 8.0, 1e-12);
    assert_eq!(text(&fixture, "=HEX2BIN(\"1F\")"), "11111");
    assert_eq!(text(&fixture, "=HEX2BIN(\"FFFFFFFFFF\")"), "1111111111");
    assert_eq!(text(&fixture, "=HEX2OCT(\"1F\")"), "37");
    assert_eq!(text(&fixture, "=OCT2BIN(\"10\")"), "1000");
    assert_eq!(text(&fixture, "=OCT2HEX(\"10\")"), "8");
    assert_eq!(text(&fixture, "=OCT2HEX(\"7777777777\")"), "FFFFFFFFFF");
    assert_eq!(err(&fixture, "=HEX2BIN(\"200\")"), ExcelError::Num);
    assert_eq!(err(&fixture, "=OCT2BIN(\"1000\")"), ExcelError::Num);
    assert_eq!(err(&fixture, "=HEX2BIN(\"XYZ\")"), ExcelError::Num);
}

#[test]
fn bitwise_and_or_xor() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=BITAND(13,25)"), 9.0, 1e-12);
    close(num(&fixture, "=BITOR(13,25)"), 29.0, 1e-12);
    close(num(&fixture, "=BITXOR(13,25)"), 20.0, 1e-12);
    close(num(&fixture, "=BITAND(13.9,25.9)"), 9.0, 1e-12);
    assert_eq!(err(&fixture, "=BITAND(-1,2)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BITOR(281474976710656,1)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BITXOR(\"x\",1)"), ExcelError::Value);
}

#[test]
fn bit_shift_limits_and_direction() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=BITLSHIFT(4,2)"), 16.0, 1e-12);
    close(num(&fixture, "=BITRSHIFT(16,2)"), 4.0, 1e-12);
    close(num(&fixture, "=BITLSHIFT(16,-2)"), 4.0, 1e-12);
    close(num(&fixture, "=BITRSHIFT(4,-2)"), 16.0, 1e-12);
    assert_eq!(err(&fixture, "=BITLSHIFT(1,48)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BITLSHIFT(1,54)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BITRSHIFT(1,-54)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BITRSHIFT(-1,1)"), ExcelError::Num);
}

#[test]
fn complex_construction_and_suffixes() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=COMPLEX(3,4)"), "3+4i");
    assert_eq!(text(&fixture, "=COMPLEX(3,-4)"), "3-4i");
    assert_eq!(text(&fixture, "=COMPLEX(0,4)"), "4i");
    assert_eq!(text(&fixture, "=COMPLEX(0,1)"), "i");
    assert_eq!(text(&fixture, "=COMPLEX(0,-1)"), "-i");
    assert_eq!(text(&fixture, "=COMPLEX(3,0)"), "3");
    assert_eq!(text(&fixture, "=COMPLEX(3,4,\"j\")"), "3+4j");
    assert_eq!(err(&fixture, "=COMPLEX(3,4,\"k\")"), ExcelError::Value);
}

#[test]
fn complex_parts_and_argument() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=IMREAL(\"3+4i\")"), 3.0, 1e-12);
    close(num(&fixture, "=IMAGINARY(\"3+4i\")"), 4.0, 1e-12);
    close(num(&fixture, "=IMABS(\"3+4i\")"), 5.0, 1e-12);
    close(
        num(&fixture, "=IMARGUMENT(\"1+i\")"),
        std::f64::consts::FRAC_PI_4,
        1e-12,
    );
    assert_eq!(err(&fixture, "=IMARGUMENT(0)"), ExcelError::Div0);
    assert_eq!(err(&fixture, "=IMREAL(\"3+4k\")"), ExcelError::Num);
    assert_eq!(err(&fixture, "=IMABS(\"1+2i3\")"), ExcelError::Num);
}

#[test]
fn complex_arithmetic_and_conjugate() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=IMCONJUGATE(\"3+4i\")"), "3-4i");
    assert_eq!(text(&fixture, "=IMSUB(\"5+3i\",\"3+2i\")"), "2+i");
    assert_eq!(text(&fixture, "=IMDIV(\"1+2i\",\"3+4i\")"), "0.44+0.08i");
}

#[test]
fn complex_division_by_zero_and_parse_variants() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(err(&fixture, "=IMDIV(\"1+2i\",\"0\")"), ExcelError::Num);
    assert_eq!(text(&fixture, "=IMSUM(\"i\",\"j\")"), "2i");
    assert_eq!(text(&fixture, "=IMSUB(\"-i\",\"-i\")"), "0");
    close(
        num(&fixture, "=IMAGINARY(\"1E-2-2.5e-3i\")"),
        -0.0025,
        1e-12,
    );
}

#[test]
fn complex_sum_and_product_arrays() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=IMSUM(\"3+4i\",\"5-3i\")"), "8+i");
    assert_eq!(text(&fixture, "=IMPRODUCT(\"1+2i\",\"3+4i\")"), "-5+10i");
    assert_eq!(text(&fixture, "=IMSUM({\"1+2i\",\"3-4i\"})"), "4-2i");
    assert_eq!(text(&fixture, "=IMPRODUCT({\"1+i\",\"1-i\"})"), "2");
    assert_eq!(err(&fixture, "=IMSUM(\"bad\")"), ExcelError::Num);
}

#[test]
fn complex_exp_ln_logs_and_sqrt() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=IMEXP(0)"), "1");
    assert_eq!(text(&fixture, "=IMLN(1)"), "0");
    assert_eq!(text(&fixture, "=IMLOG10(100)"), "2");
    assert_eq!(text(&fixture, "=IMLOG2(8)"), "3");
    assert_eq!(text(&fixture, "=IMSQRT(\"-1\")"), "i");
    assert_eq!(text(&fixture, "=IMPOWER(\"i\",2)"), "-1");
    assert_eq!(err(&fixture, "=IMLN(0)"), ExcelError::Num);
}

#[test]
fn complex_trig_and_hyperbolic_identities() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(text(&fixture, "=IMSIN(0)"), "0");
    assert_eq!(text(&fixture, "=IMCOS(0)"), "1");
    assert_eq!(text(&fixture, "=IMTAN(0)"), "0");
    assert_eq!(text(&fixture, "=IMSINH(0)"), "0");
    assert_eq!(text(&fixture, "=IMCOSH(0)"), "1");
    assert_eq!(text(&fixture, "=IMSEC(0)"), "1");
    assert!(!text(&fixture, "=IMCSC(\"1.5707963267948966\")").is_empty());
    assert_eq!(text(&fixture, "=IMSECH(0)"), "1");
    assert!(!text(&fixture, "=IMCSCH(1)").is_empty());
    assert_eq!(err(&fixture, "=IMCOT(0)"), ExcelError::Num);
}

#[test]
fn complex_power_and_roots_have_expected_modulus() {
    let fixture = Fixture::new(&["Sheet1"]);
    let power = text(&fixture, "=IMPOWER(\"2+3i\",3)");
    assert_eq!(power, "-46+9i");
    let root = text(&fixture, "=IMSQRT(\"3+4i\")");
    assert_eq!(root, "2+i");
    assert_eq!(text(&fixture, "=IMPOWER(\"0+0i\",0)"), "1");
    assert_eq!(err(&fixture, "=IMPOWER(\"0+0i\",-1)"), ExcelError::Num);
}

#[test]
fn bessel_j_known_values_and_recurrence() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=BESSELJ(0,0)"), 1.0, 1e-12);
    close(num(&fixture, "=BESSELJ(0,1)"), 0.0, 1e-12);
    close(num(&fixture, "=BESSELJ(1,0)"), 0.7651976865579666, 1e-9);
    close(num(&fixture, "=BESSELJ(1,1)"), 0.4400505857449335, 1e-9);
    close(num(&fixture, "=BESSELJ(2,0)"), 0.22389077914123567, 1e-9);
    for x in [0.5, 1.0, 2.0, 5.0] {
        let n = 2.0;
        let recurrence = num(&fixture, &format!("=BESSELJ({x},1)+BESSELJ({x},3)"));
        let expected = num(&fixture, &format!("=BESSELJ({x},2)")) * 2.0 * n / x;
        close(recurrence, expected, 1e-8);
    }
}

#[test]
fn bessel_i_known_values_and_parity() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=BESSELI(1,0)"), 1.2660658777520084, 1e-9);
    close(num(&fixture, "=BESSELI(1,1)"), 0.565159103992485, 1e-9);
    close(num(&fixture, "=BESSELI(-1,1)"), -0.565159103992485, 1e-9);
    close(num(&fixture, "=BESSELI(-1,0)"), 1.2660658777520084, 1e-9);
}

#[test]
fn bessel_y_known_values_and_domain() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=BESSELY(1,0)"), 0.08825696421567696, 1e-8);
    close(num(&fixture, "=BESSELY(1,1)"), -0.7812128213002887, 1e-8);
    assert_eq!(err(&fixture, "=BESSELY(0,0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BESSELJ(1,-1)"), ExcelError::Num);
}

#[test]
fn bessel_k_known_values_and_domain() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=BESSELK(1,0)"), 0.42102443824070834, 1e-8);
    close(num(&fixture, "=BESSELK(1,1)"), 0.6019072301972346, 1e-8);
    assert_eq!(err(&fixture, "=BESSELK(0,0)"), ExcelError::Num);
    assert_eq!(err(&fixture, "=BESSELK(-1,0)"), ExcelError::Num);
}

#[test]
fn bessel_large_argument_asymptotic_is_finite() {
    let fixture = Fixture::new(&["Sheet1"]);
    for formula in [
        "=BESSELJ(30,0)",
        "=BESSELJ(30,1)",
        "=BESSELY(30,0)",
        "=BESSELK(30,0)",
    ] {
        assert!(num(&fixture, formula).is_finite(), "{formula}");
    }
    assert!(num(&fixture, "=BESSELK(30,0)") < 1e-12);
}

#[test]
fn error_functions_known_values_and_limits() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=ERF(0)"), 0.0, 1e-12);
    close(num(&fixture, "=ERF(1)"), 0.8427007929497149, 1e-10);
    close(
        num(&fixture, "=ERF(1,2)"),
        0.9953222650189527 - 0.8427007929497149,
        1e-10,
    );
    close(num(&fixture, "=ERF.PRECISE(1)"), 0.8427007929497149, 1e-10);
    close(num(&fixture, "=ERFC(1)"), 0.15729920705028513, 1e-10);
    close(
        num(&fixture, "=ERFC.PRECISE(-1)"),
        1.8427007929497148,
        1e-10,
    );
    close(num(&fixture, "=ERFC(1)+ERF(1)"), 1.0, 1e-12);
}

#[test]
fn delta_and_gestep() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=DELTA(5,5)"), 1.0, 1e-12);
    close(num(&fixture, "=DELTA(5,4)"), 0.0, 1e-12);
    close(num(&fixture, "=DELTA(0)"), 1.0, 1e-12);
    close(num(&fixture, "=GESTEP(5,4)"), 1.0, 1e-12);
    close(num(&fixture, "=GESTEP(3,4)"), 0.0, 1e-12);
    close(num(&fixture, "=GESTEP(-1)"), 0.0, 1e-12);
    assert_eq!(err(&fixture, "=DELTA(\"x\")"), ExcelError::Value);
}

#[test]
fn convert_documented_examples() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=CONVERT(1,\"lbm\",\"kg\")"),
        0.45359237,
        1e-7,
    );
    close(num(&fixture, "=CONVERT(68,\"F\",\"C\")"), 20.0, 1e-9);
    close(num(&fixture, "=CONVERT(6,\"C\",\"F\")"), 42.8, 1e-9);
    close(num(&fixture, "=CONVERT(6,\"tsp\",\"tbs\")"), 2.0, 1e-9);
    close(num(&fixture, "=CONVERT(6,\"mi\",\"km\")"), 9.656064, 1e-7);
    close(num(&fixture, "=CONVERT(6,\"in\",\"ft\")"), 0.5, 1e-9);
    close(
        num(&fixture, "=CONVERT(6,\"gal\",\"l\")"),
        22.712470704,
        1e-8,
    );
}

#[test]
fn convert_metric_and_binary_prefixes() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=CONVERT(1,\"km\",\"m\")"), 1000.0, 1e-9);
    close(num(&fixture, "=CONVERT(1,\"m\",\"cm\")"), 100.0, 1e-9);
    close(num(&fixture, "=CONVERT(1,\"kg\",\"g\")"), 1000.0, 1e-9);
    close(
        num(&fixture, "=CONVERT(1,\"kbyte\",\"byte\")"),
        1000.0,
        1e-9,
    );
    assert_eq!(err(&fixture, "=CONVERT(1,\"kft\",\"ft\")"), ExcelError::Na);
}

#[test]
fn convert_binary_prefix_bytes_and_bits() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=CONVERT(1,\"kibyte\",\"byte\")"),
        1024.0,
        1e-9,
    );
    close(num(&fixture, "=CONVERT(1,\"byte\",\"bit\")"), 8.0, 1e-9);
    close(num(&fixture, "=CONVERT(1,\"kibit\",\"bit\")"), 1024.0, 1e-9);
    close(num(&fixture, "=CONVERT(1024,\"bit\",\"kibit\")"), 1.0, 1e-9);
    assert_eq!(err(&fixture, "=CONVERT(1,\"kim\",\"m\")"), ExcelError::Na);
}

#[test]
fn convert_area_volume_pressure_energy_temperature() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(num(&fixture, "=CONVERT(1,\"m2\",\"cm2\")"), 10_000.0, 1e-8);
    close(num(&fixture, "=CONVERT(1,\"m3\",\"l\")"), 1_000.0, 1e-8);
    close(num(&fixture, "=CONVERT(1,\"atm\",\"Pa\")"), 101_325.0, 1e-8);
    close(num(&fixture, "=CONVERT(1,\"J\",\"e\")"), 10_000_000.0, 1e-9);
    close(num(&fixture, "=CONVERT(32,\"F\",\"K\")"), 273.15, 1e-9);
    close(num(&fixture, "=CONVERT(0,\"C\",\"Reau\")"), 0.0, 1e-9);
    close(
        num(&fixture, "=CONVERT(1,\"HP\",\"W\")"),
        745.6998715822702,
        1e-8,
    );
    close(num(&fixture, "=CONVERT(1,\"ga\",\"T\")"), 0.0001, 1e-12);
    close(
        num(&fixture, "=CONVERT(1,\"kn\",\"m/s\")"),
        1852.0 / 3600.0,
        1e-9,
    );
}

#[test]
fn convert_unit_errors_and_case_sensitivity() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        err(&fixture, "=CONVERT(2.5,\"ft\",\"sec\")"),
        ExcelError::Na
    );
    assert_eq!(err(&fixture, "=CONVERT(1,\"bogus\",\"m\")"), ExcelError::Na);
    assert_eq!(err(&fixture, "=CONVERT(1,\"CM\",\"m\")"), ExcelError::Na);
    assert_eq!(
        err(&fixture, "=CONVERT(\"x\",\"m\",\"ft\")"),
        ExcelError::Value
    );
    assert_eq!(err(&fixture, "=CONVERT(1,\"C\",\"m\")"), ExcelError::Na);
}

#[test]
fn convert_aliases_and_compound_unit_spellings() {
    let fixture = Fixture::new(&["Sheet1"]);
    close(
        num(&fixture, "=CONVERT(1,\"m^2\",\"ft^2\")"),
        10.763910416709722,
        1e-7,
    );
    close(num(&fixture, "=CONVERT(1,\"L\",\"ml\")"), 1000.0, 1e-9);
    close(num(&fixture, "=CONVERT(1,\"lbm\",\"g\")"), 453.59237, 1e-8);
}
