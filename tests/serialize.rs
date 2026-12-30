//! Exact-output and strict-validity tests for the DOM serializer.
#![allow(clippy::items_after_statements)]

use std::fmt::Write as _;

use rand::{prelude::*, rngs::StdRng};
use solitary_json::{
    MAX_DEPTH, Map, Str, Value, to_string, to_string_pretty, to_vec, to_vec_pretty,
};

fn object(pairs: impl IntoIterator<Item = (&'static str, Value<'static>)>) -> Value<'static> {
    Value::Object(
        pairs
            .into_iter()
            .map(|(k, v)| (Str::Static(k), v))
            .collect::<Map<'_>>(),
    )
}

/// Convert a DOM value to the `serde_json` reference model; non-finite floats
/// map to `Null` because strict JSON serializes them as `null`.
fn to_serde(value: &Value<'_>) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::I64(n) => (*n).into(),
        Value::U64(n) => (*n).into(),
        Value::F64(n) => {
            if n.is_finite() {
                serde_json::Number::from_f64(*n)
                    .map(serde_json::Value::Number)
                    .expect("finite float")
            } else {
                serde_json::Value::Null
            }
        },
        Value::Str(s) => serde_json::Value::String(s.as_str().to_owned()),
        Value::Array(items) => serde_json::Value::Array(items.iter().map(to_serde).collect()),
        Value::Object(members) => serde_json::Value::Object(
            members
                .iter()
                .map(|(k, v)| (k.as_str().to_owned(), to_serde(v)))
                .collect(),
        ),
    }
}

#[test]
fn scalars() {
    assert_eq!(to_string(&Value::Null), "null");
    assert_eq!(to_string(&Value::Bool(true)), "true");
    assert_eq!(to_string(&Value::Bool(false)), "false");
    assert_eq!(to_string(&Value::I64(0)), "0");
    assert_eq!(to_string(&Value::I64(-1)), "-1");
    assert_eq!(to_string(&Value::I64(i64::MIN)), "-9223372036854775808");
    assert_eq!(to_string(&Value::I64(i64::MAX)), "9223372036854775807");
    assert_eq!(to_string(&Value::U64(0)), "0");
    assert_eq!(to_string(&Value::U64(u64::MAX)), "18446744073709551615");
    assert_eq!(to_string(&Value::F64(0.0)), "0.0");
    assert_eq!(to_string(&Value::F64(-0.0)), "-0.0");
    assert_eq!(to_string(&Value::F64(2.0)), "2.0");
    assert_eq!(to_string(&Value::F64(0.15625)), "0.15625");
    assert_eq!(to_string(&Value::F64(1e300)), "1e+300");
    assert_eq!(to_string(&Value::F64(5e-324)), "5e-324");
    for value in [Value::I64(i64::MIN), Value::U64(u64::MAX), Value::F64(-0.0)] {
        assert_eq!(
            to_string(&value),
            serde_json::to_string(&to_serde(&value)).unwrap()
        );
    }
}

#[test]
fn float_formatting_edges_match_serde_json() {
    let values = [
        0.0,
        -0.0,
        0.1,
        -0.1,
        1.0 / 3.0,
        0.15625,
        1e-7,
        1e20,
        1e300,
        f64::MAX,
        f64::MIN,
        f64::MIN_POSITIVE,
        5e-324,
        9_007_199_254_740_992.0,
        16_777_217.0,
    ];
    for n in values {
        let value = Value::F64(n);
        let expected = serde_json::to_string(&n).unwrap();
        assert_eq!(to_string(&value), expected, "value {n}");
        assert_eq!(
            to_string_pretty(&value),
            serde_json::to_string_pretty(&n).unwrap(),
            "value {n}"
        );
    }
}

#[test]
fn non_finite_floats_emit_null() {
    for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let value = Value::F64(n);
        assert_eq!(to_string(&value), "null");
        assert_eq!(to_string_pretty(&value), "null");
        assert_eq!(format!("{value}"), "null");
        assert_eq!(format!("{value:#}"), "null");
    }
    let value = object([
        ("nan", Value::F64(f64::NAN)),
        ("inf", Value::F64(f64::INFINITY)),
        ("ninf", Value::F64(f64::NEG_INFINITY)),
    ]);
    assert_eq!(to_string(&value), r#"{"nan":null,"inf":null,"ninf":null}"#);
    assert_eq!(
        to_string_pretty(&value),
        "{\n  \"nan\": null,\n  \"inf\": null,\n  \"ninf\": null\n}"
    );
    let floats = Value::Array(vec![
        Value::F64(f64::NAN),
        Value::F64(f64::INFINITY),
        Value::F64(f64::NEG_INFINITY),
        Value::F64(1.5),
    ]);
    assert_eq!(to_string(&floats), "[null,null,null,1.5]");
    assert_eq!(
        to_string(&Value::Array(vec![
            Value::F64(f64::NAN),
            Value::F64(f64::INFINITY),
        ])),
        "[null,null]"
    );
    assert!(serde_json::from_str::<serde_json::Value>(&to_string(&value)).is_ok());

    // The fused two-float array path falls back when either value is
    // non-finite.
    let pairs = Value::Array(vec![
        Value::I64(0),
        Value::Array(vec![Value::F64(f64::NAN), Value::F64(1.5)]),
        Value::Array(vec![Value::F64(2.5), Value::F64(f64::INFINITY)]),
        Value::Array(vec![Value::F64(f64::NEG_INFINITY), Value::F64(f64::NAN)]),
    ]);
    let expected = serde_json::to_string(&to_serde(&pairs)).unwrap();
    assert_eq!(expected, "[0,[null,1.5],[2.5,null],[null,null]]");
    assert_eq!(to_string(&pairs), expected);
    assert_eq!(
        to_string_pretty(&pairs),
        serde_json::to_string_pretty(&to_serde(&pairs)).unwrap()
    );
    assert_eq!(format!("{pairs}"), expected);
}

#[test]
fn string_escapes() {
    let ser = |s: &str| to_string(&Value::Str(Str::Static(s)));
    assert_eq!(ser(""), r#""""#);
    assert_eq!(ser("plain"), r#""plain""#);
    assert_eq!(ser("quote\"inside"), r#""quote\"inside""#);
    assert_eq!(ser("back\\slash"), r#""back\\slash""#);
    assert_eq!(ser("\u{8}\t\n\u{c}\r"), r#""\b\t\n\f\r""#);
    assert_eq!(ser("\u{0}"), r#""\u0000""#);
    assert_eq!(ser("\u{1}"), r#""\u0001""#);
    assert_eq!(ser("\u{1f}"), r#""\u001f""#);
    // Only mandatory escapes: solidus and non-ASCII stay raw.
    assert_eq!(ser("a/b"), "\"a/b\"");
    assert_eq!(ser("\u{7f}"), "\"\u{7f}\"");
    assert_eq!(ser("a\u{2028}b\u{2029}c"), "\"a\u{2028}b\u{2029}c\"");
    assert_eq!(ser("héllo → 😀"), "\"héllo → 😀\"");
    assert_eq!(ser("é\té"), "\"é\\té\"");

    // Every C0 control matches serde_json's escaping.
    let all_controls: String = (0u8..0x20).map(char::from).collect();
    assert_eq!(
        ser(&all_controls),
        serde_json::to_string(&all_controls).unwrap()
    );

    // Escapes in object keys take the same path.
    let keyed = Value::Object(
        [(
            Str::Dynamic("k\"e\ny\tz\u{1}".to_owned()),
            Value::Str(Str::Static("v")),
        )]
        .into_iter()
        .collect::<Map<'_>>(),
    );
    assert_eq!(
        to_string(&keyed),
        serde_json::to_string(&to_serde(&keyed)).unwrap()
    );
    assert_eq!(
        to_string_pretty(&keyed),
        serde_json::to_string_pretty(&to_serde(&keyed)).unwrap()
    );
}

/// Escapes and clean strings at every alignment across the short, overlapping
/// word, and SIMD scan boundaries.
#[test]
fn string_scan_path_boundaries_match_serde_json() {
    let ser = |s: &str| to_string(&Value::Str(Str::Static(s)));
    for len in 0..=40 {
        let clean = "x".repeat(len);
        assert_eq!(ser(&clean), serde_json::to_string(&clean).unwrap());
        for pos in 0..len {
            for escape in ['"', '\\', '\n', '\u{1}'] {
                let mut s = "a".repeat(len);
                s.insert(pos, escape);
                assert_eq!(ser(&s), serde_json::to_string(&s).unwrap(), "{s:?}");
            }
        }
    }
    // Object keys take the same reserved clean/dirty copy path.
    for len in 0..=8 {
        let clean = "k".repeat(len);
        let mut members = Map::new();
        members.insert(Str::Dynamic(clean.clone()), Value::Bool(true));
        let value = Value::Object(members);
        let expected = serde_json::Map::from_iter([(clean, serde_json::Value::Bool(true))]);
        assert_eq!(to_string(&value), serde_json::to_string(&expected).unwrap());
        for pos in 0..len {
            for escape in ['"', '\\', '\n', '\u{1}'] {
                let mut key = "k".repeat(len);
                key.insert(pos, escape);
                let mut members = Map::new();
                members.insert(Str::Dynamic(key.clone()), Value::Bool(true));
                let value = Value::Object(members);
                let expected = serde_json::Map::from_iter([(key, serde_json::Value::Bool(true))]);
                assert_eq!(
                    to_string(&value),
                    serde_json::to_string(&expected).unwrap(),
                    "{value:?}"
                );
            }
        }
    }
    for len in 0..=130 {
        let clean = "x".repeat(len);
        assert_eq!(ser(&clean), serde_json::to_string(&clean).unwrap());
        if len >= 2 {
            let mut tail = "x".repeat(len - 1);
            tail.push('"');
            assert_eq!(ser(&tail), serde_json::to_string(&tail).unwrap());
            let mut mid = "x".repeat(len);
            mid.insert(len / 2, '\n');
            assert_eq!(ser(&mid), serde_json::to_string(&mid).unwrap());
        }
    }
    for n in 0..24 {
        let multibyte = "éx".repeat(n);
        assert_eq!(ser(&multibyte), format!("\"{multibyte}\""));
        let quote = format!("{}\"{}", "a".repeat(n), "b".repeat(16));
        assert_eq!(
            ser(&quote),
            format!("\"{}\\\"{}\"", "a".repeat(n), "b".repeat(16))
        );
        let control = format!("{}\n{}", "a".repeat(n), "b".repeat(16));
        assert_eq!(
            ser(&control),
            format!("\"{}\\n{}\"", "a".repeat(n), "b".repeat(16))
        );
    }
    // Exact short, eight-byte and mid word lengths with high-bit UTF-8 bytes
    // around clean and dirty lanes.
    for s in [
        "éééé",
        "éééé\"",
        "é\"ééé",
        "ééééé",
        "ééééé\"",
        "éééé\u{1}ééé",
        "éééééééé",
    ] {
        assert_eq!(ser(s), serde_json::to_string(s).unwrap(), "{s:?}");
    }
}

/// Extreme dirty-string distributions: one escape inside a multi-megabyte
/// string, every byte a six-byte escape, and long clean runs between escapes.
#[test]
fn dirty_string_extreme_distributions() {
    let ser = |s: &str| to_string(&Value::Str(Str::Static(s)));
    let single = format!("{}\"{}", "a".repeat(1 << 20), "b".repeat(1 << 20));
    let all_six_byte = "\u{1}".repeat(1 << 12);
    let spread = format!(
        "{}\n{}\"{}\\{}\u{2}{}",
        "a".repeat(1000),
        "b".repeat(1000),
        "c".repeat(1000),
        "d".repeat(1000),
        "e".repeat(1000)
    );
    for s in [&single, &all_six_byte, &spread] {
        let text = ser(s);
        assert_eq!(text, serde_json::to_string(s).unwrap(), "len {}", s.len());
        assert_eq!(
            serde_json::from_str::<String>(&text).unwrap(),
            *s,
            "roundtrip"
        );
    }
}

/// Dirty strings and keys around the direct worst-case reservation boundary
/// must match serde_json through the DOM writers and both Display layouts.
#[test]
fn long_dirty_strings_and_keys_match_serde_json() {
    let lengths = [511usize, 512, 513, 1024, 1025];
    let positions = [0usize, 7, 33];
    for len in lengths {
        for pos in positions {
            let mut text = "a".repeat(len);
            text.insert(pos, '\t');
            text.push_str("\u{e9}\u{2192}");
            let value = Value::Str(Str::Dynamic(text.clone()));
            let expected = serde_json::to_string(&text).unwrap();
            assert_eq!(to_string(&value), expected, "string len {len} pos {pos}");
            assert_eq!(format!("{value}"), expected);
            assert_eq!(
                to_string_pretty(&value),
                serde_json::to_string_pretty(&text).unwrap()
            );
            assert_eq!(
                format!("{value:#}"),
                serde_json::to_string_pretty(&text).unwrap()
            );

            let mut members = Map::new();
            for i in 0..5 {
                let key = format!("{}k{i}\t\u{e9}", "k".repeat(len));
                let item = match i {
                    0 => Value::Bool(false),
                    1 => Value::Array(vec![]),
                    2 => Value::Object(Map::new()),
                    3 | 4 => Value::U64(123_456_789),
                    _ => unreachable!(),
                };
                members.insert(Str::Dynamic(key), item);
            }
            let object = Value::Object(members);
            let expected = to_serde(&object);
            let compact = serde_json::to_string(&expected).unwrap();
            let pretty = serde_json::to_string_pretty(&expected).unwrap();
            assert_eq!(to_string(&object), compact, "key len {len} pos {pos}");
            assert_eq!(to_string_pretty(&object), pretty);
            assert_eq!(format!("{object}"), compact);
            assert_eq!(format!("{object:#}"), pretty);
        }
    }
}

#[test]
fn nesting_and_containers() {
    assert_eq!(to_string(&Value::Array(vec![])), "[]");
    assert_eq!(to_string(&object([])), "{}");
    assert_eq!(to_string(&Value::Array(vec![Value::I64(1)])), "[1]");
    let nested = Value::Array(vec![
        Value::I64(1),
        Value::Array(vec![Value::Bool(true), Value::Null]),
        object([("k", Value::F64(-0.5))]),
    ]);
    assert_eq!(to_string(&nested), r#"[1,[true,null],{"k":-0.5}]"#);
    // Insertion order is preserved.
    assert_eq!(
        to_string(&object([
            ("z", Value::I64(26)),
            ("a", Value::I64(1)),
            ("m", Value::I64(13)),
        ])),
        r#"{"z":26,"a":1,"m":13}"#
    );
}

#[test]
fn to_vec_matches_to_string() {
    let value = object([("k", Value::Str(Str::Static("v\"")))]);
    assert_eq!(to_vec(&value), to_string(&value).into_bytes());
    assert_eq!(to_vec_pretty(&value), to_string_pretty(&value).into_bytes());
}

fn sample() -> Value<'static> {
    Value::Array(vec![
        Value::Null,
        Value::Bool(true),
        Value::Bool(false),
        Value::I64(i64::MIN),
        Value::I64(-42),
        Value::U64(u64::from(u32::MAX)),
        Value::U64(u64::MAX),
        Value::F64(-0.0),
        Value::F64(0.15625),
        Value::F64(-2.5e-8),
        Value::F64(1e300),
        Value::F64(f64::NAN),
        Value::Str(Str::Static("plain")),
        Value::Str(Str::Dynamic(String::from(
            "with \"quotes\" and \\ backslash",
        ))),
        Value::Str(Str::Static("tab\tnewline\ncr\r")),
        Value::Str(Str::Static("\u{0}\u{1f}\u{7f}")),
        Value::Str(Str::Static("héllo → 😀")),
        Value::Str(Str::Static("linesep\u{2028}\u{2029}chars")),
        Value::Array(vec![]),
        Value::Array(vec![
            Value::I64(1),
            Value::Array(vec![Value::F64(2.0)]),
            object([("inner", Value::Bool(false))]),
        ]),
        object([
            ("", Value::I64(0)),
            ("z", Value::I64(26)),
            ("a", Value::U64(1)),
            (
                "nested",
                object([("deep", Value::Array(vec![Value::Null]))]),
            ),
        ]),
    ])
}

#[test]
fn pretty_formatting() {
    assert_eq!(to_string_pretty(&Value::Null), "null");
    assert_eq!(to_string_pretty(&Value::Array(vec![])), "[]");
    assert_eq!(to_string_pretty(&object([])), "{}");
    let value = object([
        ("empty", Value::Array(vec![])),
        ("one", Value::I64(1)),
        (
            "nested",
            Value::Array(vec![object([("deep", Value::Bool(true))])]),
        ),
    ]);
    assert_eq!(
        to_string_pretty(&value),
        concat!(
            "{\n",
            "  \"empty\": [],\n",
            "  \"one\": 1,\n",
            "  \"nested\": [\n",
            "    {\n",
            "      \"deep\": true\n",
            "    }\n",
            "  ]\n",
            "}"
        )
    );
}

#[test]
fn compact_and_pretty_match_serde_json() {
    let value = sample();
    let expected = to_serde(&value);
    assert_eq!(to_string(&value), serde_json::to_string(&expected).unwrap());
    assert_eq!(
        to_string_pretty(&value),
        serde_json::to_string_pretty(&expected).unwrap()
    );
    assert_eq!(
        String::from_utf8(to_vec(&value)).unwrap(),
        serde_json::to_string(&expected).unwrap()
    );
    assert_eq!(
        String::from_utf8(to_vec_pretty(&value)).unwrap(),
        serde_json::to_string_pretty(&expected).unwrap()
    );
}

#[test]
fn display_matches_to_string() {
    let value = sample();
    assert_eq!(format!("{value}"), to_string(&value));
    assert_eq!(format!("{value:#}"), to_string_pretty(&value));
}

/// `Display` streams through a chunked sink; a chunk boundary may split a
/// multi-byte sequence, so long multibyte output must still format correctly.
#[test]
fn display_streams_long_multibyte_output() {
    let value = Value::Str(Str::Dynamic(format!("x{}", "é".repeat(2000))));
    assert_eq!(format!("{value}"), to_string(&value));
}

struct FailingWrite {
    ok_calls: usize,
}

impl std::fmt::Write for FailingWrite {
    fn write_str(&mut self, _s: &str) -> std::fmt::Result {
        if self.ok_calls == 0 {
            return Err(std::fmt::Error);
        }
        self.ok_calls -= 1;
        Ok(())
    }
}

/// A formatter that fails mid-stream must surface `Err(fmt::Error)` instead
/// of panicking or hanging once the sink buffer stays full.
#[test]
fn display_survives_formatter_failure() {
    const CHUNK: usize = 1024;
    let array = Value::Array(vec![Value::I64(1); 4 * CHUNK]);
    assert!(to_string(&array).len() > 4 * CHUNK);
    let string = Value::Str(Str::Dynamic("x".repeat(6 * CHUNK)));
    let panic_path = Value::Array(
        [
            Value::Str(Str::Dynamic("x".repeat(CHUNK - 3))),
            Value::Str(Str::Static("")),
        ]
        .into_iter()
        .chain((0..2400).map(Value::I64))
        .collect(),
    );
    assert!(to_string(&panic_path).len() > 4 * CHUNK);
    for (label, value) in [
        ("array", &array),
        ("string", &string),
        ("panic path", &panic_path),
    ] {
        for ok_calls in 0..4 {
            let mut target = FailingWrite { ok_calls };
            let result = write!(target, "{value}");
            assert_eq!(
                result,
                Err(std::fmt::Error),
                "{label}, ok_calls = {ok_calls}"
            );
        }
    }
}

/// The DOM walker keeps sixteen frames inline before spilling to the heap;
/// nesting across that boundary must resume parent containers with the right
/// firstness and remaining items on both compact and pretty paths.
#[test]
fn mixed_nesting_across_inline_frame_boundary_matches_serde_json() {
    fn nested(depth: u8) -> Value<'static> {
        if depth == 0 {
            return Value::Str(Str::Static("leaf\t\"\\é"));
        }
        let child = nested(depth - 1);
        if depth % 2 == 0 {
            Value::Array(vec![
                Value::I64(i64::from(depth)),
                child,
                Value::F64(1.5),
                Value::Null,
            ])
        } else {
            let mut members = Map::new();
            members.insert(Str::Static("head"), Value::Bool(true));
            members.insert(Str::Static("child"), child);
            members.insert(Str::Static("t\nil"), Value::Str(Str::Static("x\ny")));
            Value::Object(members)
        }
    }
    for depth in 12..=22u8 {
        let value = nested(depth);
        let expected = to_serde(&value);
        let compact = serde_json::to_string(&expected).unwrap();
        let pretty = serde_json::to_string_pretty(&expected).unwrap();
        assert_eq!(to_string(&value), compact, "compact depth {depth}");
        assert_eq!(to_vec(&value), compact.as_bytes(), "to_vec depth {depth}");
        assert_eq!(to_string_pretty(&value), pretty, "pretty depth {depth}");
        assert_eq!(
            to_vec_pretty(&value),
            pretty.as_bytes(),
            "to_vec_pretty depth {depth}"
        );
        assert_eq!(format!("{value}"), compact, "display depth {depth}");
        assert_eq!(format!("{value:#}"), pretty, "display pretty depth {depth}");
    }
}

/// Pretty indentation uses a static space cache sized for [`MAX_DEPTH`];
/// depths past its boundary must still produce the exact two-spaces-per-level
/// layout.
#[test]
fn pretty_indent_deep_nesting() {
    fn expected(depth: usize) -> String {
        let mut out = String::from("[");
        for level in 1..depth {
            out.push('\n');
            out.push_str(&" ".repeat(2 * level));
            out.push('[');
        }
        out.push('\n');
        out.push_str(&" ".repeat(2 * depth));
        out.push('1');
        for level in (0..depth).rev() {
            out.push('\n');
            out.push_str(&" ".repeat(2 * level));
            out.push(']');
        }
        out
    }
    for depth in [2, 65, 70, MAX_DEPTH + 1] {
        let mut value = Value::I64(1);
        for _ in 0..depth {
            value = Value::Array(vec![value]);
        }
        assert_eq!(to_string_pretty(&value), expected(depth), "depth = {depth}");
        assert_eq!(
            format!("{value:#}"),
            expected(depth),
            "display depth = {depth}"
        );
    }
}

#[test]
fn compact_deep_nesting() {
    const DEPTH: usize = 512;
    let mut value = Value::I64(7);
    for _ in 0..DEPTH {
        value = Value::Array(vec![value]);
    }
    let expected = format!("{}7{}", "[".repeat(DEPTH), "]".repeat(DEPTH));
    assert_eq!(to_string(&value), expected);
    assert_eq!(format!("{value}"), expected);
}

fn random_string(rng: &mut StdRng) -> String {
    const POOL: &[char] = &[
        'a', 'Z', '0', ' ', '"', '\\', '/', '\u{0}', '\u{1}', '\u{1f}', '\u{8}', '\t', '\n',
        '\u{c}', '\r', '\u{7f}', 'é', '→', '😀', '\u{2028}', '\u{2029}',
    ];
    if rng.random_bool(0.25) {
        let len = rng.random_range(0..24);
        return "x".repeat(len);
    }
    let len = rng.random_range(0..12);
    (0..len)
        .map(|_| POOL[rng.random_range(0..POOL.len())])
        .collect()
}

fn random_value(rng: &mut StdRng, depth: usize) -> Value<'static> {
    const FLOATS: &[f64] = &[
        0.0,
        -0.0,
        0.1,
        -0.5,
        1.0 / 3.0,
        1e300,
        f64::MIN_POSITIVE,
        5e-324,
        f64::MAX,
        16_777_217.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    let leaf = depth == 0 || rng.random_bool(0.45);
    if leaf {
        return match rng.random_range(0..7) {
            0 => Value::Null,
            1 => Value::Bool(rng.random()),
            2 => Value::I64(rng.random()),
            3 => Value::U64(rng.random()),
            4 => Value::F64(FLOATS[rng.random_range(0..FLOATS.len())]),
            5 => Value::F64(rng.random_range(-1e6..1e6)),
            _ => Value::Str(Str::Dynamic(random_string(rng))),
        };
    }
    if rng.random_bool(0.5) {
        let len = rng.random_range(0..5);
        Value::Array((0..len).map(|_| random_value(rng, depth - 1)).collect())
    } else {
        let len = rng.random_range(0..5);
        let mut map = Map::new();
        for _ in 0..len {
            map.insert(
                Str::Dynamic(random_string(rng)),
                random_value(rng, depth - 1),
            );
        }
        Value::Object(map)
    }
}

/// Random DOMs covering every variant must produce strict JSON, round-trip
/// through `serde_json` as the reference parser, and match `serde_json`'s
/// exact compact and pretty bytes.
#[test]
fn random_values_are_valid_and_match_serde_json() {
    let mut rng = StdRng::seed_from_u64(0x5eed_5eed);
    for case in 0..400 {
        let value = random_value(&mut rng, 4);
        let compact = to_string(&value);
        let pretty = to_string_pretty(&value);
        assert_eq!(format!("{value}"), compact, "case {case}");
        assert_eq!(format!("{value:#}"), pretty, "case {case}");
        assert_eq!(to_vec(&value), compact.as_bytes(), "case {case}");
        assert_eq!(to_vec_pretty(&value), pretty.as_bytes(), "case {case}");

        let parsed: serde_json::Value = serde_json::from_str(&compact)
            .unwrap_or_else(|e| panic!("case {case}: {e}: {compact}"));
        let parsed_pretty: serde_json::Value =
            serde_json::from_str(&pretty).unwrap_or_else(|e| panic!("case {case}: {e}: {pretty}"));
        assert_eq!(parsed, parsed_pretty, "case {case}");

        let expected = to_serde(&value);
        assert_eq!(
            compact,
            serde_json::to_string(&expected).unwrap(),
            "case {case}"
        );
        assert_eq!(
            pretty,
            serde_json::to_string_pretty(&expected).unwrap(),
            "case {case}"
        );
    }
}

/// Repeated non-negative integers go through the per-serialization digit
/// memo; shared slots, negatives and out-of-range unsigned values must all
/// reproduce the reference decimal text.
#[test]
fn integer_format_boundaries_match_serde_json() {
    let magnitudes: [u64; 30] = [
        0,
        1,
        9,
        10,
        99,
        100,
        999,
        1_000,
        9_999,
        10_000,
        99_999,
        100_000,
        999_999,
        1_000_000,
        9_999_999,
        10_000_000,
        99_999_999,
        100_000_000,
        999_999_999,
        1_000_000_000,
        9_999_999_999,
        99_999_999_999,
        999_999_999_999,
        9_999_999_999_999,
        99_999_999_999_999,
        999_999_999_999_999,
        9_999_999_999_999_999,
        10_000_000_000_000_000,
        99_999_999_999_999_999,
        u64::MAX,
    ];
    let mut items = Vec::new();
    let mut expected_items = Vec::new();
    for &magnitude in &magnitudes {
        let unsigned = Value::U64(magnitude);
        assert_eq!(
            to_string(&unsigned),
            serde_json::to_string(&to_serde(&unsigned)).unwrap()
        );
        let unsigned_json = serde_json::Value::from(magnitude);
        if let Ok(magnitude) = i64::try_from(magnitude) {
            let signed = Value::I64(-magnitude);
            assert_eq!(
                to_string(&signed),
                serde_json::to_string(&to_serde(&signed)).unwrap()
            );
            expected_items.push(serde_json::Value::from(-magnitude));
            items.push(signed);
        }
        for _ in 0..3 {
            expected_items.push(unsigned_json.clone());
            items.push(unsigned.clone());
        }
    }
    let array = Value::Array(items.clone());
    let expected = serde_json::Value::Array(expected_items.clone());
    let compact = serde_json::to_string(&expected).unwrap();
    assert_eq!(to_string(&array), compact);
    assert_eq!(to_vec(&array), compact.as_bytes());
    let pretty = serde_json::to_string_pretty(&expected).unwrap();
    assert_eq!(to_string_pretty(&array), pretty);
    assert_eq!(to_vec_pretty(&array), pretty.as_bytes());

    let mut object = Map::new();
    let mut expected_object = serde_json::Map::new();
    for (index, value) in items.into_iter().enumerate() {
        let key = format!("k{index:04}");
        expected_object.insert(key.clone(), to_serde(&value));
        object.insert(Str::Dynamic(key), value);
    }
    let object = Value::Object(object);
    assert_eq!(
        to_string(&object),
        serde_json::to_string(&serde_json::Value::Object(expected_object)).unwrap()
    );
}

#[test]
fn repeated_integers_with_memo_collisions() {
    let nums: [i64; 14] = [
        0,
        1,
        129,
        257,
        1025,
        -1,
        -129,
        i64::MIN,
        i64::MAX,
        1_234_567_890_123_456,
        123_456_789,
        1,
        0,
        1025,
    ];
    let mut pairs = Vec::new();
    let mut expected = serde_json::Map::new();
    let mut i = 0usize;
    for &n in &nums {
        for _ in 0..8 {
            let key = format!("k{i:04}");
            let value = if n >= 0 {
                Value::U64(n.cast_unsigned())
            } else {
                Value::I64(n)
            };
            let number = if n >= 0 {
                serde_json::Value::from(n.cast_unsigned())
            } else {
                serde_json::Value::from(n)
            };
            pairs.push((Str::Dynamic(key.clone()), value));
            expected.insert(key, number);
            i += 1;
        }
    }
    for _ in 0..8 {
        let key = format!("k{i:04}");
        pairs.push((Str::Dynamic(key.clone()), Value::U64(u64::MAX)));
        expected.insert(key, serde_json::Value::from(u64::MAX));
        i += 1;
    }
    let value = Value::Object(pairs.into_iter().collect());
    let expected = serde_json::Value::Object(expected);
    assert_eq!(to_string(&value), serde_json::to_string(&expected).unwrap());
}

fn large_object(prefix: &str, count: usize) -> Value<'static> {
    let mut members = Map::new();
    for i in 0..count {
        members.insert(
            Str::Dynamic(format!("{prefix}{i}")),
            Value::U64(u64::try_from(i).unwrap()),
        );
    }
    Value::Object(members)
}

fn check_dom_serializers_match_serde_json(value: &Value<'_>, label: &str) {
    let expected = to_serde(value);
    let compact = serde_json::to_string(&expected).unwrap();
    let pretty = serde_json::to_string_pretty(&expected).unwrap();
    assert_eq!(to_string(value), compact, "compact {label}");
    assert_eq!(to_vec(value), compact.as_bytes(), "to_vec {label}");
    assert_eq!(to_string_pretty(value), pretty, "pretty {label}");
    assert_eq!(
        to_vec_pretty(value),
        pretty.as_bytes(),
        "to_vec_pretty {label}"
    );
    assert_eq!(format!("{value}"), compact, "display {label}");
    assert_eq!(format!("{value:#}"), pretty, "display pretty {label}");
}

#[test]
fn object_sizes_and_representations_match_serde_json() {
    let large_empty = Value::Object(Map::with_capacity(32));
    check_dom_serializers_match_serde_json(&large_empty, "large empty");

    let mut large_few = Map::with_capacity(32);
    large_few.insert(
        Str::Static("first"),
        Value::Array(vec![Value::U64(1), Value::I64(-2)]),
    );
    large_few.insert(
        Str::Dynamic(String::from("last\t")),
        Value::Object(Map::with_capacity(32)),
    );
    check_dom_serializers_match_serde_json(&Value::Object(large_few), "large few");

    for count in [0usize, 1, 2, 8, 9, 10, 11, 32] {
        let mut members = Map::new();
        for i in 0..count {
            let key = if i % 3 == 0 {
                format!("k{i}\t\"")
            } else {
                format!("k{i}")
            };
            members.insert(Str::Dynamic(key), Value::U64(u64::try_from(i).unwrap()));
        }
        check_dom_serializers_match_serde_json(&Value::Object(members), &format!("count {count}"));
    }
}

fn large_with_children(tag: &str) -> Value<'static> {
    let mut members = Map::new();
    for i in 0..12usize {
        let key = format!("{tag}{i}");
        let value = match i {
            0 => large_object(&format!("{tag}_first"), 10),
            5 => Value::Array(vec![
                large_object(&format!("{tag}_mid"), 10),
                Value::Str(Str::Static("leaf\t\"\\é")),
            ]),
            11 => Value::Object(Map::with_capacity(32)),
            _ => Value::F64(if i % 2 == 0 {
                1.5
            } else {
                -0.0
            }),
        };
        members.insert(Str::Dynamic(key), value);
    }
    Value::Object(members)
}

#[test]
fn large_objects_with_nested_children_resume_frames() {
    let value = large_with_children("p");
    check_dom_serializers_match_serde_json(&value, "nested large");
}

#[test]
fn large_object_frames_resume_across_inline_stack_and_match_serde_json() {
    fn nested(depth: u8) -> Value<'static> {
        if depth == 0 {
            return Value::Str(Str::Static("leaf\t\"\\é"));
        }
        let child_index = match depth % 3 {
            0 => 0usize,
            1 => 5,
            _ => 11,
        };
        let mut child = Some(nested(depth - 1));
        let mut members = Map::new();
        for i in 0..12usize {
            let key = format!("d{depth}_{i}");
            let value = if i == child_index {
                child.take().expect("child inserted once")
            } else if i % 4 == 0 {
                Value::Null
            } else {
                Value::U64(u64::try_from(i).unwrap())
            };
            members.insert(Str::Dynamic(key), value);
        }
        Value::Object(members)
    }
    for depth in 16..=20u8 {
        let value = nested(depth);
        check_dom_serializers_match_serde_json(&value, &format!("depth {depth}"));
    }
}

#[test]
fn parsed_large_object_duplicates_keep_first_order_last_value() {
    let mut source = String::from("{");
    for i in 0..12 {
        write!(source, "\"k{i}\":{i},").unwrap();
    }
    source.push_str("\"k0\":100,\"k11\":110}");
    let value = solitary_json::from_str(&source).unwrap();
    let reference: serde_json::Value = serde_json::from_str(&source).unwrap();
    let map = value.as_object().unwrap();
    assert_eq!(map.len(), 12);
    assert_eq!(map.get("k0"), Some(&Value::U64(100)));
    assert_eq!(map.get("k11"), Some(&Value::U64(110)));

    let expected_keys: Vec<String> = (0..12).map(|i| format!("k{i}")).collect();
    let expected_refs: Vec<&str> = expected_keys.iter().map(String::as_str).collect();
    assert_eq!(
        map.keys().map(Str::as_str).collect::<Vec<_>>(),
        expected_refs
    );

    check_dom_serializers_match_serde_json(&value, "parsed duplicate large");
    assert_eq!(
        to_string(&value),
        serde_json::to_string(&reference).unwrap()
    );
    assert_eq!(
        to_string_pretty(&value),
        serde_json::to_string_pretty(&reference).unwrap()
    );
}
