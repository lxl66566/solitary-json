//! Lazy span-based string validation.

use super::syntax;
use crate::{
    Error, ErrorKind, Result,
    parser::{scan, stage1::Span},
};

pub(super) struct StringValidator<'a> {
    bytes: &'a [u8],
    clean: &'a [Span],
    dirty: &'a [Span],
    clean_cursor: usize,
    dirty_cursor: usize,
}

#[derive(Clone, Copy)]
pub(super) enum KeyMeta {
    Clean(usize),
    Dirty(usize),
    Missing,
}

impl<'a> StringValidator<'a> {
    pub(super) fn new(bytes: &'a [u8], clean: &'a [Span], dirty: &'a [Span]) -> Self {
        Self {
            bytes,
            clean,
            dirty,
            clean_cursor: 0,
            dirty_cursor: 0,
        }
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps clean-span checks inline in the structural walk
    pub(super) fn validate(&mut self, open: usize) -> Result<()> {
        if let Some(span) = self.clean.get(self.clean_cursor)
            && span.open as usize == open
        {
            self.clean_cursor += 1;
            return Ok(());
        }
        if let Some(span) = self.dirty.get(self.dirty_cursor)
            && span.open as usize == open
        {
            self.dirty_cursor += 1;
            return self.validate_dirty(open, span.close as usize);
        }
        self.validate_fallback(open)
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps clean-key comparisons inline in the structural walk
    pub(super) fn validate_meta(&mut self, open: usize) -> Result<KeyMeta> {
        if let Some(span) = self.clean.get(self.clean_cursor)
            && span.open as usize == open
        {
            self.clean_cursor += 1;
            return Ok(KeyMeta::Clean(span.close as usize));
        }
        if let Some(span) = self.dirty.get(self.dirty_cursor)
            && span.open as usize == open
        {
            self.dirty_cursor += 1;
            self.validate_dirty(open, span.close as usize)?;
            return Ok(KeyMeta::Dirty(span.close as usize));
        }
        self.validate_fallback(open)?;
        Ok(KeyMeta::Missing)
    }

    // Out of line keeps the structural walk's register allocation stable and
    // keeps the rare dirty-string scan off the clean-string path.
    #[inline(never)]
    fn validate_dirty(&self, open: usize, close: usize) -> Result<()> {
        validate_dirty_to_close(self.bytes, open, close)
    }

    #[inline(never)]
    fn validate_fallback(&mut self, open: usize) -> Result<()> {
        scan::scan_string_end(self.bytes, open).map(|_| ())
    }
}

/// Validate the dirty string closing at known span offset `close` without
/// searching for its closing quote. Escape and control errors match
/// [`scan::scan_string_end`] in kind and offset.
fn validate_dirty_to_close(bytes: &[u8], open: usize, close: usize) -> Result<()> {
    let mut pos = open + 1;
    loop {
        let Some(hit) = next_dirty_special(bytes, pos, close) else {
            return Ok(());
        };
        if unsafe { *bytes.get_unchecked(hit) } != b'\\' {
            return Err(syntax("control character in string", bytes, hit));
        }
        // SAFETY: a stage-1 span's closing quote never follows an unescaped
        // backslash, so `hit + 1 < close < bytes.len()`.
        let next = unsafe { *bytes.get_unchecked(hit + 1) };
        if scan::SIMPLE_ESCAPES[usize::from(next)] != 0 {
            pos = hit + 2;
        } else if next == b'u' {
            pos = scan::decode_unicode(bytes, hit)?.1;
        } else {
            return Err(Error::at(ErrorKind::InvalidEscape, bytes, hit));
        }
    }
}

/// First backslash or raw control byte in `bytes[from..end]`, as an offset.
fn next_dirty_special(bytes: &[u8], from: usize, end: usize) -> Option<usize> {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIBITS: u64 = 0x8080_8080_8080_8080;
    const BACKSLASHES: u64 = 0x5c5c_5c5c_5c5c_5c5c;
    const CONTROL_BIAS: u64 = 0x2020_2020_2020_2020;
    const fn mask(word: u64) -> u64 {
        let x = word ^ BACKSLASHES;
        ((x.wrapping_sub(ONES) & !x) | (word.wrapping_sub(CONTROL_BIAS) & !word)) & HIBITS
    }
    if from >= end {
        return None;
    }
    let mut i = from;
    while i + 8 <= end {
        // SAFETY: `i + 8 <= end` covers the unaligned word read.
        let word = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let m = mask(word);
        if m != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return Some(i + (m.trailing_zeros() / 8) as usize);
        }
        i += 8;
    }
    if i >= end {
        return None;
    }
    if i + 8 <= bytes.len() {
        // SAFETY: `i + 8 <= bytes.len()` covers the load; lanes at or past
        // `end` are masked out below.
        let word = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let rem = end - i;
        debug_assert!(rem < 8);
        let lane_mask = (1_u64 << (rem * 8)) - 1;
        let m = mask(word) & lane_mask;
        if m != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return Some(i + (m.trailing_zeros() / 8) as usize);
        }
        return None;
    }
    bytes[i..end]
        .iter()
        .position(|&b| b == b'\\' || b < 0x20)
        .map(|k| i + k)
}
