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

mod arithmetic;
mod array;
mod coercion;
mod comparison;
mod decimal;
mod like_pattern;

pub use array::{ArrayDim, VbaArray};
pub use decimal::Decimal;
use decimal::decimal_overflow;

pub(crate) use arithmetic::rounded_to_i64;
use arithmetic::{
    arithmetic, concat_values, decimal_pair, format_currency, format_f64_general,
    parse_numeric_string,
};
use comparison::{compare_values, identity_compare};
use like_pattern::like_values;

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

enum ArithmeticOp {
    Add,
    Sub,
    Mul,
    Div,
    IntDiv,
    Mod,
    Pow,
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
mod tests;
