//! Serde serialization driving the shared writer in `dom_ser`, so
//! the DOM and serde paths emit byte-identical strict JSON.
//!
//! Non-finite floats serialize as `null`. `serialize_bytes` emits a JSON array
//! of byte values, matching `serde_json`.
//!
//! Map keys are rendered as quoted strings. Accepted key types match
//! `serde_json`: strings, chars, unit-variant names, booleans, all integer
//! widths (including `i128`/`u128`), finite floats, and transparent wrappers
//! (`newtype_struct`, `Some`). Non-finite floats fail with `float key must be
//! finite`; every other key type fails with `key must be a string`.
//!
//! `SerializeMap` protocol violations (a key without its value, a second key
//! before the value, a value without a key) return errors instead of emitting
//! malformed JSON. Container length hints are advisory: a zero-length hint
//! still accepts entries written later by a hand-written `Serialize` impl.
//!
//! `Serialize for Value` follows the serde data model, so nested containers
//! recurse through the target serializer. Parser-produced values are bounded
//! by [`crate::MAX_DEPTH`].
//!
//! ```
//! let text = solitary_json::ser::to_string(&vec![1, 2, 3]).unwrap();
//! assert_eq!(text, "[1,2,3]");
//! ```

#![cfg(feature = "serde")]

mod compound;
mod key;
mod serializer;
mod value;
mod write_sink;

use std::io;

use serde::{Serialize, ser};

use self::{serializer::Serializer, write_sink::WriteSink};
use crate::{
    Error, Result,
    dom_ser::{VecSink, Writer, bytes_to_string},
};

/// Map serializer failures onto [`Error::custom`], matching the
/// `serde::ser::Error` protocol.
impl ser::Error for Error {
    fn custom<T: core::fmt::Display>(msg: T) -> Self {
        Self::custom(msg.to_string())
    }
}

/// Serialize any serde value to compact JSON text.
///
/// # Errors
///
/// Returns an error if a map key is not representable or the value's
/// `Serialize` implementation fails.
pub fn to_string<T: ?Sized + Serialize>(value: &T) -> Result<String> {
    Ok(bytes_to_string(to_bytes_with::<T, false>(value)?))
}

/// Serialize any serde value to compact JSON bytes.
///
/// # Errors
///
/// Returns an error if a map key is not representable or the value's
/// `Serialize` implementation fails.
pub fn to_vec<T: ?Sized + Serialize>(value: &T) -> Result<Vec<u8>> {
    to_bytes_with::<T, false>(value)
}

/// Serialize any serde value to pretty-printed JSON text.
///
/// # Errors
///
/// Returns an error if a map key is not representable or the value's
/// `Serialize` implementation fails.
pub fn to_string_pretty<T: ?Sized + Serialize>(value: &T) -> Result<String> {
    Ok(bytes_to_string(to_bytes_with::<T, true>(value)?))
}

/// Serialize any serde value to pretty-printed JSON bytes.
///
/// # Errors
///
/// Returns an error if a map key is not representable or the value's
/// `Serialize` implementation fails.
pub fn to_vec_pretty<T: ?Sized + Serialize>(value: &T) -> Result<Vec<u8>> {
    to_bytes_with::<T, true>(value)
}

/// Serialize any serde value as compact JSON into a writer.
///
/// # Errors
///
/// Returns an error if a map key is not representable, the value's `Serialize`
/// implementation fails, or writing fails.
pub fn to_writer<W, T>(writer: W, value: &T) -> Result<()>
where
    W: io::Write,
    T: ?Sized + Serialize,
{
    to_writer_with::<W, T, false>(writer, value)
}

/// Serialize any serde value as pretty-printed JSON into a writer.
///
/// # Errors
///
/// Returns an error if a map key is not representable, the value's `Serialize`
/// implementation fails, or writing fails.
pub fn to_writer_pretty<W, T>(writer: W, value: &T) -> Result<()>
where
    W: io::Write,
    T: ?Sized + Serialize,
{
    to_writer_with::<W, T, true>(writer, value)
}

fn to_bytes_with<T, const PRETTY: bool>(value: &T) -> Result<Vec<u8>>
where
    T: ?Sized + Serialize,
{
    let mut writer = Writer::<VecSink, PRETTY>::new(VecSink::for_serialization());
    value.serialize(Serializer::<VecSink, PRETTY, false> {
        writer: &mut writer,
        sep: 0,
    })?;
    Ok(writer.out.into_vec())
}

fn to_writer_with<W, T, const PRETTY: bool>(writer: W, value: &T) -> Result<()>
where
    W: io::Write,
    T: ?Sized + Serialize,
{
    let mut writer = Writer::<WriteSink<W>, PRETTY>::new(WriteSink::new(writer));
    value.serialize(Serializer::<WriteSink<W>, PRETTY, false> {
        writer: &mut writer,
        sep: 0,
    })?;
    writer.out.finish()
}
