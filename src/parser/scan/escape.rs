//! Escape decoding tables and the owned unescape buffer.

use super::unterminated;
use crate::{ErrorKind, Result, parser::error_at, value::Str};

/// Decode one single-character strict JSON escape, or `0` when `byte` is not
/// a simple escape. [`SIMPLE_ESCAPES`] is the table form for indexed scans.
#[inline]
pub(crate) const fn simple_escape(byte: u8) -> u8 {
    match byte {
        b'"' => b'"',
        b'\\' => b'\\',
        b'/' => b'/',
        b'b' => 0x08,
        b'f' => 0x0c,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        _ => 0,
    }
}

/// Table form of [`simple_escape`]; `0` marks a byte that only starts a `\u`
/// escape or is invalid.
#[allow(clippy::cast_possible_truncation)] // byte values fit the table index
const fn build_simple_escapes() -> [u8; 256] {
    let mut table = [0_u8; 256];
    let mut byte = 0_usize;
    while byte < 256 {
        table[byte] = simple_escape(byte as u8);
        byte += 1;
    }
    table
}

pub(crate) static SIMPLE_ESCAPES: [u8; 256] = build_simple_escapes();

/// Decode one strict JSON escape whose backslash is at `esc` and append it to
/// `u`. `BOUNDED` selects writes that skip the capacity check because the
/// buffer was sized to an upper bound on the decoded length; `false` keeps
/// the reserve checks for full scans whose closing quote is not known yet. A
/// backslash as the final input byte leaves the string unterminated at
/// `open`. Returns the position just past the escape.
#[inline(always)]
#[allow(clippy::inline_always)] // removes the per-escape call frame
pub(super) fn decode_escape_into<const BOUNDED: bool>(
    bytes: &[u8],
    esc: usize,
    u: &mut Unescape<'_>,
    open: usize,
) -> Result<usize> {
    let Some(&next) = bytes.get(esc + 1) else {
        return Err(unterminated(bytes, open));
    };
    let simple = SIMPLE_ESCAPES[usize::from(next)];
    if simple != 0 {
        u.write_byte::<BOUNDED>(simple);
        return Ok(esc + 2);
    }
    if next != b'u' {
        return Err(error_at(ErrorKind::InvalidEscape, bytes, esc));
    }
    let (c, pos) = decode_unicode(bytes, esc)?;
    u.write_char::<BOUNDED>(c);
    Ok(pos)
}

/// Decode one strict JSON escape whose backslash is at `esc` directly into
/// `dst`, advancing the pointer past the written bytes. Errors match
/// [`decode_escape_into`]. The bounded caller guarantees `esc + 1` is inside
/// the input and that the output has room for the decoded byte or scalar,
/// which is at most the escape's raw length.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps raw bounded decoding in the string scan loop
pub(super) fn decode_escape_bounded(bytes: &[u8], esc: usize, dst: &mut *mut u8) -> Result<usize> {
    debug_assert!(esc + 1 < bytes.len());
    // SAFETY: the bounded contract above places `esc + 1` inside `bytes`.
    let next = unsafe { *bytes.get_unchecked(esc + 1) };
    let simple = SIMPLE_ESCAPES[usize::from(next)];
    if simple != 0 {
        // SAFETY: the caller reserves the full raw content length, which
        // covers every decoded byte.
        unsafe {
            (*dst).write(simple);
            *dst = (*dst).add(1);
        }
        return Ok(esc + 2);
    }
    if next != b'u' {
        return Err(error_at(ErrorKind::InvalidEscape, bytes, esc));
    }
    let (c, pos) = decode_unicode(bytes, esc)?;
    *dst = write_scalar(c, *dst);
    Ok(pos)
}

/// Encode `c` as UTF-8 at `dst` and return the pointer past its bytes.
#[inline(always)]
#[allow(clippy::inline_always, clippy::cast_possible_truncation)] // each UTF-8 byte is masked to 8 bits
fn write_scalar(c: char, dst: *mut u8) -> *mut u8 {
    let code = u32::from(c);
    // SAFETY: the caller provides room for the scalar's UTF-8 encoding, which
    // needs at most four bytes.
    unsafe {
        if code < 0x80 {
            dst.write(code as u8);
            return dst.add(1);
        }
        if code < 0x800 {
            dst.write((0xc0 | (code >> 6)) as u8);
            dst.add(1).write((0x80 | (code & 0x3f)) as u8);
            return dst.add(2);
        }
        if code < 0x1_0000 {
            dst.write((0xe0 | (code >> 12)) as u8);
            dst.add(1).write((0x80 | ((code >> 6) & 0x3f)) as u8);
            dst.add(2).write((0x80 | (code & 0x3f)) as u8);
            return dst.add(3);
        }
        dst.write((0xf0 | (code >> 18)) as u8);
        dst.add(1).write((0x80 | ((code >> 12) & 0x3f)) as u8);
        dst.add(2).write((0x80 | ((code >> 6) & 0x3f)) as u8);
        dst.add(3).write((0x80 | (code & 0x3f)) as u8);
        dst.add(4)
    }
}

/// Validate one strict JSON escape whose backslash is at `esc` without
/// materializing output. A backslash as the final input byte leaves the
/// string unterminated at `open`. Returns the position just past the escape.
#[inline]
pub(super) fn validate_escape(bytes: &[u8], esc: usize, open: usize) -> Result<usize> {
    let Some(&next) = bytes.get(esc + 1) else {
        return Err(unterminated(bytes, open));
    };
    if SIMPLE_ESCAPES[usize::from(next)] != 0 {
        return Ok(esc + 2);
    }
    if next != b'u' {
        return Err(error_at(ErrorKind::InvalidEscape, bytes, esc));
    }
    let (_, pos) = decode_unicode(bytes, esc)?;
    Ok(pos)
}

/// Decode a `\uXXXX` escape whose backslash is at `esc`. A high surrogate
/// must be immediately followed by a `\uXXXX` low surrogate; the pair is
/// combined. Returns the char and the position just past the escape.
#[inline(always)]
#[allow(clippy::inline_always)] // removes the per-escape call and Result frame
pub(crate) fn decode_unicode(bytes: &[u8], esc: usize) -> Result<(char, usize)> {
    let invalid = || error_at(ErrorKind::InvalidUnicodeEscape, bytes, esc);
    let hi = hex4(bytes, esc + 2).ok_or_else(invalid)?;
    // Relative offset from 0xD800: values below 0x800 are surrogates
    // (high 0x000..=0x3FF, low 0x400..=0x7FF), everything else is a BMP
    // scalar value.
    let surrogate = hi.wrapping_sub(0xd800);
    if surrogate >= 0x800 {
        // SAFETY: `hi` is outside the surrogate range, so it is a valid
        // Unicode scalar value.
        return Ok((unsafe { char::from_u32_unchecked(u32::from(hi)) }, esc + 6));
    }
    if surrogate < 0x400 {
        if bytes.get(esc + 6) != Some(&b'\\') || bytes.get(esc + 7) != Some(&b'u') {
            return Err(invalid());
        }
        let lo = hex4(bytes, esc + 8).ok_or_else(invalid)?;
        if !(0xdc00..=0xdfff).contains(&lo) {
            return Err(invalid());
        }
        let c = 0x1_0000 + u32::from(hi - 0xd800) * 0x400 + u32::from(lo - 0xdc00);
        Ok((
            char::from_u32(c).expect("a surrogate pair decodes to a scalar value"),
            esc + 12,
        ))
    } else {
        Err(invalid())
    }
}

/// ASCII hex-digit values 0..=15; every other byte carries the invalid mark
/// bit `0x80`.
#[allow(clippy::cast_possible_truncation)] // b is the loop index, 0..=255
const fn build_hex_digits() -> [u8; 256] {
    let mut t = [0x80_u8; 256];
    let mut b = 0_usize;
    while b < 256 {
        let c = b as u8;
        t[b] = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => 0x80,
        };
        b += 1;
    }
    t
}

static HEX_DIGITS: [u8; 256] = build_hex_digits();

/// Four hex digits at `at`, as a u16.
#[inline]
fn hex4(bytes: &[u8], at: usize) -> Option<u16> {
    // `at` is an offset inside the input slice, so `at + 4` cannot overflow.
    if at > bytes.len() || bytes.len() - at < 4 {
        return None;
    }
    // SAFETY: `at + 4 <= bytes.len()` after the bounds check above.
    let raw = unsafe { core::ptr::read_unaligned(bytes.as_ptr().add(at).cast::<[u8; 4]>()) };
    let a = HEX_DIGITS[usize::from(raw[0])];
    let b = HEX_DIGITS[usize::from(raw[1])];
    let c = HEX_DIGITS[usize::from(raw[2])];
    let d = HEX_DIGITS[usize::from(raw[3])];
    if (a | b | c | d) & 0x80 != 0 {
        return None;
    }
    Some((u16::from(a) << 12) | (u16::from(b) << 8) | (u16::from(c) << 4) | u16::from(d))
}

/// Copy `len` bytes between disjoint buffers. Short runs use overlapping
/// integer loads and stores so they avoid a libc `memcpy` call; longer runs
/// delegate to `copy_nonoverlapping`.
///
/// # Safety
/// `src` and `dst` must each be valid for `len` bytes and must not overlap.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps short raw-segment copies in the string scan loop
pub(super) unsafe fn copy_bytes(src: *const u8, dst: *mut u8, len: usize) {
    if len <= 16 {
        if len >= 8 {
            // SAFETY: the bounds above keep both 8-byte loads and stores
            // inside the buffers; the overlapping head/tail ranges copy the
            // same bytes.
            unsafe {
                let head = core::ptr::read_unaligned(src.cast::<u64>());
                let tail = core::ptr::read_unaligned(src.add(len - 8).cast::<u64>());
                core::ptr::write_unaligned(dst.cast::<u64>(), head);
                core::ptr::write_unaligned(dst.add(len - 8).cast::<u64>(), tail);
            }
        } else if len >= 4 {
            // SAFETY: `len` is 4..8, so both 4-byte accesses stay inside.
            unsafe {
                let head = core::ptr::read_unaligned(src.cast::<u32>());
                let tail = core::ptr::read_unaligned(src.add(len - 4).cast::<u32>());
                core::ptr::write_unaligned(dst.cast::<u32>(), head);
                core::ptr::write_unaligned(dst.add(len - 4).cast::<u32>(), tail);
            }
        } else if len >= 2 {
            // SAFETY: `len` is 2..4, so both 2-byte accesses stay inside.
            unsafe {
                let head = core::ptr::read_unaligned(src.cast::<u16>());
                let tail = core::ptr::read_unaligned(src.add(len - 2).cast::<u16>());
                core::ptr::write_unaligned(dst.cast::<u16>(), head);
                core::ptr::write_unaligned(dst.add(len - 2).cast::<u16>(), tail);
            }
        } else if len == 1 {
            // SAFETY: the single byte lies inside both buffers.
            unsafe { core::ptr::write(dst, core::ptr::read(src)) };
        }
        return;
    }
    // SAFETY: guaranteed by the caller.
    unsafe { core::ptr::copy_nonoverlapping(src, dst, len) };
}

/// Owned unescaped string body: raw segments come from validated input and
/// each escape appends one encoded scalar value. The buffer is allocated up
/// front because callers only construct this after finding an escape.
pub(super) struct Unescape<'a> {
    bytes: &'a [u8],
    out: Vec<u8>,
}

impl<'a> Unescape<'a> {
    /// Allocate the output with `capacity` bytes and copy the raw prefix
    /// `bytes[start..prefix_end]`. The bound may be less than the eventual
    /// output for full scans, or an upper bound for bounded dirty spans.
    pub(super) fn new_owned(
        bytes: &'a [u8],
        start: usize,
        prefix_end: usize,
        capacity: usize,
    ) -> Self {
        let prefix_len = prefix_end - start;
        let capacity = capacity.max(prefix_len);
        let mut out = Vec::with_capacity(capacity);
        if prefix_len != 0 {
            // SAFETY: `start < prefix_end <= bytes.len()` for a scanned
            // escape, `capacity` covers the prefix, and the prefix does not
            // overlap the fresh output allocation.
            unsafe {
                copy_bytes(bytes.as_ptr().add(start), out.as_mut_ptr(), prefix_len);
                out.set_len(prefix_len);
            }
        }
        Self { bytes, out }
    }

    /// Reserve room for `additional` output bytes. Only the full-scan path
    /// can grow past its initial capacity.
    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps the capacity check in the escape write path
    fn reserve_for(&mut self, additional: usize) {
        if self.out.capacity() - self.out.len() < additional {
            self.out.reserve(additional);
        }
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps escape writes in the string scan loop
    fn write_byte<const BOUNDED: bool>(&mut self, b: u8) {
        let len = self.out.len();
        if BOUNDED {
            debug_assert!(self.out.capacity() > len);
        } else {
            self.reserve_for(1);
        }
        // SAFETY: capacity exceeds `len` after the check above, or from the
        // caller's upper-bound allocation when `BOUNDED`; the slot at `len`
        // is uninitialized and publishing `len + 1` moves `b` in.
        unsafe {
            self.out.as_mut_ptr().add(len).write(b);
            self.out.set_len(len + 1);
        }
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps escape writes in the string scan loop
    fn write_bytes<const BOUNDED: bool>(&mut self, src: &[u8]) {
        let len = self.out.len();
        if BOUNDED {
            debug_assert!(self.out.capacity() - len >= src.len());
        } else {
            self.reserve_for(src.len());
        }
        // SAFETY: capacity exceeds `len` by `src.len()` after the check
        // above, or from the caller's upper-bound allocation when `BOUNDED`,
        // and `src` comes from the input slice, disjoint from `out`.
        unsafe {
            copy_bytes(src.as_ptr(), self.out.as_mut_ptr().add(len), src.len());
            self.out.set_len(len + src.len());
        }
    }

    #[inline(always)]
    #[allow(clippy::inline_always, clippy::cast_possible_truncation)] // each UTF-8 byte is masked to 8 bits
    fn write_char<const BOUNDED: bool>(&mut self, c: char) {
        let code = u32::from(c);
        if code < 0x80 {
            self.write_byte::<BOUNDED>(code as u8);
            return;
        }
        let len = if code < 0x800 {
            2
        } else if code < 0x1_0000 {
            3
        } else {
            4
        };
        if !BOUNDED {
            self.reserve_for(len);
        }
        let out_len = self.out.len();
        debug_assert!(!BOUNDED || self.out.capacity() - out_len >= len);
        // SAFETY: capacity exceeds `out_len` by `len` after the check above,
        // or from the caller's upper-bound allocation when `BOUNDED`.
        unsafe {
            let dst = self.out.as_mut_ptr().add(out_len);
            if code < 0x800 {
                *dst = (0xc0 | (code >> 6)) as u8;
                *dst.add(1) = (0x80 | (code & 0x3f)) as u8;
            } else if code < 0x1_0000 {
                *dst = (0xe0 | (code >> 12)) as u8;
                *dst.add(1) = (0x80 | ((code >> 6) & 0x3f)) as u8;
                *dst.add(2) = (0x80 | (code & 0x3f)) as u8;
            } else {
                *dst = (0xf0 | (code >> 18)) as u8;
                *dst.add(1) = (0x80 | ((code >> 12) & 0x3f)) as u8;
                *dst.add(2) = (0x80 | ((code >> 6) & 0x3f)) as u8;
                *dst.add(3) = (0x80 | (code & 0x3f)) as u8;
            }
            self.out.set_len(out_len + len);
        }
    }

    /// Append the raw bytes `[a..b)` of the input.
    #[inline]
    pub(super) fn push_raw<const BOUNDED: bool>(&mut self, a: usize, b: usize) {
        if b > a {
            // SAFETY: `a..b` is a scanned raw segment inside `bytes`.
            let raw = unsafe { self.bytes.get_unchecked(a..b) };
            self.write_bytes::<BOUNDED>(raw);
        }
    }

    pub(super) fn finish(self) -> Str<'a> {
        debug_assert!(core::str::from_utf8(&self.out).is_ok());
        // SAFETY: raw segments are valid UTF-8 input slices and every
        // escape appends a valid UTF-8 scalar encoding.
        Str::Dynamic(unsafe { String::from_utf8_unchecked(self.out) })
    }
}
