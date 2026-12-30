//! Differential serde deserializer and serializer tests against `serde_json`.

#![cfg(feature = "serde")]

mod common;

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    fmt::{self, Write as _},
    hash::{Hash, Hasher},
};

use common::{Lcg, low_u32};
use serde::{Deserialize, Serialize, de::DeserializeOwned, ser::SerializeMap as _};
use serde_json::Value as JsonValue;
use solitary_json::{ErrorKind, Value as DomValue, de, ser, to_string, to_string_pretty};

fn assert_json_exact(ours: &JsonValue, reference: &JsonValue, context: &str) {
    match (ours, reference) {
        (JsonValue::Null, JsonValue::Null) | (JsonValue::Bool(_), JsonValue::Bool(_)) => {
            assert_eq!(ours, reference, "{context}");
        },
        (JsonValue::String(a), JsonValue::String(b)) => {
            assert_eq!(a, b, "{context}");
        },
        (JsonValue::Number(ours_number), JsonValue::Number(ref_number)) => {
            if ours_number.is_f64() {
                assert!(
                    ref_number.is_f64(),
                    "{context}: expected float, got {ref_number:?}"
                );
                assert_eq!(
                    ours_number.as_f64().expect("float").to_bits(),
                    ref_number.as_f64().expect("float").to_bits(),
                    "{context}: float bits"
                );
            } else if ours_number.is_u64() {
                assert!(
                    ref_number.is_u64(),
                    "{context}: expected unsigned integer, got {ref_number:?}"
                );
                assert_eq!(
                    ours_number.as_u64(),
                    ref_number.as_u64(),
                    "{context}: unsigned integer"
                );
            } else {
                assert!(
                    ref_number.is_i64(),
                    "{context}: expected negative integer, got {ref_number:?}"
                );
                assert_eq!(
                    ours_number.as_i64(),
                    ref_number.as_i64(),
                    "{context}: signed integer"
                );
            }
        },
        (JsonValue::Array(ours_items), JsonValue::Array(ref_items)) => {
            assert_eq!(ours_items.len(), ref_items.len(), "{context}: array length");
            for (index, (a, b)) in ours_items.iter().zip(ref_items).enumerate() {
                assert_json_exact(a, b, &format!("{context}[{index}]"));
            }
        },
        (JsonValue::Object(ours_map), JsonValue::Object(ref_map)) => {
            assert_eq!(ours_map.len(), ref_map.len(), "{context}: object length");
            for (index, ((key, value), (ref_key, ref_value))) in
                ours_map.iter().zip(ref_map).enumerate()
            {
                assert_eq!(key, ref_key, "{context}: key #{index}");
                assert_json_exact(value, ref_value, &format!("{context}[{key:?}]"));
            }
        },
        _ => panic!("{context}: value shape mismatch: {ours:?} vs {reference:?}"),
    }
}

fn compare_json_deserialize(doc: &str, context: &str) -> JsonValue {
    let ours: JsonValue =
        de::from_str(doc).unwrap_or_else(|err| panic!("{context}: ours rejected: {err}"));
    let reference: JsonValue = serde_json::from_str(doc)
        .unwrap_or_else(|err| panic!("{context}: serde_json rejected: {err}"));
    assert_json_exact(&ours, &reference, context);

    let from_bytes: JsonValue = de::from_slice(doc.as_bytes())
        .unwrap_or_else(|err| panic!("{context}: from_slice rejected: {err}"));
    assert_json_exact(&from_bytes, &reference, &format!("{context} (from_slice)"));
    ours
}

const SERDE_VALID_DOCS: &[&str] = &[
    "null",
    "true",
    "false",
    " \t\r\n null \r\n",
    "0",
    "1",
    "-1",
    "42",
    "-42",
    "0.0",
    "-0.0",
    "-0e0",
    "0e0",
    "1.5",
    "-2.25",
    "1e10",
    "1e-10",
    "-1e-10",
    "5e-324",
    "-5e-324",
    "1e-324",
    "-1e-324",
    "1e-350",
    "1.7976931348623157e308",
    "2.2250738585072014e-308",
    "9007199254740993",
    "9007199254740993.0",
    "0.0000000000000000009007199254740993",
    "9223372036854775807",
    "-9223372036854775808",
    "9223372036854775808",
    "-9223372036854775809",
    "18446744073709551615",
    "18446744073709551616",
    "1234567890123456789012345678901234567890",
    "9999999999999999999e22",
    "9999999999999999999e-22",
    "0e99999999999999999999",
    r#""""#,
    r#""abc""#,
    r#""\"\\\/\b\f\n\r\t""#,
    r#""\u0000""#,
    r#""\u001f\u007f\u0080\u07ff\u0800""#,
    r#""\ud7ff\ue000\uffff""#,
    r#""\ud83d\ude00""#,
    r#""\uD83D\uDE00""#,
    r#""\ud800\udc00""#,
    r#""\udbff\udfff""#,
    "\"héllo 日本語 😀\"",
    "\"a\u{2028}b\u{2029}c\"",
    "[]",
    "{}",
    "[[[]]]",
    r#"{"a":1}"#,
    r#"{"a":1,"a":2}"#,
    r#"{"a":1,"b":2,"a":3}"#,
    r#"{"\u0061":1,"a":2}"#,
    r#"{"b":1,"a":2,"b":3,"c":4}"#,
    r#"{"a":[1,true,null,"x\n"],"b":{"z":-2.5}}"#,
    r#"{"":0,"":1,"esc\"key":2,"é中😀":3}"#,
    r#" [ { "x" : [ 1 , 2 ] } , {} , [] ] "#,
];

const SERDE_INVALID_DOCS: &[&str] = &[
    "",
    " ",
    "\t\r\n",
    "tru",
    "truex",
    "falsey",
    "nul",
    "null_",
    "True",
    "FALSE",
    "-",
    "--1",
    "+1",
    "+0",
    ".5",
    "-.5",
    "5.",
    "1.e3",
    "1e",
    "1e+",
    "1e-",
    "1e++1",
    "01",
    "-01",
    "00",
    "-00",
    "0123",
    "0x10",
    "1.2.3",
    "1_000",
    "1a",
    "NaN",
    "Infinity",
    "-Infinity",
    "inf",
    "1,]",
    "[1,]",
    "[1, ]",
    "[,1]",
    "[1,,2]",
    "[1 2]",
    "{\"a\":1,}",
    "{,}",
    "{\"a\" 1}",
    "{\"a\"::1}",
    "{\"a\":}",
    "{\"a\":1 \"b\":2}",
    "{a:1}",
    "{true:1}",
    "{1:2}",
    "{'a':1}",
    "'single'",
    "// comment\n1",
    "/* comment */ 1",
    "[1, // comment\n 2]",
    "1 // c",
    "\x0b1",
    "\x0c1",
    "\u{00a0}1",
    "\u{feff}{}",
    "1\u{2028}2",
    "1\u{2029}2",
    "[1",
    "[",
    "]",
    "}",
    "{",
    "{\"a\"",
    "{\"a\":",
    "{\"a\":1",
    "[1,",
    "[1}",
    "{\"a\":1]",
    "{]",
    "[}",
    ":",
    ",",
    "[1,2]]",
    "{\"a\":1}}",
    "1 2",
    "[1] 2",
    "{} {}",
    "1,",
    "1]",
    "1}",
    "{\"a\":1} extra",
    "\"",
    "\"abc",
    "\"a\\\"",
    r#""\x41""#,
    r#""\v""#,
    r#""\0""#,
    r#""\'""#,
    r#""\u12""#,
    r#""\uZZZZ""#,
    r#""\uD800""#,
    r#""\uDC00""#,
    r#""\uD800\u0041""#,
    r#""\uD800\uD800""#,
    "\"a\nb\"",
    "\"a\rb\"",
    "\"a\tb\"",
    "\"a\x00b\"",
    "\"a\x1fb\"",
    "[\"a\nb\"]",
    "{\"a\nb\":1}",
];

#[test]
fn deserializer_valid_corpus_matches_serde_json() {
    for (index, &doc) in SERDE_VALID_DOCS.iter().enumerate() {
        compare_json_deserialize(doc, &format!("valid[{index}] {doc:?}"));
    }
}

#[test]
fn deserializer_invalid_corpus_matches_serde_json() {
    for (index, &doc) in SERDE_INVALID_DOCS.iter().enumerate() {
        let context = format!("invalid[{index}] {doc:?}");
        assert!(
            de::from_str::<JsonValue>(doc).is_err(),
            "{context}: de::from_str accepted"
        );
        assert!(
            de::from_slice::<JsonValue>(doc.as_bytes()).is_err(),
            "{context}: de::from_slice accepted"
        );
        assert!(
            serde_json::from_str::<JsonValue>(doc).is_err(),
            "{context}: serde_json accepted"
        );
    }
}

#[test]
fn deserializer_negative_zero_divergence_is_documented() {
    let dom: DomValue = de::from_str("-0").expect("-0 parses");
    assert!(matches!(dom, DomValue::I64(0)), "{dom:?}");

    let float: f64 = de::from_str("-0").expect("-0 as f64");
    assert_eq!(float.to_bits(), 0.0_f64.to_bits());

    let via_serde_value: JsonValue = de::from_str("-0").expect("-0 as Value");
    assert_eq!(serde_json::to_string(&via_serde_value).unwrap(), "0");

    let reference_value: JsonValue = serde_json::from_str("-0").expect("-0 reference");
    assert_eq!(serde_json::to_string(&reference_value).unwrap(), "-0.0");
    let reference_float: f64 = serde_json::from_str("-0").expect("-0 reference f64");
    assert_eq!(reference_float.to_bits(), (-0.0_f64).to_bits());

    // Explicit integer and map-key targets narrow -0 to signless zero.
    assert_eq!(de::from_str::<u8>("-0").unwrap(), 0);
    assert!(serde_json::from_str::<u8>("-0").is_err());
    let map: HashMap<u8, u8> = de::from_str(r#"{"-0":1}"#).unwrap();
    assert_eq!(map.get(&0), Some(&1));
    assert!(serde_json::from_str::<HashMap<u8, u8>>(r#"{"-0":1}"#).is_err());

    // Float spellings keep the sign in both implementations.
    let ours = de::from_str::<f64>("-0.0").unwrap();
    let reference = serde_json::from_str::<f64>("-0.0").unwrap();
    assert_eq!(ours.to_bits(), (-0.0_f64).to_bits());
    assert_eq!(reference.to_bits(), (-0.0_f64).to_bits());
}

#[test]
fn deserializer_rejects_float_overflow_like_parser() {
    for token in [
        "1e309",
        "-1e309",
        "1e99999999999999999999",
        "-1e99999999999999999999",
    ] {
        assert!(
            de::from_str::<DomValue>(token).is_err(),
            "{token}: de::from_str::<Value> accepted"
        );
        assert!(
            de::from_str::<f64>(token).is_err(),
            "{token}: de::from_str::<f64> accepted"
        );
        assert!(
            de::from_str::<JsonValue>(token).is_err(),
            "{token}: de::from_str::<serde_json::Value> accepted"
        );
        assert!(
            serde_json::from_str::<JsonValue>(token).is_err(),
            "{token}: serde_json Value accepted"
        );
        assert!(
            serde_json::from_str::<f64>(token).is_err(),
            "{token}: serde_json f64 accepted"
        );
        assert!(
            solitary_json::from_str(token).is_err(),
            "{token}: parser accepted"
        );
    }

    assert!(
        de::from_str::<f32>("1e39").is_err(),
        "f32 overflow must fail"
    );
    assert!(
        serde_json::from_str::<f32>("1e39").is_err(),
        "serde_json rejects f32 overflow"
    );

    assert!(
        de::from_str::<f32>("340282366920938463463374607431768211455").is_err(),
        "huge integer spelling targeting f32 must fail"
    );
    assert!(
        serde_json::from_str::<f32>("340282366920938463463374607431768211455").is_err(),
        "serde_json rejects f32 overflow"
    );
}

#[test]
fn deserializer_float_key_integer_spelling_divergence_is_documented() {
    // Numeric map keys accept every strict number spelling and convert integer
    // spellings to float keys; serde_json's float-key path only forwards
    // visit_f64, so integer spellings reach its visitor as integers and fail.
    for (doc, expected_bits) in [
        (r#"{"0":3}"#, 0.0_f64.to_bits()),
        (r#"{"-1":3}"#, (-1.0_f64).to_bits()),
        (r#"{"42":3}"#, 42.0_f64.to_bits()),
    ] {
        let map: HashMap<F64Key, u8> = de::from_str(doc).unwrap();
        let key = map.keys().next().expect("one key");
        assert_eq!(key.0.to_bits(), expected_bits, "{doc}");
        assert!(
            serde_json::from_str::<HashMap<F64Key, u8>>(doc).is_err(),
            "{doc}: serde_json accepted"
        );
    }

    let map: HashMap<F32Key, u8> = de::from_str(r#"{"0":3}"#).unwrap();
    let key = map.keys().next().expect("one key");
    assert_eq!(key.0.to_bits(), 0.0_f32.to_bits());
    assert!(serde_json::from_str::<HashMap<F32Key, u8>>(r#"{"0":3}"#).is_err());
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
struct TypedDoc {
    id: u64,
    signed: i64,
    wide_u: u128,
    wide_i: i128,
    ratio: f64,
    single: f32,
    active: bool,
    name: String,
    list: Vec<Option<u8>>,
    tags: BTreeMap<String, i16>,
    kind: Kind,
    nested: Option<Box<TypedInner>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
struct TypedInner {
    x: u8,
    y: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
enum Kind {
    Unit,
    New(u32),
    Pair(u8, i8),
    Named { x: String, y: f64 },
}

fn compare_typed<T>(doc: &str, context: &str)
where
    T: DeserializeOwned + PartialEq + fmt::Debug,
{
    let ours = de::from_str::<T>(doc);
    let reference = serde_json::from_str::<T>(doc);
    match (ours, reference) {
        (Ok(ours), Ok(reference)) => assert_eq!(ours, reference, "{context}"),
        (Err(_), Err(_)) => {},
        (Ok(ours), Err(err)) => {
            panic!("{context}: ours accepted {ours:?}, serde_json rejected: {err}")
        },
        (Err(err), Ok(reference)) => {
            panic!("{context}: ours rejected: {err}; serde_json accepted {reference:?}")
        },
    }
}

#[test]
fn typed_structs_enums_and_collections_match_serde_json() {
    let docs = [
        r#"{
            "id": 7,
            "signed": -9,
            "wide_u": 18446744073709551616,
            "wide_i": -170141183460469231731687303715884105728,
            "ratio": 0.1,
            "single": 1.5,
            "active": true,
            "name": "héllo\n\"quoted\"",
            "list": [0, null, 255],
            "tags": {"a": -1, "b": 32767, "é": 0},
            "kind": "Unit",
            "nested": null
        }"#,
        r#"{
            "id": 18446744073709551615,
            "signed": 9223372036854775807,
            "wide_u": 340282366920938463463374607431768211455,
            "wide_i": 170141183460469231731687303715884105727,
            "ratio": -2.25,
            "single": -0.25,
            "active": false,
            "name": "",
            "list": [],
            "tags": {},
            "kind": {"New": 4294967295},
            "nested": {"x": 1, "y": "inner"}
        }"#,
        r#"{
            "id": 0,
            "signed": 0,
            "wide_u": 0,
            "wide_i": 0,
            "ratio": 1e300,
            "single": 1.0000000596046448,
            "active": true,
            "name": "a\u0000b",
            "list": [1],
            "tags": {"k": 1},
            "kind": {"Pair": [1, -2]},
            "nested": {"x": 2, "y": "\ud83d\ude00"}
        }"#,
        r#"{
            "id": 9,
            "signed": -1,
            "wide_u": 1,
            "wide_i": -1,
            "ratio": 5e-324,
            "single": 3.4028235e38,
            "active": false,
            "name": "x",
            "list": [null],
            "tags": {"z": 2},
            "kind": {"Named": {"x": "n", "y": 4.5}},
            "nested": {"x": 255, "y": ""}
        }"#,
    ];
    for (index, &doc) in docs.iter().enumerate() {
        compare_typed::<TypedDoc>(doc, &format!("typed-doc[{index}]"));
        let value: TypedDoc = de::from_str(doc).unwrap();
        let reference: TypedDoc = serde_json::from_str(doc).unwrap();
        assert_eq!(value, reference, "typed decode[{index}]");
        let ours_text = ser::to_string(&value).unwrap();
        let reference_text = serde_json::to_string(&reference).unwrap();
        assert_eq!(ours_text, reference_text, "typed reencode[{index}] compact");
        let ours_pretty = ser::to_string_pretty(&value).unwrap();
        let reference_pretty = serde_json::to_string_pretty(&reference).unwrap();
        assert_eq!(
            ours_pretty, reference_pretty,
            "typed reencode[{index}] pretty"
        );
        let parsed_ours: JsonValue = serde_json::from_str(&ours_text).unwrap();
        let parsed_reference: JsonValue = serde_json::from_str(&reference_text).unwrap();
        assert_json_exact(
            &parsed_ours,
            &parsed_reference,
            &format!("typed reencode[{index}] parsed"),
        );
    }

    let invalid = [
        r#"{"id":1}"#,
        r#"{
            "id": 1,
            "signed": 2,
            "wide_u": 3,
            "wide_i": 4,
            "ratio": 1.5,
            "single": 2.5,
            "active": true,
            "name": "x",
            "list": [],
            "tags": {},
            "kind": "Unknown",
            "nested": null
        }"#,
        r#"{
            "id": -1,
            "signed": 2,
            "wide_u": 3,
            "wide_i": 4,
            "ratio": 1.5,
            "single": 2.5,
            "active": true,
            "name": "x",
            "list": [],
            "tags": {},
            "kind": "Unit",
            "nested": null
        }"#,
        r#"{
            "id": 1,
            "signed": 2,
            "wide_u": 3,
            "wide_i": 4,
            "ratio": "bad",
            "single": 2.5,
            "active": true,
            "name": "x",
            "list": [],
            "tags": {},
            "kind": "Unit",
            "nested": null
        }"#,
        r#"{
            "id": 1,
            "signed": 2,
            "wide_u": 3,
            "wide_i": 4,
            "ratio": 1.5,
            "single": 2.5,
            "active": true,
            "name": "x",
            "list": [256],
            "tags": {},
            "kind": "Unit",
            "nested": null
        }"#,
        r#"{
            "id": 1,
            "id": 2,
            "signed": 2,
            "wide_u": 3,
            "wide_i": 4,
            "ratio": 1.5,
            "single": 2.5,
            "active": true,
            "name": "x",
            "list": [],
            "tags": {},
            "kind": "Unit",
            "nested": null
        }"#,
        r#"{"id": 1, "signed": 2, "wide_u": 3, "wide_i": 4, "ratio": 1.5, "single": 2.5, "active": true, "name": "x", "list": [], "tags": {}, "kind": "Unit", "nested": null} trailing"#,
    ];
    for (index, &doc) in invalid.iter().enumerate() {
        compare_typed::<TypedDoc>(doc, &format!("typed-invalid[{index}]"));
    }
}

const INT_TOKENS: &[&str] = &[
    "0",
    "1",
    "-1",
    "42",
    "-42",
    "127",
    "128",
    "-128",
    "-129",
    "255",
    "256",
    "-1",
    "32767",
    "32768",
    "-32768",
    "-32769",
    "65535",
    "65536",
    "2147483647",
    "2147483648",
    "-2147483648",
    "-2147483649",
    "4294967295",
    "4294967296",
    "9223372036854775807",
    "-9223372036854775808",
    "9223372036854775808",
    "-9223372036854775809",
    "18446744073709551615",
    "18446744073709551616",
    "170141183460469231731687303715884105727",
    "-170141183460469231731687303715884105728",
    "340282366920938463463374607431768211455",
    "340282366920938463463374607431768211456",
    "-170141183460469231731687303715884105729",
    "1.0",
    "1e3",
    "-0.0",
    "01",
    "+1",
    "\"1\"",
    "null",
    "true",
    "[]",
    "{}",
    "",
];

#[test]
fn integer_targets_match_serde_json() {
    macro_rules! check_type {
        ($ty:ty) => {
            for (index, &token) in INT_TOKENS.iter().enumerate() {
                compare_typed::<$ty>(token, &format!("{}[{}] {token:?}", stringify!($ty), index));
            }
        };
    }
    check_type!(i8);
    check_type!(u8);
    check_type!(i16);
    check_type!(u16);
    check_type!(i32);
    check_type!(u32);
    check_type!(i64);
    check_type!(u64);
    check_type!(i128);
    check_type!(u128);
}

const F64_TOKENS: &[&str] = &[
    "0",
    "0.0",
    "-0.0",
    "-0e0",
    "1",
    "-1",
    "0.1",
    "-0.1",
    "1.5",
    "-2.25",
    "1e10",
    "1e-10",
    "5e-324",
    "-5e-324",
    "1e-324",
    "-1e-324",
    "1e-350",
    "1.7976931348623157e308",
    "2.2250738585072014e-308",
    "2.225073858507201e-308",
    "9007199254740992",
    "9007199254740993",
    "9007199254740992.0",
    "9007199254740993.0",
    "4503599627370497.5",
    "18446744073709551615",
    "18446744073709551616",
    "1234567890123456789012345678901234567890",
    "9999999999999999999e22",
    "9999999999999999999e-22",
];

const F32_TOKENS: &[&str] = &[
    "0",
    "0.0",
    "-0.0",
    "-0e0",
    "1",
    "-1",
    "0.1",
    "-0.1",
    "1.5",
    "-2.25",
    "16777216",
    "16777217",
    "1.0000000596046448",
    "1.0000000596046448e0",
    "2.5",
    "3.4028235e38",
    "1.17549435e-38",
    "1e-45",
    "1.4e-45",
    "7e-46",
    "1e-50",
    "-1e-50",
    "1e30",
    "-1e30",
    "18446744073709551616",
];

fn assert_f64_matches_serde_json(token: &str, context: &str) {
    match (
        de::from_str::<f64>(token),
        serde_json::from_str::<f64>(token),
    ) {
        (Ok(ours), Ok(reference)) => {
            assert_eq!(ours.to_bits(), reference.to_bits(), "{context}");
        },
        (Err(_), Err(_)) => {},
        (Ok(ours), Err(err)) => {
            panic!("{context}: ours accepted {ours:?}, serde_json rejected: {err}")
        },
        (Err(err), Ok(reference)) => {
            panic!("{context}: ours rejected: {err}; serde_json accepted {reference:?}")
        },
    }
}

fn assert_f32_matches_serde_json(token: &str, context: &str) {
    match (
        de::from_str::<f32>(token),
        serde_json::from_str::<f32>(token),
    ) {
        (Ok(ours), Ok(reference)) => {
            assert_eq!(ours.to_bits(), reference.to_bits(), "{context}");
        },
        (Err(_), Err(_)) => {},
        (Ok(ours), Err(err)) => {
            panic!("{context}: ours accepted {ours:?}, serde_json rejected: {err}")
        },
        (Err(err), Ok(reference)) => {
            panic!("{context}: ours rejected: {err}; serde_json accepted {reference:?}")
        },
    }
}

#[test]
fn float_targets_match_serde_json() {
    for (index, &token) in F64_TOKENS.iter().enumerate() {
        assert_f64_matches_serde_json(token, &format!("f64-token[{index}] {token:?}"));
    }
    for (index, &token) in F32_TOKENS.iter().enumerate() {
        assert_f32_matches_serde_json(token, &format!("f32-token[{index}] {token:?}"));
    }

    let mut rng = Lcg::new(0x9b05_688c_bcd7_c6f7);
    for index in 0..800 {
        let int_digits = rng.below(12) + 1;
        let mut token = String::new();
        if rng.chance(2) {
            token.push('-');
        }
        token.push(char::from(b'1' + rng.digit(9)));
        for _ in 1..int_digits {
            token.push(char::from(b'0' + rng.digit(10)));
        }
        if rng.chance(2) {
            token.push('.');
            for _ in 0..=rng.below(10) {
                token.push(char::from(b'0' + rng.digit(10)));
            }
        }
        if rng.chance(2) {
            token.push(if rng.chance(2) {
                'e'
            } else {
                'E'
            });
            let negative = rng.chance(2);
            if negative {
                token.push('-');
            } else if rng.chance(2) {
                token.push('+');
            }
            let exponent = if negative {
                rng.below(320)
            } else {
                rng.below(280)
            };
            token.push_str(&exponent.to_string());
        }
        assert_f64_matches_serde_json(&token, &format!("random-f64[{index}] {token:?}"));
    }

    for index in 0..800 {
        let int_digits = rng.below(6) + 1;
        let mut token = String::new();
        if rng.chance(2) {
            token.push('-');
        }
        token.push(char::from(b'1' + rng.digit(9)));
        for _ in 1..int_digits {
            token.push(char::from(b'0' + rng.digit(10)));
        }
        if rng.chance(2) {
            token.push('.');
            for _ in 0..=rng.below(8) {
                token.push(char::from(b'0' + rng.digit(10)));
            }
        }
        if rng.chance(2) {
            token.push(if rng.chance(2) {
                'e'
            } else {
                'E'
            });
            let negative = rng.chance(2);
            if negative {
                token.push('-');
            } else if rng.chance(2) {
                token.push('+');
            }
            let exponent = if negative {
                rng.below(60)
            } else {
                rng.below(31)
            };
            token.push_str(&exponent.to_string());
        }
        assert_f32_matches_serde_json(&token, &format!("random-f32[{index}] {token:?}"));
    }
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct StringKey(String);

impl<'de> Deserialize<'de> for StringKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        String::deserialize(deserializer).map(StringKey)
    }
}

#[derive(Debug)]
struct F64Key(f64);

impl PartialEq for F64Key {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for F64Key {}

impl Hash for F64Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

impl<'de> Deserialize<'de> for F64Key {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct V;
        impl serde::de::Visitor<'_> for V {
            type Value = F64Key;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a float key")
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
                Ok(F64Key(value))
            }
        }
        deserializer.deserialize_f64(V)
    }
}

#[derive(Debug)]
struct F32Key(f32);

impl PartialEq for F32Key {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for F32Key {}

impl Hash for F32Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

impl<'de> Deserialize<'de> for F32Key {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct V;
        impl serde::de::Visitor<'_> for V {
            type Value = F32Key;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a float key")
            }

            fn visit_f32<E>(self, value: f32) -> Result<Self::Value, E> {
                Ok(F32Key(value))
            }

            #[allow(clippy::cast_possible_truncation)] // f32 keys narrow f64 values to the target width.
            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
                Ok(F32Key(value as f32))
            }
        }
        deserializer.deserialize_f32(V)
    }
}

fn compare_map<K>(doc: &str, context: &str)
where
    K: DeserializeOwned + Eq + Hash + fmt::Debug,
{
    let ours = de::from_str::<HashMap<K, u8>>(doc);
    let reference = serde_json::from_str::<HashMap<K, u8>>(doc);
    match (ours, reference) {
        (Ok(ours), Ok(reference)) => assert_eq!(ours, reference, "{context}"),
        (Err(_), Err(_)) => {},
        (Ok(ours), Err(err)) => {
            panic!("{context}: ours accepted {ours:?}, serde_json rejected: {err}")
        },
        (Err(err), Ok(reference)) => {
            panic!("{context}: ours rejected: {err}; serde_json accepted {reference:?}")
        },
    }
}

#[test]
fn map_keys_match_serde_json() {
    for doc in [
        r#"{"a":1,"b":2}"#,
        r#"{"a\"b":1,"c\\d":2,"é":3,"":4}"#,
        r#"{"a":1,"b":2,"a":3}"#,
    ] {
        compare_map::<String>(doc, &format!("string-key {doc:?}"));
    }
    let doc = r#"{"true":1,"false":2}"#;
    compare_map::<bool>(doc, &format!("bool-key {doc:?}"));
    let doc = r#"{"a":1,"😀":2}"#;
    compare_map::<char>(doc, &format!("char-key {doc:?}"));
    let doc = r#"{"a":1,"b":2}"#;
    compare_map::<StringKey>(doc, &format!("newtype-key {doc:?}"));
    compare_map::<Option<String>>(doc, &format!("option-key {doc:?}"));
    for doc in [
        r#"{"0":1,"255":2}"#,
        r#"{"1.5":1}"#,
        r#"{"01":1}"#,
        r#"{"+1":1}"#,
        r#"{"-1":1}"#,
        r#"{"abc":1}"#,
        r#"{"":1}"#,
    ] {
        compare_map::<u8>(doc, &format!("u8-key {doc:?}"));
    }
    let doc = r#"{"-128":1,"127":2}"#;
    compare_map::<i8>(doc, &format!("i8-key {doc:?}"));
    let doc = r#"{"-9223372036854775808":1,"9223372036854775807":2}"#;
    compare_map::<i64>(doc, &format!("i64-key {doc:?}"));
    let doc = r#"{"0":1,"18446744073709551615":2}"#;
    compare_map::<u64>(doc, &format!("u64-key {doc:?}"));
    for doc in [
        r#"{"-170141183460469231731687303715884105728":1,"170141183460469231731687303715884105727":2}"#,
        r#"{"340282366920938463463374607431768211456":1}"#,
    ] {
        compare_map::<i128>(doc, &format!("i128-key {doc:?}"));
    }
    for doc in [
        r#"{"0":1,"340282366920938463463374607431768211455":2}"#,
        r#"{"-1":1}"#,
        r#"{"340282366920938463463374607431768211456":1}"#,
    ] {
        compare_map::<u128>(doc, &format!("u128-key {doc:?}"));
    }
    for doc in [r#"{"1.5":1}"#, r#"{"-2.5e3":2}"#] {
        compare_map::<F64Key>(doc, &format!("f64-key {doc:?}"));
    }
    for doc in [
        r#"{"abc":1}"#,
        r#"{"NaN":1}"#,
        r#"{"Infinity":1}"#,
        r#"{"1.":1}"#,
        r#"{".5":1}"#,
        r#"{"01":1}"#,
    ] {
        compare_map::<F64Key>(doc, &format!("f64-key-invalid {doc:?}"));
    }
    for doc in [r#"{"1.5":1}"#, r#"{"1.0000000596046448":2}"#] {
        compare_map::<F32Key>(doc, &format!("f32-key {doc:?}"));
    }
    for doc in [r#"{"abc":1}"#, r#"{"NaN":1}"#, r#"{"01":1}"#] {
        compare_map::<F32Key>(doc, &format!("f32-key-invalid {doc:?}"));
    }
}

#[test]
fn borrowed_and_cow_targets_match_serde_json() {
    fn compare_cow(doc: &str) -> (bool, bool) {
        let ours: Cow<'_, str> = de::from_str(doc).unwrap();
        let reference: Cow<'_, str> = serde_json::from_str(doc).unwrap();
        assert_eq!(ours.as_ref(), reference.as_ref(), "Cow {doc:?}");
        (
            matches!(ours, Cow::Borrowed(_)),
            matches!(reference, Cow::Borrowed(_)),
        )
    }
    for doc in [r#""clean""#, r#""a\nb""#, r#""é中😀""#, r#""\u00e9""#] {
        let (ours_borrowed, reference_borrowed) = compare_cow(doc);
        assert_eq!(ours_borrowed, reference_borrowed, "Cow borrow {doc:?}");
    }

    let ours: &str = de::from_str(r#""borrowed""#).unwrap();
    let reference: &str = serde_json::from_str(r#""borrowed""#).unwrap();
    assert_eq!(ours, reference);
    assert!(
        de::from_str::<&str>(r#""bo\u0072rowed""#).is_err(),
        "escaped string cannot borrow"
    );
    assert!(
        serde_json::from_str::<&str>(r#""bo\u0072rowed""#).is_err(),
        "serde_json escaped string cannot borrow"
    );

    let ours: &[u8] = de::from_str(r#""abc""#).unwrap();
    let reference: &[u8] = serde_json::from_str(r#""abc""#).unwrap();
    assert_eq!(ours, reference);
    assert!(de::from_str::<&[u8]>(r#""a\nb""#).is_err());
    assert!(serde_json::from_str::<&[u8]>(r#""a\nb""#).is_err());
}

#[derive(Debug, PartialEq)]
struct Bytes(Vec<u8>);

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Vec<u8>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("bytes")
            }

            fn visit_bytes<E>(self, value: &[u8]) -> Result<Self::Value, E> {
                Ok(value.to_vec())
            }

            fn visit_borrowed_bytes<E>(self, value: &'de [u8]) -> Result<Self::Value, E> {
                Ok(value.to_vec())
            }

            fn visit_byte_buf<E>(self, value: Vec<u8>) -> Result<Self::Value, E> {
                Ok(value)
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut bytes = Vec::new();
                while let Some(byte) = seq.next_element::<u8>()? {
                    bytes.push(byte);
                }
                Ok(bytes)
            }
        }
        deserializer.deserialize_bytes(V).map(Bytes)
    }
}

fn compare_bytes(doc: &str, context: &str) {
    let ours = de::from_str::<Bytes>(doc);
    let reference = serde_json::from_str::<Bytes>(doc);
    match (ours, reference) {
        (Ok(ours), Ok(reference)) => assert_eq!(ours, reference, "{context}"),
        (Err(_), Err(_)) => {},
        (Ok(ours), Err(err)) => {
            panic!("{context}: ours accepted {ours:?}, serde_json rejected: {err}")
        },
        (Err(err), Ok(reference)) => {
            panic!("{context}: ours rejected: {err}; serde_json accepted {reference:?}")
        },
    }
}

#[test]
fn bytes_targets_match_serde_json() {
    for (index, &doc) in [
        r#""""#,
        r#""abc""#,
        r#""a\nb""#,
        r#""\"\\\/\b\f\n\r\t""#,
        "\"é中😀\"",
        r#""\u00e9""#,
        r#""\u0000""#,
        "[]",
        "[1,2,3]",
        "[0,255]",
        "[256]",
        "[-1]",
        r#"["a"]"#,
        "null",
        "{}",
        "123",
        "true",
        "\"unterminated",
    ]
    .iter()
    .enumerate()
    {
        compare_bytes(doc, &format!("bytes[{index}] {doc:?}"));
    }
}

#[test]
fn deserializer_bytes_lone_surrogate_divergence_is_documented() {
    let err = de::from_str::<Bytes>(r#""\uD800""#).expect_err("strict string validation rejects");
    assert_eq!(err.kind(), &ErrorKind::InvalidUnicodeEscape);

    // serde_json's byte-string path accepts unpaired surrogates and encodes
    // them as WTF-8 bytes.
    let reference = serde_json::from_str::<Bytes>(r#""\uD800""#)
        .expect("serde_json bytes accepts lone surrogate");
    assert_eq!(reference.0, [0xed, 0xa0, 0x80]);
}

#[test]
fn deserializer_generated_documents_match_serde_json() {
    const CHARS: &[char] = &[
        'a',
        'Z',
        '0',
        ' ',
        '"',
        '\\',
        '/',
        '\u{0}',
        '\u{1}',
        '\t',
        '\n',
        '\r',
        '\u{1f}',
        '\u{7f}',
        'é',
        '中',
        '\u{2028}',
        '\u{2029}',
        '😀',
        '\u{10ffff}',
    ];
    fn random_string(rng: &mut Lcg, chars: &[char]) -> String {
        let len = rng.below(10);
        (0..len)
            .map(|_| {
                let index = (rng.next() >> 33) as usize % chars.len();
                chars[index]
            })
            .collect()
    }
    fn random_value(rng: &mut Lcg, depth: usize, chars: &[char]) -> JsonValue {
        if depth == 0 || rng.chance(4) {
            return match rng.below(7) {
                0 => JsonValue::Null,
                1 => JsonValue::Bool(rng.chance(2)),
                2 => JsonValue::Number(rng.next().cast_signed().into()),
                3 | 5 => JsonValue::Number(rng.next().into()),
                4 => {
                    let bits = rng.next();
                    let value = f64::from_bits(bits);
                    if value.is_finite() {
                        serde_json::Number::from_f64(value)
                            .map_or(JsonValue::Null, JsonValue::Number)
                    } else {
                        JsonValue::Null
                    }
                },
                _ => JsonValue::String(random_string(rng, chars)),
            };
        }
        match rng.below(2) {
            0 => JsonValue::Array(
                (0..rng.below(4))
                    .map(|_| random_value(rng, depth - 1, chars))
                    .collect(),
            ),
            1 => {
                let mut map = serde_json::Map::new();
                for index in 0..rng.below(4) {
                    let mut key = random_string(rng, chars);
                    write!(key, "#{index}").expect("format key suffix");
                    map.insert(key, random_value(rng, depth - 1, chars));
                }
                JsonValue::Object(map)
            },
            _ => unreachable!(),
        }
    }

    let mut rng = Lcg::new(0x5be0_cd19_137e_2179);
    for index in 0..220 {
        let value = random_value(&mut rng, 3, CHARS);
        let doc = serde_json::to_string(&value).expect("serialize generated value");
        compare_json_deserialize(&doc, &format!("generated[{index}] {doc:?}"));
    }
}

#[test]
fn deserializer_generated_malformed_near_misses_match_serde_json() {
    const BASES: &[&str] = &[
        r#"{"a":[1,2,3],"b":"text","c":true,"d":null}"#,
        "[0,1,2,3,4,5]",
        r#"{"nested":{"x":[1,2],"y":"str"}}"#,
        r#"["a","b","c"]"#,
        r#"{"empty":[],"obj":{}}"#,
        "12345",
        r#""hello world""#,
        "true",
    ];
    let mut rng = Lcg::new(0x4f1b_bcdd_1906_af4f);
    for index in 0..450 {
        let base = BASES[(rng.next() >> 33) as usize % BASES.len()];
        let mut chars: Vec<char> = base.chars().collect();
        match rng.below(4) {
            0 => {
                if !chars.is_empty() {
                    let pos = (rng.next() >> 33) as usize % chars.len();
                    chars.remove(pos);
                }
            },
            1 => {
                if !chars.is_empty() {
                    let pos = (rng.next() >> 33) as usize % chars.len();
                    let bad = [
                        ',', ':', ']', '}', '"', '\\', '\'', '\u{0}', '\n', '/', '#', '-',
                    ];
                    chars[pos] = bad[(rng.next() >> 33) as usize % bad.len()];
                }
            },
            2 => {
                if !chars.is_empty() {
                    let len = (rng.next() >> 33) as usize % chars.len();
                    chars.truncate(len);
                }
            },
            _ => {
                let suffix = ["x", ",", "]", " extra", "//", "\u{feff}", ":", "\""];
                let suffix = suffix[(rng.next() >> 33) as usize % suffix.len()];
                chars.extend(suffix.chars());
            },
        }
        let mutated: String = chars.into_iter().collect();
        let context = format!("mutation[{index}] {mutated:?}");
        let ours = de::from_str::<JsonValue>(&mutated);
        let ours_slice = de::from_slice::<JsonValue>(mutated.as_bytes());
        match (&ours, &ours_slice) {
            (Ok(_), Ok(_)) | (Err(_), Err(_)) => {},
            (Ok(_), Err(err)) => {
                panic!("{context}: from_str accepted but from_slice rejected: {err}")
            },
            (Err(_), Ok(_)) => panic!("{context}: from_str rejected but from_slice accepted"),
        }
        match (ours, serde_json::from_str::<JsonValue>(&mutated)) {
            (Ok(ours), Ok(reference)) => {
                assert_json_exact(&ours, &reference, &context);
                let ours_slice = ours_slice.expect("from_slice accepted");
                assert_json_exact(&ours_slice, &reference, &context);
            },
            (Err(_), Err(_)) => {},
            (Ok(ours), Err(err)) => {
                panic!("{context}: ours accepted {ours:?}, serde_json rejected: {err}")
            },
            (Err(err), Ok(reference)) => {
                panic!("{context}: ours rejected: {err}; serde_json accepted {reference:?}")
            },
        }
    }
}

fn assert_ser_matches_serde_json<T>(value: &T, context: &str)
where
    T: Serialize + ?Sized,
{
    let ours = ser::to_string(value)
        .unwrap_or_else(|err| panic!("{context}: ser::to_string rejected: {err}"));
    let reference = serde_json::to_string(value)
        .unwrap_or_else(|err| panic!("{context}: serde_json rejected: {err}"));
    assert_eq!(ours, reference, "{context}: compact");

    let ours_pretty = ser::to_string_pretty(value)
        .unwrap_or_else(|err| panic!("{context}: ser::to_string_pretty rejected: {err}"));
    let reference_pretty = serde_json::to_string_pretty(value)
        .unwrap_or_else(|err| panic!("{context}: serde_json pretty rejected: {err}"));
    assert_eq!(ours_pretty, reference_pretty, "{context}: pretty");

    let parsed_ours: JsonValue = serde_json::from_str(&ours)
        .unwrap_or_else(|err| panic!("{context}: serde_json rejected output {ours:?}: {err}"));
    let parsed_reference: JsonValue = serde_json::from_str(&reference).expect("reference parses");
    assert_json_exact(
        &parsed_ours,
        &parsed_reference,
        &format!("{context}: parsed"),
    );
}

#[test]
fn serializer_valid_documents_match_serde_json() {
    for (index, &doc) in SERDE_VALID_DOCS.iter().enumerate() {
        let dom: DomValue = de::from_str(doc).unwrap();
        let reference: JsonValue = serde_json::from_str(doc).unwrap();
        let compact = ser::to_string(&dom).unwrap();
        let pretty = ser::to_string_pretty(&dom).unwrap();
        assert_eq!(
            compact,
            serde_json::to_string(&reference).unwrap(),
            "valid-serialize[{index}] {doc:?} compact"
        );
        assert_eq!(
            pretty,
            serde_json::to_string_pretty(&reference).unwrap(),
            "valid-serialize[{index}] {doc:?} pretty"
        );
        assert_eq!(
            to_string(&dom),
            compact,
            "valid-serialize[{index}] DOM vs serde compact"
        );
        assert_eq!(
            to_string_pretty(&dom),
            pretty,
            "valid-serialize[{index}] DOM vs serde pretty"
        );
    }
}

#[test]
fn serializer_typed_values_match_serde_json() {
    let doc = TypedDoc {
        id: u64::MAX,
        signed: i64::MIN,
        wide_u: u128::MAX,
        wide_i: i128::MIN,
        ratio: f64::NAN,
        single: f32::INFINITY,
        active: true,
        name: "héllo\n\"quoted\"\u{0}".to_owned(),
        list: vec![Some(0), None, Some(255)],
        tags: BTreeMap::from([("a".to_owned(), -1), ("é".to_owned(), 2)]),
        kind: Kind::Pair(1, -2),
        nested: Some(Box::new(TypedInner {
            x: 7,
            y: "inner".to_owned(),
        })),
    };
    assert_ser_matches_serde_json(&doc, "typed-doc");

    for (variant, kind) in [
        ("unit", Kind::Unit),
        ("new", Kind::New(7)),
        ("pair", Kind::Pair(1, -2)),
        ("named", Kind::Named {
            x: "x".to_owned(),
            y: 2.5,
        }),
    ] {
        let value = TypedDoc {
            ratio: f64::NEG_INFINITY,
            single: f32::NAN,
            kind,
            ..doc.clone()
        };
        assert_ser_matches_serde_json(&value, &format!("typed-{variant}"));
    }
}

#[test]
fn serializer_f32_and_f64_random_values_match_serde_json() {
    let mut rng = Lcg::new(0x1f83_d9ab_fb41_bd6b);
    for index in 0..1800 {
        let bits = rng.next();
        let f64_value = f64::from_bits(bits);
        assert_ser_matches_serde_json(&f64_value, &format!("f64[{index}] {bits:#018x}"));
        let f32_bits = low_u32(bits);
        let f32_value = f32::from_bits(f32_bits);
        assert_ser_matches_serde_json(&f32_value, &format!("f32[{index}] {f32_bits:#010x}"));
    }
}

struct RawBytes<'a>(&'a [u8]);

impl Serialize for RawBytes<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_bytes(self.0)
    }
}

#[test]
fn serializer_bytes_match_serde_json() {
    let mut all = Vec::new();
    for byte in 0u8..=255 {
        all.push(byte);
    }
    for bytes in [b"" as &[u8], b"hi", b"hi\xff", &all] {
        let value = RawBytes(bytes);
        assert_ser_matches_serde_json(&value, &format!("bytes len={}", bytes.len()));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
enum Color {
    Red,
    Green,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct NewtypeKey(&'static str);

struct F64KeyMap(f64);
impl Serialize for F64KeyMap {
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
fn serializer_map_keys_match_serde_json() {
    let mut strings = BTreeMap::new();
    strings.insert("plain", 1);
    strings.insert("a\"b\\c\nd", 2);
    assert_ser_matches_serde_json(&strings, "string-keys");

    let ints = BTreeMap::from([(-2i64, 1u8), (7, 2)]);
    assert_ser_matches_serde_json(&ints, "i64-keys");
    let uints = BTreeMap::from([(0u64, 1u8), (u64::MAX, 2)]);
    assert_ser_matches_serde_json(&uints, "u64-keys");
    let wide_signed = BTreeMap::from([(i128::MIN, 1u8), (i128::MAX, 2)]);
    assert_ser_matches_serde_json(&wide_signed, "i128-keys");
    let wide_unsigned = BTreeMap::from([(0u128, 1u8), (u128::MAX, 2)]);
    assert_ser_matches_serde_json(&wide_unsigned, "u128-keys");
    let bools = BTreeMap::from([(false, 1u8), (true, 2)]);
    assert_ser_matches_serde_json(&bools, "bool-keys");
    let chars = BTreeMap::from([('é', 1u8), ('"', 2)]);
    assert_ser_matches_serde_json(&chars, "char-keys");
    let enums = BTreeMap::from([(Color::Red, 1u8), (Color::Green, 2)]);
    assert_ser_matches_serde_json(&enums, "enum-keys");
    let newtypes = BTreeMap::from([(NewtypeKey("wrapped"), 1u8)]);
    assert_ser_matches_serde_json(&newtypes, "newtype-keys");
    let options = BTreeMap::from([(Some("k"), 1u8), (Some("z"), 2)]);
    assert_ser_matches_serde_json(&options, "option-keys");

    for value in [1.5, f64::MAX, f64::MIN, 5e-324, -0.0] {
        assert_ser_matches_serde_json(&F64KeyMap(value), &format!("f64-key {value}"));
    }
    for value in [1.5f32, f32::MAX, f32::MIN, f32::MIN_POSITIVE, -0.0] {
        assert_ser_matches_serde_json(&F32KeyMap(value), &format!("f32-key {value}"));
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(ser::to_string(&F64KeyMap(value)).is_err());
        assert!(serde_json::to_string(&F64KeyMap(value)).is_err());
    }
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(ser::to_string(&F32KeyMap(value)).is_err());
        assert!(serde_json::to_string(&F32KeyMap(value)).is_err());
    }
}

#[derive(Serialize)]
enum Node {
    Null,
    Bool(bool),
    I64(i64),
    U64(u64),
    I128(i128),
    U128(u128),
    F32(f32),
    F64(f64),
    Str(String),
    Arr(Vec<Node>),
    Map(BTreeMap<String, Node>),
}

const NODE_CHARS: &[char] = &[
    'a',
    'Z',
    '0',
    ' ',
    '"',
    '\\',
    '/',
    '\u{0}',
    '\u{1}',
    '\u{8}',
    '\t',
    '\n',
    '\u{c}',
    '\r',
    '\u{1f}',
    '\u{7f}',
    'é',
    '中',
    '\u{2028}',
    '\u{2029}',
    '😀',
    '\u{10ffff}',
];

fn random_node(rng: &mut Lcg, depth: usize) -> Node {
    if depth == 0 || rng.chance(4) {
        return match rng.below(9) {
            0 => Node::Null,
            1 => Node::Bool(rng.chance(2)),
            2 => Node::I64(rng.next().cast_signed()),
            3 => Node::U64(rng.next()),
            4 => {
                Node::I128(((u128::from(rng.next()) << 64) | u128::from(rng.next())).cast_signed())
            },
            5 => Node::U128((u128::from(rng.next()) << 64) | u128::from(rng.next())),
            6 => Node::F64(f64::from_bits(rng.next())),
            7 => Node::F32(f32::from_bits(low_u32(rng.next()))),
            _ => {
                let len = rng.below(10);
                let text: String = (0..len)
                    .map(|_| NODE_CHARS[rng.below(NODE_CHARS.len())])
                    .collect();
                Node::Str(text)
            },
        };
    }
    match rng.below(2) {
        0 => Node::Arr(
            (0..rng.below(4))
                .map(|_| random_node(rng, depth - 1))
                .collect(),
        ),
        1 => {
            let mut map = BTreeMap::new();
            for index in 0..rng.below(4) {
                let len = rng.below(5);
                let mut key: String = (0..len)
                    .map(|_| NODE_CHARS[rng.below(NODE_CHARS.len())])
                    .collect();
                write!(key, "#{index}").expect("format key suffix");
                map.insert(key, random_node(rng, depth - 1));
            }
            Node::Map(map)
        },
        _ => unreachable!(),
    }
}

#[test]
fn serializer_generated_typed_nodes_match_serde_json() {
    let mut rng = Lcg::new(0xcbbb_9d5d_c105_9ed8);
    for index in 0..240 {
        let node = random_node(&mut rng, 4);
        assert_ser_matches_serde_json(&node, &format!("node[{index}]"));
    }
}
