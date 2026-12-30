//! Serde serialization for DOM values and string slices.

#![allow(clippy::inline_always)]

use serde::{
    Serialize,
    ser::{SerializeMap as _, SerializeSeq as _},
};

use crate::value::{Map, Str, Value};

/// Serializes as a JSON string, matching the DOM writer.
impl Serialize for Str<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

/// The DOM serializes through the same wire format as [`crate::to_string`];
/// routing it through any serde serializer (including `serde_json`'s) yields
/// the identical DOM representation. Non-finite floats serialize as `null` on
/// both paths. Container nesting recurses through the target serializer;
/// parser-produced values are bounded by [`crate::MAX_DEPTH`].
impl Serialize for Value<'_> {
    /// Inlines the scalar dispatch so only nested containers pay a call; the
    /// bulk of a document is scalars at the innermost loop level.
    #[inline(always)]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        if let Value::Object(members) = self {
            return serialize_object(members, serializer);
        }
        match self {
            Value::Null => serializer.serialize_unit(),
            Value::Bool(b) => serializer.serialize_bool(*b),
            Value::I64(n) => serializer.serialize_i64(*n),
            Value::U64(n) => serializer.serialize_u64(*n),
            Value::F64(n) => serializer.serialize_f64(*n),
            Value::Str(s) => serializer.serialize_str(s.as_str()),
            Value::Array(items) if items.is_empty() => serializer.serialize_seq(Some(0))?.end(),
            Value::Array(items) => serialize_array(items, serializer),
            Value::Object(_) => unreachable!(),
        }
    }
}

fn serialize_array<S>(items: &[Value<'_>], serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    let mut seq = serializer.serialize_seq(Some(items.len()))?;
    for item in items {
        seq.serialize_element(item)?;
    }
    seq.end()
}

fn serialize_object<S>(members: &Map<'_>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    let mut map = serializer.serialize_map(Some(members.len()))?;
    for (key, value) in members {
        map.serialize_key(key)?;
        map.serialize_value(value)?;
    }
    map.end()
}
