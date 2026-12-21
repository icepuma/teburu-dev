//! Checked conversion of host values into JSON.

use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value as JsonValue};

/// Matches the default nesting limit of the JSON text parser.
const MAX_DEPTH: usize = 128;

/// Reads a host value without replacing non-finite numbers by null. The
/// nesting limit also stops cyclic values before the stack overflows.
pub(crate) fn from_host<'de, D: Deserializer<'de>>(source: D) -> Result<JsonValue, D::Error> {
    HostValue(MAX_DEPTH).deserialize(source)
}

/// Holds the number of array and object levels that can still be opened.
#[derive(Clone, Copy)]
struct HostValue(usize);

impl HostValue {
    fn nested<E: Error>(self) -> Result<Self, E> {
        self.0
            .checked_sub(1)
            .map(Self)
            .ok_or_else(|| E::custom(format!("nesting exceeds {MAX_DEPTH} levels")))
    }
}

impl<'de> DeserializeSeed<'de> for HostValue {
    type Value = JsonValue;

    fn deserialize<D: Deserializer<'de>>(self, source: D) -> Result<JsonValue, D::Error> {
        source.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for HostValue {
    type Value = JsonValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON-compatible value")
    }

    fn visit_unit<E: Error>(self) -> Result<JsonValue, E> {
        Ok(JsonValue::Null)
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<JsonValue, E> {
        Ok(value.into())
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<JsonValue, E> {
        Ok(value.into())
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<JsonValue, E> {
        Ok(value.into())
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<JsonValue, E> {
        Number::from_f64(value)
            .map(JsonValue::Number)
            .ok_or_else(|| E::custom("numbers must be finite"))
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<JsonValue, E> {
        Ok(value.into())
    }

    fn visit_string<E: Error>(self, value: String) -> Result<JsonValue, E> {
        Ok(value.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<JsonValue, A::Error> {
        let seed = self.nested()?;
        let mut output = Vec::new();
        while let Some(item) = items.next_element_seed(seed)? {
            output.push(item);
        }
        Ok(JsonValue::Array(output))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<JsonValue, A::Error> {
        let seed = self.nested()?;
        let mut output = Map::new();
        while let Some(key) = entries.next_key::<String>()? {
            output.insert(key, entries.next_value_seed(seed)?);
        }
        Ok(JsonValue::Object(output))
    }
}

#[cfg(test)]
mod tests {
    use super::from_host;
    use serde::de::{
        DeserializeSeed, Deserializer, IntoDeserializer, SeqAccess, Visitor,
        value::{Error, F64Deserializer, MapDeserializer},
    };
    use serde_json::json;

    /// Arrays nested to the given depth, like a deep or cyclic host value.
    struct Nested(usize);

    impl<'de> Deserializer<'de> for Nested {
        type Error = Error;

        fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
            if self.0 == 0 {
                visitor.visit_unit()
            } else {
                visitor.visit_seq(Items(Some(self.0 - 1)))
            }
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
            option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum
            identifier ignored_any
        }
    }

    struct Items(Option<usize>);

    impl<'de> SeqAccess<'de> for Items {
        type Error = Error;

        fn next_element_seed<T: DeserializeSeed<'de>>(
            &mut self,
            seed: T,
        ) -> Result<Option<T::Value>, Error> {
            self.0
                .take()
                .map(|depth| seed.deserialize(Nested(depth)))
                .transpose()
        }
    }

    #[test]
    fn rejects_non_finite_numbers_at_any_level() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let scalar: F64Deserializer<Error> = value.into_deserializer();
            let error = from_host(scalar).expect_err("scalar");
            assert!(error.to_string().contains("finite"), "{error}");
            let rows: Vec<Vec<f64>> = vec![vec![1.0, value]];
            assert!(from_host(IntoDeserializer::<Error>::into_deserializer(rows)).is_err());
            let map = MapDeserializer::<_, Error>::new([("quantity", value)].into_iter());
            assert!(from_host(map).is_err());
        }
    }

    #[test]
    fn limits_nesting_before_the_stack_overflows() {
        assert!(from_host(Nested(128)).is_ok());
        for depth in [129, 1_000] {
            let error = from_host(Nested(depth)).expect_err("too deep");
            assert!(error.to_string().contains("nesting"), "{error}");
        }
    }

    #[test]
    fn keeps_supported_values() {
        let source = json!({"a":[null, true, -1, 9_007_199_254_740_993_u64, 1.5, "text"],"b":{}});
        assert_eq!(from_host(source.clone()).expect("supported"), source);
    }
}
