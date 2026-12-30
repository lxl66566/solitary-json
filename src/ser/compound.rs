//! Serde compound-protocol states for sequences, maps, structs, and variants.

#![allow(clippy::inline_always)]

use serde::{Serialize, ser};

use super::{key::KeySerializer, serializer::Serializer};
use crate::{
    Error, Result,
    dom_ser::{Sink, Writer},
};

/// Progress of a sequence body. A length hint of zero writes `[]` eagerly
/// and reopens it when a late element arrives.
#[derive(Clone, Copy)]
enum SeqPhase {
    Preclosed,
    /// Compact sequence whose `[` is deferred into the first element.
    Pending,
    First,
    Rest,
}

/// Array-like containers: sequences, tuples, tuple structs and (with
/// `variant`) externally tagged tuple variants.
pub(super) struct SeqCompound<'w, S: Sink, const PRETTY: bool> {
    writer: &'w mut Writer<S, PRETTY>,
    phase: SeqPhase,
    variant: bool,
}

impl<S: Sink, const PRETTY: bool> ser::SerializeSeq for SeqCompound<'_, S, PRETTY> {
    type Error = Error;
    type Ok = ();

    #[inline]
    fn serialize_element<T>(&mut self, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        let sep = if PRETTY {
            match self.phase {
                SeqPhase::Preclosed => {
                    self.writer.out.pop_last_written();
                    self.writer.before_item(true);
                    self.phase = SeqPhase::Rest;
                },
                SeqPhase::First => {
                    self.writer.before_item(true);
                    self.phase = SeqPhase::Rest;
                },
                SeqPhase::Rest | SeqPhase::Pending => self.writer.before_item(false),
            }
            0
        } else {
            match self.phase {
                SeqPhase::Preclosed => {
                    self.writer.out.pop_last_written();
                    self.phase = SeqPhase::Rest;
                    0
                },
                SeqPhase::Pending => {
                    self.phase = SeqPhase::Rest;
                    b'['
                },
                SeqPhase::First => {
                    self.phase = SeqPhase::Rest;
                    0
                },
                SeqPhase::Rest => b',',
            }
        };
        value.serialize(Serializer::<S, PRETTY, false> {
            writer: self.writer,
            sep,
        })
    }

    #[inline(always)]
    fn end(self) -> Result<()> {
        match self.phase {
            SeqPhase::Preclosed => {},
            SeqPhase::Pending => self.writer.out.extend(b"[]"),
            SeqPhase::First => self.writer.after_items(true, b']'),
            SeqPhase::Rest => self.writer.after_items(false, b']'),
        }
        self.close_variant();
        Ok(())
    }
}

impl<S: Sink, const PRETTY: bool> ser::SerializeTuple for SeqCompound<'_, S, PRETTY> {
    type Error = Error;
    type Ok = ();

    fn serialize_element<T>(&mut self, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        ser::SerializeSeq::serialize_element(self, value)
    }

    #[inline(always)]
    fn end(self) -> Result<()> {
        ser::SerializeSeq::end(self)
    }
}

impl<S: Sink, const PRETTY: bool> ser::SerializeTupleStruct for SeqCompound<'_, S, PRETTY> {
    type Error = Error;
    type Ok = ();

    fn serialize_field<T>(&mut self, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        ser::SerializeSeq::serialize_element(self, value)
    }

    #[inline(always)]
    fn end(self) -> Result<()> {
        ser::SerializeSeq::end(self)
    }
}

impl<S: Sink, const PRETTY: bool> ser::SerializeTupleVariant for SeqCompound<'_, S, PRETTY> {
    type Error = Error;
    type Ok = ();

    fn serialize_field<T>(&mut self, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        ser::SerializeSeq::serialize_element(self, value)
    }

    #[inline(always)]
    fn end(self) -> Result<()> {
        ser::SerializeSeq::end(self)
    }
}

impl<S: Sink, const PRETTY: bool> SeqCompound<'_, S, PRETTY> {
    /// Close the `{"name":` wrapper opened by `begin_variant`.
    fn close_variant(self) {
        if self.variant {
            self.writer.end_variant();
        }
    }
}

/// `SerializeMap` protocol state: keys and values must strictly alternate.
/// Hand-written `Serialize` impls can break the alternation (two keys in a
/// row, a value without a key, ending on a bare key); these are rejected
/// instead of silently producing malformed JSON such as `{"a"1}` or
/// `{"a":1:2}`. Derived impls always alternate.
#[derive(Clone, Copy)]
enum MapState {
    /// No entry written yet; the container is still empty.
    First,
    /// A key was written and awaits its value.
    KeyWritten,
    /// The key's value was written; the entry is complete.
    ValueWritten,
}

/// Object-like containers: maps, structs and (with `variant`) externally
/// tagged struct variants.
pub(super) struct MapCompound<'w, S: Sink, const PRETTY: bool> {
    writer: &'w mut Writer<S, PRETTY>,
    state: MapState,
    variant: bool,
}

impl<S: Sink, const PRETTY: bool> ser::SerializeMap for MapCompound<'_, S, PRETTY> {
    type Error = Error;
    type Ok = ();

    #[inline]
    fn serialize_key<T>(&mut self, key: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        self.write_key(key)?;
        self.state = MapState::KeyWritten;
        Ok(())
    }

    #[inline]
    fn serialize_value<T>(&mut self, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        if !matches!(self.state, MapState::KeyWritten) {
            return Err(Error::custom(
                "serialize_value called without serialize_key",
            ));
        }
        value.serialize(Serializer::<S, PRETTY, true> {
            writer: self.writer,
            sep: 0,
        })?;
        self.state = MapState::ValueWritten;
        Ok(())
    }

    #[inline]
    fn serialize_entry<K, V>(&mut self, key: &K, value: &V) -> Result<()>
    where
        K: ?Sized + Serialize,
        V: ?Sized + Serialize,
    {
        self.write_key(key)?;
        value.serialize(Serializer::<S, PRETTY, true> {
            writer: self.writer,
            sep: 0,
        })?;
        self.state = MapState::ValueWritten;
        Ok(())
    }

    #[inline(always)]
    fn end(self) -> Result<()> {
        self.close()
    }
}

/// Struct-like containers: structs and (with `variant`) externally tagged
/// struct variants. Fields always carry both a key and a value, so there is no
/// key/value alternation to validate; `first` selects the opening and closing
/// forms.
pub(super) struct StructCompound<'w, S: Sink, const PRETTY: bool> {
    writer: &'w mut Writer<S, PRETTY>,
    first: bool,
    variant: bool,
    /// Compact parent separator deferred into the first field's key write.
    open_sep: u8,
}

impl<S: Sink, const PRETTY: bool> ser::SerializeStruct for StructCompound<'_, S, PRETTY> {
    type Error = Error;
    type Ok = ();

    #[inline(always)]
    fn serialize_field<T>(&mut self, key: &'static str, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        let first = self.first;
        self.first = false;
        if PRETTY {
            self.writer.before_item(first);
            self.writer.write_key_with_separator(key);
        } else if first {
            if self.open_sep == 0 {
                self.writer.write_key_opened_with_separator(b'{', key);
            } else {
                self.writer
                    .write_key_opens_with_separator(self.open_sep, b'{', key);
            }
        } else {
            self.writer.write_key_separated_with_separator(b',', key);
        }
        value.serialize(Serializer::<S, PRETTY, true> {
            writer: self.writer,
            sep: 0,
        })?;
        Ok(())
    }

    #[inline(always)]
    fn end(self) -> Result<()> {
        if PRETTY {
            self.writer.after_items(self.first, b'}');
        } else if self.first {
            if self.open_sep == 0 {
                self.writer.out.push_separated(b'{', b'}');
            } else {
                self.writer.out.extend_separated(self.open_sep, b"{}");
            }
        } else {
            self.writer.out.push(b'}');
        }
        if self.variant {
            self.writer.end_variant();
        }
        Ok(())
    }
}

impl<S: Sink, const PRETTY: bool> ser::SerializeStructVariant for StructCompound<'_, S, PRETTY> {
    type Error = Error;
    type Ok = ();

    #[inline]
    fn serialize_field<T>(&mut self, key: &'static str, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        ser::SerializeStruct::serialize_field(self, key, value)
    }

    #[inline(always)]
    fn end(self) -> Result<()> {
        ser::SerializeStruct::end(self)
    }
}

impl<S: Sink, const PRETTY: bool> MapCompound<'_, S, PRETTY> {
    /// Validate the map state and serialize one key.
    #[inline]
    fn write_key<K>(&mut self, key: &K) -> Result<()>
    where
        K: ?Sized + Serialize,
    {
        let first = self.begin_entry()?;
        if PRETTY {
            self.writer.before_item(first);
        }
        key.serialize(KeySerializer::new(self.writer, first))
    }

    /// Validate that the previous key has its value and report whether this
    /// is the first entry. A key written while the previous key still awaits
    /// its value breaks the alternation and is rejected.
    #[inline]
    fn begin_entry(&mut self) -> Result<bool> {
        match self.state {
            MapState::KeyWritten => Err(Error::custom(
                "serialize_key called twice before serialize_value",
            )),
            state => Ok(matches!(state, MapState::First)),
        }
    }

    /// Close the container. An entry whose key never got its value is
    /// rejected; an empty container closes inline (pretty mode emits no
    /// newline inside it).
    #[inline(always)]
    fn close(self) -> Result<()> {
        match self.state {
            MapState::KeyWritten => Err(Error::custom("map ended with a key missing its value")),
            state => {
                if PRETTY {
                    self.writer
                        .after_items(matches!(state, MapState::First), b'}');
                } else if matches!(state, MapState::First) {
                    self.writer.out.push_separated(b'{', b'}');
                } else {
                    self.writer.out.push(b'}');
                }
                self.close_variant();
                Ok(())
            },
        }
    }

    /// Close the `{"name":` wrapper opened by `begin_variant`.
    #[inline]
    fn close_variant(self) {
        if self.variant {
            self.writer.end_variant();
        }
    }
}

impl<'w, S: Sink, const PRETTY: bool, const AFTER_KEY: bool> Serializer<'w, S, PRETTY, AFTER_KEY> {
    pub(super) fn seq_compound(self, variant: bool) -> SeqCompound<'w, S, PRETTY> {
        SeqCompound {
            writer: self.writer,
            phase: if PRETTY {
                SeqPhase::First
            } else {
                SeqPhase::Pending
            },
            variant,
        }
    }

    /// Sequence whose `[]` was already written eagerly for a zero length hint.
    pub(super) fn preclosed_seq(self) -> SeqCompound<'w, S, PRETTY> {
        SeqCompound {
            writer: self.writer,
            phase: SeqPhase::Preclosed,
            variant: false,
        }
    }

    pub(super) fn map_compound(self, variant: bool) -> MapCompound<'w, S, PRETTY> {
        MapCompound {
            writer: self.writer,
            state: MapState::First,
            variant,
        }
    }

    pub(super) fn struct_compound(
        self,
        variant: bool,
        open_sep: u8,
    ) -> StructCompound<'w, S, PRETTY> {
        StructCompound {
            writer: self.writer,
            first: true,
            variant,
            open_sep,
        }
    }
}
