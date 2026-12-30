//! Strict JSON number and bare-token validation for lazy lookup.

use crate::{
    Error, ErrorKind, Result,
    parser::{
        number,
        stage1::{CLASSES, class},
    },
};

/// Validate a strict JSON number whose first byte `b` is known, on the
/// non-digit starter arm.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps the decimal fast path in the token walk
pub(super) fn validate_number_at(bytes: &[u8], off: usize, b: u8) -> Result<()> {
    let len = bytes.len();
    let (first, digit_start) = if b == b'-' {
        let digit_start = off + 1;
        if digit_start >= len {
            return Err(invalid_number(bytes, off));
        }
        // SAFETY: `digit_start < len`.
        (unsafe { *bytes.get_unchecked(digit_start) }, digit_start)
    } else {
        (b, off)
    };
    let first_digit = first.wrapping_sub(b'0');
    if first_digit > 9 {
        return Err(invalid_number(bytes, off));
    }
    validate_number_from_digit(bytes, off, digit_start, first_digit)
}

/// Validate the common nonzero integer and plain-decimal forms inline;
/// zero-leading, exponent, and wide integer spellings delegate to the full
/// grammar check.
#[inline(always)]
#[allow(clippy::inline_always, clippy::cast_possible_wrap)] // keeps the decimal fast path in the token walk
pub(super) fn validate_number_from_digit(
    bytes: &[u8],
    off: usize,
    digit_start: usize,
    first_digit: u8,
) -> Result<()> {
    let len = bytes.len();
    if first_digit == 0 {
        return validate_number_general(bytes, off);
    }
    let int_start = digit_start;
    let mut i = digit_run_end(bytes, digit_start);
    let int_len = i - int_start;
    if int_len > 308 {
        return validate_number_general(bytes, off);
    }
    if i >= len {
        return Ok(());
    }
    let b = unsafe { *bytes.get_unchecked(i) };
    if b == b'.' {
        i += 1;
        let frac_start = i;
        i = digit_run_end(bytes, i);
        if i == frac_start {
            return Err(invalid_number(bytes, off));
        }
        if i >= len {
            return Ok(());
        }
        let b = unsafe { *bytes.get_unchecked(i) };
        if token_byte(b) {
            return validate_number_general(bytes, off);
        }
        return Ok(());
    }
    if token_byte(b) {
        return validate_number_general(bytes, off);
    }
    Ok(())
}

/// Full strict JSON number grammar validation, including zero-leading forms,
/// exponents, and overflow rounding through [`number::parse_prefix`]. Only f64
/// overflow rejects a grammar-valid token, and a decimal magnitude below
/// `1e308` is always finite while `1e309` and above always overflows; the
/// narrow `1e308` band delegates to [`number::parse_prefix`] for the exact
/// rounding boundary.
#[inline(never)]
#[allow(clippy::cast_possible_wrap)] // stage 1 bounds input length to u32::MAX
fn validate_number_general(bytes: &[u8], off: usize) -> Result<()> {
    let len = bytes.len();
    let mut i = off;
    let neg = i < len && unsafe { *bytes.get_unchecked(i) } == b'-';
    if neg {
        i += 1;
    }
    if i >= len {
        return Err(invalid_number(bytes, off));
    }
    let first = unsafe { *bytes.get_unchecked(i) };
    if first.wrapping_sub(b'0') > 9 {
        return Err(invalid_number(bytes, off));
    }
    let int_nonzero = first != b'0';
    let mut int_digits = 0_i64;
    if int_nonzero {
        let int_start = i;
        i = digit_run_end(bytes, i);
        int_digits = (i - int_start) as i64;
    } else {
        i += 1;
        if i < len && unsafe { *bytes.get_unchecked(i) }.is_ascii_digit() {
            return Err(invalid_number(bytes, off));
        }
    }
    let mut first_nonzero_frac = None;
    if i < len && unsafe { *bytes.get_unchecked(i) } == b'.' {
        i += 1;
        let frac_start = i;
        i = digit_run_end(bytes, i);
        if i == frac_start {
            return Err(invalid_number(bytes, off));
        }
        if !int_nonzero && let Some(k) = bytes[frac_start..i].iter().position(|&b| b != b'0') {
            first_nonzero_frac = Some(k as i64);
        }
    }
    let mut exp = 0_i64;
    if i >= len {
        if !int_nonzero || int_digits <= 308 {
            return Ok(());
        }
    } else {
        let b = unsafe { *bytes.get_unchecked(i) };
        if token_byte(b) {
            if b != b'e' && b != b'E' {
                return Err(invalid_number(bytes, off));
            }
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
                exp = exp.saturating_mul(10).saturating_add(i64::from(b - b'0'));
                i += 1;
            }
            if i == exp_start {
                return Err(invalid_number(bytes, off));
            }
            if exp_neg {
                exp = exp.saturating_neg();
            }
            if i < len && token_byte(unsafe { *bytes.get_unchecked(i) }) {
                return Err(invalid_number(bytes, off));
            }
        } else if !int_nonzero || int_digits <= 308 {
            return Ok(());
        }
    }
    let order = if int_nonzero {
        (int_digits - 1).saturating_add(exp)
    } else if let Some(k) = first_nonzero_frac {
        (-(k + 1)).saturating_add(exp)
    } else {
        // Zero magnitude is finite for every exponent spelling.
        return Ok(());
    };
    if order <= 307 {
        Ok(())
    } else if order >= 309 {
        Err(invalid_number(bytes, off))
    } else {
        let _ = number::parse_prefix(bytes, off)?;
        Ok(())
    }
}

#[cold]
#[inline(never)]
fn invalid_number(bytes: &[u8], off: usize) -> Error {
    Error::at(ErrorKind::InvalidNumber, bytes, off)
}

/// End of the ASCII-digit run starting at `i`, which must begin on a digit.
/// Eight-byte SWAR words skip whole digit blocks; the scalar tail handles the
/// final partial word.
#[inline(always)]
#[allow(clippy::inline_always)] // folds the SWAR digit scan into the number validator
fn digit_run_end(bytes: &[u8], mut i: usize) -> usize {
    const fn non_digit(word: u64) -> u64 {
        (word.wrapping_add(0x4646_4646_4646_4646) | word.wrapping_sub(0x3030_3030_3030_3030))
            & 0x8080_8080_8080_8080
    }
    let len = bytes.len();
    while i + 16 <= len {
        // SAFETY: the loop bound covers both unaligned 8-byte loads.
        let w0 = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let m0 = non_digit(w0);
        if m0 != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return i + (m0.trailing_zeros() / 8) as usize;
        }
        // SAFETY: `i + 16 <= len` covers the second load.
        let w1 = u64::from_le(unsafe { bytes.as_ptr().add(i + 8).cast::<u64>().read_unaligned() });
        let m1 = non_digit(w1);
        if m1 != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return i + 8 + (m1.trailing_zeros() / 8) as usize;
        }
        i += 16;
    }
    if i + 8 <= len {
        // SAFETY: `i + 8 <= len` covers the load.
        let w = u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
        let m = non_digit(w);
        if m != 0 {
            #[allow(clippy::cast_possible_truncation)]
            return i + (m.trailing_zeros() / 8) as usize;
        }
        i += 8;
    }
    while i < len {
        if !unsafe { *bytes.get_unchecked(i) }.is_ascii_digit() {
            break;
        }
        i += 1;
    }
    i
}

/// Whether `b` continues a bare token run; kept local so the byte-class
/// lookup inlines into the number validator.
#[inline(always)]
#[allow(clippy::inline_always)] // folds the table lookup into the token paths
pub(super) fn token_byte(b: u8) -> bool {
    CLASSES[b as usize] & class::TOKEN != 0
}

/// Whether the exact `literal` starts at `off` and is not continued by a
/// token byte, matching stage 2's bare-token boundaries.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps literal comparisons inline in the token walk
pub(super) fn complete_token_at(bytes: &[u8], off: usize, literal: &[u8]) -> bool {
    let end = off + literal.len();
    bytes.get(off..end) == Some(literal) && !bytes.get(end).is_some_and(|&b| token_byte(b))
}
