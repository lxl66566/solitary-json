//! Decimal digit tables and direct integer formatting into raw buffers.

#![allow(clippy::inline_always)]

/// Leading decimal digits for `0..=9999`, with the digit count encoded in the
/// high nibble of byte 3: length `1..=3` entries store `len - 1`, and
/// four-digit entries store their raw ASCII last digit (`0x30..=0x39`, high
/// nibble 3). `(entry >> 28) + 1` therefore yields the digit count for every
/// entry, and bytes past the digit count land in caller slack.
static DIGITS4_LEAD: [u32; 10_000] = build_digits4_lead();

/// Zero-padded four ASCII decimal digits for `0000..=9999`, byte 0 most
/// significant.
static DIGITS4_PAD: [u32; 10_000] = build_digits4_pad();

#[allow(clippy::large_stack_arrays, clippy::cast_possible_truncation)]
const fn build_digits4_lead() -> [u32; 10_000] {
    let mut table = [0u32; 10_000];
    let mut value = 0u32;
    while value < 10_000 {
        let d0 = b'0' + (value / 1000) as u8;
        let d1 = b'0' + ((value / 100) % 10) as u8;
        let d2 = b'0' + ((value / 10) % 10) as u8;
        let d3 = b'0' + (value % 10) as u8;
        let bytes = if value < 10 {
            [d3, 0, 0, 0x00]
        } else if value < 100 {
            [d2, d3, 0, 0x10]
        } else if value < 1_000 {
            [d1, d2, d3, 0x20]
        } else {
            [d0, d1, d2, d3]
        };
        table[value as usize] = u32::from_le_bytes(bytes);
        value += 1;
    }
    table
}

#[allow(clippy::large_stack_arrays, clippy::cast_possible_truncation)]
const fn build_digits4_pad() -> [u32; 10_000] {
    let mut table = [0u32; 10_000];
    let mut value = 0u32;
    while value < 10_000 {
        let d0 = b'0' + (value / 1000) as u8;
        let d1 = b'0' + ((value / 100) % 10) as u8;
        let d2 = b'0' + ((value / 10) % 10) as u8;
        let d3 = b'0' + (value % 10) as u8;
        table[value as usize] = u32::from_le_bytes([d0, d1, d2, d3]);
        value += 1;
    }
    table
}

/// Write the decimal digits of `value` (`< 10_000`) at `out`, returning the
/// byte count. Stores four bytes; bytes past the returned length land in the
/// caller's slack.
///
/// # Safety
///
/// `out` must have room for four bytes.
#[inline(always)]
pub(super) unsafe fn write_small_u64(out: *mut u8, value: u32) -> usize {
    // SAFETY: `value < 10_000` indexes the table and `out` has room for the
    // four-byte store.
    unsafe {
        let entry = *DIGITS4_LEAD.get_unchecked(value as usize);
        out.cast::<u32>().write_unaligned(entry);
        ((entry >> 28) + 1) as usize
    }
}

/// Write a value below 100_000_000 at `out`, returning the byte count.
/// Stores at most eight bytes.
///
/// # Safety
///
/// `out` must have room for eight bytes.
#[inline(always)]
unsafe fn write_u32_fast(out: *mut u8, value: u32) -> usize {
    if value < 10_000 {
        return unsafe { write_small_u64(out, value) };
    }
    let high = value / 10_000;
    let low = value - high * 10_000;
    // SAFETY: the caller reserved eight bytes; `high < 10_000` and the quad
    // adds four bytes.
    unsafe {
        let len = write_small_u64(out, high);
        write_quad4(out.add(len), low);
        len + 4
    }
}

/// Write a value below 10^16 at `out`, returning the byte count. Values above
/// eight digits are emitted as a high part followed by two zero-padded
/// four-digit quads, avoiding a formatter buffer copy.
///
/// # Safety
///
/// `out` must have room for sixteen bytes.
#[inline(always)]
// The guarded branches bound every narrowed value: the high and low split
// above 10^8 leaves each half below 10^8, and every quad remainder below
// 10^4.
#[allow(clippy::cast_possible_truncation)]
pub(super) unsafe fn write_u64_direct(out: *mut u8, value: u64) -> usize {
    if value < 10_000 {
        return unsafe { write_small_u64(out, value as u32) };
    }
    if value < 100_000_000 {
        return unsafe { write_u32_fast(out, value as u32) };
    }
    let high = (value / 100_000_000) as u32;
    let low = (value - u64::from(high) * 100_000_000) as u32;
    let low_high = low / 10_000;
    let low_low = low - low_high * 10_000;
    // SAFETY: the caller reserved sixteen bytes; `high` is below 10^8 and
    // each quad adds four bytes.
    unsafe {
        let len = write_u32_fast(out, high);
        write_quad4(out.add(len), low_high);
        write_quad4(out.add(len + 4), low_low);
        len + 8
    }
}

/// Write a value of 10^16 or more (up to 20 digits) at `out`, returning the
/// byte count. The leading group holds up to four digits; the low 16 digits
/// are four zero-padded quads.
///
/// # Safety
///
/// `out` must have room for twenty bytes.
#[cold]
#[inline(never)]
#[allow(clippy::cast_possible_truncation)]
pub(super) unsafe fn write_u64_direct_wide(out: *mut u8, value: u64) -> usize {
    let high = (value / 10_000_000_000_000_000) as u32;
    let rest = value - u64::from(high) * 10_000_000_000_000_000;
    let q0 = (rest / 1_000_000_000_000) as u32;
    let rest = rest - u64::from(q0) * 1_000_000_000_000;
    let q1 = (rest / 100_000_000) as u32;
    let rest = rest - u64::from(q1) * 100_000_000;
    let q2 = (rest / 10_000) as u32;
    let q3 = (rest - u64::from(q2) * 10_000) as u32;
    // SAFETY: `high < 10_000`, the leading write uses up to four bytes and
    // the four quads occupy sixteen more; the caller reserved twenty bytes.
    unsafe {
        let len = write_small_u64(out, high);
        write_quad4(out.add(len), q0);
        write_quad4(out.add(len + 4), q1);
        write_quad4(out.add(len + 8), q2);
        write_quad4(out.add(len + 12), q3);
        len + 16
    }
}

/// Write four zero-padded decimal digits of `value` (`< 10_000`) at `dst`.
///
/// # Safety
///
/// `dst` must have room for four bytes.
#[inline(always)]
unsafe fn write_quad4(dst: *mut u8, value: u32) {
    // SAFETY: `value < 10_000` indexes the table and `dst` has room for the
    // four-byte store.
    unsafe {
        dst.cast::<u32>()
            .write_unaligned(*DIGITS4_PAD.get_unchecked(value as usize));
    }
}
