//! Differential tests: strict JSON deserialization and serde_json agreement
//! on valid documents, mutual rejection on invalid ones.

#![cfg(feature = "serde")]

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;
use serde_json::Value as JsonValue;
use solitary_json::{ErrorKind, Value, de};

const VALID_DOCS: &[&str] = &[
    "null",
    "true",
    "false",
    "0",
    "-1",
    "12345678901234567890",
    "-9223372036854775808",
    "18446744073709551615",
    "1.5",
    "-2.25",
    "0.0",
    "1e10",
    "1e-3",
    "0.1",
    "5e-324",
    "1.7976931348623157e308",
    r#""""#,
    r#""abc""#,
    r#""\"\\\/\b\f\n\r\tA""#,
    r#""😀""#,
    r#""\uD83D\uDE00""#,
    r#""\u0000""#,
    "[]",
    "{}",
    "[1,2,3]",
    r#"{"a":1,"b":[true,null,"c"],"d":{"e":[]}}"#,
    "[[[[1]]]]",
    r#"{"x":{"y":{"z":"w"}}}"#,
    "[0.5,-2.25,1e-3]",
    r#"[{"a":1},{"a":2}]"#,
    "  { \"a\" : [ 1 , 2 ] }  ",
];

fn json_value(doc: &str) -> JsonValue {
    de::from_str(doc).unwrap_or_else(|e| panic!("ours rejected {doc:?}: {e}"))
}

#[test]
fn valid_documents_match_serde_json_value() {
    for &doc in VALID_DOCS {
        let ours = json_value(doc);
        let reference: JsonValue = serde_json::from_str(doc).unwrap();
        assert_eq!(ours, reference, "doc {doc:?}");
    }
}

#[test]
fn own_value_deserializes_valid_documents() {
    for &doc in VALID_DOCS {
        let value: Value = de::from_str(doc).unwrap_or_else(|e| panic!("doc {doc:?}: {e}"));
        if doc.trim_start().starts_with('"') && doc.trim_end().ends_with('"') {
            assert!(value.is_str(), "doc {doc:?}");
        }
    }
    let value: Value = de::from_str(r#"{"a":1,"b":[true,null,"c"],"d":{"e":[]}}"#).unwrap();
    assert_eq!(value["a"], Value::U64(1));
    assert_eq!(value["b"][0], Value::Bool(true));
    assert_eq!(value["b"][1], Value::Null);
    assert_eq!(value["b"][2], Value::Str("c".into()));
    assert_eq!(value["d"]["e"], Value::Array(Vec::new()));
}

#[derive(Deserialize, PartialEq, Debug)]
struct Doc {
    id: u64,
    name: String,
    scores: Vec<f64>,
    kind: Kind,
    optional: Option<bool>,
}

#[derive(Deserialize, PartialEq, Debug)]
enum Kind {
    Unit,
    New(i32),
    Pair(u8, u8),
    Named { x: String },
}

#[test]
fn typed_structs_and_enums_match_serde_json() {
    let docs = [
        r#"{"id":1,"name":"a","scores":[1,2.5,-3e2],"kind":"Unit","optional":null}"#,
        r#"{"id":18446744073709551615,"name":"","scores":[],"kind":{"New":-7},"optional":true}"#,
        r#"{"id":0,"name":"x","scores":[0.1],"kind":{"Pair":[1,2]},"optional":false}"#,
        r#"{"id":7,"name":"y","scores":[5e-324],"kind":{"Named":{"x":"z"}},"optional":null}"#,
    ];
    for &doc in &docs {
        let ours: Doc = de::from_str(doc).unwrap_or_else(|e| panic!("doc {doc:?}: {e}"));
        let reference: Doc = serde_json::from_str(doc).unwrap();
        assert_eq!(ours, reference, "doc {doc:?}");
    }
}

#[test]
fn number_conversion_matches_serde_json() {
    let numeric = [
        "0",
        "-1",
        "1",
        "1.5",
        "-2.25",
        "1e10",
        "1e-3",
        "0.1",
        "5e-324",
        "1.7976931348623157e308",
        "9007199254740993",
        "9007199254740993.0",
    ];
    for doc in numeric {
        let ours = de::from_str::<f64>(doc).unwrap();
        let reference = serde_json::from_str::<f64>(doc).unwrap();
        assert_eq!(ours.to_bits(), reference.to_bits(), "doc {doc}");

        let ours_unsigned = de::from_str::<u64>(doc).ok();
        let serde_unsigned = serde_json::from_str::<u64>(doc).ok();
        assert_eq!(ours_unsigned, serde_unsigned, "u64 doc {doc}");

        let ours_signed = de::from_str::<i64>(doc).ok();
        let serde_signed = serde_json::from_str::<i64>(doc).ok();
        assert_eq!(ours_signed, serde_signed, "i64 doc {doc}");
    }
    // Negative zero with a float spelling keeps its sign.
    let ours = de::from_str::<f64>("-0.0").unwrap();
    let reference = serde_json::from_str::<f64>("-0.0").unwrap();
    assert_eq!(ours.to_bits(), reference.to_bits());
    // Integer -0 folds into the integer variant in this crate's DOM model,
    // so a direct f64 target receives positive zero (recorded divergence).
    let ours = de::from_str::<f64>("-0").unwrap();
    assert!(ours == 0.0 && !ours.is_sign_negative());
    let value: Value = de::from_str("-0").unwrap();
    assert!(matches!(value, Value::I64(0)));
}

#[test]
fn float_overflow_rejected_like_serde_json() {
    for doc in [
        "1e309",
        "-1e309",
        "1e400",
        "-1e400",
        "1e99999999999999999999",
    ] {
        assert!(de::from_str::<f64>(doc).is_err(), "ours f64 doc {doc}");
        assert!(
            serde_json::from_str::<f64>(doc).is_err(),
            "serde_json f64 doc {doc}"
        );
        assert!(de::from_str::<Value>(doc).is_err(), "ours Value doc {doc}");
        assert!(
            serde_json::from_str::<JsonValue>(doc).is_err(),
            "serde_json Value doc {doc}"
        );
    }
    let big = "9".repeat(1000);
    assert!(de::from_str::<Value>(&big).is_err());
    assert!(serde_json::from_str::<JsonValue>(&big).is_err());

    // 1e39 is finite in f64 but overflows f32.
    assert_eq!(
        de::from_str::<f64>("1e39").unwrap(),
        serde_json::from_str::<f64>("1e39").unwrap()
    );
    assert!(de::from_str::<f32>("1e39").is_err());
    assert!(serde_json::from_str::<f32>("1e39").is_err());

    // Underflow to zero is accepted and matches the sign.
    for doc in ["1e-400", "-1e-400", "0e99999999999999999999"] {
        let ours = de::from_str::<f64>(doc).unwrap();
        let reference = serde_json::from_str::<f64>(doc).unwrap();
        assert_eq!(ours.to_bits(), reference.to_bits(), "doc {doc}");
    }
}

#[test]
fn integer_map_keys_match_serde_json() {
    let docs = [
        r#"{"1":1,"2":2}"#,
        r#"{"-1":1,"0":2,"127":3}"#,
        r#"{"9223372036854775807":1,"-9223372036854775808":2}"#,
    ];
    for doc in docs {
        let ours: HashMap<i64, u8> = de::from_str(doc).unwrap();
        let reference: HashMap<i64, u8> = serde_json::from_str(doc).unwrap();
        assert_eq!(ours, reference, "doc {doc}");
    }
    let ours: HashMap<u8, u8> = de::from_str(r#"{"0":1,"255":2}"#).unwrap();
    let reference: HashMap<u8, u8> = serde_json::from_str(r#"{"0":1,"255":2}"#).unwrap();
    assert_eq!(ours, reference);

    // Both reject the same out-of-range and malformed keys.
    for doc in [
        r#"{"256":1}"#,
        r#"{"-1":1}"#,
        r#"{"01":1}"#,
        r#"{"+1":1}"#,
        r#"{"1.5":1}"#,
        r#"{"abc":1}"#,
    ] {
        assert!(
            de::from_str::<HashMap<u8, u8>>(doc).is_err(),
            "ours u8 key doc {doc}"
        );
        assert!(
            serde_json::from_str::<HashMap<u8, u8>>(doc).is_err(),
            "serde_json u8 key doc {doc}"
        );
    }
}

#[test]
fn duplicate_keys_match_serde_json_with_preserve_order() {
    let doc = r#"{"b":1,"a":2,"b":3}"#;
    let ours = json_value(doc);
    let reference: JsonValue = serde_json::from_str(doc).unwrap();
    assert_eq!(ours, reference);
    assert_eq!(
        serde_json::to_string(&ours).unwrap(),
        serde_json::to_string(&reference).unwrap()
    );
    let ours: BTreeMap<String, u8> = de::from_str(r#"{"b":1,"a":2,"b":3}"#).unwrap();
    let reference: BTreeMap<String, u8> = serde_json::from_str(r#"{"b":1,"a":2,"b":3}"#).unwrap();
    assert_eq!(ours, reference);
}

const INVALID_DOCS: &[&str] = &[
    "",
    " ",
    "\n\t",
    "nul",
    "tru",
    "truex",
    "falsey",
    "nullx",
    "-",
    "+1",
    ".5",
    "5.",
    "01",
    "-01",
    "00",
    "1e",
    "1e+",
    "1e-",
    "0x10",
    "NaN",
    "Infinity",
    "-Infinity",
    "1.2.3",
    "1a",
    "[1,]",
    "[,1]",
    "[1 2]",
    "[1",
    "{",
    r#"{"a":1,}"#,
    r#"{"a" 1}"#,
    r#"{"a":}"#,
    "{a:1}",
    "{'a':1}",
    "{1:2}",
    "\"abc",
    "\"a\\",
    "\"\\",
    "\"a\\\"",
    "\"a\nb\"",
    "\"a\tb\"",
    r#""\x""#,
    r#""\v""#,
    r#""\0""#,
    r#""\'""#,
    r#""\u12""#,
    r#""\uZZZZ""#,
    r#""\uD800""#,
    r#""\uDC00""#,
    r#""\uD800\u0041""#,
    r#""\uD800\uD800""#,
    "// comment\n1",
    "/* c */1",
    "1 // c",
    "1,",
    "[1,2]]",
    r#"{"a":1}}"#,
    r#"{"a":1} extra"#,
    "'single'",
    "\x0b1",
    "\u{a0}1",
    "\"a\x01b\"",
    r#"{"a":1 "b":2}"#,
];

#[test]
fn invalid_documents_are_rejected_by_both() {
    for &doc in INVALID_DOCS {
        let ours = de::from_str::<JsonValue>(doc);
        assert!(ours.is_err(), "ours accepted {doc:?}");
        let err = ours.unwrap_err();
        assert!(
            err.line() >= 1 && err.column() >= 1,
            "unlocated {doc:?}: {err}"
        );

        let reference = serde_json::from_str::<JsonValue>(doc);
        assert!(reference.is_err(), "serde_json accepted {doc:?}");
    }
}

#[test]
fn trailing_input_and_depth_limit_error_shapes() {
    let err = de::from_str::<Value>("1 2").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::TrailingCharacters);
    assert_eq!((err.offset(), err.line(), err.column()), (2, 1, 3));

    let doc = format!(
        "{}1{}",
        "[".repeat(solitary_json::MAX_DEPTH),
        "]".repeat(solitary_json::MAX_DEPTH)
    );
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            assert!(de::from_str::<serde::de::IgnoredAny>(&doc).is_ok());
            let too_deep = format!(
                "{}1{}",
                "[".repeat(solitary_json::MAX_DEPTH + 1),
                "]".repeat(solitary_json::MAX_DEPTH + 1)
            );
            let err = de::from_str::<serde::de::IgnoredAny>(&too_deep).unwrap_err();
            assert_eq!(err.kind(), &ErrorKind::DepthLimitExceeded);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
#[allow(clippy::cast_precision_loss)] // integer-to-f64 conversion is the DOM fallback semantics
fn decimal_fast_path_matches_parser_and_serde_json() {
    let tokens = [
        "0",
        "1",
        "-1",
        "0.0",
        "-0.0",
        "-0e0",
        "0.1",
        "0.537",
        "0.000123",
        "1.5",
        "123.456",
        "123456789012345.0",
        "9007199254740992.0",
        "9007199254740993.0",
        "9007199254740993.5",
        "1e22",
        "1e-22",
        "1.23e22",
        "1.23e-22",
        "1e23",
        "1e-23",
        "0.0000000000000000001",
        "0.00000000000000000001",
        "5e-324",
        "2.2250738585072014e-308",
        "1.7976931348623157e308",
        "18446744073709551615",
        "18446744073709551616",
        "-9999999999999999999",
        "340282366920938463463374607431768211455",
    ];
    for token in tokens {
        let ours = de::from_str::<f64>(token).unwrap_or_else(|e| panic!("{token}: {e}"));
        let reference =
            serde_json::from_str::<f64>(token).unwrap_or_else(|e| panic!("{token}: {e}"));
        assert_eq!(ours.to_bits(), reference.to_bits(), "f64 {token}");
        let dom = solitary_json::from_str(token).unwrap_or_else(|e| panic!("{token}: {e}"));
        let dom_bits = match dom {
            Value::F64(f) => f.to_bits(),
            Value::U64(u) => (u as f64).to_bits(),
            Value::I64(i) => (i as f64).to_bits(),
            other => panic!("{token}: unexpected DOM value {other:?}"),
        };
        assert_eq!(ours.to_bits(), dom_bits, "DOM {token}");
        let via_serde: Value = de::from_str(token).unwrap();
        assert_eq!(via_serde, dom, "Value {token}");
    }
}

#[allow(clippy::cast_precision_loss)] // integer-to-f64 conversion is the DOM fallback semantics
fn dom_f64_bits(value: &Value) -> u64 {
    match value {
        Value::F64(f) => f.to_bits(),
        Value::U64(u) => (*u as f64).to_bits(),
        Value::I64(i) => (*i as f64).to_bits(),
        other => panic!("unexpected DOM value {other:?}"),
    }
}

fn check_number_scanner_token(token: &str) {
    let dom = solitary_json::from_str(token).unwrap_or_else(|e| panic!("DOM {token}: {e}"));
    let ours: Value = de::from_str(token).unwrap_or_else(|e| panic!("de {token}: {e}"));
    assert_eq!(ours, dom, "Value {token}");
    let ours_f = de::from_str::<f64>(token).unwrap_or_else(|e| panic!("f64 {token}: {e}"));
    assert_eq!(ours_f.to_bits(), dom_f64_bits(&dom), "DOM f64 {token}");
    let reference_f = serde_json::from_str::<f64>(token)
        .unwrap_or_else(|e| panic!("serde_json f64 {token}: {e}"));
    assert_eq!(
        ours_f.to_bits(),
        reference_f.to_bits(),
        "serde_json f64 {token}"
    );
    assert!(
        de::from_str::<serde::de::IgnoredAny>(token).is_ok(),
        "IgnoredAny {token}"
    );
    assert_eq!(
        de::from_str::<u64>(token).ok(),
        serde_json::from_str::<u64>(token).ok(),
        "u64 {token}"
    );
    assert_eq!(
        de::from_str::<i64>(token).ok(),
        serde_json::from_str::<i64>(token).ok(),
        "i64 {token}"
    );
    assert_eq!(
        de::from_str::<i128>(token).ok(),
        serde_json::from_str::<i128>(token).ok(),
        "i128 {token}"
    );
    assert_eq!(
        de::from_str::<u128>(token).ok(),
        serde_json::from_str::<u128>(token).ok(),
        "u128 {token}"
    );
}

#[test]
fn swar_number_scanner_boundaries_match_dom_and_serde_json() {
    for len in 1..=45_usize {
        let mut digits = String::new();
        for i in 0..len {
            let digit = if i == 0 {
                b'1'
            } else {
                b'0' + u8::try_from((i * 7) % 9).unwrap()
            };
            digits.push(char::from(digit));
        }
        for prefix in ["", "-"] {
            let token = format!("{prefix}{digits}");
            check_number_scanner_token(&token);
            for frac_len in [1_usize, 3, 17, 19, 23] {
                let frac = format!("{}1", "0".repeat(frac_len - 1));
                check_number_scanner_token(&format!("{prefix}{digits}.{frac}"));
            }
        }
    }
    for token in [
        "0.1",
        "0.000123",
        "9007199254740992.0",
        "9007199254740993.0",
        "9007199254740993.5",
        "1e22",
        "1e-22",
        "1.23e22",
        "1.23e-22",
        "1e23",
        "1e-23",
        "0.0000000000000000001",
        "0.00000000000000000001",
        "5e-324",
        "2.2250738585072014e-308",
        "1.7976931348623157e308",
        "1.5e308",
        "-1.5e308",
        "1.5e-400",
        "-1.5e-400",
        "1.5e-99999999999999999999",
        "-1.5e-99999999999999999999",
        "-0.0",
        "-0e0",
        "-0.0000000000000000001",
        "0e99999999999999999999",
        "-0e99999999999999999999",
        "10000000000000000000",
        "100000000000000000000",
        "-10000000000000000000",
        "-9999999999999999999",
        "18446744073709551615",
        "18446744073709551616",
        "340282366920938463463374607431768211455",
        "340282366920938463463374607431768211456",
    ] {
        check_number_scanner_token(token);
    }
}

#[test]
fn swar_string_scanner_boundaries_match_dom_and_serde_json() {
    for len in 0..=36_usize {
        for unit in ["a", "é", "😀"] {
            let doc = format!("\"{}\"", unit.repeat(len));
            let ours = de::from_str::<String>(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
            let reference: String =
                serde_json::from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
            assert_eq!(ours, reference, "String len {len} unit {unit}");
            let ours_value: Value = de::from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
            let dom = solitary_json::from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
            assert_eq!(ours_value, dom, "Value len {len} unit {unit}");
            assert!(
                de::from_str::<serde::de::IgnoredAny>(&doc).is_ok(),
                "IgnoredAny len {len} unit {unit}"
            );
        }
    }
    for pos in 0..=36_usize {
        let mut content = "a".repeat(40);
        content.insert_str(pos, "\\n");
        let doc = format!("\"{content}\"");
        let ours = de::from_str::<String>(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
        let reference: String = serde_json::from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
        assert_eq!(ours, reference, "escape pos {pos}");
        let ours_value: Value = de::from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
        let dom = solitary_json::from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
        assert_eq!(ours_value, dom, "escape Value pos {pos}");
        assert!(de::from_str::<serde::de::IgnoredAny>(&doc).is_ok());
    }
    for pos in [0_usize, 7, 8, 15, 16, 17, 31, 32, 33] {
        for control in [0_u8, 1, 8, 10, 13, 31] {
            let mut content = "a".repeat(40);
            content.insert(pos, char::from(control));
            let doc = format!("\"{content}\"");
            assert!(
                de::from_str::<String>(&doc).is_err(),
                "de control {control} at {pos}"
            );
            assert!(
                de::from_str::<serde::de::IgnoredAny>(&doc).is_err(),
                "ignored control {control} at {pos}"
            );
            assert!(
                serde_json::from_str::<serde_json::Value>(&doc).is_err(),
                "serde control {control} at {pos}"
            );
        }
    }
}

#[test]
fn swar_string_scanner_mixed_boundaries_match_dom_and_serde_json() {
    for prefix in ["", "é", "😀", "abcdefg"] {
        let base_len = prefix.len();
        for pos in base_len..=base_len + 20 {
            for insertion in [
                "\\n",
                "\\\"",
                "\\\\",
                "\\u03bb",
                "\\uD83D\\uDE00",
                "é",
                "😀",
            ] {
                let mut content = format!("{prefix}{}", "b".repeat(28));
                content.insert_str(pos, insertion);
                let doc = format!("\"{content}\"");
                let ours = de::from_str::<String>(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
                let reference: String = serde_json::from_str(&doc).unwrap();
                assert_eq!(ours, reference, "doc {doc:?}");
                let ours_value: Value = de::from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e}"));
                let dom = solitary_json::from_str(&doc).unwrap();
                assert_eq!(ours_value, dom, "dom {doc:?}");
                assert!(de::from_str::<serde::de::IgnoredAny>(&doc).is_ok());
            }
        }
    }
    for prefix in ["", "é", "😀"] {
        let base_len = prefix.len();
        for pos in base_len..=base_len + 20 {
            for control in [0x00_u8, 0x01, 0x09, 0x0a, 0x0d, 0x1f] {
                let mut content = format!("{prefix}{}", "b".repeat(28));
                content.insert(pos, char::from(control));
                let doc = format!("\"{content}\"");
                let expected = solitary_json::from_str(&doc).unwrap_err();
                let error_offset = pos + 1;
                assert_eq!(expected.offset(), error_offset, "dom {control} at {pos}");
                for err in [
                    de::from_str::<String>(&doc).unwrap_err(),
                    de::from_str::<Value>(&doc).unwrap_err(),
                    de::from_str::<serde::de::IgnoredAny>(&doc).unwrap_err(),
                ] {
                    assert_eq!(err.kind(), expected.kind(), "kind {control} at {pos}");
                    assert_eq!(err.offset(), error_offset, "offset {control} at {pos}");
                }
                assert!(serde_json::from_str::<serde_json::Value>(&doc).is_err());
            }
        }
    }
    for prefix in ["", "é", "😀"] {
        for len in 0..=24_usize {
            let doc = format!("\"{prefix}{}", "b".repeat(len));
            let dom_err = solitary_json::from_str(&doc).unwrap_err();
            assert_eq!(dom_err.kind(), &ErrorKind::UnterminatedString);
            assert_eq!(dom_err.offset(), 0);
            for err in [
                de::from_str::<String>(&doc).unwrap_err(),
                de::from_str::<Value>(&doc).unwrap_err(),
                de::from_str::<serde::de::IgnoredAny>(&doc).unwrap_err(),
            ] {
                assert_eq!(err.kind(), &ErrorKind::UnterminatedString);
                assert_eq!(err.offset(), 0);
            }
            assert!(serde_json::from_str::<String>(&doc).is_err());
        }
    }
    for prefix in ["", "é", "😀"] {
        for len in 0..=24_usize {
            for trailing in 1..=4_usize {
                let doc = format!("\"{prefix}{}{}", "b".repeat(len), "\\".repeat(trailing));
                let dom_err = solitary_json::from_str(&doc).unwrap_err();
                assert_eq!(dom_err.kind(), &ErrorKind::UnterminatedString, "{doc:?}");
                assert_eq!(dom_err.offset(), 0, "{doc:?}");
                for err in [
                    de::from_str::<String>(&doc).unwrap_err(),
                    de::from_str::<Value>(&doc).unwrap_err(),
                    de::from_str::<serde::de::IgnoredAny>(&doc).unwrap_err(),
                ] {
                    assert_eq!(err.kind(), &ErrorKind::UnterminatedString, "{doc:?}");
                    assert_eq!(err.offset(), dom_err.offset(), "{doc:?}");
                    assert_eq!(err.line(), dom_err.line(), "{doc:?}");
                    assert_eq!(err.column(), dom_err.column(), "{doc:?}");
                }
                assert!(serde_json::from_str::<String>(&doc).is_err(), "{doc:?}");
            }
        }
    }
}

#[test]
fn swar_number_scanner_edges_and_fraction_blocks_match() {
    for token in [
        "9223372036854775807",
        "9223372036854775808",
        "9223372036854775809",
        "9999999999999999999",
        "10000000000000000000",
        "18446744073709551615",
        "18446744073709551616",
        "18446744073709551617",
        "99999999999999999999",
        "100000000000000000000",
        "170141183460469231731687303715884105727",
        "170141183460469231731687303715884105728",
        "340282366920938463463374607431768211455",
        "340282366920938463463374607431768211456",
        "-9223372036854775807",
        "-9223372036854775808",
        "-9223372036854775809",
        "-9223372036854775810",
        "-9999999999999999999",
        "-10000000000000000000",
        "-18446744073709551615",
        "-18446744073709551616",
        "-99999999999999999999",
        "-100000000000000000000",
        "-170141183460469231731687303715884105728",
        "-170141183460469231731687303715884105729",
    ] {
        check_number_scanner_token(token);
    }
    let ints = [
        "0",
        "1",
        "9007199254740992",
        "12345678901234567",
        "1234567890123456789",
        "10000000000000000000",
    ];
    let fracs = [
        "0",
        "1234567",
        "12345678",
        "123456789",
        "000000001",
        "9876543210987654321098765",
    ];
    for int in ints {
        for frac in fracs {
            for exp in ["", "e-7", "e+7"] {
                for sign in ["", "-"] {
                    let token = format!("{sign}{int}.{frac}{exp}");
                    check_number_scanner_token(&token);
                }
            }
        }
    }
    for doc in [
        r#"{"a":123456789012345678.12345678}"#,
        "[9007199254740993, 0.0000000000000000001, -9223372036854775809]",
        r#"{ "a" : 1.234567890123456e-10 }"#,
    ] {
        let dom = solitary_json::from_str(doc).unwrap();
        let ours: Value = de::from_str(doc).unwrap();
        assert_eq!(ours, dom, "doc {doc}");
        assert!(de::from_str::<serde::de::IgnoredAny>(doc).is_ok());
    }
}

#[test]
fn whitespace_and_compact_delimiter_paths_match_serde_json() {
    for whitespace in ["", " ", "\t", "\n", "\r\n"] {
        for doc in [
            format!("{whitespace}[{whitespace}]{whitespace}"),
            format!(
                "{whitespace}[{whitespace}1{whitespace},{whitespace}2{whitespace}]{whitespace}"
            ),
            format!("{whitespace}{{{whitespace}}}{whitespace}"),
            format!(
                "{whitespace}{{{whitespace}\"a\"{whitespace}:{whitespace}1{whitespace},\
                 {whitespace}\"b\"{whitespace}:{whitespace}[{whitespace}2{whitespace},\
                 {whitespace}3{whitespace}]{whitespace}}}{whitespace}"
            ),
            format!(
                "{whitespace}{{{whitespace}\"a\"{whitespace}:\
                 {whitespace}null{whitespace}}}{whitespace}"
            ),
        ] {
            let ours = json_value(&doc);
            let reference: JsonValue = serde_json::from_str(&doc).unwrap();
            assert_eq!(ours, reference, "doc {doc:?}");
            let ours_value: Value = de::from_str(&doc).unwrap();
            let dom = solitary_json::from_str(&doc).unwrap();
            assert_eq!(ours_value, dom, "dom {doc:?}");
            de::from_str::<serde::de::IgnoredAny>(&doc).unwrap();
        }
    }

    let invalid: &[(&str, Option<&str>, usize)] = &[
        ("[1,]", Some("trailing comma"), 3),
        ("[1, ]", Some("trailing comma"), 4),
        ("[1,\n]", Some("trailing comma"), 4),
        ("[1,", None, 3),
        ("[1 2]", Some("expected ',' or ']'"), 3),
        ("[1\n2]", Some("expected ',' or ']'"), 3),
        ("[1", None, 2),
        ("[", None, 1),
        (r#"{"a":1,}"#, Some("trailing comma"), 7),
        ("{\"a\":1,\n}", Some("trailing comma"), 8),
        (r#"{"a":1, }"#, Some("trailing comma"), 8),
        (r#"{"a":1,"#, None, 7),
        (r#"{"a" 1}"#, Some("expected ':'"), 5),
        ("{\"a\"\n1}", Some("expected ':'"), 5),
        (r#"{"a"}"#, Some("expected ':'"), 4),
        (r#"{"a":1 "b":2}"#, Some("expected ',' or '}'"), 7),
        ("{\"a\":1\n\"b\":2}", Some("expected ',' or '}'"), 7),
        (r#"{"a":1]"#, Some("expected ',' or '}'"), 6),
        (r#"{"a":1"#, None, 6),
        ("{", None, 1),
    ];
    for &(doc, message, offset) in invalid {
        for err in [
            de::from_str::<Value>(doc).unwrap_err(),
            de::from_str::<serde::de::IgnoredAny>(doc).unwrap_err(),
        ] {
            assert_eq!(err.offset(), offset, "doc {doc:?}");
            match message {
                Some(message) => {
                    assert_eq!(
                        err.kind(),
                        &ErrorKind::Syntax(message.into()),
                        "doc {doc:?}"
                    );
                },
                None => assert_eq!(err.kind(), &ErrorKind::UnexpectedEof, "doc {doc:?}"),
            }
        }
        assert!(
            serde_json::from_str::<serde_json::Value>(doc).is_err(),
            "doc {doc:?}"
        );
    }

    assert_eq!(
        de::from_str::<Vec<Option<u8>>>("[ null ,\t1 ]").unwrap(),
        vec![None, Some(1)]
    );
    assert_eq!(de::from_str::<(u8, u8)>("[ 1 ,\t2 ]").unwrap(), (1, 2));
    let map: HashMap<String, Option<u8>> = de::from_str("{ \"a\" : null , \"b\" : 1 }").unwrap();
    assert_eq!(map.get("a"), Some(&None));
    assert_eq!(map.get("b"), Some(&Some(1)));
}

#[test]
fn wide_integer_keys_f32_and_skipped_number_contract() {
    // Skipped ignored values validate grammar without rounding or converting,
    // while value targets reject float overflow and integer values past 128 bits.
    let huge_integer = "9".repeat(400);
    for token in [
        "1e309",
        "-1e309",
        "1e99999999999999999999",
        huge_integer.as_str(),
    ] {
        assert!(
            de::from_str::<serde::de::IgnoredAny>(token).is_ok(),
            "IgnoredAny {token}"
        );
        let err = de::from_str::<Value>(token).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "Value {token}");
        assert_eq!(err.offset(), 0, "Value {token}");
    }
    // Past 128 bits is an explicit integer-target error while the DOM-style
    // fallback stays a finite f64 and skipped values stay unrounded.
    let wide_over = "340282366920938463463374607431768211456";
    assert!(de::from_str::<serde::de::IgnoredAny>(wide_over).is_ok());
    assert!(matches!(
        de::from_str::<Value>(wide_over),
        Ok(Value::F64(_))
    ));
    assert_eq!(
        de::from_str::<u128>(wide_over).unwrap_err().kind(),
        &ErrorKind::InvalidNumber
    );
    assert_eq!(
        de::from_str::<i128>("-170141183460469231731687303715884105729")
            .unwrap_err()
            .kind(),
        &ErrorKind::InvalidNumber
    );
    for (doc, offset, line, column) in [
        ("\n 1e2x", 2, 2, 2),
        ("[\n  1e+,\n  2]", 4, 2, 3),
        ("{\n  \"a\": 1.2.3\n}", 9, 2, 8),
    ] {
        let dom = solitary_json::from_str(doc).unwrap_err();
        for err in [
            de::from_str::<Value>(doc).unwrap_err(),
            de::from_str::<serde::de::IgnoredAny>(doc).unwrap_err(),
        ] {
            assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "doc {doc:?}");
            assert_eq!(err.offset(), offset, "doc {doc:?}");
            assert_eq!(err.line(), line, "doc {doc:?}");
            assert_eq!(err.column(), column, "doc {doc:?}");
            assert_eq!(err.offset(), dom.offset(), "doc {doc:?}");
        }
    }

    let wide_u: HashMap<u128, u8> = de::from_str(
        r#"{"0":1,"18446744073709551616":2,"340282366920938463463374607431768211455":3}"#,
    )
    .unwrap();
    let reference_u: HashMap<u128, u8> = serde_json::from_str(
        r#"{"0":1,"18446744073709551616":2,"340282366920938463463374607431768211455":3}"#,
    )
    .unwrap();
    assert_eq!(wide_u, reference_u);
    let wide_i: HashMap<i128, u8> =
        de::from_str(r#"{"-0":1,"-170141183460469231731687303715884105728":2}"#).unwrap();
    let reference_i: HashMap<i128, u8> =
        serde_json::from_str(r#"{"-170141183460469231731687303715884105728":2}"#).unwrap();
    assert_eq!(wide_i.get(&0), Some(&1));
    assert_eq!(wide_i.get(&i128::MIN), Some(&2));
    assert_eq!(wide_i.get(&i128::MIN), reference_i.get(&i128::MIN));
    for doc in [
        r#"{"340282366920938463463374607431768211456":1}"#,
        r#"{"-170141183460469231731687303715884105729":1}"#,
    ] {
        assert!(
            de::from_str::<HashMap<u128, u8>>(doc).is_err(),
            "u128 key {doc}"
        );
        assert!(
            de::from_str::<HashMap<i128, u8>>(doc).is_err(),
            "i128 key {doc}"
        );
        assert!(
            serde_json::from_str::<HashMap<u128, u8>>(doc).is_err(),
            "serde_json key {doc}"
        );
        assert!(
            serde_json::from_str::<HashMap<i128, u8>>(doc).is_err(),
            "serde_json key {doc}"
        );
    }

    // f32 targets round once directly from the decimal token.
    for token in [
        "1.5",
        "-0.0",
        "-0e0",
        "16777217",
        "18446744073709551616",
        "1.0000000596046448",
        "3.4028235e38",
        "-1e-50",
    ] {
        let ours = de::from_str::<f32>(token).unwrap();
        let reference = serde_json::from_str::<f32>(token).unwrap();
        assert_eq!(ours.to_bits(), reference.to_bits(), "f32 {token}");
    }
    for token in ["1e39", "-1e39", "3.5e38"] {
        assert_eq!(
            de::from_str::<f32>(token).unwrap_err().kind(),
            &ErrorKind::InvalidNumber,
            "f32 overflow {token}"
        );
        assert!(
            serde_json::from_str::<f32>(token).is_err(),
            "serde_json f32 {token}"
        );
    }
}
