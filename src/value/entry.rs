//! In-place map entry views.

use super::{
    map::Map,
    node::{Str, Value},
};

/// A view into a single member slot in a [`Map`].
pub enum MapEntry<'m, 'a> {
    /// The key is present in the map.
    Occupied(OccupiedEntry<'m, 'a>),
    /// The key is absent from the map.
    Vacant(VacantEntry<'m, 'a>),
}

impl<'m, 'a> MapEntry<'m, 'a> {
    /// Returns the stored key when occupied, or the lookup key when vacant.
    #[must_use]
    #[inline]
    pub fn key(&self) -> &Str<'a> {
        match self {
            Self::Occupied(entry) => entry.key(),
            Self::Vacant(entry) => entry.key(),
        }
    }

    /// Inserts `default` when vacant and returns a mutable reference to the
    /// value.
    #[must_use]
    #[inline]
    pub fn or_insert(self, default: Value<'a>) -> &'m mut Value<'a> {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => entry.insert(default),
        }
    }

    /// Inserts the result of `default` when vacant and returns a mutable
    /// reference to the value.
    #[must_use]
    #[inline]
    pub fn or_insert_with<F>(self, default: F) -> &'m mut Value<'a>
    where
        F: FnOnce() -> Value<'a>,
    {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => {
                let value = default();
                entry.insert(value)
            },
        }
    }

    /// Inserts the result of `default` called with the entry's key when
    /// vacant, and returns a mutable reference to the value.
    #[must_use]
    #[inline]
    pub fn or_insert_with_key<F>(self, default: F) -> &'m mut Value<'a>
    where
        F: FnOnce(&Str<'a>) -> Value<'a>,
    {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => {
                let value = default(entry.key());
                entry.insert(value)
            },
        }
    }

    /// Inserts [`Value::Null`] when vacant and returns a mutable reference to
    /// the value.
    #[must_use]
    #[inline]
    pub fn or_default(self) -> &'m mut Value<'a> {
        self.or_insert(Value::Null)
    }

    /// Modifies the value when occupied and returns the entry.
    #[must_use]
    #[inline]
    pub fn and_modify<F>(mut self, f: F) -> Self
    where
        F: FnOnce(&mut Value<'a>),
    {
        if let Self::Occupied(entry) = &mut self {
            f(entry.get_mut());
        }
        self
    }
}

/// A view into an occupied member in a [`Map`].
pub struct OccupiedEntry<'m, 'a> {
    pub(super) map: &'m mut Map<'a>,
    pub(super) index: usize,
}

impl<'m, 'a> OccupiedEntry<'m, 'a> {
    /// Returns the stored key for this entry.
    #[must_use]
    #[inline]
    pub fn key(&self) -> &Str<'a> {
        self.map
            .get_index(self.index)
            .expect("occupied entry index")
            .0
    }

    /// Returns a reference to the stored value.
    #[must_use]
    #[inline]
    pub fn get(&self) -> &Value<'a> {
        self.map
            .get_index(self.index)
            .expect("occupied entry index")
            .1
    }

    /// Returns a mutable reference to the stored value.
    #[must_use]
    #[inline]
    pub fn get_mut(&mut self) -> &mut Value<'a> {
        self.map
            .get_index_mut(self.index)
            .expect("occupied entry index")
            .1
    }

    /// Converts the entry into a mutable reference to the stored value tied to
    /// the map borrow.
    #[must_use]
    #[inline]
    pub fn into_mut(self) -> &'m mut Value<'a> {
        let Self { map, index } = self;
        map.get_index_mut(index).expect("occupied entry index").1
    }

    /// Replaces the stored value, preserving the stored key and position, and
    /// returns the previous value.
    #[must_use]
    #[inline]
    pub fn insert(&mut self, value: Value<'a>) -> Value<'a> {
        core::mem::replace(self.get_mut(), value)
    }
}

/// A view into a vacant member slot in a [`Map`].
pub struct VacantEntry<'m, 'a> {
    pub(super) map: &'m mut Map<'a>,
    pub(super) key: Str<'a>,
}

impl<'m, 'a> VacantEntry<'m, 'a> {
    /// Returns the key that would be inserted.
    #[must_use]
    #[inline]
    pub fn key(&self) -> &Str<'a> {
        &self.key
    }

    /// Inserts `value` at the end of the map and returns a mutable reference
    /// to it.
    ///
    /// Follows the map's small-to-large spill when the small map is full.
    #[must_use]
    #[inline]
    pub fn insert(self, value: Value<'a>) -> &'m mut Value<'a> {
        let Self { map, key } = self;
        let index = map.len();
        let previous = map.insert(key, value);
        debug_assert!(previous.is_none());
        map.get_index_mut(index).expect("inserted entry").1
    }
}
