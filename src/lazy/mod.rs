//! Zero-DOM point lookup over strict RFC 8259 JSON.
//!
//! [`get`] and [`get_slice`] validate the complete document with an explicit
//! container stack while tracking the requested path through the structural
//! index in the same walk. Skipped scalars, strings, objects, and arrays are
//! validated but never materialized into a DOM. Errors match [`crate::from_str`]
//! in kind, offset, line, and column because validation reuses the parser's
//! stage-1 scanner, string span tables, shared string scanner, number parser,
//! and literal grammar with the same state transitions.
//!
//! Array path segments must be canonical decimal indices (`0` or digits with
//! no leading zero) fitting `usize`; any other segment misses. Object
//! segments match decoded keys exactly. Duplicate object keys resolve to the
//! last value, matching DOM lookup.

mod number;
mod path;
mod string;
mod validate;
mod value;

use validate::validate_and_locate;
pub use value::LazyValue;
use value::build_value;

use crate::{
    Error, ErrorKind, Result,
    parser::{Stage1Buffers, simd},
};

/// Look up a value by path in a JSON document.
///
/// Each path segment is an object key, or a canonical decimal array index
/// (`"0"`, `"1"`, ...) when the current value is an array. An empty path
/// selects the root value. The whole document is validated before the lookup
/// result is returned, so malformed input always yields an error even when
/// the path is absent. A missing key, non-container path step, invalid array
/// segment, or out-of-range index yields `Ok(None)`.
///
/// # Errors
///
/// Returns an error if `source` is not a valid RFC 8259 JSON document,
/// matching [`crate::from_str`] in error kind and location.
///
/// # Examples
///
/// ```
/// let doc = r#"{"users":[{"name":"Ada"},{"name":"Lin"}]}"#;
/// let name = solitary_json::get(doc, &["users", "1", "name"])
///     .unwrap()
///     .unwrap();
/// assert_eq!(name.as_str(), Some("Lin"));
/// assert_eq!(name.raw(), r#""Lin""#);
/// assert!(
///     solitary_json::get(doc, &["users", "9", "name"])
///         .unwrap()
///         .is_none()
/// );
/// ```
pub fn get<'a>(source: &'a str, path: &[&str]) -> Result<Option<LazyValue<'a>>> {
    let bytes = source.as_bytes();
    let mut bufs = Stage1Buffers::take(bytes.len());
    simd::build_index(
        bytes,
        &mut bufs.index,
        &mut bufs.spans,
        &mut bufs.dirty_spans,
    )?;
    let Some(target) =
        validate_and_locate(bytes, &bufs.index, &bufs.spans, &bufs.dirty_spans, path)?
    else {
        return Ok(None);
    };
    build_value(bytes, &bufs.index, target).map(Some)
}

/// Look up a value by path in a JSON byte slice.
///
/// Validates UTF-8 like [`crate::from_slice`], then behaves like [`get`].
///
/// # Errors
///
/// Returns an error if `source` is not valid UTF-8 or not a valid RFC 8259
/// JSON document.
///
/// # Examples
///
/// ```
/// let doc = br#"{"a": [1, 2]}"#;
/// assert_eq!(
///     solitary_json::get_slice(doc, &["a", "1"])
///         .unwrap()
///         .unwrap()
///         .as_u64(),
///     Some(2)
/// );
/// ```
pub fn get_slice<'a>(source: &'a [u8], path: &[&str]) -> Result<Option<LazyValue<'a>>> {
    let text = simdutf8::compat::from_utf8(source)
        .map_err(|e| Error::at(ErrorKind::InvalidUtf8, source, e.valid_up_to()))?;
    get(text, path)
}

#[cold]
fn syntax(message: &str, bytes: &[u8], offset: usize) -> Error {
    Error::syntax(message, bytes, offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::from_str;

    fn assert_root_matches_dom(src: &str) {
        match (get(src, &[]), from_str(src)) {
            (Ok(lazy), Ok(dom)) => {
                let lazy = lazy.unwrap_or_else(|| panic!("{src:?}: missing root value"));
                assert_eq!(lazy.is_number(), dom.is_number(), "{src:?}: is_number");
            },
            (Err(lazy), Err(dom)) => {
                assert_eq!(lazy.kind(), dom.kind(), "{src:?}: kind");
                assert_eq!(lazy.offset(), dom.offset(), "{src:?}: offset");
                assert_eq!(lazy.line(), dom.line(), "{src:?}: line");
                assert_eq!(lazy.column(), dom.column(), "{src:?}: column");
            },
            (lazy, dom) => panic!("{src:?}: lazy={lazy:?} dom={dom:?}"),
        }
    }

    #[test]
    fn number_validation_matches_dom_edges() {
        let tokens = [
            "0",
            "-0",
            "-0.0",
            "-0e0",
            "00",
            "-01",
            "+1",
            ".",
            "-",
            "1.",
            "1e",
            "1e+",
            "1e-",
            "1a",
            "1e2x",
            "1.2.3",
            "0x10",
            "1_000",
            "1e+2.3",
            "1.2e3x",
            "0.000",
            "0.0001e309",
            "1e307",
            "9.9e307",
            "1e308",
            "1.7976931348623157e308",
            "1.7976931348623158e308",
            "1.7976931348623159e308",
            "18446744073709551615",
            "18446744073709551616",
            "1e-400",
            "-1e-400",
            "0e99999999999999999999",
            "0.0e99999999999999999999",
            "1e309",
            "-1e309",
            "1e99999999999999999999",
            "-1e99999999999999999999",
            "340282366920938463463374607431768211456",
        ];
        for token in tokens {
            assert_root_matches_dom(token);
            assert_root_matches_dom(&format!("[{token}]"));
            assert_root_matches_dom(&format!("{{\"a\":{token}}}"));
        }
        for digits in [308_usize, 309, 400] {
            let token = "9".repeat(digits);
            assert_root_matches_dom(&token);
            assert_root_matches_dom(&format!("[{token}]"));
        }
    }

    #[test]
    fn number_validation_matches_dom_short_tokens() {
        let alphabet = *b"019-+.eEx ";
        let mut token = String::new();
        for len in 1..=3_usize {
            let count = alphabet.len().pow(u32::try_from(len).unwrap());
            for mut code in 0..count {
                token.clear();
                for _ in 0..len {
                    token.push(char::from(alphabet[code % alphabet.len()]));
                    code /= alphabet.len();
                }
                assert_root_matches_dom(&token);
                assert_root_matches_dom(&format!("[{token}]"));
            }
        }
    }
}
