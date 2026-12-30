//! Iterators over map members in insertion order.

use core::iter::FusedIterator;

use super::node::{Str, Value};

/// Iterator over map entries in insertion order.
pub struct Iter<'m, 'a> {
    pub(super) inner: IterRepr<'m, 'a>,
}

pub(super) enum IterRepr<'m, 'a> {
    Small(core::slice::Iter<'m, (Str<'a>, Value<'a>)>),
    Large(indexmap::map::Iter<'m, Str<'a>, Value<'a>>),
}

impl<'m, 'a> Iterator for Iter<'m, 'a> {
    type Item = (&'m Str<'a>, &'m Value<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IterRepr::Small(iter) => iter.next().map(|(key, value)| (key, value)),
            IterRepr::Large(iter) => iter.next(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.len();
        (len, Some(len))
    }
}

impl DoubleEndedIterator for Iter<'_, '_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IterRepr::Small(iter) => iter.next_back().map(|(key, value)| (key, value)),
            IterRepr::Large(iter) => iter.next_back(),
        }
    }
}

impl ExactSizeIterator for Iter<'_, '_> {
    fn len(&self) -> usize {
        match &self.inner {
            IterRepr::Small(iter) => iter.len(),
            IterRepr::Large(iter) => iter.len(),
        }
    }
}

impl FusedIterator for Iter<'_, '_> {}

/// Iterator over mutable map entries in insertion order.
pub struct IterMut<'m, 'a> {
    pub(super) inner: IterMutRepr<'m, 'a>,
}

pub(super) enum IterMutRepr<'m, 'a> {
    Small(core::slice::IterMut<'m, (Str<'a>, Value<'a>)>),
    Large(indexmap::map::IterMut<'m, Str<'a>, Value<'a>>),
}

impl<'m, 'a> Iterator for IterMut<'m, 'a> {
    type Item = (&'m Str<'a>, &'m mut Value<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IterMutRepr::Small(iter) => iter.next().map(|(key, value)| (&*key, value)),
            IterMutRepr::Large(iter) => iter.next(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.len();
        (len, Some(len))
    }
}

impl DoubleEndedIterator for IterMut<'_, '_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IterMutRepr::Small(iter) => iter.next_back().map(|(key, value)| (&*key, value)),
            IterMutRepr::Large(iter) => iter.next_back(),
        }
    }
}

impl ExactSizeIterator for IterMut<'_, '_> {
    fn len(&self) -> usize {
        match &self.inner {
            IterMutRepr::Small(iter) => iter.len(),
            IterMutRepr::Large(iter) => iter.len(),
        }
    }
}

impl FusedIterator for IterMut<'_, '_> {}

/// Iterator over map keys in insertion order.
pub struct Keys<'m, 'a>(pub(super) Iter<'m, 'a>);

impl<'m, 'a> Iterator for Keys<'m, 'a> {
    type Item = &'m Str<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|(key, _)| key)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for Keys<'_, '_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|(key, _)| key)
    }
}

impl ExactSizeIterator for Keys<'_, '_> {
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl FusedIterator for Keys<'_, '_> {}

/// Iterator over map values in insertion order.
pub struct Values<'m, 'a>(pub(super) Iter<'m, 'a>);

impl<'m, 'a> Iterator for Values<'m, 'a> {
    type Item = &'m Value<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|(_, value)| value)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for Values<'_, '_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|(_, value)| value)
    }
}

impl ExactSizeIterator for Values<'_, '_> {
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl FusedIterator for Values<'_, '_> {}

/// Iterator over mutable map values in insertion order.
pub struct ValuesMut<'m, 'a>(pub(super) IterMut<'m, 'a>);

impl<'m, 'a> Iterator for ValuesMut<'m, 'a> {
    type Item = &'m mut Value<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|(_, value)| value)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for ValuesMut<'_, '_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|(_, value)| value)
    }
}

impl ExactSizeIterator for ValuesMut<'_, '_> {
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl FusedIterator for ValuesMut<'_, '_> {}

/// Consuming iterator over map entries in insertion order.
pub struct IntoIter<'a> {
    pub(super) inner: IntoIterRepr<'a>,
}

pub(super) enum IntoIterRepr<'a> {
    Small(std::vec::IntoIter<(Str<'a>, Value<'a>)>),
    Large(indexmap::map::IntoIter<Str<'a>, Value<'a>>),
}

impl<'a> Iterator for IntoIter<'a> {
    type Item = (Str<'a>, Value<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IntoIterRepr::Small(iter) => iter.next(),
            IntoIterRepr::Large(iter) => iter.next(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.len();
        (len, Some(len))
    }
}

impl DoubleEndedIterator for IntoIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IntoIterRepr::Small(iter) => iter.next_back(),
            IntoIterRepr::Large(iter) => iter.next_back(),
        }
    }
}

impl ExactSizeIterator for IntoIter<'_> {
    fn len(&self) -> usize {
        match &self.inner {
            IntoIterRepr::Small(iter) => iter.len(),
            IntoIterRepr::Large(iter) => iter.len(),
        }
    }
}

impl FusedIterator for IntoIter<'_> {}

/// Consuming iterator over map keys in insertion order.
pub struct IntoKeys<'a>(pub(super) IntoIter<'a>);

impl<'a> Iterator for IntoKeys<'a> {
    type Item = Str<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|(key, _)| key)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for IntoKeys<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|(key, _)| key)
    }
}

impl ExactSizeIterator for IntoKeys<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl FusedIterator for IntoKeys<'_> {}

/// Consuming iterator over map values in insertion order.
pub struct IntoValues<'a>(pub(super) IntoIter<'a>);

impl<'a> Iterator for IntoValues<'a> {
    type Item = Value<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|(_, value)| value)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for IntoValues<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|(_, value)| value)
    }
}

impl ExactSizeIterator for IntoValues<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl FusedIterator for IntoValues<'_> {}
