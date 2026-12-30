//! Direct-mapped formatting memos shared by the owned sink.

#![allow(clippy::inline_always)]

use core::mem::MaybeUninit;

/// Direct-mapped memo of formatted finite f64 spellings for the owned sink.
///
/// Documents that repeat a small set of float values format each distinct
/// value once and copy its spelling for later occurrences. The cache starts
/// in probe mode and disables itself when the first few values are mostly
/// distinct, so unique-float documents pay only the probe cost.
const FLOAT_CACHE_LEN: usize = 32;
const FLOAT_CACHE_SHIFT: u32 = 64 - 5;
pub(super) const FLOAT_CACHE_PROBES: u16 = 64;
pub(super) const FLOAT_CACHE_MIN_HITS: u16 = 8;
pub(super) const FLOAT_CACHE_DIGITS: usize = 24;

pub(super) const FLOAT_CACHE_PROBING: u8 = 0;
pub(super) const FLOAT_CACHE_ENABLED: u8 = 1;
pub(super) const FLOAT_CACHE_DISABLED: u8 = 2;

pub(super) struct FloatCache {
    /// `0` marks an empty slot; otherwise the cached spelling length.
    pub(super) lens: [u8; FLOAT_CACHE_LEN],
    /// Bit patterns of the cached finite values; valid when `lens != 0`.
    pub(super) keys: [MaybeUninit<u64>; FLOAT_CACHE_LEN],
    /// Space-padded spellings so hit copies read fixed 24-byte slots.
    pub(super) digits: [[MaybeUninit<u8>; FLOAT_CACHE_DIGITS]; FLOAT_CACHE_LEN],
    pub(super) probes: u16,
    pub(super) hits: u16,
    pub(super) mode: u8,
}

impl FloatCache {
    pub(super) fn new() -> Self {
        Self {
            lens: [0; FLOAT_CACHE_LEN],
            keys: [MaybeUninit::uninit(); FLOAT_CACHE_LEN],
            digits: [[MaybeUninit::uninit(); FLOAT_CACHE_DIGITS]; FLOAT_CACHE_LEN],
            probes: 0,
            hits: 0,
            mode: FLOAT_CACHE_PROBING,
        }
    }
}

/// Multiplicative mix spreads similar bit patterns (close coordinates,
/// small integers) across the table before picking the high slot bits.
#[inline(always)]
pub(super) fn float_cache_slot(bits: u64) -> usize {
    let mixed = bits.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    usize::try_from(mixed >> FLOAT_CACHE_SHIFT).unwrap_or(0)
}

/// Small direct-mapped memo of formatted negative integers. Repeated
/// negative values (record offsets, sentinels) reuse their signed spelling;
/// the cache disables itself when the probe prefix sees few hits.
const NEG_CACHE_LEN: usize = 32;
const NEG_CACHE_SHIFT: u32 = 64 - 5;
pub(super) const NEG_CACHE_DIGITS: usize = 16;
pub(super) const NEG_CACHE_PROBES: u16 = 16;
pub(super) const NEG_CACHE_MIN_HITS: u16 = 2;

pub(super) const NEG_CACHE_PROBING: u8 = 0;
pub(super) const NEG_CACHE_ENABLED: u8 = 1;
pub(super) const NEG_CACHE_DISABLED: u8 = 2;

pub(super) struct NegCache {
    /// `0` marks an empty slot; otherwise the cached signed spelling length.
    pub(super) lens: [u8; NEG_CACHE_LEN],
    pub(super) keys: [MaybeUninit<u64>; NEG_CACHE_LEN],
    /// Space-padded signed spellings (including `-`).
    pub(super) digits: [[MaybeUninit<u8>; NEG_CACHE_DIGITS]; NEG_CACHE_LEN],
    pub(super) probes: u16,
    pub(super) hits: u16,
    pub(super) mode: u8,
}

impl NegCache {
    pub(super) fn new() -> Self {
        Self {
            lens: [0; NEG_CACHE_LEN],
            keys: [MaybeUninit::uninit(); NEG_CACHE_LEN],
            digits: [[MaybeUninit::uninit(); NEG_CACHE_DIGITS]; NEG_CACHE_LEN],
            probes: 0,
            hits: 0,
            mode: NEG_CACHE_PROBING,
        }
    }
}

/// Multiplicative mix spreads the signed bit patterns across the table.
#[inline(always)]
pub(super) fn neg_cache_slot(value: u64) -> usize {
    let mixed = value.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    usize::try_from(mixed >> NEG_CACHE_SHIFT).unwrap_or(0)
}

/// Direct-mapped memo of formatted unsigned and non-negative decimal digits
/// for the owned sink.
///
/// Documents that reference repeated identifiers format the same integer
/// many times; once a value is seen twice its digits are cached and later
/// occurrences copy them instead of running the integer formatter again.
const INT_CACHE_LEN: usize = 2048;
/// Low-bit slot mask matching `INT_CACHE_LEN - 1`.
const INT_CACHE_MASK: u64 = INT_CACHE_LEN as u64 - 1;

/// Slot length marking a value that has been seen once but has no cached
/// digits yet.
pub(super) const INT_SEEN_ONLY: u8 = u8::MAX - 1;

/// Slot length marking an empty slot.
const INT_CACHE_EMPTY: u8 = u8::MAX;

/// Cached digit bytes per slot. A valid cache entry has a length of
/// `1..=INT_CACHE_DIGITS`; longer values format on every occurrence.
pub(super) const INT_CACHE_DIGITS: usize = 16;

/// Largest cached digit length, as stored in the `u8` slot lengths.
pub(super) const INT_CACHE_MAX_LEN: u8 = 16;

/// Positive integers observed while deciding whether the memo pays for
/// itself. Unique-heavy documents disable the cache after this prefix.
#[cfg(feature = "serde")]
pub(super) const INT_CACHE_PROBES: u16 = 64;
/// Minimum hits among the probes for a document to keep the memo.
#[cfg(feature = "serde")]
pub(super) const INT_CACHE_MIN_HITS: u16 = 4;

#[cfg(feature = "serde")]
pub(super) const INT_CACHE_PROBING: u8 = 0;
#[cfg(feature = "serde")]
pub(super) const INT_CACHE_ENABLED: u8 = 1;
#[cfg(feature = "serde")]
pub(super) const INT_CACHE_DISABLED: u8 = 2;

pub(super) struct IntCache {
    /// [`INT_CACHE_EMPTY`] is empty, [`INT_SEEN_ONLY`] is seen once, and
    /// `1..=16` is the cached digit count.
    pub(super) lens: [u8; INT_CACHE_LEN],
    pub(super) keys: [MaybeUninit<u64>; INT_CACHE_LEN],
    pub(super) digits: [[MaybeUninit<u8>; INT_CACHE_DIGITS]; INT_CACHE_LEN],
    #[cfg(feature = "serde")]
    pub(super) probes: u16,
    #[cfg(feature = "serde")]
    pub(super) hits: u16,
    #[cfg(feature = "serde")]
    pub(super) mode: u8,
}

impl IntCache {
    #[allow(clippy::large_stack_arrays)]
    pub(super) fn new() -> Self {
        Self {
            lens: [INT_CACHE_EMPTY; INT_CACHE_LEN],
            keys: [MaybeUninit::uninit(); INT_CACHE_LEN],
            digits: [[MaybeUninit::uninit(); INT_CACHE_DIGITS]; INT_CACHE_LEN],
            #[cfg(feature = "serde")]
            probes: 0,
            #[cfg(feature = "serde")]
            hits: 0,
            #[cfg(feature = "serde")]
            mode: INT_CACHE_PROBING,
        }
    }
}

/// Sequential identifiers spread across the low table bits; only the low
/// nine bits select the slot, keeping the lookup to one mask.
#[inline(always)]
pub(super) fn int_cache_slot(value: u64) -> usize {
    usize::try_from(value & INT_CACHE_MASK).unwrap_or(0)
}
