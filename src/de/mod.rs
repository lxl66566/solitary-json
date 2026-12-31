//! Typed (serde) deserialization for strict RFC 8259 JSON.
//!
//! String scanning and escape decoding come from `parser::scan`, which borrows
//! escape-free strings from the input and owns a `String` only when escapes
//! require decoding. Number tokens come from `parser::number` (`scan` for map
//! keys, `scan_kind` for `deserialize_any`/integer/`f32` targets, and
//! `parse_prefix` for `f64` targets), which validates the strict grammar and
//! trailing token boundary, keeps integer variants while they fit
//! `u64`/`i64` (or decodes exact `u128`/`i128` magnitudes for the wide numeric
//! methods), and defers float conversion so skipped values stay unrounded and
//! `f32` targets round once directly from the decimal token.
//!
//! Visitor errors arrive through [`serde::de::Error`] as unlocated
//! [`ErrorKind::Custom`] errors; [`from_str`] attaches the current read
//! cursor with `Error::with_location`, the same cursor semantics as the
//! DOM path. Containers share [`crate::MAX_DEPTH`]; the depth check runs
//! before the visitor frame is entered. Serde deserialization recurses
//! through visitor frames, so inputs nested near `MAX_DEPTH` need a larger
//! thread stack than the default (the test suite uses 64 MiB; the fuzz
//! harness caps recursive targets at depth 200).
//!
//! # Decisions
//!
//! - Bytes targets (`deserialize_bytes`/`deserialize_byte_buf`, also reached by `serde_bytes`)
//!   accept a JSON string or a JSON array, mirroring `serde_json`; escape-free strings borrow,
//!   escaped strings hand the owned buffer to the visitor.
//! - Object keys are JSON strings. String-like targets see the key text; `bool` accepts
//!   `"true"`/`"false"`; numeric targets parse the key with the strict JSON number grammar and
//!   full-string consumption. Non-string JSON tokens cannot occur as keys.
//! - Integer literals past 128 bits raise [`ErrorKind::InvalidNumber`] for explicit integer
//!   targets; `deserialize_any` and [`Value`](crate::Value) narrow integers to `u64`/`i64` and fall
//!   back to `f64`. Float literals convert to `f64` (or directly to `f32` for `f32` targets); a
//!   conversion that overflows to infinity raises [`ErrorKind::InvalidNumber`], matching the DOM
//!   parser, while underflow to zero keeps its sign.
//! - [`Value`](crate::Value)/[`Map`](crate::Map) deserialization inserts duplicate keys through
//!   `Map::insert`: first occurrence keeps the position, last value wins.
//! - Byte classification comes from `parser::stage1::is_token_byte`; string scanning, escape
//!   decoding, and validated slices come from `parser::scan`. A trailing backslash at end of input
//!   reports `UnterminatedString` at the opening quote, matching the DOM parser. Number tokens come
//!   from `parser::number` (`scan`/`scan_kind`/`parse_prefix`): errors report `InvalidNumber` at
//!   the literal start, wide integer magnitudes are decoded through `u128` only when an integer
//!   target or key asks, and float conversion runs only when a target or `deserialize_any` reads
//!   the value (`f64` targets fuse it into `parse_prefix`).
//! - Trailing input after a complete root matches the DOM classification: a byte outside the
//!   structural, token, whitespace, and string alphabets anywhere in the suffix reports
//!   `Syntax("unexpected character")` at that byte, while an otherwise stage-1-valid suffix reports
//!   `TrailingCharacters` at its first byte. An unterminated trailing string stays
//!   `TrailingCharacters` at its first byte.

mod access;
mod deserializer;
mod error;
mod map_key;
mod number;
mod visitors;

use deserializer::Deserializer;
use error::trailing_error;
use serde::de;

use crate::{Error, ErrorKind, Result};

/// Deserialize `T` from a strict JSON document, borrowing string data where
/// possible.
///
/// # Errors
///
/// Returns an error if `s` is not valid strict JSON or does not match `T`.
///
/// # Stack
///
/// Deserialization recurses through serde visitor frames; documents nested
/// near [`crate::MAX_DEPTH`] require a larger thread stack than the default
/// (tests use 64 MiB; the fuzz harness caps recursive targets at depth 200).
pub fn from_str<'de, T>(s: &'de str) -> Result<T>
where
    T: serde::Deserialize<'de>,
{
    let bytes = s.as_bytes();
    let mut de = Deserializer::new(bytes);
    match T::deserialize(&mut de) {
        Ok(value) => {
            de.skip_ws();
            if de.pos != bytes.len() {
                return Err(trailing_error(bytes, de.pos));
            }
            Ok(value)
        },
        Err(err) => Err(de.locate(err)),
    }
}

/// Deserialize `T` from raw JSON bytes; fails if `v` is not valid UTF-8.
///
/// # Errors
///
/// Returns an error if `v` is not valid UTF-8, is not valid strict JSON, or
/// does not match `T`.
///
/// # Stack
///
/// Deserialization recurses through serde visitor frames; documents nested
/// near [`crate::MAX_DEPTH`] require a larger thread stack than the default
/// (tests use 64 MiB; the fuzz harness caps recursive targets at depth 200).
pub fn from_slice<'de, T>(v: &'de [u8]) -> Result<T>
where
    T: serde::Deserialize<'de>,
{
    let s = simdutf8::compat::from_utf8(v)
        .map_err(|e| Error::at(ErrorKind::InvalidUtf8, v, e.valid_up_to()))?;
    from_str(s)
}

/// Map serde's error protocol onto [`ErrorKind::Custom`].
impl de::Error for Error {
    fn custom<T: core::fmt::Display>(msg: T) -> Self {
        Self::custom(msg.to_string())
    }
}
