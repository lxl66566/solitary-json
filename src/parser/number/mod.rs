//! Strict RFC 8259 number parsing.
//!
//! Grammar: `-? (0 | [1-9][0-9]*) (\.[0-9]+)? ([eE][+-]?[0-9]+)?`.
//! No leading plus, leading zero, hex, `Infinity`, or `NaN`; a fraction needs
//! a digit on both sides and an exponent needs digits after its sign.
//!
//! Integer narrowing: non-negative integer literals that fit `u64` become
//! `U64`; negative integer literals that fit `i64` become `I64`; larger
//! magnitudes become correctly rounded `F64`. The integer spelling `-0`
//! becomes `I64(0)` (there is no signed-zero integer variant); spellings
//! with a fraction or exponent (`-0.0`, `-0e0`) reach `F64` and keep `-0.0`.
//!
//! Float overflow (a finite decimal whose correctly rounded `f64` is
//! infinite, e.g. `1e309`) is rejected as [`ErrorKind::InvalidNumber`], the
//! same choice as `serde_json`. Underflow to zero (including negative zero)
//! is accepted. All number errors report the literal's starting offset.
//!
//! Decimal spellings whose digit accumulator did not overflow `u64` and
//! whose decimal exponent is in `[-22, 22]` are converted exactly: SWAR digit
//! accumulation feeds one exact f64 multiply or divide for significands up
//! to `2^53`, an exact `u128` product for larger significands with
//! non-negative exponents, or a normalized 128-bit reciprocal of `5^k`
//! (Eisel-Lemire style, with high-word ambiguity resolution and half-to-even
//! tie correction) for larger significands with negative exponents. Every
//! other float goes to `fast_float2`, whose Eisel-Lemire path and
//! long-mantissa fallback give correctly rounded results.
//!
//! [`scan`] is the token-level primitive shared with the serde deserializer:
//! it validates the strict grammar and trailing token boundary, returns the
//! token end offset and classification, and defers float conversion. Wide
//! integer magnitudes are decoded on demand through `u128` by
//! [`NumberKind::integer_magnitude`]; float rounding happens only in
//! [`NumberKind::to_f64`] and [`NumberKind::to_f32`] (or the DOM sink), so
//! skipped values stay unrounded and `f32` targets round once directly from
//! the decimal token. [`scan_kind`] is the serde hot-path adapter that writes
//! the token end through an out parameter and returns only the class.

// The token-level scan views are consumed by the serde deserializer.
#![cfg_attr(not(feature = "serde"), allow(dead_code))]

mod decimal;
mod digits;
#[cfg(test)]
mod tests;

use decimal::{exact_scaled, exact_scaled_neg, parse_f32_checked, parse_f64_checked};
use digits::{
    POW10_U64, accumulate_u128, combine_eight_digits, consume_digits, consume_digits_chunk,
    non_digit_mask, parse_eight_digits, push_digits, value_of_digits,
};

use crate::{
    Error, ErrorKind, Result,
    parser::{error_at, stage1::is_token_byte},
    value::Value,
};

/// A parsed number split by variant for callers that dispatch without
/// building a DOM [`Value`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Num {
    I64(i64),
    U64(u64),
    F64(f64),
}

/// A scanned strict JSON number token and the offset just past it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScannedNumber {
    pub(crate) end: usize,
    pub(crate) kind: NumberKind,
}

/// Number token class: exact small integers, wide integers decoded on demand,
/// or a float spelling awaiting conversion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum NumberKind {
    /// Non-negative pure integer fitting `u64`.
    U64(u64),
    /// Negative pure integer fitting `i64` (including `-0`, which is `0`).
    I64(i64),
    /// Pure integer outside the `u64`/`i64` ranges.
    BigInt { neg: bool },
    /// Literal with a fraction or exponent: significand and packed
    /// exponent/sign/overflow metadata.
    Float { acc: u64, meta: u32 },
}

/// Accumulated float significand and decimal exponent from a scan.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FloatParts {
    acc: u64,
    overflow: bool,
    dec_exp: i32,
    neg: bool,
}

impl FloatParts {
    const EXP_BIAS: i32 = 1 << 29;
    const EXP_MASK: u32 = (1 << 30) - 1;
    const NEG_BIT: u32 = 1 << 31;
    const OVERFLOW_BIT: u32 = 1 << 30;

    /// Packed encoding for the 16-byte class enum; exponents outside the
    /// 30-bit range clamp away from the exact `[-22, 22]` window, which falls
    /// back to `fast_float2` over the token slice.
    #[allow(clippy::cast_sign_loss)] // encoded exponent is biased into 30 bits
    fn encode(self) -> (u64, u32) {
        let exp = self.dec_exp.clamp(-Self::EXP_BIAS, Self::EXP_BIAS - 1) + Self::EXP_BIAS;
        let meta = (exp as u32)
            | (u32::from(self.overflow) * Self::OVERFLOW_BIT)
            | (u32::from(self.neg) * Self::NEG_BIT);
        (self.acc, meta)
    }

    #[allow(clippy::cast_possible_wrap)] // biased 30-bit exponent fits i32
    fn decode(acc: u64, meta: u32) -> Self {
        Self {
            acc,
            overflow: meta & Self::OVERFLOW_BIT != 0,
            dec_exp: (meta & Self::EXP_MASK) as i32 - Self::EXP_BIAS,
            neg: meta & Self::NEG_BIT != 0,
        }
    }

    #[allow(clippy::cast_possible_truncation)] // clamped to the i32 range
    fn new(acc: u64, overflow: bool, dec_exp: i64, neg: bool) -> Self {
        Self {
            acc,
            overflow,
            dec_exp: dec_exp.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            neg,
        }
    }

    /// Exact short fraction window: `frac_len` is in `1..=15` and the
    /// significand fits `u64` without overflow.
    #[inline(always)]
    #[allow(
        clippy::inline_always,
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap
    )]
    fn window(acc: u64, frac_len: usize, neg: bool) -> Self {
        debug_assert!((1..=15).contains(&frac_len));
        Self {
            acc,
            overflow: false,
            dec_exp: -(frac_len as i32),
            neg,
        }
    }

    /// Convert after grammar and token-boundary validation, using the exact
    /// small-exponent path and falling back to `fast_float2`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps conversion in the caller's dispatch
    fn to_f64(self, bytes: &[u8], offset: usize, end: usize) -> Result<f64> {
        if !self.overflow
            && (-22..=22).contains(&self.dec_exp)
            && let Some(f) = exact_scaled(self.acc, i64::from(self.dec_exp), self.neg)
        {
            return Ok(f);
        }
        let start = offset + usize::from(self.neg);
        parse_f64_checked(bytes, offset, start, end, self.neg)
    }
}

impl NumberKind {
    /// Exact magnitude of a wide integer token; `None` for other token classes
    /// or magnitudes past `u128`.
    #[cfg_attr(not(feature = "serde"), allow(dead_code))]
    pub(crate) fn integer_magnitude(self, bytes: &[u8], start: usize, end: usize) -> Option<u128> {
        match self {
            NumberKind::BigInt { neg } => accumulate_u128(&bytes[start + usize::from(neg)..end]),
            _ => None,
        }
    }

    /// Convert to `f64`, rejecting a finite decimal that rounds to infinity.
    #[cfg_attr(not(feature = "serde"), allow(dead_code))]
    #[inline(always)]
    #[allow(clippy::inline_always, clippy::cast_precision_loss)] // folds into the target dispatch; integer widening matches serde's f64 conversion
    pub(crate) fn to_f64(self, bytes: &[u8], start: usize, end: usize) -> Result<f64> {
        match self {
            NumberKind::U64(u) => Ok(u as f64),
            NumberKind::I64(i) => Ok(i as f64),
            NumberKind::BigInt { neg } => {
                parse_f64_checked(bytes, start, start + usize::from(neg), end, neg)
            },
            NumberKind::Float { acc, meta } => {
                FloatParts::decode(acc, meta).to_f64(bytes, start, end)
            },
        }
    }

    /// Convert to `f32` with one direct decimal rounding, rejecting overflow.
    #[cfg_attr(not(feature = "serde"), allow(dead_code))]
    #[inline(always)]
    #[allow(clippy::inline_always, clippy::cast_precision_loss)] // folds into the target dispatch; integer widening matches serde's f32 conversion
    pub(crate) fn to_f32(self, bytes: &[u8], start: usize, end: usize) -> Result<f32> {
        match self {
            NumberKind::U64(u) => Ok(u as f32),
            NumberKind::I64(i) => Ok(i as f32),
            NumberKind::BigInt { .. } | NumberKind::Float { .. } => {
                parse_f32_checked(bytes, start, end)
            },
        }
    }
}

impl ScannedNumber {
    /// Exact magnitude of a wide integer token; `None` for other token classes
    /// or magnitudes past `u128`.
    #[cfg_attr(not(feature = "serde"), allow(dead_code))]
    pub(crate) fn integer_magnitude(&self, bytes: &[u8], start: usize) -> Option<u128> {
        self.kind.integer_magnitude(bytes, start, self.end)
    }

    /// Convert to `f64`, rejecting a finite decimal that rounds to infinity.
    #[cfg_attr(not(feature = "serde"), allow(dead_code))]
    #[inline(always)]
    #[allow(clippy::inline_always)] // folds into the target dispatch
    pub(crate) fn to_f64(self, bytes: &[u8], start: usize) -> Result<f64> {
        self.kind.to_f64(bytes, start, self.end)
    }

    /// Convert to `f32` with one direct decimal rounding, rejecting overflow.
    #[cfg_attr(not(feature = "serde"), allow(dead_code))]
    #[inline(always)]
    #[allow(clippy::inline_always)] // folds into the target dispatch
    pub(crate) fn to_f32(self, bytes: &[u8], start: usize) -> Result<f32> {
        self.kind.to_f32(bytes, start, self.end)
    }
}

/// Caller-supplied output construction for the shared number scanner. The
/// implementations materialize a [`ScannedNumber`] with deferred conversion,
/// convert directly to a DOM [`Num`], record the token end for the serde
/// dispatch, or keep only the [`NumberKind`] class, all at each scan exit
/// without re-dispatching on the returned class.
trait NumberSink {
    type Output;

    fn u64(&mut self, value: u64, end: usize) -> Self::Output;
    fn i64(&mut self, value: i64, end: usize) -> Self::Output;
    fn big_int(
        &mut self,
        bytes: &[u8],
        offset: usize,
        neg: bool,
        end: usize,
    ) -> Result<Self::Output>;
    fn exact_fraction(&mut self, acc: u64, frac_len: usize, neg: bool, end: usize) -> Self::Output;
    fn float_parts(
        &mut self,
        bytes: &[u8],
        offset: usize,
        parts: FloatParts,
        end: usize,
    ) -> Result<Self::Output>;
}

struct ScanOutput;

impl NumberSink for ScanOutput {
    type Output = ScannedNumber;

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn u64(&mut self, value: u64, end: usize) -> ScannedNumber {
        ScannedNumber {
            end,
            kind: NumberKind::U64(value),
        }
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn i64(&mut self, value: i64, end: usize) -> ScannedNumber {
        ScannedNumber {
            end,
            kind: NumberKind::I64(value),
        }
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn big_int(
        &mut self,
        _bytes: &[u8],
        _offset: usize,
        neg: bool,
        end: usize,
    ) -> Result<ScannedNumber> {
        Ok(ScannedNumber {
            end,
            kind: NumberKind::BigInt { neg },
        })
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn exact_fraction(
        &mut self,
        acc: u64,
        frac_len: usize,
        neg: bool,
        end: usize,
    ) -> ScannedNumber {
        let (acc, meta) = FloatParts::window(acc, frac_len, neg).encode();
        ScannedNumber {
            end,
            kind: NumberKind::Float { acc, meta },
        }
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn float_parts(
        &mut self,
        _bytes: &[u8],
        _offset: usize,
        parts: FloatParts,
        end: usize,
    ) -> Result<ScannedNumber> {
        let (acc, meta) = parts.encode();
        Ok(ScannedNumber {
            end,
            kind: NumberKind::Float { acc, meta },
        })
    }
}

struct PrefixOutput;

impl NumberSink for PrefixOutput {
    type Output = (Num, usize);

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn u64(&mut self, value: u64, end: usize) -> (Num, usize) {
        (Num::U64(value), end)
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn i64(&mut self, value: i64, end: usize) -> (Num, usize) {
        (Num::I64(value), end)
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn big_int(
        &mut self,
        bytes: &[u8],
        offset: usize,
        neg: bool,
        end: usize,
    ) -> Result<(Num, usize)> {
        let start = offset + usize::from(neg);
        Ok((
            Num::F64(parse_f64_checked(bytes, offset, start, end, neg)?),
            end,
        ))
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn exact_fraction(&mut self, acc: u64, frac_len: usize, neg: bool, end: usize) -> (Num, usize) {
        (Num::F64(exact_scaled_neg(acc, frac_len, neg)), end)
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn float_parts(
        &mut self,
        bytes: &[u8],
        offset: usize,
        parts: FloatParts,
        end: usize,
    ) -> Result<(Num, usize)> {
        Ok((Num::F64(parts.to_f64(bytes, offset, end)?), end))
    }
}

/// Output sink that records the token end through `end` and returns only the
/// token class, keeping the serde dispatch in registers.
struct KindOutput<'a>(&'a mut usize);

impl NumberSink for KindOutput<'_> {
    type Output = NumberKind;

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn u64(&mut self, value: u64, end: usize) -> NumberKind {
        *self.0 = end;
        NumberKind::U64(value)
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn i64(&mut self, value: i64, end: usize) -> NumberKind {
        *self.0 = end;
        NumberKind::I64(value)
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn big_int(
        &mut self,
        _bytes: &[u8],
        _offset: usize,
        neg: bool,
        end: usize,
    ) -> Result<NumberKind> {
        *self.0 = end;
        Ok(NumberKind::BigInt { neg })
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn exact_fraction(&mut self, acc: u64, frac_len: usize, neg: bool, end: usize) -> NumberKind {
        *self.0 = end;
        let (acc, meta) = FloatParts::window(acc, frac_len, neg).encode();
        NumberKind::Float { acc, meta }
    }

    #[inline(always)]
    #[allow(clippy::inline_always)] // monomorphized scanner exit
    fn float_parts(
        &mut self,
        _bytes: &[u8],
        _offset: usize,
        parts: FloatParts,
        end: usize,
    ) -> Result<NumberKind> {
        *self.0 = end;
        let (acc, meta) = parts.encode();
        Ok(NumberKind::Float { acc, meta })
    }
}

/// Scan the number starting at `offset`, writing the token end to `end` and
/// returning only the token class. Used by the serde deserializer so its
/// target dispatch keeps the class in registers.
#[inline(always)]
#[allow(clippy::inline_always)] // folds the token scan into the target dispatch
pub(crate) fn scan_kind(bytes: &[u8], offset: usize, end: &mut usize) -> Result<NumberKind> {
    scan_impl(KindOutput(end), bytes, offset)
}

/// Scan the strict JSON number starting at `offset` in `bytes`. Returns the
/// token end offset (just past the literal) and its class. A following token
/// byte (letter, digit, sign, dot, or other token byte) makes the number
/// invalid. Float spellings are validated without rounding.
#[inline(always)]
#[allow(clippy::inline_always)] // folds the token scan into its callers
pub(crate) fn scan(bytes: &[u8], offset: usize) -> Result<ScannedNumber> {
    scan_impl(ScanOutput, bytes, offset)
}

/// Parse the number starting at `offset` in `bytes` into a DOM [`Num`] and the
/// offset just past the literal.
#[inline]
pub(crate) fn parse_prefix(bytes: &[u8], offset: usize) -> Result<(Num, usize)> {
    scan_impl(PrefixOutput, bytes, offset)
}

#[inline(always)]
#[allow(clippy::inline_always, clippy::cast_ptr_alignment)] // monomorphizes each exit; unaligned integer-word loads in the fraction window
fn scan_impl<S: NumberSink>(mut sink: S, bytes: &[u8], offset: usize) -> Result<S::Output> {
    let len = bytes.len();
    let mut i = offset;
    // Every indexed read below is guarded by `i < len`.
    let neg = i < len && unsafe { *bytes.get_unchecked(i) } == b'-';
    if neg {
        i += 1;
    }
    if i >= len {
        return Err(invalid(bytes, offset));
    }
    let first = unsafe { *bytes.get_unchecked(i) };
    let first_digit = first.wrapping_sub(b'0');
    if first_digit > 9 {
        return Err(invalid(bytes, offset));
    }

    let mut acc = 0_u64;
    let mut overflow = false;
    let mut digits = 0_usize;
    let mut fast_dot = false;
    if first_digit == 0 {
        i += 1;
        // A leading zero may not be followed by another digit (`01`, `00`).
        if i < len && unsafe { *bytes.get_unchecked(i) }.is_ascii_digit() {
            return Err(invalid(bytes, offset));
        }
    } else if i + 19 <= len {
        // Two-digit integer parts before a fraction skip the SWAR run scan;
        // the bound also guarantees the fraction window fits after the dot.
        if unsafe { *bytes.get_unchecked(i + 2) } == b'.' {
            let d1 = unsafe { *bytes.get_unchecked(i + 1) }.wrapping_sub(b'0');
            if d1 <= 9 {
                acc = u64::from(first_digit) * 10 + u64::from(d1);
                digits = 2;
                i += 2;
                fast_dot = true;
            } else {
                i = consume_leading_digits(bytes, i, &mut acc, &mut overflow, &mut digits);
            }
        } else {
            i = consume_leading_digits(bytes, i, &mut acc, &mut overflow, &mut digits);
        }
    } else {
        i = consume_digits_chunk_or_general(bytes, i, &mut acc, &mut overflow, &mut digits);
    }

    if i < len {
        let b = unsafe { *bytes.get_unchecked(i) };
        if b == b'.' {
            i += 1;
            let frac_start = i;
            // Fewer than four integer digits cannot have set `overflow`, so the
            // 16-byte fraction window can accumulate straight into `acc`.
            // The two-digit fast path already checked `digits <= 3` and the window bound.
            if fast_dot || (digits <= 3 && frac_start + 16 <= len) {
                // SAFETY: the window check covers both unaligned reads.
                let ptr = unsafe { bytes.as_ptr().add(frac_start).cast::<u64>() };
                let w0 = u64::from_le(unsafe { ptr.read_unaligned() });
                let m0 = non_digit_mask(w0);
                if m0 != 0 {
                    let n = (m0.trailing_zeros() / 8) as usize;
                    if n == 0 {
                        return Err(invalid(bytes, offset));
                    }
                    // SAFETY: `n` is in `1..=7`, inside `POW10_U64`.
                    let pow = unsafe { *POW10_U64.get_unchecked(n) };
                    acc = acc * pow + value_of_digits(w0, n);
                    i = frac_start + n;
                    #[allow(clippy::cast_possible_wrap)]
                    let dec_exp = -(n as i64);
                    // `n <= 7` keeps `i` inside the 16-byte window.
                    if is_token_byte(unsafe { *bytes.get_unchecked(i) }) {
                        let Some((parts, end)) =
                            finish_scanned_float_token(bytes, i, acc, false, dec_exp, neg)
                        else {
                            return Err(invalid(bytes, offset));
                        };
                        return sink.float_parts(bytes, offset, parts, end);
                    }
                    return Ok(sink.exact_fraction(acc, n, neg, i));
                }
                let w1 = u64::from_le(unsafe { ptr.add(1).read_unaligned() });
                let m1 = non_digit_mask(w1);
                if m1 != 0 {
                    let v0 = u64::from(parse_eight_digits(w0));
                    // A full 15-digit fraction is the only case where the last
                    // byte of the window is the first non-digit; it also keeps the
                    // exponent constant so conversion specializes on `10^-15`.
                    if m1 == 1 << 63 {
                        let v1 = u64::from(combine_eight_digits(
                            w1.wrapping_sub(0x3030_3030_3030_3030) << 8,
                        ));
                        acc = (acc * 100_000_000 + v0) * 10_000_000 + v1;
                        i = frac_start + 15;
                        if is_token_byte(unsafe { *bytes.get_unchecked(i) }) {
                            let Some((parts, end)) =
                                finish_scanned_float_token(bytes, i, acc, false, -15, neg)
                            else {
                                return Err(invalid(bytes, offset));
                            };
                            return sink.float_parts(bytes, offset, parts, end);
                        }
                        return Ok(sink.exact_fraction(acc, 15, neg, i));
                    }
                    let n = (m1.trailing_zeros() / 8) as usize;
                    let frac_len = if n == 0 {
                        acc = acc * 100_000_000 + v0;
                        8
                    } else {
                        // SAFETY: `n` is in `1..=6`, inside `POW10_U64`.
                        let pow = unsafe { *POW10_U64.get_unchecked(n) };
                        acc = (acc * 100_000_000 + v0) * pow + value_of_digits(w1, n);
                        8 + n
                    };
                    i = frac_start + frac_len;
                    #[allow(clippy::cast_possible_wrap)]
                    let dec_exp = -(frac_len as i64);
                    // `frac_len <= 15` keeps `i` inside the 16-byte window.
                    if is_token_byte(unsafe { *bytes.get_unchecked(i) }) {
                        let Some((parts, end)) =
                            finish_scanned_float_token(bytes, i, acc, false, dec_exp, neg)
                        else {
                            return Err(invalid(bytes, offset));
                        };
                        return sink.float_parts(bytes, offset, parts, end);
                    }
                    return Ok(sink.exact_fraction(acc, frac_len, neg, i));
                }
            }
            let (parts, end) = finish_scanned_fraction_fallback(
                bytes, offset, frac_start, acc, overflow, digits, neg,
            )?;
            return sink.float_parts(bytes, offset, parts, end);
        }
        if is_token_byte(b) {
            if b != b'e' && b != b'E' {
                return Err(invalid(bytes, offset));
            }
            let Some((parts, end)) = finish_scanned_float_token(bytes, i, acc, overflow, 0, neg)
            else {
                return Err(invalid(bytes, offset));
            };
            return sink.float_parts(bytes, offset, parts, end);
        }
    }

    if overflow {
        return sink.big_int(bytes, offset, neg, i);
    }
    if !neg {
        return Ok(sink.u64(acc, i));
    }
    if acc <= (i64::MAX as u64) + 1 {
        // acc == 2^63 wraps to i64::MIN, whose negation is itself.
        #[allow(clippy::cast_possible_wrap)]
        let value = (acc as i64).wrapping_neg();
        return Ok(sink.i64(value, i));
    }
    sink.big_int(bytes, offset, true, i)
}

/// Finish a float whose next byte at `i` is a token byte: parse the optional
/// exponent, validate the trailing byte, and keep the operands for deferred
/// conversion.
#[cold]
#[inline(never)]
fn finish_scanned_float_token(
    bytes: &[u8],
    mut i: usize,
    acc: u64,
    overflow: bool,
    dec_exp: i64,
    neg: bool,
) -> Option<(FloatParts, usize)> {
    let len = bytes.len();
    let b = unsafe { *bytes.get_unchecked(i) };
    if b != b'e' && b != b'E' {
        return None;
    }
    let mut exp_value = 0_i64;
    i += 1;
    let mut exp_neg = false;
    if i < len {
        let sign = unsafe { *bytes.get_unchecked(i) };
        if sign == b'+' || sign == b'-' {
            exp_neg = sign == b'-';
            i += 1;
        }
    }
    let exp_start = i;
    while i < len {
        let b = unsafe { *bytes.get_unchecked(i) };
        if !b.is_ascii_digit() {
            break;
        }
        let d = i64::from(b - b'0');
        exp_value = exp_value.saturating_mul(10).saturating_add(d);
        i += 1;
    }
    if i == exp_start {
        return None;
    }
    if exp_neg {
        exp_value = -exp_value;
    }
    let dec_exp = dec_exp.saturating_add(exp_value);
    // The stage-1 token run may extend past a grammatically valid number
    // (`1e2x`); any remaining token byte is part of the same invalid literal.
    if i < len && is_token_byte(unsafe { *bytes.get_unchecked(i) }) {
        return None;
    }
    Some((FloatParts::new(acc, overflow, dec_exp, neg), i))
}

/// Finish the generic fraction path (long runs, large integer parts, or
/// near-end windows) and return the float operands with the token end.
#[cold]
#[inline(never)]
#[allow(clippy::cast_ptr_alignment, clippy::cast_possible_wrap)] // unaligned window loads and slice-length exponent
fn finish_scanned_fraction_fallback(
    bytes: &[u8],
    offset: usize,
    frac_start: usize,
    mut acc: u64,
    overflow: bool,
    digits: usize,
    neg: bool,
) -> Result<(FloatParts, usize)> {
    let len = bytes.len();
    let mut i = frac_start;
    let mut parsed = false;
    // Integer parts longer than three digits still fit the 16-byte window
    // when the combined digit count stays below 20.
    if !overflow && digits < 19 && frac_start + 16 <= len {
        // SAFETY: the window check covers both unaligned reads.
        let ptr = unsafe { bytes.as_ptr().add(frac_start).cast::<u64>() };
        let w0 = u64::from_le(unsafe { ptr.read_unaligned() });
        let m0 = non_digit_mask(w0);
        if m0 != 0 {
            let n = (m0.trailing_zeros() / 8) as usize;
            if n == 0 {
                return Err(invalid(bytes, offset));
            }
            if digits + n <= 19 {
                // SAFETY: `n` is in `1..=7`, inside `POW10_U64`.
                let pow = unsafe { *POW10_U64.get_unchecked(n) };
                acc = acc * pow + value_of_digits(w0, n);
                i = frac_start + n;
                parsed = true;
            }
        } else {
            let w1 = u64::from_le(unsafe { ptr.add(1).read_unaligned() });
            let m1 = non_digit_mask(w1);
            if m1 != 0 {
                let n = (m1.trailing_zeros() / 8) as usize;
                let frac_len = if n == 0 {
                    8
                } else {
                    8 + n
                };
                if digits + frac_len <= 19 {
                    let v0 = u64::from(parse_eight_digits(w0));
                    acc = if n == 0 {
                        acc * 100_000_000 + v0
                    } else {
                        // SAFETY: `n` is in `1..=7`, inside `POW10_U64`.
                        let pow = unsafe { *POW10_U64.get_unchecked(n) };
                        (acc * 100_000_000 + v0) * pow + value_of_digits(w1, n)
                    };
                    i = frac_start + frac_len;
                    parsed = true;
                }
            }
        }
    }
    let overflow = if parsed {
        false
    } else {
        let (i2, acc2, overflow2, _) = consume_digits(bytes, frac_start, acc, overflow, digits);
        i = i2;
        acc = acc2;
        overflow2
    };
    let frac_digits = i - frac_start;
    if frac_digits == 0 {
        return Err(invalid(bytes, offset));
    }
    // Slice lengths fit `isize` (and thus `i64`).
    let dec_exp = -(frac_digits as i64);
    if i < len {
        let b = unsafe { *bytes.get_unchecked(i) };
        if is_token_byte(b) {
            let Some(parts) = finish_scanned_float_token(bytes, i, acc, overflow, dec_exp, neg)
            else {
                return Err(invalid(bytes, offset));
            };
            return Ok(parts);
        }
    }
    Ok((FloatParts::new(acc, overflow, dec_exp, neg), i))
}

/// Consume the leading non-zero integer digit run at `i`. The first byte is
/// already known to be a digit, so a run ending inside the 16-byte window
/// initializes the accumulator directly instead of going through the checked
/// chunk accumulator; longer runs fall back to the general chunk scanner.
#[inline(always)]
#[allow(
    clippy::inline_always,
    clippy::cast_ptr_alignment,
    clippy::cast_possible_truncation
)] // folds into the number dispatch; unaligned integer-word loads; digit lanes truncate to bytes
fn consume_leading_digits(
    bytes: &[u8],
    i: usize,
    acc: &mut u64,
    overflow: &mut bool,
    digits: &mut usize,
) -> usize {
    // SAFETY: the caller checked `i + 19 <= bytes.len()`.
    let ptr = unsafe { bytes.as_ptr().add(i).cast::<u64>() };
    let w0 = u64::from_le(unsafe { ptr.read_unaligned() });
    let m0 = non_digit_mask(w0);
    if m0 != 0 {
        // The first byte is a non-zero digit, so the run ends at `1..=7`.
        let n = (m0.trailing_zeros() / 8) as usize;
        debug_assert!(n > 0);
        if n == 3 {
            // Three-digit integer parts dominate coordinate pairs and skip
            // the width dispatch in `value_of_digits`.
            let d = w0.wrapping_sub(0x3030_3030_3030_3030);
            *acc = u64::from(d as u8) * 100
                + u64::from((d >> 8) as u8) * 10
                + u64::from((d >> 16) as u8);
            *digits = 3;
            return i + 3;
        }
        *acc = value_of_digits(w0, n);
        *digits = n;
        return i + n;
    }
    let w1 = u64::from_le(unsafe { ptr.add(1).read_unaligned() });
    let m1 = non_digit_mask(w1);
    if m1 != 0 {
        let eight = u64::from(parse_eight_digits(w0));
        // A single trailing digit after the first eight skips the power
        // lookup, trailing-zero scan, and digit extraction; the low byte of
        // `w1` is that digit.
        if m1 & 0xffff == 0x8000 {
            *acc = eight * 10 + ((w1 & 0xff) - u64::from(b'0'));
            *digits = 9;
            return i + 9;
        }
        let n = (m1.trailing_zeros() / 8) as usize;
        if n == 0 {
            *acc = eight;
            *digits = 8;
            return i + 8;
        }
        // SAFETY: `n` is in `2..=7`, inside `POW10_U64`.
        let pow = unsafe { *POW10_U64.get_unchecked(n) };
        *acc = eight * pow + value_of_digits(w1, n);
        *digits = 8 + n;
        return i + 8 + n;
    }
    // Sixteen full digits: consume the already-loaded chunk instead of
    // re-reading it in the general scanner.
    let v = u64::from(parse_eight_digits(w0)) * POW10_U64[8] + u64::from(parse_eight_digits(w1));
    push_digits(acc, overflow, digits, v, 16);
    let (end, next_acc, next_overflow, next_digits) =
        consume_digits(bytes, i + 16, *acc, *overflow, *digits);
    *acc = next_acc;
    *overflow = next_overflow;
    *digits = next_digits;
    end
}

/// Consume a digit run with the single-chunk fast path, falling back to the
/// general scanner. Values stay in registers on the fast path because the
/// fallback takes and returns the accumulator state by value.
#[inline(always)]
#[allow(clippy::inline_always)]
fn consume_digits_chunk_or_general(
    bytes: &[u8],
    i: usize,
    acc: &mut u64,
    overflow: &mut bool,
    digits: &mut usize,
) -> usize {
    if let Some(end) = consume_digits_chunk(bytes, i, acc, overflow, digits) {
        end
    } else {
        let (end, a, o, d) = consume_digits(bytes, i, *acc, *overflow, *digits);
        *acc = a;
        *overflow = o;
        *digits = d;
        end
    }
}

/// DOM entry: parse the number starting at `offset` into a [`Value`].
#[inline(always)]
#[allow(clippy::inline_always)] // removes the per-number call from the stage-2 walk
pub(super) fn parse_at(bytes: &[u8], offset: usize) -> Result<Value<'static>> {
    Ok(value_from_num(parse_prefix(bytes, offset)?.0))
}

/// Convert a parsed number to its DOM variant.
#[inline]
#[must_use]
fn value_from_num(num: Num) -> Value<'static> {
    match num {
        Num::I64(i) => Value::I64(i),
        Num::U64(u) => Value::U64(u),
        Num::F64(f) => Value::F64(f),
    }
}

#[cold]
#[inline(never)]
pub(super) fn invalid(bytes: &[u8], offset: usize) -> Error {
    error_at(ErrorKind::InvalidNumber, bytes, offset)
}
