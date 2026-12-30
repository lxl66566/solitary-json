//! `serde::Serializer` implementation over the shared writer.

// Inline-always on the scalar serializer hooks keeps the serde dispatch path
// from paying a call per scalar, mirroring the DOM writer core.
#![allow(clippy::inline_always)]

use serde::{Serialize, ser::SerializeSeq as _};

use super::compound::{MapCompound, SeqCompound, StructCompound};
use crate::{
    Error, Result,
    dom_ser::{Sink, Writer},
};

/// The serde serializer. Errors abort the whole serialization; partial output
/// is discarded together with the writer.
pub(super) struct Serializer<'w, S: Sink, const PRETTY: bool, const AFTER_KEY: bool = false> {
    pub(super) writer: &'w mut Writer<S, PRETTY>,
    /// Pending comma before the next value, or `0` when none is pending.
    /// Sequence elements set it so the separator fuses into the value write.
    pub(super) sep: u8,
}

macro_rules! forward_int {
    ($($method:ident($ty:ty)),* $(,)?) => {
        $(fn $method(self, v: $ty) -> Result<()> {
            self.serialize_i64(i64::from(v))
        })*
    };
}

macro_rules! forward_uint {
    ($($method:ident($ty:ty)),* $(,)?) => {
        $(fn $method(self, v: $ty) -> Result<()> {
            self.serialize_u64(u64::from(v))
        })*
    };
}

impl<'w, S: Sink, const PRETTY: bool, const AFTER_KEY: bool> serde::Serializer
    for Serializer<'w, S, PRETTY, AFTER_KEY>
{
    type Error = Error;
    type Ok = ();
    type SerializeMap = MapCompound<'w, S, PRETTY>;
    type SerializeSeq = SeqCompound<'w, S, PRETTY>;
    type SerializeStruct = StructCompound<'w, S, PRETTY>;
    type SerializeStructVariant = StructCompound<'w, S, PRETTY>;
    type SerializeTuple = SeqCompound<'w, S, PRETTY>;
    type SerializeTupleStruct = SeqCompound<'w, S, PRETTY>;
    type SerializeTupleVariant = SeqCompound<'w, S, PRETTY>;

    forward_int!(serialize_i8(i8), serialize_i16(i16), serialize_i32(i32),);

    forward_uint!(serialize_u8(u8), serialize_u16(u16), serialize_u32(u32),);

    // Inline in release for the serde scalar paths; keep debug frames small so
    // recursive `Value` serialization fits a 2 MiB stack at `MAX_DEPTH`.
    #[cfg_attr(debug_assertions, inline(never))]
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn serialize_i64(self, v: i64) -> Result<()> {
        if AFTER_KEY && !PRETTY {
            self.writer.out.extend_i64_serde_after_key(v);
            return Ok(());
        }
        let sep = self.sep;
        if sep == 0 {
            self.writer.out.extend_i64_serde(v);
        } else {
            self.writer.out.extend_i64_serde_separated(sep, v);
        }
        Ok(())
    }

    #[cfg_attr(debug_assertions, inline(never))]
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn serialize_u64(self, v: u64) -> Result<()> {
        if AFTER_KEY && !PRETTY {
            self.writer.out.extend_u64_serde_after_key(v);
            return Ok(());
        }
        let sep = self.sep;
        if sep == 0 {
            self.writer.out.extend_u64_serde(v);
        } else {
            self.writer.out.extend_u64_serde_separated(sep, v);
        }
        Ok(())
    }

    #[inline(always)]
    fn serialize_i128(self, v: i128) -> Result<()> {
        let mut buffer = itoa::Buffer::new();
        self.writer
            .out
            .extend_prefixed(self.sep, buffer.format(v).as_bytes());
        Ok(())
    }

    #[inline(always)]
    fn serialize_u128(self, v: u128) -> Result<()> {
        let mut buffer = itoa::Buffer::new();
        self.writer
            .out
            .extend_prefixed(self.sep, buffer.format(v).as_bytes());
        Ok(())
    }

    #[inline(always)]
    fn serialize_f32(self, v: f32) -> Result<()> {
        if AFTER_KEY && !PRETTY {
            self.writer.write_f32_after_key(v);
            return Ok(());
        }
        if self.sep != 0 {
            self.writer.out.push(self.sep);
        }
        self.writer.write_f32(v);
        Ok(())
    }

    #[inline(always)]
    fn serialize_f64(self, v: f64) -> Result<()> {
        if AFTER_KEY && !PRETTY {
            self.writer.write_f64_after_key(v);
            return Ok(());
        }
        let sep = self.sep;
        if sep == 0 {
            self.writer.write_f64(v);
        } else {
            self.writer.write_f64_separated(v, sep);
        }
        Ok(())
    }

    #[inline(always)]
    fn serialize_bool(self, v: bool) -> Result<()> {
        if AFTER_KEY && !PRETTY {
            if v {
                self.writer.out.extend_after_key(b"true");
            } else {
                self.writer.out.extend_after_key(b"false");
            }
        } else if self.sep == 0 {
            if v {
                self.writer.out.extend(b"true");
            } else {
                self.writer.out.extend(b"false");
            }
        } else {
            let sep = self.sep;
            if v {
                self.writer.out.extend_separated(sep, b"true");
            } else {
                self.writer.out.extend_separated(sep, b"false");
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn serialize_char(self, v: char) -> Result<()> {
        let mut buffer = [0; 4];
        let encoded = v.encode_utf8(&mut buffer);
        if AFTER_KEY && !PRETTY {
            self.writer.write_escaped_after_key(encoded);
        } else {
            self.writer.write_escaped_prefixed(encoded, self.sep);
        }
        Ok(())
    }

    #[inline(always)]
    fn serialize_str(self, v: &str) -> Result<()> {
        if AFTER_KEY && !PRETTY {
            self.writer.write_escaped_after_key(v);
        } else {
            self.writer.write_escaped_prefixed(v, self.sep);
        }
        Ok(())
    }

    /// Binary data serializes as a JSON array of byte values, matching
    /// `serde_json`. `&[u8]` values reach `serialize_seq` instead; only
    /// hand-written impls or `serde_bytes` call `serialize_bytes`.
    fn serialize_bytes(self, value: &[u8]) -> Result<()> {
        let mut seq = self.serialize_seq(Some(value.len()))?;
        for byte in value {
            seq.serialize_element(byte)?;
        }
        seq.end()
    }

    fn serialize_none(self) -> Result<()> {
        self.serialize_unit()
    }

    #[inline(always)]
    fn serialize_some<T>(self, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        value.serialize(self)
    }

    #[inline(always)]
    fn serialize_unit(self) -> Result<()> {
        if AFTER_KEY && !PRETTY {
            self.writer.out.extend_after_key(b"null");
        } else {
            self.writer.out.extend_prefixed(self.sep, b"null");
        }
        Ok(())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<()> {
        self.serialize_unit()
    }

    /// Externally tagged unit variants serialize as the variant name.
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<()> {
        if AFTER_KEY && !PRETTY {
            self.writer.write_escaped_after_key(variant);
        } else {
            self.writer.write_escaped_prefixed(variant, self.sep);
        }
        Ok(())
    }

    fn serialize_newtype_struct<T>(self, _name: &'static str, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        value.serialize(self)
    }

    /// Externally tagged newtype variants serialize as a single-key map.
    fn serialize_newtype_variant<T>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        if self.sep != 0 {
            self.writer.out.push(self.sep);
        }
        self.writer.begin_variant(variant);
        value.serialize(Serializer::<S, PRETTY, true> {
            writer: self.writer,
            sep: 0,
        })?;
        self.writer.end_variant();
        Ok(())
    }

    #[inline]
    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq> {
        let sep = self.sep;
        if len == Some(0) {
            if sep == 0 {
                self.writer.out.push_separated(b'[', b']');
            } else {
                self.writer.out.extend_separated_closed(sep, b"[", b']');
            }
            return Ok(self.preclosed_seq());
        }
        open_seq(self.writer, self.sep);
        Ok(self.seq_compound(false))
    }

    #[inline]
    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple> {
        open_seq(self.writer, self.sep);
        Ok(self.seq_compound(false))
    }

    #[inline]
    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct> {
        self.serialize_tuple(len)
    }

    /// Externally tagged tuple variants serialize as `{"name": [..]}`.
    #[inline]
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant> {
        if self.sep != 0 {
            self.writer.out.push(self.sep);
        }
        self.writer.begin_variant(variant);
        if PRETTY {
            self.writer.out.push(b'[');
        }
        Ok(self.seq_compound(true))
    }

    #[inline]
    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap> {
        if PRETTY {
            self.writer.out.push(b'{');
        } else if self.sep != 0 {
            self.writer.out.push(self.sep);
        }
        Ok(self.map_compound(false))
    }

    #[inline]
    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Self::SerializeStruct> {
        let mut open_sep = 0;
        if PRETTY {
            self.writer.out.push(b'{');
        } else if self.sep != 0 {
            open_sep = self.sep;
        }
        Ok(self.struct_compound(false, open_sep))
    }

    /// Externally tagged struct variants serialize as `{"name": {..}}`.
    #[inline]
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant> {
        if self.sep != 0 {
            self.writer.out.push(self.sep);
        }
        self.writer.begin_variant(variant);
        if PRETTY {
            self.writer.out.push(b'{');
        }
        Ok(self.struct_compound(true, 0))
    }
}

/// Open an array-like container with the pending separator fused in.
#[inline]
fn open_seq<S: Sink, const PRETTY: bool>(writer: &mut Writer<S, PRETTY>, sep: u8) {
    if PRETTY {
        if sep == 0 {
            writer.out.push(b'[');
        } else {
            writer.out.push_separated(sep, b'[');
        }
    } else if sep != 0 {
        writer.out.push(sep);
    }
}
