//! Byte classification for each SIMD backend.

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
use fearless_simd::Level;
#[cfg(target_arch = "x86_64")]
use fearless_simd::{Avx2, Avx512, u8x32, u8x64};
use fearless_simd::{Simd, prelude::*, u8x16};

/// Mask of the bytes equal to `byte` in one 128-bit lane, in the low 16
/// bits.
#[inline(always)]
fn eq_mask16<S: Simd>(simd: S, lane: u8x16<S>, byte: u8) -> u64 {
    lane.simd_eq(simd.splat_u8x16(byte)).to_bitmask()
}

/// Mask of the bytes whose unsigned value is `<= bound`, in the low 16 bits.
#[inline(always)]
fn le_mask16<S: Simd>(simd: S, lane: u8x16<S>, bound: u8) -> u64 {
    lane.simd_le(simd.splat_u8x16(bound)).to_bitmask()
}

/// Load `width` bytes at `at` at the level's native width, without the
/// slice bounds check. Callers guarantee `at + width <= bytes.len()`: the
/// 64-byte block classifiers pass an offset inside the block, and the string
/// skipper checks its own `i + width <= len` loop bound.
#[inline(always)]
pub(super) fn load_native<S: Simd>(simd: S, bytes: &[u8], at: usize) -> S::u8s {
    let width = <S::u8s as SimdBase<S>>::LEN;
    debug_assert!(at + width <= bytes.len());
    // SAFETY: callers guarantee `at + width <= bytes.len()` as documented
    // above.
    <S::u8s as SimdBase<S>>::from_slice(simd, unsafe { bytes.get_unchecked(at..at + width) })
}

/// Load 16 bytes at `at` as one 128-bit lane on any level (including the
/// wide lanes, for the generic classifier). Same caller contract as
/// [`load_native`].
#[inline(always)]
fn load16<S: Simd>(simd: S, bytes: &[u8], at: usize) -> u8x16<S> {
    debug_assert!(at + 16 <= bytes.len());
    // SAFETY: callers run a `i + 64 <= len` block loop and pass `at` inside
    // `[i, i + 48]`, so `at + 16 <= i + 64 <= len`.
    u8x16::from_slice(simd, unsafe { bytes.get_unchecked(at..at + 16) })
}

/// Load 64 bytes at `i` as four 128-bit lanes, unaligned like the scalar
/// reads they replace. Callers guarantee 64 readable bytes at `i`.
#[inline(always)]
fn load64<S: Simd>(simd: S, bytes: &[u8], i: usize) -> [u8x16<S>; 4] {
    [
        load16(simd, bytes, i),
        load16(simd, bytes, i + 16),
        load16(simd, bytes, i + 32),
        load16(simd, bytes, i + 48),
    ]
}

/// Preloaded classification tables and constants for the generic kernels.
#[derive(Clone, Copy)]
pub(super) struct GenericKernel<S: Simd> {
    simd: S,
    ws: u8x16<S>,
    lo: u8x16<S>,
    hi: u8x16<S>,
    zero: u8x16<S>,
    low_nibble: u8x16<S>,
    bs: u8x16<S>,
    quote: u8x16<S>,
    limit: u8x16<S>,
}

impl<S: Simd> GenericKernel<S> {
    #[inline(always)]
    fn new(simd: S) -> Self {
        Self {
            simd,
            ws: u8x16::from_slice(simd, &WS_LUT),
            lo: u8x16::from_slice(simd, &LO_LUT),
            hi: u8x16::from_slice(simd, &HI_LUT),
            zero: simd.splat_u8x16(0),
            low_nibble: simd.splat_u8x16(0x0f),
            bs: simd.splat_u8x16(b'\\'),
            quote: simd.splat_u8x16(b'"'),
            limit: simd.splat_u8x16(0x1f),
        }
    }
}

/// Preloaded classification tables and constants for AVX2.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
pub(super) struct Avx2Kernel {
    simd: Avx2,
    ws: u8x32<Avx2>,
    lo: u8x32<Avx2>,
    hi: u8x32<Avx2>,
    zero: u8x32<Avx2>,
    bs: u8x32<Avx2>,
    quote: u8x32<Avx2>,
    limit: u8x32<Avx2>,
}

#[cfg(target_arch = "x86_64")]
impl Avx2Kernel {
    #[inline(always)]
    fn new(simd: Avx2) -> Self {
        Self {
            simd,
            ws: u8x32::from_slice(simd, &WS_LUT32),
            lo: u8x32::from_slice(simd, &LO_LUT32),
            hi: u8x32::from_slice(simd, &HI_LUT32),
            zero: simd.splat_u8x32(0),
            bs: simd.splat_u8x32(b'\\'),
            quote: simd.splat_u8x32(b'"'),
            limit: simd.splat_u8x32(0x1f),
        }
    }
}

/// Preloaded classification tables and constants for AVX-512.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
pub(super) struct Avx512Kernel {
    simd: Avx512,
    bs: u8x64<Avx512>,
    quote: u8x64<Avx512>,
    limit: u8x64<Avx512>,
}

#[cfg(target_arch = "x86_64")]
impl Avx512Kernel {
    #[inline(always)]
    fn new(simd: Avx512) -> Self {
        Self {
            simd,
            bs: simd.splat_u8x64(b'\\'),
            quote: simd.splat_u8x64(b'"'),
            limit: simd.splat_u8x64(0x1f),
        }
    }
}

/// Classification strategy for one scan. `Simd::level()` is a real call that
/// cannot fold inside the block loop, so the level is inspected once per
/// scan and the per-block dispatch is a match on this value.
// The preloaded vector tables make the wide variants large; the classifier
// is constructed once per scan and passed by reference.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Copy)]
pub(super) enum Classifier<S: Simd> {
    /// Nibble tables where dynamic shuffles are native, compare chains
    /// otherwise (all levels except the x86 wide lanes).
    Generic {
        tables: bool,
        kernel: GenericKernel<S>,
    },
    #[cfg(target_arch = "x86_64")]
    Avx2(Avx2Kernel),
    #[cfg(target_arch = "x86_64")]
    Avx512(Avx512Kernel),
}

#[cfg(test)]
impl<S: Simd> Classifier<S> {
    /// Whether this classifier uses the AVX-512 backend.
    #[inline(always)]
    pub(super) fn is_avx512(&self) -> bool {
        #[cfg(target_arch = "x86_64")]
        {
            matches!(self, Self::Avx512(_))
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            false
        }
    }
}

/// Inspect the level once per scan.
pub(super) fn classifier<S: Simd>(simd: S) -> Classifier<S> {
    #[cfg(target_arch = "x86_64")]
    match simd.level() {
        Level::Avx512(tok) => return Classifier::Avx512(Avx512Kernel::new(tok)),
        Level::Avx2(tok) => return Classifier::Avx2(Avx2Kernel::new(tok)),
        _ => {},
    }
    Classifier::Generic {
        tables: tables_native(simd),
        kernel: GenericKernel::new(simd),
    }
}

/// 128-entry ASCII class code table for the AVX-512 two-table byte lookup:
/// token `0x80`, structural `0x40`, whitespace `0x20`, invalid `0x00`.
#[cfg(target_arch = "x86_64")]
#[allow(clippy::cast_possible_truncation)] // b is the loop index, 0..=127
pub(super) const fn build_avx512_lut() -> [u8; 128] {
    let mut t = [0_u8; 128];
    let mut b = 0_usize;
    while b < 128 {
        let c = b as u8;
        t[b] = if matches!(c, b'{' | b'}' | b'[' | b']' | b',' | b':') {
            0x40
        } else if matches!(c, b' ' | b'\t' | b'\n' | b'\r') {
            0x20
        } else if matches!(c, 0x21..=0x7e) && c != b'"' {
            0x80
        } else {
            0
        };
        b += 1;
    }
    t
}

#[cfg(target_arch = "x86_64")]
#[repr(align(64))]
struct AlignedLut([u8; 128]);

#[cfg(target_arch = "x86_64")]
static AVX512_CLASS_LUT: AlignedLut = AlignedLut(build_avx512_lut());

/// AVX-512 classification through one clamped 128-entry `vpermi2b` lookup:
/// bytes above ASCII clamp to the invalid entry at index 127.
///
/// # Safety
///
/// The current CPU must support AVX-512BW, AVX-512F and AVX-512VBMI.
#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx512bw,avx512f,avx512vbmi")]
unsafe fn classify_avx512_raw(bytes: &[u8], i: usize) -> (u64, u64, u64) {
    use core::arch::x86_64::{
        _mm512_cmpeq_epi8_mask, _mm512_load_si512, _mm512_loadu_si512, _mm512_min_epu8,
        _mm512_movepi8_mask, _mm512_permutex2var_epi8, _mm512_set1_epi8, _mm512_setzero_si512,
        _mm512_test_epi8_mask,
    };
    let b = unsafe { _mm512_loadu_si512(bytes.as_ptr().add(i).cast()) };
    let ptr = AVX512_CLASS_LUT.0.as_ptr();
    let lo = unsafe { _mm512_load_si512(ptr.cast()) };
    let hi = unsafe { _mm512_load_si512(ptr.add(64).cast()) };
    let clamped = _mm512_min_epu8(b, _mm512_set1_epi8(127));
    let cls = _mm512_permutex2var_epi8(lo, clamped, hi);
    let tok = _mm512_movepi8_mask(cls);
    let special = _mm512_test_epi8_mask(cls, _mm512_set1_epi8(0x40));
    let rare = _mm512_cmpeq_epi8_mask(cls, _mm512_setzero_si512());
    (rare, tok, special)
}

/// Classify the 64 bytes at `i`: `(whitespace, token, structural)` masks,
/// where whitespace is exactly the RFC 8259 set `{0x09, 0x0A, 0x0D, 0x20}`.
/// Callers guarantee 64 readable bytes at `i`.
#[inline(always)]
pub(super) fn classify_with<S: Simd>(c: &Classifier<S>, bytes: &[u8], i: usize) -> (u64, u64, u64) {
    match c {
        Classifier::Generic { tables, kernel } => {
            let blocks = load64(kernel.simd, bytes, i);
            if *tables {
                classify_tables(kernel, blocks)
            } else {
                classify_compares(kernel.simd, blocks)
            }
        },
        #[cfg(target_arch = "x86_64")]
        Classifier::Avx2(kernel) => classify_avx2(kernel, bytes, i),
        #[cfg(target_arch = "x86_64")]
        Classifier::Avx512(_) => {
            let (rare, tok, special) = unsafe { classify_avx512_raw(bytes, i) };
            (!(rare | tok | special), tok, special)
        },
    }
}

/// AVX-512 classification returning the decision mask directly, avoiding
/// the complement around the whitespace mask.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub(super) fn classify_avx512_block(bytes: &[u8], i: usize) -> (u64, u64, u64) {
    // SAFETY: callers reach this only with the AVX-512 classifier active.
    unsafe { classify_avx512_raw(bytes, i) }
}

/// Whether this level lowers dynamic byte shuffles to a native instruction.
fn tables_native<S: Simd>(simd: S) -> bool {
    if simd.level().is_fallback() {
        return false;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if matches!(simd.level(), Level::Sse2(_)) {
        return false;
    }
    true
}

/// Compare-chain classification: byte classes from unsigned range and
/// equality compares. Used on levels without a native dynamic byte shuffle
/// (SSE2, the fallback), whose emulated shuffles cost more than this whole
/// chain.
#[inline(always)]
fn classify_compares<S: Simd>(simd: S, blocks: [u8x16<S>; 4]) -> (u64, u64, u64) {
    let mut ws = 0_u64;
    let mut tok = 0_u64;
    let mut special = 0_u64;
    for (lane, b) in blocks.into_iter().enumerate() {
        let ws_lane = eq_mask16(simd, b, b' ')
            | eq_mask16(simd, b, b'\t')
            | eq_mask16(simd, b, b'\n')
            | eq_mask16(simd, b, b'\r');
        let special_lane = eq_mask16(simd, b, b'{')
            | eq_mask16(simd, b, b'}')
            | eq_mask16(simd, b, b'[')
            | eq_mask16(simd, b, b']')
            | eq_mask16(simd, b, b',')
            | eq_mask16(simd, b, b':');
        // Printable ASCII minus quote and structural bytes.
        let printable = le_mask16(simd, b, 0x7e) & !le_mask16(simd, b, 0x20);
        let tok_lane = printable & !eq_mask16(simd, b, b'"') & !special_lane;
        let shift = 16 * lane;
        ws |= ws_lane << shift;
        tok |= tok_lane << shift;
        special |= special_lane << shift;
    }
    (ws, tok, special)
}

/// Self-match whitespace table for the nibble classifier: entry `l` equals
/// byte `l` exactly when `l` is whitespace; every other entry has a low
/// nibble different from its index, so no byte can compare equal to it.
static WS_LUT: [u8; 16] = [
    0x20, 0x64, 0x64, 0x64, 0x11, 0x64, 0x71, 0x02, 0x64, 0x09, 0x0a, 0x64, 0x64, 0x0d, 0x64, 0x64,
];

/// Low-nibble halves of the token and structural rectangle tables.
///
/// Each bit below owns one rectangle `H_b x L_b` (high-nibble set times
/// low-nibble set) of the target byte sets; a byte's class is the AND of the
/// bits its two nibbles select:
///
/// ```text
/// bit 0: h{2}   x l{1,3..B,D..F}    token bytes in 0x2x (minus quote, comma)
/// bit 1: h{3}   x l{0..9,B..F}      token bytes in 0x3x (minus colon)
/// bit 2: h{4,6} x l{0..F}           token bytes in 0x4x, 0x6x
/// bit 3: h{5}   x l{0..A,C,E,F}      token bytes in 0x5x (minus [ ])
/// bit 4: h{7}   x l{0..A,C,E}       token bytes in 0x7x (minus { } DEL)
/// bit 5: h{5,7} x l{B,D}            [ ] { }
/// bit 6: h{2}   x l{C}              ,
/// bit 7: h{3}   x l{A}              :
/// ```
///
/// Bits 0-4 mark token rectangles and bits 5-7 structural ones, so a nonzero
/// low-half byte means token and a nonzero top-three-bits byte means
/// structural. The exhaustive test below pins the tables to
/// [`crate::parser::stage1::CLASSES`].
const fn build_lo_lut() -> [u8; 16] {
    let mut t = [0_u8; 16];
    let mut n = 0_u8;
    while n < 16 {
        let mut v = 0_u8;
        if matches!(n, 1 | 3..=11 | 13..=15) {
            v |= 1 << 0;
        }
        if n <= 9 || n >= 11 {
            v |= 1 << 1;
        }
        v |= 1 << 2;
        if n <= 10 || matches!(n, 12 | 14 | 15) {
            v |= 1 << 3;
        }
        if n <= 10 || matches!(n, 12 | 14) {
            v |= 1 << 4;
        }
        if matches!(n, 11 | 13) {
            v |= 1 << 5;
        }
        if n == 12 {
            v |= 1 << 6;
        }
        if n == 10 {
            v |= 1 << 7;
        }
        t[n as usize] = v;
        n += 1;
    }
    t
}

const fn build_hi_lut() -> [u8; 16] {
    let mut t = [0_u8; 16];
    let mut n = 0_u8;
    while n < 16 {
        let mut v = 0_u8;
        if n == 2 {
            v |= 1 << 0;
            v |= 1 << 6;
        }
        if n == 3 {
            v |= 1 << 1;
            v |= 1 << 7;
        }
        if n == 4 || n == 6 {
            v |= 1 << 2;
        }
        if n == 5 {
            v |= 1 << 3;
            v |= 1 << 5;
        }
        if n == 7 {
            v |= 1 << 4;
            v |= 1 << 5;
        }
        t[n as usize] = v;
        n += 1;
    }
    t
}

static LO_LUT: [u8; 16] = build_lo_lut();
static HI_LUT: [u8; 16] = build_hi_lut();

/// Duplicate a 16-byte table across both 128-bit lanes of a 32-byte table.
#[cfg(target_arch = "x86_64")]
const fn doubled(lut: [u8; 16]) -> [u8; 32] {
    let mut out = [0_u8; 32];
    let mut half = 0;
    while half < 2 {
        let mut k = 0;
        while k < 16 {
            out[half * 16 + k] = lut[k];
            k += 1;
        }
        half += 1;
    }
    out
}

#[cfg(target_arch = "x86_64")]
static WS_LUT32: [u8; 32] = doubled(WS_LUT);
#[cfg(target_arch = "x86_64")]
static LO_LUT32: [u8; 32] = doubled(LO_LUT);
#[cfg(target_arch = "x86_64")]
static HI_LUT32: [u8; 32] = doubled(HI_LUT);

/// AVX2 classification through native 256-bit lanes: two lanes of
/// shuffle-fed nibble lookups at simdjson's original op count.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn classify_avx2(k: &Avx2Kernel, bytes: &[u8], i: usize) -> (u64, u64, u64) {
    let simd = k.simd;
    let mut ws = 0_u64;
    let mut tok = 0_u64;
    let mut special = 0_u64;
    for (lane, b) in [
        load_native(simd, bytes, i),
        load_native(simd, bytes, i + 32),
    ]
    .into_iter()
    .enumerate()
    {
        // `vpshufb` indexes by the low 4 bits and zeroes lanes whose index
        // has bit 7 set. Passing the raw byte therefore selects the tables by
        // low nibble for ASCII and yields zero for non-ASCII bytes, which
        // matches the class tables without masking the low nibble first.
        let cls = simd.swizzle_dyn_within_blocks_u8x32(k.lo, b)
            & simd.swizzle_dyn_within_blocks_u8x32(k.hi, b >> 4);
        let ws_lane = b.simd_eq(simd.swizzle_dyn_within_blocks_u8x32(k.ws, b));
        let tok_lane = (cls & 0x1f).simd_ne(k.zero);
        let special_lane = (cls & 0xe0).simd_ne(k.zero);
        let shift = 32 * lane;
        ws |= ws_lane.to_bitmask() << shift;
        tok |= tok_lane.to_bitmask() << shift;
        special |= special_lane.to_bitmask() << shift;
    }
    (ws, tok, special)
}

/// Nibble-table classification (the simdjson scheme): one shuffle per nibble
/// replaces the compare chains, producing all three masks in a handful of
/// vector ops per 128-bit lane.
#[inline(always)]
fn classify_tables<S: Simd>(k: &GenericKernel<S>, blocks: [u8x16<S>; 4]) -> (u64, u64, u64) {
    let simd = k.simd;
    let mut ws = 0_u64;
    let mut tok = 0_u64;
    let mut special = 0_u64;
    for (lane, b) in blocks.into_iter().enumerate() {
        let lo = b & k.low_nibble;
        let cls = simd.swizzle_dyn_within_blocks_u8x16(k.lo, lo)
            & simd.swizzle_dyn_within_blocks_u8x16(k.hi, b >> 4);
        let ws_lane = b.simd_eq(simd.swizzle_dyn_within_blocks_u8x16(k.ws, lo));
        let tok_lane = (cls & 0x1f).simd_ne(k.zero);
        let special_lane = (cls & 0xe0).simd_ne(k.zero);
        let shift = 16 * lane;
        ws |= ws_lane.to_bitmask() << shift;
        tok |= tok_lane.to_bitmask() << shift;
        special |= special_lane.to_bitmask() << shift;
    }
    (ws, tok, special)
}

/// Masks of bytes in the block at `i`: backslash or raw control byte (`<
/// 0x20`), which dirties a string before its closer, and double quotes.
/// Callers guarantee 64 readable bytes at `i`.
#[inline(always)]
pub(super) fn string_masks<S: Simd, const WITH_QUOTES: bool>(
    c: &Classifier<S>,
    bytes: &[u8],
    i: usize,
) -> (u64, u64) {
    match c {
        Classifier::Generic { kernel, .. } => {
            let simd = kernel.simd;
            let blocks = load64(simd, bytes, i);
            let mut dirty = 0_u64;
            let mut quotes = 0_u64;
            for (lane, b) in blocks.into_iter().enumerate() {
                dirty |=
                    (b.simd_eq(kernel.bs) | b.simd_le(kernel.limit)).to_bitmask() << (16 * lane);
                if WITH_QUOTES {
                    quotes |= b.simd_eq(kernel.quote).to_bitmask() << (16 * lane);
                }
            }
            (dirty, quotes)
        },
        #[cfg(target_arch = "x86_64")]
        Classifier::Avx2(kernel) => {
            let simd = kernel.simd;
            let mut dirty = 0_u64;
            let mut quotes = 0_u64;
            for (lane, b) in [
                load_native(simd, bytes, i),
                load_native(simd, bytes, i + 32),
            ]
            .into_iter()
            .enumerate()
            {
                let shift = 32 * lane;
                dirty |= (b.simd_eq(kernel.bs) | b.simd_le(kernel.limit)).to_bitmask() << shift;
                if WITH_QUOTES {
                    quotes |= b.simd_eq(kernel.quote).to_bitmask() << shift;
                }
            }
            (dirty, quotes)
        },
        #[cfg(target_arch = "x86_64")]
        Classifier::Avx512(kernel) => {
            let simd = kernel.simd;
            let b = load_native(simd, bytes, i);
            let dirty = b.simd_eq(kernel.bs) | b.simd_le(kernel.limit);
            let quotes = if WITH_QUOTES {
                b.simd_eq(kernel.quote).to_bitmask()
            } else {
                0
            };
            (dirty.to_bitmask(), quotes)
        },
    }
}

/// Mask of the backslash bytes in the block at `i`. Callers guarantee 64
/// readable bytes at `i`.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub(super) fn backslash_mask<S: Simd>(c: &Classifier<S>, bytes: &[u8], i: usize) -> u64 {
    match c {
        Classifier::Generic { kernel, .. } => {
            let simd = kernel.simd;
            let mut bs = 0_u64;
            for (lane, b) in load64(simd, bytes, i).into_iter().enumerate() {
                bs |= b.simd_eq(kernel.bs).to_bitmask() << (16 * lane);
            }
            bs
        },
        #[cfg(target_arch = "x86_64")]
        Classifier::Avx2(kernel) => {
            let simd = kernel.simd;
            let mut bs = 0_u64;
            for (lane, b) in [
                load_native(simd, bytes, i),
                load_native(simd, bytes, i + 32),
            ]
            .into_iter()
            .enumerate()
            {
                bs |= b.simd_eq(kernel.bs).to_bitmask() << (32 * lane);
            }
            bs
        },
        #[cfg(target_arch = "x86_64")]
        Classifier::Avx512(kernel) => load_native(kernel.simd, bytes, i)
            .simd_eq(kernel.bs)
            .to_bitmask(),
    }
}
