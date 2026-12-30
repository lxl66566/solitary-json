//! Shared helpers for the fuzz targets.

pub mod depth;

use solitary_json::Value;

/// Compare DOMs with NaN-tolerant float equality and ordered object members.
///
/// Non-finite floats serialize as `null`, so a non-finite [`Value::F64`]
/// compares equal to [`Value::Null`] and to another non-finite float. Object
/// members compare key by key in iteration order, matching the documented
/// insertion-order preservation of duplicate-key handling and serialization.
#[must_use]
pub fn dom_eq(a: &Value<'_>, b: &Value<'_>) -> bool {
    match (a, b) {
        (Value::F64(x), Value::F64(y)) => {
            if x.is_finite() && y.is_finite() {
                x == y
            } else {
                !x.is_finite() && !y.is_finite()
            }
        },
        (Value::F64(x), Value::Null) | (Value::Null, Value::F64(x)) => !x.is_finite(),
        (Value::Array(xs), Value::Array(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| dom_eq(x, y))
        },
        (Value::Object(xs), Value::Object(ys)) => {
            xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(ys)
                    .all(|((kx, x), (ky, y))| kx.as_str() == ky.as_str() && dom_eq(x, y))
        },
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use solitary_json::Value;

    use super::dom_eq;

    fn object<const N: usize>(entries: [(&'static str, Value<'static>); N]) -> Value<'static> {
        Value::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }

    #[test]
    fn non_finite_floats_match_null_and_each_other() {
        assert!(dom_eq(&Value::F64(f64::NAN), &Value::Null));
        assert!(dom_eq(&Value::F64(f64::INFINITY), &Value::Null));
        assert!(dom_eq(&Value::F64(f64::NAN), &Value::F64(f64::INFINITY)));
        assert!(!dom_eq(&Value::F64(0.0), &Value::Null));
        assert!(dom_eq(&Value::F64(-0.0), &Value::F64(0.0)));
    }

    #[test]
    fn object_members_compare_in_iteration_order() {
        let first = object([("a", Value::U64(1)), ("b", Value::U64(2))]);
        let reversed = object([("b", Value::U64(2)), ("a", Value::U64(1))]);
        assert!(dom_eq(&first, &first.clone()));
        assert!(!dom_eq(&first, &reversed));
    }
}
