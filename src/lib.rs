//! SIMD-accelerated strict JSON parser and serializer.
//!
//! The input grammar is RFC 8259 JSON only: no comments, trailing commas,
//! single-quoted strings, unquoted keys, or non-finite number literals.
//! Float literals whose correctly rounded `f64` overflows (such as `1e309`)
//! are rejected as [`ErrorKind::InvalidNumber`]; underflow to zero is
//! accepted.
//!
//! Parsing builds a zero-copy DOM whose clean strings borrow from the input;
//! escaped strings own an allocation.
#![cfg_attr(
    feature = "serde",
    doc = "Typed serde support lives behind the default `serde` feature in [`de`] and [`ser`]."
)]
//! ```
//! let value = solitary_json::from_str(r#"{"a":[1,2,3],"b":"text"}"#).unwrap();
//! assert_eq!(value["a"][1], solitary_json::Value::U64(2));
//! assert_eq!(value["b"].as_str(), Some("text"));
//! ```
//!
//! For single-value reads, [`get`] and [`get_slice`] validate the complete
//! document and return a [`LazyValue`] without building a DOM:
//!
//! ```
//! let doc = r#"{"config":{"port":8080,"name":"svc"}}"#;
//! let port = solitary_json::get(doc, &["config", "port"])
//!     .unwrap()
//!     .unwrap();
//! assert_eq!(port.as_u64(), Some(8080));
//! assert_eq!(port.raw(), "8080");
//! ```

mod dom_ser;
pub mod error;
mod lazy;
#[cfg(feature = "python")]
#[doc(hidden)]
pub mod pyext;
#[cfg(feature = "serde")]
pub mod ser;
pub mod value;

#[cfg(feature = "serde")]
pub mod de;

mod parser;

pub use dom_ser::{to_string, to_string_pretty, to_vec, to_vec_pretty};
pub use error::{Error, ErrorKind, Result};
pub use lazy::{LazyValue, get, get_slice};
pub use value::{MAX_DEPTH, Map, MapBuildHasher, Str, Value};

/// Parse a JSON document, borrowing string data from `s` where possible.
///
/// # Errors
///
/// Returns an error if `s` is not a valid JSON document.
pub fn from_str(s: &str) -> Result<Value<'_>> {
    parser::parse(s.as_bytes())
}

/// Parse a JSON document from raw bytes; fails if `v` is not valid UTF-8.
///
/// # Errors
///
/// Returns an error if `v` is not valid UTF-8 or not a valid JSON document.
pub fn from_slice(v: &[u8]) -> Result<Value<'_>> {
    let s = simdutf8::compat::from_utf8(v)
        .map_err(|e| Error::at(ErrorKind::InvalidUtf8, v, e.valid_up_to()))?;
    parser::parse(s.as_bytes())
}
