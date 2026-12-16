//! Boundary cases for engineering functions.
use super::*;

#[test]
fn high_order_bessel_values_satisfy_recurrence() {
    let f = Fixture::new(&["S"]);
    for (name, sign) in [("BESSELY", -1.), ("BESSELK", 1.)] {
        let term = |n| f.eval_number("S", &format!("={name}(30,{n})"));
        let expected = 2. * 252. / 30. * term(252) + sign * term(251);
        assert!((term(253) / expected - 1.).abs() < 1e-12);
    }
    numbers(
        &f,
        &[
            ("=BESSELJ(0,0)", 1.),
            ("=BESSELJ(0,2)", 0.),
            ("=BESSELI(0,0)", 1.),
            ("=BESSELI(0,2)", 0.),
        ],
    );
    errors(
        &f,
        ExcelError::Num,
        &["=BESSELI(1000,1)", "=BESSELJ(2,10001)", "=BESSELK(0,1)"],
    );
}

#[test]
fn complex_numbers_accept_units_and_reject_incomplete_exponents() {
    let mut f = Fixture::new(&["S"]);
    f.set_text("S", "A1", "3+4j");
    f.set_number("S", "A2", 2.);
    numbers(
        &f,
        &[
            ("=IMABS(A1)", 5.),
            ("=IMABS({\"3+4i\"})", 5.),
            ("=IMAGINARY(\"i\")", 1.),
            ("=IMAGINARY(\"2-i\")", -1.),
            ("=IMREAL(IMPOWER(4,0.5))", 2.),
        ],
    );
    for (formula, expected) in [
        ("=IMSUM(A1:A3)", "5+4j"),
        ("=IMPRODUCT({\"i\",2})", "2i"),
        ("=IMSQRT(4)", "2"),
        ("=COMPLEX(0,-1)", "-i"),
    ] {
        assert_eq!(f.eval_text("S", formula), expected, "{formula}");
    }
    errors(
        &f,
        ExcelError::Num,
        &[
            "=IMPOWER(0,0.5)",
            "=IMEXP(1000)",
            "=IMABS(\"\")",
            "=IMREAL(\"1 I\")",
            "=IMABS(\"1e+\")",
            "=IMABS(\"1e999\")",
            "=IMABS(\"1+2k\")",
            "=IMABS(\"++i\")",
            "=IMPRODUCT(A3:A4)",
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &["=IMABS(#N/A)", "=IMSUM(#N/A,1)", "=IMPRODUCT({1,#N/A})"],
    );
}

#[test]
fn numeral_conversion_checks_radix_width_and_precision() {
    let f = Fixture::new(&["S"]);
    numbers(
        &f,
        &[
            ("=DECIMAL(\"-0xFF\",16)", -255.),
            ("=DECIMAL(\"+0b10\",2)", 2.),
            ("=ARABIC(\"DL\")", 550.),
        ],
    );
    assert_eq!(f.eval_text("S", "=DEC2BIN(0)"), "0");
    assert_eq!(f.eval_text("S", "=ROMAN(50,3)"), "L");
    errors(
        &f,
        ExcelError::Num,
        &[
            "=BASE(-1,2)",
            "=BASE(1E20,2)",
            "=BASE(1,2,-1)",
            "=DECIMAL(\"1\",37)",
            "=DECIMAL(\"0x\",16)",
            "=DECIMAL(\"?\",10)",
            "=DECIMAL(\"9007199254740994\",10)",
            "=BIN2DEC(\"11111111111\")",
            "=DEC2BIN(1,-1)",
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            "=BASE(1,2,256)",
            "=BASE(\"x\",2)",
            "=ROMAN(1,5)",
            "=ROMAN(\"x\")",
            "=BIN2DEC(TRUE)",
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=BASE(#N/A,2)",
            "=DECIMAL(#N/A,2)",
            "=ROMAN(#N/A)",
            "=ARABIC(#N/A)",
            "=DEC2HEX(#N/A)",
            "=BIN2DEC(#N/A)",
            "=DEC2BIN(1,#N/A)",
        ],
    );
}
