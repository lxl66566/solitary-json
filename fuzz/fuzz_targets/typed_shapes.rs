#![no_main]

//! Typed deserialization into fixed Rust shapes. The DOM targets only reach
//! `deserialize_any`; these shapes drive the rest of the typed surface:
//! structs with skipped/defaulted fields, seq/tuple access, string and
//! typed map keys with escapes, `Option`'s null probe, enum forms, 128-bit
//! integers, f32 rounding, and borrowed Cows.
//!
//! Errors are expected for shape-mismatched inputs and ignored; only panics,
//! hangs and depth overflows are bugs. Depth-capped like `de_dom_parity`.

use std::{
    borrow::Cow,
    collections::HashMap,
    fmt,
    hash::{Hash, Hasher},
};

use libfuzzer_sys::fuzz_target;
use serde::{Deserialize, Deserializer, de::Visitor};
use solitary_json_fuzz::depth;

fuzz_target!(|data: &[u8]| {
    if depth::estimate(data) > depth::MAX_PROBE {
        return;
    }
    let _ = solitary_json::de::from_slice::<OnlyA>(data);
    let _ = solitary_json::de::from_slice::<Vec<Option<u8>>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<String, i64>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<Cow<'_, str>, String>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<bool, u8>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<char, u8>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<u8, u8>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<i128, u8>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<u128, u8>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<UnitKey, u8>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<KeyWrap, u8>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<F32Key, u8>>(data);
    let _ = solitary_json::de::from_slice::<HashMap<F64Key, u8>>(data);
    let _ = solitary_json::de::from_slice::<(bool, f64, String)>(data);
    let _ = solitary_json::de::from_slice::<E>(data);
    let _ = solitary_json::de::from_slice::<i128>(data);
    let _ = solitary_json::de::from_slice::<u128>(data);
    let _ = solitary_json::de::from_slice::<f32>(data);
    let _ = solitary_json::de::from_slice::<Cow<'_, str>>(data);
    let _ = solitary_json::de::from_slice::<Borrowed<'_>>(data);
});

#[derive(Deserialize)]
#[allow(dead_code)]
struct OnlyA {
    a: u8,
    #[serde(default)]
    b: Option<u16>,
    #[serde(skip_deserializing)]
    skipped: bool,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct Borrowed<'a> {
    #[serde(borrow)]
    text: Cow<'a, str>,
    #[serde(borrow, default)]
    optional: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
enum E {
    A,
    B(u8),
    C { x: u8 },
    D(u8, u8),
}

#[derive(Deserialize, Hash, Eq, PartialEq)]
#[allow(dead_code)]
enum UnitKey {
    A,
    B,
}

#[derive(Deserialize, Hash, Eq, PartialEq)]
#[allow(dead_code)]
struct KeyWrap(u8);

macro_rules! float_key {
    ($name:ident, $ty:ty, $method:ident, $visit:ident) => {
        #[allow(dead_code)]
        struct $name($ty);

        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.0.to_bits() == other.0.to_bits()
            }
        }

        impl Eq for $name {}

        impl Hash for $name {
            fn hash<H: Hasher>(&self, state: &mut H) {
                self.0.to_bits().hash(state);
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                struct KeyVisitor;

                impl Visitor<'_> for KeyVisitor {
                    type Value = $name;

                    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                        formatter.write_str("a finite float map key")
                    }

                    fn $visit<E>(self, value: $ty) -> Result<Self::Value, E>
                    where
                        E: serde::de::Error,
                    {
                        Ok($name(value))
                    }
                }

                deserializer.$method(KeyVisitor)
            }
        }
    };
}

float_key!(F32Key, f32, deserialize_f32, visit_f32);
float_key!(F64Key, f64, deserialize_f64, visit_f64);
