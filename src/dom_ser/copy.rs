//! Overlapping byte-copy helpers for short slices and formatted float spellings.

#![allow(clippy::inline_always)]

use core::ptr;

/// Copy `src` to `dst`, using word-sized overlapping accesses for short
/// slices to avoid a libc memcpy call; longer slices fall back to memcpy.
///
/// # Safety
///
/// `dst` must have room for `src.len()` bytes and must not overlap `src`.
#[inline(always)]
pub(super) unsafe fn copy_bytes(dst: *mut u8, src: &[u8]) {
    let n = src.len();
    let s = src.as_ptr();
    // SAFETY: every read stays within `src` and every write within `dst`.
    unsafe {
        if n <= 16 {
            if n >= 8 {
                let head = s.cast::<u64>().read_unaligned();
                let tail = s.add(n - 8).cast::<u64>().read_unaligned();
                dst.cast::<u64>().write_unaligned(head);
                dst.add(n - 8).cast::<u64>().write_unaligned(tail);
            } else if n >= 4 {
                let head = s.cast::<u32>().read_unaligned();
                let tail = s.add(n - 4).cast::<u32>().read_unaligned();
                dst.cast::<u32>().write_unaligned(head);
                dst.add(n - 4).cast::<u32>().write_unaligned(tail);
            } else if n >= 2 {
                let head = s.cast::<u16>().read_unaligned();
                let tail = s.add(n - 2).cast::<u16>().read_unaligned();
                dst.cast::<u16>().write_unaligned(head);
                dst.add(n - 2).cast::<u16>().write_unaligned(tail);
            } else if n == 1 {
                *dst = *s;
            }
        } else if n <= 24 {
            // `[0, 16)` and `[n - 8, n)` cover the whole slice.
            let head0 = s.cast::<u64>().read_unaligned();
            let head1 = s.add(8).cast::<u64>().read_unaligned();
            let tail = s.add(n - 8).cast::<u64>().read_unaligned();
            dst.cast::<u64>().write_unaligned(head0);
            dst.add(8).cast::<u64>().write_unaligned(head1);
            dst.add(n - 8).cast::<u64>().write_unaligned(tail);
        } else if n <= 32 {
            // `[0, 16)` and `[n - 16, n)` cover the whole slice.
            let head0 = s.cast::<u64>().read_unaligned();
            let head1 = s.add(8).cast::<u64>().read_unaligned();
            let tail0 = s.add(n - 16).cast::<u64>().read_unaligned();
            let tail1 = s.add(n - 8).cast::<u64>().read_unaligned();
            dst.cast::<u64>().write_unaligned(head0);
            dst.add(8).cast::<u64>().write_unaligned(head1);
            dst.add(n - 16).cast::<u64>().write_unaligned(tail0);
            dst.add(n - 8).cast::<u64>().write_unaligned(tail1);
        } else {
            ptr::copy_nonoverlapping(s, dst, n);
        }
    }
}

/// Copy `src` to `dst` for slices of at most 24 bytes, using overlapping word
/// accesses. Formatted finite f64 values fit zmij's 24-byte buffer.
///
/// # Safety
///
/// `dst` must have room for `src.len()` bytes and must not overlap `src`;
/// `src.len()` must be at most 24.
#[inline(always)]
pub(super) unsafe fn copy_bytes_up_to_24(dst: *mut u8, src: &[u8]) {
    let n = src.len();
    let s = src.as_ptr();
    // SAFETY: every read stays within `src` and every write within `dst`.
    unsafe {
        if n <= 16 {
            if n >= 8 {
                let head = s.cast::<u64>().read_unaligned();
                let tail = s.add(n - 8).cast::<u64>().read_unaligned();
                dst.cast::<u64>().write_unaligned(head);
                dst.add(n - 8).cast::<u64>().write_unaligned(tail);
            } else if n >= 4 {
                let head = s.cast::<u32>().read_unaligned();
                let tail = s.add(n - 4).cast::<u32>().read_unaligned();
                dst.cast::<u32>().write_unaligned(head);
                dst.add(n - 4).cast::<u32>().write_unaligned(tail);
            } else if n >= 2 {
                let head = s.cast::<u16>().read_unaligned();
                let tail = s.add(n - 2).cast::<u16>().read_unaligned();
                dst.cast::<u16>().write_unaligned(head);
                dst.add(n - 2).cast::<u16>().write_unaligned(tail);
            } else if n == 1 {
                *dst = *s;
            }
        } else {
            // `[0, 16)` and `[n - 8, n)` cover the whole slice.
            let head0 = s.cast::<u64>().read_unaligned();
            let head1 = s.add(8).cast::<u64>().read_unaligned();
            let tail = s.add(n - 8).cast::<u64>().read_unaligned();
            dst.cast::<u64>().write_unaligned(head0);
            dst.add(8).cast::<u64>().write_unaligned(head1);
            dst.add(n - 8).cast::<u64>().write_unaligned(tail);
        }
    }
}
