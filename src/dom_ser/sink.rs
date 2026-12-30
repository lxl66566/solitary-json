//! `Sink` output trait and the cached owned-buffer sink.

#![allow(clippy::inline_always)]

use fearless_simd::Level;

use super::{
    cache::{
        FLOAT_CACHE_DIGITS, FLOAT_CACHE_DISABLED, FLOAT_CACHE_ENABLED, FLOAT_CACHE_MIN_HITS,
        FLOAT_CACHE_PROBES, FLOAT_CACHE_PROBING, FloatCache, INT_CACHE_DIGITS, INT_CACHE_MAX_LEN,
        INT_SEEN_ONLY, IntCache, NEG_CACHE_DIGITS, NEG_CACHE_DISABLED, NEG_CACHE_ENABLED,
        NEG_CACHE_MIN_HITS, NEG_CACHE_PROBES, NEG_CACHE_PROBING, NegCache, float_cache_slot,
        int_cache_slot, neg_cache_slot,
    },
    copy::{copy_bytes, copy_bytes_up_to_24},
    digits::{write_u64_direct, write_u64_direct_wide},
    escape::{
        CLEAN_STRING, CleanFn, SIMD_CLEAN_MIN, escape_short_suffix, escape_tail, escaped_len,
        select_clean_kernel, try_copy_clean, write_escaped_append,
    },
};
#[cfg(feature = "serde")]
use super::{
    cache::{
        INT_CACHE_DISABLED, INT_CACHE_ENABLED, INT_CACHE_MIN_HITS, INT_CACHE_PROBES,
        INT_CACHE_PROBING,
    },
    digits::write_small_u64,
};

/// Extra bytes [`VecSink::write_key`] and [`VecSink::write_key_separated`]
/// reserve on top of their tail padding, so a following scalar value can
/// write without another capacity check. The key paths leave at least
/// `KEY_VALUE_SLACK + 7` writable bytes after the `:` separator.
const KEY_VALUE_SLACK: usize = 24;

/// Output target of [`super::writer::Writer`]: an owned buffer, an I/O writer, or a streaming
/// formatter adapter (the `Display` impl).
pub(crate) trait Sink {
    fn push(&mut self, byte: u8);

    fn extend(&mut self, bytes: &[u8]);

    /// Write `sep` followed by `bytes`. Sinks with a cursor fuse both into
    /// one reserved write; the default keeps the two-step behavior.
    #[inline]
    fn extend_separated(&mut self, sep: u8, bytes: &[u8]) {
        self.push(sep);
        self.extend(bytes);
    }

    /// Write an optional leading separator byte (`0` means none) followed by
    /// `bytes`.
    #[cfg(feature = "serde")]
    #[inline]
    fn extend_prefixed(&mut self, sep: u8, bytes: &[u8]) {
        if sep == 0 {
            self.extend(bytes);
        } else {
            self.extend_separated(sep, bytes);
        }
    }

    /// Write `sep` followed by a single byte. Sinks with a cursor fuse both
    /// into one reserved write; the default keeps the two-step behavior.
    #[inline]
    fn push_separated(&mut self, sep: u8, byte: u8) {
        self.push(sep);
        self.push(byte);
    }

    /// Write a single byte into the slack reserved by the immediately
    /// preceding [`Sink::write_key`] or [`Sink::write_key_separated`] call.
    /// Sinks without reserved slack keep the checked `push` behavior.
    #[inline]
    fn push_after_key(&mut self, byte: u8) {
        self.push(byte);
    }

    /// Write `bytes` (at most 5) into the slack reserved by the immediately
    /// preceding [`Sink::write_key`] or [`Sink::write_key_separated`] call.
    /// Sinks without reserved slack keep the checked `extend` behavior.
    #[inline]
    fn extend_after_key(&mut self, bytes: &[u8]) {
        self.extend(bytes);
    }

    /// Write a signed integer into the slack reserved by the immediately
    /// preceding key write. Sinks without slack use the checked writer.
    #[inline]
    fn extend_i64_after_key(&mut self, value: i64) {
        self.extend_i64(value);
    }

    /// Write an unsigned integer into the slack reserved by the immediately
    /// preceding key write.
    #[inline]
    fn extend_u64_after_key(&mut self, value: u64) {
        self.extend_u64(value);
    }

    /// Write the bytes of a formatted finite f64 into the slack reserved by
    /// the immediately preceding key write.
    #[inline]
    fn extend_f64_dom_after_key(&mut self, n: f64) {
        self.extend_f64_dom(n, 0, 0);
    }

    /// Write a quoted string into the slack reserved by the immediately
    /// preceding key write. Returns `false` when the sink cannot write it
    /// directly and the caller must use `write_string`.
    #[inline]
    fn write_string_after_key(&mut self, bytes: &[u8]) -> bool {
        let _ = bytes;
        false
    }

    /// Write the bytes of a formatted finite f64 (at most 24 bytes). Sinks
    /// that know the bound skip their longer-slice copy branches.
    #[inline]
    fn extend_float(&mut self, bytes: &[u8]) {
        self.extend(bytes);
    }

    /// Write the bytes of a formatted finite float into the slack reserved by
    /// the immediately preceding key write.
    #[cfg(feature = "serde")]
    #[inline]
    fn extend_float_after_key(&mut self, bytes: &[u8]) {
        self.extend_float(bytes);
    }

    /// Write a finite f64 for the DOM writer with optional `sep` before and
    /// `close` after the number. Sinks with a formatted-value cache reuse
    /// repeated spellings.
    #[inline]
    fn extend_f64_dom(&mut self, n: f64, sep: u8, close: u8) {
        let mut buffer = zmij::Buffer::new();
        let bytes = buffer.format_finite(n).as_bytes();
        if close != 0 {
            self.extend_separated_closed(sep, bytes, close);
        } else if sep != 0 {
            self.extend_separated(sep, bytes);
        } else {
            self.extend_float(bytes);
        }
    }

    /// Write a signed integer in decimal. Sinks with a formatted-value memo
    /// reuse repeated digits.
    #[inline]
    fn extend_i64(&mut self, value: i64) {
        let mut buffer = itoa::Buffer::new();
        self.extend(buffer.format(value).as_bytes());
    }

    /// [`Sink::extend_i64`] with a leading separator written in the same
    /// reserved write.
    #[inline]
    fn extend_i64_separated(&mut self, sep: u8, value: i64) {
        self.push(sep);
        self.extend_i64(value);
    }

    /// Write an unsigned integer in decimal.
    #[inline]
    fn extend_u64(&mut self, value: u64) {
        let mut buffer = itoa::Buffer::new();
        self.extend(buffer.format(value).as_bytes());
    }

    /// [`Sink::extend_u64`] with a leading separator written in the same
    /// reserved write.
    #[inline]
    fn extend_u64_separated(&mut self, sep: u8, value: u64) {
        self.push(sep);
        self.extend_u64(value);
    }

    /// Serde-path signed integer write. Sinks with an adaptive memo may skip
    /// cache bookkeeping on unique-heavy documents.
    #[cfg(feature = "serde")]
    #[inline]
    fn extend_i64_serde(&mut self, value: i64) {
        self.extend_i64(value);
    }

    /// [`Sink::extend_i64_serde`] with a leading separator.
    #[cfg(feature = "serde")]
    #[inline]
    fn extend_i64_serde_separated(&mut self, sep: u8, value: i64) {
        self.extend_i64_separated(sep, value);
    }

    /// Serde-path unsigned integer write over the adaptive memo.
    #[cfg(feature = "serde")]
    #[inline]
    fn extend_u64_serde(&mut self, value: u64) {
        self.extend_u64(value);
    }

    /// [`Sink::extend_u64_serde`] with a leading separator.
    #[cfg(feature = "serde")]
    #[inline]
    fn extend_u64_serde_separated(&mut self, sep: u8, value: u64) {
        self.extend_u64_separated(sep, value);
    }

    /// Serde-path signed integer write into the slack reserved by the
    /// immediately preceding key write.
    #[cfg(feature = "serde")]
    #[inline]
    fn extend_i64_serde_after_key(&mut self, value: i64) {
        self.extend_i64_serde(value);
    }

    /// Serde-path unsigned integer write into the slack reserved by the
    /// immediately preceding key write.
    #[cfg(feature = "serde")]
    #[inline]
    fn extend_u64_serde_after_key(&mut self, value: u64) {
        self.extend_u64_serde(value);
    }

    /// Write `bytes` as a quoted, escaped string. Returns `false` when the
    /// sink cannot write directly; the caller then appends through `push` and
    /// `extend`.
    fn write_string(&mut self, bytes: &[u8]) -> bool {
        let _ = bytes;
        false
    }

    /// Write `sep`, `bytes` and `close`. Sinks with a cursor fuse all three
    /// into one reserved write; the default keeps the three-step behavior.
    #[inline]
    fn extend_separated_closed(&mut self, sep: u8, bytes: &[u8], close: u8) {
        self.extend_separated(sep, bytes);
        self.push(close);
    }

    /// Write `sep`, `open` and `bytes`. Sinks with a cursor fuse all three
    /// into one reserved write; the default keeps the three-step behavior.
    #[inline]
    fn extend_separated_opened(&mut self, sep: u8, open: u8, bytes: &[u8]) {
        self.push(sep);
        self.push(open);
        self.extend(bytes);
    }

    /// Write `sep`, `open`, `first`, `sep2`, `second` and `close`. Sinks with
    /// a cursor fuse all six into one reserved write; the default keeps the
    /// step-by-step behavior.
    #[inline]
    fn extend_separated_pair(
        &mut self,
        sep: u8,
        open: u8,
        first: &[u8],
        sep2: u8,
        second: &[u8],
        close: u8,
    ) {
        self.push(sep);
        self.push(open);
        self.extend(first);
        self.push(sep2);
        self.extend(second);
        self.push(close);
    }

    /// Write `sep` followed by `bytes` as a quoted, escaped string. Returns
    /// `false` when the sink cannot write directly; the caller then writes
    /// `sep` and the string separately.
    fn write_string_separated(&mut self, sep: u8, bytes: &[u8]) -> bool {
        let _ = (sep, bytes);
        false
    }

    /// Write an object key as a quoted, escaped string followed by the compact
    /// `:` separator. Returns `false` when the sink cannot write directly; the
    /// caller then writes the key and separator separately.
    fn write_key(&mut self, bytes: &[u8]) -> bool {
        let _ = bytes;
        false
    }

    /// Write `sep` followed by an object key and its `:` separator. Returns
    /// `false` when the sink cannot write directly; the caller then writes
    /// `sep`, the key and the separator separately.
    fn write_key_separated(&mut self, sep: u8, bytes: &[u8]) -> bool {
        let _ = (sep, bytes);
        false
    }

    /// Write an opening container byte followed by an object key and its `:`
    /// separator. Returns `false` when the sink cannot write directly; the
    /// caller then writes the opener and the key separately.
    #[cfg(feature = "serde")]
    fn write_key_opened(&mut self, open: u8, bytes: &[u8]) -> bool {
        let _ = (open, bytes);
        false
    }

    /// Write `sep`, an opening container byte, an object key and its `:`
    /// separator. Returns `false` when the sink cannot write directly; the
    /// caller then writes the prefix, the opener and the key separately.
    #[cfg(feature = "serde")]
    fn write_key_opens(&mut self, sep: u8, open: u8, bytes: &[u8]) -> bool {
        let _ = (sep, open, bytes);
        false
    }

    /// Step back over the byte most recently written to this sink without
    /// growing or reloading it since that write.
    #[cfg(feature = "serde")]
    fn pop_last_written(&mut self);
}

/// Owned byte buffer written through a cursor into the allocation's spare
/// capacity. Per-token writes advance the cursor without reloading the `Vec`
/// length; the length is committed only when the buffer grows or is extracted.
pub(crate) struct VecSink {
    buf: Vec<u8>,
    /// Next write position inside `buf`'s allocation.
    ptr: *mut u8,
    /// One past the end of `buf`'s allocation.
    end: *mut u8,
    /// Clean-string kernel selected once for the current CPU.
    clean: CleanFn,
    /// Formatted integers written so far, indexed by the value's low bits.
    int_cache: IntCache,
    /// Formatted finite floats, disabled on unique-float documents.
    float_cache: FloatCache,
    /// Formatted negative integers, disabled on unique-value documents.
    neg_cache: NegCache,
}

impl VecSink {
    /// Count one positive-integer lookup during the probe prefix and switch
    /// the memo off when hits are rare.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn note_int_probe(&mut self) {
        if self.int_cache.mode == INT_CACHE_PROBING {
            self.int_cache.probes += 1;
            if self.int_cache.probes == INT_CACHE_PROBES {
                self.int_cache.mode = if self.int_cache.hits >= INT_CACHE_MIN_HITS {
                    INT_CACHE_ENABLED
                } else {
                    INT_CACHE_DISABLED
                };
            }
        }
    }
}

/// Dirty strings up to this length reserve their worst-case expansion once
/// instead of sizing the exact output first.
const ESCAPE_DIRECT_MAX: usize = 512;

impl VecSink {
    /// Sink for the public serialization entry points.
    pub(crate) fn for_serialization() -> Self {
        Self::new(128, select_clean_kernel(Level::new()))
    }

    fn new(capacity: usize, clean: CleanFn) -> Self {
        let mut buf = Vec::with_capacity(capacity);
        let ptr: *mut u8 = buf.as_mut_ptr();
        // SAFETY: `ptr` is the allocation start and `capacity` stays in bounds.
        let end = unsafe { ptr.add(buf.capacity()) };
        Self {
            buf,
            ptr,
            end,
            clean,
            int_cache: IntCache::new(),
            float_cache: FloatCache::new(),
            neg_cache: NegCache::new(),
        }
    }

    /// Record one float lookup during the probe prefix and disable the memo
    /// when hits are rare.
    #[inline(always)]
    fn note_float_probe(&mut self, hit: bool) {
        if self.float_cache.mode == FLOAT_CACHE_PROBING {
            if hit {
                self.float_cache.hits += 1;
            }
            self.float_cache.probes += 1;
            if self.float_cache.probes == FLOAT_CACHE_PROBES {
                self.float_cache.mode = if self.float_cache.hits >= FLOAT_CACHE_MIN_HITS {
                    FLOAT_CACHE_ENABLED
                } else {
                    FLOAT_CACHE_DISABLED
                };
            }
        }
    }

    /// Write a finite f64 using the cache. Called only while the cache is
    /// probing or enabled. `SEPARATED` and `CLOSED` select the affixes around
    /// the number so each path keeps its single reserved write.
    #[inline(never)]
    fn write_f64_cached<const SEPARATED: bool, const CLOSED: bool>(
        &mut self,
        n: f64,
        sep: u8,
        close: u8,
    ) {
        let bits = n.to_bits();
        let slot = float_cache_slot(bits);
        let len = self.float_cache.lens[slot];
        // SAFETY: non-empty slots always store a key.
        if len != 0 && unsafe { self.float_cache.keys[slot].assume_init() } == bits {
            let len = usize::from(len);
            self.note_float_probe(true);
            let pre = usize::from(SEPARATED);
            let post = usize::from(CLOSED);
            // Fixed 24-byte copy plus optional affixes; the close byte may
            // land just past a 24-byte spelling.
            if self.remaining() < pre + FLOAT_CACHE_DIGITS + post {
                self.write_f64_cached_grow(slot, len, sep, close);
                return;
            }
            // SAFETY: the reservation covers the affixes and the 24-byte
            // slot; cached slots are space-padded to 24 initialized bytes,
            // and bytes past `len` stay in slack.
            unsafe {
                self.write_f64_hit_unchecked::<SEPARATED, CLOSED>(slot, len, sep, close);
            }
            return;
        }
        self.write_f64_cached_miss(n, sep, close, bits, slot);
    }

    /// Emit a cached float spelling after the caller reserved its room.
    ///
    /// # Safety
    ///
    /// The caller must have reserved `SEPARATED + FLOAT_CACHE_DIGITS + CLOSED`
    /// bytes at the cursor.
    #[inline(always)]
    unsafe fn write_f64_hit_unchecked<const SEPARATED: bool, const CLOSED: bool>(
        &mut self,
        slot: usize,
        len: usize,
        sep: u8,
        close: u8,
    ) {
        let pre = usize::from(SEPARATED);
        let post = usize::from(CLOSED);
        // SAFETY: the caller reserved the affixes and the 24-byte slot;
        // cached slots are space-padded to 24 initialized bytes, and bytes
        // past `len` stay in slack.
        unsafe {
            let p = self.ptr;
            if SEPARATED {
                *p = sep;
            }
            let dst = p.add(pre);
            let src = self.float_cache.digits[slot].as_ptr().cast::<u8>();
            dst.cast::<u64>()
                .write_unaligned(src.cast::<u64>().read_unaligned());
            dst.add(8)
                .cast::<u64>()
                .write_unaligned(src.add(8).cast::<u64>().read_unaligned());
            dst.add(16)
                .cast::<u64>()
                .write_unaligned(src.add(16).cast::<u64>().read_unaligned());
            if CLOSED {
                *dst.add(len) = close;
            }
            self.ptr = dst.add(len + post);
        }
    }

    /// Grow fallback for a cached float hit.
    #[cold]
    #[inline(never)]
    fn write_f64_cached_grow(&mut self, slot: usize, len: usize, sep: u8, close: u8) {
        let sep_len = usize::from(sep != 0);
        let post = usize::from(close != 0);
        self.grow(sep_len + FLOAT_CACHE_DIGITS + post);
        // SAFETY: `grow` reserved the affixes and the 24-byte slot.
        unsafe {
            let p = self.ptr;
            if sep_len != 0 {
                *p = sep;
            }
            let dst = p.add(sep_len);
            let src = self.float_cache.digits[slot].as_ptr().cast::<u8>();
            dst.cast::<u64>()
                .write_unaligned(src.cast::<u64>().read_unaligned());
            dst.add(8)
                .cast::<u64>()
                .write_unaligned(src.add(8).cast::<u64>().read_unaligned());
            dst.add(16)
                .cast::<u64>()
                .write_unaligned(src.add(16).cast::<u64>().read_unaligned());
            if post != 0 {
                *dst.add(len) = close;
            }
            self.ptr = dst.add(len + post);
        }
    }

    /// Format a finite f64 on a cache miss, store its spelling and emit it.
    #[cold]
    #[inline(never)]
    fn write_f64_cached_miss(&mut self, n: f64, sep: u8, close: u8, bits: u64, slot: usize) {
        let mut buffer = zmij::Buffer::new();
        let bytes = buffer.format_finite(n);
        let len = bytes.len();
        debug_assert!(len <= FLOAT_CACHE_DIGITS);
        self.float_cache.keys[slot].write(bits);
        // SAFETY: `len <= 24`; the slot is padded to 24 initialized bytes.
        unsafe {
            let dst = self.float_cache.digits[slot].as_mut_ptr().cast::<u8>();
            dst.cast::<u64>().write_unaligned(0x2020_2020_2020_2020);
            dst.add(8)
                .cast::<u64>()
                .write_unaligned(0x2020_2020_2020_2020);
            dst.add(16)
                .cast::<u64>()
                .write_unaligned(0x2020_2020_2020_2020);
            copy_bytes(dst, bytes.as_bytes());
        }
        self.float_cache.lens[slot] = u8::try_from(len).unwrap_or(1);
        self.note_float_probe(false);
        let bytes = bytes.as_bytes();
        if close != 0 {
            self.extend_separated_closed(sep, bytes, close);
        } else if sep != 0 {
            self.extend_separated(sep, bytes);
        } else {
            self.extend_float(bytes);
        }
    }

    /// Emit a cached unsigned digit slot, growing the output when the cursor
    /// lacks room for the optional separator and the 16-byte slot.
    #[inline(always)]
    fn write_u64_cache_hit(&mut self, slot: usize, digits: usize, sep: u8) {
        let sep_len = usize::from(sep != 0);
        // The cached digits occupy a full 16-byte slot; the bytes past
        // `digits` land in the output's slack and are either overwritten
        // later or excluded from the committed length.
        if self.remaining() < INT_CACHE_DIGITS + 1 {
            self.grow(INT_CACHE_DIGITS + 1);
        }
        let src = self.int_cache.digits[slot].as_ptr().cast::<u8>();
        // SAFETY: cached slots have all 16 bytes initialized (digits then
        // space padding), `grow` only reallocates the output vector, and the
        // cursor has room for 17 bytes.
        unsafe {
            let dst = self.ptr.add(sep_len);
            if sep_len != 0 {
                *self.ptr = sep;
            }
            let head = src.cast::<u64>().read_unaligned();
            let tail = src.add(8).cast::<u64>().read_unaligned();
            dst.cast::<u64>().write_unaligned(head);
            dst.add(8).cast::<u64>().write_unaligned(tail);
            self.ptr = dst.add(digits);
        }
    }

    /// Write the decimal digits of `value`. A cached formatting of the same
    /// value is copied directly; other values fall back to the out-of-line
    /// formatter. `sep == 0` writes no separator; any other value precedes the
    /// digits in the same reserved write.
    #[inline(always)]
    fn write_u64_sep(&mut self, value: u64, sep: u8) {
        let slot = int_cache_slot(value);
        let len = self.int_cache.lens[slot];
        if len <= INT_CACHE_MAX_LEN {
            // SAFETY: non-empty slots always store a key.
            if unsafe { self.int_cache.keys[slot].assume_init() } == value {
                let digits = usize::from(len);
                self.write_u64_cache_hit(slot, digits, sep);
                return;
            }
        }
        if sep == 0 {
            self.write_u64_miss(value);
        } else {
            self.write_u64_miss_separated(value, sep);
        }
    }

    /// Serde-path variant of [`VecSink::write_u64_sep`]. The shared memo
    /// disables itself when the opening probe prefix sees too few hits, so
    /// unique-heavy typed documents take the compact uncached path.
    #[cfg(feature = "serde")]
    #[inline(always)]
    // `value < 10_000` bounds the narrowed value below.
    #[allow(clippy::cast_possible_truncation)]
    fn write_u64_serde_sep(&mut self, value: u64, sep: u8) {
        if value < 10_000 {
            if sep == 0 {
                self.write_small_u64_sep::<false>(value as u32, 0);
            } else {
                self.write_small_u64_sep::<true>(value as u32, sep);
            }
        } else if self.int_cache.mode == INT_CACHE_DISABLED {
            if sep == 0 {
                self.write_u64_uncached(value);
            } else {
                self.write_u64_uncached_separated(value, sep);
            }
        } else {
            self.write_u64_serde_cached(value, sep);
        }
    }

    /// Write a value below 10_000 with a leading separator byte when
    /// `SEPARATED`, reserving only the small-digit write.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn write_small_u64_sep<const SEPARATED: bool>(&mut self, value: u32, sep: u8) {
        let sep_len = usize::from(SEPARATED);
        if self.remaining() < 4 + sep_len {
            self.write_small_u64_sep_grow::<SEPARATED>(value, sep);
            return;
        }
        // SAFETY: the reservation covers the optional separator and the four
        // bytes `write_small_u64` may store.
        unsafe { self.write_small_u64_unchecked::<SEPARATED>(value, sep) };
    }

    /// Emit a small positive write after the caller reserved its room.
    ///
    /// # Safety
    ///
    /// The caller must have reserved `SEPARATED + 4` bytes at the cursor and
    /// `value` must be below 10_000.
    #[cfg(feature = "serde")]
    #[inline(always)]
    unsafe fn write_small_u64_unchecked<const SEPARATED: bool>(&mut self, value: u32, sep: u8) {
        let sep_len = usize::from(SEPARATED);
        // SAFETY: the caller reserved the optional separator and the four
        // bytes `write_small_u64` may store.
        unsafe {
            let dst = self.ptr.add(sep_len);
            if SEPARATED {
                *self.ptr = sep;
            }
            let len = write_small_u64(dst, value);
            self.ptr = dst.add(len);
        }
    }

    /// Grow fallback for [`VecSink::write_small_u64_sep`].
    #[cfg(feature = "serde")]
    #[cold]
    #[inline(never)]
    fn write_small_u64_sep_grow<const SEPARATED: bool>(&mut self, value: u32, sep: u8) {
        self.grow(4 + usize::from(SEPARATED));
        // SAFETY: `grow` reserved room for the separator and digits.
        unsafe { self.write_small_u64_unchecked::<SEPARATED>(value, sep) };
    }

    /// Write a negative value above -10_000 with a leading separator byte when
    /// `SEPARATED`.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn write_small_negative_sep<const SEPARATED: bool>(&mut self, value: i64, sep: u8) {
        let sep_len = usize::from(SEPARATED);
        if self.remaining() < 5 + sep_len {
            self.write_small_negative_sep_grow::<SEPARATED>(value, sep);
            return;
        }
        // SAFETY: the reservation covers the optional separator, the sign and
        // the four bytes `write_small_u64` may store.
        unsafe { self.write_small_negative_unchecked::<SEPARATED>(value, sep) };
    }

    /// Emit a small negative write after the caller reserved its room.
    ///
    /// # Safety
    ///
    /// The caller must have reserved `SEPARATED + 5` bytes at the cursor and
    /// `value` must lie in `-10_000..0`.
    #[cfg(feature = "serde")]
    #[inline(always)]
    // `value > -10_000` bounds the magnitude narrowed here.
    #[allow(clippy::cast_possible_truncation)]
    unsafe fn write_small_negative_unchecked<const SEPARATED: bool>(
        &mut self,
        value: i64,
        sep: u8,
    ) {
        let sep_len = usize::from(SEPARATED);
        // SAFETY: the caller reserved the optional separator, the sign and the
        // four bytes `write_small_u64` may store.
        unsafe {
            let dst = self.ptr.add(sep_len);
            if SEPARATED {
                *self.ptr = sep;
            }
            *dst = b'-';
            let len = write_small_u64(dst.add(1), value.unsigned_abs() as u32);
            self.ptr = dst.add(len + 1);
        }
    }

    /// Grow fallback for [`VecSink::write_small_negative_sep`].
    #[cfg(feature = "serde")]
    #[cold]
    #[inline(never)]
    fn write_small_negative_sep_grow<const SEPARATED: bool>(&mut self, value: i64, sep: u8) {
        self.grow(5 + usize::from(SEPARATED));
        // SAFETY: `grow` reserved room for the separator, sign and digits.
        unsafe { self.write_small_negative_unchecked::<SEPARATED>(value, sep) };
    }

    /// Out-of-line probe and hit path for the serde integer memo, kept out of
    /// the scalar serializer call sites.
    #[cfg(feature = "serde")]
    #[inline(never)]
    fn write_u64_serde_cached(&mut self, value: u64, sep: u8) {
        let slot = int_cache_slot(value);
        let len = self.int_cache.lens[slot];
        if len <= INT_CACHE_MAX_LEN {
            // SAFETY: non-empty slots always store a key.
            if unsafe { self.int_cache.keys[slot].assume_init() } == value {
                if self.int_cache.mode == INT_CACHE_PROBING {
                    self.int_cache.hits += 1;
                    self.note_int_probe();
                }
                let digits = usize::from(len);
                self.write_u64_cache_hit(slot, digits, sep);
                return;
            }
        }
        if sep == 0 {
            self.write_u64_miss_serde(value);
        } else {
            self.write_u64_miss_serde_separated(value, sep);
        }
    }

    #[cfg(feature = "serde")]
    #[inline(never)]
    fn write_u64_miss_serde(&mut self, value: u64) {
        self.note_int_probe();
        self.write_u64_miss(value);
    }

    #[cfg(feature = "serde")]
    #[inline(never)]
    fn write_u64_miss_serde_separated(&mut self, value: u64, sep: u8) {
        self.note_int_probe();
        self.write_u64_miss_separated(value, sep);
    }

    /// Serde-path signed integer dispatch over the adaptive unsigned memo.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn write_i64_serde_sep(&mut self, value: i64, sep: u8) {
        if value >= 0 {
            self.write_u64_serde_sep(value.cast_unsigned(), sep);
        } else if value > -10_000 {
            if sep == 0 {
                self.write_small_negative_sep::<false>(value, 0);
            } else {
                self.write_small_negative_sep::<true>(value, sep);
            }
        } else if sep == 0 {
            self.write_i64_uncached(value);
        } else {
            self.write_i64_uncached_separated(value, sep);
        }
    }

    /// Count one negative-integer cache probe during the probe prefix and
    /// switch the cache off when hits are rare.
    #[inline(always)]
    fn note_neg_probe(&mut self) {
        if self.neg_cache.mode == NEG_CACHE_PROBING {
            self.neg_cache.probes += 1;
            if self.neg_cache.probes == NEG_CACHE_PROBES {
                self.neg_cache.mode = if self.neg_cache.hits >= NEG_CACHE_MIN_HITS {
                    NEG_CACHE_ENABLED
                } else {
                    NEG_CACHE_DISABLED
                };
            }
        }
    }

    /// Write a negative integer through the adaptive signed memo or the
    /// uncached formatter once the memo disables itself.
    #[inline(always)]
    fn write_i64_negative(&mut self, value: i64, sep: u8) {
        if self.neg_cache.mode == NEG_CACHE_DISABLED {
            if sep == 0 {
                self.write_i64_uncached(value);
            } else {
                self.write_i64_uncached_separated(value, sep);
            }
        } else {
            self.write_i64_negative_cached(value, sep);
        }
    }

    /// Out-of-line hit and miss path of the negative-integer memo.
    #[inline(never)]
    fn write_i64_negative_cached(&mut self, value: i64, sep: u8) {
        let key = value.cast_unsigned();
        let slot = neg_cache_slot(key);
        let len = self.neg_cache.lens[slot];
        if len != 0 && unsafe { self.neg_cache.keys[slot].assume_init() } == key {
            let digits = usize::from(len);
            if self.neg_cache.mode == NEG_CACHE_PROBING {
                self.neg_cache.hits += 1;
                self.note_neg_probe();
            }
            if self.remaining() < NEG_CACHE_DIGITS + 1 {
                self.write_i64_negative_grow(slot, digits, sep);
                return;
            }
            // SAFETY: the reservation covers an optional separator and the
            // slot; cached slots are space-padded to 16 initialized bytes.
            unsafe { self.write_i64_negative_hit_unchecked(slot, digits, sep) };
            return;
        }
        self.write_i64_negative_miss(value, sep, key, slot);
    }

    /// Emit a cached negative spelling after the caller reserved its room.
    ///
    /// # Safety
    ///
    /// The caller must have reserved `NEG_CACHE_DIGITS + 1` bytes at the
    /// cursor.
    #[inline(always)]
    unsafe fn write_i64_negative_hit_unchecked(&mut self, slot: usize, digits: usize, sep: u8) {
        let sep_len = usize::from(sep != 0);
        let src = self.neg_cache.digits[slot].as_ptr().cast::<u8>();
        // SAFETY: the caller reserved an optional separator and the 16-byte
        // slot; cached slots are space-padded to 16 initialized bytes.
        unsafe {
            let dst = self.ptr.add(sep_len);
            if sep_len != 0 {
                *self.ptr = sep;
            }
            let head = src.cast::<u64>().read_unaligned();
            let tail = src.add(8).cast::<u64>().read_unaligned();
            dst.cast::<u64>().write_unaligned(head);
            dst.add(8).cast::<u64>().write_unaligned(tail);
            self.ptr = dst.add(digits);
        }
    }

    /// Grow fallback for a cached negative hit.
    #[cold]
    #[inline(never)]
    fn write_i64_negative_grow(&mut self, slot: usize, digits: usize, sep: u8) {
        self.grow(NEG_CACHE_DIGITS + 1);
        // SAFETY: `grow` reserved the separator and the 16-byte slot.
        unsafe { self.write_i64_negative_hit_unchecked(slot, digits, sep) };
    }

    /// Format a negative integer on a miss, store its spelling and emit it.
    #[cold]
    #[inline(never)]
    fn write_i64_negative_miss(&mut self, value: i64, sep: u8, key: u64, slot: usize) {
        if self.neg_cache.mode == NEG_CACHE_PROBING {
            self.note_neg_probe();
        }
        let base = self.buf.as_mut_ptr();
        let start = self.ptr.addr() - base.addr();
        let sep_len = usize::from(sep != 0);
        if sep == 0 {
            self.write_i64_uncached(value);
        } else {
            self.write_i64_uncached_separated(value, sep);
        }
        if self.neg_cache.mode == NEG_CACHE_DISABLED {
            return;
        }
        let base = self.buf.as_mut_ptr();
        let written = (self.ptr.addr() - base.addr()) - start - sep_len;
        if written > NEG_CACHE_DIGITS {
            return;
        }
        self.neg_cache.keys[slot].write(key);
        self.neg_cache.lens[slot] = u8::try_from(written).unwrap_or(0);
        // SAFETY: `written <= 16`; fill the whole slot with spaces first and
        // copy the just-written digits after the optional separator.
        unsafe {
            let dst = self.neg_cache.digits[slot].as_mut_ptr().cast::<u8>();
            dst.cast::<u64>().write_unaligned(0x2020_2020_2020_2020);
            dst.add(8)
                .cast::<u64>()
                .write_unaligned(0x2020_2020_2020_2020);
            copy_bytes(
                dst,
                core::slice::from_raw_parts(base.add(start + sep_len), written),
            );
        }
    }

    /// Out-of-line direct formatter for positive values when the memo is
    /// disabled.
    #[cfg(feature = "serde")]
    #[inline(never)]
    fn write_u64_uncached(&mut self, value: u64) {
        self.write_u64_uncached_sep::<false>(value, 0);
    }

    /// [`VecSink::write_u64_uncached`] with `sep` written in front.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn write_u64_uncached_separated(&mut self, value: u64, sep: u8) {
        self.write_u64_uncached_sep::<true>(value, sep);
    }

    /// Shared body of the two uncached positive entry points.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn write_u64_uncached_sep<const SEPARATED: bool>(&mut self, value: u64, sep: u8) {
        if value < 10_000_000_000_000_000 {
            self.write_direct_u64_sep::<SEPARATED>(value, sep);
        } else {
            self.write_direct_u64_wide_sep(value, sep);
        }
    }

    /// Write `value` without a leading separator.
    #[inline(always)]
    fn write_u64(&mut self, value: u64) {
        self.write_u64_sep(value, 0);
    }

    /// Write `sep` followed by `value`.
    #[inline(always)]
    fn write_u64_separated(&mut self, sep: u8, value: u64) {
        self.write_u64_sep(value, sep);
    }

    /// Out-of-line formatting and memo update for [`VecSink::write_u64`]
    /// misses. The second sighting of a value stores its digits for reuse.
    #[inline(never)]
    fn write_u64_miss(&mut self, value: u64) {
        self.write_u64_miss_sep::<false>(value, 0);
    }

    /// [`VecSink::write_u64_miss`] with `sep` written in front of the digits.
    #[inline(never)]
    fn write_u64_miss_separated(&mut self, value: u64, sep: u8) {
        self.write_u64_miss_sep::<true>(value, sep);
    }

    /// Shared body of the two integer-miss entry points. `SEPARATED` folds
    /// the separator branch out of the unsuffixed path.
    #[inline(always)]
    fn write_u64_miss_sep<const SEPARATED: bool>(&mut self, value: u64, sep: u8) {
        if value >= 10_000_000_000_000_000 {
            self.write_direct_u64_wide_sep(value, sep);
            return;
        }
        let slot = int_cache_slot(value);
        let cache_digits = self.int_cache.lens[slot] == INT_SEEN_ONLY
            // SAFETY: the seen-only state always stored a key.
            && unsafe { self.int_cache.keys[slot].assume_init() } == value;
        if cache_digits {
            self.write_u64_second_miss::<SEPARATED>(value, sep, slot);
            return;
        }
        self.int_cache.keys[slot].write(value);
        self.int_cache.lens[slot] = INT_SEEN_ONLY;
        self.write_direct_u64_sep::<SEPARATED>(value, sep);
    }

    /// Second sighting of a memoized value: format it and store its digits.
    #[inline(never)]
    fn write_u64_second_miss<const SEPARATED: bool>(&mut self, value: u64, sep: u8, slot: usize) {
        let base = self.buf.as_mut_ptr();
        let start = self.ptr.addr() - base.addr() + usize::from(SEPARATED);
        self.write_direct_u64_sep::<SEPARATED>(value, sep);
        let base = self.buf.as_mut_ptr();
        // SAFETY: `start` lies inside the written prefix of the buffer.
        let out_start = unsafe { base.add(start) };
        // SAFETY: the cursor is at or after `out_start`.
        let written = self.ptr.addr() - out_start.addr();
        if written > INT_CACHE_DIGITS {
            return;
        }
        self.int_cache.lens[slot] = u8::try_from(written).unwrap_or(INT_SEEN_ONLY);
        // SAFETY: `written <= INT_CACHE_DIGITS`, and the slot has room for
        // `INT_CACHE_DIGITS` bytes. Fill the whole slot with spaces first so
        // hit copies can read it without a length branch.
        unsafe {
            let dst = self.int_cache.digits[slot].as_mut_ptr().cast::<u8>();
            dst.cast::<u64>().write_unaligned(0x2020_2020_2020_2020);
            dst.add(8)
                .cast::<u64>()
                .write_unaligned(0x2020_2020_2020_2020);
            copy_bytes(dst, core::slice::from_raw_parts(out_start, written));
        }
    }

    /// Write a value below 10^16 using the digit tables, optionally
    /// preceded by `sep`.
    #[inline(always)]
    fn write_direct_u64_sep<const SEPARATED: bool>(&mut self, value: u64, sep: u8) {
        let sep_len = usize::from(SEPARATED);
        if self.remaining() < 16 + sep_len {
            self.write_direct_u64_sep_grow(value, sep);
            return;
        }
        // SAFETY: the reservation covers the optional separator and the
        // sixteen bytes `write_u64_direct` may store.
        unsafe { self.write_direct_u64_unchecked::<SEPARATED>(value, sep) };
    }

    /// Emit a direct integer write after the caller reserved its room.
    ///
    /// # Safety
    ///
    /// The caller must have reserved `SEPARATED + 16` bytes at the cursor and
    /// `value` must be below 10^16.
    #[inline(always)]
    unsafe fn write_direct_u64_unchecked<const SEPARATED: bool>(&mut self, value: u64, sep: u8) {
        let sep_len = usize::from(SEPARATED);
        // SAFETY: the caller reserved the optional separator and the sixteen
        // bytes `write_u64_direct` may store.
        unsafe {
            let dst = self.ptr.add(sep_len);
            if SEPARATED {
                *self.ptr = sep;
            }
            let len = write_u64_direct(dst, value);
            self.ptr = dst.add(len);
        }
    }

    /// Grow fallback for [`VecSink::write_direct_u64_sep`], kept out of line so
    /// the hot path needs no call frame.
    #[cold]
    #[inline(never)]
    fn write_direct_u64_sep_grow(&mut self, value: u64, sep: u8) {
        let sep_len = usize::from(sep != 0);
        self.grow(16 + sep_len);
        // SAFETY: `grow` reserved room for the separator and the digits.
        unsafe {
            let dst = self.ptr.add(sep_len);
            if sep_len != 0 {
                *self.ptr = sep;
            }
            let len = write_u64_direct(dst, value);
            self.ptr = dst.add(len);
        }
    }

    /// Write a value of at least 10^16 using the direct wide formatter,
    /// optionally preceded by `sep`.
    #[cold]
    #[inline(never)]
    fn write_direct_u64_wide_sep(&mut self, value: u64, sep: u8) {
        let sep_len = usize::from(sep != 0);
        if self.remaining() < 20 + sep_len {
            self.write_direct_u64_wide_sep_grow(value, sep);
            return;
        }
        // SAFETY: the reservation covers the optional separator and the
        // twenty bytes `write_u64_direct_wide` may store.
        unsafe { self.write_direct_u64_wide_unchecked(value, sep) };
    }

    /// Emit a wide unsigned write after the caller reserved its room.
    ///
    /// # Safety
    ///
    /// The caller must have reserved room for `sep` (when nonzero) and the
    /// twenty bytes `write_u64_direct_wide` may store.
    #[inline(always)]
    unsafe fn write_direct_u64_wide_unchecked(&mut self, value: u64, sep: u8) {
        // SAFETY: the caller reserved room for the separator and the digits.
        unsafe {
            let sep_len = usize::from(sep != 0);
            let dst = self.ptr.add(sep_len);
            if sep != 0 {
                *self.ptr = sep;
            }
            let len = write_u64_direct_wide(dst, value);
            self.ptr = dst.add(len);
        }
    }

    /// Grow fallback for [`VecSink::write_direct_u64_wide_sep`].
    #[cold]
    #[inline(never)]
    fn write_direct_u64_wide_sep_grow(&mut self, value: u64, sep: u8) {
        self.grow(20 + usize::from(sep != 0));
        // SAFETY: `grow` reserved room for the separator and the digits.
        unsafe { self.write_direct_u64_wide_unchecked(value, sep) };
    }

    /// Write a negative value above -10^16 using the digit tables,
    /// optionally preceded by `sep`.
    #[inline(always)]
    fn write_direct_negative_sep<const SEPARATED: bool>(&mut self, value: i64, sep: u8) {
        let sep_len = usize::from(SEPARATED);
        if self.remaining() < 17 + sep_len {
            self.write_direct_negative_sep_grow(value, sep);
            return;
        }
        // SAFETY: the reservation covers the optional separator, the sign
        // and the sixteen bytes `write_u64_direct` may store.
        unsafe { self.write_direct_negative_unchecked::<SEPARATED>(value, sep) };
    }

    /// Emit a direct negative write after the caller reserved its room.
    ///
    /// # Safety
    ///
    /// The caller must have reserved `SEPARATED + 17` bytes at the cursor and
    /// `value` must lie in `-10^16..0`.
    #[inline(always)]
    unsafe fn write_direct_negative_unchecked<const SEPARATED: bool>(
        &mut self,
        value: i64,
        sep: u8,
    ) {
        let sep_len = usize::from(SEPARATED);
        // SAFETY: the caller reserved the optional separator, the sign and the
        // sixteen bytes `write_u64_direct` may store.
        unsafe {
            let dst = self.ptr.add(sep_len);
            if SEPARATED {
                *self.ptr = sep;
            }
            *dst = b'-';
            let len = write_u64_direct(dst.add(1), value.unsigned_abs());
            self.ptr = dst.add(len + 1);
        }
    }

    /// Grow fallback for [`VecSink::write_direct_negative_sep`], kept out of
    /// line so the hot path needs no call frame.
    #[cold]
    #[inline(never)]
    fn write_direct_negative_sep_grow(&mut self, value: i64, sep: u8) {
        let sep_len = usize::from(sep != 0);
        self.grow(17 + sep_len);
        // SAFETY: `grow` reserved room for the separator, sign and digits.
        unsafe {
            let dst = self.ptr.add(sep_len);
            if sep_len != 0 {
                *self.ptr = sep;
            }
            *dst = b'-';
            let len = write_u64_direct(dst.add(1), value.unsigned_abs());
            self.ptr = dst.add(len + 1);
        }
    }

    /// Write a negative value of magnitude at least 10^16 directly.
    #[cold]
    #[inline(never)]
    fn write_direct_negative_wide_sep(&mut self, value: i64, sep: u8) {
        let sep_len = usize::from(sep != 0);
        if self.remaining() < 21 + sep_len {
            self.write_direct_negative_wide_sep_grow(value, sep);
            return;
        }
        // SAFETY: the reservation covers the separator, sign and twenty
        // bytes the wide formatter may store.
        unsafe { self.write_direct_negative_wide_unchecked(value, sep) };
    }

    /// Emit a wide negative write after the caller reserved its room.
    ///
    /// # Safety
    ///
    /// The caller must have reserved room for `sep` (when nonzero), the sign
    /// and the twenty bytes `write_u64_direct_wide` may store.
    #[inline(always)]
    unsafe fn write_direct_negative_wide_unchecked(&mut self, value: i64, sep: u8) {
        // SAFETY: the caller reserved room for the separator, sign and digits.
        unsafe {
            let dst = self.ptr.add(usize::from(sep != 0));
            if sep != 0 {
                *self.ptr = sep;
            }
            *dst = b'-';
            let len = write_u64_direct_wide(dst.add(1), value.unsigned_abs());
            self.ptr = dst.add(len + 1);
        }
    }

    /// Grow fallback for [`VecSink::write_direct_negative_wide_sep`].
    #[cold]
    #[inline(never)]
    fn write_direct_negative_wide_sep_grow(&mut self, value: i64, sep: u8) {
        self.grow(21 + usize::from(sep != 0));
        // SAFETY: `grow` reserved room for the separator, sign and digits.
        unsafe { self.write_direct_negative_wide_unchecked(value, sep) };
    }

    /// Format a negative `i64` through the uncached path. Kept out of line so
    /// the memoized non-negative arms stay small in the writer loops.
    #[inline(never)]
    fn write_i64_uncached(&mut self, value: i64) {
        self.write_i64_uncached_sep::<false>(value, 0);
    }

    /// [`VecSink::write_i64_uncached`] with `sep` written in front of the
    /// digits.
    #[inline(never)]
    fn write_i64_uncached_separated(&mut self, value: i64, sep: u8) {
        self.write_i64_uncached_sep::<true>(value, sep);
    }

    /// Shared body of the two negative-integer entry points.
    #[inline(always)]
    fn write_i64_uncached_sep<const SEPARATED: bool>(&mut self, value: i64, sep: u8) {
        if value > -10_000_000_000_000_000 {
            self.write_direct_negative_sep::<SEPARATED>(value, sep);
        } else {
            self.write_direct_negative_wide_sep(value, sep);
        }
    }

    /// Write a signed integer: non-negative values share the unsigned memo,
    /// negative values format through the uncached path.
    #[inline(always)]
    fn write_i64_sep(&mut self, value: i64, sep: u8) {
        if value >= 0 {
            self.write_u64_sep(value.cast_unsigned(), sep);
        } else {
            self.write_i64_negative(value, sep);
        }
    }

    /// Write `value` without a leading separator.
    #[inline(always)]
    fn write_i64(&mut self, value: i64) {
        self.write_i64_sep(value, 0);
    }

    /// Write `sep` followed by `value`.
    #[inline(always)]
    fn write_i64_separated(&mut self, sep: u8, value: i64) {
        self.write_i64_sep(value, sep);
    }

    #[inline]
    fn remaining(&self) -> usize {
        self.end.addr() - self.ptr.addr()
    }

    /// Sync the written prefix into `buf.len()` and grow the allocation.
    /// Capacities below 512 KiB grow eight times to cut the realloc copies
    /// medium documents pay; larger capacities grow four times to bound the
    /// final allocation overshoot.
    #[cold]
    fn grow(&mut self, additional: usize) {
        const GROW_FACTOR: usize = 4;
        const SMALL_GROW_FACTOR: usize = 8;
        const SMALL_GROW_LIMIT: usize = 512 * 1024;
        let base = self.buf.as_mut_ptr();
        // SAFETY: `ptr` lies inside the allocation and every byte before it
        // was written by the cursor.
        let written = self.ptr.addr() - base.addr();
        // SAFETY: `buf[..written]` is initialized.
        unsafe { self.buf.set_len(written) };
        let target = written.saturating_add(additional);
        let capacity = self.buf.capacity();
        let factor = if capacity < SMALL_GROW_LIMIT {
            SMALL_GROW_FACTOR
        } else {
            GROW_FACTOR
        };
        let new_cap = target.max(capacity.saturating_mul(factor));
        self.buf.reserve_exact(new_cap.saturating_sub(written));
        let base = self.buf.as_mut_ptr();
        // SAFETY: `written` bytes were preserved and `capacity` is the new end.
        unsafe {
            self.ptr = base.add(written);
            self.end = base.add(self.buf.capacity());
        }
    }

    /// Reload the cursor and end pointers after a `Vec` operation moved them.
    #[cold]
    fn reload_cursor(&mut self) {
        let base = self.buf.as_mut_ptr();
        let len = self.buf.len();
        // SAFETY: `[..len]` is initialized and `capacity` bounds the end.
        unsafe {
            self.ptr = base.add(len);
            self.end = base.add(self.buf.capacity());
        }
    }

    /// Commit the cursor as the `Vec` length and reload it after an append
    /// through the `Vec` API.
    #[cold]
    fn write_dirty_append(&mut self, bytes: &[u8]) {
        let base = self.buf.as_mut_ptr();
        // SAFETY: `ptr` lies inside the allocation and every byte before it
        // was written by the cursor.
        let start = self.ptr.addr() - base.addr();
        // SAFETY: `buf[..start]` is initialized.
        unsafe { self.buf.set_len(start) };
        write_escaped_append(&mut self.buf, bytes);
        // Keep slack for the colon and a following container opener or short
        // literal so `push_after_key` / `extend_after_key` stay sound after
        // the overflow fallback.
        self.buf.reserve(8 + KEY_VALUE_SLACK);
        self.reload_cursor();
    }

    /// Route a dirty string to the compact short-suffix writer or the general
    /// path.
    #[inline(always)]
    fn write_dirty_dispatch(&mut self, bytes: &[u8], prefix: usize) {
        let len = bytes.len();
        if len <= ESCAPE_DIRECT_MAX && len - prefix <= SIMD_CLEAN_MIN {
            self.write_dirty_short(bytes, prefix);
        } else {
            self.write_dirty(bytes, prefix);
        }
    }

    /// Escape a dirty string whose suffix after `prefix` is shorter than one
    /// SWAR word and whose length fits the direct worst-case reservation.
    /// The scan already wrote the opening quote and clean prefix at the
    /// cursor, so only growth needs to rewrite them.
    #[cold]
    fn write_dirty_short(&mut self, bytes: &[u8], prefix: usize) {
        let len = bytes.len();
        // The extra 8 bytes cover the full-word stores of `escape_byte`.
        let need = prefix + (len - prefix) * 6 + 2 + 8 + KEY_VALUE_SLACK;
        let p = self.ptr;
        if self.end.addr() - p.addr() < need {
            self.write_dirty_short_grow(bytes, prefix, need);
            return;
        }
        // SAFETY: the cursor has room for the worst-case `need` bytes, and
        // the opening quote plus clean prefix written by the failed scan are
        // still at `p`.
        unsafe {
            let w = escape_short_suffix(p.add(1 + prefix), bytes, prefix);
            *w = b'"';
            self.ptr = w.add(1);
        }
    }

    /// Grow fallback for [`Self::write_dirty_short`], kept out of line so the fast
    /// path does not preserve locals across a grow call.
    #[cold]
    #[inline(never)]
    fn write_dirty_short_grow(&mut self, bytes: &[u8], prefix: usize, need: usize) {
        self.grow(need);
        let p = self.ptr;
        // SAFETY: the grown allocation has room for `need` bytes; the scan's
        // speculative quote and clean prefix were lost when growth moved the
        // allocation.
        unsafe {
            *p = b'"';
            if prefix != 0 {
                copy_bytes(p.add(1), &bytes[..prefix]);
            }
            let w = escape_short_suffix(p.add(1 + prefix), bytes, prefix);
            *w = b'"';
            self.ptr = w.add(1);
        }
    }

    /// Escape a dirty string that needs the exact-size reservation or the
    /// SWAR tail path. The opening quote and `prefix` clean bytes were already
    /// speculatively written at the cursor by the caller.
    #[cold]
    fn write_dirty(&mut self, bytes: &[u8], prefix: usize) {
        let len = bytes.len();
        // The extra 8 bytes cover the full-word stores of `escape_byte`.
        let need = if len <= ESCAPE_DIRECT_MAX {
            prefix + (len - prefix) * 6 + 2 + 8 + KEY_VALUE_SLACK
        } else {
            // Long dirty strings size the exact remaining output. A string
            // whose escaped length would overflow falls back to the append
            // path.
            let Some(need) = escaped_len(&bytes[prefix..])
                .and_then(|n| n.checked_add(prefix))
                .and_then(|n| n.checked_add(8 + KEY_VALUE_SLACK))
            else {
                self.write_dirty_append(bytes);
                return;
            };
            need
        };
        let mut p = self.ptr;
        if self.end.addr() - p.addr() < need {
            self.grow(need);
            p = self.ptr;
            // SAFETY: the scan's speculative quote and clean prefix were lost
            // when growth moved the allocation; write them again.
            unsafe {
                *p = b'"';
                if prefix != 0 {
                    copy_bytes(p.add(1), &bytes[..prefix]);
                }
            }
        }
        // SAFETY: the cursor has room for the worst-case `need` bytes.
        unsafe {
            // The scan stopped at a dirty suffix: suffixes shorter than one
            // SIMD chunk after the first flagged byte escape faster
            // byte-wise than through a SIMD pre-scan.
            let start = p.add(1 + prefix);
            let w = if len - prefix <= SIMD_CLEAN_MIN {
                escape_short_suffix(start, bytes, prefix)
            } else {
                escape_tail(start, bytes, prefix, self.clean)
            };
            *w = b'"';
            self.ptr = w.add(1);
        }
    }

    #[inline]
    fn push(&mut self, byte: u8) {
        if self.ptr == self.end {
            self.grow(1);
        }
        // SAFETY: `ptr` has room for one byte after the check above.
        unsafe {
            *self.ptr = byte;
            self.ptr = self.ptr.add(1);
        }
    }

    #[inline]
    fn extend(&mut self, bytes: &[u8]) {
        let len = bytes.len();
        if self.remaining() < len {
            self.grow(len);
        }
        // SAFETY: the check above guarantees room for `bytes.len()` bytes,
        // and `bytes` cannot overlap the buffer's allocation.
        unsafe {
            copy_bytes(self.ptr, bytes);
            self.ptr = self.ptr.add(len);
        }
    }

    /// `bytes` comes from `zmij::Buffer::format_finite`, whose output fits the
    /// 24-byte buffer.
    #[inline]
    fn extend_float(&mut self, bytes: &[u8]) {
        let len = bytes.len();
        debug_assert!(len <= 24);
        if self.remaining() < len {
            self.grow(len);
        }
        // SAFETY: the check above guarantees room for `bytes.len()` bytes,
        // `bytes` cannot overlap the allocation, and `len <= 24`.
        unsafe {
            copy_bytes_up_to_24(self.ptr, bytes);
            self.ptr = self.ptr.add(len);
        }
    }

    /// [`VecSink::extend_float`] using the slack reserved by a key write.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn extend_float_after_key(&mut self, bytes: &[u8]) {
        let len = bytes.len();
        debug_assert!(len <= 24);
        // SAFETY: the key write leaves `KEY_VALUE_SLACK` bytes and `bytes`
        // cannot overlap the allocation.
        unsafe {
            copy_bytes_up_to_24(self.ptr, bytes);
            self.ptr = self.ptr.add(len);
        }
    }

    #[inline]
    fn extend_separated(&mut self, sep: u8, bytes: &[u8]) {
        let len = bytes.len() + 1;
        if self.remaining() < len {
            self.grow(len);
        }
        // SAFETY: the check above guarantees room for the separator and
        // `bytes.len()` bytes, and `bytes` cannot overlap the allocation.
        unsafe {
            *self.ptr = sep;
            copy_bytes(self.ptr.add(1), bytes);
            self.ptr = self.ptr.add(len);
        }
    }

    #[inline]
    fn push_separated(&mut self, sep: u8, byte: u8) {
        if self.remaining() < 2 {
            self.grow(2);
        }
        // SAFETY: the check above guarantees room for both bytes.
        unsafe {
            *self.ptr = sep;
            *self.ptr.add(1) = byte;
            self.ptr = self.ptr.add(2);
        }
    }

    #[inline]
    fn extend_separated_closed(&mut self, sep: u8, bytes: &[u8], close: u8) {
        let len = bytes.len() + 2;
        if self.remaining() < len {
            self.grow(len);
        }
        // SAFETY: the check above guarantees room for the separator, `bytes`
        // and the closing byte, and `bytes` cannot overlap the allocation.
        unsafe {
            *self.ptr = sep;
            copy_bytes(self.ptr.add(1), bytes);
            *self.ptr.add(len - 1) = close;
            self.ptr = self.ptr.add(len);
        }
    }

    #[inline]
    fn extend_separated_opened(&mut self, sep: u8, open: u8, bytes: &[u8]) {
        let len = bytes.len() + 2;
        if self.remaining() < len {
            self.grow(len);
        }
        // SAFETY: the check above guarantees room for the separator, the
        // opening byte and `bytes`, and `bytes` cannot overlap the allocation.
        unsafe {
            *self.ptr = sep;
            *self.ptr.add(1) = open;
            copy_bytes(self.ptr.add(2), bytes);
            self.ptr = self.ptr.add(len);
        }
    }

    #[inline]
    fn extend_separated_pair(
        &mut self,
        sep: u8,
        open: u8,
        first: &[u8],
        sep2: u8,
        second: &[u8],
        close: u8,
    ) {
        let len = first.len() + second.len() + 4;
        if self.remaining() < len {
            self.grow(len);
        }
        debug_assert!(first.len() <= 24 && second.len() <= 24);
        // SAFETY: the check above guarantees room for the four separators and
        // both slices, which cannot overlap the allocation; the caller passes
        // formatted finite f64 values, which fit zmij's 24-byte buffer.
        unsafe {
            *self.ptr = sep;
            *self.ptr.add(1) = open;
            copy_bytes_up_to_24(self.ptr.add(2), first);
            *self.ptr.add(2 + first.len()) = sep2;
            copy_bytes_up_to_24(self.ptr.add(3 + first.len()), second);
            *self.ptr.add(len - 1) = close;
            self.ptr = self.ptr.add(len);
        }
    }

    #[inline(always)]
    fn push_after_key(&mut self, byte: u8) {
        // SAFETY: `write_key` / `write_key_separated` reserved `len + 10`
        // (`len + 11` with a leading separator) bytes and advanced by at most
        // `len + 4`, and the dirty path leaves the same slack; at least 7
        // bytes remain for this opening byte.
        unsafe {
            *self.ptr = byte;
            self.ptr = self.ptr.add(1);
        }
    }

    #[inline(always)]
    fn extend_after_key(&mut self, bytes: &[u8]) {
        debug_assert!(bytes.len() <= 5);
        // SAFETY: the key write leaves at least 6 spare bytes after its
        // separator, and `bytes` is one of the short literal spellings.
        unsafe {
            copy_bytes(self.ptr, bytes);
            self.ptr = self.ptr.add(bytes.len());
        }
    }

    /// Write the decimal digits of `value` using the slack a key write left
    /// after its `:` separator. A cached hit writes at most 16 bytes without
    /// a capacity check; misses use the checked memo path.
    #[inline(always)]
    fn write_u64_after_key(&mut self, value: u64) {
        let slot = int_cache_slot(value);
        let len = self.int_cache.lens[slot];
        if len <= INT_CACHE_MAX_LEN
            // SAFETY: non-empty slots always store a key.
            && unsafe { self.int_cache.keys[slot].assume_init() } == value
        {
            let digits = usize::from(len);
            let src = self.int_cache.digits[slot].as_ptr().cast::<u8>();
            // SAFETY: the key write leaves at least `KEY_VALUE_SLACK` bytes
            // and a cached digit slot writes 16 bytes; the bytes past
            // `digits` stay in slack and are overwritten or excluded from
            // the committed length.
            unsafe {
                let head = src.cast::<u64>().read_unaligned();
                let tail = src.add(8).cast::<u64>().read_unaligned();
                self.ptr.cast::<u64>().write_unaligned(head);
                self.ptr.add(8).cast::<u64>().write_unaligned(tail);
                self.ptr = self.ptr.add(digits);
            }
            return;
        }
        if value >= 10_000_000_000_000_000 {
            // SAFETY: the key write leaves `KEY_VALUE_SLACK` bytes and the
            // wide formatter stores at most twenty bytes.
            unsafe {
                let len = write_u64_direct_wide(self.ptr, value);
                self.ptr = self.ptr.add(len);
            }
            return;
        }
        self.write_u64_miss(value);
    }

    /// Write a signed integer using the slack a key write left after its `:`.
    #[inline(always)]
    fn write_i64_after_key(&mut self, value: i64) {
        if value >= 0 {
            self.write_u64_after_key(value.cast_unsigned());
        } else if self.neg_cache.mode == NEG_CACHE_DISABLED {
            self.write_i64_uncached(value);
        } else {
            self.write_i64_negative_after_key(value);
        }
    }

    /// Cached negative-integer write using the slack a key write left after
    /// its `:` separator. Misses fall back to the checked negative writer.
    #[inline(never)]
    fn write_i64_negative_after_key(&mut self, value: i64) {
        let key = value.cast_unsigned();
        let slot = neg_cache_slot(key);
        let len = self.neg_cache.lens[slot];
        if len != 0 && unsafe { self.neg_cache.keys[slot].assume_init() } == key {
            if self.neg_cache.mode == NEG_CACHE_PROBING {
                self.neg_cache.hits += 1;
                self.note_neg_probe();
            }
            let digits = usize::from(len);
            let src = self.neg_cache.digits[slot].as_ptr().cast::<u8>();
            // SAFETY: the key write leaves at least `KEY_VALUE_SLACK` bytes
            // and a cached negative slot writes 16 bytes; bytes past `digits`
            // stay in slack and are overwritten or excluded from the length.
            unsafe {
                let head = src.cast::<u64>().read_unaligned();
                let tail = src.add(8).cast::<u64>().read_unaligned();
                self.ptr.cast::<u64>().write_unaligned(head);
                self.ptr.add(8).cast::<u64>().write_unaligned(tail);
                self.ptr = self.ptr.add(digits);
            }
            return;
        }
        self.write_i64_negative_miss(value, 0, key, slot);
    }

    /// Serde-path unsigned integer using the slack a key write left after its
    /// `:` separator. Small and direct values are written without a capacity
    /// check; adaptive-memo and wide paths keep their checked writers.
    #[cfg(feature = "serde")]
    #[inline(always)]
    #[allow(clippy::cast_possible_truncation)]
    fn write_u64_serde_after_key(&mut self, value: u64) {
        if value < 10_000 {
            // SAFETY: the key write leaves `KEY_VALUE_SLACK` bytes and
            // `write_small_u64` stores up to four bytes.
            unsafe {
                let len = write_small_u64(self.ptr, value as u32);
                self.ptr = self.ptr.add(len);
            }
        } else if self.int_cache.mode == INT_CACHE_DISABLED {
            if value < 10_000_000_000_000_000 {
                // SAFETY: the key write leaves `KEY_VALUE_SLACK` bytes and
                // `write_u64_direct` stores up to sixteen bytes.
                unsafe {
                    let len = write_u64_direct(self.ptr, value);
                    self.ptr = self.ptr.add(len);
                }
            } else {
                // SAFETY: the key write leaves `KEY_VALUE_SLACK` bytes and
                // the wide formatter stores at most twenty bytes.
                unsafe {
                    let len = write_u64_direct_wide(self.ptr, value);
                    self.ptr = self.ptr.add(len);
                }
            }
        } else {
            self.write_u64_serde_sep(value, 0);
        }
    }

    /// Serde-path signed integer using the slack a key write left after its
    /// `:` separator.
    #[cfg(feature = "serde")]
    #[inline(always)]
    #[allow(clippy::cast_possible_truncation)]
    fn write_i64_serde_after_key(&mut self, value: i64) {
        if value >= 0 {
            self.write_u64_serde_after_key(value.cast_unsigned());
        } else if value > -10_000 {
            // SAFETY: the key write leaves `KEY_VALUE_SLACK` bytes; the sign
            // plus four digits fit in five bytes.
            unsafe {
                *self.ptr = b'-';
                let len = write_small_u64(self.ptr.add(1), value.unsigned_abs() as u32);
                self.ptr = self.ptr.add(len + 1);
            }
        } else if value > -10_000_000_000_000_000 {
            // SAFETY: the key write leaves `KEY_VALUE_SLACK` bytes; the sign
            // plus `write_u64_direct` fit in seventeen bytes.
            unsafe {
                *self.ptr = b'-';
                let len = write_u64_direct(self.ptr.add(1), value.unsigned_abs());
                self.ptr = self.ptr.add(len + 1);
            }
        } else {
            self.write_i64_uncached(value);
        }
    }

    /// Write a finite f64 using the slack a key write left after its `:`.
    #[inline(always)]
    fn write_f64_after_key(&mut self, n: f64) {
        if self.float_cache.mode == FLOAT_CACHE_DISABLED {
            let mut buffer = zmij::Buffer::new();
            let bytes = buffer.format_finite(n).as_bytes();
            debug_assert!(bytes.len() <= 24);
            // SAFETY: the key write leaves at least `KEY_VALUE_SLACK` bytes
            // and a finite f64 spelling fits zmij's 24-byte buffer.
            unsafe {
                copy_bytes_up_to_24(self.ptr, bytes);
                self.ptr = self.ptr.add(bytes.len());
            }
            return;
        }
        let bits = n.to_bits();
        let slot = float_cache_slot(bits);
        let len = self.float_cache.lens[slot];
        // SAFETY: non-empty slots always store a key.
        if len != 0 && unsafe { self.float_cache.keys[slot].assume_init() } == bits {
            self.note_float_probe(true);
            let digits = usize::from(len);
            let src = self.float_cache.digits[slot].as_ptr().cast::<u8>();
            // SAFETY: the key write leaves at least `KEY_VALUE_SLACK` bytes
            // and a cached float slot writes 24 bytes.
            unsafe {
                let head = src.cast::<u64>().read_unaligned();
                let mid = src.add(8).cast::<u64>().read_unaligned();
                let tail = src.add(16).cast::<u64>().read_unaligned();
                self.ptr.cast::<u64>().write_unaligned(head);
                self.ptr.add(8).cast::<u64>().write_unaligned(mid);
                self.ptr.add(16).cast::<u64>().write_unaligned(tail);
                self.ptr = self.ptr.add(digits);
            }
            return;
        }
        self.write_f64_cached_miss(n, 0, 0, bits, slot);
    }

    /// Write a quoted string into the slack a key write left after its `:`.
    /// Clean or dirty strings whose worst case fits the slack write directly;
    /// longer strings fall back to the checked string writer.
    #[inline(always)]
    fn write_string_after_key_bytes(&mut self, bytes: &[u8]) -> bool {
        if bytes.len() + 2 <= KEY_VALUE_SLACK + 7 {
            self.write_string_reserved(bytes);
            true
        } else {
            false
        }
    }

    /// Step the cursor back over the byte most recently written to this sink.
    /// The serde serializer calls this only after writing a pre-closed `]`.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn pop_last_written(&mut self) {
        debug_assert!(self.ptr != self.buf.as_mut_ptr());
        // SAFETY: the caller wrote at least one byte since the last grow.
        unsafe {
            self.ptr = self.ptr.sub(1);
        }
    }

    /// Write a quoted, possibly escaped string at the cursor. The caller must
    /// have reserved at least `bytes.len() + 9` free bytes.
    #[inline(always)]
    fn write_string_reserved(&mut self, bytes: &[u8]) {
        let len = bytes.len();
        // SAFETY: the caller reserved room for the clean write and the dirty
        // helper overwrites from the cursor onwards.
        let prefix = unsafe {
            *self.ptr = b'"';
            try_copy_clean(self.ptr.add(1), bytes, self.clean)
        };
        if prefix == CLEAN_STRING {
            // SAFETY: `try_copy_clean` initialized the string bytes; the
            // reserved byte after them holds the closing quote.
            unsafe {
                *self.ptr.add(len + 1) = b'"';
                self.ptr = self.ptr.add(len + 2);
            }
            return;
        }
        self.write_dirty_dispatch(bytes, prefix);
    }

    /// Write `sep` followed by a quoted, possibly escaped string at the
    /// cursor. The caller must have reserved at least `bytes.len() + 10` free
    /// bytes.
    #[inline(always)]
    fn write_string_separated_reserved(&mut self, sep: u8, bytes: &[u8]) {
        let len = bytes.len();
        let p = self.ptr;
        // SAFETY: the reservation covers the separator, the clean string and
        // the tail slack; the dirty helper overwrites from the quote onwards.
        unsafe {
            p.cast::<[u8; 2]>().write_unaligned([sep, b'"']);
            let quote = p.add(1);
            let prefix = try_copy_clean(p.add(2), bytes, self.clean);
            if prefix == CLEAN_STRING {
                *quote.add(len + 1) = b'"';
                self.ptr = quote.add(len + 2);
            } else {
                self.ptr = quote;
                self.write_dirty_dispatch(bytes, prefix);
            }
        }
    }

    /// Write an object key and its `:` separator at the cursor. The caller
    /// must have reserved at least `bytes.len() + 10` free bytes.
    #[inline(always)]
    fn write_key_reserved(&mut self, bytes: &[u8]) {
        let len = bytes.len();
        // SAFETY: the caller reserved room for the clean write below; the
        // dirty helper overwrites from the cursor and leaves enough slack for
        // the `:` separator.
        let prefix = unsafe {
            *self.ptr = b'"';
            try_copy_clean(self.ptr.add(1), bytes, self.clean)
        };
        if prefix == CLEAN_STRING {
            // SAFETY: `try_copy_clean` initialized the key bytes; the reserved
            // bytes after them hold the closing quote and the `:` separator as
            // one unaligned word.
            unsafe {
                self.ptr
                    .add(len + 1)
                    .cast::<[u8; 2]>()
                    .write_unaligned(*b"\":");
                self.ptr = self.ptr.add(len + 3);
            }
            return;
        }
        self.write_dirty_dispatch(bytes, prefix);
        // SAFETY: the dirty writers reserve 8 bytes past the closing quote.
        unsafe {
            *self.ptr = b':';
            self.ptr = self.ptr.add(1);
        }
    }

    /// Write `sep` followed by an object key and its `:` separator at the
    /// cursor. The caller must have reserved at least `bytes.len() + 11` free
    /// bytes.
    #[inline(always)]
    fn write_key_separated_reserved(&mut self, sep: u8, bytes: &[u8]) {
        let len = bytes.len();
        let p = self.ptr;
        // SAFETY: the reservation covers the separator, the clean key and
        // its `:` plus the tail slack; the dirty helper overwrites from the
        // quote onwards and leaves enough slack for the `:`.
        unsafe {
            p.cast::<[u8; 2]>().write_unaligned([sep, b'"']);
            let quote = p.add(1);
            let prefix = try_copy_clean(p.add(2), bytes, self.clean);
            if prefix == CLEAN_STRING {
                // The closing quote and `:` are adjacent in the reserved
                // slack; write both with one unaligned word store.
                quote
                    .add(len + 1)
                    .cast::<[u8; 2]>()
                    .write_unaligned(*b"\":");
                self.ptr = quote.add(len + 3);
            } else {
                self.ptr = quote;
                self.write_dirty_dispatch(bytes, prefix);
                *self.ptr = b':';
                self.ptr = self.ptr.add(1);
            }
        }
    }

    /// Write an opening container byte followed by an object key and its `:`
    /// separator at the cursor. The caller must have reserved at least
    /// `bytes.len() + 11` free bytes.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn write_key_opened_reserved(&mut self, open: u8, bytes: &[u8]) {
        self.write_key_separated_reserved(open, bytes);
    }

    /// Write `sep`, an opening container byte, an object key and its `:`
    /// separator at the cursor. The caller must have reserved at least
    /// `bytes.len() + 12` free bytes.
    #[cfg(feature = "serde")]
    #[inline(always)]
    fn write_key_opens_reserved(&mut self, sep: u8, open: u8, bytes: &[u8]) {
        let len = bytes.len();
        let p = self.ptr;
        // SAFETY: the reservation covers the two prefix bytes, the clean key
        // and its `:` plus the tail slack; the dirty helper overwrites from
        // the quote onwards and leaves enough slack for the `:`.
        unsafe {
            p.cast::<[u8; 2]>().write_unaligned([sep, open]);
            *p.add(2) = b'"';
            let quote = p.add(2);
            let prefix = try_copy_clean(p.add(3), bytes, self.clean);
            if prefix == CLEAN_STRING {
                quote
                    .add(len + 1)
                    .cast::<[u8; 2]>()
                    .write_unaligned(*b"\":");
                self.ptr = quote.add(len + 3);
            } else {
                self.ptr = quote;
                self.write_dirty_dispatch(bytes, prefix);
                *self.ptr = b':';
                self.ptr = self.ptr.add(1);
            }
        }
    }

    pub(crate) fn into_vec(mut self) -> Vec<u8> {
        let base = self.buf.as_mut_ptr();
        // SAFETY: every byte up to `ptr` was written by the cursor.
        let len = self.ptr.addr() - base.addr();
        // SAFETY: `buf[..len]` is initialized.
        unsafe { self.buf.set_len(len) };
        self.buf
    }
}

impl Sink for VecSink {
    #[inline]
    fn push(&mut self, byte: u8) {
        Self::push(self, byte);
    }

    #[inline]
    fn extend(&mut self, bytes: &[u8]) {
        Self::extend(self, bytes);
    }

    #[inline]
    fn extend_separated(&mut self, sep: u8, bytes: &[u8]) {
        Self::extend_separated(self, sep, bytes);
    }

    #[inline]
    fn push_separated(&mut self, sep: u8, byte: u8) {
        Self::push_separated(self, sep, byte);
    }

    #[inline]
    fn extend_separated_closed(&mut self, sep: u8, bytes: &[u8], close: u8) {
        Self::extend_separated_closed(self, sep, bytes, close);
    }

    #[inline]
    fn extend_separated_opened(&mut self, sep: u8, open: u8, bytes: &[u8]) {
        Self::extend_separated_opened(self, sep, open, bytes);
    }

    #[inline]
    fn extend_separated_pair(
        &mut self,
        sep: u8,
        open: u8,
        first: &[u8],
        sep2: u8,
        second: &[u8],
        close: u8,
    ) {
        Self::extend_separated_pair(self, sep, open, first, sep2, second, close);
    }

    #[inline]
    fn push_after_key(&mut self, byte: u8) {
        Self::push_after_key(self, byte);
    }

    #[inline]
    fn extend_after_key(&mut self, bytes: &[u8]) {
        Self::extend_after_key(self, bytes);
    }

    #[inline(always)]
    fn extend_i64_after_key(&mut self, value: i64) {
        Self::write_i64_after_key(self, value);
    }

    #[inline(always)]
    fn extend_u64_after_key(&mut self, value: u64) {
        Self::write_u64_after_key(self, value);
    }

    #[inline(always)]
    fn extend_f64_dom_after_key(&mut self, n: f64) {
        Self::write_f64_after_key(self, n);
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn extend_float_after_key(&mut self, bytes: &[u8]) {
        Self::extend_float_after_key(self, bytes);
    }

    #[inline(always)]
    fn write_string_after_key(&mut self, bytes: &[u8]) -> bool {
        Self::write_string_after_key_bytes(self, bytes)
    }

    #[inline]
    fn extend_float(&mut self, bytes: &[u8]) {
        Self::extend_float(self, bytes);
    }

    #[inline]
    fn extend_f64_dom(&mut self, n: f64, sep: u8, close: u8) {
        if self.float_cache.mode == FLOAT_CACHE_DISABLED {
            let mut buffer = zmij::Buffer::new();
            let bytes = buffer.format_finite(n).as_bytes();
            if close != 0 {
                self.extend_separated_closed(sep, bytes, close);
            } else if sep != 0 {
                self.extend_separated(sep, bytes);
            } else {
                self.extend_float(bytes);
            }
        } else if close != 0 {
            self.write_f64_cached::<true, true>(n, sep, close);
        } else if sep != 0 {
            self.write_f64_cached::<true, false>(n, sep, 0);
        } else {
            self.write_f64_cached::<false, false>(n, 0, 0);
        }
    }

    #[inline(always)]
    fn extend_i64(&mut self, value: i64) {
        self.write_i64(value);
    }

    #[inline(always)]
    fn extend_i64_separated(&mut self, sep: u8, value: i64) {
        self.write_i64_separated(sep, value);
    }

    #[inline(always)]
    fn extend_u64(&mut self, value: u64) {
        self.write_u64(value);
    }

    #[inline(always)]
    fn extend_u64_separated(&mut self, sep: u8, value: u64) {
        self.write_u64_separated(sep, value);
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn extend_i64_serde(&mut self, value: i64) {
        self.write_i64_serde_sep(value, 0);
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn extend_i64_serde_separated(&mut self, sep: u8, value: i64) {
        self.write_i64_serde_sep(value, sep);
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn extend_u64_serde(&mut self, value: u64) {
        self.write_u64_serde_sep(value, 0);
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn extend_u64_serde_separated(&mut self, sep: u8, value: u64) {
        self.write_u64_serde_sep(value, sep);
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn extend_i64_serde_after_key(&mut self, value: i64) {
        self.write_i64_serde_after_key(value);
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn extend_u64_serde_after_key(&mut self, value: u64) {
        self.write_u64_serde_after_key(value);
    }

    #[inline(always)]
    fn write_string(&mut self, bytes: &[u8]) -> bool {
        // Quote, clean form and the padded tail word the short-string scan
        // may store after the quote.
        let need = bytes.len() + 9;
        if self.remaining() < need {
            self.grow(need);
        }
        self.write_string_reserved(bytes);
        true
    }

    #[inline(always)]
    fn write_string_separated(&mut self, sep: u8, bytes: &[u8]) -> bool {
        // `sep` plus the quoted string and its padded tail word.
        let need = bytes.len() + 10;
        if self.remaining() < need {
            self.grow(need);
        }
        self.write_string_separated_reserved(sep, bytes);
        true
    }

    #[inline(always)]
    fn write_key(&mut self, bytes: &[u8]) -> bool {
        let len = bytes.len();
        // Clean key, closing quote and `:` plus one padded tail word and the
        // value slack reserved for a following scalar.
        let need = len + 10 + KEY_VALUE_SLACK;
        if self.remaining() < need {
            self.grow(need);
        }
        Self::write_key_reserved(self, bytes);
        true
    }

    #[inline(always)]
    fn write_key_separated(&mut self, sep: u8, bytes: &[u8]) -> bool {
        let len = bytes.len();
        // `sep` in front of the clean key, closing quote and `:` plus one
        // padded tail word and the value slack reserved for a following
        // scalar.
        let need = len + 11 + KEY_VALUE_SLACK;
        if self.remaining() < need {
            self.grow(need);
        }
        self.write_key_separated_reserved(sep, bytes);
        true
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn write_key_opened(&mut self, open: u8, bytes: &[u8]) -> bool {
        let len = bytes.len();
        // `open` in front of the clean key, closing quote and `:` plus one
        // padded tail word and the value slack reserved for a following
        // scalar.
        let need = len + 11 + KEY_VALUE_SLACK;
        if self.remaining() < need {
            self.grow(need);
        }
        Self::write_key_opened_reserved(self, open, bytes);
        true
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn write_key_opens(&mut self, sep: u8, open: u8, bytes: &[u8]) -> bool {
        let len = bytes.len();
        // `sep` and `open` in front of the clean key, closing quote and `:`
        // plus one padded tail word and the value slack reserved for a
        // following scalar.
        let need = len + 12 + KEY_VALUE_SLACK;
        if self.remaining() < need {
            self.grow(need);
        }
        Self::write_key_opens_reserved(self, sep, open, bytes);
        true
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    fn pop_last_written(&mut self) {
        VecSink::pop_last_written(self);
    }
}

/// Minimal sink for the overflow fallback of [`VecSink::write_dirty_append`],
/// which already holds a committed `Vec`.
impl Sink for Vec<u8> {
    fn push(&mut self, byte: u8) {
        Vec::push(self, byte);
    }

    fn extend(&mut self, bytes: &[u8]) {
        Vec::extend_from_slice(self, bytes);
    }

    fn extend_separated(&mut self, sep: u8, bytes: &[u8]) {
        Vec::push(self, sep);
        Vec::extend_from_slice(self, bytes);
    }

    #[cfg(feature = "serde")]
    fn pop_last_written(&mut self) {
        Vec::pop(self);
    }
}

impl<S: Sink + ?Sized> Sink for &mut S {
    #[inline]
    fn push(&mut self, byte: u8) {
        (**self).push(byte);
    }

    #[inline]
    fn extend(&mut self, bytes: &[u8]) {
        (**self).extend(bytes);
    }

    #[inline]
    fn extend_separated(&mut self, sep: u8, bytes: &[u8]) {
        (**self).extend_separated(sep, bytes);
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn extend_prefixed(&mut self, sep: u8, bytes: &[u8]) {
        (**self).extend_prefixed(sep, bytes);
    }

    #[inline]
    fn push_separated(&mut self, sep: u8, byte: u8) {
        (**self).push_separated(sep, byte);
    }

    #[inline]
    fn extend_separated_closed(&mut self, sep: u8, bytes: &[u8], close: u8) {
        (**self).extend_separated_closed(sep, bytes, close);
    }

    #[inline]
    fn extend_separated_opened(&mut self, sep: u8, open: u8, bytes: &[u8]) {
        (**self).extend_separated_opened(sep, open, bytes);
    }

    #[inline]
    fn extend_separated_pair(
        &mut self,
        sep: u8,
        open: u8,
        first: &[u8],
        sep2: u8,
        second: &[u8],
        close: u8,
    ) {
        (**self).extend_separated_pair(sep, open, first, sep2, second, close);
    }

    #[inline]
    fn push_after_key(&mut self, byte: u8) {
        (**self).push_after_key(byte);
    }

    #[inline]
    fn extend_after_key(&mut self, bytes: &[u8]) {
        (**self).extend_after_key(bytes);
    }

    #[inline]
    fn extend_i64_after_key(&mut self, value: i64) {
        (**self).extend_i64_after_key(value);
    }

    #[inline]
    fn extend_u64_after_key(&mut self, value: u64) {
        (**self).extend_u64_after_key(value);
    }

    #[inline]
    fn extend_f64_dom_after_key(&mut self, n: f64) {
        (**self).extend_f64_dom_after_key(n);
    }

    #[inline]
    fn write_string_after_key(&mut self, bytes: &[u8]) -> bool {
        (**self).write_string_after_key(bytes)
    }

    #[inline]
    fn extend_float(&mut self, bytes: &[u8]) {
        (**self).extend_float(bytes);
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn extend_float_after_key(&mut self, bytes: &[u8]) {
        (**self).extend_float_after_key(bytes);
    }

    #[inline]
    fn extend_f64_dom(&mut self, n: f64, sep: u8, close: u8) {
        (**self).extend_f64_dom(n, sep, close);
    }

    #[inline]
    fn extend_i64(&mut self, value: i64) {
        (**self).extend_i64(value);
    }

    #[inline]
    fn extend_i64_separated(&mut self, sep: u8, value: i64) {
        (**self).extend_i64_separated(sep, value);
    }

    #[inline]
    fn extend_u64(&mut self, value: u64) {
        (**self).extend_u64(value);
    }

    #[inline]
    fn extend_u64_separated(&mut self, sep: u8, value: u64) {
        (**self).extend_u64_separated(sep, value);
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn extend_i64_serde(&mut self, value: i64) {
        (**self).extend_i64_serde(value);
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn extend_i64_serde_separated(&mut self, sep: u8, value: i64) {
        (**self).extend_i64_serde_separated(sep, value);
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn extend_u64_serde(&mut self, value: u64) {
        (**self).extend_u64_serde(value);
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn extend_u64_serde_separated(&mut self, sep: u8, value: u64) {
        (**self).extend_u64_serde_separated(sep, value);
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn extend_i64_serde_after_key(&mut self, value: i64) {
        (**self).extend_i64_serde_after_key(value);
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn extend_u64_serde_after_key(&mut self, value: u64) {
        (**self).extend_u64_serde_after_key(value);
    }

    #[inline]
    fn write_string(&mut self, bytes: &[u8]) -> bool {
        (**self).write_string(bytes)
    }

    #[inline]
    fn write_string_separated(&mut self, sep: u8, bytes: &[u8]) -> bool {
        (**self).write_string_separated(sep, bytes)
    }

    #[inline]
    fn write_key(&mut self, bytes: &[u8]) -> bool {
        (**self).write_key(bytes)
    }

    #[inline]
    fn write_key_separated(&mut self, sep: u8, bytes: &[u8]) -> bool {
        (**self).write_key_separated(sep, bytes)
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn write_key_opened(&mut self, open: u8, bytes: &[u8]) -> bool {
        (**self).write_key_opened(open, bytes)
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn write_key_opens(&mut self, sep: u8, open: u8, bytes: &[u8]) -> bool {
        (**self).write_key_opens(sep, open, bytes)
    }

    #[cfg(feature = "serde")]
    #[inline]
    fn pop_last_written(&mut self) {
        (**self).pop_last_written();
    }
}
