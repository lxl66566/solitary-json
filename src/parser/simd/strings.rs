//! Vectorized string skipping for stage 1.

use fearless_simd::{Simd, prelude::*};

use super::{bits::odd_backslash_ends, classify::load_native};
use crate::{Result, parser::stage1::skip_string_tail};

/// Vectorized string skip: `(end, clean)` for the string opened at `open`,
/// where `end` is the position just past the closing quote and `clean` marks
/// content with no backslash and no control byte (`< 0x20`) before it.
///
/// Scans one native-width chunk per step. Most strings close within the
/// first chunk, so a short string never pays for the rest of a wider block;
/// the escape carry out of a chunk is the parity of its trailing backslash
/// run, and `width` is always even (`16`, `32` or `64`), so a run spanning
/// the whole chunk keeps the incoming parity.
#[inline(always)]
pub(super) fn skip_string_simd<S: Simd>(
    simd: S,
    bytes: &[u8],
    open: usize,
) -> Result<(usize, bool)> {
    let len = bytes.len();
    let width = <S::u8s as SimdBase<S>>::LEN;
    let mut i = open + 1;
    // Carry bit when the previous chunk ended in an odd backslash run, which
    // escapes byte 0 of the next chunk.
    let mut ends_odd = 0_u64;
    let mut clean = true;
    while i + width <= len {
        let v = load_native(simd, bytes, i);
        let splat = |b: u8| <S::u8s as SimdBase<S>>::splat(simd, b);
        let bs = v.simd_eq(splat(b'\\')).to_bitmask();
        let quotes = v.simd_eq(splat(b'"')).to_bitmask();
        // Any control byte or backslash before the closer makes the string
        // dirty (stage 2 validates it); bytes past the closer belong to
        // following content.
        let ctrls = v.simd_le(splat(0x1f)).to_bitmask();
        let dirt = bs | ctrls;
        let closers = if bs == 0 {
            let carried = ends_odd;
            ends_odd = 0;
            quotes & !carried
        } else {
            let prev = ends_odd;
            let escaped = if prev == 0 && bs & (bs << 1) == 0 {
                // Isolated single backslashes: every run is one byte, so the
                // escaped bytes are the next bit positions and the only
                // carry is a trailing backslash at the chunk end.
                ends_odd = (bs >> (width - 1)) & 1;
                bs << 1
            } else {
                let escaped = odd_backslash_ends(bs, prev != 0);
                let trailing = (((!bs) << (64 - width)).leading_zeros() as usize).min(width);
                ends_odd = if trailing == width {
                    prev
                } else {
                    u64::from(trailing & 1 == 1)
                };
                escaped
            };
            quotes & !escaped
        };
        if closers != 0 {
            let t = closers.trailing_zeros() as usize;
            clean &= dirt & ((1_u64 << t) - 1) == 0;
            return Ok((i + t + 1, clean));
        }
        clean &= dirt == 0;
        i += width;
    }
    // Scalar tail, carrying the pending escape parity and cleanliness.
    skip_string_tail(bytes, open, i, ends_odd != 0, clean)
}
