//! Numeric visitor dispatch and wide integer narrowing.

use serde::de::Visitor;

use super::error::{invalid_number, invalid_type_value};
use crate::{
    Result, Value,
    parser::number::{self, NumberKind, ScannedNumber},
};

/// Scan a number at `*pos`, advancing past the token. Shared out of line by
/// scalar, skipped-value, and numeric key paths so their number grammar uses
/// one copy of the scanner.
#[inline(never)]
pub(super) fn scan_number_at(bytes: &[u8], pos: &mut usize) -> Result<ScannedNumber> {
    let scanned = number::scan(bytes, *pos)?;
    *pos = scanned.end;
    Ok(scanned)
}

/// Absolute magnitude limit of `i64::MIN` (`2^63`).
const fn i64_bound() -> u128 {
    (i64::MAX as u128) + 1
}

/// Signed value of a negative magnitude `<= 2^63`.
fn neg_i64(mag: u128) -> i64 {
    debug_assert!(mag <= i64_bound());
    i64::try_from(mag).map_or(i64::MIN, |m| -m)
}

/// Signed value of a negative magnitude `<= 2^127`.
fn neg_i128(mag: u128) -> i128 {
    debug_assert!(mag <= (1_u128 << 127));
    i128::try_from(mag).map_or(i128::MIN, |m| -m)
}

/// Exact value a wide integer literal narrows to for an integer target.
pub(super) enum WideInteger {
    I64(i64),
    I128(i128),
    U64(u64),
    U128(u128),
}

impl WideInteger {
    pub(super) fn visit<'de, V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self {
            Self::I64(i) => visitor.visit_i64(i),
            Self::I128(i) => visitor.visit_i128(i),
            Self::U64(u) => visitor.visit_u64(u),
            Self::U128(u) => visitor.visit_u128(u),
        }
    }
}

/// Narrow an integer literal magnitude to the smallest exact serde visitor
/// form. Negative magnitudes past `i128::MIN` do not fit either signed width.
pub(super) fn narrow_integer(neg: bool, mag: u128) -> Option<WideInteger> {
    if neg {
        if mag <= i64_bound() {
            Some(WideInteger::I64(neg_i64(mag)))
        } else if mag <= (1_u128 << 127) {
            Some(WideInteger::I128(neg_i128(mag)))
        } else {
            None
        }
    } else if let Ok(u) = u64::try_from(mag) {
        Some(WideInteger::U64(u))
    } else {
        Some(WideInteger::U128(mag))
    }
}

/// Integer-target dispatch: exact through 128 bits; integer literals past
/// 128 bits and overflowing float spellings are [`crate::ErrorKind::InvalidNumber`],
/// while finite float spellings reach the visitor as `f64` so serde reports
/// its type error.
pub(super) fn visit_integer_target<'de, V: Visitor<'de>>(
    number: NumberKind,
    bytes: &[u8],
    start: usize,
    end: usize,
    visitor: V,
) -> Result<V::Value> {
    match number {
        NumberKind::U64(u) => visitor.visit_u64(u),
        NumberKind::I64(i) => visitor.visit_i64(i),
        NumberKind::BigInt { neg } => visit_integer_bigint(number, neg, bytes, start, end, visitor),
        NumberKind::Float { .. } => visit_integer_float(number, bytes, start, end, visitor),
    }
}

/// Wide integer tokens reach `i128`/`u128` targets or report `InvalidNumber`.
#[cold]
#[inline(never)]
#[allow(clippy::needless_pass_by_value)] // cold handler keeps the caller's by-value visitor ABI
fn visit_integer_bigint<'de, V: Visitor<'de>>(
    number: NumberKind,
    neg: bool,
    bytes: &[u8],
    start: usize,
    end: usize,
    visitor: V,
) -> Result<V::Value> {
    let invalid = || invalid_number(bytes, start);
    let Some(mag) = number.integer_magnitude(bytes, start, end) else {
        return Err(invalid());
    };
    let Some(integer) = narrow_integer(neg, mag) else {
        return Err(invalid());
    };
    integer.visit(visitor)
}

/// Fraction and exponent spellings reach integer targets as `f64` for the
/// visitor's type error, or fail on overflow.
#[cold]
#[inline(never)]
#[allow(clippy::needless_pass_by_value)] // cold handler keeps the caller's by-value visitor ABI
fn visit_integer_float<'de, V: Visitor<'de>>(
    number: NumberKind,
    bytes: &[u8],
    start: usize,
    end: usize,
    visitor: V,
) -> Result<V::Value> {
    visitor.visit_f64(number.to_f64(bytes, start, end)?)
}

#[allow(clippy::cast_precision_loss)] // integer hints cast exactly as serde's f64 visitor does
pub(super) fn visit_f64_target<'de, V: Visitor<'de>>(
    number: NumberKind,
    bytes: &[u8],
    start: usize,
    end: usize,
    visitor: V,
) -> Result<V::Value> {
    match number {
        NumberKind::U64(u) => visitor.visit_u64(u),
        NumberKind::I64(i) => visitor.visit_i64(i),
        NumberKind::BigInt { .. } | NumberKind::Float { .. } => {
            visitor.visit_f64(number.to_f64(bytes, start, end)?)
        },
    }
}

pub(super) fn visit_f32_target<'de, V: Visitor<'de>>(
    number: NumberKind,
    bytes: &[u8],
    start: usize,
    end: usize,
    visitor: V,
) -> Result<V::Value> {
    match number {
        NumberKind::U64(u) => visitor.visit_u64(u),
        NumberKind::I64(i) => visitor.visit_i64(i),
        NumberKind::BigInt { .. } | NumberKind::Float { .. } => {
            visitor.visit_f32(number.to_f32(bytes, start, end)?)
        },
    }
}

/// `deserialize_any` number dispatch matching DOM variants: `U64` for
/// non-negative integers fitting `u64`, `I64` for negative integers fitting
/// `i64`, `F64` for everything else.
pub(super) fn visit_any_number<'de, V: Visitor<'de>>(
    number: NumberKind,
    bytes: &[u8],
    start: usize,
    end: usize,
    visitor: V,
) -> Result<V::Value> {
    match number {
        NumberKind::U64(u) => visitor.visit_u64(u),
        NumberKind::I64(i) => visitor.visit_i64(i),
        NumberKind::BigInt { .. } | NumberKind::Float { .. } => {
            visitor.visit_f64(number.to_f64(bytes, start, end)?)
        },
    }
}

/// Number/other scalar branch shared by typed integer and float targets.
pub(super) fn visit_scalar_number_target<'de, V: Visitor<'de>>(
    value: Value<'de>,
    visitor: V,
) -> Result<V::Value> {
    match value {
        Value::I64(i) => visitor.visit_i64(i),
        Value::U64(u) => visitor.visit_u64(u),
        Value::F64(f) => visitor.visit_f64(f),
        other => Err(invalid_type_value(&other, &visitor)),
    }
}
