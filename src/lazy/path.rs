//! Path segment matching against stage-1 key classifications.

use super::{string::KeyMeta, syntax};
use crate::{Error, ErrorKind, Result, parser::scan};

#[inline]
pub(super) fn array_wanted(segment: &str) -> u32 {
    parse_index_segment(segment)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(u32::MAX)
}

fn parse_index_segment(segment: &str) -> Option<usize> {
    let bytes = segment.as_bytes();
    if bytes.is_empty() || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }
    if !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    segment.parse().ok()
}

/// Whether the JSON string opening at `open` decodes to `key`, reusing its
/// stage-1 span classification.
pub(super) fn key_matches_meta(
    bytes: &[u8],
    open: usize,
    meta: KeyMeta,
    key: &str,
) -> Result<bool> {
    match meta {
        KeyMeta::Clean(close) => Ok(clean_key_matches(bytes, open, close, key)),
        KeyMeta::Dirty(close) => escaped_key_matches(bytes, open, close, key),
        KeyMeta::Missing => Ok(scan::scan_string(bytes, open)?.value.as_str() == key),
    }
}

/// Compare a clean key's raw content against `key` with inline word loads so
/// equal-length keys avoid a libc `memcmp` call.
#[inline]
fn clean_key_matches(bytes: &[u8], open: usize, close: usize, key: &str) -> bool {
    // SAFETY: `open` and `close` are quote offsets of a stage-1 span.
    let raw = unsafe { bytes.get_unchecked(open + 1..close) };
    let key_bytes = key.as_bytes();
    if raw.len() != key_bytes.len() {
        return false;
    }
    let len = raw.len();
    let mut i = 0;
    while i + 8 <= len {
        // SAFETY: the loop bound covers both unaligned 8-byte loads.
        let a = unsafe { raw.as_ptr().add(i).cast::<u64>().read_unaligned() };
        let b = unsafe { key_bytes.as_ptr().add(i).cast::<u64>().read_unaligned() };
        if a != b {
            return false;
        }
        i += 8;
    }
    while i < len {
        // SAFETY: `i < len == raw.len() == key_bytes.len()`.
        if unsafe { *raw.get_unchecked(i) != *key_bytes.get_unchecked(i) } {
            return false;
        }
        i += 1;
    }
    true
}

/// Compare a dirty string's decoded content against `key` without allocating.
/// `close` is the closing quote offset from the stage-1 span. Escape and
/// control validation matches [`scan::scan_string`] for standalone parity.
fn escaped_key_matches(bytes: &[u8], open: usize, close: usize, key: &str) -> Result<bool> {
    let key_bytes = key.as_bytes();
    let mut pos = open + 1;
    let mut kpos = 0_usize;
    let mut matched = true;
    loop {
        if pos > close {
            return Err(Error::at_inline(ErrorKind::UnterminatedString, bytes, open));
        }
        let rest = &bytes[pos..close];
        let mut seg_len = 0_usize;
        while let Some(&b) = rest.get(seg_len) {
            if b == b'\\' || b < 0x20 {
                break;
            }
            if matched {
                if key_bytes.get(kpos) == Some(&b) {
                    kpos += 1;
                } else {
                    matched = false;
                }
            }
            seg_len += 1;
        }
        let esc = pos + seg_len;
        if esc == close {
            return Ok(matched && kpos == key_bytes.len());
        }
        match bytes[esc] {
            b'\\' => {
                let Some(&next) = bytes.get(esc + 1) else {
                    return Err(Error::at_inline(ErrorKind::UnterminatedString, bytes, open));
                };
                let simple = scan::simple_escape(next);
                if simple == 0 {
                    if next != b'u' {
                        return Err(Error::at_inline(ErrorKind::InvalidEscape, bytes, esc));
                    }
                    let (c, next_pos) = scan::decode_unicode(bytes, esc)?;
                    if matched {
                        let mut buf = [0_u8; 4];
                        let encoded = c.encode_utf8(&mut buf).as_bytes();
                        if key_bytes.get(kpos..kpos + encoded.len()) == Some(encoded) {
                            kpos += encoded.len();
                        } else {
                            matched = false;
                        }
                    }
                    pos = next_pos;
                    continue;
                }
                if matched {
                    if key_bytes.get(kpos) == Some(&simple) {
                        kpos += 1;
                    } else {
                        matched = false;
                    }
                }
                pos = esc + 2;
            },
            _ => return Err(syntax("control character in string", bytes, esc)),
        }
    }
}
