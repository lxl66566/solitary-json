//! SWAR digit accumulation helpers and digit-run scanners.

/// Sum decimal digits into `u128`; `None` on overflow.
#[cfg_attr(not(feature = "serde"), allow(dead_code))]
pub(super) fn accumulate_u128(digits: &[u8]) -> Option<u128> {
    let mut acc = 0_u64;
    let mut overflow = false;
    for &d in digits {
        let v = u64::from(d - b'0');
        if let Some(a) = acc.checked_mul(10).and_then(|a| a.checked_add(v)) {
            acc = a;
        } else {
            overflow = true;
            break;
        }
    }
    if !overflow {
        return Some(u128::from(acc));
    }
    let mut acc = 0_u128;
    for &d in digits {
        acc = acc.checked_mul(10)?.checked_add(u128::from(d - b'0'))?;
    }
    Some(acc)
}

/// High bit set in each byte of `word` that is not an ASCII digit. Borrow
/// and carry inside the two wrapping word ops can only corrupt bytes at or
/// above the first non-digit byte, which a digit-run scan never reaches, so
/// the flagged positions are exact. The word is read little-endian over the
/// input slice, so `from_le_bytes` semantics hold on every target.
#[inline]
pub(super) fn non_digit_mask(word: u64) -> u64 {
    (word.wrapping_add(0x4646_4646_4646_4646) | word.wrapping_sub(0x3030_3030_3030_3030))
        & 0x8080_8080_8080_8080
}

/// Value of the first `n` (1..=7) bytes of `word`, all ASCII digits.
#[inline(always)]
#[allow(clippy::inline_always, clippy::cast_possible_truncation)] // folds the digit run; byte extractions and the digit result are bounded
pub(super) fn value_of_digits(word: u64, n: usize) -> u64 {
    let digits = word.wrapping_sub(0x3030_3030_3030_3030);
    // Short partial runs are cheaper to extract bytewise than through the
    // left-justified SWAR chain; the lengths 1..=3 dominate the integer
    // parts of coordinate and index-like numbers.
    if n <= 3 {
        let d0 = u64::from(digits as u8);
        if n == 1 {
            return d0;
        }
        let d1 = u64::from((digits >> 8) as u8);
        if n == 2 {
            return d0 * 10 + d1;
        }
        let d2 = u64::from((digits >> 16) as u8);
        return d0 * 100 + d1 * 10 + d2;
    }
    // Discard the bytes past the run, left-justify the remaining digits and
    // combine them with the same chain as `parse_eight_digits`.
    let mut d = digits;
    d <<= (8 - n) * 8;
    // In range by construction: the chain ends with the 1..=8 digit value in
    // the low 32 bits (at most 99,999,999).
    u64::from(combine_eight_digits(d))
}

/// Value and length of the leading ASCII-digit run in an 8-byte word, SWAR
/// style (no per-byte branch). A count of 0 means the first byte is not a
/// digit.
#[inline]
pub(super) fn leading_digits(word: u64) -> (u64, usize) {
    let non_digit = non_digit_mask(word);
    if non_digit == 0 {
        return (u64::from(parse_eight_digits(word)), 8);
    }
    let n = (non_digit.trailing_zeros() / 8) as usize;
    if n == 0 {
        return (0, 0);
    }
    (value_of_digits(word, n), n)
}

/// Value of eight digit nibbles in one u64 word, most significant in the low
/// byte, using the shift-and-add SWAR chain of `parse_eight_digits_unrolled`.
/// Callers pass eight ASCII digits or a zero-padded digit array.
#[inline(always)]
#[allow(clippy::inline_always, clippy::cast_possible_truncation)] // folds the digit run; eight digits are at most 99,999,999
pub(super) fn combine_eight_digits(mut val: u64) -> u32 {
    val = (val.wrapping_mul(10).wrapping_add(val >> 8)) & 0x00ff_00ff_00ff_00ff;
    val = (val.wrapping_mul(100).wrapping_add(val >> 16)) & 0x0000_ffff_0000_ffff;
    val.wrapping_mul(10_000).wrapping_add(val >> 32) as u32
}

/// Value of exactly 8 ASCII digits in one u64 word.
#[inline(always)]
#[allow(clippy::inline_always)]
pub(super) fn parse_eight_digits(word: u64) -> u32 {
    combine_eight_digits(word.wrapping_sub(0x3030_3030_3030_3030))
}

/// Powers of ten 10^0..=10^19 as u64; 10^19 < u64::MAX.
pub(super) static POW10_U64: [u64; 20] = [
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
];

/// Single-chunk digit-run fast path: consumes a run that ends within the
/// next sixteen bytes, updating `acc`. Returns `None` when fewer than
/// sixteen bytes remain or when the chunk is sixteen full digits (the caller
/// then takes the general scanner, which re-reads the run).
#[inline(always)]
#[allow(clippy::inline_always, clippy::cast_ptr_alignment)] // folds the fast digit chunk; unaligned loads
pub(super) fn consume_digits_chunk(
    bytes: &[u8],
    i: usize,
    acc: &mut u64,
    overflow: &mut bool,
    digits: &mut usize,
) -> Option<usize> {
    if i + 16 > bytes.len() {
        return None;
    }
    // SAFETY: `i + 16 <= bytes.len()` covers both unaligned reads.
    let ptr = unsafe { bytes.as_ptr().add(i).cast::<u64>() };
    let w0 = u64::from_le(unsafe { ptr.read_unaligned() });
    let m0 = non_digit_mask(w0);
    if m0 != 0 {
        let n = (m0.trailing_zeros() / 8) as usize;
        if n == 0 {
            return Some(i);
        }
        push_digits(acc, overflow, digits, value_of_digits(w0, n), n);
        return Some(i + n);
    }
    // SAFETY: the second read lies within the same sixteen bytes.
    let w1 = u64::from_le(unsafe { ptr.add(1).read_unaligned() });
    let m1 = non_digit_mask(w1);
    if m1 == 0 {
        return None;
    }
    let n1 = (m1.trailing_zeros() / 8) as usize;
    if n1 == 0 {
        push_digits(acc, overflow, digits, u64::from(parse_eight_digits(w0)), 8);
        return Some(i + 8);
    }
    // SAFETY: `n1` is in `1..=7`, inside `POW10_U64`.
    let pow = unsafe { *POW10_U64.get_unchecked(n1) };
    let v = u64::from(parse_eight_digits(w0)) * pow + value_of_digits(w1, n1);
    push_digits(acc, overflow, digits, v, 8 + n1);
    Some(i + 8 + n1)
}

/// Append `value` (a `count`-digit run) to `acc`. Any value of at most 19
/// digits fits `u64`, so the checked path is only needed after 19 digits; on
/// `u64` overflow the flag is set and only validation continues.
#[inline]
pub(super) fn push_digits(
    acc: &mut u64,
    overflow: &mut bool,
    digits: &mut usize,
    value: u64,
    count: usize,
) {
    // SAFETY: `count` is at most 16 at every call site; `POW10_U64` has 20.
    let pow = unsafe { *POW10_U64.get_unchecked(count) };
    let total = *digits + count;
    if total <= 19 {
        *acc = acc.wrapping_mul(pow).wrapping_add(value);
    } else if !*overflow {
        match acc.checked_mul(pow).and_then(|a| a.checked_add(value)) {
            Some(a) => *acc = a,
            None => *overflow = true,
        }
    }
    *digits = total;
}

/// Consume a maximal run of ASCII digits starting at `i`, appending them to
/// `acc`. On `u64` overflow the flag is set and only validation continues.
/// Sixteen-digit chunks cover coordinate-like fractions in one step; the
/// 8-byte and scalar tails cover the input end.
#[inline]
#[allow(clippy::cast_ptr_alignment)] // unaligned integer-word loads
pub(super) fn consume_digits(
    bytes: &[u8],
    mut i: usize,
    mut acc: u64,
    mut overflow: bool,
    mut digits: usize,
) -> (usize, u64, bool, usize) {
    let len = bytes.len();
    while i + 16 <= len {
        // SAFETY: `i + 16 <= len` covers both reads.
        let ptr = unsafe { bytes.as_ptr().add(i).cast::<u64>() };
        let w0 = u64::from_le(unsafe { ptr.read_unaligned() });
        let m0 = non_digit_mask(w0);
        if m0 != 0 {
            let n = (m0.trailing_zeros() / 8) as usize;
            if n == 0 {
                return (i, acc, overflow, digits);
            }
            push_digits(
                &mut acc,
                &mut overflow,
                &mut digits,
                value_of_digits(w0, n),
                n,
            );
            return (i + n, acc, overflow, digits);
        }
        // SAFETY: `i + 8 + 8 <= len`.
        let w1 = u64::from_le(unsafe { ptr.add(1).read_unaligned() });
        let m1 = non_digit_mask(w1);
        if m1 != 0 {
            let n1 = (m1.trailing_zeros() / 8) as usize;
            if n1 == 0 {
                push_digits(
                    &mut acc,
                    &mut overflow,
                    &mut digits,
                    u64::from(parse_eight_digits(w0)),
                    8,
                );
                return (i + 8, acc, overflow, digits);
            }
            // SAFETY: `n1` is in `1..=7`, inside `POW10_U64`.
            let pow = unsafe { *POW10_U64.get_unchecked(n1) };
            let v = u64::from(parse_eight_digits(w0)) * pow + value_of_digits(w1, n1);
            push_digits(&mut acc, &mut overflow, &mut digits, v, 8 + n1);
            return (i + 8 + n1, acc, overflow, digits);
        }
        let v =
            u64::from(parse_eight_digits(w0)) * POW10_U64[8] + u64::from(parse_eight_digits(w1));
        push_digits(&mut acc, &mut overflow, &mut digits, v, 16);
        i += 16;
    }
    while i < len {
        if i + 8 <= len {
            // SAFETY: `i + 8 <= len`.
            let word =
                u64::from_le(unsafe { bytes.as_ptr().add(i).cast::<u64>().read_unaligned() });
            let (v, count) = leading_digits(word);
            if count == 0 {
                break;
            }
            push_digits(&mut acc, &mut overflow, &mut digits, v, count);
            i += count;
            if count < 8 {
                break;
            }
        } else {
            let b = bytes[i];
            if !b.is_ascii_digit() {
                break;
            }
            push_digits(&mut acc, &mut overflow, &mut digits, u64::from(b - b'0'), 1);
            i += 1;
        }
    }
    (i, acc, overflow, digits)
}
