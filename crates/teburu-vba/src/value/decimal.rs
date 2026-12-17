use super::{ArithmeticOp, ValueError, fmt};

/// Basic base-10 decimal value: `coefficient * 10^-scale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Decimal {
    /// Signed integer coefficient.
    pub coefficient: i128,
    /// Number of fractional decimal digits.
    pub scale: u8,
}

pub(super) fn decimal_overflow() -> ValueError {
    ValueError::overflow("Decimal overflow")
}

impl Decimal {
    const MAX: i128 = (1_i128 << 96) - 1;

    pub(super) fn validate(self) -> Result<Self, ValueError> {
        if self.coefficient.unsigned_abs() > Self::MAX as u128 || self.scale > 28 {
            return Err(decimal_overflow());
        }
        Ok(self)
    }

    pub(super) fn calculate(self, rhs: Self, op: &ArithmeticOp) -> Result<Self, ValueError> {
        // Each validated coefficient has at most 29 digits. Multiplication
        // needs 58 digits and alignment for addition needs at most 57.
        let mut digits = [0i32; 59];
        let mut left = self.coefficient;
        let mut right = rhs.coefficient;
        let scale = match op {
            ArithmeticOp::Add | ArithmeticOp::Sub => {
                let scale = self.scale.max(rhs.scale);
                if matches!(op, ArithmeticOp::Sub) {
                    right = -right;
                }
                for (mut value, offset) in [(left, scale - self.scale), (right, scale - rhs.scale)]
                {
                    for digit in &mut digits[usize::from(offset)..] {
                        if value == 0 {
                            break;
                        }
                        *digit += (value % 10) as i32;
                        value /= 10;
                    }
                }
                scale
            }
            ArithmeticOp::Mul => {
                for i in 0..29 {
                    if left == 0 {
                        break;
                    }
                    let mut factor = right;
                    for digit in &mut digits[i..] {
                        if factor == 0 {
                            break;
                        }
                        *digit += ((left % 10) * (factor % 10)) as i32;
                        factor /= 10;
                    }
                    left /= 10;
                }
                self.scale + rhs.scale
            }
            ArithmeticOp::Div => return self.divide(rhs),
            _ => return Err(ValueError::invalid_call("Invalid Decimal operation")),
        };
        // Propagate signed carries before determining the sign of a difference.
        for i in 0..digits.len() - 1 {
            digits[i + 1] += digits[i] / 10;
            digits[i] %= 10;
        }
        let sign = digits
            .iter()
            .rev()
            .find(|&&d| d != 0)
            .map_or(1, |d| d.signum());
        let mut borrow = 0;
        for d in &mut digits {
            let value = *d * sign + borrow;
            *d = value.rem_euclid(10);
            borrow = value.div_euclid(10);
        }
        let len = digits.iter().rposition(|&d| d != 0).map_or(0, |i| i + 1);
        let first_drop = len
            .saturating_sub(29)
            .max(usize::from(scale.saturating_sub(28)));
        for drop in first_drop..=usize::from(scale) {
            let mut coefficient = digits[drop..]
                .iter()
                .rev()
                .fold(0i128, |v, &d| v * 10 + i128::from(d));
            if drop > 0 {
                let guard = digits[drop - 1];
                if guard > 5
                    || (guard == 5
                        && (coefficient % 2 != 0 || digits[..drop - 1].iter().any(|&d| d != 0)))
                {
                    coefficient += 1;
                }
            }
            if coefficient <= Self::MAX {
                return Ok(Self::new(
                    coefficient * i128::from(sign),
                    scale - drop as u8,
                ));
            }
        }
        Err(decimal_overflow())
    }

    fn divide(self, rhs: Self) -> Result<Self, ValueError> {
        let divisor = rhs.coefficient.abs();
        if divisor == 0 {
            return Err(ValueError::division_by_zero());
        }
        let mut scale = i32::from(self.scale) - i32::from(rhs.scale);
        let mut quotient = self.coefficient.abs() / divisor;
        let mut remainder = self.coefficient.abs() % divisor;
        while scale < 28 && (scale < 0 || remainder != 0) {
            let next = quotient * 10 + remainder * 10 / divisor;
            if next > Self::MAX {
                break;
            }
            quotient = next;
            remainder = remainder * 10 % divisor;
            scale += 1;
        }
        if scale < 0 {
            return Err(decimal_overflow());
        }
        if remainder * 2 > divisor || (remainder * 2 == divisor && quotient % 2 != 0) {
            quotient += 1;
        }
        Self::new(
            quotient * self.coefficient.signum() * rhs.coefficient.signum(),
            scale as u8,
        )
        .validate()
    }

    pub(super) fn compare(self, rhs: Self) -> std::cmp::Ordering {
        // Comparing integer parts first keeps both scaled remainders below 10^28.
        let parts = |d: Self| {
            let divisor = 10_i128.pow(u32::from(d.scale));
            (
                d.coefficient / divisor,
                (d.coefficient % divisor) * (10_i128.pow(28) / divisor),
            )
        };
        parts(self).cmp(&parts(rhs))
    }

    /// Creates a normalized decimal, trimming trailing fractional zeros.
    #[must_use]
    pub fn new(mut coefficient: i128, mut scale: u8) -> Self {
        while scale > 0 && coefficient % 10 == 0 {
            coefficient /= 10;
            scale -= 1;
        }
        Self { coefficient, scale }
    }

    /// Parses a decimal string (optional sign, decimal point, exponent).
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] when the text is not a valid decimal or does not
    /// fit the coefficient/scale representation.
    pub fn parse(text: &str) -> Result<Self, ValueError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(ValueError::type_mismatch("empty decimal string"));
        }
        let (negative, rest) = match trimmed.as_bytes()[0] {
            b'+' => (false, &trimmed[1..]),
            b'-' => (true, &trimmed[1..]),
            _ => (false, trimmed),
        };
        let (mantissa, exponent) = match rest.find(['e', 'E']) {
            Some(index) => {
                let exp: i32 = rest[index + 1..]
                    .parse()
                    .map_err(|_| ValueError::invalid_call("invalid decimal exponent"))?;
                (&rest[..index], exp)
            }
            None => (rest, 0),
        };
        let (int_part, frac_part) = match mantissa.find('.') {
            Some(index) => (&mantissa[..index], &mantissa[index + 1..]),
            None => (mantissa, ""),
        };
        if int_part.is_empty() && frac_part.is_empty() {
            return Err(ValueError::type_mismatch("invalid decimal literal"));
        }
        if !int_part.chars().all(|c| c.is_ascii_digit())
            || !frac_part.chars().all(|c| c.is_ascii_digit())
        {
            return Err(ValueError::type_mismatch("invalid decimal literal"));
        }
        let digits = format!("{int_part}{frac_part}");
        let digits = digits.trim_start_matches('0');
        let mut coefficient: i128 = if digits.is_empty() {
            0
        } else {
            digits
                .parse()
                .map_err(|_| ValueError::overflow("decimal coefficient overflow"))?
        };
        let mut scale = i32::try_from(frac_part.len())
            .map_err(|_| ValueError::overflow("decimal scale overflow"))?;
        scale = scale.checked_sub(exponent).ok_or_else(decimal_overflow)?;
        if scale < 0 {
            let factor = 10i128
                .checked_pow(
                    u32::try_from(-scale)
                        .map_err(|_| ValueError::overflow("decimal scale overflow"))?,
                )
                .ok_or_else(|| ValueError::overflow("decimal scale overflow"))?;
            coefficient = coefficient
                .checked_mul(factor)
                .ok_or_else(|| ValueError::overflow("decimal coefficient overflow"))?;
            scale = 0;
        }
        if scale > 28 {
            if scale > 28 + 28 {
                return Err(ValueError::overflow("decimal scale overflow"));
            }
            let drop = u32::try_from(scale - 28).unwrap_or(u32::MAX);
            let factor = 10i128
                .checked_pow(drop)
                .ok_or_else(|| ValueError::overflow("decimal scale overflow"))?;
            let rounded = divide_round_ties_even(coefficient, factor);
            let signed = if negative { -rounded } else { rounded };
            return Self::new(signed, 28).validate();
        }
        let signed = if negative { -coefficient } else { coefficient };
        Self::new(signed, scale as u8).validate()
    }

    /// Approximate `f64` representation.
    #[must_use]
    pub fn to_f64(self) -> f64 {
        // Use exact decimal power literals instead of `powi`; libm/intrinsic
        // implementations can differ by an ulp across targets (notably Miri
        // and WASM), which breaks deterministic formatting/parity checks.
        const POW10: [f64; 29] = [
            1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
            1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22, 1e23, 1e24, 1e25, 1e26, 1e27, 1e28,
        ];
        let divisor = POW10[usize::from(self.scale.min(28))];
        self.coefficient as f64 / divisor
    }

    /// Formats the decimal using fixed notation.
    #[must_use]
    pub fn to_plain_string(self) -> String {
        let negative = self.coefficient < 0;
        let digits = self.coefficient.unsigned_abs().to_string();
        let scale = usize::from(self.scale);
        let mut out = String::new();
        if negative {
            out.push('-');
        }
        if scale == 0 {
            out.push_str(&digits);
        } else if digits.len() <= scale {
            out.push_str("0.");
            for _ in 0..(scale - digits.len()) {
                out.push('0');
            }
            out.push_str(&digits);
        } else {
            let split = digits.len() - scale;
            out.push_str(&digits[..split]);
            out.push('.');
            out.push_str(&digits[split..]);
        }
        out
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_plain_string())
    }
}

fn divide_round_ties_even(value: i128, divisor: i128) -> i128 {
    if divisor == 0 {
        return 0;
    }
    let quotient = value / divisor;
    let remainder = value % divisor;
    if remainder == 0 {
        return quotient;
    }
    let twice = remainder.unsigned_abs() * 2;
    let half = divisor.unsigned_abs();
    if twice > half {
        quotient + value.signum() * divisor.signum()
    } else if twice < half || quotient % 2 == 0 {
        quotient
    } else {
        quotient + value.signum() * divisor.signum()
    }
}
