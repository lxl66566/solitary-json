//! Parser-valid maximum nesting must survive every DOM and serde operation in
//! a worker thread (2 MiB on Linux; MSVC debug frames need more, see
//! `common::WORKER_STACK`), including unoptimized debug builds where
//! recursive frames are largest.

mod common;

use common::on_worker;
use solitary_json::{
    MAX_DEPTH, Value, from_str, to_string, to_string_pretty, to_vec, to_vec_pretty,
};

fn array_src() -> String {
    format!("{}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH))
}

fn object_src() -> String {
    format!("{}0{}", "{\"k\":".repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH))
}

fn array_pretty_expected() -> String {
    let mut out = String::from("[");
    for level in 1..MAX_DEPTH {
        out.push('\n');
        out.push_str(&" ".repeat(2 * level));
        out.push('[');
    }
    out.push('\n');
    out.push_str(&" ".repeat(2 * MAX_DEPTH));
    out.push('0');
    for level in (0..MAX_DEPTH).rev() {
        out.push('\n');
        out.push_str(&" ".repeat(2 * level));
        out.push(']');
    }
    out
}

fn object_pretty_expected() -> String {
    let mut out = String::from("{");
    for level in 1..MAX_DEPTH {
        out.push('\n');
        out.push_str(&" ".repeat(2 * level));
        out.push_str("\"k\": {");
    }
    out.push('\n');
    out.push_str(&" ".repeat(2 * MAX_DEPTH));
    out.push_str("\"k\": 0");
    for level in (0..MAX_DEPTH).rev() {
        out.push('\n');
        out.push_str(&" ".repeat(2 * level));
        out.push('}');
    }
    out
}

#[test]
fn compact_serialization_at_max_depth() {
    let array = array_src();
    let array_expected = array.clone();
    on_worker(move || {
        let value = from_str(&array).unwrap();
        assert_eq!(to_string(&value), array_expected);
        assert_eq!(to_vec(&value), array_expected.as_bytes());
    });

    let object = object_src();
    let object_expected = object.clone();
    on_worker(move || {
        let value = from_str(&object).unwrap();
        assert_eq!(to_string(&value), object_expected);
        assert_eq!(to_vec(&value), object_expected.as_bytes());
    });
}

#[test]
fn pretty_serialization_at_max_depth() {
    let array = array_src();
    let array_expected = array_pretty_expected();
    on_worker(move || {
        let value = from_str(&array).unwrap();
        assert_eq!(to_string_pretty(&value), array_expected);
        assert_eq!(to_vec_pretty(&value), array_expected.as_bytes());
    });

    let object = object_src();
    let object_expected = object_pretty_expected();
    on_worker(move || {
        let value = from_str(&object).unwrap();
        assert_eq!(to_string_pretty(&value), object_expected);
        assert_eq!(to_vec_pretty(&value), object_expected.as_bytes());
    });
}

#[test]
fn display_at_max_depth() {
    let array = array_src();
    let compact_expected = array.clone();
    let pretty_expected = array_pretty_expected();
    on_worker(move || {
        let value = from_str(&array).unwrap();
        assert_eq!(format!("{value}"), compact_expected);
        assert_eq!(format!("{value:#}"), pretty_expected);
    });

    let object = object_src();
    let compact_expected = object.clone();
    let pretty_expected = object_pretty_expected();
    on_worker(move || {
        let value = from_str(&object).unwrap();
        assert_eq!(format!("{value}"), compact_expected);
        assert_eq!(format!("{value:#}"), pretty_expected);
    });
}

#[test]
fn into_owned_at_max_depth() {
    let array = array_src();
    let expected = array.clone();
    on_worker(move || {
        let owned: Value<'static> = from_str(&array).unwrap().into_owned();
        assert_eq!(to_string(&owned), expected);
    });

    let object = object_src();
    let expected = object.clone();
    on_worker(move || {
        let owned: Value<'static> = from_str(&object).unwrap().into_owned();
        assert_eq!(to_string(&owned), expected);
    });
}

#[test]
fn clone_and_eq_at_max_depth() {
    let array = array_src();
    let array_other = format!("{}1{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    on_worker(move || {
        let value = from_str(&array).unwrap();
        let copy = value.clone();
        assert_eq!(value, copy);
        assert_eq!(copy, value);
        let other = from_str(&array_other).unwrap();
        assert_ne!(value, other);
    });

    let object = object_src();
    let object_other = format!("{}1{}", "{\"k\":".repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH));
    on_worker(move || {
        let value = from_str(&object).unwrap();
        let copy = value.clone();
        assert_eq!(value, copy);
        assert_eq!(copy, value);
        let other = from_str(&object_other).unwrap();
        assert_ne!(value, other);
    });
}

#[test]
fn drop_at_max_depth() {
    let array = array_src();
    on_worker(move || {
        drop(from_str(&array).unwrap());
    });

    let object = object_src();
    on_worker(move || {
        drop(from_str(&object).unwrap());
    });
}

#[cfg(feature = "serde")]
#[test]
fn serde_serialization_at_max_depth() {
    let array = array_src();
    let compact_expected = array.clone();
    let pretty_expected = array_pretty_expected();
    on_worker(move || {
        let value = from_str(&array).unwrap();
        assert_eq!(
            solitary_json::ser::to_string(&value).unwrap(),
            compact_expected
        );
        assert_eq!(
            solitary_json::ser::to_vec(&value).unwrap(),
            compact_expected.as_bytes()
        );
        assert_eq!(
            solitary_json::ser::to_string_pretty(&value).unwrap(),
            pretty_expected
        );
        assert_eq!(
            solitary_json::ser::to_vec_pretty(&value).unwrap(),
            pretty_expected.as_bytes()
        );
    });

    let object = object_src();
    let compact_expected = object.clone();
    let pretty_expected = object_pretty_expected();
    on_worker(move || {
        let value = from_str(&object).unwrap();
        assert_eq!(
            solitary_json::ser::to_string(&value).unwrap(),
            compact_expected
        );
        assert_eq!(
            solitary_json::ser::to_vec(&value).unwrap(),
            compact_expected.as_bytes()
        );
        assert_eq!(
            solitary_json::ser::to_string_pretty(&value).unwrap(),
            pretty_expected
        );
        assert_eq!(
            solitary_json::ser::to_vec_pretty(&value).unwrap(),
            pretty_expected.as_bytes()
        );
    });
}
