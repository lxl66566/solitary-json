//! Strict RFC 8259 string scanning and escape decoding.
//!
//! The DOM parser's dirty-span path, lazy lookup, and the typed deserializer
//! share these primitives. Scanning borrows escape-free strings directly from
//! the input and allocates an owned decoded buffer only when an escape is
//! present.
//! Error kinds and offsets are part of the contract: an unterminated string
//! reports its opening quote (a backslash as the final input byte leaves the
//! string unterminated), a raw control byte reports that byte, and malformed
//! escapes report their backslash.

mod escape;
#[cfg(test)]
mod tests;

pub(crate) use escape::{SIMPLE_ESCAPES, decode_unicode, simple_escape};
use escape::{Unescape, copy_bytes, decode_escape_bounded, decode_escape_into, validate_escape};

use crate::{Error, ErrorKind, Result, parser::error_at, value::Str};

/// A scanned strict JSON string and the offset just past its closing quote.
#[derive(Debug)]
pub(crate) struct ScannedString<'a> {
    pub(crate) value: Str<'a>,
    pub(crate) end: usize,
}

/// UTF-8 slice of `bytes[a..b]`.
///
/// Unchecked in release: every input reaching the parser is valid UTF-8
/// (`from_str` receives a `&str`, `from_slice` validates at entry), and both
/// ends of every slice taken here are either ASCII bytes or positions
/// produced by the scanner, which consumes whole bytes.
pub(crate) fn str_slice(bytes: &[u8], a: usize, b: usize) -> &str {
    debug_assert!(a <= b && b <= bytes.len());
    // SAFETY: every caller passes a scanned range within `bytes`, and the
    // input is valid UTF-8 by the module contract.
    let raw = unsafe { core::slice::from_raw_parts(bytes.as_ptr().add(a), b - a) };
    debug_assert!(core::str::from_utf8(raw).is_ok());
    // SAFETY: `raw` is valid UTF-8 as above.
    unsafe { core::str::from_utf8_unchecked(raw) }
}

/// Scan the strict JSON string whose opening quote is at `open`.
///
/// Escape-free strings borrow `bytes[open + 1..close]`. Any escape
/// materializes an owned decoded buffer immediately, initially sized to the
/// raw prefix before that escape or at least 32 bytes. Errors match the DOM
/// parser's strict string rules for kind and offset.
#[inline(always)]
#[allow(clippy::inline_always)] // avoids the per-string Result frame on the clean path
pub(crate) fn scan_string(bytes: &[u8], open: usize) -> Result<ScannedString<'_>> {
    let start = open + 1;
    let len = bytes.len();
    // Most keys and short values end within the first three words. Scan
    // them inline so a hit dispatches directly and a miss falls into the
    // block scanner without a sentinel round trip.
    let hit = if start + 8 <= len {
        // SAFETY: `start + 8 <= len` covers the unaligned load.
        let word =
            u64::from_le(unsafe { bytes.as_ptr().add(start).cast::<u64>().read_unaligned() });
        let m = interest_mask(word);
        if m != 0 {
            #[allow(clippy::cast_possible_truncation)]
            let offset = (m.trailing_zeros() / 8) as usize;
            start + offset
        } else if start + 16 <= len {
            // SAFETY: `start + 16 <= len` covers the second unaligned load.
            let word = u64::from_le(unsafe {
                bytes.as_ptr().add(start + 8).cast::<u64>().read_unaligned()
            });
            let m = interest_mask(word);
            if m != 0 {
                #[allow(clippy::cast_possible_truncation)]
                let offset = (m.trailing_zeros() / 8) as usize;
                start + 8 + offset
            } else if start + 24 <= len {
                // SAFETY: `start + 24 <= len` covers the third unaligned load.
                let word = u64::from_le(unsafe {
                    bytes
                        .as_ptr()
                        .add(start + 16)
                        .cast::<u64>()
                        .read_unaligned()
                });
                let m = interest_mask(word);
                if m != 0 {
                    #[allow(clippy::cast_possible_truncation)]
                    let offset = (m.trailing_zeros() / 8) as usize;
                    start + 16 + offset
                } else {
                    let Some(hit) = find_interest(bytes, start + 24) else {
                        return Err(unterminated(bytes, open));
                    };
                    hit
                }
            } else {
                let Some(hit) = find_interest(bytes, start + 16) else {
                    return Err(unterminated(bytes, open));
                };
                hit
            }
        } else {
            let Some(hit) = find_interest(bytes, start + 8) else {
                return Err(unterminated(bytes, open));
            };
            hit
        }
    } else {
        let Some(hit) = find_interest(bytes, start) else {
            return Err(unterminated(bytes, open));
        };
        hit
    };
    // SAFETY: the scans only return offsets below `bytes.len()`.
    match unsafe { *bytes.get_unchecked(hit) } {
        b'"' => Ok(ScannedString {
            value: Str::Static(str_slice(bytes, start, hit)),
            end: hit + 1,
        }),
        b'\\' => scan_escaped(bytes, open, start, hit),
        _ => Err(control_char(bytes, hit)),
    }
}

/// Continue a string whose first escape starts at `first_escape`.
#[inline]
fn scan_escaped(
    bytes: &[u8],
    open: usize,
    start: usize,
    first_escape: usize,
) -> Result<ScannedString<'_>> {
    let mut u = Unescape::new_owned(bytes, start, first_escape, (first_escape - start).max(32));
    let mut i = first_escape;
    let len = bytes.len();
    loop {
        i = decode_escape_into::<false>(bytes, i, &mut u, open)?;
        // Scan the next words inline before delegating to the block scanner.
        let found = if i + 8 <= len {
            // SAFETY: `i + 8 <= len` covers the unaligned load.
            let word =
                u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
            let m = interest_mask(word);
            if m != 0 {
                #[allow(clippy::cast_possible_truncation)]
                let offset = (m.trailing_zeros() / 8) as usize;
                i + offset
            } else if i + 16 <= len {
                // SAFETY: `i + 16 <= len` covers the second unaligned load.
                let word = u64::from_le(unsafe {
                    bytes.as_ptr().add(i + 8).cast::<u64>().read_unaligned()
                });
                let m = interest_mask(word);
                if m != 0 {
                    #[allow(clippy::cast_possible_truncation)]
                    let offset = (m.trailing_zeros() / 8) as usize;
                    i + 8 + offset
                } else {
                    let Some(found) = find_interest(bytes, i + 16) else {
                        return Err(unterminated(bytes, open));
                    };
                    found
                }
            } else {
                let Some(found) = find_interest(bytes, i + 8) else {
                    return Err(unterminated(bytes, open));
                };
                found
            }
        } else {
            let Some(found) = find_interest(bytes, i) else {
                return Err(unterminated(bytes, open));
            };
            found
        };
        // SAFETY: `found` comes from the word scans and `find_interest`,
        // which only return offsets below `bytes.len()`.
        match unsafe { *bytes.get_unchecked(found) } {
            b'"' => {
                u.push_raw::<false>(i, found);
                return Ok(ScannedString {
                    value: u.finish(),
                    end: found + 1,
                });
            },
            b'\\' => {
                u.push_raw::<false>(i, found);
                i = found;
            },
            _ => return Err(control_char(bytes, found)),
        }
    }
}

/// Validate the strict JSON string whose opening quote is at `open` without
/// materializing its decoded content. Returns the offset just past the
/// closing quote.
#[inline]
pub(crate) fn scan_string_end(bytes: &[u8], open: usize) -> Result<usize> {
    let mut i = open + 1;
    loop {
        let Some(hit) = find_interest(bytes, i) else {
            return Err(unterminated(bytes, open));
        };
        // SAFETY: `find_interest` only returns offsets below `bytes.len()`.
        match unsafe { *bytes.get_unchecked(hit) } {
            b'"' => return Ok(hit + 1),
            b'\\' => i = validate_escape(bytes, hit, open)?,
            _ => return Err(control_char(bytes, hit)),
        }
    }
}

/// Parse a dirty string whose closing quote `close` is already known from
/// stage 1. The content is scanned for backslashes and raw control bytes
/// only: the closing quote needs no search, and reaching `close` finishes the
/// string directly. Unescaping never expands past the raw content length
/// `close - open - 1`, so the first escape allocates that bound up front and
/// the remaining writes skip capacity checks.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps escape decoding in the string hot path
pub(crate) fn scan_string_to_close(bytes: &[u8], open: usize, close: usize) -> Result<Str<'_>> {
    let start = open + 1;
    let capacity = close - start;
    // Locate the first backslash or control byte. When it sits in the first
    // eight content bytes (the common dirty case) the same word supplies the
    // raw prefix copy after allocation.
    let (first, prefix_word) = if start + 8 <= close {
        // SAFETY: the bound covers the unaligned load inside the content.
        let w = u64::from_le(unsafe { bytes.as_ptr().add(start).cast::<u64>().read_unaligned() });
        let m = dirty_mask(w);
        if m != 0 {
            #[allow(clippy::cast_possible_truncation)]
            let k = (m.trailing_zeros() / 8) as usize;
            (start + k, Some(w))
        } else if start + 16 <= close {
            // The first eight bytes are clean; check the next word before
            // falling back to the general scan.
            // SAFETY: the bound covers the second unaligned load.
            let w = u64::from_le(unsafe {
                bytes.as_ptr().add(start + 8).cast::<u64>().read_unaligned()
            });
            let m = dirty_mask(w);
            if m != 0 {
                #[allow(clippy::cast_possible_truncation)]
                let k = (m.trailing_zeros() / 8) as usize;
                (start + 8 + k, None)
            } else {
                let Some(first) = find_dirty_interest(bytes, start + 16, close) else {
                    return Ok(Str::Static(str_slice(bytes, start, close)));
                };
                (first, None)
            }
        } else {
            let Some(first) = find_dirty_interest(bytes, start + 8, close) else {
                return Ok(Str::Static(str_slice(bytes, start, close)));
            };
            (first, None)
        }
    } else if start >= close {
        return Ok(Str::Static(str_slice(bytes, start, close)));
    } else if start + 8 <= bytes.len() {
        // SAFETY: the load fits in the input; lanes past `close` are masked.
        let w = u64::from_le(unsafe { bytes.as_ptr().add(start).cast::<u64>().read_unaligned() });
        let m = dirty_mask(w) & ((1_u64 << (capacity * 8)) - 1);
        if m == 0 {
            return Ok(Str::Static(str_slice(bytes, start, close)));
        }
        #[allow(clippy::cast_possible_truncation)]
        let k = (m.trailing_zeros() / 8) as usize;
        (start + k, None)
    } else {
        // SAFETY: `start < close <= bytes.len()`.
        let tail = unsafe { bytes.get_unchecked(start..close) };
        let Some(k) = tail.iter().position(|&b| b == b'\\' || b < 0x20) else {
            return Ok(Str::Static(str_slice(bytes, start, close)));
        };
        (start + k, None)
    };
    // SAFETY: the search only returns offsets below `close`.
    if unsafe { *bytes.get_unchecked(first) } != b'\\' {
        return Err(control_char(bytes, first));
    }
    let mut out = Vec::with_capacity(capacity);
    let base: *mut u8 = out.as_mut_ptr();
    let dst_end = base as usize + capacity;
    let mut dst = base;
    if let Some(w) = prefix_word {
        // SAFETY: `prefix_word` is set only when `capacity >= 8`; the bytes
        // past `first - start` are overwritten by later writes or remain
        // outside the final length.
        unsafe {
            base.cast::<u64>().write_unaligned(w);
            dst = base.add(first - start);
        }
    } else if first > start {
        let prefix = first - start;
        // SAFETY: the raw prefix before the first escape is inside the input
        // and fits the output allocation above.
        unsafe {
            copy_bytes(bytes.as_ptr().add(start), dst, prefix);
            dst = dst.add(prefix);
        }
    }
    let mut i = first;
    loop {
        i = decode_escape_bounded(bytes, i, &mut dst)?;
        debug_assert!(i <= close);
        let (next, found) = copy_dirty_until_interest(bytes, i, close, dst, dst_end);
        dst = next;
        let Some(found) = found else {
            break;
        };
        // SAFETY: `copy_dirty_until_interest` only returns offsets below `close`.
        if unsafe { *bytes.get_unchecked(found) } != b'\\' {
            return Err(control_char(bytes, found));
        }
        i = found;
    }
    // SAFETY: `dst` stays within the allocation, so the difference is the
    // initialized prefix length.
    let written = dst as usize - base as usize;
    debug_assert!(written <= capacity);
    // SAFETY: `written` bytes have been initialized, and raw input segments
    // plus decoded escapes always form valid UTF-8.
    unsafe {
        out.set_len(written);
        Ok(Str::Dynamic(String::from_utf8_unchecked(out)))
    }
}

/// Scan raw content `from..end`, copying bytes before the first backslash or
/// control byte into the output at `dst`. A full word is stored before
/// narrowing to the hit offset; later writes overwrite the speculative tail,
/// which stays inside the allocation because unescaping never expands past
/// the raw content length. Returns the advanced output pointer and the hit
/// offset, or `None` after copying through `end`.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps raw segment scanning and copying in the dirty string loop
fn copy_dirty_until_interest(
    bytes: &[u8],
    from: usize,
    end: usize,
    mut dst: *mut u8,
    dst_end: usize,
) -> (*mut u8, Option<usize>) {
    let mut i = from;
    while i + 8 <= end {
        // SAFETY: `i + 8 <= end <= bytes.len()` covers the load, and the
        // output allocation has room because `dst` never trails the consumed
        // raw offset by less than the remaining raw length.
        let w = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let m = dirty_mask(w);
        // SAFETY: the full word fits the output allocation by the invariant
        // above.
        unsafe { dst.cast::<u64>().write_unaligned(w) };
        if m != 0 {
            #[allow(clippy::cast_possible_truncation)]
            let k = (m.trailing_zeros() / 8) as usize;
            // SAFETY: `k < 8`, so the result stays inside the allocation.
            return (unsafe { dst.add(k) }, Some(i + k));
        }
        // SAFETY: the loop bound keeps `dst + 8` inside the allocation.
        dst = unsafe { dst.add(8) };
        i += 8;
    }
    let rem = end - i;
    if rem == 0 {
        return (dst, None);
    }
    if i + 8 <= bytes.len() {
        // SAFETY: `i + 8 <= bytes.len()` covers the load; lanes at or past
        // `end` are masked out below.
        let w = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let m = dirty_mask(w) & ((1_u64 << (rem * 8)) - 1);
        #[allow(clippy::cast_possible_truncation)]
        let k = if m != 0 {
            (m.trailing_zeros() / 8) as usize
        } else {
            rem
        };
        if dst_end - dst as usize >= 8 {
            // SAFETY: the room check keeps the full word inside the output
            // allocation; the bytes past `k` are overwritten by later writes
            // or left outside the final length.
            unsafe { dst.cast::<u64>().write_unaligned(w) };
        } else if k != 0 {
            // SAFETY: `k <= rem` raw bytes fit the remaining output room.
            unsafe { copy_bytes(bytes.as_ptr().add(i), dst, k) };
        }
        // SAFETY: `k <= rem < 8` and the room covers `k` bytes.
        let next = unsafe { dst.add(k) };
        return (next, (m != 0).then_some(i + k));
    }
    // Near the end of input the word load would run past `bytes`; scan the
    // few remaining bytes directly.
    // SAFETY: `i < end <= bytes.len()`.
    let tail = unsafe { bytes.get_unchecked(i..end) };
    let k = tail
        .iter()
        .position(|&b| b == b'\\' || b < 0x20)
        .unwrap_or(rem);
    if k != 0 {
        // SAFETY: `k <= rem` raw bytes fit the remaining output room.
        unsafe { copy_bytes(bytes.as_ptr().add(i), dst, k) };
    }
    // SAFETY: `k <= rem < 8` and the room covers `k` bytes.
    let next = unsafe { dst.add(k) };
    (next, (k != rem).then_some(i + k))
}

/// Cold syntax error for a raw control byte inside a string.
#[cold]
#[inline(never)]
fn control_char(bytes: &[u8], offset: usize) -> Error {
    Error::syntax("control character in string", bytes, offset)
}

/// Cold error for a string missing its closing quote.
#[cold]
#[inline(never)]
fn unterminated(bytes: &[u8], open: usize) -> Error {
    error_at(ErrorKind::UnterminatedString, bytes, open)
}

/// Lane mask for bytes that are a quote, a backslash, or a control byte
/// (`< 0x20`). Quote and backslash have the high bit clear, so masking their
/// equality flags with `!word` is equivalent to masking with `!x` per lane.
const fn interest_mask(word: u64) -> u64 {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIBITS: u64 = 0x8080_8080_8080_8080;
    const BACKSLASH: u64 = 0x5c5c_5c5c_5c5c_5c5c;
    const QUOTE: u64 = 0x2222_2222_2222_2222;
    const CONTROL_BIAS: u64 = 0x2020_2020_2020_2020;

    ((word ^ QUOTE).wrapping_sub(ONES)
        | (word ^ BACKSLASH).wrapping_sub(ONES)
        | word.wrapping_sub(CONTROL_BIAS))
        & !word
        & HIBITS
}

/// First byte of interest within the next eight bytes, or `usize::MAX` when
/// none is present there or near the end of input. Test-only reference for the
/// inline first-word check in [`scan_string`].
#[cfg(test)]
#[inline]
fn find_interest8(bytes: &[u8], from: usize) -> usize {
    if from + 8 <= bytes.len() {
        // SAFETY: `from + 8 <= bytes.len()`.
        let word = u64::from_le(unsafe { bytes.as_ptr().add(from).cast::<u64>().read_unaligned() });
        let m = interest_mask(word);
        if m != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return from + (m.trailing_zeros() / 8) as usize;
        }
        return usize::MAX;
    }
    find_interest(bytes, from).unwrap_or(usize::MAX)
}

/// Offset of the first byte of interest to the string scanner at or after
/// `from`: the closing quote, a backslash, or a control byte (`< 0x20`).
/// SWAR scans two 8-byte words per iteration; the scalar tail handles the
/// last partial block.
#[inline(never)]
fn find_interest(bytes: &[u8], from: usize) -> Option<usize> {
    if from >= bytes.len() {
        return None;
    }
    let mut i = from;
    while i + 16 <= bytes.len() {
        // SAFETY: the loop bound guarantees both 8-byte loads stay inside
        // the slice; `from_le` pins lane order across hosts.
        let w0 = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let m0 = interest_mask(w0);
        if m0 != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return Some(i + (m0.trailing_zeros() / 8) as usize);
        }
        // SAFETY: `i + 16 <= bytes.len()` covers the second load.
        let w1 = u64::from_le(unsafe { bytes.as_ptr().add(i + 8).cast::<u64>().read_unaligned() });
        let m1 = interest_mask(w1);
        if m1 != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return Some(i + 8 + (m1.trailing_zeros() / 8) as usize);
        }
        i += 16;
    }
    // SAFETY: `i < bytes.len()` after the block loop.
    let tail = unsafe { bytes.get_unchecked(i..) };
    tail.iter()
        .position(|&b| b == b'"' || b == b'\\' || b < 0x20)
        .map(|k| i + k)
}

/// Lane mask for bytes that are a backslash or a control byte (`< 0x20`).
const fn dirty_mask(w: u64) -> u64 {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIBITS: u64 = 0x8080_8080_8080_8080;
    const BACKSLASHES: u64 = 0x5c5c_5c5c_5c5c_5c5c;
    const CONTROL_LIMIT: u64 = 0x2020_2020_2020_2020;
    let x = w ^ BACKSLASHES;
    ((x.wrapping_sub(ONES) & !x) | (w.wrapping_sub(CONTROL_LIMIT) & !w)) & HIBITS
}

/// Offset of the first backslash or raw control byte at or after `from` and
/// below `end`. Same SWAR scheme as [`find_interest`] with the quote removed
/// and an explicit end.
#[inline(always)]
#[allow(clippy::inline_always)] // avoids per-escape call overhead in dirty strings
fn find_dirty_interest(bytes: &[u8], from: usize, end: usize) -> Option<usize> {
    if from >= end {
        return None;
    }
    let mut i = from;
    while i + 16 <= end {
        // SAFETY: the loop bound covers both unaligned 8-byte loads.
        let w0 = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let m0 = dirty_mask(w0);
        if m0 != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return Some(i + (m0.trailing_zeros() / 8) as usize);
        }
        // SAFETY: `i + 16 <= end` covers the second load.
        let w1 = u64::from_le(unsafe { bytes.as_ptr().add(i + 8).cast::<u64>().read_unaligned() });
        let m1 = dirty_mask(w1);
        if m1 != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return Some(i + 8 + (m1.trailing_zeros() / 8) as usize);
        }
        i += 16;
    }
    if i + 8 <= end {
        // SAFETY: `i + 8 <= end` covers the load.
        let w = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let m = dirty_mask(w);
        if m != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return Some(i + (m.trailing_zeros() / 8) as usize);
        }
        i += 8;
    }
    if i < end && i + 8 <= bytes.len() {
        // SAFETY: `i + 8 <= bytes.len()` covers the load; lanes at or past
        // `end` are masked out below.
        let w = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let rem = end - i;
        debug_assert!(rem < 8);
        let lane_mask = (1_u64 << (rem * 8)) - 1;
        let m = dirty_mask(w) & lane_mask;
        if m != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return Some(i + (m.trailing_zeros() / 8) as usize);
        }
        return None;
    }
    // SAFETY: `i < end <= bytes.len()`.
    let tail = unsafe { bytes.get_unchecked(i..end) };
    tail.iter()
        .position(|&b| b == b'\\' || b < 0x20)
        .map(|k| i + k)
}
