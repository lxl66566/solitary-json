//! Insertion-ordered object map storage, insertion, and drop.

use core::{
    fmt,
    hash::Hash,
    ops::{Index, IndexMut},
};

use indexmap::{Equivalent, IndexMap};

use super::{
    entry::{MapEntry, OccupiedEntry, VacantEntry},
    hasher::MapBuildHasher,
    iter::{
        IntoIter, IntoIterRepr, IntoKeys, IntoValues, Iter, IterMut, IterMutRepr, IterRepr, Keys,
        Values, ValuesMut,
    },
    node::{Str, Value},
};

/// Initial capacity of a small map when asked to reserve at least this much.
const INITIAL_SMALL_CAPACITY: usize = 4;

/// Member count up to which [`Map`] stores entries in a linear vector before
/// spilling to a hash-indexed `IndexMap`.
const SMALL_MAP_LIMIT: usize = 9;

/// Smallest capacity for maps spilled from the linear representation while
/// still fitting the first non-small `IndexMap` table (14 usable entries in
/// 16 buckets), avoiding a resize at the 11th member.
const MIN_LARGE_CAPACITY: usize = 14;

/// Capacity a full small object map spills at during parsing, matching common
/// object shapes instead of the 8x growth step that overshoots them. The
/// parser grows a large map after an insertion fills its capacity, so this
/// leaves one spare slot past common shapes to avoid growing a map that ends
/// exactly at its spilled capacity.
const PARSER_SPILL_CAPACITY: usize = 41;

pub(crate) enum MapRepr<'a> {
    Small(Vec<(Str<'a>, Value<'a>)>),
    Large(Box<IndexMap<Str<'a>, Value<'a>, MapBuildHasher>>),
}

impl MapRepr<'_> {
    #[cold]
    fn spill(&mut self, additional: usize) {
        let Self::Small(entries) = core::mem::replace(self, Self::Small(Vec::new())) else {
            unreachable!("spill called on a large map");
        };
        let len = entries.len();
        let capacity = len.saturating_add(additional).max(MIN_LARGE_CAPACITY);
        let mut map = Box::new(IndexMap::with_capacity_and_hasher(capacity, MapBuildHasher));
        let mut entries = core::mem::ManuallyDrop::new(entries);
        let ptr = entries.as_mut_ptr();
        let block_capacity = entries.capacity();
        for i in 0..len {
            // SAFETY: `i < len` and each entry is moved out exactly once; the
            // buffer is freed below without dropping moved entries.
            let (key, value) = unsafe { ptr.add(i).read() };
            // Small-map keys are unique, so inserting into the empty map
            // returns `None`; skipping the returned option avoids an
            // unreachable old-value drop check per entry.
            let (_, previous) = map.insert_full(key, value);
            debug_assert!(previous.is_none());
            core::mem::forget(previous);
        }
        if block_capacity != 0 {
            // SAFETY: every entry was moved out above and the buffer is not
            // used again.
            unsafe { dealloc_slice(ptr, block_capacity) };
        }
        // SAFETY: the replacement above left an empty `Vec` with no allocation
        // in `self`; overwriting it without a drop skips the drop glue for that
        // empty vector.
        unsafe { core::ptr::write(self, Self::Large(map)) };
    }
}

/// Grow a full small map's entry vector to the small-map limit, or to the
/// initial block when no storage is allocated.
#[cold]
#[inline(never)]
fn grow_small_entries(entries: &mut Vec<(Str<'_>, Value<'_>)>) {
    let target = if entries.capacity() == 0 {
        INITIAL_SMALL_CAPACITY
    } else {
        SMALL_MAP_LIMIT
    };
    entries.reserve_exact(target - entries.len());
}

/// Byte equality that compares short strings from both ends instead of
/// calling `memcmp` for every scanned small-map key.
#[inline]
fn key_bytes_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    let len = a.len();
    if len != b.len() {
        return false;
    }
    if len >= 8 {
        // SAFETY: every load below reads 8 bytes inside a slice of at least 8
        // bytes: the head at 0, the tail at `len - 8`, and the loop blocks
        // while `off + 8 < len`.
        unsafe {
            let ap = a.as_ptr();
            let bp = b.as_ptr();
            if load_u64(ap) != load_u64(bp) {
                return false;
            }
            if load_u64(ap.add(len - 8)) != load_u64(bp.add(len - 8)) {
                return false;
            }
            let mut off = 8;
            while off + 8 < len {
                if load_u64(ap.add(off)) != load_u64(bp.add(off)) {
                    return false;
                }
                off += 8;
            }
        }
        true
    } else if len >= 4 {
        // SAFETY: `len` is 4..8, so both 4-byte loads stay in bounds.
        unsafe {
            let ap = a.as_ptr();
            let bp = b.as_ptr();
            load_u32(ap) == load_u32(bp) && load_u32(ap.add(len - 4)) == load_u32(bp.add(len - 4))
        }
    } else if len >= 2 {
        // SAFETY: `len` is 2..4, so both 2-byte loads stay in bounds.
        unsafe {
            let ap = a.as_ptr();
            let bp = b.as_ptr();
            load_u16(ap) == load_u16(bp) && load_u16(ap.add(len - 2)) == load_u16(bp.add(len - 2))
        }
    } else {
        len == 0 || a[0] == b[0]
    }
}

/// # Safety
/// `ptr` must point to 8 readable bytes.
#[inline]
unsafe fn load_u64(ptr: *const u8) -> u64 {
    // SAFETY: guaranteed by the caller.
    unsafe { core::ptr::read_unaligned(ptr.cast::<u64>()) }
}

/// # Safety
/// `ptr` must point to 4 readable bytes.
#[inline]
unsafe fn load_u32(ptr: *const u8) -> u32 {
    // SAFETY: guaranteed by the caller.
    unsafe { core::ptr::read_unaligned(ptr.cast::<u32>()) }
}

/// # Safety
/// `ptr` must point to 2 readable bytes.
#[inline]
unsafe fn load_u16(ptr: *const u8) -> u16 {
    // SAFETY: guaranteed by the caller.
    unsafe { core::ptr::read_unaligned(ptr.cast::<u16>()) }
}

/// Object map preserving insertion order. Duplicate keys keep the position of
/// the first occurrence and the value of the last. Equality compares member
/// sets and ignores insertion order; insertion order governs iteration and
/// serialization.
///
/// Maps with up to 9 members use a linear vector with no hash table; larger
/// maps spill to a boxed [`IndexMap`] using the crate's zero-sized
/// [`MapBuildHasher`]. Lookup accepts keys borrowing as `str`.
pub struct Map<'a> {
    // `Drop` frees the representation in place, so the field's generated
    // drop glue must not run after it.
    repr: core::mem::ManuallyDrop<MapRepr<'a>>,
}

impl<'a> Map<'a> {
    /// Creates an empty map.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an empty map with capacity for at least `capacity` members.
    ///
    /// Small capacities from the initial four-entry block up to the small-map
    /// limit reserve the whole linear block, so maps that outgrow the initial
    /// block do not reallocate an intermediate vector.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let repr = if capacity <= SMALL_MAP_LIMIT {
            let capacity = if capacity < INITIAL_SMALL_CAPACITY {
                capacity
            } else {
                SMALL_MAP_LIMIT
            };
            MapRepr::Small(Vec::with_capacity(capacity))
        } else {
            MapRepr::Large(Box::new(IndexMap::with_capacity_and_hasher(
                capacity,
                MapBuildHasher,
            )))
        };
        Self {
            repr: core::mem::ManuallyDrop::new(repr),
        }
    }

    /// Returns the number of members in the map.
    #[must_use]
    pub fn len(&self) -> usize {
        match &*self.repr {
            MapRepr::Small(entries) => entries.len(),
            MapRepr::Large(map) => map.len(),
        }
    }

    /// Returns `true` when the map has no members.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the number of members the map can hold without reallocating.
    ///
    /// Small maps report their vector capacity, which is bounded by the
    /// small-map limit.
    #[must_use]
    pub fn capacity(&self) -> usize {
        match &*self.repr {
            MapRepr::Small(entries) => entries.capacity(),
            MapRepr::Large(map) => map.capacity(),
        }
    }

    /// Reserves capacity for at least `additional` more members.
    ///
    /// Small maps cap their vector capacity at the small-map limit: a
    /// reservation that would pass the limit while the map still has room
    /// stays capped, and the next insert beyond the limit spills. Reserving on
    /// a small map holding the limit's members spills immediately, allocating
    /// at least the requested capacity and the minimum large-map capacity.
    ///
    /// Defined on the map so two-phase borrowing works for calls such as
    /// `map.reserve(map.len())`.
    pub fn reserve(&mut self, additional: usize) {
        if additional == 0 {
            return;
        }
        match &mut *self.repr {
            MapRepr::Large(map) => {
                map.reserve(additional);
                return;
            },
            MapRepr::Small(entries) => {
                let len = entries.len();
                if len < SMALL_MAP_LIMIT {
                    let target = len.saturating_add(additional).min(SMALL_MAP_LIMIT);
                    entries.reserve_exact(target - len);
                    return;
                }
            },
        }
        (*self.repr).spill(additional);
    }

    /// Inserts a member, returning the previous value if the key was present.
    ///
    /// Defined on the map so two-phase borrowing works for calls such as
    /// `map.insert(key, Value::U64(map.len() as u64))`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // removes the per-member call in the parser
    pub fn insert(&mut self, key: Str<'a>, value: Value<'a>) -> Option<Value<'a>> {
        let MapRepr::Small(entries) = &mut *self.repr else {
            let MapRepr::Large(map) = &mut *self.repr else {
                unreachable!();
            };
            return map.insert(key, value);
        };
        let key_str = key.as_str();
        for (existing_key, existing_value) in entries.iter_mut() {
            if key_bytes_eq(existing_key.as_str(), key_str) {
                return Some(core::mem::replace(existing_value, value));
            }
        }
        let len = entries.len();
        if len == SMALL_MAP_LIMIT {
            return self.insert_spilled(key, value);
        }
        if len == entries.capacity() {
            grow_small_entries(entries);
        }
        debug_assert!(len < SMALL_MAP_LIMIT && len < entries.capacity());
        // SAFETY: the limit check above keeps the small vector at no more than
        // `SMALL_MAP_LIMIT` entries, and the capacity check leaves space for
        // one entry after `len`; `push` is avoided so the entry moves straight
        // into the vector without a stack temporary for unwind cleanup.
        unsafe {
            let slot = entries.as_mut_ptr().add(len);
            core::ptr::addr_of_mut!((*slot).0).write(key);
            core::ptr::addr_of_mut!((*slot).1).write(value);
            entries.set_len(len + 1);
        }
        None
    }

    /// Inserts a member for a key known to be absent and returns its value
    /// slot.
    #[inline]
    pub(super) fn insert_vacant(&mut self, key: Str<'a>, value: Value<'a>) -> &mut Value<'a> {
        match &mut *self.repr {
            MapRepr::Small(entries) => {
                let len = entries.len();
                if len == SMALL_MAP_LIMIT {
                    let previous = self.insert_spilled(key, value);
                    debug_assert!(previous.is_none());
                    drop(previous);
                    return self.get_index_mut(len).expect("inserted slot exists").1;
                }
                if len == entries.capacity() {
                    grow_small_entries(entries);
                }
                // SAFETY: the capacity check above leaves space at `len`, and
                // the slot is written before the vector length grows.
                unsafe {
                    let slot = entries.as_mut_ptr().add(len);
                    core::ptr::addr_of_mut!((*slot).0).write(key);
                    core::ptr::addr_of_mut!((*slot).1).write(value);
                    entries.set_len(len + 1);
                    &mut (*slot).1
                }
            },
            MapRepr::Large(map) => {
                let (index, previous) = map.insert_full(key, value);
                debug_assert!(previous.is_none());
                drop(previous);
                map.get_index_mut(index).expect("inserted slot exists").1
            },
        }
    }

    /// Parser member insertion with the parser growth policy and one
    /// representation resolution per member. Small parser maps always hold
    /// the full small-map block, so their append path needs no capacity check.
    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps member insertion in the object loop
    pub(crate) fn insert_from_parser(&mut self, key: Str<'a>, value: Value<'a>) {
        match &mut *self.repr {
            MapRepr::Small(entries) => {
                let key_str = key.as_str();
                for (existing_key, existing_value) in entries.iter_mut() {
                    if key_bytes_eq(existing_key.as_str(), key_str) {
                        *existing_value = value;
                        return;
                    }
                }
                let len = entries.len();
                if len == SMALL_MAP_LIMIT {
                    (*self.repr).spill(PARSER_SPILL_CAPACITY - SMALL_MAP_LIMIT);
                    let MapRepr::Large(map) = &mut *self.repr else {
                        unreachable!("spill produced a small map");
                    };
                    let (_, previous) = map.insert_full(key, value);
                    drop(previous);
                    return;
                }
                debug_assert!(len < entries.capacity());
                // SAFETY: parser-created small maps allocate the full
                // small-map block up front and spill before passing the limit,
                // so the slot at `len` is uninitialized and inside the
                // allocation.
                unsafe {
                    let slot = entries.as_mut_ptr().add(len);
                    core::ptr::addr_of_mut!((*slot).0).write(key);
                    core::ptr::addr_of_mut!((*slot).1).write(value);
                    entries.set_len(len + 1);
                }
            },
            MapRepr::Large(map) => {
                let (_, previous) = map.insert_full(key, value);
                drop(previous);
                let len = map.len();
                if len == map.capacity() {
                    grow_full_large_parser_map(map, len);
                }
            },
        }
    }

    /// Insert a parser member whose value is parsed afterwards, returning a
    /// pointer to the reserved value slot. The slot holds [`Value::Null`]
    /// until [`Self::set_parser_slot`] overwrites it.
    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps container member insertion inline
    pub(crate) fn insert_parser_slot(&mut self, key: Str<'a>) -> *mut Value<'a> {
        match &mut *self.repr {
            MapRepr::Small(entries) => {
                if entries.len() == SMALL_MAP_LIMIT {
                    (*self.repr).spill(PARSER_SPILL_CAPACITY - SMALL_MAP_LIMIT);
                    let MapRepr::Large(map) = &mut *self.repr else {
                        unreachable!("spill produced a small map");
                    };
                    let (index, previous) = map.insert_full(key, Value::Null);
                    drop(previous);
                    let (_, slot) = map.get_index_mut(index).expect("inserted slot exists");
                    return core::ptr::from_mut(slot);
                }
                insert_small_entry_slot(entries, key, Value::Null)
            },
            MapRepr::Large(map) => {
                let (index, previous) = map.insert_full(key, Value::Null);
                drop(previous);
                let len = map.len();
                if len == map.capacity() {
                    grow_full_large_parser_map(map, len);
                }
                let (_, slot) = map.get_index_mut(index).expect("inserted slot exists");
                core::ptr::from_mut(slot)
            },
        }
    }

    /// Overwrite the parser placeholder slot `slot`, which held
    /// [`Value::Null`] since [`Self::insert_parser_slot`].
    ///
    /// # Safety
    /// `slot` must come from [`Self::insert_parser_slot`] on this map, and the
    /// map must not have been modified since.
    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps container member delivery inline
    pub(crate) unsafe fn set_parser_slot(slot: *mut Value<'a>, value: Value<'a>) {
        // The placeholder is `Value::Null`, so no drop glue needs to run.
        unsafe { slot.write(value) };
    }

    /// Outlined small-map growth keeps the cold allocation path out of the
    /// hot insert loop.
    #[cold]
    #[inline(never)]
    fn insert_spilled(&mut self, key: Str<'a>, value: Value<'a>) -> Option<Value<'a>> {
        (*self.repr).spill(1);
        match &mut *self.repr {
            MapRepr::Large(map) => map.insert(key, value),
            MapRepr::Small(_) => unreachable!("spill produced a small map"),
        }
    }

    /// Returns the value for `key`, or `None` when absent.
    #[inline]
    pub fn get<Q>(&self, key: &Q) -> Option<&Value<'a>>
    where
        Q: ?Sized + Hash + Equivalent<Str<'a>>,
    {
        match &*self.repr {
            MapRepr::Large(map) => map.get(key),
            MapRepr::Small(entries) => entries
                .iter()
                .find(|(k, _)| key.equivalent(k))
                .map(|(_, v)| v),
        }
    }

    /// Returns a mutable reference to the value for `key`, or `None`.
    #[inline]
    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut Value<'a>>
    where
        Q: ?Sized + Hash + Equivalent<Str<'a>>,
    {
        match &mut *self.repr {
            MapRepr::Large(map) => map.get_mut(key),
            MapRepr::Small(entries) => entries
                .iter_mut()
                .find(|(k, _)| key.equivalent(k))
                .map(|(_, v)| v),
        }
    }

    /// Returns the stored key and value for `key`, or `None` when absent.
    ///
    /// The key preserves the [`Str`] storage used when the member was
    /// inserted.
    #[inline]
    pub fn get_key_value<Q>(&self, key: &Q) -> Option<(&Str<'a>, &Value<'a>)>
    where
        Q: ?Sized + Hash + Equivalent<Str<'a>>,
    {
        match &*self.repr {
            MapRepr::Large(map) => map.get_key_value(key),
            MapRepr::Small(entries) => entries
                .iter()
                .find(|(k, _)| key.equivalent(k))
                .map(|(k, v)| (k, v)),
        }
    }

    /// Returns the stored key and a mutable value reference for `key`, or
    /// `None` when absent.
    #[inline]
    pub fn get_key_value_mut<Q>(&mut self, key: &Q) -> Option<(&Str<'a>, &mut Value<'a>)>
    where
        Q: ?Sized + Hash + Equivalent<Str<'a>>,
    {
        match &mut *self.repr {
            MapRepr::Large(map) => map.get_key_value_mut(key),
            MapRepr::Small(entries) => entries
                .iter_mut()
                .find(|(k, _)| key.equivalent(k))
                .map(|(k, v)| (&*k, v)),
        }
    }

    /// Returns `true` when the map contains `key`.
    #[inline]
    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        Q: ?Sized + Hash + Equivalent<Str<'a>>,
    {
        self.get(key).is_some()
    }

    /// Returns the entry at `index` in insertion order, or `None`.
    #[must_use]
    pub fn get_index(&self, index: usize) -> Option<(&Str<'a>, &Value<'a>)> {
        match &*self.repr {
            MapRepr::Small(entries) => entries.get(index).map(|(key, value)| (key, value)),
            MapRepr::Large(map) => map.get_index(index),
        }
    }

    /// Returns a mutable entry at `index` in insertion order, or `None`.
    #[must_use]
    pub fn get_index_mut(&mut self, index: usize) -> Option<(&Str<'a>, &mut Value<'a>)> {
        match &mut *self.repr {
            MapRepr::Small(entries) => entries.get_mut(index).map(|(key, value)| (&*key, value)),
            MapRepr::Large(map) => map.get_index_mut(index),
        }
    }

    pub(crate) fn repr(&self) -> &MapRepr<'a> {
        &self.repr
    }

    /// Moves the representation out without running [`Drop`].
    fn into_repr(self) -> MapRepr<'a> {
        let this = core::mem::ManuallyDrop::new(self);
        // SAFETY: `this` is never accessed or dropped again, so its
        // representation can be moved out directly.
        unsafe {
            core::mem::ManuallyDrop::into_inner(core::ptr::read(core::ptr::addr_of!(this.repr)))
        }
    }

    /// Iterates over members in insertion order.
    #[must_use]
    pub fn iter(&self) -> Iter<'_, 'a> {
        Iter {
            inner: match &*self.repr {
                MapRepr::Small(entries) => IterRepr::Small(entries.iter()),
                MapRepr::Large(map) => IterRepr::Large(map.iter()),
            },
        }
    }

    /// Iterates over mutable members in insertion order.
    #[must_use]
    pub fn iter_mut(&mut self) -> IterMut<'_, 'a> {
        IterMut {
            inner: match &mut *self.repr {
                MapRepr::Small(entries) => IterMutRepr::Small(entries.iter_mut()),
                MapRepr::Large(map) => IterMutRepr::Large(map.iter_mut()),
            },
        }
    }

    /// Iterates over keys in insertion order.
    #[must_use]
    pub fn keys(&self) -> Keys<'_, 'a> {
        Keys(self.iter())
    }

    /// Iterates over values in insertion order.
    #[must_use]
    pub fn values(&self) -> Values<'_, 'a> {
        Values(self.iter())
    }

    /// Iterates over mutable values in insertion order.
    #[must_use]
    pub fn values_mut(&mut self) -> ValuesMut<'_, 'a> {
        ValuesMut(self.iter_mut())
    }

    /// Consumes the map, yielding its keys in insertion order.
    #[must_use]
    pub fn into_keys(self) -> IntoKeys<'a> {
        IntoKeys(self.into_iter())
    }

    /// Consumes the map, yielding its values in insertion order.
    #[must_use]
    pub fn into_values(self) -> IntoValues<'a> {
        IntoValues(self.into_iter())
    }

    /// Consumes the map, returning its entries as a boxed slice.
    #[must_use]
    pub fn into_boxed_slice(self) -> Box<indexmap::map::Slice<Str<'a>, Value<'a>>> {
        match self.into_repr() {
            MapRepr::Large(map) => (*map).into_boxed_slice(),
            MapRepr::Small(entries) => {
                let mut map = IndexMap::with_capacity_and_hasher(entries.len(), MapBuildHasher);
                for (key, value) in entries {
                    map.insert(key, value);
                }
                map.into_boxed_slice()
            },
        }
    }

    /// Removes `key`, preserving the insertion order of remaining members,
    /// and returns its value.
    ///
    /// Shifts the members that followed `key` in both representations. Large
    /// maps stay in the hash-indexed representation and keep their capacity.
    /// Returns `None` when `key` is absent.
    pub fn shift_remove<Q>(&mut self, key: &Q) -> Option<Value<'a>>
    where
        Q: ?Sized + Hash + Equivalent<Str<'a>>,
    {
        match &mut *self.repr {
            MapRepr::Large(map) => map.shift_remove(key),
            MapRepr::Small(entries) => {
                let index = entries.iter().position(|(k, _)| key.equivalent(k))?;
                Some(entries.remove(index).1)
            },
        }
    }

    /// Removes `key` by swapping it with the last member, and returns its
    /// value.
    ///
    /// The last member moves into the removed position, changing its insertion
    /// position. Returns `None` when `key` is absent.
    pub fn swap_remove<Q>(&mut self, key: &Q) -> Option<Value<'a>>
    where
        Q: ?Sized + Hash + Equivalent<Str<'a>>,
    {
        match &mut *self.repr {
            MapRepr::Large(map) => map.swap_remove(key),
            MapRepr::Small(entries) => {
                let index = entries.iter().position(|(k, _)| key.equivalent(k))?;
                Some(entries.swap_remove(index).1)
            },
        }
    }

    /// Retains only the members for which `keep` returns `true`, preserving
    /// insertion order.
    ///
    /// Values are passed mutably. Large maps stay in the hash-indexed
    /// representation and keep their capacity. If `keep` panics, the map
    /// remains usable.
    pub fn retain<F>(&mut self, mut keep: F)
    where
        F: FnMut(&Str<'a>, &mut Value<'a>) -> bool,
    {
        self.retain_mut(|key, value| keep(key, value));
    }

    /// Retains only the members for which `keep` returns `true`, allowing
    /// mutation of visited values.
    ///
    /// Visits members in insertion order. Removed members preserve the order
    /// of the remaining members, and the map keeps its representation and
    /// capacity. If `keep` panics, the map remains usable.
    pub fn retain_mut<F>(&mut self, mut keep: F)
    where
        F: FnMut(&Str<'a>, &mut Value<'a>) -> bool,
    {
        match &mut *self.repr {
            MapRepr::Small(entries) => entries.retain_mut(|(key, value)| keep(key, value)),
            MapRepr::Large(map) => retain_large(map, keep),
        }
    }

    /// Sorts members by key in place, preserving values and key storage.
    ///
    /// Uses a stable sort over [`Str`] byte order and keeps the map's
    /// representation and capacity. Large maps rebuild their hash index.
    pub fn sort_keys(&mut self) {
        match &mut *self.repr {
            MapRepr::Small(entries) => entries.sort_by(|(a, _), (b, _)| a.cmp(b)),
            MapRepr::Large(map) => map.sort_keys(),
        }
    }

    /// Returns the entry for `key` for insertion or in-place modification.
    ///
    /// Lookup matches key content. Occupied entries keep the stored key
    /// storage and insertion position; vacant entries insert at the end
    /// through [`VacantEntry::insert`].
    pub fn entry(&mut self, key: Str<'a>) -> MapEntry<'_, 'a> {
        let index = match &*self.repr {
            MapRepr::Small(entries) => entries
                .iter()
                .position(|(existing, _)| key_bytes_eq(existing.as_str(), key.as_str())),
            MapRepr::Large(map) => map.get_index_of(&key),
        };
        match index {
            Some(index) => {
                let (key, value) = self.get_index_mut(index).expect("occupied entry index");
                MapEntry::Occupied(OccupiedEntry { key, value })
            },
            None => MapEntry::Vacant(VacantEntry { map: self, key }),
        }
    }
}

/// Grow a parser large map that became full at `len`. Outlined so the object
/// member loop keeps only the capacity check after its insertion.
#[inline(never)]
fn grow_full_large_parser_map<'a>(
    map: &mut IndexMap<Str<'a>, Value<'a>, MapBuildHasher>,
    len: usize,
) {
    let additional = if len >= 1024 {
        len
    } else if len >= 128 {
        len.saturating_mul(15)
    } else {
        len.saturating_mul(7)
    };
    map.reserve(additional);
}

/// Insert a placeholder member into a parser-created small map and return a
/// pointer to its value slot. Duplicate keys replace the stored value; a new
/// key appends without a capacity check because parser small maps hold the
/// full block.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps parser member insertion inline
fn insert_small_entry_slot<'a>(
    entries: &mut Vec<(Str<'a>, Value<'a>)>,
    key: Str<'a>,
    value: Value<'a>,
) -> *mut Value<'a> {
    let key_str = key.as_str();
    for (existing_key, existing_value) in entries.iter_mut() {
        if key_bytes_eq(existing_key.as_str(), key_str) {
            *existing_value = value;
            return core::ptr::from_mut(existing_value);
        }
    }
    let len = entries.len();
    debug_assert!(len < SMALL_MAP_LIMIT && len < entries.capacity());
    // SAFETY: parser-created small maps allocate the full small-map block up
    // front and spill before passing the limit, so the slot at `len` is
    // uninitialized and inside the allocation.
    unsafe {
        let slot = entries.as_mut_ptr().add(len);
        core::ptr::addr_of_mut!((*slot).0).write(key);
        core::ptr::addr_of_mut!((*slot).1).write(value);
        entries.set_len(len + 1);
        core::ptr::addr_of_mut!((*slot).1)
    }
}

impl Drop for Map<'_> {
    fn drop(&mut self) {
        if matches!(&*self.repr, MapRepr::Small(entries) if entries.capacity() == 0) {
            return;
        }
        drop_repr(&mut self.repr);
    }
}

/// Frees a vector buffer without dropping its elements.
///
/// # Safety
/// `T` must be non-zero-sized, `ptr` and `capacity` must come from a live
/// `Vec<T>` allocation that is not used or dropped afterward, and every element
/// that owns storage must already be released.
#[inline]
unsafe fn dealloc_slice<T>(ptr: *mut T, capacity: usize) {
    debug_assert!(capacity != 0);
    // SAFETY: a live `Vec<T>` allocation of `capacity` elements has a valid
    // `Layout::array::<T>`.
    let layout = unsafe { core::alloc::Layout::array::<T>(capacity).unwrap_unchecked() };
    // SAFETY: `ptr` was allocated by the global allocator with `layout`.
    unsafe { std::alloc::dealloc(ptr.cast(), layout) };
}

/// Drops a string key slot in place; the caller frees the containing buffer
/// without dropping its elements.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps key drop checks inline in container loops
fn drop_key_in_place(key: &mut Str<'_>) {
    if let Str::Dynamic(s) = key {
        // SAFETY: the moved-out string is never dropped again.
        drop(unsafe { core::ptr::read(s) });
    }
}

/// Returns `true` when a value slot owns no storage to release.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps the scalar pair slot tests inline
fn is_trivial_slot(slot: &Value<'_>) -> bool {
    matches!(
        slot,
        Value::Null
            | Value::Bool(_)
            | Value::I64(_)
            | Value::U64(_)
            | Value::F64(_)
            | Value::Str(Str::Static(_))
    )
}

/// Frees a two-element scalar array without entering [`drop_array`].
#[inline(always)]
#[allow(clippy::inline_always)] // keeps scalar pair frees in container loops
fn try_drop_scalar_pair(items: &mut Vec<Value<'_>>) -> bool {
    if items.len() != 2 {
        return false;
    }
    let ptr = items.as_mut_ptr();
    // SAFETY: `len == 2`, so both slots are initialized.
    if !unsafe { is_trivial_slot(&*ptr) && is_trivial_slot(&*ptr.add(1)) } {
        return false;
    }
    let capacity = items.capacity();
    // SAFETY: `len == 2` implies an allocated buffer and neither slot owns
    // storage.
    unsafe { dealloc_slice(ptr, capacity) };
    true
}

/// Drops a value slot in place. Scalar and static-string variants need no
/// work; containers with no allocation are skipped. The caller frees the
/// containing buffer without dropping its elements.
///
/// `FAST_PAIR_ARRAYS` enables inline two-element scalar array drops for
/// elements of arrays.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps scalar slot checks inline in container loops
fn drop_slot_in_place<const FAST_PAIR_ARRAYS: bool>(slot: &mut Value<'_>) {
    match slot {
        Value::Null
        | Value::Bool(_)
        | Value::I64(_)
        | Value::U64(_)
        | Value::F64(_)
        | Value::Str(Str::Static(_)) => {},
        Value::Str(Str::Dynamic(s)) => {
            // SAFETY: the moved-out string is never dropped again.
            drop(unsafe { core::ptr::read(s) });
        },
        Value::Array(items) => {
            if (FAST_PAIR_ARRAYS && try_drop_scalar_pair(items)) || items.capacity() == 0 {
                return;
            }
            drop_array(items);
        },
        Value::Object(map) => {
            if matches!(&*map.repr, MapRepr::Small(entries) if entries.capacity() == 0) {
                return;
            }
            drop_repr(&mut map.repr);
        },
    }
}

/// Drops an array's elements in place and frees its buffer.
#[inline(never)]
fn drop_array(items: &mut Vec<Value<'_>>) {
    let ptr = items.as_mut_ptr();
    let len = items.len();
    let capacity = items.capacity();
    if len == 2 {
        // Coordinate pairs and other two-element arrays skip the counted
        // loop.
        // SAFETY: `len == 2` means both slots are initialized and live until
        // the buffer is freed below.
        unsafe {
            drop_slot_in_place::<true>(&mut *ptr);
            drop_slot_in_place::<true>(&mut *ptr.add(1));
            dealloc_slice(ptr, capacity);
        }
        return;
    }
    for i in 0..len {
        // SAFETY: `i < len` and the buffer stays allocated until after the
        // loop.
        drop_slot_in_place::<true>(unsafe { &mut *ptr.add(i) });
    }
    // SAFETY: every element was processed above and the buffer is not used
    // again.
    unsafe { dealloc_slice(ptr, capacity) };
}

/// Drops a map representation's members in place. Small vectors are freed
/// directly; large maps consume their entries through the into-iterator so
/// the hash index is released without per-entry removal.
#[inline(never)]
fn drop_repr(repr: &mut MapRepr<'_>) {
    match repr {
        MapRepr::Small(entries) => {
            let ptr = entries.as_mut_ptr();
            let len = entries.len();
            let capacity = entries.capacity();
            if len == 2 {
                // SAFETY: `len == 2`, so both slots are live until the buffer
                // is freed below.
                unsafe {
                    let (key, value) = &mut *ptr;
                    drop_key_in_place(key);
                    drop_slot_in_place::<false>(value);
                    let (key, value) = &mut *ptr.add(1);
                    drop_key_in_place(key);
                    drop_slot_in_place::<false>(value);
                    dealloc_slice(ptr, capacity);
                }
                return;
            }
            if len == 3 {
                // SAFETY: `len == 3`, so all three slots are live until the
                // buffer is freed below.
                unsafe {
                    for i in 0..3 {
                        let (key, value) = &mut *ptr.add(i);
                        drop_key_in_place(key);
                        drop_slot_in_place::<false>(value);
                    }
                    dealloc_slice(ptr, capacity);
                }
                return;
            }
            for i in 0..len {
                // SAFETY: `i < len` and the buffer stays allocated until after
                // the loop.
                let (key, value) = unsafe { &mut *ptr.add(i) };
                drop_key_in_place(key);
                drop_slot_in_place::<false>(value);
            }
            // SAFETY: every entry was processed above and the buffer is not
            // used again.
            unsafe { dealloc_slice(ptr, capacity) };
        },
        MapRepr::Large(boxed) => drop_large_map(boxed),
    }
}

/// Drops the members of a large map and releases its index map.
#[inline(never)]
fn drop_large_map(boxed: &mut Box<IndexMap<Str<'_>, Value<'_>, MapBuildHasher>>) {
    // SAFETY: the box is moved out and the containing slot is never dropped
    // again by the walk.
    let map = unsafe { core::ptr::read(boxed) };
    // Owned matches let container variants consume their storage without
    // borrowing back into the iterator.
    for (key, value) in *map {
        match key {
            Str::Static(_) => {},
            Str::Dynamic(s) => drop(s),
        }
        match value {
            Value::Null
            | Value::Bool(_)
            | Value::I64(_)
            | Value::U64(_)
            | Value::F64(_)
            | Value::Str(Str::Static(_)) => {},
            Value::Str(Str::Dynamic(s)) => drop(s),
            Value::Array(items) => {
                let mut items = core::mem::ManuallyDrop::new(items);
                if items.capacity() != 0 {
                    drop_array(&mut items);
                }
            },
            Value::Object(map) => {
                let mut repr = core::mem::ManuallyDrop::new(map.into_repr());
                if !matches!(&*repr, MapRepr::Small(entries) if entries.capacity() == 0) {
                    drop_repr(&mut repr);
                }
            },
        }
    }
}

/// Retains large-map members in order and restores a consistent hash index on
/// unwind.
///
/// `IndexMap::retain` skips its index rebuild when `keep` panics, leaving the
/// hash table stale; the drop guard rebuilds the map from the surviving entries
/// on an incomplete retain.
fn retain_large<'a, F>(slot: &mut IndexMap<Str<'a>, Value<'a>, MapBuildHasher>, mut keep: F)
where
    F: FnMut(&Str<'a>, &mut Value<'a>) -> bool,
{
    struct Restore<'m, 'a> {
        slot: &'m mut IndexMap<Str<'a>, Value<'a>, MapBuildHasher>,
        working: Option<IndexMap<Str<'a>, Value<'a>, MapBuildHasher>>,
        completed: bool,
    }

    impl Drop for Restore<'_, '_> {
        fn drop(&mut self) {
            let Some(mut map) = self.working.take() else {
                return;
            };
            if !self.completed {
                let capacity = map.capacity();
                let mut rebuilt = IndexMap::with_capacity_and_hasher(capacity, MapBuildHasher);
                let stale = core::mem::replace(&mut map, IndexMap::with_hasher(MapBuildHasher));
                for (key, value) in stale {
                    rebuilt.insert(key, value);
                }
                map = rebuilt;
            }
            *self.slot = map;
        }
    }

    let working = core::mem::replace(slot, IndexMap::with_hasher(MapBuildHasher));
    let mut restore = Restore {
        slot,
        working: Some(working),
        completed: false,
    };
    restore
        .working
        .as_mut()
        .expect("working map")
        .retain(|key, value| keep(key, value));
    restore.completed = true;
}

impl Default for Map<'_> {
    fn default() -> Self {
        Self {
            repr: core::mem::ManuallyDrop::new(MapRepr::Small(Vec::new())),
        }
    }
}

impl Clone for Map<'_> {
    fn clone(&self) -> Self {
        Self {
            repr: core::mem::ManuallyDrop::new(match &*self.repr {
                MapRepr::Small(entries) => MapRepr::Small(entries.clone()),
                MapRepr::Large(map) => MapRepr::Large(map.clone()),
            }),
        }
    }

    fn clone_from(&mut self, source: &Self) {
        match (&mut *self.repr, &*source.repr) {
            (MapRepr::Small(entries), MapRepr::Small(source_entries)) => {
                entries.clone_from(source_entries);
            },
            (MapRepr::Large(map), MapRepr::Large(source_map)) => {
                (**map).clone_from(source_map);
            },
            _ => *self = source.clone(),
        }
    }
}

impl fmt::Debug for Map<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl PartialEq for Map<'_> {
    fn eq(&self, other: &Self) -> bool {
        if self.len() != other.len() {
            return false;
        }
        match (&*self.repr, &*other.repr) {
            (MapRepr::Large(a), MapRepr::Large(b)) => a == b,
            (MapRepr::Small(a), MapRepr::Small(b)) => a.iter().all(|(key, value)| {
                b.iter()
                    .find(|(other_key, _)| other_key.as_str() == key.as_str())
                    .is_some_and(|(_, other_value)| other_value == value)
            }),
            (MapRepr::Small(a), MapRepr::Large(b)) => a
                .iter()
                .all(|(key, value)| b.get(key).is_some_and(|other| other == value)),
            (MapRepr::Large(a), MapRepr::Small(b)) => b
                .iter()
                .all(|(key, value)| a.get(key).is_some_and(|other| other == value)),
        }
    }
}

impl<'a> FromIterator<(Str<'a>, Value<'a>)> for Map<'a> {
    fn from_iter<I: IntoIterator<Item = (Str<'a>, Value<'a>)>>(iterable: I) -> Self {
        let iter = iterable.into_iter();
        let (lower, _) = iter.size_hint();
        let mut map = Self::with_capacity(lower);
        for (key, value) in iter {
            map.insert(key, value);
        }
        map
    }
}

impl<'a, const N: usize> From<[(Str<'a>, Value<'a>); N]> for Map<'a> {
    fn from(entries: [(Str<'a>, Value<'a>); N]) -> Self {
        Self::from_iter(entries)
    }
}

impl<'a> Extend<(Str<'a>, Value<'a>)> for Map<'a> {
    fn extend<I: IntoIterator<Item = (Str<'a>, Value<'a>)>>(&mut self, iterable: I) {
        let iter = iterable.into_iter();
        let (lower, _) = iter.size_hint();
        if lower != 0 {
            // Reserving an empty small map caps at the small limit, so start
            // a large map directly; existing large maps keep spare capacity.
            if self.is_empty()
                && lower > SMALL_MAP_LIMIT
                && matches!(&*self.repr, MapRepr::Small(_))
            {
                *self = Self::with_capacity(lower);
            } else {
                self.reserve(lower);
            }
        }
        for (key, value) in iter {
            self.insert(key, value);
        }
    }
}

impl<'a> IntoIterator for Map<'a> {
    type IntoIter = IntoIter<'a>;
    type Item = (Str<'a>, Value<'a>);

    fn into_iter(self) -> Self::IntoIter {
        IntoIter {
            inner: match self.into_repr() {
                MapRepr::Small(entries) => IntoIterRepr::Small(entries.into_iter()),
                MapRepr::Large(map) => IntoIterRepr::Large((*map).into_iter()),
            },
        }
    }
}

impl<'a, 'b> IntoIterator for &'b Map<'a> {
    type IntoIter = Iter<'b, 'a>;
    type Item = (&'b Str<'a>, &'b Value<'a>);

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, 'b> IntoIterator for &'b mut Map<'a> {
    type IntoIter = IterMut<'b, 'a>;
    type Item = (&'b Str<'a>, &'b mut Value<'a>);

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<'a, Q> Index<&Q> for Map<'a>
where
    Q: ?Sized + Hash + Equivalent<Str<'a>>,
{
    type Output = Value<'a>;

    fn index(&self, key: &Q) -> &Self::Output {
        self.get(key).expect("no entry found for key")
    }
}

impl<'a, Q> IndexMut<&Q> for Map<'a>
where
    Q: ?Sized + Hash + Equivalent<Str<'a>>,
{
    fn index_mut(&mut self, key: &Q) -> &mut Self::Output {
        self.get_mut(key).expect("no entry found for key")
    }
}

impl<'a> Index<usize> for Map<'a> {
    type Output = Value<'a>;

    fn index(&self, index: usize) -> &Self::Output {
        self.get_index(index)
            .map(|(_, value)| value)
            .expect("index out of bounds")
    }
}

impl IndexMut<usize> for Map<'_> {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        self.get_index_mut(index)
            .map(|(_, value)| value)
            .expect("index out of bounds")
    }
}
