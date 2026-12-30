//! Stage 1: structural indexer.
//!
//! Contract that every backend (the scalar scan and every SIMD level
//! dispatched in [`super::simd`]) must uphold:
//!
//! - `build_index` appends strictly ascending byte offsets into `bytes`.
//! - An offset is emitted for:
//!   - every structural byte outside strings: `{` `}` `[` `]` `,` `:`;
//!   - the opening quote of every string;
//!   - the first byte of every bare token: a maximal run of token bytes (ASCII `!`..=`~` excluding
//!     `"` and structural bytes). Number and literal grammar is validated in stage 2.
//! - Whitespace is exactly the RFC 8259 set: space, tab, LF, CR.
//! - Validation performed here, returning `Err` at the offending offset:
//!   - any byte outside strings that is not whitespace, structural, quote, or a token byte (control
//!     bytes other than whitespace, DEL, and all non-ASCII bytes);
//!   - an unterminated string.
//! - Inside strings stage 1 only locates the closing quote, honoring backslash escapes; escape and
//!   control-byte validation happens in stage 2.
//! - Side tables: every string records `Span { open, close }` with its opening- and closing-quote
//!   offsets in ascending `open` order. Clean strings (no backslash and no raw control byte `<
//!   0x20` between the quotes) go to `spans`; all others go to `dirty_spans`. Stage 2 borrows a
//!   clean spanned string's content directly instead of re-scanning it, and validates a dirty
//!   string up to its known closing offset while still checking every escape and control byte and
//!   sizing the unescaped output from the exact content length. A string missing its span takes the
//!   full parsing path, so over-conservative marking is only slower, never wrong.

use memchr::memchr2;

use crate::{Error, ErrorKind, Result, parser::error_at};

/// A string recorded by stage 1: the string opening at `open` closes at
/// `close` (both quote offsets). Clean spans have content
/// `bytes[open + 1..close]` with no backslash and no raw control byte; dirty
/// spans record the closing offset so stage 2 can validate to the known end
/// and reserve the exact unescaped output bound.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Span {
    pub(crate) open: u32,
    pub(crate) close: u32,
}

/// Reject inputs whose offsets do not fit `u32`.
pub(crate) fn check_input_len(bytes: &[u8]) -> Result<()> {
    if bytes.len() > u32::MAX as usize {
        return Err(Error::syntax(
            "input larger than 4 GiB is not supported",
            bytes,
            0,
        ));
    }
    Ok(())
}

/// Append structural offsets for `bytes` to `index`, clean-string spans to
/// `spans`, and dirty-string spans to `dirty_spans`.
///
/// Canonical scalar reference: the production path on targets with no
/// supported vector ISA and the differential-test oracle for the SIMD
/// kernels in [`super::simd`]; elsewhere the parser routes through the SIMD
/// dispatch instead.
pub(crate) fn build_index(
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    check_input_len(bytes)?;
    scan_scalar(bytes, 0, false, index, spans, dirty_spans)
}

/// The canonical scalar scan from byte `i`, with an `in_token` carry so the
/// SIMD kernels can hand off mid-token-run at block boundaries. When
/// `in_token` is false the loop body is the plain decision-point loop;
/// callers enforce the 4 GiB length limit.
#[allow(clippy::cast_possible_truncation)] // guarded by check_input_len in callers
pub(crate) fn scan_scalar(
    bytes: &[u8],
    mut i: usize,
    in_token: bool,
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    if in_token {
        // Finish the token run that the vector part started: consume it
        // without emitting (its start was already emitted).
        i = token_end(bytes, i);
    }
    while i < bytes.len() {
        // SAFETY: `i < bytes.len()` is the loop condition.
        let b = unsafe { *bytes.get_unchecked(i) };
        let flags = CLASSES[b as usize];
        if flags & class::STRUCTURAL != 0 {
            index.push(i as u32);
            i += 1;
        } else if flags & class::QUOTE != 0 {
            index.push(i as u32);
            let (end, clean) = skip_string(bytes, i)?;
            let span = Span {
                open: i as u32,
                close: (end - 1) as u32,
            };
            if clean {
                spans.push(span);
            } else {
                dirty_spans.push(span);
            }
            i = end;
        } else if flags & class::WS != 0 {
            i += 1;
        } else if flags & class::TOKEN != 0 {
            index.push(i as u32);
            i = token_end(bytes, i);
        } else {
            return Err(Error::syntax("unexpected character", bytes, i));
        }
    }
    Ok(())
}

/// End of the bare token run starting at `start`: the first position whose
/// byte is not a token byte.
#[must_use]
pub(crate) fn token_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && CLASSES[bytes[i] as usize] & class::TOKEN != 0 {
        i += 1;
    }
    i
}

/// Byte-class bit flags shared by the hot byte scans of both stages; see
/// [`CLASSES`].
pub(crate) mod class {
    /// Bare token byte: ASCII `!`..=`~` excluding quote and structural bytes.
    pub const TOKEN: u8 = 0x01;
    /// Structural byte: `{` `}` `[` `]` `,` `:`.
    pub const STRUCTURAL: u8 = 0x02;
    /// Double quote.
    pub const QUOTE: u8 = 0x04;
    /// RFC 8259 whitespace: space, tab, LF, CR.
    pub const WS: u8 = 0x08;
}

/// 256-entry byte classification: `CLASSES[b] & class::TOKEN != 0` etc.
pub(crate) static CLASSES: [u8; 256] = build_classes();

#[allow(clippy::cast_possible_truncation)] // b is the loop index, 0..=255
const fn build_classes() -> [u8; 256] {
    let mut t = [0_u8; 256];
    let mut b = 0_usize;
    while b < 256 {
        let c = b as u8;
        let mut v = 0_u8;
        let structural = matches!(c, b'{' | b'}' | b'[' | b']' | b',' | b':');
        if structural {
            v |= class::STRUCTURAL;
        }
        if c == b'"' {
            v |= class::QUOTE;
        }
        if matches!(c, b' ' | b'\t' | b'\n' | b'\r') {
            v |= class::WS;
        }
        if matches!(c, 0x21..=0x7e) && c != b'"' && !structural {
            v |= class::TOKEN;
        }
        t[b] = v;
        b += 1;
    }
    t
}

/// Whether `b` continues a bare token run.
#[must_use]
pub(crate) fn is_token_byte(b: u8) -> bool {
    CLASSES[b as usize] & class::TOKEN != 0
}

/// Position just past the string whose opening quote is at `open`, with its
/// cleanliness flag; see [`skip_string_tail`].
pub(crate) fn skip_string(bytes: &[u8], open: usize) -> Result<(usize, bool)> {
    skip_string_tail(bytes, open, open + 1, false, true)
}

/// Scalar string skip from `i` with an incoming escape-parity flag (used
/// when a vector skip ends mid-escape), returning `(end, clean)`: `end` is
/// just past the closing quote, and `clean` (carried in, carried out) marks
/// content with neither a backslash nor a control byte so far. A clean
/// string needs no escape validation and no control-byte re-check, so stage
/// 2 can use the recorded extent instead of re-scanning. The test is
/// conservative, costing only the fast path.
pub(crate) fn skip_string_tail(
    bytes: &[u8],
    open: usize,
    mut i: usize,
    escaped: bool,
    mut clean: bool,
) -> Result<(usize, bool)> {
    let len = bytes.len();
    if escaped {
        // The pending backslash (the vector part's last byte) consumes
        // exactly the byte at `i`, whatever it is. A pending escape implies
        // a backslash in the vector part, which already cleared `clean`.
        if i >= len {
            return Err(error_at(ErrorKind::UnterminatedString, bytes, open));
        }
        i += 1;
    }
    loop {
        if i >= len {
            return Err(error_at(ErrorKind::UnterminatedString, bytes, open));
        }
        let Some(hit) = memchr2(b'"', b'\\', &bytes[i..]) else {
            return Err(error_at(ErrorKind::UnterminatedString, bytes, open));
        };
        let at = i + hit;
        if clean && bytes[i..at].iter().any(|&b| b < 0x20) {
            clean = false;
        }
        if bytes[at] == b'"' {
            return Ok((at + 1, clean));
        }
        // The backslash itself disqualifies the span and consumes the byte
        // after it; a dangling backslash reaches the end check above.
        clean = false;
        i = at + 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(input: &str) -> Vec<u32> {
        let mut v = Vec::new();
        build_index(input.as_bytes(), &mut v, &mut Vec::new(), &mut Vec::new()).unwrap();
        v
    }

    fn spans(input: &str) -> (Vec<Span>, Vec<Span>) {
        let mut v = Vec::new();
        let mut clean = Vec::new();
        let mut dirty = Vec::new();
        build_index(input.as_bytes(), &mut v, &mut clean, &mut dirty).unwrap();
        (clean, dirty)
    }

    fn err(input: &[u8]) -> Error {
        let mut v = Vec::new();
        build_index(input, &mut v, &mut Vec::new(), &mut Vec::new()).unwrap_err()
    }

    #[test]
    fn empty_and_whitespace_only_emit_nothing() {
        assert_eq!(idx(""), Vec::<u32>::new());
        assert_eq!(idx(" \t\r\n"), Vec::<u32>::new());
    }

    #[test]
    fn structurals_are_emitted_in_order() {
        assert_eq!(idx("{},[]:"), vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn tokens_are_single_entries() {
        assert_eq!(idx("true"), vec![0]);
        assert_eq!(idx("-1.5e+2 0"), vec![0, 8]);
        assert_eq!(idx("1,2"), vec![0, 1, 2]);
    }

    #[test]
    fn strings_emit_opening_quote_only() {
        assert_eq!(idx(r#""abc""#), vec![0]);
        assert_eq!(idx(r#""a\"b" "#), vec![0]);
        // Structural bytes inside strings are not indexed.
        assert_eq!(idx(r#""{},:[]""#), vec![0]);
        assert_eq!(idx(r#"["a", "b"]"#), vec![0, 1, 4, 6, 9]);
    }

    #[test]
    fn string_spans() {
        let sp = |o: u32, c: u32| Span { open: o, close: c };
        assert_eq!(spans(r#""abc""#), (vec![sp(0, 4)], vec![]));
        assert_eq!(spans(r#""""#), (vec![sp(0, 1)], vec![]));
        assert_eq!(spans(r#"["a", "b"]"#), (vec![sp(1, 3), sp(6, 8)], vec![]));
        // Escapes and raw controls move to the dirty table with the same extent.
        assert_eq!(spans(r#""a\"b""#), (vec![], vec![sp(0, 5)]));
        assert_eq!(spans("\"a\nb\""), (vec![], vec![sp(0, 4)]));
        assert_eq!(spans("\"a\x01b\""), (vec![], vec![sp(0, 4)]));
        // Raw UTF-8 is legal content: still clean.
        assert_eq!(spans("\"a\u{2028}b\""), (vec![sp(0, 6)], vec![]));
        assert_eq!(spans("\"日本語\""), (vec![sp(0, 10)], vec![]));
        // Ascending by opening quote within each table.
        assert_eq!(spans(r#"{"a": "b"}"#), (vec![sp(1, 3), sp(6, 8)], vec![]));
        assert_eq!(
            spans(r#"["x\ny", "ok", "\u0041"]"#),
            (vec![sp(9, 12)], vec![sp(1, 6), sp(15, 22)])
        );
    }

    #[test]
    fn json5_whitespace_and_bytes_are_rejected_outside_strings() {
        for bad in [
            &b"1\x0b2"[..],
            &b"1\x0c2"[..],
            &b"1\x002"[..],
            &b"1\x7f2"[..],
            &b"1\xc2\xa02"[..],
        ] {
            assert!(
                matches!(err(bad).kind(), ErrorKind::Syntax(_)),
                "{bad:02x?}"
            );
        }
    }

    #[test]
    fn unterminated_strings() {
        assert_eq!(err(b"\"abc").kind(), &ErrorKind::UnterminatedString);
        assert_eq!(err(b"\"a\\").kind(), &ErrorKind::UnterminatedString);
        assert_eq!(err(b"\"a\\\"").offset(), 0);
    }

    /// Naive reference for the scalar skip: `(end, clean)` or `None` when
    /// unterminated. Content is clean when it has no backslash and no raw
    /// control byte before the closer.
    fn naive_skip(bytes: &[u8], open: usize) -> Option<(usize, bool)> {
        let mut i = open + 1;
        let mut clean = true;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'"' {
                return Some((i + 1, clean));
            }
            if b == b'\\' {
                clean = false;
                i += 2;
                continue;
            }
            if b < 0x20 {
                clean = false;
            }
            i += 1;
        }
        None
    }

    /// State (pending escape, cleanliness) at `start` when scanning naively
    /// from `open`.
    fn naive_state_at(bytes: &[u8], open: usize, start: usize) -> (bool, bool) {
        let mut i = open + 1;
        let mut clean = true;
        let mut escaped = false;
        while i < start && i <= bytes.len() {
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            let Some(&b) = bytes.get(i) else { break };
            if b == b'"' {
                break;
            }
            if b == b'\\' {
                clean = false;
                escaped = true;
                i += 1;
                continue;
            }
            if b < 0x20 {
                clean = false;
            }
            i += 1;
        }
        (escaped, clean)
    }

    #[test]
    fn skip_string_tail_matches_naive() {
        // Exhaustive over short bodies with quote/backslash/control bytes at
        // every position, and every possible scalar resume point.
        let alphabet = *b"a\"\\\n\x1f\xc3";
        for len in 0..5_usize {
            let count = alphabet.len().pow(u32::try_from(len).unwrap());
            for mut code in 0..count {
                let mut bytes = vec![b'"'];
                for _ in 0..len {
                    bytes.push(alphabet[code % alphabet.len()]);
                    code /= alphabet.len();
                }
                bytes.push(b'"');
                let expected = naive_skip(&bytes, 0);
                assert_eq!(skip_string(&bytes, 0).ok(), expected, "full {bytes:02x?}");
                let max_start = expected.map_or(bytes.len(), |(end, _)| end - 1);
                for start in 1..=max_start {
                    let (escaped, clean) = naive_state_at(&bytes, 0, start);
                    let got = skip_string_tail(&bytes, 0, start, escaped, clean);
                    assert_eq!(got.ok(), expected, "resume {bytes:02x?} at {start}");
                }
            }
        }
    }
}
