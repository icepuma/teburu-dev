//! VBA value and type model: scalars, `Variant`, arrays, UDTs, objects, and
//! deterministic coercion/operator semantics.
//!
//! # Documented semantics and limitations
//!
//! - Integer families (`Byte`, `Integer`, `Long`, `LongLong`, `LongPtr`) use
//!   checked arithmetic at the promoted result type and raise VBA runtime error
//!   6 (Overflow) instead of wrapping.
//! - Conversions to integer types use banker's rounding (`round_ties_even`).
//! - `Single` arithmetic is performed in `f32`; `Double` in `f64`; `/` and `^`
//!   normally produce `Double`. `Currency` stores four fixed decimal places in an
//!   `i64`. Decimal addition, subtraction, multiplication and division with
//!   Decimal, integer and Currency operands use checked base-10 arithmetic.
//!   Intermediates exceeding i128 return overflow. Mixed floats use f64.
//! - `Date` is an OLE Automation-style day count with epoch 1899-12-30 and
//!   civil range 0100-01-01..9999-12-31 (pure deterministic Gregorian rules).
//! - `Option Compare Text` uses Unicode lowercase comparison; `Binary` uses
//!   UTF-8/scalar-order comparison. Locale-sensitive collation is not ambient
//!   and is intentionally deterministic.
//! - `CVErr` values are `Value::Error`; using an error value in arithmetic or
//!   non-error conversions raises a type-mismatch error while `IsError`,
//!   `TypeName`, `VarType`, `CVar`, and comparison to another error value keep
//!   it as data.
//! - Unverified VBA parity corners (mixed-type promotion, `Like` details,
//!   string-number comparisons, date display text) are documented in the
//!   crate README/module docs and covered by synthetic tests.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use crate::ast::{BinaryOp, UnaryOp};
use crate::datetime;
use crate::module::OptionCompare;

/// Standard VBA runtime error numbers used by the value layer.
pub mod error_number {
    /// Invalid procedure call or argument.
    pub const INVALID_CALL: i32 = 5;
    /// Overflow.
    pub const OVERFLOW: i32 = 6;
    /// Out of memory / resource limit.
    pub const OUT_OF_MEMORY: i32 = 7;
    /// Subscript out of range.
    pub const SUBSCRIPT_OUT_OF_RANGE: i32 = 9;
    /// Division by zero.
    pub const DIVISION_BY_ZERO: i32 = 11;
    /// Type mismatch.
    pub const TYPE_MISMATCH: i32 = 13;
    /// Resume without error.
    pub const RESUME_WITHOUT_ERROR: i32 = 20;
    /// Out of stack space.
    pub const OUT_OF_STACK: i32 = 28;
    /// Sub or Function not defined.
    pub const SUB_OR_FUNCTION_NOT_DEFINED: i32 = 35;
    /// Return without GoSub.
    pub const RETURN_WITHOUT_GOSUB: i32 = 3;
    /// Invalid use of Null.
    pub const INVALID_USE_OF_NULL: i32 = 94;
    /// Invalid pattern string.
    pub const INVALID_PATTERN: i32 = 93;
    /// Object variable or With block variable not set.
    pub const OBJECT_NOT_SET: i32 = 91;
    /// For loop not initialized.
    pub const FOR_NOT_INITIALIZED: i32 = 92;
    /// Object required.
    pub const OBJECT_REQUIRED: i32 = 424;
    /// Object doesn't support this property or method.
    pub const OBJECT_UNSUPPORTED: i32 = 438;
    /// Named argument not found.
    pub const NAMED_ARGUMENT_NOT_FOUND: i32 = 448;
    /// Argument not optional.
    pub const ARGUMENT_NOT_OPTIONAL: i32 = 449;
    /// Wrong number of arguments or invalid property assignment.
    pub const WRONG_ARGUMENT_COUNT: i32 = 450;
    /// This key is already associated with an element of this collection.
    pub const COLLECTION_KEY_EXISTS: i32 = 457;
}

/// Standard VBA error description text.
#[must_use]
pub fn vba_error_description(number: i32) -> String {
    match number {
        error_number::RETURN_WITHOUT_GOSUB => "Return without GoSub".to_string(),
        error_number::INVALID_CALL => "Invalid procedure call or argument".to_string(),
        error_number::OVERFLOW => "Overflow".to_string(),
        error_number::OUT_OF_MEMORY => "Out of memory".to_string(),
        error_number::SUBSCRIPT_OUT_OF_RANGE => "Subscript out of range".to_string(),
        error_number::DIVISION_BY_ZERO => "Division by zero".to_string(),
        error_number::TYPE_MISMATCH => "Type mismatch".to_string(),
        error_number::RESUME_WITHOUT_ERROR => "Resume without error".to_string(),
        error_number::OUT_OF_STACK => "Out of stack space".to_string(),
        error_number::SUB_OR_FUNCTION_NOT_DEFINED => "Sub or Function not defined".to_string(),
        error_number::INVALID_PATTERN => "Invalid pattern string".to_string(),
        error_number::OBJECT_NOT_SET => {
            "Object variable or With block variable not set".to_string()
        }
        error_number::FOR_NOT_INITIALIZED => "For loop not initialized".to_string(),
        error_number::INVALID_USE_OF_NULL => "Invalid use of Null".to_string(),
        error_number::OBJECT_REQUIRED => "Object required".to_string(),
        error_number::OBJECT_UNSUPPORTED => {
            "Object doesn't support this property or method".to_string()
        }
        error_number::NAMED_ARGUMENT_NOT_FOUND => "Named argument not found".to_string(),
        error_number::ARGUMENT_NOT_OPTIONAL => "Argument not optional".to_string(),
        error_number::WRONG_ARGUMENT_COUNT => {
            "Wrong number of arguments or invalid property assignment".to_string()
        }
        error_number::COLLECTION_KEY_EXISTS => {
            "This key is already associated with an element of this collection".to_string()
        }
        2007 => "#DIV/0!".to_string(),
        2015 => "#VALUE!".to_string(),
        2023 => "#REF!".to_string(),
        2029 => "#NAME?".to_string(),
        2036 => "#NUM!".to_string(),
        2042 => "#N/A".to_string(),
        2045 => "#GETTING_DATA".to_string(),
        _ => "Application-defined or object-defined error".to_string(),
    }
}

/// Typed value-layer conversion/operator failure carrying a VBA error number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueError {
    /// VBA error number (see [`error_number`]).
    pub number: i32,
    /// Deterministic human-readable description.
    pub message: String,
}

impl ValueError {
    /// Constructs a value error with explicit number and description.
    #[must_use]
    pub fn new(number: i32, message: impl Into<String>) -> Self {
        Self {
            number,
            message: message.into(),
        }
    }

    /// Invalid procedure call or argument (error 5).
    #[must_use]
    pub fn invalid_call(message: impl Into<String>) -> Self {
        Self::new(error_number::INVALID_CALL, message)
    }

    /// Overflow (error 6).
    #[must_use]
    pub fn overflow(message: impl Into<String>) -> Self {
        Self::new(error_number::OVERFLOW, message)
    }

    /// Type mismatch (error 13).
    #[must_use]
    pub fn type_mismatch(message: impl Into<String>) -> Self {
        Self::new(error_number::TYPE_MISMATCH, message)
    }

    /// Division by zero (error 11).
    #[must_use]
    pub fn division_by_zero() -> Self {
        Self::new(error_number::DIVISION_BY_ZERO, "Division by zero")
    }

    /// Subscript out of range (error 9).
    #[must_use]
    pub fn subscript(message: impl Into<String>) -> Self {
        Self::new(error_number::SUBSCRIPT_OUT_OF_RANGE, message)
    }

    /// Invalid use of Null (error 94).
    #[must_use]
    pub fn invalid_null() -> Self {
        Self::new(error_number::INVALID_USE_OF_NULL, "Invalid use of Null")
    }

    /// Invalid pattern string (error 93).
    #[must_use]
    pub fn invalid_pattern(message: impl Into<String>) -> Self {
        Self::new(error_number::INVALID_PATTERN, message)
    }
}

impl fmt::Display for ValueError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "error {}: {}", self.number, self.message)
    }
}

impl std::error::Error for ValueError {}

/// Basic base-10 decimal value: `coefficient * 10^-scale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Decimal {
    /// Signed integer coefficient.
    pub coefficient: i128,
    /// Number of fractional decimal digits.
    pub scale: u8,
}

fn decimal_overflow() -> ValueError {
    ValueError::overflow("Decimal overflow")
}

impl Decimal {
    const MAX: i128 = (1_i128 << 96) - 1;

    fn validate(self) -> Result<Self, ValueError> {
        if self.coefficient.unsigned_abs() > Self::MAX as u128 || self.scale > 28 {
            return Err(decimal_overflow());
        }
        Ok(self)
    }

    fn align(self, scale: u8) -> Result<i128, ValueError> {
        let power = 10_i128.pow(u32::from(scale - self.scale));
        self.coefficient
            .checked_mul(power)
            .ok_or_else(decimal_overflow)
    }

    fn calculate(self, rhs: Self, op: &ArithmeticOp) -> Result<Self, ValueError> {
        let (raw, scale) = match op {
            ArithmeticOp::Add | ArithmeticOp::Sub => {
                let scale = self.scale.max(rhs.scale);
                let a = self.align(scale)?;
                let b = rhs.align(scale)?;
                (
                    if matches!(op, ArithmeticOp::Add) {
                        a.checked_add(b)
                    } else {
                        a.checked_sub(b)
                    },
                    scale,
                )
            }
            ArithmeticOp::Mul => (
                self.coefficient.checked_mul(rhs.coefficient),
                self.scale + rhs.scale,
            ),
            ArithmeticOp::Div => return self.divide(rhs),
            _ => return Err(ValueError::invalid_call("Invalid Decimal operation")),
        };
        let raw = raw.ok_or_else(decimal_overflow)?;
        // Round once from the original coefficient, even if several digits must go.
        for drop in scale.saturating_sub(28)..=scale {
            let Some(divisor) = 10_i128.checked_pow(u32::from(drop)) else {
                return Ok(Self::new(0, 0));
            };
            let rounded = divide_round_ties_even(raw, divisor);
            if rounded.unsigned_abs() <= Self::MAX as u128 {
                return Ok(Self::new(rounded, scale - drop));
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

    fn compare(self, rhs: Self) -> std::cmp::Ordering {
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

/// VBA type tag used for declarations, coercion, and type info.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum VbaType {
    /// `Empty` (uninitialized Variant).
    Empty,
    /// `Null`.
    Null,
    /// `Boolean`.
    Boolean,
    /// `Byte` (0..255).
    Byte,
    /// 16-bit `Integer`.
    Integer,
    /// 32-bit `Long`.
    Long,
    /// 64-bit `LongLong`.
    LongLong,
    /// `LongPtr` (64-bit in this slice).
    LongPtr,
    /// IEEE-754 `Single`.
    Single,
    /// IEEE-754 `Double`.
    Double,
    /// Fixed-point `Currency` (4 decimal places).
    Currency,
    /// Base-10 `Decimal`.
    Decimal,
    /// `Date` serial.
    Date,
    /// Unicode `String`.
    String,
    /// `Variant` (no coercion).
    Variant,
    /// Object reference.
    Object,
    /// User-defined `Type`.
    UserDefined(String),
    /// Array type descriptor.
    Array(Box<VbaType>),
}

impl VbaType {
    /// Resolves a VBA type name and optional suffix to a [`VbaType`].
    #[must_use]
    pub fn from_name(name: &str, suffix: Option<char>) -> Option<Self> {
        if let Some(suffix) = suffix {
            return Self::from_suffix(suffix);
        }
        let lower = name.to_ascii_lowercase();
        Some(match lower.as_str() {
            "variant" => Self::Variant,
            "empty" => Self::Empty,
            "null" => Self::Null,
            "boolean" | "bool" => Self::Boolean,
            "byte" => Self::Byte,
            "integer" => Self::Integer,
            "long" => Self::Long,
            "longlong" => Self::LongLong,
            "longptr" => Self::LongPtr,
            "single" => Self::Single,
            "double" => Self::Double,
            "currency" => Self::Currency,
            "decimal" => Self::Decimal,
            "date" => Self::Date,
            "string" => Self::String,
            "object" => Self::Object,
            _ => Self::UserDefined(name.to_string()),
        })
    }

    /// Resolves a type-declaration suffix character to a [`VbaType`].
    #[must_use]
    pub fn from_suffix(suffix: char) -> Option<Self> {
        Some(match suffix {
            '%' => Self::Integer,
            '&' => Self::Long,
            '!' => Self::Single,
            '#' => Self::Double,
            '@' => Self::Currency,
            '$' => Self::String,
            _ => return None,
        })
    }

    /// VBA `TypeName` text for this declared type.
    #[must_use]
    pub fn type_name(&self) -> String {
        match self {
            Self::Empty => "Empty".to_string(),
            Self::Null => "Null".to_string(),
            Self::Boolean => "Boolean".to_string(),
            Self::Byte => "Byte".to_string(),
            Self::Integer => "Integer".to_string(),
            Self::Long => "Long".to_string(),
            Self::LongLong => "LongLong".to_string(),
            Self::LongPtr => "LongPtr".to_string(),
            Self::Single => "Single".to_string(),
            Self::Double => "Double".to_string(),
            Self::Currency => "Currency".to_string(),
            Self::Decimal => "Decimal".to_string(),
            Self::Date => "Date".to_string(),
            Self::String => "String".to_string(),
            Self::Variant => "Variant".to_string(),
            Self::Object => "Object".to_string(),
            Self::UserDefined(name) => name.clone(),
            Self::Array(inner) => format!("{}()", inner.type_name()),
        }
    }

    /// VBA `VarType` code for this type.
    #[must_use]
    pub fn var_type(&self) -> i32 {
        match self {
            Self::Empty => 0,
            Self::Null => 1,
            Self::Integer => 2,
            Self::Long => 3,
            Self::Single => 4,
            Self::Double => 5,
            Self::Currency => 6,
            Self::Date => 7,
            Self::String => 8,
            Self::Object => 9,
            Self::UserDefined(_) => 36,
            Self::Boolean => 11,
            Self::Variant => 12,
            Self::Decimal => 14,
            Self::Byte => 17,
            Self::LongLong | Self::LongPtr => 20,
            Self::Array(inner) => 0x2000 | inner.var_type(),
        }
    }

    /// Default value used to initialize a variable of this declared type.
    #[must_use]
    pub fn default_value(&self) -> Value {
        match self {
            Self::Boolean => Value::Bool(false),
            Self::Byte => Value::Byte(0),
            Self::Integer => Value::Integer(0),
            Self::Long => Value::Long(0),
            Self::LongLong => Value::LongLong(0),
            Self::LongPtr => Value::LongPtr(0),
            Self::Single => Value::Single(0.0),
            Self::Double => Value::Double(0.0),
            Self::Currency => Value::Currency(0),
            Self::Decimal => Value::Decimal(Decimal::new(0, 0)),
            Self::Date => Value::Date(0.0),
            Self::String => Value::String(String::new()),
            Self::Object => Value::Object(None),
            Self::UserDefined(name) => Value::Udt(Rc::new(RefCell::new(UdtValue::empty(name)))),
            Self::Empty | Self::Null | Self::Variant | Self::Array(_) => Value::Empty,
        }
    }

    /// Whether this type is numeric for arithmetic promotion.
    #[must_use]
    pub const fn is_numeric(&self) -> bool {
        matches!(
            self,
            Self::Byte
                | Self::Integer
                | Self::Long
                | Self::LongLong
                | Self::LongPtr
                | Self::Single
                | Self::Double
                | Self::Currency
                | Self::Decimal
        )
    }
}

/// Heap object reference discriminator.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ObjectRef {
    /// User class module instance index in the interpreter object heap.
    Class(usize),
    /// Built-in `Collection` object index in the interpreter object heap.
    Collection(usize),
    /// Unsupported host/application object placeholder name.
    Host(String),
    /// Object-model host object slot managed by the interpreter.
    HostObject(usize),
    /// The intrinsic `Err` object.
    Err,
}

impl ObjectRef {
    /// Returns a stable descriptive name for diagnostics.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Class(index) => format!("class object #{index}"),
            Self::Collection(index) => format!("Collection #{index}"),
            Self::Host(name) => format!("host object '{name}'"),
            Self::HostObject(index) => format!("host object #{index}"),
            Self::Err => "Err object".to_string(),
        }
    }
}

/// Array dimension bounds (inclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArrayDim {
    /// Lower bound.
    pub lower: i32,
    /// Upper bound (may be less than `lower` for an allocated empty array).
    pub upper: i32,
}

impl ArrayDim {
    /// Number of elements in this dimension (0 for an empty range).
    #[must_use]
    pub fn len(&self) -> usize {
        if self.upper < self.lower {
            0
        } else {
            usize::try_from(i64::from(self.upper) - i64::from(self.lower) + 1).unwrap_or(0)
        }
    }

    /// Whether the dimension has no elements.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.upper < self.lower
    }
}

/// VBA array value (fixed or dynamic, one or more dimensions).
#[derive(Debug, Clone, PartialEq)]
pub struct VbaArray {
    /// Bounds per dimension; empty means an unallocated dynamic array.
    pub dims: Vec<ArrayDim>,
    /// Row-major flattened elements.
    pub elements: Vec<Value>,
    /// Declared element type (`Variant` for generic arrays).
    pub base_type: VbaType,
}

impl VbaArray {
    /// Creates an unallocated dynamic array.
    #[must_use]
    pub fn unallocated(base_type: VbaType) -> Self {
        Self {
            dims: Vec::new(),
            elements: Vec::new(),
            base_type,
        }
    }

    /// Creates an allocated array from explicit inclusive bounds.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] when a dimension is inverted (`upper < lower`)
    /// or the element product is not representable.
    pub fn new(bounds: Vec<ArrayDim>, base_type: VbaType) -> Result<Self, ValueError> {
        if bounds.is_empty() {
            return Ok(Self::unallocated(base_type));
        }
        let mut total: usize = 1;
        for (index, dim) in bounds.iter().enumerate() {
            if dim.upper < dim.lower {
                return Err(ValueError::subscript(format!(
                    "invalid array bounds for dimension {}: {} To {}",
                    index + 1,
                    dim.lower,
                    dim.upper
                )));
            }
            let length = dim.len();
            total = total
                .checked_mul(length)
                .ok_or_else(|| ValueError::subscript("array size overflow"))?;
        }
        let default = base_type.default_value();
        let elements = vec![default; total];
        Ok(Self {
            dims: bounds,
            elements,
            base_type,
        })
    }

    /// Creates a 0-based array from elements (used by `Array(...)` and
    /// `ParamArray`).
    #[must_use]
    pub fn from_elements(elements: Vec<Value>, base_type: VbaType) -> Self {
        let upper = i32::try_from(elements.len())
            .ok()
            .map_or(i32::MAX, |len| len - 1);
        Self {
            dims: vec![ArrayDim { lower: 0, upper }],
            elements,
            base_type,
        }
    }

    /// Whether this array has allocated bounds.
    #[must_use]
    pub fn is_allocated(&self) -> bool {
        !self.dims.is_empty()
    }

    /// Number of cells currently allocated.
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.elements.len()
    }

    /// Rank (number of dimensions); 0 for unallocated dynamic arrays.
    #[must_use]
    pub fn rank(&self) -> usize {
        self.dims.len()
    }

    /// Lower bound for a 1-based dimension index.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for an invalid dimension or unallocated array.
    pub fn lower_bound(&self, dimension: usize) -> Result<i32, ValueError> {
        if dimension == 0 || dimension > self.dims.len() {
            return Err(ValueError::subscript(format!(
                "array dimension {dimension} is out of range"
            )));
        }
        Ok(self.dims[dimension - 1].lower)
    }

    /// Upper bound for a 1-based dimension index.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for an invalid dimension or unallocated array.
    pub fn upper_bound(&self, dimension: usize) -> Result<i32, ValueError> {
        if dimension == 0 || dimension > self.dims.len() {
            return Err(ValueError::subscript(format!(
                "array dimension {dimension} is out of range"
            )));
        }
        Ok(self.dims[dimension - 1].upper)
    }

    /// Computes the flattened offset for 1-based indices.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for rank mismatch or out-of-range subscripts.
    pub fn offset(&self, indices: &[i32]) -> Result<usize, ValueError> {
        if self.dims.is_empty() {
            return Err(ValueError::subscript("array is not allocated"));
        }
        if indices.len() != self.dims.len() {
            return Err(ValueError::subscript(format!(
                "expected {} subscripts, found {}",
                self.dims.len(),
                indices.len()
            )));
        }
        let mut offset = 0usize;
        for (index, dim) in indices.iter().zip(&self.dims) {
            if *index < dim.lower || *index > dim.upper {
                return Err(ValueError::subscript(format!(
                    "subscript {index} is out of range {}..={}",
                    dim.lower, dim.upper
                )));
            }
            let extent = usize::try_from(i64::from(dim.upper) - i64::from(dim.lower) + 1)
                .map_err(|_| ValueError::subscript("array extent overflow"))?;
            let relative = usize::try_from(i64::from(*index) - i64::from(dim.lower))
                .map_err(|_| ValueError::subscript("array offset overflow"))?;
            offset = offset
                .checked_mul(extent)
                .and_then(|value| value.checked_add(relative))
                .ok_or_else(|| ValueError::subscript("array offset overflow"))?;
        }
        Ok(offset)
    }

    /// Reads an element by 1-based-like indices.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for invalid indices.
    pub fn get(&self, indices: &[i32]) -> Result<Value, ValueError> {
        let offset = self.offset(indices)?;
        self.elements
            .get(offset)
            .cloned()
            .ok_or_else(|| ValueError::subscript("array element out of range"))
    }

    /// Writes an element by indices without type coercion.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for invalid indices.
    pub fn set_raw(&mut self, indices: &[i32], value: Value) -> Result<(), ValueError> {
        let offset = self.offset(indices)?;
        let slot = self
            .elements
            .get_mut(offset)
            .ok_or_else(|| ValueError::subscript("array element out of range"))?;
        *slot = value;
        Ok(())
    }

    /// Writes an element applying the array's declared element type coercion.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for invalid indices or failed coercion.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "public API accepts owned Value for ergonomic callers"
    )]
    pub fn set(&mut self, indices: &[i32], value: Value) -> Result<(), ValueError> {
        let converted = value.coerce_to(&self.base_type)?;
        self.set_raw(indices, converted)
    }

    /// Resizes a dynamic array using `ReDim`/`ReDim Preserve` rules.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] if the array is fixed (`fixed == true`), ranks
    /// differ, non-last dimensions change under `Preserve`, or bounds are
    /// invalid.
    pub fn redim(
        &mut self,
        new_bounds: Vec<ArrayDim>,
        preserve: bool,
        fixed: bool,
    ) -> Result<(), ValueError> {
        if fixed {
            return Err(ValueError::new(
                10,
                "This array is fixed or temporarily locked",
            ));
        }
        if new_bounds.is_empty() {
            return Err(ValueError::subscript(
                "ReDim requires at least one dimension",
            ));
        }
        for (index, dim) in new_bounds.iter().enumerate() {
            if dim.upper < dim.lower {
                return Err(ValueError::subscript(format!(
                    "invalid ReDim bounds in dimension {}: {} To {}",
                    index + 1,
                    dim.lower,
                    dim.upper
                )));
            }
        }
        if preserve && self.is_allocated() {
            if self.dims.len() != new_bounds.len() {
                return Err(ValueError::subscript(
                    "ReDim Preserve cannot change the number of dimensions",
                ));
            }
            for (index, (old, new)) in self.dims.iter().zip(&new_bounds).enumerate() {
                if index + 1 != new_bounds.len() && old.len() != new.len() {
                    return Err(ValueError::subscript(
                        "ReDim Preserve can only resize the last dimension",
                    ));
                }
                if index + 1 != new_bounds.len()
                    && (old.lower != new.lower || old.upper != new.upper)
                {
                    return Err(ValueError::subscript(
                        "ReDim Preserve cannot change non-last dimensions",
                    ));
                }
            }
            let new_array = Self::new(new_bounds.clone(), self.base_type.clone())?;
            let old_last = self.dims.last().copied().unwrap_or(ArrayDim {
                lower: 0,
                upper: -1,
            });
            let new_last = new_bounds.last().copied().unwrap_or(old_last);
            let prefix_count: usize = self.dims[..self.dims.len() - 1]
                .iter()
                .map(ArrayDim::len)
                .product();
            let old_last_len = old_last.len();
            let new_last_len = new_last.len();
            let mut merged = new_array;
            for prefix in 0..prefix_count {
                for new_index in 0..new_last_len {
                    let new_global = new_last.lower + new_index as i32;
                    if new_global >= old_last.lower && new_global <= old_last.upper {
                        let old_index = (new_global - old_last.lower) as usize;
                        let old_offset = prefix * old_last_len + old_index;
                        let new_offset = prefix * new_last_len + new_index;
                        if let Some(value) = self.elements.get(old_offset) {
                            merged.elements[new_offset] = value.clone();
                        }
                    }
                }
            }
            *self = merged;
        } else {
            let replacement = Self::new(new_bounds, self.base_type.clone())?;
            *self = replacement;
        }
        Ok(())
    }

    /// Resets the array to its default state (`Erase`).
    pub fn erase(&mut self, fixed: bool) {
        if fixed && self.is_allocated() {
            let default = self.base_type.default_value();
            for element in &mut self.elements {
                *element = default.clone();
            }
        } else if fixed {
            // Fixed array that was never initialized: leave as unallocated.
        } else {
            self.dims.clear();
            self.elements.clear();
        }
    }
}

/// One field in a UDT value.
#[derive(Debug, Clone, PartialEq)]
pub struct UdtFieldValue {
    /// Declared field name (original spelling).
    pub name: String,
    /// Declared field type.
    pub field_type: VbaType,
    /// Current field value.
    pub value: Value,
}

/// User-defined `Type` value instance.
#[derive(Debug, Clone, PartialEq)]
pub struct UdtValue {
    /// UDT type name.
    pub type_name: String,
    /// Fields keyed by ASCII-lowercase name with original spelling and type.
    pub fields: BTreeMap<String, UdtFieldValue>,
}

impl UdtValue {
    /// Creates an empty UDT value with no fields initialized.
    #[must_use]
    pub fn empty(type_name: &str) -> Self {
        Self {
            type_name: type_name.to_string(),
            fields: BTreeMap::new(),
        }
    }

    /// Looks up a field by case-insensitive name.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&UdtFieldValue> {
        self.fields.get(&name.to_ascii_lowercase())
    }

    /// Looks up a mutable field by case-insensitive name.
    #[must_use]
    pub fn field_mut(&mut self, name: &str) -> Option<&mut UdtFieldValue> {
        self.fields.get_mut(&name.to_ascii_lowercase())
    }
}

/// Runtime VBA value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Uninitialized `Variant` (`Empty`).
    Empty,
    /// Database-style `Null`.
    Null,
    /// Internal marker for a missing optional argument (`IsMissing`).
    Missing,
    /// `Boolean`.
    Bool(bool),
    /// `Byte`.
    Byte(u8),
    /// 16-bit `Integer`.
    Integer(i16),
    /// 32-bit `Long`.
    Long(i32),
    /// 64-bit `LongLong`.
    LongLong(i64),
    /// `LongPtr` (64-bit representation).
    LongPtr(i64),
    /// `Single`.
    Single(f32),
    /// `Double`.
    Double(f64),
    /// `Currency` scaled by 10,000.
    Currency(i64),
    /// `Decimal`.
    Decimal(Decimal),
    /// `Date` serial (days since 1899-12-30).
    Date(f64),
    /// Unicode `String`.
    String(String),
    /// `CVErr` error value carrying a VBA/Excel error number.
    Error(i32),
    /// Object reference; `None` is `Nothing`.
    Object(Option<ObjectRef>),
    /// Array value (shared handle; copied on `Let` assignment).
    Array(Rc<RefCell<VbaArray>>),
    /// UDT value (shared handle; copied on `Let` assignment).
    Udt(Rc<RefCell<UdtValue>>),
}

impl Value {
    /// VBA `TypeName` for non-heap-dependent cases. Class instances and
    /// collections are resolved by the interpreter to include their names.
    #[must_use]
    pub fn type_name(&self) -> String {
        match self {
            Self::Empty | Self::Missing => "Empty".to_string(),
            Self::Null => "Null".to_string(),
            Self::Bool(_) => "Boolean".to_string(),
            Self::Byte(_) => "Byte".to_string(),
            Self::Integer(_) => "Integer".to_string(),
            Self::Long(_) => "Long".to_string(),
            Self::LongLong(_) => "LongLong".to_string(),
            Self::LongPtr(_) => "LongPtr".to_string(),
            Self::Single(_) => "Single".to_string(),
            Self::Double(_) => "Double".to_string(),
            Self::Currency(_) => "Currency".to_string(),
            Self::Decimal(_) => "Decimal".to_string(),
            Self::Date(_) => "Date".to_string(),
            Self::String(_) => "String".to_string(),
            Self::Error(_) => "Error".to_string(),
            Self::Object(None) => "Nothing".to_string(),
            Self::Object(Some(ObjectRef::Class(_))) => "Object".to_string(),
            Self::Object(Some(ObjectRef::Collection(_))) => "Collection".to_string(),
            Self::Object(Some(ObjectRef::Host(_) | ObjectRef::HostObject(_))) => {
                "Object".to_string()
            }
            Self::Object(Some(ObjectRef::Err)) => "ErrObject".to_string(),
            Self::Array(array) => {
                format!("{}()", array.borrow().base_type.type_name())
            }
            Self::Udt(udt) => udt.borrow().type_name.clone(),
        }
    }

    /// VBA `VarType` code.
    #[must_use]
    pub fn var_type(&self) -> i32 {
        match self {
            Self::Empty | Self::Missing => 0,
            Self::Null => 1,
            Self::Bool(_) => 11,
            Self::Byte(_) => 17,
            Self::Integer(_) => 2,
            Self::Long(_) => 3,
            Self::LongLong(_) | Self::LongPtr(_) => 20,
            Self::Single(_) => 4,
            Self::Double(_) => 5,
            Self::Currency(_) => 6,
            Self::Decimal(_) => 14,
            Self::Date(_) => 7,
            Self::String(_) => 8,
            Self::Error(_) => 10,
            Self::Object(_) => 9,
            Self::Array(array) => 0x2000 | array.borrow().base_type.var_type(),
            Self::Udt(_) => 36,
        }
    }

    /// Declared [`VbaType`] of this concrete runtime value.
    #[must_use]
    pub fn vba_type(&self) -> VbaType {
        match self {
            Self::Empty | Self::Missing | Self::Error(_) => VbaType::Variant,
            Self::Null => VbaType::Null,
            Self::Bool(_) => VbaType::Boolean,
            Self::Byte(_) => VbaType::Byte,
            Self::Integer(_) => VbaType::Integer,
            Self::Long(_) => VbaType::Long,
            Self::LongLong(_) => VbaType::LongLong,
            Self::LongPtr(_) => VbaType::LongPtr,
            Self::Single(_) => VbaType::Single,
            Self::Double(_) => VbaType::Double,
            Self::Currency(_) => VbaType::Currency,
            Self::Decimal(_) => VbaType::Decimal,
            Self::Date(_) => VbaType::Date,
            Self::String(_) => VbaType::String,
            Self::Object(_) => VbaType::Object,
            Self::Array(array) => VbaType::Array(Box::new(array.borrow().base_type.clone())),
            Self::Udt(udt) => VbaType::UserDefined(udt.borrow().type_name.clone()),
        }
    }

    /// Whether this is `Empty`.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty | Self::Missing)
    }

    /// Whether this is `Null`.
    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Whether this is a `CVErr` error value.
    #[must_use]
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    /// Whether this is an object reference (including `Nothing`).
    #[must_use]
    pub fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    /// Deep copies arrays and UDTs for value assignment semantics.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] if nesting exceeds a deterministic depth bound.
    pub fn deep_copy(&self) -> Result<Self, ValueError> {
        self.deep_copy_depth(0)
    }

    fn deep_copy_depth(&self, depth: usize) -> Result<Self, ValueError> {
        if depth > 256 {
            return Err(ValueError::new(
                error_number::OUT_OF_MEMORY,
                "value nesting exceeds copy depth limit",
            ));
        }
        match self {
            Self::Array(array) => {
                let borrowed = array.borrow();
                let mut elements = Vec::with_capacity(borrowed.elements.len());
                for element in &borrowed.elements {
                    elements.push(element.deep_copy_depth(depth + 1)?);
                }
                Ok(Self::Array(Rc::new(RefCell::new(VbaArray {
                    dims: borrowed.dims.clone(),
                    elements,
                    base_type: borrowed.base_type.clone(),
                }))))
            }
            Self::Udt(udt) => {
                let borrowed = udt.borrow();
                let mut clone = UdtValue {
                    type_name: borrowed.type_name.clone(),
                    fields: BTreeMap::new(),
                };
                for (key, field) in &borrowed.fields {
                    clone.fields.insert(
                        key.clone(),
                        UdtFieldValue {
                            name: field.name.clone(),
                            field_type: field.field_type.clone(),
                            value: field.value.deep_copy_depth(depth + 1)?,
                        },
                    );
                }
                Ok(Self::Udt(Rc::new(RefCell::new(clone))))
            }
            other => Ok(other.clone()),
        }
    }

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
        let number = match self {
            Self::String(text) => parse_numeric_string(text.trim())?,
            _ => self.to_f64()?,
        };
        rounded_to_i64(number, min, max)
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
                let number = self.to_f64()?;
                let scaled = (number * 10_000.0).round_ties_even();
                if !scaled.is_finite() || scaled < i64::MIN as f64 || scaled > i64::MAX as f64 {
                    return Err(ValueError::overflow("Currency overflow"));
                }
                Ok(Value::Currency(scaled as i64))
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

    /// Applies a unary operator.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for invalid operand types/overflow.
    pub fn unary(&self, op: UnaryOp) -> Result<Value, ValueError> {
        match op {
            UnaryOp::Plus => {
                if self.is_null() {
                    return Ok(Value::Null);
                }
                let numeric = self.as_numeric()?;
                numeric.to_value()
            }
            UnaryOp::Minus => {
                if self.is_null() {
                    return Ok(Value::Null);
                }
                let numeric = self.as_numeric()?;
                match numeric {
                    Numeric::Integer(value) => value
                        .checked_neg()
                        .map(Value::Integer)
                        .ok_or_else(|| ValueError::overflow("Integer negation overflow")),
                    Numeric::Long(value) => value
                        .checked_neg()
                        .map(Value::Long)
                        .ok_or_else(|| ValueError::overflow("Long negation overflow")),
                    Numeric::LongLong(value) => value
                        .checked_neg()
                        .map(Value::LongLong)
                        .ok_or_else(|| ValueError::overflow("LongLong negation overflow")),
                    Numeric::Byte(value) => Ok(Value::Integer(-i16::from(value))),
                    Numeric::Bool(value) => Ok(Value::Integer(if value { 1 } else { 0 })),
                    Numeric::Single(value) => Ok(Value::Single(-value)),
                    Numeric::Double(value) => Ok(Value::Double(-value)),
                    Numeric::Currency(value) => value
                        .checked_neg()
                        .map(Value::Currency)
                        .ok_or_else(|| ValueError::overflow("Currency negation overflow")),
                    Numeric::Decimal(value) => Ok(Value::Decimal(Decimal::new(
                        value
                            .coefficient
                            .checked_neg()
                            .ok_or_else(decimal_overflow)?,
                        value.scale,
                    ))),
                }
            }
            UnaryOp::Not => {
                if self.is_null() {
                    return Ok(Value::Null);
                }
                if let Self::Bool(value) = self {
                    return Ok(Value::Bool(!value));
                }
                let numeric = self.as_numeric()?;
                let (bits, kind) = numeric.to_integer_bits()?;
                let result = !bits;
                kind.value_from_bits(result)
                    .map_err(|_| ValueError::type_mismatch("invalid operand for Not"))
            }
        }
    }

    /// Applies a binary operator (non-short-circuit semantics for `And`/`Or`).
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for invalid operand types, overflow, division by
    /// zero, or invalid `Like` patterns.
    pub fn binary(
        &self,
        op: &BinaryOp,
        right: &Value,
        compare: OptionCompare,
    ) -> Result<Value, ValueError> {
        match op {
            BinaryOp::Add if matches!((self, right), (Self::String(_), Self::String(_))) => {
                concat_values(self, right)
            }
            BinaryOp::Add => arithmetic(self, right, &ArithmeticOp::Add),
            BinaryOp::Sub => arithmetic(self, right, &ArithmeticOp::Sub),
            BinaryOp::Mul => arithmetic(self, right, &ArithmeticOp::Mul),
            BinaryOp::Div => arithmetic(self, right, &ArithmeticOp::Div),
            BinaryOp::IntDiv => arithmetic(self, right, &ArithmeticOp::IntDiv),
            BinaryOp::Mod => arithmetic(self, right, &ArithmeticOp::Mod),
            BinaryOp::Pow => arithmetic(self, right, &ArithmeticOp::Pow),
            BinaryOp::Concat => concat_values(self, right),
            BinaryOp::Eq => compare_values(self, right, Comparison::Eq, compare),
            BinaryOp::Ne => compare_values(self, right, Comparison::Ne, compare),
            BinaryOp::Lt => compare_values(self, right, Comparison::Lt, compare),
            BinaryOp::Le => compare_values(self, right, Comparison::Le, compare),
            BinaryOp::Gt => compare_values(self, right, Comparison::Gt, compare),
            BinaryOp::Ge => compare_values(self, right, Comparison::Ge, compare),
            BinaryOp::Like => like_values(self, right, compare),
            BinaryOp::Is => identity_compare(self, right, false),
            BinaryOp::IsNot => identity_compare(self, right, true),
            BinaryOp::And | BinaryOp::AndAlso => logical_binary(self, right, LogicalOp::And),
            BinaryOp::Or | BinaryOp::OrElse => logical_binary(self, right, LogicalOp::Or),
            BinaryOp::Xor => logical_binary(self, right, LogicalOp::Xor),
            BinaryOp::Eqv => logical_binary(self, right, LogicalOp::Eqv),
            BinaryOp::Imp => logical_binary(self, right, LogicalOp::Imp),
        }
    }
}

/// Internal numeric carrier preserving VBA numeric kinds during promotion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Numeric {
    Bool(bool),
    Byte(u8),
    Integer(i16),
    Long(i32),
    LongLong(i64),
    Single(f32),
    Double(f64),
    Currency(i64),
    Decimal(Decimal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IntKind {
    Integer,
    Long,
    LongLong,
}

impl IntKind {
    fn value_from_bits(self, bits: i64) -> Result<Value, ValueError> {
        match self {
            Self::Integer => i16::try_from(bits)
                .map(Value::Integer)
                .map_err(|_| ValueError::overflow("Integer overflow")),
            Self::Long => i32::try_from(bits)
                .map(Value::Long)
                .map_err(|_| ValueError::overflow("Long overflow")),
            Self::LongLong => Ok(Value::LongLong(bits)),
        }
    }
}

impl Numeric {
    pub(crate) fn to_value(self) -> Result<Value, ValueError> {
        Ok(match self {
            Self::Bool(value) => Value::Bool(value),
            Self::Byte(value) => Value::Byte(value),
            Self::Integer(value) => Value::Integer(value),
            Self::Long(value) => Value::Long(value),
            Self::LongLong(value) => Value::LongLong(value),
            Self::Single(value) => Value::Single(value),
            Self::Double(value) => Value::Double(value),
            Self::Currency(value) => Value::Currency(value),
            Self::Decimal(value) => Value::Decimal(value),
        })
    }

    fn to_f64_value(self) -> f64 {
        match self {
            Self::Bool(value) => {
                if value {
                    -1.0
                } else {
                    0.0
                }
            }
            Self::Byte(value) => f64::from(value),
            Self::Integer(value) => f64::from(value),
            Self::Long(value) => f64::from(value),
            Self::LongLong(value) => value as f64,
            Self::Single(value) => f64::from(value),
            Self::Double(value) => value,
            Self::Currency(value) => value as f64 / 10_000.0,
            Self::Decimal(value) => value.to_f64(),
        }
    }

    fn is_float(self) -> bool {
        matches!(
            self,
            Self::Single(_) | Self::Double(_) | Self::Currency(_) | Self::Decimal(_)
        )
    }

    fn is_bool(self) -> bool {
        matches!(self, Self::Bool(_))
    }

    fn integer_kind(self) -> Option<IntKind> {
        match self {
            Self::Bool(_) | Self::Byte(_) | Self::Integer(_) => Some(IntKind::Integer),
            Self::Long(_) => Some(IntKind::Long),
            Self::LongLong(_) => Some(IntKind::LongLong),
            _ => None,
        }
    }

    fn signed_integer(self) -> Result<i64, ValueError> {
        Ok(match self {
            Self::Bool(value) => {
                if value {
                    -1
                } else {
                    0
                }
            }
            Self::Byte(value) => i64::from(value),
            Self::Integer(value) => i64::from(value),
            Self::Long(value) => i64::from(value),
            Self::LongLong(value) => value,
            _ => {
                return Err(ValueError::type_mismatch("integer operand required"));
            }
        })
    }

    fn to_integer_bits(self) -> Result<(i64, IntKind), ValueError> {
        if let Some(kind) = self.integer_kind() {
            let bits = self.signed_integer()?;
            // Widen to 64-bit two's complement for bitwise operations.
            let bits = match kind {
                IntKind::Integer => i64::from(bits as i16),
                IntKind::Long => i64::from(bits as i32),
                IntKind::LongLong => bits,
            };
            return Ok((bits, kind));
        }
        let value = self.to_f64_value();
        let rounded = rounded_to_i64(value, i128::from(i32::MIN), i128::from(i32::MAX))?;
        Ok((i64::from(rounded as i32), IntKind::Long))
    }
}

fn parse_numeric_string(text: &str) -> Result<f64, ValueError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ValueError::type_mismatch("empty string is not numeric"));
    }
    if let Some(rest) = trimmed
        .strip_prefix("&H")
        .or_else(|| trimmed.strip_prefix("&h"))
    {
        let value = u64::from_str_radix(rest, 16)
            .map_err(|_| ValueError::type_mismatch("invalid hex string"))?;
        return Ok(value as f64);
    }
    if let Some(rest) = trimmed
        .strip_prefix("&O")
        .or_else(|| trimmed.strip_prefix("&o"))
    {
        let value = u64::from_str_radix(rest, 8)
            .map_err(|_| ValueError::type_mismatch("invalid octal string"))?;
        return Ok(value as f64);
    }
    let parsed: f64 = trimmed
        .parse()
        .map_err(|_| ValueError::type_mismatch(format!("'{text}' is not numeric")))?;
    if !parsed.is_finite() {
        return Err(ValueError::overflow("numeric value is not finite"));
    }
    Ok(parsed)
}

/// Deterministic banker's rounding to an `i64` with range checks.
pub(crate) fn rounded_to_i64(value: f64, min: i128, max: i128) -> Result<i64, ValueError> {
    if !value.is_finite() {
        return Err(ValueError::overflow(
            "non-finite value in integer conversion",
        ));
    }
    let rounded = value.round_ties_even();
    if !rounded.is_finite() || rounded < min as f64 || rounded > max as f64 {
        return Err(ValueError::overflow("integer conversion overflow"));
    }
    Ok(rounded as i64)
}

fn format_f64_general(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let text = format!("{value}");
    text
}

fn format_currency(value: i64) -> String {
    let negative = value < 0;
    let abs = value.unsigned_abs();
    let whole = abs / 10_000;
    let fraction = abs % 10_000;
    let mut result = String::new();
    if negative {
        result.push('-');
    }
    result.push_str(&whole.to_string());
    if fraction != 0 {
        let mut frac = format!("{fraction:04}");
        while frac.ends_with('0') {
            frac.pop();
        }
        result.push('.');
        result.push_str(&frac);
    }
    result
}

fn concat_values(left: &Value, right: &Value) -> Result<Value, ValueError> {
    let left_text = match left {
        Value::Null => String::new(),
        other => other.to_vba_string()?,
    };
    let right_text = match right {
        Value::Null => String::new(),
        other => other.to_vba_string()?,
    };
    Ok(Value::String(format!("{left_text}{right_text}")))
}

enum ArithmeticOp {
    Add,
    Sub,
    Mul,
    Div,
    IntDiv,
    Mod,
    Pow,
}

fn decimal_pair(a: Numeric, b: Numeric) -> Result<Option<(Decimal, Decimal)>, ValueError> {
    if !(matches!(a, Numeric::Decimal(_)) || matches!(b, Numeric::Decimal(_)))
        || matches!(a, Numeric::Single(_) | Numeric::Double(_))
        || matches!(b, Numeric::Single(_) | Numeric::Double(_))
    {
        return Ok(None);
    }
    let exact = |n: Numeric| match n {
        Numeric::Decimal(d) => d.validate(),
        Numeric::Currency(c) => Ok(Decimal::new(i128::from(c), 4)),
        _ => Ok(Decimal::new(i128::from(n.signed_integer()?), 0)),
    };
    Ok(Some((exact(a)?, exact(b)?)))
}

fn arithmetic(left: &Value, right: &Value, op: &ArithmeticOp) -> Result<Value, ValueError> {
    if matches!(left, Value::Null) || matches!(right, Value::Null) {
        return Ok(Value::Null);
    }
    let left_num = left.as_numeric()?;
    let right_num = right.as_numeric()?;
    if matches!(
        op,
        ArithmeticOp::Add | ArithmeticOp::Sub | ArithmeticOp::Mul | ArithmeticOp::Div
    ) && let Some((a, b)) = decimal_pair(left_num, right_num)?
    {
        return a.calculate(b, op).map(Value::Decimal);
    }
    match op {
        ArithmeticOp::IntDiv | ArithmeticOp::Mod => {
            let a = integer_math_operand(left_num)?;
            let b = integer_math_operand(right_num)?;
            if b == 0 {
                return Err(ValueError::division_by_zero());
            }
            if matches!(op, ArithmeticOp::IntDiv) {
                let quotient = a
                    .checked_div(b)
                    .ok_or_else(|| ValueError::overflow("integer division overflow"))?;
                Ok(Value::Long(match i32::try_from(quotient) {
                    Ok(value) => value,
                    Err(_) => {
                        return Err(ValueError::overflow("integer division result overflow"));
                    }
                }))
            } else {
                let remainder = a
                    .checked_rem(b)
                    .ok_or_else(|| ValueError::overflow("Mod overflow"))?;
                Ok(Value::Long(match i32::try_from(remainder) {
                    Ok(value) => value,
                    Err(_) => {
                        return Err(ValueError::overflow("Mod result overflow"));
                    }
                }))
            }
        }
        ArithmeticOp::Pow => {
            let base = left_num.to_f64_value();
            let exponent = right_num.to_f64_value();
            let result = base.powf(exponent);
            if !result.is_finite() {
                return Err(ValueError::invalid_call(
                    "exponentiation result is not finite",
                ));
            }
            Ok(Value::Double(result))
        }
        ArithmeticOp::Div => {
            let denominator = right_num.to_f64_value();
            if denominator == 0.0 {
                return Err(ValueError::division_by_zero());
            }
            let result = left_num.to_f64_value() / denominator;
            if !result.is_finite() {
                return Err(ValueError::overflow("division overflow"));
            }
            Ok(Value::Double(result))
        }
        ArithmeticOp::Add | ArithmeticOp::Sub | ArithmeticOp::Mul => {
            if left_num.is_float() || right_num.is_float() {
                return float_arithmetic(left_num, right_num, op);
            }
            integer_arithmetic(left_num, right_num, op)
        }
    }
}

fn integer_math_operand(numeric: Numeric) -> Result<i64, ValueError> {
    if let Some(kind) = numeric.integer_kind() {
        let bits = numeric.signed_integer()?;
        return Ok(match kind {
            IntKind::Integer => i64::from(bits as i16),
            IntKind::Long => i64::from(bits as i32),
            IntKind::LongLong => bits,
        });
    }
    let value = numeric.to_f64_value();
    let rounded = value.round_ties_even();
    if !rounded.is_finite() || rounded < f64::from(i32::MIN) || rounded > f64::from(i32::MAX) {
        return Err(ValueError::overflow("integer operand overflow"));
    }
    Ok(i64::from(rounded as i32))
}

fn integer_arithmetic(
    left: Numeric,
    right: Numeric,
    op: &ArithmeticOp,
) -> Result<Value, ValueError> {
    let left_is_bool = left.is_bool();
    let right_is_bool = right.is_bool();
    let left_kind = left.integer_kind().unwrap_or(IntKind::Integer);
    let right_kind = right.integer_kind().unwrap_or(IntKind::Integer);
    let mut result_kind = match (left_kind, right_kind) {
        (IntKind::LongLong, _) | (_, IntKind::LongLong) => IntKind::LongLong,
        (IntKind::Long, _) | (_, IntKind::Long) => IntKind::Long,
        _ => IntKind::Integer,
    };
    if matches!(left, Numeric::Byte(_)) && matches!(right, Numeric::Byte(_)) {
        result_kind = IntKind::Integer;
    }
    let a = left.signed_integer()?;
    let b = right.signed_integer()?;
    let result = match op {
        ArithmeticOp::Add => a.checked_add(b),
        ArithmeticOp::Sub => a.checked_sub(b),
        ArithmeticOp::Mul => a.checked_mul(b),
        _ => None,
    }
    .ok_or_else(|| ValueError::overflow("integer arithmetic overflow"))?;
    let value = result_kind
        .value_from_bits(result)
        .map_err(|_| ValueError::overflow("integer arithmetic overflow"))?;
    if left_is_bool && right_is_bool {
        return Ok(Value::Bool(match value {
            Value::Integer(v) => v != 0,
            Value::Long(v) => v != 0,
            Value::LongLong(v) => v != 0,
            _ => false,
        }));
    }
    Ok(value)
}

fn float_arithmetic(left: Numeric, right: Numeric, op: &ArithmeticOp) -> Result<Value, ValueError> {
    if (matches!(left, Numeric::Currency(_)) || matches!(right, Numeric::Currency(_)))
        && matches!(op, ArithmeticOp::Add | ArithmeticOp::Sub)
        && matches!(left, Numeric::Currency(_))
        && matches!(right, Numeric::Currency(_))
        && let (Numeric::Currency(a), Numeric::Currency(b)) = (left, right)
    {
        let result = match op {
            ArithmeticOp::Add => a.checked_add(b),
            ArithmeticOp::Sub => a.checked_sub(b),
            _ => None,
        };
        return result
            .map(Value::Currency)
            .ok_or_else(|| ValueError::overflow("Currency arithmetic overflow"));
    }
    if (matches!(left, Numeric::Single(_)) || matches!(right, Numeric::Single(_)))
        && !matches!(
            left,
            Numeric::Double(_) | Numeric::Currency(_) | Numeric::Decimal(_)
        )
        && !matches!(
            right,
            Numeric::Double(_) | Numeric::Currency(_) | Numeric::Decimal(_)
        )
    {
        let a = left.to_f64_value() as f32;
        let b = right.to_f64_value() as f32;
        let result = match op {
            ArithmeticOp::Add => a + b,
            ArithmeticOp::Sub => a - b,
            ArithmeticOp::Mul => a * b,
            _ => f32::NAN,
        };
        if !result.is_finite() {
            return Err(ValueError::overflow("Single arithmetic overflow"));
        }
        return Ok(Value::Single(result));
    }
    let a = left.to_f64_value();
    let b = right.to_f64_value();
    let result = match op {
        ArithmeticOp::Add => a + b,
        ArithmeticOp::Sub => a - b,
        ArithmeticOp::Mul => a * b,
        _ => f64::NAN,
    };
    if !result.is_finite() {
        return Err(ValueError::overflow("floating-point arithmetic overflow"));
    }
    Ok(Value::Double(result))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comparison {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

fn string_for_compare(value: &Value) -> Result<String, ValueError> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Empty | Value::Missing => Ok(String::new()),
        other => other.to_vba_string(),
    }
}

fn compare_ordering(
    left: &Value,
    right: &Value,
    compare: OptionCompare,
) -> Result<std::cmp::Ordering, ValueError> {
    match (left, right) {
        (Value::String(a), Value::String(b)) => Ok(compare_text(a, b, compare)),
        (Value::String(_), _) | (_, Value::String(_)) => {
            let a = string_for_compare(left)?;
            let b = string_for_compare(right)?;
            Ok(compare_text(&a, &b, compare))
        }
        (Value::Bool(a), Value::Bool(b)) => Ok(a.cmp(b)),
        _ => {
            let left_num = left.as_numeric()?;
            let right_num = right.as_numeric()?;
            if let Some((a, b)) = decimal_pair(left_num, right_num)? {
                return Ok(a.compare(b));
            }
            if left_num.is_float() || right_num.is_float() {
                Ok(left_num
                    .to_f64_value()
                    .partial_cmp(&right_num.to_f64_value())
                    .unwrap_or(std::cmp::Ordering::Equal))
            } else {
                Ok(left_num.signed_integer()?.cmp(&right_num.signed_integer()?))
            }
        }
    }
}

fn compare_values(
    left: &Value,
    right: &Value,
    comparison: Comparison,
    compare: OptionCompare,
) -> Result<Value, ValueError> {
    if matches!(left, Value::Null) || matches!(right, Value::Null) {
        return Ok(Value::Null);
    }
    if left.is_error() || right.is_error() {
        if let (Value::Error(a), Value::Error(b)) = (left, right) {
            let ordering = a.cmp(b);
            return Ok(Value::Bool(apply_comparison(ordering, comparison)));
        }
        return Err(ValueError::type_mismatch(
            "error value cannot be compared with non-error value",
        ));
    }
    if matches!(left, Value::Object(_)) || matches!(right, Value::Object(_)) {
        if matches!(left, Value::Object(None))
            && matches!(right, Value::Object(None))
            && matches!(comparison, Comparison::Eq | Comparison::Ne)
        {
            return Ok(Value::Bool(matches!(comparison, Comparison::Eq)));
        }
        return Err(ValueError::new(
            error_number::OBJECT_UNSUPPORTED,
            "objects can only be compared with Is/IsNot",
        ));
    }
    let ordering = match (left, right) {
        (Value::Empty | Value::Missing, other) => {
            let replacement = match other {
                Value::String(_) => Value::String(String::new()),
                Value::Bool(_) => Value::Bool(false),
                _ => Value::Integer(0),
            };
            compare_ordering(&replacement, other, compare)?
        }
        (other, Value::Empty | Value::Missing) => {
            let replacement = match other {
                Value::String(_) => Value::String(String::new()),
                Value::Bool(_) => Value::Bool(false),
                _ => Value::Integer(0),
            };
            compare_ordering(other, &replacement, compare)?
        }
        _ => compare_ordering(left, right, compare)?,
    };
    Ok(Value::Bool(apply_comparison(ordering, comparison)))
}

fn compare_text(a: &str, b: &str, compare: OptionCompare) -> std::cmp::Ordering {
    match compare {
        OptionCompare::Binary => a.cmp(b),
        OptionCompare::Text | OptionCompare::Database => {
            let a_lower = a.to_lowercase();
            let b_lower = b.to_lowercase();
            a_lower.cmp(&b_lower)
        }
    }
}

fn apply_comparison(ordering: std::cmp::Ordering, comparison: Comparison) -> bool {
    match comparison {
        Comparison::Eq => ordering == std::cmp::Ordering::Equal,
        Comparison::Ne => ordering != std::cmp::Ordering::Equal,
        Comparison::Lt => ordering == std::cmp::Ordering::Less,
        Comparison::Le => ordering != std::cmp::Ordering::Greater,
        Comparison::Gt => ordering == std::cmp::Ordering::Greater,
        Comparison::Ge => ordering != std::cmp::Ordering::Less,
    }
}

fn identity_compare(left: &Value, right: &Value, negate: bool) -> Result<Value, ValueError> {
    if !left.is_object() || !right.is_object() {
        return Err(ValueError::type_mismatch(
            "Is/IsNot requires object operands",
        ));
    }
    let equal = match (left, right) {
        (Value::Object(None), Value::Object(None)) => true,
        (Value::Object(Some(a)), Value::Object(Some(b))) => a == b,
        _ => false,
    };
    Ok(Value::Bool(if negate { !equal } else { equal }))
}

#[derive(Debug, Clone)]
enum LikeToken {
    Literal(char),
    AnyOne,
    AnySeq,
    Digit,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

fn compile_like_pattern(pattern: &str, fold: bool) -> Result<Vec<LikeToken>, ValueError> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        let normalized = if fold { fold_char(ch) } else { ch };
        match normalized {
            '?' => {
                tokens.push(LikeToken::AnyOne);
                index += 1;
            }
            '*' => {
                if !matches!(tokens.last(), Some(LikeToken::AnySeq)) {
                    tokens.push(LikeToken::AnySeq);
                }
                index += 1;
            }
            '#' => {
                tokens.push(LikeToken::Digit);
                index += 1;
            }
            '[' => {
                index += 1;
                let mut negated = false;
                if index < chars.len() && (chars[index] == '!' || chars[index] == '^') {
                    negated = true;
                    index += 1;
                }
                let mut ranges = Vec::new();
                let mut closed = false;
                while index < chars.len() {
                    if chars[index] == ']' {
                        closed = true;
                        index += 1;
                        break;
                    }
                    let start = if fold {
                        fold_char(chars[index])
                    } else {
                        chars[index]
                    };
                    index += 1;
                    if index + 1 < chars.len() && chars[index] == '-' && chars[index + 1] != ']' {
                        index += 1;
                        let end = if fold {
                            fold_char(chars[index])
                        } else {
                            chars[index]
                        };
                        index += 1;
                        ranges.push((start, end));
                    } else {
                        ranges.push((start, start));
                    }
                }
                if !closed {
                    return Err(ValueError::invalid_pattern(
                        "unterminated character class in Like pattern",
                    ));
                }
                tokens.push(LikeToken::Class { negated, ranges });
            }
            other => {
                tokens.push(LikeToken::Literal(other));
                index += 1;
            }
        }
    }
    Ok(tokens)
}

fn fold_char(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

impl LikeToken {
    fn accepts(&self, c: char) -> bool {
        match self {
            Self::AnySeq | Self::AnyOne => true,
            Self::Digit => c.is_ascii_digit(),
            Self::Literal(ch) => c == *ch,
            Self::Class { negated, ranges } => {
                ranges.iter().any(|&(start, end)| {
                    if start <= end {
                        (start..=end).contains(&c)
                    } else {
                        c >= start || c <= end
                    }
                }) != *negated
            }
        }
    }
}

fn like_match_tokens(text: &str, tokens: &[LikeToken], fold: bool) -> bool {
    let chars = text.chars().map(|ch| if fold { fold_char(ch) } else { ch });
    if !tokens.iter().any(|t| matches!(t, LikeToken::AnySeq)) {
        return text.chars().count() == tokens.len()
            && tokens.iter().zip(chars).all(|(t, c)| t.accepts(c));
    }
    // Each pattern prefix needs only the previous row and the current left cell.
    let mut matched = vec![false; tokens.len() + 1];
    matched[0] = true;
    // The compiler collapses adjacent stars.
    matched[1] = matches!(tokens.first(), Some(LikeToken::AnySeq));
    for c in chars {
        let mut diagonal = std::mem::take(&mut matched[0]);
        for (j, token) in tokens.iter().enumerate() {
            let above = matched[j + 1];
            matched[j + 1] = if matches!(token, LikeToken::AnySeq) {
                matched[j] || above
            } else {
                diagonal && token.accepts(c)
            };
            diagonal = above;
        }
    }
    matched[tokens.len()]
}

fn like_values(left: &Value, right: &Value, compare: OptionCompare) -> Result<Value, ValueError> {
    if matches!(left, Value::Null) || matches!(right, Value::Null) {
        return Ok(Value::Null);
    }
    let text = left.to_vba_string()?;
    let pattern = right.to_vba_string()?;
    let fold = matches!(compare, OptionCompare::Text | OptionCompare::Database);
    if pattern.len() > 65_536
        || (pattern.contains('*') && text.len().saturating_mul(pattern.len()) > 16 * 1024 * 1024)
    {
        return Err(ValueError::new(
            error_number::OUT_OF_MEMORY,
            "Like comparison budget exceeded",
        ));
    }
    let tokens = compile_like_pattern(&pattern, fold)?;
    Ok(Value::Bool(like_match_tokens(&text, &tokens, fold)))
}

#[derive(Debug, Clone, Copy)]
enum LogicalOp {
    And,
    Or,
    Xor,
    Eqv,
    Imp,
}

fn logical_binary(left: &Value, right: &Value, op: LogicalOp) -> Result<Value, ValueError> {
    if matches!(left, Value::Null) || matches!(right, Value::Null) {
        return logical_null(left, right, op);
    }
    if let (Value::Bool(a), Value::Bool(b)) = (left, right) {
        let result = match op {
            LogicalOp::And => *a && *b,
            LogicalOp::Or => *a || *b,
            LogicalOp::Xor => *a ^ *b,
            LogicalOp::Eqv => *a == *b,
            LogicalOp::Imp => !*a || *b,
        };
        return Ok(Value::Bool(result));
    }
    let left_num = left.as_numeric()?;
    let right_num = right.as_numeric()?;
    let (a, left_kind) = left_num.to_integer_bits()?;
    let (b, right_kind) = right_num.to_integer_bits()?;
    let kind = if matches!(left_kind, IntKind::LongLong) || matches!(right_kind, IntKind::LongLong)
    {
        IntKind::LongLong
    } else if matches!(left_kind, IntKind::Long) || matches!(right_kind, IntKind::Long) {
        IntKind::Long
    } else {
        IntKind::Integer
    };
    let result = match op {
        LogicalOp::And => a & b,
        LogicalOp::Or => a | b,
        LogicalOp::Xor => a ^ b,
        LogicalOp::Eqv => !(a ^ b),
        LogicalOp::Imp => !a | b,
    };
    kind.value_from_bits(result)
}

fn logical_bool(value: &Value) -> Result<Option<bool>, ValueError> {
    match value {
        Value::Null => Ok(None),
        Value::Empty | Value::Missing => Ok(Some(false)),
        Value::Bool(value) => Ok(Some(*value)),
        other => {
            let numeric = other.as_numeric()?;
            let bits = numeric.signed_integer().unwrap_or_else(|_| {
                let f = numeric.to_f64_value();
                if f == 0.0 { 0 } else { -1 }
            });
            Ok(Some(bits != 0))
        }
    }
}

fn logical_null(left: &Value, right: &Value, op: LogicalOp) -> Result<Value, ValueError> {
    let a = logical_bool(left)?;
    let b = logical_bool(right)?;
    let result = match op {
        LogicalOp::And => match (a, b) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            _ => None,
        },
        LogicalOp::Or => match (a, b) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            _ => None,
        },
        LogicalOp::Xor => match (a, b) {
            (Some(x), Some(y)) => Some(x ^ y),
            _ => None,
        },
        LogicalOp::Eqv => match (a, b) {
            (Some(x), Some(y)) => Some(x == y),
            _ => None,
        },
        LogicalOp::Imp => match (a, b) {
            (Some(false), _) | (_, Some(true)) => Some(true),
            (Some(true), Some(false)) => Some(false),
            _ => None,
        },
    };
    match result {
        Some(value) => Ok(Value::Bool(value)),
        None => Ok(Value::Null),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bankers_rounding_expressions() {
        assert_eq!(Value::Double(2.5).to_rounded_i64(0, 10).expect("round"), 2);
        assert_eq!(Value::Double(3.5).to_rounded_i64(0, 10).expect("round"), 4);
        assert_eq!(
            Value::Double(-2.5).to_rounded_i64(-10, 10).expect("round"),
            -2
        );
        assert!(matches!(
            Value::Double(32767.6).coerce_to(&VbaType::Integer),
            Err(ValueError { number: 6, .. })
        ));
        assert_eq!(
            Value::Double(2.5)
                .coerce_to(&VbaType::Integer)
                .expect("coerce"),
            Value::Integer(2)
        );
        assert_eq!(
            Value::Bool(true).coerce_to(&VbaType::Long).expect("coerce"),
            Value::Long(-1)
        );
    }

    #[test]
    fn decimal_parse_and_format() {
        assert_eq!(
            Decimal::parse("12.3400").expect("parse").to_plain_string(),
            "12.34"
        );
        assert_eq!(
            Decimal::parse("-0.005").expect("parse").to_plain_string(),
            "-0.005"
        );
        assert_eq!(
            Decimal::parse("1.5e2").expect("parse").to_plain_string(),
            "150"
        );
        assert_eq!(Decimal::new(1234, 2).to_f64(), 12.34);
    }

    #[test]
    fn array_redim_preserve_2d_last_dimension() {
        let mut array = VbaArray::new(
            vec![
                ArrayDim { lower: 0, upper: 1 },
                ArrayDim { lower: 0, upper: 1 },
            ],
            VbaType::Long,
        )
        .expect("array");
        array.set(&[1, 1], Value::Long(42)).expect("set element");
        array
            .redim(
                vec![
                    ArrayDim { lower: 0, upper: 1 },
                    ArrayDim { lower: 0, upper: 3 },
                ],
                true,
                false,
            )
            .expect("redim preserve");
        assert_eq!(array.get(&[1, 1]).expect("get"), Value::Long(42));
        assert_eq!(array.get(&[1, 3]).expect("get"), Value::Long(0));
        assert!(
            array
                .redim(
                    vec![
                        ArrayDim { lower: 0, upper: 2 },
                        ArrayDim { lower: 0, upper: 3 },
                    ],
                    true,
                    false,
                )
                .is_err()
        );
    }

    #[test]
    fn like_wildcards_and_option_compare() {
        let matched = Value::String("Hello42".to_string())
            .binary(
                &BinaryOp::Like,
                &Value::String("H?llo##".to_string()),
                OptionCompare::Binary,
            )
            .expect("like");
        assert_eq!(matched, Value::Bool(true));
        let class = Value::String("abc".to_string())
            .binary(
                &BinaryOp::Like,
                &Value::String("[a-c][a-c][!x-z]".to_string()),
                OptionCompare::Binary,
            )
            .expect("class");
        assert_eq!(class, Value::Bool(true));
        let text = Value::String("ABC".to_string())
            .binary(
                &BinaryOp::Like,
                &Value::String("abc".to_string()),
                OptionCompare::Text,
            )
            .expect("text like");
        assert_eq!(text, Value::Bool(true));
        let invalid = Value::String("a".to_string()).binary(
            &BinaryOp::Like,
            &Value::String("[a".to_string()),
            OptionCompare::Binary,
        );
        assert!(matches!(invalid, Err(ValueError { number: 93, .. })));
    }

    #[test]
    fn null_three_valued_logic_and_arithmetic() {
        let truth = Value::Null
            .binary(&BinaryOp::Or, &Value::Bool(true), OptionCompare::Binary)
            .expect("or");
        assert_eq!(truth, Value::Bool(true));
        let and = Value::Null
            .binary(&BinaryOp::And, &Value::Bool(false), OptionCompare::Binary)
            .expect("and");
        assert_eq!(and, Value::Bool(false));
        let arith = Value::Null
            .binary(&BinaryOp::Add, &Value::Long(1), OptionCompare::Binary)
            .expect("add");
        assert_eq!(arith, Value::Null);
        let concat = Value::String("a".to_string())
            .binary(&BinaryOp::Concat, &Value::Null, OptionCompare::Binary)
            .expect("concat");
        assert_eq!(concat, Value::String("a".to_string()));
    }

    #[test]
    fn integer_overflow_and_division_semantics() {
        let overflow =
            Value::Integer(32767).binary(&BinaryOp::Add, &Value::Integer(1), OptionCompare::Binary);
        assert!(matches!(overflow, Err(ValueError { number: 6, .. })));
        let div = Value::Long(7)
            .binary(&BinaryOp::IntDiv, &Value::Long(2), OptionCompare::Binary)
            .expect("intdiv");
        assert_eq!(div, Value::Long(3));
        let modulo = Value::Long(-7)
            .binary(&BinaryOp::Mod, &Value::Long(2), OptionCompare::Binary)
            .expect("mod");
        assert_eq!(modulo, Value::Long(-1));
        let zero = Value::Long(1).binary(&BinaryOp::Div, &Value::Long(0), OptionCompare::Binary);
        assert!(matches!(zero, Err(ValueError { number: 11, .. })));
    }
}
