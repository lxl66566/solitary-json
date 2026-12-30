//! Typed (serde) serialization tests: exact output, strict validity, map key
//! rules, protocol checks, writer streaming, and DOM/serde byte identity.

#![cfg(feature = "serde")]
#![allow(clippy::items_after_statements)]

use std::{collections::BTreeMap, io};

use serde::{
    Serialize,
    ser::{SerializeMap as _, SerializeStruct as _, SerializeTuple as _},
};
use solitary_json::{
    ErrorKind, Map, Str, Value, ser, to_string, to_string_pretty, to_vec, to_vec_pretty,
};

#[derive(Serialize)]
struct SampleBox {
    depth: u32,
}

#[derive(Serialize)]
struct Sample {
    name: &'static str,
    escapes: &'static str,
    score: f64,
    ratio: f64,
    tags: Vec<&'static str>,
    empty: Vec<&'static str>,
    parent: Option<&'static str>,
    child: Option<Box<SampleBox>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped: Option<u32>,
}

fn sample() -> Sample {
    Sample {
        name: "typed",
        escapes: "tab\t\"quoted\"\n",
        score: 0.25,
        ratio: f64::NAN,
        tags: vec!["a", "b"],
        empty: vec![],
        parent: Some("root"),
        child: Some(Box::new(SampleBox { depth: 1 })),
        skipped: None,
    }
}

#[test]
fn sequence_separators_fuse_across_nested_values() {
    #[derive(Serialize)]
    struct Inner {
        x: u8,
        items: Vec<u8>,
    }
    #[derive(Serialize)]
    enum Wrap {
        Empty,
        Inner(Inner),
        Seq(Vec<u8>),
    }

    let value = (
        vec![vec![], vec![
            Wrap::Empty,
            Wrap::Inner(Inner {
                x: 1,
                items: vec![2, 3],
            }),
            Wrap::Seq(vec![4, 5]),
        ]],
        vec![
            BTreeMap::<&str, u8>::new(),
            BTreeMap::from([("a", 1), ("b", 2)]),
        ],
        Some(vec![Some(1), None, Some(2)]),
        (Vec::<u8>::new(), vec![u8::MAX]),
    );

    assert_eq!(
        ser::to_string(&value).unwrap(),
        serde_json::to_string(&value).unwrap()
    );
    assert_eq!(
        ser::to_string_pretty(&value).unwrap(),
        serde_json::to_string_pretty(&value).unwrap()
    );
    assert_eq!(
        ser::to_vec(&value).unwrap(),
        ser::to_string(&value).unwrap().as_bytes()
    );
    assert_eq!(
        ser::to_vec_pretty(&value).unwrap(),
        ser::to_string_pretty(&value).unwrap().as_bytes()
    );
}

#[test]
fn exact_output_and_skipped_fields() {
    let text = ser::to_string(&sample()).unwrap();
    assert_eq!(
        text,
        concat!(
            r#"{"name":"typed","escapes":"tab\t\"quoted\"\n","score":0.25,"ratio":null,"#,
            r#""tags":["a","b"],"empty":[],"parent":"root","child":{"depth":1}}"#
        )
    );
    assert_eq!(ser::to_vec(&sample()).unwrap(), text.as_bytes());
    assert!(serde_json::from_str::<serde_json::Value>(&text).is_ok());

    #[derive(Serialize)]
    struct SkipSome {
        present: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        absent: Option<u32>,
    }
    let value = SkipSome {
        present: Some(7),
        absent: None,
    };
    assert_eq!(ser::to_string(&value).unwrap(), r#"{"present":7}"#);

    #[derive(Serialize)]
    struct AllSkipped {
        #[serde(skip_serializing_if = "Option::is_none")]
        absent: Option<u32>,
    }
    let empty = AllSkipped { absent: None };
    assert_eq!(ser::to_string(&empty).unwrap(), "{}");
    assert_eq!(ser::to_string_pretty(&empty).unwrap(), "{}");
}

#[test]
fn pretty_output() {
    let text = ser::to_string_pretty(&sample()).unwrap();
    assert_eq!(
        text,
        concat!(
            "{\n",
            "  \"name\": \"typed\",\n",
            "  \"escapes\": \"tab\\t\\\"quoted\\\"\\n\",\n",
            "  \"score\": 0.25,\n",
            "  \"ratio\": null,\n",
            "  \"tags\": [\n    \"a\",\n    \"b\"\n  ],\n",
            "  \"empty\": [],\n",
            "  \"parent\": \"root\",\n",
            "  \"child\": {\n    \"depth\": 1\n  }\n",
            "}"
        )
    );
    assert_eq!(ser::to_vec_pretty(&sample()).unwrap(), text.as_bytes());
    assert!(serde_json::from_str::<serde_json::Value>(&text).is_ok());
}

#[derive(Serialize)]
enum Shape {
    Unit,
    Newtype(f64),
    Tuple(f64, f64),
    Struct { radius: u32 },
    EmptyStruct {},
    EmptyTuple(),
}

#[test]
fn enum_forms_match_serde_json() {
    let cases: [(&Shape, String); 6] = [
        (&Shape::Unit, serde_json::to_string(&Shape::Unit).unwrap()),
        (
            &Shape::Newtype(0.5),
            serde_json::to_string(&Shape::Newtype(0.5)).unwrap(),
        ),
        (
            &Shape::Tuple(1.0, 2.0),
            serde_json::to_string(&Shape::Tuple(1.0, 2.0)).unwrap(),
        ),
        (
            &Shape::Struct { radius: 3 },
            serde_json::to_string(&Shape::Struct { radius: 3 }).unwrap(),
        ),
        (
            &Shape::EmptyStruct {},
            serde_json::to_string(&Shape::EmptyStruct {}).unwrap(),
        ),
        (
            &Shape::EmptyTuple(),
            serde_json::to_string(&Shape::EmptyTuple()).unwrap(),
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(ser::to_string(value).unwrap(), expected);
        assert_eq!(
            ser::to_string_pretty(value).unwrap(),
            serde_json::to_string_pretty(value).unwrap()
        );
    }
}

#[test]
fn non_finite_floats_emit_null() {
    for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(ser::to_string(&n).unwrap(), "null");
        assert_eq!(ser::to_string_pretty(&n).unwrap(), "null");
    }
    for n in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(ser::to_string(&n).unwrap(), "null");
    }
    let values = vec![f64::NAN, f64::INFINITY, 1.5];
    assert_eq!(ser::to_string(&values).unwrap(), "[null,null,1.5]");
    assert_eq!(
        ser::to_string_pretty(&values).unwrap(),
        "[\n  null,\n  null,\n  1.5\n]"
    );
}

#[test]
fn f32_matches_serde_json_and_is_valid() {
    for v in [
        0.1f32,
        -0.1f32,
        1.0 / 3.0,
        f32::MIN_POSITIVE,
        1e-40,
        16_777_217.0,
        f32::MAX,
    ] {
        let text = ser::to_string(&v).unwrap();
        assert_eq!(text, serde_json::to_string(&v).unwrap(), "value {v}");
        assert_eq!(
            serde_json::from_str::<f32>(&text).unwrap(),
            v,
            "text {text}"
        );
    }
}

#[test]
fn integer_widths_match_serde_json() {
    for v in [i128::MIN, -1, 0, i128::MAX] {
        assert_eq!(
            ser::to_string(&v).unwrap(),
            serde_json::to_string(&v).unwrap(),
            "value {v}"
        );
    }
    for v in [0u128, 1, u64::MAX.into(), u128::MAX] {
        assert_eq!(
            ser::to_string(&v).unwrap(),
            serde_json::to_string(&v).unwrap(),
            "value {v}"
        );
    }
    assert_eq!(
        ser::to_string_pretty(&i128::MIN).unwrap(),
        serde_json::to_string_pretty(&i128::MIN).unwrap()
    );
    assert_eq!(
        ser::to_string_pretty(&u128::MAX).unwrap(),
        serde_json::to_string_pretty(&u128::MAX).unwrap()
    );
}

#[test]
fn none_char_and_units() {
    let none: Option<i32> = None;
    assert_eq!(ser::to_string(&none).unwrap(), "null");
    assert_eq!(ser::to_string_pretty(&none).unwrap(), "null");
    assert_eq!(ser::to_string(&()).unwrap(), "null");

    for ch in ['A', 'z', '0', ' ', '"', '\u{e9}', '\u{1f600}', '\u{2028}'] {
        assert_eq!(
            ser::to_string(&ch).unwrap(),
            serde_json::to_string(&ch).unwrap(),
            "char {ch:?}"
        );
    }

    #[derive(Serialize)]
    struct Unit;
    #[derive(Serialize)]
    struct Newtype(i64);
    #[derive(Serialize)]
    struct TupleStruct(char, bool);
    assert_eq!(ser::to_string(&Unit).unwrap(), "null");
    assert_eq!(
        ser::to_string(&Newtype(i64::MIN)).unwrap(),
        "-9223372036854775808"
    );
    assert_eq!(
        ser::to_string(&TupleStruct('é', true)).unwrap(),
        r#"["é",true]"#
    );
}

#[test]
#[allow(clippy::option_option)]
fn nested_options_and_wrappers_match_serde_json() {
    #[derive(Serialize)]
    struct Wrapper(Option<Option<Option<u8>>>);
    #[derive(Serialize)]
    struct Pair(u8, &'static str);
    #[derive(Serialize)]
    struct Holder {
        nested: Option<Option<u8>>,
        wrapped: Wrapper,
        pairs: Vec<Option<Pair>>,
    }

    let value = Holder {
        nested: Some(Some(3)),
        wrapped: Wrapper(Some(Some(None))),
        pairs: vec![Some(Pair(1, "x")), None],
    };
    assert_eq!(
        ser::to_string(&value).unwrap(),
        serde_json::to_string(&value).unwrap()
    );
    assert_eq!(
        ser::to_string_pretty(&value).unwrap(),
        serde_json::to_string_pretty(&value).unwrap()
    );
    let none: Option<Option<u8>> = None;
    assert_eq!(ser::to_string(&none).unwrap(), "null");
}

struct RawBytes(&'static [u8]);

impl Serialize for RawBytes {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_bytes(self.0)
    }
}

/// `serialize_bytes` emits a JSON array of numbers, matching `serde_json`.
#[test]
fn bytes_serialize_as_number_array() {
    let value = RawBytes(b"hi\xff");
    assert_eq!(ser::to_string(&value).unwrap(), "[104,105,255]");
    assert_eq!(
        ser::to_string_pretty(&value).unwrap(),
        "[\n  104,\n  105,\n  255\n]"
    );
    assert_eq!(
        ser::to_string(&RawBytes(&[])).unwrap(),
        serde_json::to_string(&RawBytes(&[])).unwrap()
    );
    assert_eq!(
        ser::to_string(&value).unwrap(),
        serde_json::to_string(&value).unwrap()
    );
}

#[test]
fn standard_map_key_types_match_serde_json() {
    let mut string_keys = BTreeMap::new();
    string_keys.insert("plain", 1);
    string_keys.insert("a\"b\\c\nd", 2);
    assert_eq!(
        ser::to_string(&string_keys).unwrap(),
        serde_json::to_string(&string_keys).unwrap()
    );
    assert_eq!(
        ser::to_string_pretty(&string_keys).unwrap(),
        serde_json::to_string_pretty(&string_keys).unwrap()
    );

    let mut int_keys = BTreeMap::new();
    int_keys.insert(-2i64, "v");
    int_keys.insert(7, "w");
    assert_eq!(
        ser::to_string(&int_keys).unwrap(),
        serde_json::to_string(&int_keys).unwrap()
    );

    let mut uint_keys = BTreeMap::new();
    uint_keys.insert(u64::MAX, "v");
    assert_eq!(
        ser::to_string(&uint_keys).unwrap(),
        serde_json::to_string(&uint_keys).unwrap()
    );

    let mut bool_keys = BTreeMap::new();
    bool_keys.insert(false, 0);
    bool_keys.insert(true, 1);
    assert_eq!(
        ser::to_string(&bool_keys).unwrap(),
        serde_json::to_string(&bool_keys).unwrap()
    );

    let mut char_keys = BTreeMap::new();
    char_keys.insert('é', 1);
    char_keys.insert('"', 2);
    assert_eq!(
        ser::to_string(&char_keys).unwrap(),
        serde_json::to_string(&char_keys).unwrap()
    );

    let mut i128_keys = BTreeMap::new();
    i128_keys.insert(i128::MIN, 1);
    assert_eq!(
        ser::to_string(&i128_keys).unwrap(),
        serde_json::to_string(&i128_keys).unwrap()
    );

    let mut u128_keys = BTreeMap::new();
    u128_keys.insert(u128::MAX, 1);
    assert_eq!(
        ser::to_string(&u128_keys).unwrap(),
        serde_json::to_string(&u128_keys).unwrap()
    );

    #[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
    enum Color {
        Red,
    }
    let mut enum_keys = BTreeMap::new();
    enum_keys.insert(Color::Red, 1);
    assert_eq!(
        ser::to_string(&enum_keys).unwrap(),
        serde_json::to_string(&enum_keys).unwrap()
    );

    #[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
    struct NewtypeKey(&'static str);
    let mut newtype_keys = BTreeMap::new();
    newtype_keys.insert(NewtypeKey("wrapped"), 1);
    assert_eq!(
        ser::to_string(&newtype_keys).unwrap(),
        serde_json::to_string(&newtype_keys).unwrap()
    );
}

#[test]
fn option_keys() {
    let mut keys = BTreeMap::new();
    keys.insert(Some("k"), 1);
    keys.insert(Some("z"), 2);
    assert_eq!(ser::to_string(&keys).unwrap(), r#"{"k":1,"z":2}"#);
    assert_eq!(
        ser::to_string_pretty(&keys).unwrap(),
        "{\n  \"k\": 1,\n  \"z\": 2\n}"
    );

    let mut with_none = BTreeMap::new();
    with_none.insert(Some("k"), 1);
    with_none.insert(None, 2);
    let error = ser::to_string(&with_none).unwrap_err();
    assert_custom(&error, "key must be a string");
}

struct FloatKeyMap(f64);

impl Serialize for FloatKeyMap {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry(&self.0, &1u8)?;
        map.end()
    }
}

struct F32KeyMap(f32);

impl Serialize for F32KeyMap {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry(&self.0, &1u8)?;
        map.end()
    }
}

#[test]
fn float_and_unsupported_keys() {
    let key = FloatKeyMap(1.5);
    assert_eq!(ser::to_string(&key).unwrap(), r#"{"1.5":1}"#);
    assert_eq!(
        ser::to_string(&key).unwrap(),
        serde_json::to_string(&FloatKeyMap(1.5)).unwrap()
    );
    for n in [f64::MAX, f64::MIN, 5e-324, 1e300, -0.0] {
        assert_eq!(
            ser::to_string(&FloatKeyMap(n)).unwrap(),
            serde_json::to_string(&FloatKeyMap(n)).unwrap(),
            "f64 key {n}"
        );
    }
    for n in [f32::MAX, f32::MIN, f32::MIN_POSITIVE, 1e-40, -0.0] {
        assert_eq!(
            ser::to_string(&F32KeyMap(n)).unwrap(),
            serde_json::to_string(&F32KeyMap(n)).unwrap(),
            "f32 key {n}"
        );
    }
    for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let error = ser::to_string(&FloatKeyMap(n)).unwrap_err();
        assert_custom(&error, "float key must be finite");
    }
    for n in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let error = ser::to_string(&F32KeyMap(n)).unwrap_err();
        assert_custom(&error, "float key must be finite");
    }

    let mut seq_keys = BTreeMap::new();
    seq_keys.insert(vec![1u8], 1);
    let error = ser::to_string(&seq_keys).unwrap_err();
    assert_custom(&error, "key must be a string");

    #[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
    struct UnitKey;
    let mut unit_keys = BTreeMap::new();
    unit_keys.insert(UnitKey, 1);
    let error = ser::to_string(&unit_keys).unwrap_err();
    assert_custom(&error, "key must be a string");
}

fn assert_custom(error: &solitary_json::Error, expected: &str) {
    match error.kind() {
        ErrorKind::Custom(message) => assert_eq!(&**message, expected),
        other => panic!("unexpected error kind: {other:?}"),
    }
}

/// Hand-written `SerializeMap` impls can break key/value alternation; every
/// violation must surface an error instead of malformed JSON.
#[test]
fn map_protocol_violations_rejected() {
    enum Violation {
        KeyAfterKey,
        EntryAfterKey,
        ValueWithoutKey,
        ValueAfterValue,
        DanglingKey,
    }

    impl Serialize for Violation {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            let mut map = serializer.serialize_map(None)?;
            match self {
                Self::KeyAfterKey => {
                    map.serialize_key("a")?;
                    map.serialize_key("b")?;
                    map.end()
                },
                Self::EntryAfterKey => {
                    map.serialize_key("a")?;
                    map.serialize_entry("b", &1)?;
                    map.end()
                },
                Self::ValueWithoutKey => {
                    map.serialize_value(&1)?;
                    map.end()
                },
                Self::ValueAfterValue => {
                    map.serialize_key("a")?;
                    map.serialize_value(&1)?;
                    map.serialize_value(&2)?;
                    map.end()
                },
                Self::DanglingKey => {
                    map.serialize_key("a")?;
                    map.end()
                },
            }
        }
    }

    struct WellFormed;
    impl Serialize for WellFormed {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            let mut map = serializer.serialize_map(Some(3))?;
            map.serialize_entry("a", &1)?;
            map.serialize_key("b")?;
            map.serialize_value(&vec![2])?;
            map.serialize_entry("c", &3)?;
            map.end()
        }
    }

    struct EmptyMap;
    impl Serialize for EmptyMap {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            serializer.serialize_map(Some(0))?.end()
        }
    }

    let cases = [
        (
            Violation::KeyAfterKey,
            "serialize_key called twice before serialize_value",
        ),
        (
            Violation::EntryAfterKey,
            "serialize_key called twice before serialize_value",
        ),
        (
            Violation::ValueWithoutKey,
            "serialize_value called without serialize_key",
        ),
        (
            Violation::ValueAfterValue,
            "serialize_value called without serialize_key",
        ),
        (
            Violation::DanglingKey,
            "map ended with a key missing its value",
        ),
    ];
    for (value, expected) in cases {
        for error in [
            ser::to_string(&value).unwrap_err(),
            ser::to_string_pretty(&value).unwrap_err(),
        ] {
            assert_custom(&error, expected);
        }
    }

    assert_eq!(
        ser::to_string(&WellFormed).unwrap(),
        r#"{"a":1,"b":[2],"c":3}"#
    );
    assert_eq!(
        ser::to_string_pretty(&WellFormed).unwrap(),
        "{\n  \"a\": 1,\n  \"b\": [\n    2\n  ],\n  \"c\": 3\n}"
    );
    assert_eq!(ser::to_string(&EmptyMap).unwrap(), "{}");
    assert_eq!(ser::to_string_pretty(&EmptyMap).unwrap(), "{}");
}

/// Container length hints are advisory: zero-length map/struct hints still
/// serialize any entries a hand-written impl writes.
#[test]
fn zero_length_map_and_struct_hints_are_advisory() {
    struct ZeroMap;
    impl Serialize for ZeroMap {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            let mut map = serializer.serialize_map(Some(0))?;
            map.serialize_entry("a", &1)?;
            map.end()
        }
    }

    struct ZeroStruct;
    impl Serialize for ZeroStruct {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            let mut st = serializer.serialize_struct("Zero", 0)?;
            st.serialize_field("a", &1)?;
            st.end()
        }
    }

    struct ZeroTuple;
    impl Serialize for ZeroTuple {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            let mut tuple = serializer.serialize_tuple(0)?;
            tuple.serialize_element(&1)?;
            tuple.end()
        }
    }

    assert_eq!(ser::to_string(&ZeroMap).unwrap(), r#"{"a":1}"#);
    assert_eq!(ser::to_string_pretty(&ZeroMap).unwrap(), "{\n  \"a\": 1\n}");
    assert_eq!(ser::to_string(&ZeroStruct).unwrap(), r#"{"a":1}"#);
    assert_eq!(
        ser::to_string_pretty(&ZeroStruct).unwrap(),
        "{\n  \"a\": 1\n}"
    );
    assert_eq!(ser::to_string(&ZeroTuple).unwrap(), "[1]");
    assert_eq!(ser::to_string_pretty(&ZeroTuple).unwrap(), "[\n  1\n]");
}

/// A sequence declared with length hint zero pre-closes to `[]`; a late
/// element reopens it.
#[test]
fn zero_length_seq_hint_reopens() {
    struct LyingSeq;
    impl Serialize for LyingSeq {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            use serde::ser::SerializeSeq as _;
            let mut seq = serializer.serialize_seq(Some(0))?;
            seq.serialize_element(&1)?;
            seq.serialize_element(&2)?;
            seq.end()
        }
    }

    assert_eq!(ser::to_string(&LyingSeq).unwrap(), "[1,2]");
    assert_eq!(ser::to_string_pretty(&LyingSeq).unwrap(), "[\n  1,\n  2\n]");
    assert_eq!(ser::to_string(&Vec::<u8>::new()).unwrap(), "[]");
    assert_eq!(ser::to_string_pretty(&Vec::<u8>::new()).unwrap(), "[]");
}

fn dom_object() -> Map<'static> {
    let mut object = Map::new();
    object.insert("z".into(), Value::I64(26));
    object.insert("a".into(), Value::F64(-0.5));
    object.insert("s".into(), Value::Str(Str::Static("esc\"aped")));
    object
}

fn dom() -> Value<'static> {
    Value::Array(vec![
        Value::Null,
        Value::Bool(true),
        Value::I64(i64::MIN),
        Value::U64(u64::MAX),
        Value::F64(2.5),
        Value::F64(f64::INFINITY),
        Value::Str(Str::Static("plain")),
        Value::Array(vec![]),
        Value::Object(dom_object()),
    ])
}

/// Long dirty strings and keys cross the worst-case reservation boundary and
/// streaming chunk boundaries on every writer path.
fn long_dirty_dom() -> Value<'static> {
    let mut members = Map::new();
    members.insert(
        Str::Dynamic(format!("{}!\t{}", "k".repeat(600), "\u{e9}".repeat(8))),
        Value::Bool(false),
    );
    members.insert(
        Str::Dynamic("text".to_owned()),
        Value::Str(Str::Dynamic(format!(
            "{}\u{1}{}",
            "v".repeat(600),
            "x".repeat(40)
        ))),
    );
    Value::Object(members)
}

/// The same DOM must produce byte-identical output through the DOM writers,
/// the serde writers, `Display`, and `serde_json`.
#[test]
fn dom_and_serde_writers_are_byte_identical() {
    for value in [
        dom(),
        Value::Object(dom_object()),
        Value::Array(vec![]),
        long_dirty_dom(),
    ] {
        let compact = to_string(&value);
        let pretty = to_string_pretty(&value);
        assert_eq!(ser::to_string(&value).unwrap(), compact);
        assert_eq!(ser::to_string_pretty(&value).unwrap(), pretty);
        assert_eq!(ser::to_vec(&value).unwrap(), to_vec(&value));
        assert_eq!(ser::to_vec_pretty(&value).unwrap(), to_vec_pretty(&value));
        assert_eq!(format!("{value}"), compact);
        assert_eq!(format!("{value:#}"), pretty);
        assert_eq!(serde_json::to_string(&value).unwrap(), compact);
        assert_eq!(serde_json::to_string_pretty(&value).unwrap(), pretty);
        let mut streamed = Vec::new();
        ser::to_writer(&mut streamed, &value).unwrap();
        assert_eq!(streamed, compact.as_bytes());
        let mut streamed_pretty = Vec::new();
        ser::to_writer_pretty(&mut streamed_pretty, &value).unwrap();
        assert_eq!(streamed_pretty, pretty.as_bytes());
    }
}

#[test]
fn map_and_str_serialize_like_object_payload() {
    let members = dom_object();
    let object = Value::Object(members.clone());
    assert_eq!(
        ser::to_string(&members).unwrap(),
        r#"{"z":26,"a":-0.5,"s":"esc\"aped"}"#
    );
    assert_eq!(
        ser::to_string(&members).unwrap(),
        ser::to_string(&object).unwrap()
    );
    assert_eq!(
        ser::to_string_pretty(&members).unwrap(),
        ser::to_string_pretty(&object).unwrap()
    );
    assert_eq!(ser::to_string(&Str::Static("s\tv")).unwrap(), r#""s\tv""#);
}

#[test]
fn writer_entry_points_match_buffered() {
    let value = dom();
    let mut compact = Vec::new();
    ser::to_writer(&mut compact, &value).unwrap();
    assert_eq!(compact, to_vec(&value));

    let mut pretty = Vec::new();
    ser::to_writer_pretty(&mut pretty, &value).unwrap();
    assert_eq!(pretty, to_vec_pretty(&value));

    // Large output spans multiple internal write chunks.
    let large = Value::Array(vec![Value::Str(Str::Dynamic("x".repeat(100))); 200]);
    let mut streamed = Vec::new();
    ser::to_writer(&mut streamed, &large).unwrap();
    assert_eq!(streamed, to_vec(&large));

    // Zero-length sequence hint followed by a late element also exercises the
    // streaming sink's pop-last-byte path.
    struct LyingSeq;
    impl Serialize for LyingSeq {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            use serde::ser::SerializeSeq as _;
            let mut seq = serializer.serialize_seq(Some(0))?;
            seq.serialize_element(&1)?;
            seq.end()
        }
    }
    let mut tiny = Vec::new();
    ser::to_writer(&mut tiny, &LyingSeq).unwrap();
    assert_eq!(tiny, b"[1]");
}

struct FailAfter {
    remaining: usize,
}

impl io::Write for FailAfter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            return Err(io::Error::other("boom"));
        }
        let take = buf.len().min(self.remaining);
        self.remaining -= take;
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn writer_errors_surface_as_custom_errors() {
    for remaining in [0usize, 1, 100] {
        let error = ser::to_writer(FailAfter { remaining }, &dom()).unwrap_err();
        assert!(
            matches!(error.kind(), ErrorKind::Custom(message) if &**message == "boom"),
            "unexpected error: {error:?}"
        );
        let error = ser::to_writer_pretty(FailAfter { remaining }, &dom()).unwrap_err();
        assert!(
            matches!(error.kind(), ErrorKind::Custom(message) if &**message == "boom"),
            "unexpected error: {error:?}"
        );
    }
    let large = Value::Array(vec![Value::I64(1); 4000]);
    let error = ser::to_writer(FailAfter { remaining: 2000 }, &large).unwrap_err();
    assert!(
        matches!(error.kind(), ErrorKind::Custom(message) if &**message == "boom"),
        "unexpected error: {error:?}"
    );
}
