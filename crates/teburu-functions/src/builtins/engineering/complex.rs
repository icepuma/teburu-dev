use super::{
    Array, CallArg, EvalError, ExcelError, FunctionContext, FunctionError, FunctionResult, LN_2,
    LN_10, Locale, Value, arg_raw, arg_text, coerce_to_text, finite_value, format_number_general,
    is_missing_slot, number_arg,
};

#[derive(Debug, Clone, Copy)]
struct Complex {
    re: f64,
    im: f64,
    suffix: char,
}

impl Complex {
    fn new(re: f64, im: f64, suffix: char) -> Self {
        Self { re, im, suffix }
    }

    fn is_finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }

    fn add(self, other: Self) -> Self {
        Self::new(
            self.re + other.re,
            self.im + other.im,
            self.suffix_or(other),
        )
    }

    fn sub(self, other: Self) -> Self {
        Self::new(
            self.re - other.re,
            self.im - other.im,
            self.suffix_or(other),
        )
    }

    fn mul(self, other: Self) -> Self {
        Self::new(
            self.re * other.re - self.im * other.im,
            self.re * other.im + self.im * other.re,
            self.suffix_or(other),
        )
    }

    fn div(self, other: Self) -> Result<Self, ExcelError> {
        let denom = other.re * other.re + other.im * other.im;
        if denom == 0.0 || !denom.is_finite() {
            return Err(ExcelError::Num);
        }
        Ok(Self::new(
            (self.re * other.re + self.im * other.im) / denom,
            (self.im * other.re - self.re * other.im) / denom,
            self.suffix_or(other),
        ))
    }

    fn suffix_or(self, _other: Self) -> char {
        self.suffix
    }

    fn scale(self, factor: f64) -> Self {
        Self::new(self.re * factor, self.im * factor, self.suffix)
    }
}

fn parse_strict_number(text: &str) -> Result<f64, ExcelError> {
    if text.is_empty() {
        return Err(ExcelError::Num);
    }
    let bytes = text.as_bytes();
    let mut index = 0usize;
    if bytes[index] == b'+' || bytes[index] == b'-' {
        index += 1;
    }
    let mut saw_digit = false;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        saw_digit = true;
        index += 1;
    }
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            saw_digit = true;
            index += 1;
        }
    }
    if !saw_digit {
        return Err(ExcelError::Num);
    }
    if index < bytes.len() && (bytes[index] == b'e' || bytes[index] == b'E') {
        index += 1;
        if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
            index += 1;
        }
        let exponent_start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == exponent_start {
            return Err(ExcelError::Num);
        }
    }
    if index != bytes.len() {
        return Err(ExcelError::Num);
    }
    let parsed: f64 = text.parse().map_err(|_| ExcelError::Num)?;
    if parsed.is_finite() {
        Ok(parsed)
    } else {
        Err(ExcelError::Num)
    }
}

const MAX_COMPLEX_TEXT_BYTES: usize = 32_767;

fn parse_complex_text(input: &str) -> Result<Complex, ExcelError> {
    let text = input.trim();
    if text.is_empty() {
        return Err(ExcelError::Num);
    }
    let last = text.chars().last().ok_or(ExcelError::Num)?;
    if last != 'i' && last != 'j' {
        let value = parse_strict_number(text)?;
        return Ok(Complex::new(value, 0.0, 'i'));
    }
    let suffix = last;
    let body = &text[..text.len() - last.len_utf8()];
    if body.contains('i') || body.contains('j') {
        return Err(ExcelError::Num);
    }
    if body.is_empty() {
        return Ok(Complex::new(0.0, 1.0, suffix));
    }
    if body == "+" {
        return Ok(Complex::new(0.0, 1.0, suffix));
    }
    if body == "-" {
        return Ok(Complex::new(0.0, -1.0, suffix));
    }
    // Find the last sign that is not part of the exponent and not the leading sign.
    let mut split: Option<usize> = None;
    let chars: Vec<char> = body.chars().collect();
    for index in 0..chars.len() {
        let ch = chars[index];
        if (ch == '+' || ch == '-') && index > 0 {
            let previous = chars[index - 1];
            if previous != 'e' && previous != 'E' {
                split = Some(index);
            }
        }
    }
    if let Some(split_index) = split {
        let real_part: String = chars[..split_index].iter().collect();
        let imag_part: String = chars[split_index..].iter().collect();
        let re = parse_strict_number(&real_part)?;
        let im = if imag_part == "+" {
            1.0
        } else if imag_part == "-" {
            -1.0
        } else {
            parse_strict_number(&imag_part)?
        };
        Ok(Complex::new(re, im, suffix))
    } else {
        let im = parse_strict_number(body)?;
        Ok(Complex::new(0.0, im, suffix))
    }
}

fn complex_text_arg(text: &str) -> FunctionResult<Complex> {
    if text.len() > MAX_COMPLEX_TEXT_BYTES {
        return Err(FunctionError::Eval(EvalError::ResourceLimitExceeded {
            resource: "complex_text_length",
            limit: MAX_COMPLEX_TEXT_BYTES as u64,
        }));
    }
    parse_complex_text(text).map_err(FunctionError::Excel)
}

fn complex_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Complex> {
    let raw = arg_raw(ctx, args, index)?;
    let raw = match raw {
        Value::Array(array) if array.len() == 1 => array.get(0, 0).cloned().unwrap_or(Value::Empty),
        Value::Reference(reference) => {
            let array = ctx.reference_to_array(&reference)?;
            array.get(0, 0).cloned().unwrap_or(Value::Empty)
        }
        other => other,
    };
    let locale = ctx.locale().clone();
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Number(number) => {
            if number.is_finite() {
                Ok(Complex::new(number, 0.0, 'i'))
            } else {
                Err(ExcelError::Num.into())
            }
        }
        Value::Text(text) => complex_text_arg(&text),
        Value::Empty | Value::Missing => Ok(Complex::new(0.0, 0.0, 'i')),
        Value::Bool(_) => {
            let text = coerce_to_text(&raw, &locale)?;
            complex_text_arg(&text)
        }
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value.into()),
    }
}

fn clean_zero(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn format_complex(value: Complex, locale: &Locale) -> Result<String, ExcelError> {
    if !value.is_finite() {
        return Err(ExcelError::Num);
    }
    let re = clean_zero(value.re);
    let im = clean_zero(value.im);
    let suffix = value.suffix;
    if im == 0.0 {
        return Ok(format_number_general(re, locale));
    }
    let imag_text = if im == 1.0 {
        suffix.to_string()
    } else if im == -1.0 {
        format!("-{suffix}")
    } else {
        format!("{}{}", format_number_general(im, locale), suffix)
    };
    if re == 0.0 {
        return Ok(imag_text);
    }
    if im > 0.0 {
        let positive = if im == 1.0 {
            format!("+{suffix}")
        } else {
            format!("+{}{}", format_number_general(im, locale), suffix)
        };
        Ok(format!("{}{}", format_number_general(re, locale), positive))
    } else {
        let negative = if im == -1.0 {
            format!("-{suffix}")
        } else {
            format!("{}{}", format_number_general(im, locale), suffix)
        };
        Ok(format!("{}{}", format_number_general(re, locale), negative))
    }
}

fn complex_result(value: Complex, ctx: &dyn FunctionContext) -> Result<Value, ExcelError> {
    if !value.is_finite() {
        return Err(ExcelError::Num);
    }
    let text = format_complex(value, ctx.locale())?;
    Ok(Value::Text(text))
}

fn complex_unary(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    func: fn(Complex) -> Result<Complex, ExcelError>,
) -> FunctionResult<Value> {
    let value = complex_arg(ctx, args, 0)?;
    let out = func(value).map_err(FunctionError::Excel)?;
    complex_result(out, ctx).map_err(FunctionError::Excel)
}

fn complex_binary(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    func: fn(Complex, Complex) -> Result<Complex, ExcelError>,
) -> FunctionResult<Value> {
    let left = complex_arg(ctx, args, 0)?;
    let right = complex_arg(ctx, args, 1)?;
    let out = func(left, right).map_err(FunctionError::Excel)?;
    complex_result(out, ctx).map_err(FunctionError::Excel)
}

pub(super) fn fn_complex(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let re = number_arg(ctx, args, 0)?;
    let im = number_arg(ctx, args, 1)?;
    let suffix = if is_missing_slot(args, 2) {
        "i".to_owned()
    } else {
        arg_text(ctx, args, 2)?
    };
    if suffix != "i" && suffix != "j" {
        return Err(ExcelError::Value.into());
    }
    let suffix_char = suffix.chars().next().unwrap_or('i');
    if !re.is_finite() || !im.is_finite() {
        return Err(ExcelError::Num.into());
    }
    let complex = Complex::new(re, im, suffix_char);
    let text = format_complex(complex, ctx.locale())?;
    Ok(Value::Text(text))
}

pub(super) fn im_abs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = complex_arg(ctx, args, 0)?;
    finite_value(value.re.hypot(value.im)).map_err(FunctionError::Excel)
}

pub(super) fn im_imaginary(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = complex_arg(ctx, args, 0)?;
    finite_value(value.im).map_err(FunctionError::Excel)
}

pub(super) fn im_real(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = complex_arg(ctx, args, 0)?;
    finite_value(value.re).map_err(FunctionError::Excel)
}

pub(super) fn im_argument(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = complex_arg(ctx, args, 0)?;
    if value.re == 0.0 && value.im == 0.0 {
        return Err(ExcelError::Div0.into());
    }
    finite_value(value.im.atan2(value.re)).map_err(FunctionError::Excel)
}

pub(super) fn im_conjugate(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    complex_unary(ctx, args, |value| {
        Ok(Complex::new(value.re, -value.im, value.suffix))
    })
}

pub(super) fn im_cos(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        Ok(Complex::new(
            z.re.cos() * z.im.cosh(),
            -z.re.sin() * z.im.sinh(),
            z.suffix,
        ))
    })
}

pub(super) fn im_cosh(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        Ok(Complex::new(
            z.re.cosh() * z.im.cos(),
            z.re.sinh() * z.im.sin(),
            z.suffix,
        ))
    })
}

pub(super) fn im_sin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        Ok(Complex::new(
            z.re.sin() * z.im.cosh(),
            z.re.cos() * z.im.sinh(),
            z.suffix,
        ))
    })
}

pub(super) fn im_sinh(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        Ok(Complex::new(
            z.re.sinh() * z.im.cos(),
            z.re.cosh() * z.im.sin(),
            z.suffix,
        ))
    })
}

pub(super) fn im_tan(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let sin = Complex::new(z.re.sin() * z.im.cosh(), z.re.cos() * z.im.sinh(), z.suffix);
        let cos = Complex::new(
            z.re.cos() * z.im.cosh(),
            -z.re.sin() * z.im.sinh(),
            z.suffix,
        );
        sin.div(cos)
    })
}

pub(super) fn im_cot(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let sin = Complex::new(z.re.sin() * z.im.cosh(), z.re.cos() * z.im.sinh(), z.suffix);
        let cos = Complex::new(
            z.re.cos() * z.im.cosh(),
            -z.re.sin() * z.im.sinh(),
            z.suffix,
        );
        cos.div(sin)
    })
}

pub(super) fn im_sec(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let cos = Complex::new(
            z.re.cos() * z.im.cosh(),
            -z.re.sin() * z.im.sinh(),
            z.suffix,
        );
        Complex::new(1.0, 0.0, z.suffix).div(cos)
    })
}

pub(super) fn im_csc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let sin = Complex::new(z.re.sin() * z.im.cosh(), z.re.cos() * z.im.sinh(), z.suffix);
        Complex::new(1.0, 0.0, z.suffix).div(sin)
    })
}

pub(super) fn im_sech(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let cosh = Complex::new(z.re.cosh() * z.im.cos(), z.re.sinh() * z.im.sin(), z.suffix);
        Complex::new(1.0, 0.0, z.suffix).div(cosh)
    })
}

pub(super) fn im_csch(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let sinh = Complex::new(z.re.sinh() * z.im.cos(), z.re.cosh() * z.im.sin(), z.suffix);
        Complex::new(1.0, 0.0, z.suffix).div(sinh)
    })
}

pub(super) fn im_exp(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let magnitude = z.re.exp();
        if !magnitude.is_finite() {
            return Err(ExcelError::Num);
        }
        Ok(Complex::new(
            magnitude * z.im.cos(),
            magnitude * z.im.sin(),
            z.suffix,
        ))
    })
}

fn complex_ln(z: Complex) -> Result<Complex, ExcelError> {
    let magnitude = z.re.hypot(z.im);
    if magnitude == 0.0 || !magnitude.is_finite() {
        return Err(ExcelError::Num);
    }
    Ok(Complex::new(magnitude.ln(), z.im.atan2(z.re), z.suffix))
}

pub(super) fn im_ln(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, complex_ln)
}

pub(super) fn im_log10(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let ln = complex_ln(z)?;
        Ok(ln.scale(1.0 / LN_10))
    })
}

pub(super) fn im_log2(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let ln = complex_ln(z)?;
        Ok(ln.scale(1.0 / LN_2))
    })
}

pub(super) fn im_sqrt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        if z.im == 0.0 {
            if z.re >= 0.0 {
                return Ok(Complex::new(z.re.sqrt(), 0.0, z.suffix));
            }
            return Ok(Complex::new(0.0, (-z.re).sqrt(), z.suffix));
        }
        let magnitude = z.re.hypot(z.im);
        if magnitude == 0.0 {
            return Ok(Complex::new(0.0, 0.0, z.suffix));
        }
        let sqrt_r = magnitude.sqrt();
        let half_angle = z.im.atan2(z.re) / 2.0;
        Ok(Complex::new(
            sqrt_r * half_angle.cos(),
            sqrt_r * half_angle.sin(),
            z.suffix,
        ))
    })
}

pub(super) fn im_div(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_binary(ctx, args, Complex::div)
}

pub(super) fn im_sub(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_binary(ctx, args, |left, right| Ok(left.sub(right)))
}

pub(super) fn im_power(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let base = complex_arg(ctx, args, 0)?;
    let exponent = complex_arg(ctx, args, 1)?;
    let out = (|| -> Result<Complex, ExcelError> {
        if exponent.im == 0.0 && exponent.re.fract() == 0.0 && exponent.re.abs() <= 1024.0 {
            let mut result = Complex::new(1.0, 0.0, base.suffix);
            let mut factor = base;
            let mut power = exponent.re.abs() as u32;
            while power > 0 {
                if power & 1 == 1 {
                    result = result.mul(factor);
                }
                power >>= 1;
                if power > 0 {
                    factor = factor.mul(factor);
                }
            }
            if exponent.re < 0.0 {
                Complex::new(1.0, 0.0, base.suffix).div(result)
            } else {
                Ok(result)
            }
        } else {
            if base.re == 0.0 && base.im == 0.0 {
                return Err(ExcelError::Num);
            }
            let ln = complex_ln(base)?;
            let product = ln.mul(exponent);
            let magnitude = product.re.exp();
            Ok(Complex::new(
                magnitude * product.im.cos(),
                magnitude * product.im.sin(),
                base.suffix,
            ))
        }
    })()
    .map_err(FunctionError::Excel)?;
    complex_result(out, ctx).map_err(FunctionError::Excel)
}

fn collect_complex_values(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Vec<Complex>> {
    let locale = ctx.locale().clone();
    let mut values = Vec::new();
    for index in 0..args.len() {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let array = ctx.reference_to_array(&reference)?;
                collect_complex_array(ctx, &array, &mut values, &locale)?;
            }
            Value::Array(array) => {
                collect_complex_array(ctx, &array, &mut values, &locale)?;
            }
            Value::Error(error) => return Err(error.into()),
            Value::Missing | Value::Empty => {}
            scalar => values.push(complex_from_scalar(&scalar, &locale)?),
        }
    }
    if values.is_empty() {
        return Err(ExcelError::Num.into());
    }
    Ok(values)
}

fn collect_complex_array(
    ctx: &mut dyn FunctionContext,
    array: &Array,
    values: &mut Vec<Complex>,
    locale: &Locale,
) -> FunctionResult<()> {
    for value in array.values() {
        ctx.consume_fuel(1)?;
        match value {
            Value::Error(error) => return Err((*error).into()),
            Value::Empty | Value::Missing => {}
            Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                return Err(ExcelError::Value.into());
            }
            other => values.push(complex_from_scalar(other, locale)?),
        }
    }
    Ok(())
}

fn complex_from_scalar(value: &Value, locale: &Locale) -> FunctionResult<Complex> {
    match value {
        Value::Error(error) => Err((*error).into()),
        Value::Number(number) => {
            if number.is_finite() {
                Ok(Complex::new(*number, 0.0, 'i'))
            } else {
                Err(ExcelError::Num.into())
            }
        }
        Value::Text(text) => complex_text_arg(text),
        Value::Empty | Value::Missing => Ok(Complex::new(0.0, 0.0, 'i')),
        Value::Bool(_) => {
            let text = coerce_to_text(value, locale)?;
            complex_text_arg(&text)
        }
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value.into()),
    }
}

pub(super) fn im_sum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = collect_complex_values(ctx, args)?;
    let suffix = values.first().map_or('i', |value| value.suffix);
    let mut total = Complex::new(0.0, 0.0, suffix);
    for value in values {
        total = total.add(value);
    }
    complex_result(total, ctx).map_err(FunctionError::Excel)
}

pub(super) fn im_product(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let values = collect_complex_values(ctx, args)?;
    let suffix = values.first().map_or('i', |value| value.suffix);
    let mut total = Complex::new(1.0, 0.0, suffix);
    for value in values {
        total = total.mul(value);
        if !total.is_finite() {
            return Err(ExcelError::Num.into());
        }
    }
    complex_result(total, ctx).map_err(FunctionError::Excel)
}
