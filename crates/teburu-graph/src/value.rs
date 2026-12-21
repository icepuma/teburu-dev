//! Deterministic, wire-convertible property values for graph nodes and edges.
//!
//! [`GraphValue`] is a small typed value model that maps directly to canonical
//! JSON later:
//!
//! | Graph value | Canonical JSON shape |
//! |---|---|
//! | [`GraphValue::Null`] | `null` |
//! | [`GraphValue::Bool`] | boolean |
//! | [`GraphValue::Int`] | integer (signed 64-bit) |
//! | [`GraphValue::Number`] | finite IEEE-754 number (never `NaN`/infinite) |
//! | [`GraphValue::String`] | UTF-8 string |
//! | [`GraphValue::Array`] | array |
//! | [`GraphValue::Map`] | object with keys emitted in `BTreeMap` order |
//!
//! Numeric property values maintain the finite-number invariant through
//! [`GraphValue::number`] and [`GraphValue::is_valid`]; graph invariant
//! validation rejects non-finite `Number` values constructed directly.

use crate::text::Text;
use std::collections::BTreeMap;
use std::fmt;

/// Properties of a node or an edge, or a nested map value, in key order.
pub type Properties = BTreeMap<Text, GraphValue>;

/// Error returned when constructing a [`GraphValue`] violates its invariants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GraphValueError {
    /// A numeric property value was `NaN` or infinite.
    NonFiniteNumber,
}

impl fmt::Display for GraphValueError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteNumber => {
                formatter.write_str("graph numeric values must be finite (no NaN or infinity)")
            }
        }
    }
}

impl std::error::Error for GraphValueError {}

/// A typed deterministic property value attached to a graph node or edge.
#[derive(Debug, Clone, PartialEq)]
pub enum GraphValue {
    /// Explicit null value.
    Null,
    /// Boolean value.
    Bool(bool),
    /// Signed 64-bit integer value (counts, indexes, ordinals, small IDs).
    Int(i64),
    /// Finite IEEE-754 number value (see the type-level invariant).
    Number(f64),
    /// UTF-8 string value.
    String(Text),
    /// Ordered array of property values.
    Array(Vec<GraphValue>),
    /// String-keyed map of property values with deterministic key ordering.
    Map(Properties),
}

impl GraphValue {
    /// Creates a [`GraphValue::Null`].
    #[must_use]
    pub const fn null() -> Self {
        Self::Null
    }

    /// Creates a [`GraphValue::Bool`].
    #[must_use]
    pub const fn bool(value: bool) -> Self {
        Self::Bool(value)
    }

    /// Creates a [`GraphValue::Int`].
    #[must_use]
    pub const fn int(value: i64) -> Self {
        Self::Int(value)
    }

    /// Creates a finite [`GraphValue::Number`].
    ///
    /// # Errors
    ///
    /// Returns [`GraphValueError::NonFiniteNumber`] if `value` is `NaN` or
    /// infinite.
    pub fn number(value: f64) -> Result<Self, GraphValueError> {
        if value.is_finite() {
            Ok(Self::Number(value))
        } else {
            Err(GraphValueError::NonFiniteNumber)
        }
    }

    /// Creates a [`GraphValue::String`].
    #[must_use]
    pub fn string(value: impl Into<Text>) -> Self {
        Self::String(value.into())
    }

    /// Creates a [`GraphValue::Array`].
    #[must_use]
    pub fn array(values: impl IntoIterator<Item = Self>) -> Self {
        Self::Array(values.into_iter().collect())
    }

    /// Creates a [`GraphValue::Map`].
    #[must_use]
    pub fn map<P, K, V>(entries: P) -> Self
    where
        P: IntoIterator<Item = (K, V)>,
        K: Into<Text>,
        V: Into<GraphValue>,
    {
        Self::Map(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
        )
    }

    /// Returns whether this value is [`GraphValue::Null`].
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Returns the boolean payload, if this value is a boolean.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the integer payload, if this value is an integer.
    #[must_use]
    pub const fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the finite number payload, if this value is a number.
    #[must_use]
    pub const fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the string payload, if this value is a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value.as_str()),
            _ => None,
        }
    }

    /// Returns the array payload, if this value is an array.
    #[must_use]
    pub fn as_array(&self) -> Option<&[GraphValue]> {
        match self {
            Self::Array(values) => Some(values.as_slice()),
            _ => None,
        }
    }

    /// Returns the map payload, if this value is a map.
    #[must_use]
    pub const fn as_map(&self) -> Option<&Properties> {
        match self {
            Self::Map(values) => Some(values),
            _ => None,
        }
    }

    /// Returns whether this value and all nested values satisfy the graph value
    /// invariants (in particular, every number is finite).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Null | Self::Bool(_) | Self::Int(_) | Self::String(_) => true,
            Self::Number(value) => value.is_finite(),
            Self::Array(values) => values.iter().all(Self::is_valid),
            Self::Map(values) => values.values().all(Self::is_valid),
        }
    }
}

impl From<bool> for GraphValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for GraphValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<String> for GraphValue {
    fn from(value: String) -> Self {
        Self::String(value.into())
    }
}

impl From<&str> for GraphValue {
    fn from(value: &str) -> Self {
        Self::String(value.into())
    }
}

impl From<Vec<GraphValue>> for GraphValue {
    fn from(value: Vec<GraphValue>) -> Self {
        Self::Array(value)
    }
}

impl From<Properties> for GraphValue {
    fn from(value: Properties) -> Self {
        Self::Map(value)
    }
}

#[cfg(test)]
mod tests {
    use super::{GraphValue, GraphValueError};
    use std::collections::BTreeMap;

    #[test]
    fn constructors_and_accessors_cover_every_variant() {
        assert!(GraphValue::null().is_null());
        assert_eq!(GraphValue::bool(true).as_bool(), Some(true));
        assert_eq!(GraphValue::int(-3).as_i64(), Some(-3));
        assert_eq!(GraphValue::number(1.5).expect("finite").as_f64(), Some(1.5));
        assert_eq!(GraphValue::string("x").as_str(), Some("x"));
        let array = GraphValue::array([GraphValue::int(1), GraphValue::int(2)]);
        assert_eq!(array.as_array().map(<[_]>::len), Some(2));
        let map = GraphValue::map([("a".to_owned(), GraphValue::int(1))]);
        assert_eq!(
            map.as_map().and_then(|m| m.get("a")),
            Some(&GraphValue::Int(1))
        );
        assert!(map.is_valid());
        assert_eq!(GraphValue::from(true), GraphValue::Bool(true));
        assert_eq!(GraphValue::from("s"), GraphValue::String("s".into()));
        assert_eq!(
            GraphValue::from(vec![GraphValue::Null]),
            GraphValue::Array(vec![GraphValue::Null])
        );
        let mut entries = BTreeMap::new();
        entries.insert("k".into(), GraphValue::Bool(false));
        assert_eq!(
            GraphValue::from(entries),
            GraphValue::Map(BTreeMap::from([("k".into(), GraphValue::Bool(false))]))
        );
    }

    #[test]
    fn numbers_must_be_finite() {
        assert_eq!(
            GraphValue::number(f64::NAN),
            Err(GraphValueError::NonFiniteNumber)
        );
        assert_eq!(
            GraphValue::number(f64::INFINITY),
            Err(GraphValueError::NonFiniteNumber)
        );
        assert_eq!(
            GraphValue::number(f64::NEG_INFINITY),
            Err(GraphValueError::NonFiniteNumber)
        );
        assert!(!GraphValue::Number(f64::NAN).is_valid());
        assert!(!GraphValue::Array(vec![GraphValue::Number(f64::INFINITY)]).is_valid());
        assert!(
            GraphValueError::NonFiniteNumber
                .to_string()
                .contains("finite")
        );
    }
}
