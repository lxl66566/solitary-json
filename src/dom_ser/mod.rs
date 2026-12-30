//! Native DOM serialization and the shared JSON writer core.
//!
//! Output is strict RFC 8259 JSON. Non-finite floats (`NaN`, infinities) are
//! emitted as `null` so the output is always valid JSON. Keys stay
//! double-quoted; strings are emitted as UTF-8 with only the mandatory escapes
//! (`"`, `\`, control characters below `0x20`). `/` and non-ASCII characters
//! pass through unchanged.
//!
//! Pretty output uses two-space indentation, `": "` after keys, and no
//! trailing newline, matching `serde_json::to_string_pretty`. Floats format
//! through zmij (ECMAScript `Number::toString` style, `1e+300`), byte
//! compatible with serde_json versions that use zmij (>= 1.0.147).
//!
//! DOM serialization walks containers with an explicit heap stack, so nesting
//! depth does not consume call stack. The parser bounds nesting at
//! [`crate::MAX_DEPTH`]; hand-built values deeper than that still serialize.

mod cache;
mod copy;
mod digits;
mod escape;
mod formatter;
mod sink;
mod writer;

use formatter::write_streaming;
#[cfg(feature = "serde")]
pub(crate) use sink::Sink;
pub(crate) use sink::VecSink;
pub(crate) use writer::Writer;

use crate::value::Value;

/// Serialize into a byte buffer. The output is valid UTF-8 by construction:
/// passthrough only copies whole input bytes (input strings are valid UTF-8
/// and no escape can split a multi-byte sequence), and every synthesized
/// escape is ASCII.
fn write_bytes_with<const PRETTY: bool>(value: &Value<'_>) -> Vec<u8> {
    // serde_json's `to_vec` starts at 128 as well: covers small documents
    // outright; a full-size hint is not available here (the DOM does not
    // remember its source size), so larger outputs keep growing by doubling.
    let mut writer = Writer::<VecSink, PRETTY>::new(VecSink::for_serialization());
    writer.write_value(value);
    writer.out.into_vec()
}

/// Turn serialization output into a `String`: the shared tail of the text
/// entry points here and in [`crate::ser`].
pub(crate) fn bytes_to_string(bytes: Vec<u8>) -> String {
    // SAFETY: the writer's output is valid UTF-8 by construction on both the
    // DOM and the serde path (see `write_bytes_with`): passthrough copies whole
    // bytes of input strings and chars (valid UTF-8 by type, and no escape
    // can split a multi-byte sequence), every synthesized escape is ASCII,
    // and `serialize_bytes` emits numeric array elements instead of raw bytes.
    unsafe { String::from_utf8_unchecked(bytes) }
}

/// Serialize to compact JSON text.
///
/// Non-finite floats serialize as `null`.
///
/// ```
/// use solitary_json::{Map, Value, to_string};
///
/// let mut object = Map::new();
/// object.insert("a".into(), Value::I64(1));
/// object.insert("b".into(), Value::F64(f64::INFINITY));
/// assert_eq!(to_string(&Value::Object(object)), r#"{"a":1,"b":null}"#);
/// ```
#[must_use]
pub fn to_string(value: &Value<'_>) -> String {
    bytes_to_string(write_bytes_with::<false>(value))
}

/// Serialize to pretty-printed JSON text: two-space indentation, `": "` after
/// keys, newline after every container item, no trailing newline.
///
/// ```
/// use solitary_json::{Map, Value, to_string_pretty};
///
/// let mut object = Map::new();
/// object.insert("a".into(), Value::I64(1));
/// assert_eq!(to_string_pretty(&Value::Object(object)), "{\n  \"a\": 1\n}");
/// ```
#[must_use]
pub fn to_string_pretty(value: &Value<'_>) -> String {
    bytes_to_string(write_bytes_with::<true>(value))
}

/// Serialize to compact JSON bytes, byte-identical to [`to_string`].
///
/// Non-finite floats serialize as `null`.
#[must_use]
pub fn to_vec(value: &Value<'_>) -> Vec<u8> {
    write_bytes_with::<false>(value)
}

/// Serialize to pretty-printed JSON bytes, byte-identical to
/// [`to_string_pretty`].
#[must_use]
pub fn to_vec_pretty(value: &Value<'_>) -> Vec<u8> {
    write_bytes_with::<true>(value)
}

/// Streaming compact JSON by default; `{:#}` selects the pretty layout. The
/// output is byte-identical to [`to_string`] / [`to_string_pretty`].
impl core::fmt::Display for Value<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write_streaming(self, f)
    }
}
