//! JSON string and value DOM nodes.

use core::{
    borrow::Borrow,
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
    ops::{Deref, Index},
};

use super::{iter::IntoIter, map::Map};

/// Maximum container nesting accepted by the parser: `MAX_DEPTH` nested
/// containers are accepted and a `MAX_DEPTH + 1`th raises
/// [`ErrorKind::DepthLimitExceeded`](crate::ErrorKind::DepthLimitExceeded).
///
/// Parser-produced values stay within this bound. DOM serialization
/// ([`to_string`](crate::to_string), [`to_vec`](crate::to_vec), their pretty
/// variants, and `Display`) and [`Value::into_owned`] use explicit heap
/// stacks; `Clone`, `PartialEq`, `Drop`, and serde serialization recurse but
/// fit a 2 MiB debug thread stack at this depth (MSVC debug frames are larger
/// and exceed it). Serde deserialization recurses through visitor frames and
/// may require a larger stack. Hand-built values deeper than this bound are
/// the caller's responsibility for the recursive operations.
pub const MAX_DEPTH: usize = 1024;

/// A JSON string. Borrows from the input when no unescaping was needed and
/// owns an allocation otherwise.
#[derive(Debug, Clone, Eq)]
pub enum Str<'a> {
    /// Slice of the original input; the source contained no escapes.
    Static(&'a str),
    /// Unescaped string built from a source containing escapes.
    Dynamic(String),
}

impl Default for Str<'_> {
    fn default() -> Self {
        Self::Static("")
    }
}

impl Str<'_> {
    /// Borrow the string contents.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Static(s) => s,
            Self::Dynamic(s) => s,
        }
    }

    /// Convert into an owned `String`. Borrowed contents are copied; an
    /// owned string is returned without reallocating.
    #[must_use]
    pub fn into_owned(self) -> String {
        match self {
            Self::Static(s) => s.to_owned(),
            Self::Dynamic(s) => s,
        }
    }
}

impl PartialEq for Str<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialOrd for Str<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Str<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl Hash for Str<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl fmt::Display for Str<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

impl Deref for Str<'_> {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl AsRef<str> for Str<'_> {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for Str<'_> {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl<'a> From<&'a str> for Str<'a> {
    fn from(s: &'a str) -> Self {
        Self::Static(s)
    }
}

impl From<String> for Str<'_> {
    fn from(s: String) -> Self {
        Self::Dynamic(s)
    }
}

/// A JSON value.
///
/// Integer literals become `U64` when non-negative and fitting `u64`, `I64`
/// when negative and fitting `i64`, and correctly rounded `F64` otherwise. The
/// integer spelling `-0` becomes `I64(0)`; `-0.0` and `-0e0` reach `F64` and
/// keep the negative sign.
#[derive(Debug, Clone, Default)]
pub enum Value<'a> {
    /// JSON `null`.
    #[default]
    Null,
    /// JSON boolean.
    Bool(bool),
    /// Signed 64-bit integer.
    I64(i64),
    /// Unsigned 64-bit integer.
    U64(u64),
    /// 64-bit floating-point number.
    F64(f64),
    /// JSON string.
    Str(Str<'a>),
    /// JSON array.
    Array(Vec<Value<'a>>),
    /// JSON object.
    Object(Map<'a>),
}

/// Equality compares string content and numerically equal integer variants
/// (`I64(1) == U64(1)`). Floats never equal integers; `F64(NaN)` equals
/// nothing. Objects compare by member set, ignoring insertion order.
impl PartialEq for Value<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::I64(a), Self::I64(b)) => a == b,
            (Self::U64(a), Self::U64(b)) => a == b,
            (Self::I64(a), Self::U64(b)) | (Self::U64(b), Self::I64(a)) => {
                u64::try_from(*a) == Ok(*b)
            },
            (Self::F64(a), Self::F64(b)) => a == b,
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::Array(a), Self::Array(b)) => a == b,
            (Self::Object(a), Self::Object(b)) => a == b,
            _ => false,
        }
    }
}

impl<'a> Value<'a> {
    /// Returns `true` for [`Value::Null`].
    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Returns `true` for [`Value::Bool`].
    #[must_use]
    pub fn is_bool(&self) -> bool {
        matches!(self, Self::Bool(_))
    }

    /// Returns `true` for any numeric variant.
    #[must_use]
    pub fn is_number(&self) -> bool {
        matches!(self, Self::I64(_) | Self::U64(_) | Self::F64(_))
    }

    /// Returns `true` for [`Value::Str`].
    #[must_use]
    pub fn is_str(&self) -> bool {
        matches!(self, Self::Str(_))
    }

    /// Returns `true` for [`Value::Array`].
    #[must_use]
    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    /// Returns `true` for [`Value::Object`].
    #[must_use]
    pub fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    /// Return the boolean value, or `None` for other variants.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Return an integer as `i64`: `I64` values and `U64` values up to
    /// `i64::MAX` convert, and other variants yield `None`.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::I64(i) => Some(*i),
            Self::U64(u) => i64::try_from(*u).ok(),
            _ => None,
        }
    }

    /// Return an integer as `u64`: `U64` values and non-negative `I64` values
    /// convert, and other variants yield `None`.
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::U64(u) => Some(*u),
            Self::I64(i) => u64::try_from(*i).ok(),
            _ => None,
        }
    }

    /// Return any numeric variant as `f64`; integers beyond 2^53 round to the
    /// nearest representable value, and non-numeric variants yield `None`.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::I64(i) => Some(*i as f64),
            Self::U64(u) => Some(*u as f64),
            Self::F64(f) => Some(*f),
            _ => None,
        }
    }

    /// Borrow the string contents, or `None` for other variants.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Borrow array elements as a slice.
    #[must_use]
    pub fn as_array(&self) -> Option<&[Value<'a>]> {
        match self {
            Self::Array(v) => Some(v),
            _ => None,
        }
    }

    /// Borrow array elements mutably as the underlying `Vec`, so elements can
    /// be added or removed. [`Self::as_array`] lends a read-only slice.
    ///
    /// ```
    /// let mut value = solitary_json::Value::Array(vec![solitary_json::Value::U64(1)]);
    /// value
    ///     .as_array_mut()
    ///     .unwrap()
    ///     .push(solitary_json::Value::U64(2));
    /// assert_eq!(value[1], solitary_json::Value::U64(2));
    /// ```
    #[must_use]
    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Value<'a>>> {
        match self {
            Self::Array(v) => Some(v),
            _ => None,
        }
    }

    /// Borrow the object map, or `None` for other variants.
    #[must_use]
    pub fn as_object(&self) -> Option<&Map<'a>> {
        match self {
            Self::Object(m) => Some(m),
            _ => None,
        }
    }

    /// Borrow the object map mutably.
    #[must_use]
    pub fn as_object_mut(&mut self) -> Option<&mut Map<'a>> {
        match self {
            Self::Object(m) => Some(m),
            _ => None,
        }
    }

    /// Object member lookup by key; other variants yield `None`.
    #[must_use]
    pub fn get(&self, key: impl Borrow<str>) -> Option<&Value<'a>> {
        match self {
            Self::Object(m) => m.get(key.borrow()),
            _ => None,
        }
    }

    /// Mutable object member lookup by key; other variants yield `None`.
    #[must_use]
    pub fn get_mut(&mut self, key: impl Borrow<str>) -> Option<&mut Value<'a>> {
        match self {
            Self::Object(m) => m.get_mut(key.borrow()),
            _ => None,
        }
    }

    /// Array element lookup by index; other variants yield `None`.
    #[must_use]
    pub fn get_index(&self, index: usize) -> Option<&Value<'a>> {
        match self {
            Self::Array(v) => v.get(index),
            _ => None,
        }
    }

    /// Mutable array element lookup by index; other variants yield `None`.
    #[must_use]
    pub fn get_index_mut(&mut self, index: usize) -> Option<&mut Value<'a>> {
        match self {
            Self::Array(v) => v.get_mut(index),
            _ => None,
        }
    }

    /// Replace `self` with [`Value::Null`] and return the previous value.
    ///
    /// ```
    /// let mut value = solitary_json::Value::U64(7);
    /// assert_eq!(value.take(), solitary_json::Value::U64(7));
    /// assert_eq!(value, solitary_json::Value::Null);
    /// ```
    #[must_use]
    pub fn take(&mut self) -> Value<'a> {
        core::mem::replace(self, Self::Null)
    }

    /// Consume the value and return a `Value<'static>` that owns all its data,
    /// dropping the borrow on the input. Borrowed strings and object keys are
    /// copied into [`Str::Dynamic`]; strings already stored as [`Str::Dynamic`]
    /// move without reallocating.
    ///
    /// Uses an explicit heap stack; container depth does not consume call
    /// stack.
    ///
    /// ```
    /// use solitary_json::{Str, Value, from_str};
    ///
    /// let value = from_str(r#"{"a":"plain","b":"x\ny"}"#).unwrap();
    /// let owned: Value<'static> = value.into_owned();
    /// assert!(matches!(&owned["a"], Value::Str(Str::Dynamic(s)) if s == "plain"));
    /// assert_eq!(owned["b"].as_str(), Some("x\ny"));
    /// ```
    #[must_use]
    pub fn into_owned(self) -> Value<'static> {
        enum Frame<'a> {
            Array {
                out: Vec<Value<'static>>,
                rest: std::vec::IntoIter<Value<'a>>,
            },
            Object {
                out: Map<'static>,
                pending: Option<Str<'static>>,
                rest: IntoIter<'a>,
            },
        }

        // Explicit post-order walk: parser-valid MAX_DEPTH chains must fit a
        // debug test thread's stack.
        let mut stack: Vec<Frame<'_>> = Vec::new();
        let mut current = self;
        let mut result;
        'convert: loop {
            result = match current {
                Value::Null => Value::Null,
                Value::Bool(b) => Value::Bool(b),
                Value::I64(i) => Value::I64(i),
                Value::U64(u) => Value::U64(u),
                Value::F64(f) => Value::F64(f),
                Value::Str(s) => Value::Str(Str::Dynamic(s.into_owned())),
                Value::Array(values) => {
                    let mut rest = values.into_iter();
                    if let Some(first) = rest.next() {
                        stack.push(Frame::Array {
                            out: Vec::with_capacity(rest.len() + 1),
                            rest,
                        });
                        current = first;
                        continue 'convert;
                    }
                    Value::Array(Vec::new())
                },
                Value::Object(members) => {
                    let mut rest = members.into_iter();
                    if let Some((key, first)) = rest.next() {
                        stack.push(Frame::Object {
                            out: Map::with_capacity(rest.len() + 1),
                            pending: Some(Str::Dynamic(key.into_owned())),
                            rest,
                        });
                        current = first;
                        continue 'convert;
                    }
                    Value::Object(Map::new())
                },
            };
            loop {
                let next = {
                    let Some(frame) = stack.last_mut() else {
                        return result;
                    };
                    match frame {
                        Frame::Array { out, rest } => {
                            out.push(result);
                            rest.next()
                        },
                        Frame::Object { out, pending, rest } => {
                            let key = pending.take().expect("pending key");
                            out.insert(key, result);
                            rest.next().map(|(key, value)| {
                                *pending = Some(Str::Dynamic(key.into_owned()));
                                value
                            })
                        },
                    }
                };
                if let Some(value) = next {
                    current = value;
                    continue 'convert;
                }
                let Some(frame) = stack.pop() else {
                    unreachable!()
                };
                result = match frame {
                    Frame::Array { out, .. } => Value::Array(out),
                    Frame::Object { out, .. } => Value::Object(out),
                };
            }
        }
    }
}

impl<'a> Index<&str> for Value<'a> {
    type Output = Value<'a>;

    /// Missing object members and indexing a non-object both yield
    /// [`Value::Null`].
    fn index(&self, key: &str) -> &Self::Output {
        self.get(key).unwrap_or(&Value::Null)
    }
}

impl<'a> Index<usize> for Value<'a> {
    type Output = Value<'a>;

    /// Out-of-range array indices and indexing a non-array both yield
    /// [`Value::Null`].
    fn index(&self, index: usize) -> &Self::Output {
        self.get_index(index).unwrap_or(&Value::Null)
    }
}

impl From<bool> for Value<'_> {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

macro_rules! impl_from_small_int {
    ($($ty:ty),+ => $target:ty, $variant:ident) => {
        $(
            impl From<$ty> for Value<'_> {
                fn from(n: $ty) -> Self {
                    Self::$variant(<$target>::from(n))
                }
            }
        )+
    };
}

impl_from_small_int!(i8, i16, i32 => i64, I64);
impl_from_small_int!(u8, u16, u32 => u64, U64);

impl From<i64> for Value<'_> {
    fn from(i: i64) -> Self {
        Self::I64(i)
    }
}

impl From<u64> for Value<'_> {
    fn from(u: u64) -> Self {
        Self::U64(u)
    }
}

impl From<f32> for Value<'_> {
    fn from(f: f32) -> Self {
        Self::F64(f64::from(f))
    }
}

impl From<f64> for Value<'_> {
    fn from(f: f64) -> Self {
        Self::F64(f)
    }
}

impl<'a> From<Str<'a>> for Value<'a> {
    fn from(s: Str<'a>) -> Self {
        Self::Str(s)
    }
}

impl<'a> From<&'a str> for Value<'a> {
    fn from(s: &'a str) -> Self {
        Self::Str(Str::Static(s))
    }
}

impl From<String> for Value<'_> {
    fn from(s: String) -> Self {
        Self::Str(Str::Dynamic(s))
    }
}

impl<'a> From<Vec<Value<'a>>> for Value<'a> {
    fn from(v: Vec<Value<'a>>) -> Self {
        Self::Array(v)
    }
}

impl<'a> From<Map<'a>> for Value<'a> {
    fn from(m: Map<'a>) -> Self {
        Self::Object(m)
    }
}
