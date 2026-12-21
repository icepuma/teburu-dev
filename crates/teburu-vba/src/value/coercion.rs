use super::{
    Decimal, Numeric, Rc, RefCell, UdtValue, Value, ValueError, VbaType, datetime, error_number,
    format_currency, format_f64_general, parse_numeric_string, rounded_to_i64,
};

impl Value {
    /// Converts to `Boolean`.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for incompatible values or `Null`.
    pub fn to_bool(&self) -> Result<bool, ValueError> {
        match self {
            Self::Empty | Self::Missing => Ok(false),
            Self::Null => Err(ValueError::invalid_null()),
            Self::Bool(value) => Ok(*value),
            Self::Byte(value) => Ok(*value != 0),
            Self::Integer(value) => Ok(*value != 0),
            Self::Long(value) => Ok(*value != 0),
            Self::LongLong(value) | Self::LongPtr(value) | Self::Currency(value) => Ok(*value != 0),
            Self::Single(value) => Ok(*value != 0.0),
            Self::Double(value) | Self::Date(value) => Ok(*value != 0.0),
            Self::Decimal(value) => Ok(value.coefficient != 0),
            Self::String(text) => {
                let trimmed = text.trim();
                if trimmed.eq_ignore_ascii_case("true") {
                    Ok(true)
                } else if trimmed.eq_ignore_ascii_case("false") {
                    Ok(false)
                } else {
                    let number = parse_numeric_string(trimmed)?;
                    Ok(number != 0.0)
                }
            }
            Self::Error(_) => Err(ValueError::type_mismatch(
                "error value cannot be converted to Boolean",
            )),
            Self::Object(None) => Err(ValueError::new(
                error_number::OBJECT_NOT_SET,
                "Object variable or With block variable not set",
            )),
            Self::Object(Some(_)) => Err(ValueError::type_mismatch(
                "object cannot be converted to Boolean",
            )),
            Self::Array(_) | Self::Udt(_) => Err(ValueError::type_mismatch(
                "array or UDT cannot be converted to Boolean",
            )),
        }
    }

    /// Converts to a floating-point number (`CDbl`-style value).
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] on type mismatch, `Null`, or overflow.
    pub fn to_f64(&self) -> Result<f64, ValueError> {
        match self {
            Self::Empty | Self::Missing => Ok(0.0),
            Self::Null => Err(ValueError::invalid_null()),
            Self::Bool(value) => Ok(if *value { -1.0 } else { 0.0 }),
            Self::Byte(value) => Ok(f64::from(*value)),
            Self::Integer(value) => Ok(f64::from(*value)),
            Self::Long(value) => Ok(f64::from(*value)),
            Self::LongLong(value) | Self::LongPtr(value) => Ok(*value as f64),
            Self::Single(value) => Ok(f64::from(*value)),
            Self::Double(value) | Self::Date(value) => Ok(*value),
            Self::Currency(value) => Ok(*value as f64 / 10_000.0),
            Self::Decimal(value) => Ok(value.to_f64()),
            Self::String(text) => parse_numeric_string(text.trim()),
            Self::Error(_) => Err(ValueError::type_mismatch(
                "error value cannot be used as a number",
            )),
            Self::Object(_) => Err(ValueError::type_mismatch(
                "object cannot be converted to a number",
            )),
            Self::Array(_) | Self::Udt(_) => Err(ValueError::type_mismatch(
                "array or UDT cannot be converted to a number",
            )),
        }
    }

    /// Converts to a VBA `String` (`CStr`-style) using deterministic formatting.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for `Null`, error values, and objects.
    pub fn to_vba_string(&self) -> Result<String, ValueError> {
        match self {
            Self::Empty | Self::Missing => Ok(String::new()),
            Self::Null => Err(ValueError::invalid_null()),
            Self::Bool(value) => Ok(if *value { "True" } else { "False" }.to_string()),
            Self::Byte(value) => Ok(value.to_string()),
            Self::Integer(value) => Ok(value.to_string()),
            Self::Long(value) => Ok(value.to_string()),
            Self::LongLong(value) | Self::LongPtr(value) => Ok(value.to_string()),
            Self::Single(value) => Ok(format_f64_general(f64::from(*value))),
            Self::Double(value) => Ok(format_f64_general(*value)),
            Self::Currency(value) => Ok(format_currency(*value)),
            Self::Decimal(value) => Ok(value.to_plain_string()),
            Self::Date(value) => {
                let parts = datetime::parts_from_serial(*value)
                    .ok_or_else(|| ValueError::invalid_call("date value out of range"))?;
                if (0.0..1.0).contains(value) {
                    Ok(format!(
                        "{:02}:{:02}:{:02}",
                        parts.hour, parts.minute, parts.second
                    ))
                } else {
                    Ok(datetime::format_parts_default(parts))
                }
            }
            Self::String(text) => Ok(text.clone()),
            Self::Error(number) => Ok(format!("Error {number}")),
            Self::Object(None) => Ok("Nothing".to_string()),
            Self::Object(Some(_)) => Err(ValueError::type_mismatch(
                "object has no default string conversion",
            )),
            Self::Array(_) | Self::Udt(_) => Err(ValueError::type_mismatch(
                "array or UDT cannot be converted to String",
            )),
        }
    }

    /// Rounds to an integer using banker's rounding and checks `min..=max`.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] on conversion failure or overflow.
    pub fn to_rounded_i64(&self, min: i128, max: i128) -> Result<i64, ValueError> {
        match self.exact_rounded(0)? {
            Some(value) if value < min || value > max => {
                Err(ValueError::overflow("integer conversion overflow"))
            }
            Some(value) => i64::try_from(value)
                .map_err(|_| ValueError::overflow("integer conversion overflow")),
            None => rounded_to_i64(self.to_f64()?, min, max),
        }
    }

    /// Scales an exact number by `10^digits` and applies banker's rounding.
    /// Returns `None` for values that need floating-point conversion.
    fn exact_rounded(&self, digits: u32) -> Result<Option<i128>, ValueError> {
        let decimal = match self {
            Self::Byte(value) => Decimal::new(i128::from(*value), 0),
            Self::Integer(value) => Decimal::new(i128::from(*value), 0),
            Self::Long(value) => Decimal::new(i128::from(*value), 0),
            Self::LongLong(value) | Self::LongPtr(value) => Decimal::new(i128::from(*value), 0),
            Self::Currency(value) => Decimal::new(i128::from(*value), 4),
            Self::Decimal(value) => value.validate()?,
            Self::String(text) => {
                parse_numeric_string(text)?;
                match Decimal::parse(text) {
                    Ok(value) => value,
                    Err(_) => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        let scale = u32::from(decimal.scale);
        if scale <= digits {
            return Ok(decimal.coefficient.checked_mul(10i128.pow(digits - scale)));
        }
        let unit = 10i128.pow(scale - digits);
        let quotient = decimal.coefficient.div_euclid(unit);
        let twice = 2 * decimal.coefficient.rem_euclid(unit);
        let up = twice > unit || (twice == unit && quotient % 2 != 0);
        Ok(Some(quotient + i128::from(up)))
    }

    /// Coerces this value to a declared [`VbaType`].
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] on conversion failure or overflow.
    pub fn coerce_to(&self, target: &VbaType) -> Result<Value, ValueError> {
        match target {
            VbaType::Variant => Ok(self.clone()),
            VbaType::Empty => Ok(Value::Empty),
            VbaType::Null => Ok(Value::Null),
            VbaType::Boolean => Ok(Value::Bool(self.to_bool()?)),
            VbaType::Byte => Ok(Value::Byte(self.to_rounded_i64(0, 255)? as u8)),
            VbaType::Integer => Ok(Value::Integer(
                self.to_rounded_i64(i128::from(i16::MIN), i128::from(i16::MAX))? as i16,
            )),
            VbaType::Long => Ok(Value::Long(
                self.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32,
            )),
            VbaType::LongLong => Ok(Value::LongLong(
                self.to_rounded_i64(i128::from(i64::MIN), i128::from(i64::MAX))?,
            )),
            VbaType::LongPtr => Ok(Value::LongPtr(
                self.to_rounded_i64(i128::from(i64::MIN), i128::from(i64::MAX))?,
            )),
            VbaType::Single => {
                let number = self.to_f64()?;
                let single = number as f32;
                if single.is_infinite() && number.is_finite() {
                    return Err(ValueError::overflow("Single overflow"));
                }
                Ok(Value::Single(single))
            }
            VbaType::Double => Ok(Value::Double(self.to_f64()?)),
            VbaType::Currency => {
                let scaled = match self.exact_rounded(4)? {
                    Some(value) => i64::try_from(value).ok(),
                    None => rounded_to_i64(
                        self.to_f64()? * 10_000.0,
                        i128::from(i64::MIN),
                        i128::from(i64::MAX),
                    )
                    .ok(),
                };
                scaled
                    .map(Value::Currency)
                    .ok_or_else(|| ValueError::overflow("Currency overflow"))
            }
            VbaType::Decimal => {
                let decimal = match self {
                    Self::Decimal(value) => *value,
                    Self::String(text) => Decimal::parse(text)?,
                    Self::Empty | Self::Missing => Decimal::new(0, 0),
                    Self::Null => return Err(ValueError::invalid_null()),
                    Self::Bool(value) => Decimal::new(if *value { -1 } else { 0 }, 0),
                    Self::Byte(value) => Decimal::new(i128::from(*value), 0),
                    Self::Integer(value) => Decimal::new(i128::from(*value), 0),
                    Self::Long(value) => Decimal::new(i128::from(*value), 0),
                    Self::LongLong(value) | Self::LongPtr(value) => {
                        Decimal::new(i128::from(*value), 0)
                    }
                    Self::Currency(value) => Decimal::new(i128::from(*value), 4),
                    Self::Single(value) => Decimal::parse(&format!("{}", *value as f64))?,
                    Self::Double(value) | Self::Date(value) => Decimal::parse(&format!("{value}"))?,
                    Self::Error(_) => {
                        return Err(ValueError::type_mismatch(
                            "error value cannot be converted to Decimal",
                        ));
                    }
                    Self::Object(_) | Self::Array(_) | Self::Udt(_) => {
                        return Err(ValueError::type_mismatch(
                            "value cannot be converted to Decimal",
                        ));
                    }
                };
                Ok(Value::Decimal(decimal))
            }
            VbaType::Date => match self {
                Self::Date(value) => Ok(Value::Date(*value)),
                Self::String(text) => datetime::parse_date_text(text)
                    .map(Value::Date)
                    .ok_or_else(|| ValueError::type_mismatch("invalid date string")),
                Self::Null => Err(ValueError::invalid_null()),
                Self::Empty | Self::Missing => Ok(Value::Date(0.0)),
                Self::Error(_) => Err(ValueError::type_mismatch(
                    "error value cannot be converted to Date",
                )),
                _ => Ok(Value::Date(self.to_f64()?)),
            },
            VbaType::String => Ok(Value::String(self.to_vba_string()?)),
            VbaType::Object => match self {
                Self::Object(reference) => Ok(Value::Object(reference.clone())),
                Self::Null => Ok(Value::Object(None)),
                _ => Err(ValueError::type_mismatch(
                    "only object values can be assigned to an Object variable",
                )),
            },
            VbaType::UserDefined(name) => match self {
                Self::Udt(udt) if udt.borrow().type_name.eq_ignore_ascii_case(name) => {
                    Ok(self.clone())
                }
                Self::Empty | Self::Missing => {
                    Ok(Value::Udt(Rc::new(RefCell::new(UdtValue::empty(name)))))
                }
                _ => Err(ValueError::type_mismatch(format!(
                    "cannot convert value to UDT '{name}'"
                ))),
            },
            VbaType::Array(_) => match self {
                Self::Array(_) | Self::Empty => Ok(self.clone()),
                _ => Err(ValueError::type_mismatch("value is not an array")),
            },
        }
    }

    /// Returns the numeric representation used by arithmetic operators.
    pub(crate) fn as_numeric(&self) -> Result<Numeric, ValueError> {
        Ok(match self {
            Self::Empty | Self::Missing => Numeric::Integer(0),
            Self::Null => return Err(ValueError::invalid_null()),
            Self::Bool(value) => Numeric::Bool(*value),
            Self::Byte(value) => Numeric::Byte(*value),
            Self::Integer(value) => Numeric::Integer(*value),
            Self::Long(value) => Numeric::Long(*value),
            Self::LongLong(value) | Self::LongPtr(value) => Numeric::LongLong(*value),
            Self::Single(value) => Numeric::Single(*value),
            Self::Double(value) | Self::Date(value) => Numeric::Double(*value),
            Self::Currency(value) => Numeric::Currency(*value),
            Self::Decimal(value) => Numeric::Decimal(*value),
            Self::String(text) => {
                let parsed = parse_numeric_string(text.trim())?;
                if text.contains(['.', 'e', 'E']) {
                    Numeric::Double(parsed)
                } else if parsed >= i64::MIN as f64
                    && parsed <= i64::MAX as f64
                    && parsed.fract() == 0.0
                {
                    let value = parsed as i64;
                    if i32::try_from(value).is_ok() {
                        Numeric::Long(value as i32)
                    } else {
                        Numeric::LongLong(value)
                    }
                } else {
                    Numeric::Double(parsed)
                }
            }
            Self::Error(_) => {
                return Err(ValueError::type_mismatch(
                    "error value cannot be used in arithmetic",
                ));
            }
            Self::Object(_) | Self::Array(_) | Self::Udt(_) => {
                return Err(ValueError::type_mismatch("value is not numeric"));
            }
        })
    }
}
