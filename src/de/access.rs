//! Sequence, map, and enum access adapters for the deserializer.

use serde::de::{self, DeserializeSeed, EnumAccess, VariantAccess, Visitor};

use super::{deserializer::Deserializer, error::unit_variant_error, map_key::MapKeyDeserializer};
use crate::{Error, Result, parser::scan};

pub(super) struct SeqAccess<'b, 'de> {
    pub(super) de: &'b mut Deserializer<'de>,
    pub(super) first: bool,
}

impl<'de> de::SeqAccess<'de> for SeqAccess<'_, 'de> {
    type Error = Error;

    // Override the default wrapper so `visit_seq` loops inline element access per
    // element type; LLVM leaves the default out-of-line wrapper un-inlined.
    #[inline(always)]
    #[allow(clippy::inline_always)]
    fn next_element<T>(&mut self) -> Result<Option<T>>
    where
        T: serde::Deserialize<'de>,
    {
        self.next_element_seed(core::marker::PhantomData)
    }

    #[inline(always)]
    #[allow(clippy::inline_always)]
    fn next_element_seed<T>(&mut self, seed: T) -> Result<Option<T::Value>>
    where
        T: DeserializeSeed<'de>,
    {
        if self.first {
            let Some(peek) = self.de.peek_non_ws() else {
                return Err(self.de.eof_error());
            };
            if peek == b']' {
                return Ok(None);
            }
            self.first = false;
        } else {
            if self.de.bytes.get(self.de.pos) == Some(&b',') {
                self.de.pos += 1;
            } else if self.de.bytes.get(self.de.pos) == Some(&b']') {
                // Compact ending: skip the whitespace probe.
                return Ok(None);
            } else {
                let Some(peek) = self.de.peek_non_ws() else {
                    return Err(self.de.eof_error());
                };
                match peek {
                    b']' => return Ok(None),
                    b',' => self.de.pos += 1,
                    _ => return Err(self.de.syntax_error("expected ',' or ']'")),
                }
            }
            match self.de.bytes.get(self.de.pos).copied() {
                Some(b']') => return Err(self.de.trailing_comma_error()),
                Some(b) if b > b' ' => {},
                Some(_) => match self.de.peek_non_ws() {
                    Some(b']') => return Err(self.de.trailing_comma_error()),
                    Some(_) => {},
                    None => return Err(self.de.eof_error()),
                },
                None => return Err(self.de.eof_error()),
            }
        }
        seed.deserialize(&mut *self.de).map(Some)
    }
}

pub(super) struct MapAccess<'b, 'de> {
    pub(super) de: &'b mut Deserializer<'de>,
    pub(super) first: bool,
}

impl<'de> de::MapAccess<'de> for MapAccess<'_, 'de> {
    type Error = Error;

    fn next_key_seed<K>(&mut self, seed: K) -> Result<Option<K::Value>>
    where
        K: DeserializeSeed<'de>,
    {
        let open;
        let bytes = self.de.bytes;
        let pos = self.de.pos;
        if self.first {
            if pos < bytes.len() && unsafe { *bytes.get_unchecked(pos) } == b'"' {
                // Compact first key starts directly at the quote.
                self.first = false;
            } else {
                let Some(peek) = self.de.peek_non_ws() else {
                    return Err(self.de.eof_error());
                };
                match peek {
                    b'}' => return Ok(None),
                    b'"' => {},
                    _ => return Err(self.de.syntax_error("key must be a string")),
                }
                self.first = false;
            }
            open = self.de.pos;
        } else {
            // Compact `,"` separator: one bounds check and one word read.
            if pos + 1 < bytes.len()
                && u16::from_le(unsafe { bytes.as_ptr().add(pos).cast::<u16>().read_unaligned() })
                    == u16::from_le_bytes(*b",\"")
            {
                open = pos + 1;
            } else {
                if bytes.get(pos) == Some(&b',') {
                    self.de.pos = pos + 1;
                } else if bytes.get(pos) == Some(&b'}') {
                    // Compact ending: skip the whitespace probe.
                    return Ok(None);
                } else {
                    let Some(peek) = self.de.peek_non_ws() else {
                        return Err(self.de.eof_error());
                    };
                    match peek {
                        b'}' => return Ok(None),
                        b',' => self.de.pos += 1,
                        _ => return Err(self.de.syntax_error("expected ',' or '}'")),
                    }
                }
                if bytes.get(self.de.pos) != Some(&b'"') {
                    match self.de.peek_non_ws() {
                        Some(b'"') => {},
                        Some(b'}') => return Err(self.de.trailing_comma_error()),
                        Some(_) => return Err(self.de.syntax_error("key must be a string")),
                        None => return Err(self.de.eof_error()),
                    }
                }
                open = self.de.pos;
            }
        }
        let scanned = scan::scan_string(bytes, open)?;
        self.de.pos = scanned.end;
        seed.deserialize(MapKeyDeserializer::new(scanned.value))
            .map(Some)
    }

    fn next_value_seed<V>(&mut self, seed: V) -> Result<V::Value>
    where
        V: DeserializeSeed<'de>,
    {
        if self.de.bytes.get(self.de.pos) != Some(&b':') {
            match self.de.peek_non_ws() {
                Some(b':') => {},
                Some(_) => return Err(self.de.syntax_error("expected ':'")),
                None => return Err(self.de.eof_error()),
            }
        }
        self.de.pos += 1;
        seed.deserialize(&mut *self.de)
    }
}

/// One enum member in an externally tagged object: variant name, colon, then
/// payload. The closing brace is consumed by [`Deserializer::parse_enum`].
pub(super) struct EnumMapAccess<'b, 'de> {
    pub(super) de: &'b mut Deserializer<'de>,
}

impl<'de, 'b> EnumAccess<'de> for EnumMapAccess<'b, 'de> {
    type Error = Error;
    type Variant = EnumVariantAccess<'b, 'de>;

    fn variant_seed<V>(self, seed: V) -> Result<(V::Value, Self::Variant)>
    where
        V: DeserializeSeed<'de>,
    {
        match self.de.peek_non_ws() {
            Some(b'"') => {},
            Some(_) => return Err(self.de.syntax_error("key must be a string")),
            None => return Err(self.de.eof_error()),
        }
        let key = self.de.parse_string()?;
        let value = seed.deserialize(MapKeyDeserializer::new(key))?;
        match self.de.peek_non_ws() {
            Some(b':') => self.de.pos += 1,
            Some(_) => return Err(self.de.syntax_error("expected ':'")),
            None => return Err(self.de.eof_error()),
        }
        Ok((value, EnumVariantAccess { de: self.de }))
    }
}

pub(super) struct EnumVariantAccess<'b, 'de> {
    pub(super) de: &'b mut Deserializer<'de>,
}

impl<'de> VariantAccess<'de> for EnumVariantAccess<'_, 'de> {
    type Error = Error;

    fn unit_variant(self) -> Result<()> {
        serde::Deserialize::deserialize(&mut *self.de)
    }

    fn newtype_variant_seed<T>(self, seed: T) -> Result<T::Value>
    where
        T: DeserializeSeed<'de>,
    {
        seed.deserialize(&mut *self.de)
    }

    fn tuple_variant<V>(self, _len: usize, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.de.parse_seq(visitor)
    }

    fn struct_variant<V>(self, _fields: &'static [&'static str], visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.de.parse_struct(visitor)
    }
}

/// Unit variant spelled as a bare JSON string (`"Variant"`).
pub(super) struct UnitVariantAccess<'b, 'de> {
    pub(super) de: &'b mut Deserializer<'de>,
}

impl<'de> EnumAccess<'de> for UnitVariantAccess<'_, 'de> {
    type Error = Error;
    type Variant = Self;

    fn variant_seed<V>(self, seed: V) -> Result<(V::Value, Self::Variant)>
    where
        V: DeserializeSeed<'de>,
    {
        let value = seed.deserialize(&mut *self.de)?;
        Ok((value, self))
    }
}

impl<'de> VariantAccess<'de> for UnitVariantAccess<'_, 'de> {
    type Error = Error;

    fn unit_variant(self) -> Result<()> {
        Ok(())
    }

    fn newtype_variant_seed<T>(self, _seed: T) -> Result<T::Value>
    where
        T: DeserializeSeed<'de>,
    {
        Err(unit_variant_error("newtype variant"))
    }

    fn tuple_variant<V>(self, _len: usize, _visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        Err(unit_variant_error("tuple variant"))
    }

    fn struct_variant<V>(self, _fields: &'static [&'static str], _visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        Err(unit_variant_error("struct variant"))
    }
}
