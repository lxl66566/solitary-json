//! Serde implementations for map values.

use core::fmt;

use super::{
    map::Map,
    node::{Str, Value},
};

impl serde::Serialize for Map<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap as _;

        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (key, value) in self {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

impl<'de> serde::Deserialize<'de> for Map<'de> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::{MapAccess, Visitor};

        struct MapVisitor;

        impl<'de> Visitor<'de> for MapVisitor {
            type Value = Map<'de>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a map")
            }

            fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                const MAX_PREALLOC_BYTES: usize = 1024 * 1024;
                let hint = access
                    .size_hint()
                    .unwrap_or(0)
                    .min(MAX_PREALLOC_BYTES / size_of::<(Str<'de>, Value<'de>)>().max(1));
                let mut map = Map::with_capacity(hint);
                while let Some((key, value)) = access.next_entry::<Str<'de>, Value<'de>>()? {
                    map.insert(key, value);
                }
                Ok(map)
            }
        }

        deserializer.deserialize_map(MapVisitor)
    }
}
