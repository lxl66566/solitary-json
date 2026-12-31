//! Bit-mask helpers and offset emitters for the SIMD kernels.

use fearless_simd::Simd;

/// Minimum decision bytes in a block for the batch span path, where a clean
/// block's decision mask equals its quote mask: below this, the per-block
/// prefix mask overhead exceeds the per-string walk it replaces.
pub(super) const BATCH_MIN_QUOTES: u32 = 3;

/// Blocks per index-reserve batch. A 64-byte block emits at most 64 index
/// entries, so one `reserve(blocks * 64)` at the start of a batch covers
/// every push in its blocks and removes the per-block capacity check.
pub(super) const INDEX_RESERVE_BLOCKS: usize = 128;

/// [`odd_backslash_ends`] for a block starting outside a string. The
/// alternating-bit constant is materialized inside the branch; general
/// register operands keep the inline asm from reserving fixed registers that
/// the surrounding block loop wants for its own state.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub(super) fn block_escaped_mask(bs: u64) -> u64 {
    let mut out = bs;
    // SAFETY: pure register arithmetic on baseline x86_64 instructions.
    unsafe {
        core::arch::asm!(
            "mov {3}, 0x5555555555555555",
            "mov {2}, {0}",
            "shl {2}, 1",
            "not {2}",
            "and {2}, {0}",
            "mov {1}, {2}",
            "and {1}, {3}",
            "xor {2}, {1}",
            "add {1}, {0}",
            "add {2}, {0}",
            "not {0}",
            "and {1}, {0}",
            "and {2}, {0}",
            "xor {2}, {1}",
            "and {2}, {3}",
            "xor {1}, {2}",
            "mov {0}, {1}",
            inout(reg) out,
            out(reg) _,
            out(reg) _,
            out(reg) _,
            options(pure, nomem, nostack),
        );
    }
    out
}

/// Bit i of the returned mask is set when byte i directly follows an
/// odd-length run of backslashes, i.e. when byte i is escaped. Ported from
/// simdjson's `find_odd_backslash_sequences` (carry chains seeded at run
/// starts with the parity of their position); `ends_odd` is the pending
/// parity from the previous chunk.
pub(super) fn odd_backslash_ends(bs_bits: u64, ends_odd: bool) -> u64 {
    const EVEN_BITS: u64 = 0x5555_5555_5555_5555;
    const ODD_BITS: u64 = !EVEN_BITS;
    let prev = u64::from(ends_odd);
    let start_edges = bs_bits & !(bs_bits << 1);
    // An odd-length run ending the previous block flips which parity of run
    // start continues the chain at bit 0.
    let even_start_mask = EVEN_BITS ^ prev;
    let even_starts = start_edges & even_start_mask;
    let odd_starts = start_edges & !even_start_mask;
    let even_carries = bs_bits.wrapping_add(even_starts);
    let (odd_carries, _) = bs_bits.overflowing_add(odd_starts);
    let odd_carries = odd_carries | prev;
    let even_carry_ends = even_carries & !bs_bits;
    let odd_carry_ends = odd_carries & !bs_bits;
    (even_carry_ends & ODD_BITS) | (odd_carry_ends & EVEN_BITS)
}

/// Bit `i` is the parity of the low `i + 1` bits of `x`: the in-string state
/// after byte `i` when the set bits of `x` toggle quotes.
#[inline(always)]
pub(super) fn prefix_xor(mut x: u64) -> u64 {
    x ^= x << 1;
    x ^= x << 2;
    x ^= x << 4;
    x ^= x << 8;
    x ^= x << 16;
    x ^= x << 32;
    x
}

/// [`prefix_xor`] through one carry-less multiply by all ones over GF(2):
/// coefficient `k` of the low 64 product bits is the parity of bits `0..=k`.
///
/// # Safety
///
/// The current CPU must support AVX and PCLMULQDQ.
#[cfg(target_arch = "x86_64")]
#[inline]
pub(super) unsafe fn prefix_xor_clmul(x: u64) -> u64 {
    let mut out = x;
    // SAFETY: the caller guarantees AVX and PCLMULQDQ support; the operands
    // are general XMM registers so the asm does not pin allocation around it.
    unsafe {
        core::arch::asm!(
            "vmovq {1}, {0}",
            "vpcmpeqd {2}, {2}, {2}",
            "vpclmulqdq {1}, {1}, {2}, 0",
            "vmovq {0}, {1}",
            inout(reg) out,
            out(xmm_reg) _,
            out(xmm_reg) _,
            options(pure, nomem, nostack),
        );
    }
    out
}

/// Quote parity mask: bit `i` is set when byte `i` is inside a string or is
/// an opening quote, using carry-less multiply when the kernel has it.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub(super) fn quote_parity(compress: bool, quotes: u64) -> u64 {
    if compress {
        // SAFETY: callers reach this only with an AVX level active.
        return unsafe { prefix_xor_clmul(quotes) };
    }
    prefix_xor(quotes)
}

/// Write `base + bit` for every set bit of `bits` at `dst` and return the
/// number of entries written (its `bits.count_ones()`).
///
/// # Safety
///
/// `dst` must have room for every set bit of `bits` inside its allocation.
#[inline(always)]
#[allow(clippy::cast_possible_truncation)] // guarded by check_input_len
pub(super) unsafe fn write_bit_offsets(dst: *mut u32, base: usize, mut bits: u64) -> usize {
    let mut out = 0_usize;
    // SAFETY: the caller guarantees room for every set bit at `dst`.
    unsafe {
        while bits != 0 {
            let at = base + bits.trailing_zeros() as usize;
            dst.add(out).write(at as u32);
            out += 1;
            bits &= bits - 1;
        }
    }
    out
}

/// Append `base + bit` for every set bit of `bits` to `index`. The caller has
/// already reserved room for all set bits.
#[inline(always)]
#[allow(clippy::cast_possible_truncation)] // guarded by check_input_len
pub(super) fn push_bit_offsets(index: &mut Vec<u32>, base: usize, bits: u64) {
    let out = index.len();
    // SAFETY: the caller's reserve covers every set bit written here.
    let count = unsafe { write_bit_offsets(index.as_mut_ptr().add(out), base, bits) };
    // SAFETY: `count` entries were written from `out` within the reserve.
    unsafe { index.set_len(out + count) };
}

/// Lane offsets for the AVX-512 byte-compress path: byte `k` holds `k`.
#[cfg(target_arch = "x86_64")]
#[repr(align(64))]
struct AlignedLaneBytes([u8; 64]);

#[cfg(target_arch = "x86_64")]
#[allow(clippy::cast_possible_truncation)] // k is the loop index, 0..=63
const fn build_lane_bytes() -> AlignedLaneBytes {
    let mut t = [0_u8; 64];
    let mut k = 0_usize;
    while k < 64 {
        t[k] = k as u8;
        k += 1;
    }
    AlignedLaneBytes(t)
}

#[cfg(target_arch = "x86_64")]
static LANE_BYTES: AlignedLaneBytes = build_lane_bytes();

/// Write `base + bit` for every set bit of `bits` starting at `dst` using
/// one `vpcompressb` and up to four 16-lane widened stores, as many chunks as
/// the set-bit count needs. Returns the number of entries written (its
/// `bits.count_ones()`).
///
/// # Safety
///
/// The current CPU must support AVX-512BW, AVX-512F and AVX-512VBMI2, and
/// `dst` must have room for 64 `u32` entries.
#[cfg(target_arch = "x86_64")]
#[inline]
#[allow(clippy::cast_possible_truncation)] // guarded by check_input_len
#[target_feature(enable = "avx512bw,avx512f,avx512vbmi2")]
pub(super) unsafe fn write_bit_offsets_compress_avx512(
    dst: *mut u32,
    base: usize,
    bits: u64,
) -> usize {
    use core::arch::x86_64::{
        _mm512_add_epi32, _mm512_castsi512_si128, _mm512_cvtepu8_epi32, _mm512_extracti32x4_epi32,
        _mm512_load_si512, _mm512_maskz_compress_epi8, _mm512_set1_epi32, _mm512_storeu_si512,
    };
    let count = bits.count_ones() as usize;
    let lanes = unsafe { _mm512_load_si512(LANE_BYTES.0.as_ptr().cast()) };
    let packed = _mm512_maskz_compress_epi8(bits, lanes);
    let base = _mm512_set1_epi32((base as u32).cast_signed());
    // SAFETY: the caller guarantees room for 64 u32 entries at `dst`; each
    // 16-lane chunk holds the offsets of the next 16 set bits.
    unsafe {
        let v0 = _mm512_add_epi32(_mm512_cvtepu8_epi32(_mm512_castsi512_si128(packed)), base);
        _mm512_storeu_si512(dst.cast(), v0);
        if count > 16 {
            let v1 = _mm512_add_epi32(
                _mm512_cvtepu8_epi32(_mm512_extracti32x4_epi32::<1>(packed)),
                base,
            );
            _mm512_storeu_si512(dst.add(16).cast(), v1);
            if count > 32 {
                let v2 = _mm512_add_epi32(
                    _mm512_cvtepu8_epi32(_mm512_extracti32x4_epi32::<2>(packed)),
                    base,
                );
                _mm512_storeu_si512(dst.add(32).cast(), v2);
                if count > 48 {
                    let v3 = _mm512_add_epi32(
                        _mm512_cvtepu8_epi32(_mm512_extracti32x4_epi32::<3>(packed)),
                        base,
                    );
                    _mm512_storeu_si512(dst.add(48).cast(), v3);
                }
            }
        }
    }
    count
}

/// Append `base + bit` for every set bit of `bits` to `index` using the
/// AVX-512 byte-compress path. The caller's batch reserve keeps 64 entries
/// ahead, so every widened chunk store stays inside the allocation.
///
/// # Safety
///
/// The current CPU must support AVX-512BW, AVX-512F and AVX-512VBMI2.
#[cfg(all(test, target_arch = "x86_64"))]
#[inline]
#[allow(clippy::cast_possible_truncation)] // guarded by check_input_len
#[target_feature(enable = "avx512bw,avx512f,avx512vbmi2")]
pub(super) unsafe fn push_bit_offsets_compress_avx512(
    index: &mut Vec<u32>,
    base: usize,
    bits: u64,
) {
    let out = index.len();
    let count =
        unsafe { write_bit_offsets_compress_avx512(index.as_mut_ptr().add(out), base, bits) };
    // SAFETY: the caller's reserve covers `count` entries from `out`.
    unsafe { index.set_len(out + count) };
}

/// Write `base + bit` for every set bit of `bits` at `dst` using the
/// AVX-512 byte-compress path and return the number of entries written.
/// The caller's batch reserve keeps 64 entries ahead at `dst`.
///
/// # Safety
///
/// The current CPU must support AVX-512BW, AVX-512F and AVX-512VBMI2, and
/// `dst` must have room for 64 entries inside the index allocation.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
#[allow(clippy::cast_possible_truncation)] // guarded by check_input_len
pub(super) unsafe fn write_bit_offsets_compress<S: Simd>(
    _simd: S,
    dst: *mut u32,
    base: usize,
    bits: u64,
) -> usize {
    // SAFETY: callers reach this only with the AVX-512 classifier active and
    // guarantee room at `dst`.
    unsafe { write_bit_offsets_compress_avx512(dst, base, bits) }
}
