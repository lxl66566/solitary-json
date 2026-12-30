//! Escape tables, clean-string scanning kernels, and escaped output writers.

// inline(always) on the string scan and its helpers is load-bearing: the
// generic SIMD kernel folds into dispatch's feature-enabled closure and the
// hot Vec string path folds into the writer loops.
#![allow(clippy::inline_always)]

use core::ptr;

use fearless_simd::Level;
#[cfg(target_arch = "aarch64")]
use fearless_simd::Neon;
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
use fearless_simd::WasmSimd128;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
use fearless_simd::{Avx2, Avx512, Sse2, Sse4_2};
#[cfg(any(
    target_arch = "aarch64",
    target_arch = "x86",
    target_arch = "x86_64",
    all(target_arch = "wasm32", target_feature = "simd128"),
))]
use fearless_simd::{Simd, prelude::*, u8x16, u8x32};

use super::{copy::copy_bytes, sink::Sink};

/// Per-byte escape classification for string contents.
///
/// - `0`: pass the byte through raw (everything `>= 0x20`, which covers all multi-byte UTF-8
///   sequences and U+2028/U+2029);
/// - `1..=7`: index into [`SHORT_ESCAPES`] (`\"` `\\` `\b` `\t` `\n` `\f` `\r`);
/// - `8`: other C0 control, emitted as `\u00XX`.
static ESCAPE: [u8; 256] = build_escape_table();

/// Escape characters for classes `1..=7`: quote, backslash, b, t, n, f, r.
/// Index 0 is unused padding so class numbers index directly.
const SHORT_ESCAPES: [u8; 8] = *b"\x00\"\\btnfr";

/// Hex digits for `\u00XX` escapes.
const HEX: [u8; 16] = *b"0123456789abcdef";

/// Per-byte escape output. Bytes `0..len` hold the escaped form (the raw byte
/// for class 0), byte 7 holds `len`. [`escape_byte`] stores the whole word
/// with one unaligned write, so the caller reserves 8 bytes of slack.
static ESCAPE_SEQ: [u64; 256] = build_escape_seq();

const fn build_escape_seq() -> [u64; 256] {
    let mut table = [0u64; 256];
    let mut idx = 0usize;
    let mut byte = 0u8;
    loop {
        let class = ESCAPE[idx];
        let mut bytes = [0u8; 8];
        let len: u8 = if class == 0 {
            bytes[0] = byte;
            1
        } else if class == CLASS_UNICODE {
            bytes[0] = b'\\';
            bytes[1] = b'u';
            bytes[2] = b'0';
            bytes[3] = b'0';
            bytes[4] = HEX[idx >> 4];
            bytes[5] = HEX[idx & 0x0f];
            6
        } else {
            bytes[0] = b'\\';
            bytes[1] = SHORT_ESCAPES[class as usize];
            2
        };
        bytes[7] = len;
        table[idx] = u64::from_le_bytes(bytes);
        if idx == 255 {
            break table;
        }
        idx += 1;
        byte = byte.wrapping_add(1);
    }
}

/// Class of an arbitrary C0 control byte that has no short escape.
const CLASS_UNICODE: u8 = 8;

/// Output bytes each escape class adds on top of the input byte it
/// replaces: 0 for passthrough, 1 for the two-byte short escapes, 5 for
/// the six-byte `\u00XX` form. [`escaped_len`] sizes its exact reserve
/// with this table.
const ESCAPE_EXPANSION: [usize; 9] = [0, 1, 1, 1, 1, 1, 1, 1, 5];

const fn build_escape_table() -> [u8; 256] {
    let mut table = [0; 256];
    table[b'"' as usize] = 1;
    table[b'\\' as usize] = 2;
    table[0x08] = 3; // \b
    table[b'\t' as usize] = 4;
    table[b'\n' as usize] = 5;
    table[0x0c] = 6; // \f
    table[b'\r' as usize] = 7;
    let mut byte = 0usize;
    while byte < 0x20 {
        if table[byte] == 0 {
            table[byte] = CLASS_UNICODE;
        }
        byte += 1;
    }
    table
}

/// Return value of the clean string scan when no byte needs escaping.
pub(super) const CLEAN_STRING: usize = usize::MAX;

/// Copy `bytes` to `out` raw when they need no escaping.
///
/// Returns [`CLEAN_STRING`] with the raw bytes written; the caller writes the
/// quotes and any separator around them. Otherwise returns the number of
/// clean prefix bytes written and the caller continues escaping from there.
/// Dirty speculative bytes written past the prefix are overwritten by the
/// escape writer, which never shrinks the output.
///
/// # Safety
///
/// `out` must have room for `bytes.len().max(8)` bytes (the padded short
/// word).
#[inline(always)]
pub(super) unsafe fn try_copy_clean(out: *mut u8, bytes: &[u8], simd_clean: CleanFn) -> usize {
    // SAFETY: the caller reserves room for every store below.
    unsafe {
        let len = bytes.len();
        if len < 8 {
            copy_clean_short(out, bytes)
        } else if len == 8 {
            copy_clean_word(out, bytes)
        } else if len < SIMD_CLEAN_MIN {
            copy_clean_mid(out, bytes)
        } else {
            #[cfg(target_arch = "x86_64")]
            if len < 32 {
                return copy_clean_wide(out, bytes);
            }
            simd_clean(out, bytes)
        }
    }
}

/// Dangerous-byte bits of a 16-byte vector: bit `i` is set when lane `i` is
/// below `0x20` or is `"` or `\`. Baseline SSE2 scans all 16 lanes at once.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn dangerous_lanes(v: core::arch::x86_64::__m128i) -> u32 {
    use core::arch::x86_64::{
        _mm_cmpeq_epi8, _mm_min_epu8, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8,
    };
    // SAFETY: SSE2 is part of the x86_64 baseline; every intrinsic above is
    // available without runtime detection.
    unsafe {
        let control = _mm_min_epu8(v, _mm_set1_epi8(0x1f));
        let escape = _mm_or_si128(
            _mm_or_si128(
                _mm_cmpeq_epi8(control, v),
                _mm_cmpeq_epi8(v, _mm_set1_epi8(b'"'.cast_signed())),
            ),
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'\\'.cast_signed())),
        );
        _mm_movemask_epi8(escape).cast_unsigned()
    }
}

/// Dangerous-byte test over a little-endian eight-byte word. Zero means
/// every lane is clean; otherwise `trailing_zeros()` is the first dangerous
/// lane (`x86_64` returns the lane bitmask, other targets one bit at that
/// lane).
#[inline(always)]
fn word_danger_lanes(word: u64) -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::_mm_cvtsi64_si128;
        // SAFETY: SSE2 is part of the x86_64 baseline. Only the low eight
        // lanes hold string bytes; the zeroed upper lanes are masked out.
        let v = unsafe { _mm_cvtsi64_si128(word.cast_signed()) };
        dangerous_lanes(v) & 0xff
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let mask = dangerous_mask(word);
        if mask == 0 {
            0
        } else {
            1_u32 << ((mask.trailing_zeros() as u32) >> 3)
        }
    }
}

/// Dangerous-byte test over a little-endian four-byte word, returning the
/// first flagged lane bit.
#[inline(always)]
fn u32_danger_lanes(word: u32) -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::_mm_cvtsi32_si128;
        // SAFETY: SSE2 is part of the x86_64 baseline. Only the low four
        // lanes hold string bytes; the zeroed upper lanes are masked out.
        dangerous_lanes(unsafe { _mm_cvtsi32_si128(word.cast_signed()) }) & 0x0f
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let bytes = word.to_le_bytes();
        if ESCAPE[usize::from(bytes[0])] != 0 {
            1
        } else if ESCAPE[usize::from(bytes[1])] != 0 {
            2
        } else if ESCAPE[usize::from(bytes[2])] != 0 {
            4
        } else if ESCAPE[usize::from(bytes[3])] != 0 {
            8
        } else {
            0
        }
    }
}

/// Clean scan and copy for strings shorter than one word. Bytes are copied
/// raw before the danger test, so a dirty return always leaves the clean
/// prefix written. On dirty the first flagged byte index is returned;
/// otherwise returns [`CLEAN_STRING`].
///
/// Debug builds keep the scan out of line so its locals do not inflate the
/// recursive serde frames exercised at [`crate::MAX_DEPTH`]; release folds it into
/// the writer loops.
///
/// # Safety
///
/// `out` must have room for `bytes.len()` bytes and must not overlap `bytes`.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline(never))]
unsafe fn copy_clean_short(out: *mut u8, bytes: &[u8]) -> usize {
    // SAFETY: the caller reserves the string bytes and `bytes.len() < 8`.
    unsafe {
        let len = bytes.len();
        let src = bytes.as_ptr();
        if len == 4 {
            let head = u32::from_le(src.cast::<u32>().read_unaligned());
            out.cast::<u32>().write_unaligned(head.to_le());
            let mask = u32_danger_lanes(head);
            if mask == 0 {
                CLEAN_STRING
            } else {
                mask.trailing_zeros() as usize
            }
        } else if len > 4 {
            // The first and last four-byte words cover the slice. The packed
            // word holds head bytes in lanes 0..4 and tail bytes in lanes
            // 4..8, so a tail hit maps back through `len - 8 + lane`.
            let head = u32::from_le(src.cast::<u32>().read_unaligned());
            let tail = u32::from_le(src.add(len - 4).cast::<u32>().read_unaligned());
            out.cast::<u32>().write_unaligned(head.to_le());
            out.add(len - 4).cast::<u32>().write_unaligned(tail.to_le());
            let word = u64::from(head) | (u64::from(tail) << 32);
            let mask = word_danger_lanes(word);
            if mask == 0 {
                CLEAN_STRING
            } else {
                let lane = mask.trailing_zeros() as usize;
                if lane < 4 {
                    lane
                } else {
                    len + lane - 8
                }
            }
        } else if len == 0 {
            CLEAN_STRING
        } else {
            let b0 = *src;
            *out = b0;
            if ESCAPE[usize::from(b0)] != 0 {
                return 0;
            }
            if len == 1 {
                return CLEAN_STRING;
            }
            let b1 = *src.add(1);
            *out.add(1) = b1;
            if ESCAPE[usize::from(b1)] != 0 {
                return 1;
            }
            if len == 2 {
                return CLEAN_STRING;
            }
            let b2 = *src.add(2);
            *out.add(2) = b2;
            if ESCAPE[usize::from(b2)] != 0 {
                2
            } else {
                CLEAN_STRING
            }
        }
    }
}

/// Clean scan and copy for an eight-byte string: one word load, store and
/// baseline SSE2 danger test.
///
/// # Safety
///
/// `out` must have room for eight bytes and must not overlap `bytes`.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline(never))]
unsafe fn copy_clean_word(out: *mut u8, bytes: &[u8]) -> usize {
    // SAFETY: `bytes` holds eight bytes; `out` has room for the word.
    unsafe {
        let word = u64::from_le(bytes.as_ptr().cast::<u64>().read_unaligned());
        out.cast::<u64>().write_unaligned(word.to_le());
        let mask = word_danger_lanes(word);
        if mask == 0 {
            CLEAN_STRING
        } else {
            mask.trailing_zeros() as usize
        }
    }
}

/// Clean scan and copy for 9..=15 byte strings: cover the slice with the
/// first and the overlapping last eight-byte word, tested by one baseline
/// SSE2 compare on x86_64. On dirty the first flagged byte position is
/// returned; otherwise returns [`CLEAN_STRING`]. Outlined in debug builds
/// for the same stack reason as [`copy_clean_short`].
///
/// # Safety
///
/// `out` must have room for `bytes.len()` bytes and must not overlap `bytes`;
/// `bytes.len()` must be 9..=15.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline(never))]
unsafe fn copy_clean_mid(out: *mut u8, bytes: &[u8]) -> usize {
    // SAFETY: the string holds at least 8 bytes at both ends.
    unsafe {
        let len = bytes.len();
        let src = bytes.as_ptr();
        #[cfg(target_arch = "x86_64")]
        {
            use core::arch::x86_64::{_mm_loadl_epi64, _mm_storel_epi64, _mm_unpacklo_epi64};
            let head = _mm_loadl_epi64(src.cast());
            let tail = _mm_loadl_epi64(src.add(len - 8).cast());
            _mm_storel_epi64(out.cast(), head);
            _mm_storel_epi64(out.add(len - 8).cast(), tail);
            // Low lane bits cover the head word, high lane bits the tail
            // word. Bytes shared by both words are reported by the head
            // mask first, so a clean head leaves only tail-only positions.
            let bits = dangerous_lanes(_mm_unpacklo_epi64(head, tail));
            if bits == 0 {
                CLEAN_STRING
            } else if bits & 0xff != 0 {
                (bits & 0xff).trailing_zeros() as usize
            } else {
                len - 8 + ((bits >> 8).trailing_zeros() as usize)
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            let head = u64::from_le(src.cast::<u64>().read_unaligned());
            out.cast::<u64>().write_unaligned(head.to_le());
            let head_mask = word_danger_lanes(head);
            if head_mask != 0 {
                return head_mask.trailing_zeros() as usize;
            }
            let tail = u64::from_le(src.add(len - 8).cast::<u64>().read_unaligned());
            out.add(len - 8).cast::<u64>().write_unaligned(tail.to_le());
            let tail_mask = word_danger_lanes(tail);
            if tail_mask == 0 {
                CLEAN_STRING
            } else {
                len - 8 + (tail_mask.trailing_zeros() as usize)
            }
        }
    }
}

/// Clean scan and copy for 16..=31 byte strings: the first and the
/// overlapping last 16-byte word cover the slice, both checked by baseline
/// SSE2 in one compare each. On dirty the first flagged byte position is
/// returned; otherwise returns [`CLEAN_STRING`].
///
/// # Safety
///
/// `out` must have room for `bytes.len()` bytes and must not overlap `bytes`.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn copy_clean_wide(out: *mut u8, bytes: &[u8]) -> usize {
    use core::arch::x86_64::{_mm_loadu_si128, _mm_storeu_si128};
    let len = bytes.len();
    let src = bytes.as_ptr();
    // SAFETY: `len` is 16..=31, so both 16-byte loads stay inside the slice
    // and both stores inside the caller's reservation.
    unsafe {
        let head = _mm_loadu_si128(src.cast());
        _mm_storeu_si128(out.cast(), head);
        let head_bits = dangerous_lanes(head);
        if head_bits != 0 {
            return head_bits.trailing_zeros() as usize;
        }
        if len == 16 {
            return CLEAN_STRING;
        }
        let tail = _mm_loadu_si128(src.add(len - 16).cast());
        _mm_storeu_si128(out.add(len - 16).cast(), tail);
        let tail_bits = dangerous_lanes(tail);
        if tail_bits != 0 {
            return len - 16 + tail_bits.trailing_zeros() as usize;
        }
        CLEAN_STRING
    }
}

/// Strings at least this long take the runtime-selected SIMD kernel: shorter
/// strings do not amortize the per-call feature dispatch. x86_64 scans
/// 16..=63 bytes inline with baseline SSE2 before falling back to the kernel.
pub(super) const SIMD_CLEAN_MIN: usize = 16;

/// Type-erased clean-string kernel selected once per serialization.
pub(super) type CleanFn = unsafe fn(*mut u8, &[u8]) -> usize;

/// Define a target-feature clean kernel together with a token-free entry
/// point whose address can be selected ahead of time.
#[cfg(any(
    target_arch = "aarch64",
    target_arch = "x86",
    target_arch = "x86_64",
    all(target_arch = "wasm32", target_feature = "simd128"),
))]
macro_rules! define_clean_kernel {
    ($kernel:ident, $erased:ident, $token:ident) => {
        fearless_simd::kernel! {
            #[inline]
            fn $kernel(token: $token, out: *mut u8, bytes: &[u8]) -> usize {
                // SAFETY: the caller upholds `copy_clean_simd`'s bounds.
                unsafe { copy_clean_simd(token, out, bytes) }
            }
        }

        /// Wrapper dropping the proof token so callers dispatch once per
        /// serialization instead of per string.
        ///
        /// # Safety
        ///
        /// `out` must have room for `bytes.len()` bytes and must not overlap
        /// `bytes`.
        #[inline(always)]
        unsafe fn $erased(out: *mut u8, bytes: &[u8]) -> usize {
            // SAFETY: `select_clean_kernel` returns this wrapper only when the
            // runtime level proves the token's feature set is available.
            unsafe { $kernel($token::assume_supported(), out, bytes) }
        }
    };
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
define_clean_kernel!(copy_clean_avx512, copy_clean_avx512_erased, Avx512);
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
define_clean_kernel!(copy_clean_avx2, copy_clean_avx2_erased, Avx2);
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
define_clean_kernel!(copy_clean_sse4_2, copy_clean_sse4_2_erased, Sse4_2);
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
define_clean_kernel!(copy_clean_sse2, copy_clean_sse2_erased, Sse2);
#[cfg(target_arch = "aarch64")]
define_clean_kernel!(copy_clean_neon, copy_clean_neon_erased, Neon);
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
define_clean_kernel!(copy_clean_wasm, copy_clean_wasm_erased, WasmSimd128);

/// Select the clean-string kernel for the current CPU once per serialization.
pub(super) fn select_clean_kernel(level: Level) -> CleanFn {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if level.as_avx512().is_some() {
            return copy_clean_avx512_erased;
        }
        if level.as_avx2().is_some() {
            return copy_clean_avx2_erased;
        }
        if level.as_sse4_2().is_some() {
            return copy_clean_sse4_2_erased;
        }
        if level.as_sse2().is_some() {
            return copy_clean_sse2_erased;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if level.as_neon().is_some() {
            return copy_clean_neon_erased;
        }
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        if level.as_wasm_simd128().is_some() {
            return copy_clean_wasm_erased;
        }
    }
    let _ = level;
    copy_clean_swar
}

/// SIMD clean scan and copy over native-width chunks and one overlapping
/// native-width tail chunk, or over 16-byte chunks when the slice is shorter
/// than one native chunk. `bytes` must be at least 16 bytes long.
///
/// # Safety
///
/// `out` must have room for `bytes.len()` bytes and must not overlap `bytes`.
#[cfg(any(
    target_arch = "aarch64",
    target_arch = "x86",
    target_arch = "x86_64",
    all(target_arch = "wasm32", target_feature = "simd128"),
))]
#[inline(always)]
unsafe fn copy_clean_simd<S: Simd>(simd: S, out: *mut u8, bytes: &[u8]) -> usize {
    let len = bytes.len();
    let width = <S::u8s as SimdBase<S>>::LEN;
    // SAFETY: every slice load and store stays inside the caller's bounds.
    unsafe {
        if width > 32 && len >= 32 && len < width {
            // A 64-byte native chunk cannot cover 32..=63 byte strings;
            // scan them with 32-byte chunks instead of falling to 16-byte
            // chunks.
            let ctrl = simd.splat_u8x32(0x20);
            let quote = simd.splat_u8x32(b'"');
            let backslash = simd.splat_u8x32(b'\\');
            let mut i = 0;
            while len - i >= 32 {
                let v = u8x32::from_slice(simd, bytes.get_unchecked(i..i + 32));
                let mask = (v.simd_lt(ctrl) | v.simd_eq(quote) | v.simd_eq(backslash)).to_bitmask();
                let chunk: [u8; 32] = v.into();
                ptr::copy_nonoverlapping(chunk.as_ptr(), out.add(i), 32);
                if mask != 0 {
                    return i + mask.trailing_zeros() as usize;
                }
                i += 32;
            }
            if i < len {
                let start = len - 32;
                let v = u8x32::from_slice(simd, bytes.get_unchecked(start..len));
                let mask = (v.simd_lt(ctrl) | v.simd_eq(quote) | v.simd_eq(backslash)).to_bitmask();
                let chunk: [u8; 32] = v.into();
                ptr::copy_nonoverlapping(chunk.as_ptr(), out.add(start), 32);
                if mask != 0 {
                    return start + mask.trailing_zeros() as usize;
                }
            }
        } else if len >= width {
            let ctrl = <S::u8s as SimdBase<S>>::splat(simd, 0x20);
            let quote = <S::u8s as SimdBase<S>>::splat(simd, b'"');
            let backslash = <S::u8s as SimdBase<S>>::splat(simd, b'\\');
            let mut i = 0;
            while len - i >= width {
                let v =
                    <S::u8s as SimdBase<S>>::from_slice(simd, bytes.get_unchecked(i..i + width));
                let mask = (v.simd_lt(ctrl) | v.simd_eq(quote) | v.simd_eq(backslash)).to_bitmask();
                let chunk = *v;
                ptr::copy_nonoverlapping(chunk.as_ref().as_ptr(), out.add(i), width);
                if mask != 0 {
                    return i + mask.trailing_zeros() as usize;
                }
                i += width;
            }
            if i < len {
                // Bytes before `i` are already known clean, so an overlapping
                // full-width tail can only flag a byte from `i` onwards.
                let start = len - width;
                let v = <S::u8s as SimdBase<S>>::from_slice(simd, bytes.get_unchecked(start..len));
                let mask = (v.simd_lt(ctrl) | v.simd_eq(quote) | v.simd_eq(backslash)).to_bitmask();
                let chunk = *v;
                ptr::copy_nonoverlapping(chunk.as_ref().as_ptr(), out.add(start), width);
                if mask != 0 {
                    return start + mask.trailing_zeros() as usize;
                }
            }
        } else {
            // Shorter than one native chunk: scan in 16-byte chunks first,
            // then one overlapping final 16-byte chunk.
            let ctrl16 = simd.splat_u8x16(0x20);
            let quote16 = simd.splat_u8x16(b'"');
            let backslash16 = simd.splat_u8x16(b'\\');
            let mut i = 0;
            while len - i >= 16 {
                let v = u8x16::from_slice(simd, bytes.get_unchecked(i..i + 16));
                let mask =
                    (v.simd_lt(ctrl16) | v.simd_eq(quote16) | v.simd_eq(backslash16)).to_bitmask();
                let chunk: [u8; 16] = v.into();
                ptr::copy_nonoverlapping(chunk.as_ptr(), out.add(i), 16);
                if mask != 0 {
                    return i + mask.trailing_zeros() as usize;
                }
                i += 16;
            }
            if i < len {
                let start = len - 16;
                let v = u8x16::from_slice(simd, bytes.get_unchecked(start..len));
                let mask =
                    (v.simd_lt(ctrl16) | v.simd_eq(quote16) | v.simd_eq(backslash16)).to_bitmask();
                let chunk: [u8; 16] = v.into();
                ptr::copy_nonoverlapping(chunk.as_ptr(), out.add(start), 16);
                if mask != 0 {
                    return start + mask.trailing_zeros() as usize;
                }
            }
        }
    }
    CLEAN_STRING
}

/// SWAR clean scan and copy for short strings and fallback targets.
///
/// # Safety
///
/// `out` must have room for `bytes.len().max(8)` bytes and must not overlap
/// `bytes`.
#[inline(always)]
unsafe fn copy_clean_swar(out: *mut u8, bytes: &[u8]) -> usize {
    // SAFETY: the caller reserves room for every store below.
    unsafe {
        let len = bytes.len();
        let src = bytes.as_ptr();
        let mut i = 0;
        while i + 8 <= len {
            let word = u64::from_le_bytes(*(src.add(i).cast::<[u8; 8]>()));
            if dangerous_mask(word) != 0 {
                return i;
            }
            ptr::copy_nonoverlapping(src.add(i), out.add(i), 8);
            i += 8;
        }
        if i < len {
            if len >= 8 {
                // The overlapping final word covers the partial tail; bytes
                // already checked clean are re-tested harmlessly.
                let word = u64::from_le_bytes(*(src.add(len - 8).cast::<[u8; 8]>()));
                if dangerous_mask(word) != 0 {
                    return i;
                }
                ptr::copy_nonoverlapping(src.add(len - 8), out.add(len - 8), 8);
            } else {
                // Shorter than one word: pad with spaces so the tail takes the
                // same SWAR test, and store the padded word in the reserved
                // tail slack.
                let mut chunk = [b' '; 8];
                copy_bytes(chunk.as_mut_ptr(), bytes);
                if dangerous_mask(u64::from_le_bytes(chunk)) != 0 {
                    return 0;
                }
                ptr::copy_nonoverlapping(chunk.as_ptr(), out, 8);
            }
        }
        CLEAN_STRING
    }
}

/// Escape `bytes` through the checked `push`/`extend` path, both quotes
/// included. Used by streaming sinks and for strings whose escaped length
/// would overflow `usize`.
pub(super) fn write_escaped_append<S: Sink + ?Sized>(out: &mut S, bytes: &[u8]) {
    out.push(b'"');
    let mut start = 0;
    let mut i = 0;
    while i + 8 <= bytes.len() {
        // SWAR pre-check on whole words: a word without any byte in
        // {< 0x20, '"', '\\'} is copied as one slice when it is finally
        // flushed. UTF-8 continuation bytes are >= 0x80, so the < 0x20 test
        // never trips mid-codepoint and words are safe to skip across. A
        // flagged word falls back to the byte-wise pass below.
        let w = u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
        if dangerous_mask(w) != 0 {
            start = escape_range(out, bytes, i, i + 8, start);
        }
        i += 8;
    }
    start = escape_range(out, bytes, i, bytes.len(), start);
    out.extend(&bytes[start..]);
    out.push(b'"');
}

/// Escape `bytes[from..]` to `w`, returning the advanced pointer. `bytes[..from]`
/// is assumed already written raw directly before `w`.
///
/// Runs of clean bytes are copied with `clean` and every flagged byte is
/// escaped with the table writer; the short tail below one SIMD chunk is
/// escaped byte-wise.
///
/// # Safety
///
/// `w` must point into a region with room for at most `(bytes.len() - from) * 6 + 8`
/// more bytes, and `w - from` must be a valid raw region endpoint.
#[inline]
pub(super) unsafe fn escape_tail(
    mut w: *mut u8,
    bytes: &[u8],
    from: usize,
    clean: CleanFn,
) -> *mut u8 {
    let len = bytes.len();
    let mut i = from;
    // SAFETY: every read stays inside `bytes`, and each write stays inside
    // the caller's worst-case expansion bound; the clean kernel writes only
    // within the suffix it is handed.
    unsafe {
        if len - i >= SIMD_CLEAN_MIN {
            // The scan stopped at a flagged byte; emit it before handing the
            // rest to the clean kernel so its first chunk is not rescanned.
            w = escape_byte(w, bytes[i]);
            i += 1;
        }
        while len - i >= SIMD_CLEAN_MIN {
            let n = clean(w, &bytes[i..]);
            if n == CLEAN_STRING {
                return w.add(len - i);
            }
            w = w.add(n);
            i += n;
            w = escape_byte(w, bytes[i]);
            i += 1;
        }
        if i < len {
            w = escape_short_suffix(w, bytes, i);
        }
        w
    }
}

/// SWAR mask of whole words: nonzero when the word holds any byte in
/// {< 0x20, `"` `\`}. UTF-8 continuation bytes are >= 0x80, so the
/// control-character test never trips mid-codepoint. Its borrow chain can
/// flag a clean byte following a control byte, which only occurs in a word
/// already marked dirty.
#[inline]
fn dangerous_mask(word: u64) -> u64 {
    (word.wrapping_sub(0x2020_2020_2020_2020) & !word & 0x8080_8080_8080_8080)
        | has_zero(word ^ 0x2222_2222_2222_2222)
        | has_zero(word ^ 0x5c5c_5c5c_5c5c_5c5c)
}

/// Whether `bytes` contains any byte the serializer escapes.
#[inline]
pub(super) fn needs_escape(bytes: &[u8]) -> bool {
    let len = bytes.len();
    let mut i = 0;
    while i + 8 <= len {
        if dangerous_mask(u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap())) != 0 {
            return true;
        }
        i += 8;
    }
    if i == len {
        return false;
    }
    if len >= 8 {
        // The overlapping final word covers the partial tail without a
        // separate short-buffer copy.
        return dangerous_mask(u64::from_le_bytes(bytes[len - 8..].try_into().unwrap())) != 0;
    }
    // Shorter than one word: pad with spaces (never escaped) so it takes the
    // same SWAR test instead of a per-byte table scan.
    let mut chunk = [b' '; 8];
    // SAFETY: `chunk` holds `len` bytes and `bytes` has length `len`.
    unsafe { copy_bytes(chunk.as_mut_ptr(), bytes) };
    dangerous_mask(u64::from_le_bytes(chunk)) != 0
}

/// Exact number of bytes the escaping writer produces for `bytes`, both
/// quotes included, or `None` when the sum overflows `usize`. Whole clean
/// words add their length through the same SWAR test [`needs_escape`] uses;
/// flagged words and the tail pay the per-byte expansion table.
#[inline(never)]
pub(super) fn escaped_len(bytes: &[u8]) -> Option<usize> {
    let mut len = bytes.len().checked_add(2)?;
    let mut i = 0;
    while i + 8 <= bytes.len() {
        if dangerous_mask(u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap())) != 0 {
            for &b in &bytes[i..i + 8] {
                len = len.checked_add(ESCAPE_EXPANSION[usize::from(ESCAPE[usize::from(b)])])?;
            }
        }
        i += 8;
    }
    for &b in &bytes[i..] {
        len = len.checked_add(ESCAPE_EXPANSION[usize::from(ESCAPE[usize::from(b)])])?;
    }
    Some(len)
}

/// Escape `bytes[from..]` byte-wise to `w`, returning the advanced pointer.
///
/// # Safety
///
/// `w` must point into a region with room for `(bytes.len() - from) * 6 + 8`
/// bytes.
#[inline]
pub(super) unsafe fn escape_short_suffix(mut w: *mut u8, bytes: &[u8], from: usize) -> *mut u8 {
    let mut src = unsafe { bytes.as_ptr().add(from) };
    let mut remaining = bytes.len() - from;
    // SAFETY: every read stays inside `bytes`; `escape_byte`'s bound covers
    // the writes.
    unsafe {
        while remaining >= 4 {
            w = escape_byte(w, *src);
            w = escape_byte(w, *src.add(1));
            w = escape_byte(w, *src.add(2));
            w = escape_byte(w, *src.add(3));
            src = src.add(4);
            remaining -= 4;
        }
        if remaining >= 2 {
            w = escape_byte(w, *src);
            w = escape_byte(w, *src.add(1));
            if remaining == 3 {
                w = escape_byte(w, *src.add(2));
            }
        } else if remaining == 1 {
            w = escape_byte(w, *src);
        }
    }
    w
}

/// Escape one byte to `w` and return the advanced pointer.
///
/// # Safety
///
/// `w` must point into a region with room for 8 bytes.
#[inline]
unsafe fn escape_byte(w: *mut u8, byte: u8) -> *mut u8 {
    // SAFETY: the caller reserves the full 8-byte table store.
    unsafe {
        let entry = ESCAPE_SEQ[usize::from(byte)];
        w.cast::<u64>().write_unaligned(entry.to_le());
        w.add((entry >> 56) as usize)
    }
}

/// Nonzero in the high bit of every byte that is zero in `x`, the SWAR
/// zero-byte test (`x - 0x01..` borrows through zero bytes). A byte flagged
/// only by an incoming borrow sits above a true zero, so `== 0` is exact for
/// "no dangerous byte" and false positives merely trigger the byte-wise
/// fallback.
const fn has_zero(x: u64) -> u64 {
    x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080
}

/// Byte-wise escape pass over `bytes[from..to]`, appending to `out` and
/// returning the first offset not yet flushed (an escape at `i` flushes
/// through `i`, so the new `start` is `i + 1`).
fn escape_range<S: Sink + ?Sized>(
    out: &mut S,
    bytes: &[u8],
    from: usize,
    to: usize,
    start: usize,
) -> usize {
    let mut start = start;
    for i in from..to {
        let byte = bytes[i];
        let class = ESCAPE[usize::from(byte)];
        if class == 0 {
            continue;
        }
        out.extend(&bytes[start..i]);
        out.push(b'\\');
        match class {
            CLASS_UNICODE => {
                out.extend(b"u00");
                out.push(HEX[usize::from(byte >> 4)]);
                out.push(HEX[usize::from(byte & 0x0f)]);
            },
            short => out.push(SHORT_ESCAPES[usize::from(short)]),
        }
        start = i + 1;
    }
    start
}
