//! Map key serializer: accepts string-like keys and rejects all others.

#![allow(clippy::inline_always)]

use serde::{Serialize, ser::Impossible};

use crate::{
    Error, Result,
    dom_ser::{Sink, Writer},
};

/// Bytes written before a map key: plain (pretty mode or a key context that
/// has already emitted its separator), an opening `{` for the first entry of
/// a compact map or struct, or a `,` separator for a later entry.
#[derive(Clone, Copy)]
enum KeyPrefix {
    Plain,
    Opened,
    Separated,
}

/// Key-only serializer. Every key becomes a quoted string; the accepted key
/// set matches `serde_json`.
pub(super) struct KeySerializer<'w, S: Sink, const PRETTY: bool> {
    writer: &'w mut Writer<S, PRETTY>,
    prefix: KeyPrefix,
}

fn unsupported_key<T>() -> Result<T> {
    Err(Error::custom("key must be a string"))
}

/// Rejects every non-string-like key type with the same message.
macro_rules! reject_key {
    ($($method:ident($($arg:ty),*)),* $(,)?) => {
        $(fn $method(self, $(_: $arg),*) -> Result<()> {
            unsupported_key()
        })*
    };
}

/// Integer keys render through the shared decimal formatter.
macro_rules! forward_key_int {
    ($($method:ident($ty:ty)),* $(,)?) => {
        $(fn $method(self, v: $ty) -> Result<()> {
            self.write_int_key(v);
            Ok(())
        })*
    };
}

impl<'w, S: Sink, const PRETTY: bool> KeySerializer<'w, S, PRETTY> {
    #[inline(always)]
    pub(super) fn new(writer: &'w mut Writer<S, PRETTY>, first: bool) -> Self {
        let prefix = if PRETTY {
            KeyPrefix::Plain
        } else if first {
            KeyPrefix::Opened
        } else {
            KeyPrefix::Separated
        };
        Self { writer, prefix }
    }

    fn write_key(self, key: &str) {
        match self.prefix {
            KeyPrefix::Plain => self.writer.write_key_with_separator(key),
            KeyPrefix::Opened => self.writer.write_key_opened_with_separator(b'{', key),
            KeyPrefix::Separated => {
                self.writer.write_key_separated_with_separator(b',', key);
            },
        }
    }

    fn write_int_key<T: itoa::Integer>(self, value: T) {
        let mut buffer = itoa::Buffer::new();
        self.write_key(buffer.format(value));
    }
}

impl<S: Sink, const PRETTY: bool> serde::Serializer for KeySerializer<'_, S, PRETTY> {
    type Error = Error;
    type Ok = ();
    type SerializeMap = Impossible<(), Error>;
    type SerializeSeq = Impossible<(), Error>;
    type SerializeStruct = Impossible<(), Error>;
    type SerializeStructVariant = Impossible<(), Error>;
    type SerializeTuple = Impossible<(), Error>;
    type SerializeTupleStruct = Impossible<(), Error>;
    type SerializeTupleVariant = Impossible<(), Error>;

    reject_key!(serialize_bytes(&[u8]));

    forward_key_int!(
        serialize_i8(i8),
        serialize_i16(i16),
        serialize_i32(i32),
        serialize_i64(i64),
        serialize_i128(i128),
    );

    forward_key_int!(
        serialize_u8(u8),
        serialize_u16(u16),
        serialize_u32(u32),
        serialize_u64(u64),
        serialize_u128(u128),
    );

    fn serialize_unit(self) -> Result<()> {
        unsupported_key()
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<()> {
        unsupported_key()
    }

    fn serialize_bool(self, v: bool) -> Result<()> {
        self.write_key(if v {
            "true"
        } else {
            "false"
        });
        Ok(())
    }

    fn serialize_f32(self, v: f32) -> Result<()> {
        if v.abs() <= f32::MAX {
            let mut buffer = zmij::Buffer::new();
            self.write_key(buffer.format_finite(v));
            Ok(())
        } else {
            Err(Error::custom("float key must be finite"))
        }
    }

    fn serialize_f64(self, v: f64) -> Result<()> {
        if v.abs() <= f64::MAX {
            let mut buffer = zmij::Buffer::new();
            self.write_key(buffer.format_finite(v));
            Ok(())
        } else {
            Err(Error::custom("float key must be finite"))
        }
    }

    fn serialize_char(self, v: char) -> Result<()> {
        let mut buffer = [0; 4];
        self.write_key(v.encode_utf8(&mut buffer));
        Ok(())
    }

    fn serialize_str(self, v: &str) -> Result<()> {
        self.write_key(v);
        Ok(())
    }

    /// Enum keys serialize as the variant name.
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<()> {
        self.write_key(variant);
        Ok(())
    }

    fn serialize_none(self) -> Result<()> {
        unsupported_key()
    }

    /// `Some(inner)` keys serialize as the inner value, so string-like and
    /// scalar option keys work.
    fn serialize_some<T>(self, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        value.serialize(self)
    }

    fn serialize_newtype_struct<T>(self, _name: &'static str, value: &T) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T>(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<()>
    where
        T: ?Sized + Serialize,
    {
        unsupported_key()
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq> {
        unsupported_key()
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple> {
        unsupported_key()
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct> {
        unsupported_key()
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant> {
        unsupported_key()
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap> {
        unsupported_key()
    }

    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Self::SerializeStruct> {
        unsupported_key()
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant> {
        unsupported_key()
    }
}
