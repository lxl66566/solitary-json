//! Deserialization of object keys as strings, scalars, numbers, or enums.

use serde::de::{self, DeserializeSeed, EnumAccess, Unexpected, VariantAccess, Visitor};

use super::{
    error::unit_variant_error,
    number::{narrow_integer, scan_number_at},
};
use crate::{
    Error, Result, Str,
    parser::number::{NumberKind, ScannedNumber},
};

/// Object keys are always JSON strings. String-like targets receive the key
/// text (borrowed when escape-free). `bool` keys accept `"true"`/`"false"`;
/// numeric keys parse the key text with the strict JSON number grammar (same
/// spellings as values, decimal only, full string consumed), and a key that
/// is not a valid number of the requested kind is an `invalid value` error.
/// `-0` keys narrow to signless zero. Non-string JSON tokens never reach this
/// deserializer because strict object grammar requires quoted keys.
pub(super) struct MapKeyDeserializer<'de> {
    key: Str<'de>,
}

impl<'de> MapKeyDeserializer<'de> {
    pub(super) fn new(key: Str<'de>) -> Self {
        Self { key }
    }

    fn visit_string_key<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.key {
            Str::Static(s) => visitor.visit_borrowed_str(s),
            Str::Dynamic(s) => visitor.visit_string(s),
        }
    }

    fn parse_number_key(s: &str) -> Option<ScannedNumber> {
        let bytes = s.as_bytes();
        if !matches!(bytes.first(), Some(b'-' | b'0'..=b'9')) {
            return None;
        }
        let mut pos = 0;
        let scanned = scan_number_at(bytes, &mut pos).ok()?;
        (scanned.end == bytes.len()).then_some(scanned)
    }

    fn int_key<V: Visitor<'de>>(self, expecting: &'static str, visitor: V) -> Result<V::Value> {
        let s = self.key.as_str();
        let Some(number) = Self::parse_number_key(s) else {
            return Err(de::Error::invalid_value(Unexpected::Str(s), &expecting));
        };
        match number.kind {
            NumberKind::U64(u) => visitor.visit_u64(u),
            NumberKind::I64(i) => visitor.visit_i64(i),
            NumberKind::BigInt { neg } => {
                let invalid = || de::Error::invalid_value(Unexpected::Str(s), &expecting);
                let Some(m) = number.integer_magnitude(s.as_bytes(), 0) else {
                    return Err(invalid());
                };
                let Some(integer) = narrow_integer(neg, m) else {
                    return Err(invalid());
                };
                integer.visit(visitor)
            },
            NumberKind::Float { .. } => {
                Err(de::Error::invalid_value(Unexpected::Str(s), &expecting))
            },
        }
    }

    fn float_key<V, T>(
        self,
        visitor: V,
        expecting: &'static str,
        convert: impl FnOnce(ScannedNumber, &[u8]) -> Result<T>,
        visit: impl FnOnce(V, T) -> Result<V::Value>,
    ) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        let s = self.key.as_str();
        let Some(number) = Self::parse_number_key(s) else {
            return Err(de::Error::invalid_value(Unexpected::Str(s), &expecting));
        };
        let invalid = || de::Error::invalid_value(Unexpected::Str(s), &expecting);
        let value = convert(number, s.as_bytes()).map_err(|_| invalid())?;
        visit(visitor, value)
    }

    fn f64_key<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.float_key(
            visitor,
            "f64",
            |number, bytes| number.to_f64(bytes, 0),
            V::visit_f64,
        )
    }

    fn f32_key<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.float_key(
            visitor,
            "f32",
            |number, bytes| number.to_f32(bytes, 0),
            V::visit_f32,
        )
    }
}

impl<'de> serde::Deserializer<'de> for MapKeyDeserializer<'de> {
    type Error = Error;

    serde::forward_to_deserialize_any! {
        char str string bytes byte_buf unit unit_struct seq tuple tuple_struct
        map struct identifier ignored_any
    }

    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.visit_string_key(visitor)
    }

    fn deserialize_option<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V>(self, _name: &'static str, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_bool<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        match self.key.as_str() {
            "true" => visitor.visit_bool(true),
            "false" => visitor.visit_bool(false),
            other => Err(de::Error::invalid_type(Unexpected::Str(other), &visitor)),
        }
    }

    fn deserialize_i8<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("i8", visitor)
    }

    fn deserialize_i16<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("i16", visitor)
    }

    fn deserialize_i32<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("i32", visitor)
    }

    fn deserialize_i64<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("i64", visitor)
    }

    fn deserialize_i128<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("i128", visitor)
    }

    fn deserialize_u8<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("u8", visitor)
    }

    fn deserialize_u16<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("u16", visitor)
    }

    fn deserialize_u32<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("u32", visitor)
    }

    fn deserialize_u64<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("u64", visitor)
    }

    fn deserialize_u128<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.int_key("u128", visitor)
    }

    fn deserialize_f32<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.f32_key(visitor)
    }

    fn deserialize_f64<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.f64_key(visitor)
    }

    fn deserialize_enum<V>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        visitor.visit_enum(KeyEnumAccess { key: self.key })
    }
}

/// Enum map keys as plain strings: unit variants only.
struct KeyEnumAccess<'de> {
    key: Str<'de>,
}

impl<'de> EnumAccess<'de> for KeyEnumAccess<'de> {
    type Error = Error;
    type Variant = KeyVariantAccess;

    fn variant_seed<V>(self, seed: V) -> Result<(V::Value, Self::Variant)>
    where
        V: DeserializeSeed<'de>,
    {
        let value = seed.deserialize(MapKeyDeserializer::new(self.key))?;
        Ok((value, KeyVariantAccess))
    }
}

struct KeyVariantAccess;

impl<'de> VariantAccess<'de> for KeyVariantAccess {
    type Error = Error;

    fn unit_variant(self) -> Result<()> {
        Ok(())
    }

    fn newtype_variant_seed<T>(self, _seed: T) -> Result<T::Value>
    where
        T: DeserializeSeed<'de>,
    {
        Err(unit_variant_error("newtype variant"))
    }

    fn tuple_variant<V>(self, _len: usize, _visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        Err(unit_variant_error("tuple variant"))
    }

    fn struct_variant<V>(self, _fields: &'static [&'static str], _visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        Err(unit_variant_error("struct variant"))
    }
}
