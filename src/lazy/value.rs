//! Materializing the selected value as a `LazyValue`.

use core::fmt;

use super::validate::Located;
use crate::{
    Error, ErrorKind, Result, Str,
    parser::{number, scan, stage1::token_end},
};

/// A lazy JSON value selected by [`crate::get`] or [`crate::get_slice`].
///
/// The value borrows its raw source slice from the input. String accessors
/// borrow escape-free content and decode escaped content into an owned buffer
/// held by this value. Accessors mirror [`crate::Value`] conversions.
#[derive(Debug, Clone)]
pub struct LazyValue<'a> {
    raw: &'a str,
    kind: LazyKind<'a>,
}

#[derive(Debug, Clone)]
enum LazyKind<'a> {
    Null,
    Bool(bool),
    I64(i64),
    U64(u64),
    F64(f64),
    Str(Str<'a>),
    Array,
    Object,
}

impl<'a> LazyValue<'a> {
    /// Exact source text of this JSON value, without surrounding whitespace.
    #[must_use]
    pub fn raw(&self) -> &'a str {
        self.raw
    }

    /// Returns `true` for JSON `null`.
    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self.kind, LazyKind::Null)
    }

    /// Returns `true` for a JSON boolean.
    #[must_use]
    pub fn is_bool(&self) -> bool {
        matches!(self.kind, LazyKind::Bool(_))
    }

    /// Returns `true` for any JSON number.
    #[must_use]
    pub fn is_number(&self) -> bool {
        matches!(
            self.kind,
            LazyKind::I64(_) | LazyKind::U64(_) | LazyKind::F64(_)
        )
    }

    /// Returns `true` for a JSON string.
    #[must_use]
    pub fn is_str(&self) -> bool {
        matches!(self.kind, LazyKind::Str(_))
    }

    /// Returns `true` for a JSON array.
    #[must_use]
    pub fn is_array(&self) -> bool {
        matches!(self.kind, LazyKind::Array)
    }

    /// Returns `true` for a JSON object.
    #[must_use]
    pub fn is_object(&self) -> bool {
        matches!(self.kind, LazyKind::Object)
    }

    /// Return the boolean value, or `None` for other values.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self.kind {
            LazyKind::Bool(b) => Some(b),
            _ => None,
        }
    }

    /// Return an integer as `i64`, following [`crate::Value::as_i64`]: `I64`
    /// values and `U64` values up to `i64::MAX` convert; floats and other
    /// values yield `None`.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self.kind {
            LazyKind::I64(i) => Some(i),
            LazyKind::U64(u) => i64::try_from(u).ok(),
            _ => None,
        }
    }

    /// Return an integer as `u64`, following [`crate::Value::as_u64`]: `U64`
    /// values and non-negative `I64` values convert; other values yield
    /// `None`.
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        match self.kind {
            LazyKind::U64(u) => Some(u),
            LazyKind::I64(i) => u64::try_from(i).ok(),
            _ => None,
        }
    }

    /// Return any number as `f64`, following [`crate::Value::as_f64`];
    /// non-numeric values yield `None`.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn as_f64(&self) -> Option<f64> {
        match self.kind {
            LazyKind::I64(i) => Some(i as f64),
            LazyKind::U64(u) => Some(u as f64),
            LazyKind::F64(f) => Some(f),
            _ => None,
        }
    }

    /// Return the decoded string contents, or `None` for other values.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match &self.kind {
            LazyKind::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

impl fmt::Display for LazyValue<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.raw)
    }
}

pub(super) fn build_value<'a>(
    bytes: &'a [u8],
    index: &[u32],
    target: Located,
) -> Result<LazyValue<'a>> {
    let Some(&entry) = index.get(target.pos) else {
        return Err(Error::at(ErrorKind::UnexpectedEof, bytes, bytes.len()));
    };
    let off = entry as usize;
    let Some(&first) = bytes.get(off) else {
        return Err(Error::at(ErrorKind::UnexpectedEof, bytes, bytes.len()));
    };
    let container_end = || {
        target
            .container_end
            .ok_or_else(|| Error::at(ErrorKind::UnexpectedEof, bytes, bytes.len()))
    };
    let (end, kind) = match first {
        b'"' => {
            let scanned = scan::scan_string(bytes, off)?;
            (scanned.end, LazyKind::Str(scanned.value))
        },
        b'{' => (container_end()?, LazyKind::Object),
        b'[' => (container_end()?, LazyKind::Array),
        b'n' => (token_end(bytes, off), LazyKind::Null),
        b't' => (token_end(bytes, off), LazyKind::Bool(true)),
        b'f' => (token_end(bytes, off), LazyKind::Bool(false)),
        _ => {
            let (num, _) = number::parse_prefix(bytes, off)?;
            let kind = match num {
                number::Num::I64(i) => LazyKind::I64(i),
                number::Num::U64(u) => LazyKind::U64(u),
                number::Num::F64(f) => LazyKind::F64(f),
            };
            (token_end(bytes, off), kind)
        },
    };
    let raw = scan::str_slice(bytes, off, end);
    Ok(LazyValue { raw, kind })
}
