//! Exact decimal conversion and fallback float parsing.

use super::invalid;
use crate::Result;

fn signed(neg: bool, f: f64) -> f64 {
    f64::from_bits(f.to_bits() | (u64::from(neg) << 63))
}

/// Largest mantissa the exact fast path accepts: `acc as f64` is exact up to
/// and including 2^53.
const MAX_SIGNIFICANT_FAST: u64 = 1 << 53;

/// Powers of ten, each exactly representable in f64 (5^22 still fits the
/// 53-bit mantissa, 5^23 does not), indexed by the exponent 0..=22.
pub(super) static POW10_F64: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

/// Powers of ten as exact integers, indexed by the exponent 0..=22.
pub(super) static POW10_U128: [u128; 23] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
    1_000_000_000,
    10_000_000_000,
    100_000_000_000,
    1_000_000_000_000,
    10_000_000_000_000,
    100_000_000_000_000,
    1_000_000_000_000_000,
    10_000_000_000_000_000,
    100_000_000_000_000_000,
    1_000_000_000_000_000_000,
    10_000_000_000_000_000_000,
    100_000_000_000_000_000_000,
    1_000_000_000_000_000_000_000,
    10_000_000_000_000_000_000_000,
];

/// Correctly rounded `significant / 10^k` for `1 <= k <= 22`. The result is
/// always normal for the caller's range.
#[inline(always)]
#[allow(clippy::inline_always, clippy::cast_precision_loss)] // `u128 as f64` rounds; exact below 2^53
pub(super) fn exact_scaled_neg(significant: u64, k: usize, neg: bool) -> f64 {
    debug_assert!((1..=22).contains(&k));
    if significant <= MAX_SIGNIFICANT_FAST {
        // Exact: significant <= 2^53.
        let small = significant as f64;
        // SAFETY: `k` is in `1..=22`, inside `POW10_F64`.
        let pow = unsafe { *POW10_F64.get_unchecked(k) };
        signed(neg, small / pow)
    } else {
        div_pow10_round(significant, k, neg)
    }
}

/// Correctly rounded `significant * 10^exp` for `exp` in `[-22, 22]`.
/// Returns `None` only when a large positive exponent overflows the exact
/// `u128` product.
#[inline(always)]
#[allow(clippy::inline_always, clippy::cast_precision_loss)] // folds into the number dispatch; the exact u128 product rounds to nearest even
pub(super) fn exact_scaled(significant: u64, exp: i64, neg: bool) -> Option<f64> {
    debug_assert!((-22..=22).contains(&exp));
    #[allow(clippy::cast_possible_truncation)] // `exp` is in `[-22, 22]`
    let idx = exp.unsigned_abs() as usize;
    if exp < 0 {
        return Some(exact_scaled_neg(significant, idx, neg));
    }
    if significant <= MAX_SIGNIFICANT_FAST {
        #[allow(clippy::cast_precision_loss)] // exact: significant <= 2^53
        let small = significant as f64;
        // SAFETY: `idx` is in `0..=22`, inside `POW10_F64`.
        let pow = unsafe { *POW10_F64.get_unchecked(idx) };
        return Some(signed(neg, small * pow));
    }
    // SAFETY: `idx` is in `0..=22`, inside `POW10_U128`.
    let pow = unsafe { *POW10_U128.get_unchecked(idx) };
    // Exact integer product; `u128 as f64` rounds to nearest even.
    u128::from(significant)
        .checked_mul(pow)
        .map(|p| signed(neg, p as f64))
}

/// 128-bit normalized reciprocals `ceil(2^(bits + 127) / 5^k)` for
/// `k = 1..=22`, where `bits` is the bit length of `5^k`, stored as
/// `(high, low)` words. Each entry also carries the biased binary exponent
/// base `1023 + 63 + ((-k * 217706) >> 16)`, using the fixed-point
/// approximation `217706 / 2^16 ~ log2(10)`. Every reciprocal lies in
/// `[2^127, 2^128)`, so the scaled product of a normalized significand
/// yields the leading bits of `significant / 5^k` directly. Entry 0 is
/// unused so the table index is `k`.
#[repr(C)]
pub(super) struct Pow5Neg {
    pub(super) hi: u64,
    pub(super) lo: u64,
    pub(super) exp_bias: i64,
}

#[rustfmt::skip]
pub(super) static POW5_NEG: [Pow5Neg; 23] = [
    Pow5Neg { hi: 0, lo: 0, exp_bias: 0 },
    Pow5Neg { hi: 0xcccc_cccc_cccc_cccc, lo: 0xcccc_cccc_cccc_cccd, exp_bias: 1082 }, // 5^-1
    Pow5Neg { hi: 0xa3d7_0a3d_70a3_d70a, lo: 0x3d70_a3d7_0a3d_70a4, exp_bias: 1079 }, // 5^-2
    Pow5Neg { hi: 0x8312_6e97_8d4f_df3b, lo: 0x645a_1cac_0831_26ea, exp_bias: 1076 }, // 5^-3
    Pow5Neg { hi: 0xd1b7_1758_e219_652b, lo: 0xd3c3_6113_404e_a4a9, exp_bias: 1072 }, // 5^-4
    Pow5Neg { hi: 0xa7c5_ac47_1b47_8423, lo: 0x0fcf_80dc_3372_1d54, exp_bias: 1069 }, // 5^-5
    Pow5Neg { hi: 0x8637_bd05_af6c_69b5, lo: 0xa63f_9a49_c2c1_b110, exp_bias: 1066 }, // 5^-6
    Pow5Neg { hi: 0xd6bf_94d5_e57a_42bc, lo: 0x3d32_9076_0469_1b4d, exp_bias: 1062 }, // 5^-7
    Pow5Neg { hi: 0xabcc_7711_8461_cefc, lo: 0xfdc2_0d2b_36ba_7c3e, exp_bias: 1059 }, // 5^-8
    Pow5Neg { hi: 0x8970_5f41_36b4_a597, lo: 0x3168_0a88_f895_3031, exp_bias: 1056 }, // 5^-9
    Pow5Neg { hi: 0xdbe6_fece_bded_d5be, lo: 0xb573_440e_5a88_4d1c, exp_bias: 1052 }, // 5^-10
    Pow5Neg { hi: 0xafeb_ff0b_cb24_aafe, lo: 0xf78f_69a5_1539_d749, exp_bias: 1049 }, // 5^-11
    Pow5Neg { hi: 0x8cbc_cc09_6f50_88cb, lo: 0xf93f_87b7_442e_45d4, exp_bias: 1046 }, // 5^-12
    Pow5Neg { hi: 0xe12e_1342_4bb4_0e13, lo: 0x2865_a5f2_06b0_6fba, exp_bias: 1042 }, // 5^-13
    Pow5Neg { hi: 0xb424_dc35_095c_d80f, lo: 0x5384_84c1_9ef3_8c95, exp_bias: 1039 }, // 5^-14
    Pow5Neg { hi: 0x901d_7cf7_3ab0_acd9, lo: 0x0f9d_3701_4bf6_0a11, exp_bias: 1036 }, // 5^-15
    Pow5Neg { hi: 0xe695_94be_c44d_e15b, lo: 0x4c2e_be68_7989_a9b4, exp_bias: 1032 }, // 5^-16
    Pow5Neg { hi: 0xb877_aa32_36a4_b449, lo: 0x09be_feb9_fad4_87c3, exp_bias: 1029 }, // 5^-17
    Pow5Neg { hi: 0x9392_ee8e_921d_5d07, lo: 0x3aff_322e_6243_9fd0, exp_bias: 1026 }, // 5^-18
    Pow5Neg { hi: 0xec1e_4a7d_b695_61a5, lo: 0x2b31_e9e3_d06c_32e6, exp_bias: 1022 }, // 5^-19
    Pow5Neg { hi: 0xbce5_0864_9211_1aea, lo: 0x88f4_bb1c_a6bc_f585, exp_bias: 1019 }, // 5^-20
    Pow5Neg { hi: 0x971d_a050_74da_7bee, lo: 0xd3f6_fc16_ebca_5e04, exp_bias: 1016 }, // 5^-21
    Pow5Neg { hi: 0xf1c9_0080_baf7_2cb1, lo: 0x5324_c68b_12dd_6339, exp_bias: 1012 }, // 5^-22
];

/// Correctly rounded `significant / 10^k` for `significant > 2^53` and
/// `1 <= k <= 22`. The result is always normal for the caller's range. The
/// significand is normalized and multiplied by a 128-bit reciprocal of
/// `5^k`, taking the top product bits; one low-word addition resolves the
/// truncation when the high word is ambiguous. The `2^k` factor folded out of
/// `10^k` shifts the binary exponent only, and the round-to-even tie case is
/// corrected for `k <= 4`, the only exponents where a u64 significand can
/// land exactly halfway.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)] // bounded table-index/exponent conversions
pub(super) fn div_pow10_round(significant: u64, k: usize, neg: bool) -> f64 {
    debug_assert!(significant > MAX_SIGNIFICANT_FAST);
    debug_assert!((1..=22).contains(&k));
    let lz = significant.leading_zeros();
    let w = significant << lz;
    // SAFETY: `k` is in `1..=22`.
    let entry = unsafe { POW5_NEG.get_unchecked(k) };
    let prod = u128::from(w) * u128::from(entry.hi);
    let mut lo = prod as u64;
    let mut hi = (prod >> 64) as u64;
    // The 54-bit mantissa drops 9 or 10 bits of the high word; a low-product
    // carry can change it only when the low 9 bits are all set (conservative
    // by one bit when `upperbit` is 1).
    #[allow(clippy::verbose_bit_mask)] // the low-9-bit carry window reads directly as a mask
    if (hi.wrapping_add(1) & 0x1ff) == 0 {
        let second_hi = ((u128::from(w) * u128::from(entry.lo)) >> 64) as u64;
        let new_lo = lo.wrapping_add(second_hi);
        if second_hi > new_lo {
            hi = hi.wrapping_add(1);
        }
        lo = new_lo;
    }
    let upperbit = hi >> 63;
    let shift = (9 + upperbit) as u32;
    let mut mantissa = hi >> shift;
    let biased = (entry.exp_bias as u64) + upperbit - u64::from(lz) - 1;
    debug_assert!(biased <= 0x7fd);
    // Correct the rare exact half-way case where the truncated reciprocal
    // lands on the rounding boundary.
    if k <= 4 {
        mantissa = tie_to_even(mantissa, hi, lo, shift);
    }
    mantissa = (mantissa + 1) >> 1;
    // The rounded mantissa is in `[2^52, 2^53]`: adding it to the shifted
    // exponent field replaces the implicit leading bit, and a mantissa of
    // exactly `2^53` carries into the exponent like the normalized form.
    let sign = u64::from(neg) << 63;
    f64::from_bits((biased << 52).wrapping_add(mantissa) | sign)
}

/// Clear the low mantissa bit on an exact round-to-even tie for exponents
/// `-4..=-1`.
#[inline(always)]
#[allow(clippy::inline_always)]
fn tie_to_even(mantissa: u64, hi: u64, lo: u64, shift: u32) -> u64 {
    if lo <= 1 && (mantissa & 3) == 1 && (mantissa << shift) == hi {
        mantissa & !1
    } else {
        mantissa
    }
}

/// Evaluate an unsigned, grammar-validated decimal token `bytes[start..end]`
/// with `fast_float2` (correctly rounded). Returns the non-negative magnitude.
fn parse_f64_abs(bytes: &[u8], offset: usize, start: usize, end: usize) -> Result<f64> {
    let token = &bytes[start..end];
    fast_float2::parse::<f64, _>(token).map_err(|_| invalid(bytes, offset))
}

/// Cold fallback for values outside the exact window: parse with
/// `fast_float2`, apply the sign, and reject float overflow.
#[cold]
pub(super) fn parse_f64_checked(
    bytes: &[u8],
    offset: usize,
    start: usize,
    end: usize,
    neg: bool,
) -> Result<f64> {
    let magnitude = parse_f64_abs(bytes, offset, start, end)?;
    let value = signed(neg, magnitude);
    if !value.is_finite() {
        return Err(invalid(bytes, offset));
    }
    Ok(value)
}

/// Parse a grammar-validated number token directly to `f32` with one decimal
/// rounding; overflow to infinity is rejected at `start`.
#[cold]
pub(super) fn parse_f32_checked(bytes: &[u8], start: usize, end: usize) -> Result<f32> {
    let token = &bytes[start..end];
    let value = fast_float2::parse::<f32, _>(token).map_err(|_| invalid(bytes, start))?;
    if !value.is_finite() {
        return Err(invalid(bytes, start));
    }
    Ok(value)
}
