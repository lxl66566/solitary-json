//! String parsing and span-cursor lookup for stage 2.

use crate::{
    Result,
    parser::{
        scan::{self, str_slice},
        stage1::Span,
    },
    value::Str,
};

/// Cursors into stage 1's clean and dirty span tables. Keeping both slices in
/// one struct leaves the structural walk holding only one pointer from stage
/// 1; `build` unpacks them into separate local cursors.
pub(crate) struct StringSpans<'a> {
    pub(crate) clean: &'a [Span],
    pub(crate) dirty: &'a [Span],
}

/// Advance-only cursor over one ordered span table. `build` unpacks stage
/// 1's slices into a raw begin/end pair so the hot string path compares one
/// pointer instead of slicing metadata.
pub(crate) struct SpanCursor<'a> {
    ptr: *const Span,
    end: *const Span,
    marker: core::marker::PhantomData<&'a [Span]>,
}

impl<'a> SpanCursor<'a> {
    #[inline(always)]
    #[allow(clippy::inline_always)] // folds the cursor pair into the string walk
    pub(crate) fn new(spans: &'a [Span]) -> Self {
        Self {
            ptr: spans.as_ptr(),
            // One past the end of the same slice allocation.
            end: spans.as_ptr().wrapping_add(spans.len()),
            marker: core::marker::PhantomData,
        }
    }

    /// Consume the head span when it opens at `open` and return its closing
    /// quote offset.
    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps the head comparison in the string path
    fn take_if_open(&mut self, open: usize) -> Option<u32> {
        if self.ptr == self.end {
            return None;
        }
        // SAFETY: `ptr != end` means `ptr` points inside the live slice.
        let span = unsafe { *self.ptr };
        #[allow(clippy::cast_possible_truncation)] // stage 1 rejects inputs past u32::MAX
        if span.open != open as u32 {
            return None;
        }
        // SAFETY: `ptr` advances within the slice and stays at or below `end`.
        self.ptr = unsafe { self.ptr.add(1) };
        Some(span.close)
    }
}

/// Parse the string whose opening quote is at `open`, borrowing directly
/// when the clean-span cursor's head matches `open`: a clean span's content
/// `bytes[open + 1..close]` is exactly what [`scan::scan_string`] returns
/// (no backslash means no escape processing and no control-byte checks can
/// fail), minus its re-scan of the content. The cursors only advance on a
/// match: each table is ordered by opening offset, so a head belongs to some
/// later string whenever it mismatches, and the full parse covers everything
/// else. A matching dirty span supplies the content length as the unescaped
/// output's initial capacity while the full validating scan still runs.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps the clean-span slice on the hot path
pub(crate) fn parse_string_spanned<'a>(
    bytes: &'a [u8],
    open: usize,
    clean: &mut SpanCursor<'_>,
    dirty: &mut SpanCursor<'_>,
) -> Result<Str<'a>> {
    if let Some(close) = clean.take_if_open(open) {
        return Ok(Str::Static(str_slice(bytes, open + 1, close as usize)));
    }
    parse_string_dirty_spanned(bytes, open, dirty)
}

/// Fallback for strings without a clean stage-1 span: escaped or with raw
/// controls (the latter rejected during unescaping). Kept out of line so the
/// clean-span fast path inlines into the structural walk; a matching dirty
/// span supplies the content length as the unescaped output's capacity.
#[inline(never)]
fn parse_string_dirty_spanned<'a>(
    bytes: &'a [u8],
    open: usize,
    dirty: &mut SpanCursor<'_>,
) -> Result<Str<'a>> {
    if let Some(close) = dirty.take_if_open(open) {
        return scan::scan_string_to_close(bytes, open, close as usize);
    }
    parse_string_unspanned(bytes, open)
}

/// Fallback for a string that has neither a clean nor a dirty stage-1 span.
/// Kept out of line so the bounded dirty path's frame does not carry the
/// full-scan variant's state.
#[inline(never)]
fn parse_string_unspanned(bytes: &[u8], open: usize) -> Result<Str<'_>> {
    scan::scan_string(bytes, open).map(|s| s.value)
}
