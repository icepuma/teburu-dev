//! VBA error numbers, descriptions and conversion errors.

use std::fmt;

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
