//! Differential parser and DOM serializer tests against `serde_json`.

mod common;

use std::fmt::Write as _;

use common::{Lcg, low_u32, mutate_document};
use serde_json::{Number as JsonNumber, Value as JsonValue};
use solitary_json::{Str, Value, from_slice, from_str, to_string, to_string_pretty};

fn reference(value: &Value<'_>) -> JsonValue {
    match value {
        Value::Null => JsonValue::Null,
        Value::Bool(b) => JsonValue::Bool(*b),
        Value::I64(n) => JsonValue::Number(JsonNumber::from(*n)),
        Value::U64(n) => JsonValue::Number(JsonNumber::from(*n)),
        Value::F64(n) => JsonNumber::from_f64(*n)
            .map(JsonValue::Number)
            .expect("parsed DOM floats are finite"),
        Value::Str(s) => JsonValue::String(s.as_str().to_owned()),
        Value::Array(items) => JsonValue::Array(items.iter().map(reference).collect()),
        Value::Object(members) => JsonValue::Object(
            members
                .iter()
                .map(|(k, v)| (k.as_str().to_owned(), reference(v)))
                .collect(),
        ),
    }
}

/// Reference model for serialization: non-finite floats become `null`,
/// matching strict JSON output on both sides.
fn reference_for_output(value: &Value<'_>) -> JsonValue {
    match value {
        Value::F64(n) if !n.is_finite() => JsonValue::Null,
        Value::Array(items) => JsonValue::Array(items.iter().map(reference_for_output).collect()),
        Value::Object(members) => JsonValue::Object(
            members
                .iter()
                .map(|(k, v)| (k.as_str().to_owned(), reference_for_output(v)))
                .collect(),
        ),
        other => reference(other),
    }
}

fn assert_exact(ours: &Value<'_>, reference: &JsonValue, context: &str) {
    match ours {
        Value::Null => assert!(reference.is_null(), "{context}: {reference:?}"),
        Value::Bool(b) => assert_eq!(reference.as_bool(), Some(*b), "{context}"),
        Value::Str(s) => assert_eq!(reference.as_str(), Some(s.as_str()), "{context}"),
        Value::U64(u) => {
            let number = reference
                .as_number()
                .unwrap_or_else(|| panic!("{context}: expected number {u}, got {reference:?}"));
            assert!(
                number.is_u64(),
                "{context}: expected unsigned integer {u}, got {number:?}"
            );
            assert_eq!(number.as_u64(), Some(*u), "{context}");
        },
        Value::I64(i) => {
            let number = reference
                .as_number()
                .unwrap_or_else(|| panic!("{context}: expected number {i}, got {reference:?}"));
            assert!(
                number.is_i64() && !number.is_u64(),
                "{context}: expected negative integer {i}, got {number:?}"
            );
            assert_eq!(number.as_i64(), Some(*i), "{context}");
        },
        Value::F64(f) => {
            let number = reference
                .as_number()
                .unwrap_or_else(|| panic!("{context}: expected float {f:?}, got {reference:?}"));
            assert!(
                number.is_f64(),
                "{context}: expected float {f:?}, got {number:?}"
            );
            let actual = number.as_f64().expect("float number");
            assert_eq!(
                actual.to_bits(),
                f.to_bits(),
                "{context}: float bits for {f:?}"
            );
        },
        Value::Array(items) => {
            let array = reference
                .as_array()
                .unwrap_or_else(|| panic!("{context}: expected array, got {reference:?}"));
            assert_eq!(array.len(), items.len(), "{context}: array length");
            for (index, (ours, theirs)) in items.iter().zip(array).enumerate() {
                assert_exact(ours, theirs, &format!("{context}[{index}]"));
            }
        },
        Value::Object(members) => {
            let object = reference
                .as_object()
                .unwrap_or_else(|| panic!("{context}: expected object, got {reference:?}"));
            assert_eq!(object.len(), members.len(), "{context}: object length");
            let mut ours_iter = members.iter();
            let mut theirs_iter = object.iter();
            for (index, ((key, value), (their_key, their_value))) in
                (&mut ours_iter).zip(&mut theirs_iter).enumerate()
            {
                assert_eq!(their_key, key.as_str(), "{context}: key #{index}");
                assert_exact(value, their_value, &format!("{context}[{key:?}]"));
            }
        },
    }
}

fn compare_valid_document<'a>(doc: &'a str, context: &str) -> Value<'a> {
    let ours = from_str(doc).unwrap_or_else(|err| panic!("{context}: ours rejected: {err}"));
    let reference_value: JsonValue = serde_json::from_str(doc)
        .unwrap_or_else(|err| panic!("{context}: serde_json rejected: {err}"));
    assert_exact(&ours, &reference_value, context);

    let from_bytes =
        from_slice(doc.as_bytes()).unwrap_or_else(|err| panic!("{context}: from_slice: {err}"));
    assert_exact(
        &from_bytes,
        &reference_value,
        &format!("{context} (from_slice)"),
    );

    assert_eq!(
        to_string(&ours),
        serde_json::to_string(&reference_value).expect("reference serializes"),
        "{context}: compact serialization"
    );
    assert_eq!(
        to_string_pretty(&ours),
        serde_json::to_string_pretty(&reference_value).expect("reference serializes pretty"),
        "{context}: pretty serialization"
    );
    ours
}

const VALID_DOCS: &[&str] = &[
    // Keywords, whitespace, and scalar roots.
    "null",
    "true",
    "false",
    " \t\r\nnull\r\n\t ",
    "  true  ",
    "false\n",
    // Numbers around every 64-bit and f64 boundary.
    "0",
    "1",
    "-1",
    "42",
    "-42",
    "0.0",
    "0e0",
    "0E0",
    "0e+0",
    "0e-0",
    "-0.0",
    "-0e0",
    "-0.000",
    "-0E+0",
    "0.000000",
    "9223372036854775807",
    "-9223372036854775808",
    "9223372036854775808",
    "-9223372036854775809",
    "18446744073709551615",
    "18446744073709551616",
    "-18446744073709551616",
    "184467440737095516160000000000000000000000000000000",
    "9999999999999999999",
    "10000000000000000000",
    "1234567890123456789012345678901234567890",
    "0.1",
    "-0.1",
    "1.5",
    "-2.25",
    "3.141592653589793238462643383279",
    "1e10",
    "1E10",
    "1e+10",
    "1e-10",
    "-1e-10",
    "1e308",
    "1e-308",
    "5e-324",
    "-5e-324",
    "2e-324",
    "2.5e-324",
    "3e-324",
    "1e-324",
    "-1e-324",
    "1e-350",
    "1.7976931348623157e308",
    "2.2250738585072014e-308",
    "2.225073858507201e-308",
    "2.2250738585072009e-308",
    "9007199254740992",
    "9007199254740993",
    "9007199254740992.0",
    "9007199254740993.0",
    "4503599627370497.5",
    "0.0000000000000000009007199254740993",
    "9999999999999999999e22",
    "9999999999999999999e-22",
    "123456789012345678901234567890.123456e-20",
    "1e-99999999999999999999",
    "-1e-99999999999999999999",
    "0e99999999999999999999",
    "0.0e99999999999999999999",
    // Strings: escapes, controls, Unicode, surrogate pairs.
    r#""""#,
    r#""abc""#,
    r#""a b c""#,
    r#""\"\\\/\b\f\n\r\t""#,
    r#""\u0000""#,
    r#""\u0001\u001f""#,
    r#""\u007f\u0080\u07ff\u0800""#,
    r#""\ud7ff\ue000\uffff""#,
    r#""\u00Ab\u00aB""#,
    r#""\ud83d\ude00""#,
    r#""\uD83D\uDE00""#,
    r#""\ud800\udc00""#,
    r#""\udbff\udfff""#,
    r#""\ud83d\ude00\ud83d\ude00""#,
    "\"héllo\"",
    "\"日本語\"",
    "\"😀\"",
    "\"a\u{2028}b\u{2029}c\"",
    "\"\u{7f}\"",
    r#""pre\nmid\u0041post\"end""#,
    "\"é\\n中\"",
    r#""\u0041\u00e9\u4e2d""#,
    r#""\u0000\ud83d\ude00\u0000""#,
    // Containers, keys, duplicate keys, and whitespace.
    "[]",
    "{}",
    "[[]]",
    "{\"a\":{}}",
    "[null,true,false,0,\"\",[],{}]",
    " \t\r\n  [ \n{\t\"a\" : \r 1 } , [ ] ] \n",
    r#"{"a":1}"#,
    r#"{"a":1,"b":2,"c":3}"#,
    r#"{"a":[1,2,3],"b":"text","c":true,"d":null}"#,
    r#"{"empty":[],"empty_obj":{},"nested":[{"x":1},{"y":[2,3]}]}"#,
    r#"{"a":1,"a":2}"#,
    r#"{"a":1,"b":2,"a":3}"#,
    r#"{"b":1,"a":2,"b":3,"c":4}"#,
    r#"{"\u0061":1,"a":2}"#,
    r#"{"a":1,"\u0061":2}"#,
    r#"{"":0,"":1}"#,
    r#"{"a\"b":1,"c\\d":2,"e\/f":3,"\u0000":4}"#,
    r#"{"é":1,"中":2,"😀":3,"\u2028":4}"#,
    r#"{"a":{"b":{"c":[1,2,3]}}}"#,
    "[[[[[1]]]]]",
    r#"[{"a":1},{"a":2},{"a":3}]"#,
    r#"{"dup":[{"x":1,"x":2}],"order":{"z":1,"a":2,"m":3}}"#,
];

const INVALID_DOCS: &[&str] = &[
    "",
    " ",
    "\t\r\n ",
    // Literals and case variants.
    "tru",
    "truex",
    "true_",
    "true1",
    "truely",
    "falsey",
    "false1",
    "nul",
    "nullx",
    "null_",
    "True",
    "TRUE",
    "False",
    "NULL",
    "None",
    "true false",
    "truefalse",
    "nullnull",
    "[truefalse]",
    // Number near-misses and overflow.
    "-",
    "--1",
    "-+1",
    "+",
    "+1",
    "+0",
    "+1.0",
    ".5",
    "-.5",
    "5.",
    "1.e3",
    "1.e+3",
    ".e3",
    "1e",
    "1e+",
    "1e-",
    "1e++1",
    "1e--1",
    "1e2e3",
    "1e2x",
    "1a",
    "123abc",
    "1_000",
    "1+2",
    "01",
    "-01",
    "00",
    "-00",
    "0123",
    "-0123",
    "0x10",
    "-0x10",
    "0X1f",
    "0b1",
    "1.2.3",
    "1..2",
    "1e309",
    "-1e309",
    "1e99999999999999999999",
    "-1e99999999999999999999",
    "NaN",
    "nan",
    "Infinity",
    "-Infinity",
    "+Infinity",
    "inf",
    "[NaN]",
    "[Infinity]",
    "[1,]",
    "[1, ]",
    "[,1]",
    "[, ]",
    "[, ,]",
    "[1,,2]",
    "[1 2]",
    "{\"a\":1,}",
    "{\"a\":1, }",
    "{,}",
    "{, }",
    "{\"a\" 1}",
    "{\"a\"::1}",
    "{\"a\":}",
    "{\"a\":1 \"b\":2}",
    "{\"a\":1,,\"b\":2}",
    "{a:1}",
    "{true:1}",
    "{1:2}",
    "{if:1}",
    "{'a':1}",
    "'single'",
    "'a'",
    // Comments and JSON5 extensions.
    "// comment\n1",
    "/* comment */ 1",
    "[1, // comment\n 2]",
    "[1 /* c */, 2]",
    "[1,/*c*/2]",
    "1 // c",
    "1 /* c */",
    "{\"a\": /*x*/ 1}",
    // Whitespace and encoding near-misses.
    "\x0b1",
    "1\x0b",
    "\x0c1",
    "1\x0c",
    "\u{00a0}1",
    "1\u{00a0}2",
    "\u{feff}1",
    "\u{feff}{}",
    "1\u{2028}2",
    "1\u{2029}2",
    "[\u{3000}]",
    // Structural errors and mismatched closers.
    "[1",
    "[",
    "]",
    "}",
    "{",
    "{\"a\"",
    "{\"a\":",
    "{\"a\":1",
    "{\"a\":1,",
    "[1,",
    "[1}",
    "{\"a\":1]",
    "{]",
    "[}",
    ":",
    ",",
    "[]:",
    "[1,2]]",
    "{\"a\":1}}",
    "[1,2}",
    "{\"a\":1] extra",
    // Multiple roots / trailing data.
    "1 2",
    "[1] 2",
    "{} {}",
    "1,",
    "1]",
    "1}",
    "{\"a\":1} extra",
    "{\"a\":1}x",
    "\"a\" \"b\"",
    "null x",
    // Malformed strings and escapes.
    "\"",
    "\"abc",
    "\"a\\\"",
    "\"a\\",
    r#""\x41""#,
    r#""\v""#,
    r#""\0""#,
    r#""\'""#,
    r#""\a""#,
    r#""\ ""#,
    r#""\u""#,
    r#""\u1""#,
    r#""\u12""#,
    r#""\u123""#,
    r#""\uZZZZ""#,
    r#""\u12G4""#,
    r#""\u{41}""#,
    r#""\uD800""#,
    r#""\uDBFF""#,
    r#""\uDC00""#,
    r#""\uDFFF""#,
    r#""\uD800\u0041""#,
    r#""\uD800\uD800""#,
    r#""\uD800x""#,
    r#""\uD800\u12""#,
    r#""\uD800\""#,
    r#""\uDC00\uD800""#,
    r#""\uD800\uDC00""x"#,
    "\"a\nb\"",
    "\"a\rb\"",
    "\"a\tb\"",
    "\"a\x00b\"",
    "\"a\x01b\"",
    "\"a\x1fb\"",
    "[\"a\nb\"]",
    "{\"a\nb\":1}",
    // Trailing comma inside nested containers.
    r#"{"a":[1,],"b":2}"#,
    r#"{"a":{"b":1,},"c":2}"#,
];

#[test]
fn parser_valid_corpus_matches_serde_json() {
    for (index, &doc) in VALID_DOCS.iter().enumerate() {
        compare_valid_document(doc, &format!("valid[{index}] {doc:?}"));
    }
}

#[test]
fn parser_invalid_corpus_matches_serde_json() {
    for (index, &doc) in INVALID_DOCS.iter().enumerate() {
        let context = format!("invalid[{index}] {doc:?}");
        assert!(from_str(doc).is_err(), "{context}: from_str accepted");
        assert!(
            from_slice(doc.as_bytes()).is_err(),
            "{context}: from_slice accepted"
        );
        assert!(
            serde_json::from_str::<JsonValue>(doc).is_err(),
            "{context}: serde_json accepted"
        );
    }
}

#[test]
fn parser_negative_zero_divergence_is_documented() {
    let ours = from_str("-0").expect("integer -0 parses");
    assert!(matches!(ours, Value::I64(0)), "{ours:?}");
    assert_eq!(to_string(&ours), "0");

    let reference_value: JsonValue = serde_json::from_str("-0").expect("serde_json parses -0");
    let number = reference_value.as_number().expect("number");
    assert!(number.is_f64(), "{number:?}");
    assert_eq!(
        number.as_f64().expect("float").to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(serde_json::to_string(&reference_value).unwrap(), "-0.0");

    // Fractional and exponent spellings keep the negative sign in both DOMs.
    for doc in ["-0.0", "-0e0", "-0.000", "-0E+0"] {
        let ours = from_str(doc).unwrap_or_else(|err| panic!("{doc}: {err}"));
        let ours_float = ours.as_f64().expect("float");
        assert_eq!(ours_float.to_bits(), (-0.0_f64).to_bits(), "{doc}");
        let reference_value: JsonValue = serde_json::from_str(doc).unwrap();
        assert_exact(&ours, &reference_value, doc);
        assert_eq!(
            to_string(&ours),
            serde_json::to_string(&reference_value).unwrap(),
            "{doc}"
        );
    }
}

#[test]
fn parser_rejects_truncated_prefixes_like_serde_json() {
    for doc in [
        r#"{"a":[1,true,null,"x\n"]}"#,
        r#"[{"k":[0,1.5,2e3]}]"#,
        r#""hello\u0020world""#,
        r#""\ud83d\ude00""#,
        "false",
        "true",
        "null",
        "{}",
        "[]",
    ] {
        let mut ends: Vec<usize> = doc.char_indices().map(|(index, _)| index).collect();
        ends.push(doc.len());
        for end in ends {
            if end == doc.len() {
                continue;
            }
            let prefix = &doc[..end];
            let context = format!("prefix {prefix:?} of {doc:?}");
            assert!(from_str(prefix).is_err(), "{context}: ours accepted");
            assert!(
                from_slice(prefix.as_bytes()).is_err(),
                "{context}: from_slice accepted"
            );
            assert!(
                serde_json::from_str::<JsonValue>(prefix).is_err(),
                "{context}: serde_json accepted"
            );
        }
    }
}

#[test]
fn parser_from_slice_rejects_invalid_utf8_like_serde_json() {
    let invalid: &[&[u8]] = &[
        b"\"\xff\"",
        b"\"\xc3\x28\"",
        b"\xff",
        b"\xff1",
        b"\"\xed\xa0\x80\"",
        b"\"\xf0\x9f\x98\"",
        b"{\"a\":\"\xc3\"}",
        b"[\"\xe2\x28\xa1\"]",
        b"\"\xc0\xaf\"",
        b"\"\xf4\x90\x80\x80\"",
    ];
    for bytes in invalid {
        let err = from_slice(bytes).expect_err("solitary-json must reject invalid UTF-8");
        assert_eq!(
            err.kind(),
            &solitary_json::ErrorKind::InvalidUtf8,
            "bytes {bytes:?}"
        );
        assert!(
            serde_json::from_slice::<JsonValue>(bytes).is_err(),
            "serde_json accepted {bytes:?}"
        );
    }

    let valid = "\"héllo 日本 😀\"".as_bytes();
    let ours = from_slice(valid).expect("valid UTF-8");
    let reference_value: JsonValue = serde_json::from_slice(valid).unwrap();
    assert_exact(&ours, &reference_value, "valid UTF-8 bytes");
}

#[test]
fn parser_strings_across_scan_boundaries_match_serde_json() {
    let units = [
        "x",
        "\\n",
        "\\\"",
        "\\\\",
        "\\u00e9",
        "é",
        "中",
        "\\ud83d\\ude00",
        "😀",
        "\\u0000",
    ];
    for len in 0..=96 {
        for (unit_index, &unit) in units.iter().enumerate() {
            let content = unit.repeat(len);
            for quote in [false, true] {
                let doc = if quote {
                    format!("{{\"{content}\":1}}")
                } else {
                    format!("\"{content}\"")
                };
                compare_valid_document(
                    &doc,
                    &format!("string len={len} unit={unit_index} quote={quote}"),
                );
            }
        }
    }
}

const TRICKY_NUMBERS: &[&str] = &[
    "0",
    "1",
    "-1",
    "0.0",
    "0e0",
    "0E+0",
    "0e-0",
    "-0.0",
    "-0e0",
    "-0.000",
    "1e-99999999999999999999",
    "-1e-99999999999999999999",
    "0e99999999999999999999",
    "1e309",
    "-1e309",
    "1e99999999999999999999",
    "-1e99999999999999999999",
    "1e308",
    "1e-308",
    "1e-323",
    "1e-324",
    "1e-325",
    "2.5e-324",
    "5e-324",
    "-5e-324",
    "2.2250738585072014e-308",
    "1.7976931348623157e308",
    "9007199254740992",
    "9007199254740993",
    "9007199254740992.0",
    "9007199254740993.0",
    "4503599627370497.5",
    "4503599627370498.5",
    "0.1000000000000000055511151231257827021181583404541015625",
    "0.1",
    "0.2",
    "0.3",
    "0.9999999999999999",
    "1.0000000000000002",
    "1234567890123456789012345678901234567890",
    "9223372036854775807",
    "-9223372036854775808",
    "9223372036854775808",
    "-9223372036854775809",
    "18446744073709551615",
    "18446744073709551616",
    "-18446744073709551616",
    "9999999999999999999e22",
    "9999999999999999999e-22",
    "123456789012345678901234567890.123456e-20",
];

fn compare_number_token(token: &str, context: &str) {
    let ours = from_str(token);
    let reference_value = serde_json::from_str::<JsonValue>(token);
    match (ours, reference_value) {
        (Ok(ours), Ok(reference_value)) => {
            assert_exact(&ours, &reference_value, context);
            assert_eq!(
                to_string(&ours),
                serde_json::to_string(&reference_value).expect("reference serializes"),
                "{context}: serialization"
            );
        },
        (Err(ours_err), Err(_)) => {
            let _ = ours_err;
        },
        (Ok(ours), Err(err)) => {
            panic!("{context}: ours accepted as {ours:?}, serde_json rejected: {err}")
        },
        (Err(err), Ok(reference_value)) => {
            panic!("{context}: ours rejected: {err}; serde_json accepted as {reference_value:?}")
        },
    }
}

#[test]
fn parser_tricky_numbers_match_serde_json() {
    for (index, &token) in TRICKY_NUMBERS.iter().enumerate() {
        compare_number_token(token, &format!("tricky[{index}] {token:?}"));
    }
}

#[test]
fn parser_huge_and_boundary_numbers_match_serde_json() {
    let mut tokens = Vec::new();
    tokens.push(format!("1{}", "0".repeat(307)));
    tokens.push(format!("1{}", "0".repeat(308)));
    tokens.push(format!("1{}", "0".repeat(309)));
    tokens.push(format!("1{}", "0".repeat(400)));
    tokens.push(format!("-1{}", "0".repeat(308)));
    tokens.push(format!("-1{}", "0".repeat(309)));
    tokens.push("9".repeat(400));
    tokens.push(format!("-{}", "9".repeat(400)));
    tokens.push(format!("0.{}1", "0".repeat(323)));
    tokens.push(format!("0.{}1", "0".repeat(324)));
    tokens.push(format!("0.{}1", "0".repeat(325)));
    tokens.push(format!("-0.{}1", "0".repeat(324)));
    tokens.push(format!("0.{}", "0".repeat(1000)));
    tokens.push(format!("1.{}", "0".repeat(1000)));
    tokens.push(format!("0.{0}1e{0}", "0".repeat(300)));
    tokens.push(format!("{}e-340", "9".repeat(20)));
    tokens.push(format!("{}e306", "9".repeat(20)));
    tokens.push("1".repeat(1000));
    for (index, token) in tokens.iter().enumerate() {
        compare_number_token(token, &format!("huge[{index}] len={}", token.len()));
    }
}

fn random_number_token(rng: &mut Lcg) -> String {
    let mut out = String::new();
    let max_int_digits = 25;
    let int_digits = rng.below(max_int_digits) + 1;
    if rng.chance(2) {
        out.push('-');
    }
    out.push(char::from(b'1' + rng.digit(9)));
    for _ in 1..int_digits {
        out.push(char::from(b'0' + rng.digit(10)));
    }
    if rng.chance(2) {
        out.push('.');
        let frac_digits = rng.below(20) + 1;
        for _ in 0..frac_digits {
            out.push(char::from(b'0' + rng.digit(10)));
        }
    }
    if rng.chance(2) {
        out.push(if rng.chance(2) {
            'e'
        } else {
            'E'
        });
        match rng.below(3) {
            0 => out.push('+'),
            1 => out.push('-'),
            _ => {},
        }
        let exp_digits = rng.below(4) + 1;
        for _ in 0..exp_digits {
            out.push(char::from(b'0' + rng.digit(10)));
        }
    }
    out
}

#[test]
fn parser_generated_numbers_match_serde_json() {
    let mut rng = Lcg::new(0x6a09_e667_f3bc_c909);
    for index in 0..2500 {
        let token = random_number_token(&mut rng);
        compare_number_token(&token, &format!("generated[{index}] {token:?}"));
    }

    // Include a zero integer part sometimes and exercise exponent boundaries.
    for index in 0..300 {
        let frac = if rng.chance(2) {
            format!(".{}", "0".repeat(rng.below(4) + 1))
        } else {
            String::new()
        };
        let exponent = match rng.below(4) {
            0 => "e-99999999999999999999".to_owned(),
            1 => "e99999999999999999999".to_owned(),
            2 => format!("e{}", rng.below(400)),
            _ => format!("e-{}", rng.below(400)),
        };
        let sign = if rng.chance(2) {
            "-"
        } else {
            ""
        };
        let token = format!("{sign}0{frac}{exponent}");
        compare_number_token(&token, &format!("generated-zero[{index}] {token:?}"));
    }
}

const STRING_CHARS: &[char] = &[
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
    '\u{e9}',
    '中',
    '\u{2028}',
    '\u{2029}',
    '😀',
    '\u{10ffff}',
    '\u{fffd}',
];

fn random_string_content(rng: &mut Lcg) -> String {
    let len = rng.below(10);
    (0..len).map(|_| *rng.pick(STRING_CHARS)).collect()
}

fn push_u_escape(out: &mut String, cp: u32, rng: &mut Lcg) {
    if rng.chance(2) {
        write!(out, "\\u{cp:04x}").expect("hex escape");
    } else {
        write!(out, "\\u{cp:04X}").expect("hex escape");
    }
}

fn encode_json_string(rng: &mut Lcg, content: &str) -> String {
    let mut out = String::from("\"");
    for c in content.chars() {
        let cp = u32::from(c);
        match c {
            '"' => {
                if rng.chance(3) {
                    out.push_str("\\\"");
                } else {
                    push_u_escape(&mut out, 0x22, rng);
                }
            },
            '\\' => {
                if rng.chance(3) {
                    out.push_str("\\\\");
                } else {
                    push_u_escape(&mut out, 0x5c, rng);
                }
            },
            '/' => match rng.below(3) {
                0 => out.push('/'),
                1 => out.push_str("\\/"),
                _ => push_u_escape(&mut out, 0x2f, rng),
            },
            '\u{8}' => {
                if rng.chance(2) {
                    out.push_str("\\b");
                } else {
                    push_u_escape(&mut out, 0x08, rng);
                }
            },
            '\t' => {
                if rng.chance(2) {
                    out.push_str("\\t");
                } else {
                    push_u_escape(&mut out, 0x09, rng);
                }
            },
            '\n' => {
                if rng.chance(2) {
                    out.push_str("\\n");
                } else {
                    push_u_escape(&mut out, 0x0a, rng);
                }
            },
            '\u{c}' => {
                if rng.chance(2) {
                    out.push_str("\\f");
                } else {
                    push_u_escape(&mut out, 0x0c, rng);
                }
            },
            '\r' => {
                if rng.chance(2) {
                    out.push_str("\\r");
                } else {
                    push_u_escape(&mut out, 0x0d, rng);
                }
            },
            _ if cp < 0x20 => push_u_escape(&mut out, cp, rng),
            c if cp < 0x80 => {
                if rng.chance(4) {
                    push_u_escape(&mut out, cp, rng);
                } else {
                    out.push(c);
                }
            },
            c if cp <= 0xffff => {
                if rng.chance(2) {
                    push_u_escape(&mut out, cp, rng);
                } else {
                    out.push(c);
                }
            },
            c if rng.chance(2) => out.push(c),
            _ => {
                let offset = cp - 0x1_0000;
                let high = 0xd800 + (offset >> 10);
                let low = 0xdc00 + (offset & 0x3ff);
                push_u_escape(&mut out, high, rng);
                push_u_escape(&mut out, low, rng);
            },
        }
    }
    out.push('"');
    out
}

const NUMBER_TOKENS: &[&str] = &[
    "0",
    "1",
    "-1",
    "42",
    "3.14",
    "-0.0",
    "1e3",
    "-2.5e-3",
    "9007199254740993",
    "18446744073709551616",
    "5e-324",
    "1.7976931348623157e308",
    "2.2250738585072014e-308",
];

fn random_number_json(rng: &mut Lcg) -> String {
    if rng.chance(4) {
        return (*rng.pick(NUMBER_TOKENS)).to_owned();
    }
    let mut out = String::new();
    if rng.chance(2) {
        out.push('-');
    }
    let int_digits = rng.below(10) + 1;
    out.push(char::from(b'1' + rng.digit(9)));
    for _ in 1..int_digits {
        out.push(char::from(b'0' + rng.digit(10)));
    }
    if rng.chance(2) {
        out.push('.');
        let frac_digits = rng.below(8) + 1;
        for _ in 0..frac_digits {
            out.push(char::from(b'0' + rng.digit(10)));
        }
    }
    if rng.chance(2) {
        out.push(if rng.chance(2) {
            'e'
        } else {
            'E'
        });
        let negative = rng.chance(2);
        if negative {
            out.push('-');
        } else if rng.chance(2) {
            out.push('+');
        }
        let exp = if negative {
            rng.below(340)
        } else {
            rng.below(281)
        };
        write!(out, "{exp}").expect("exponent");
    }
    out
}

fn random_json(rng: &mut Lcg, depth: usize) -> String {
    if depth == 0 || rng.chance(4) {
        return match rng.below(5) {
            0 => "null".to_owned(),
            1 => "true".to_owned(),
            2 => "false".to_owned(),
            3 => random_number_json(rng),
            _ => {
                let content = random_string_content(rng);
                encode_json_string(rng, &content)
            },
        };
    }
    match rng.below(2) {
        0 => {
            let len = rng.below(5);
            let mut out = String::from("[");
            for index in 0..len {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&random_json(rng, depth - 1));
            }
            out.push(']');
            out
        },
        1 => {
            let len = rng.below(5);
            let mut out = String::from("{");
            for index in 0..len {
                if index > 0 {
                    out.push(',');
                }
                let key = random_string_content(rng);
                out.push_str(&encode_json_string(rng, &key));
                out.push(':');
                out.push_str(&random_json(rng, depth - 1));
            }
            out.push('}');
            out
        },
        _ => unreachable!(),
    }
}

#[test]
fn parser_generated_documents_match_serde_json() {
    let mut rng = Lcg::new(0xbb67_ae85_84ca_a73b);
    for index in 0..260 {
        let doc = random_json(&mut rng, 4);
        let context = format!("generated-doc[{index}]");
        let ours = compare_valid_document(&doc, &context);

        // Serializing the parsed DOM, then reparsing with serde_json, keeps
        // the exact mapped value (including duplicate key collapse and order).
        let text = to_string(&ours);
        let reparsed: JsonValue = serde_json::from_str(&text)
            .unwrap_or_else(|err| panic!("{context}: serde_json rejected output {text:?}: {err}"));
        assert_exact(&ours, &reparsed, &format!("{context} reparsed compact"));

        let pretty = to_string_pretty(&ours);
        let reparsed_pretty: JsonValue = serde_json::from_str(&pretty)
            .unwrap_or_else(|err| panic!("{context}: serde_json rejected pretty output: {err}"));
        assert_exact(
            &ours,
            &reparsed_pretty,
            &format!("{context} reparsed pretty"),
        );
    }
}

#[test]
fn parser_generated_malformed_near_misses_match_serde_json() {
    const BASES: &[&str] = &[
        r#"{"a":[1,2,3],"b":"text","c":true,"d":null}"#,
        "[0,1,2,3,4,5]",
        r#"{"nested":{"x":[1,2],"y":"str"}}"#,
        r#"["a","b","c"]"#,
        r#"{"empty":[],"obj":{}}"#,
        "12345",
        r#""hello world""#,
        r#""a\nb""#,
        "true",
        "null",
    ];
    let mut rng = Lcg::new(0x3c6e_f372_fe94_f82b);
    for index in 0..800 {
        let base = *rng.pick(BASES);
        let mutated = mutate_document(&mut rng, base);
        let context = format!("mutation[{index}] base={base:?} mutated={mutated:?}");

        let ours = from_str(&mutated);
        let ours_slice = from_slice(mutated.as_bytes());
        match (&ours, &ours_slice) {
            (Ok(_), Ok(_)) | (Err(_), Err(_)) => {},
            (Ok(_), Err(err)) => {
                panic!("{context}: from_str accepted but from_slice rejected: {err}")
            },
            (Err(_), Ok(_)) => {
                panic!("{context}: from_str rejected but from_slice accepted")
            },
        }
        let reference_value = serde_json::from_str::<JsonValue>(&mutated);
        match (ours, reference_value) {
            (Ok(ours), Ok(reference_value)) => {
                assert_exact(&ours, &reference_value, &context);
                let ours_slice = ours_slice.expect("from_slice accepted");
                assert_exact(&ours_slice, &reference_value, &context);
                assert_eq!(
                    to_string(&ours),
                    serde_json::to_string(&reference_value).unwrap(),
                    "{context}: serialization"
                );
            },
            (Err(_), Err(_)) => {},
            (Ok(ours), Err(err)) => {
                panic!("{context}: ours accepted as {ours:?}, serde_json rejected: {err}")
            },
            (Err(err), Ok(reference_value)) => {
                panic!(
                    "{context}: ours rejected: {err}; serde_json accepted as {reference_value:?}"
                )
            },
        }
    }
}

#[test]
fn serializer_curated_dom_values_match_serde_json() {
    use solitary_json::Map;

    let mut object = Map::new();
    object.insert(Str::Static("plain"), Value::Str(Str::Static("text")));
    object.insert(Str::Static("esc\"key\n"), Value::U64(7));
    object.insert(Str::Static("é中😀"), Value::F64(-0.0));
    object.insert(Str::Static("empty"), Value::Array(Vec::new()));
    object.insert(
        Str::Static("nested"),
        Value::Object({
            let mut inner = Map::new();
            inner.insert(Str::Static("a"), Value::Bool(true));
            inner.insert(Str::Static("b"), Value::Null);
            inner
        }),
    );

    let all_controls: String = (0u8..0x20).map(char::from).collect();
    let mut string_cases = vec![
        String::new(),
        "plain".to_owned(),
        "a/b\\c\"d".to_owned(),
        all_controls,
        "\u{7f}é中😀\u{2028}\u{2029}\u{10ffff}".to_owned(),
        "x".repeat(600) + "\u{1}" + &"é".repeat(40),
    ];
    string_cases.push("\\".repeat(80));

    let values = [
        Value::Null,
        Value::Bool(true),
        Value::Bool(false),
        Value::I64(0),
        Value::I64(i64::MIN),
        Value::I64(i64::MAX),
        Value::U64(0),
        Value::U64(u64::MAX),
        Value::F64(0.0),
        Value::F64(-0.0),
        Value::F64(0.1),
        Value::F64(-0.1),
        Value::F64(1.0 / 3.0),
        Value::F64(1e-7),
        Value::F64(1e20),
        Value::F64(f64::MIN_POSITIVE),
        Value::F64(5e-324),
        Value::F64(f64::MAX),
        Value::F64(f64::MIN),
        Value::F64(f64::NAN),
        Value::F64(f64::INFINITY),
        Value::F64(f64::NEG_INFINITY),
        Value::Array(Vec::new()),
        Value::Object(Map::new()),
        Value::Object(object),
        Value::Array(vec![
            Value::Null,
            Value::Bool(false),
            Value::I64(-7),
            Value::U64(7),
            Value::F64(f64::NAN),
            Value::F64(f64::INFINITY),
            Value::F64(1.5),
        ]),
    ];

    for (index, value) in values.iter().enumerate() {
        let ctx = format!("curated-dom[{index}] {value:?}");
        let expected = reference_for_output(value);
        let compact = to_string(value);
        let pretty = to_string_pretty(value);
        assert_eq!(
            compact,
            serde_json::to_string(&expected).unwrap(),
            "{ctx}: compact"
        );
        assert_eq!(
            pretty,
            serde_json::to_string_pretty(&expected).unwrap(),
            "{ctx}: pretty"
        );
        assert_eq!(
            serde_json::from_str::<JsonValue>(&compact)
                .unwrap_or_else(|e| panic!("{ctx}: serde_json rejected compact {compact:?}: {e}")),
            expected,
            "{ctx}: compact semantic"
        );
        assert_eq!(
            serde_json::from_str::<JsonValue>(&pretty)
                .unwrap_or_else(|e| panic!("{ctx}: serde_json rejected pretty: {e}")),
            expected,
            "{ctx}: pretty semantic"
        );
    }

    for (index, text) in string_cases.iter().enumerate() {
        let value = Value::Str(Str::Dynamic(text.clone()));
        let expected = JsonValue::String(text.clone());
        let compact = to_string(&value);
        let pretty = to_string_pretty(&value);
        assert_eq!(
            compact,
            serde_json::to_string(&expected).unwrap(),
            "string[{index}]: compact"
        );
        assert_eq!(
            pretty,
            serde_json::to_string_pretty(&expected).unwrap(),
            "string[{index}]: pretty"
        );
        assert_eq!(
            serde_json::from_str::<JsonValue>(&compact).unwrap(),
            expected,
            "string[{index}]: roundtrip"
        );
    }
}

fn random_string_for_dom(rng: &mut Lcg) -> String {
    let len = rng.below(14);
    (0..len).map(|_| *rng.pick(STRING_CHARS)).collect()
}

fn random_dom(rng: &mut Lcg, depth: usize) -> Value<'static> {
    if depth == 0 || rng.chance(4) {
        return match rng.below(8) {
            0 => Value::Null,
            1 => Value::Bool(rng.chance(2)),
            2 => Value::I64(rng.next().cast_signed()),
            3 => Value::U64(rng.next()),
            4 | 5 => Value::F64(f64::from_bits(rng.next())),
            6 => Value::Str(Str::Dynamic(random_string_for_dom(rng))),
            _ => Value::F64(f64::from(low_u32(rng.next()).cast_signed()) / 7.0),
        };
    }
    match rng.below(2) {
        0 => Value::Array(
            (0..rng.below(5))
                .map(|_| random_dom(rng, depth - 1))
                .collect(),
        ),
        1 => {
            let mut map = solitary_json::Map::new();
            for index in 0..rng.below(5) {
                let mut key = random_string_for_dom(rng);
                write!(key, "#{index}").expect("format key suffix");
                map.insert(Str::Dynamic(key), random_dom(rng, depth - 1));
            }
            Value::Object(map)
        },
        _ => unreachable!(),
    }
}

#[test]
fn serializer_generated_dom_values_match_serde_json() {
    let mut rng = Lcg::new(0xa54f_f53a_5f1d_36f1);
    for index in 0..280 {
        let value = random_dom(&mut rng, 4);
        let context = format!("generated-dom[{index}]");
        let expected = reference_for_output(&value);
        let compact = to_string(&value);
        let pretty = to_string_pretty(&value);
        assert_eq!(
            compact,
            serde_json::to_string(&expected).unwrap(),
            "{context}: compact"
        );
        assert_eq!(
            pretty,
            serde_json::to_string_pretty(&expected).unwrap(),
            "{context}: pretty"
        );

        let parsed: JsonValue = serde_json::from_str(&compact)
            .unwrap_or_else(|err| panic!("{context}: serde_json rejected {compact:?}: {err}"));
        assert_eq!(parsed, expected, "{context}: compact parse");
        let parsed_pretty: JsonValue = serde_json::from_str(&pretty)
            .unwrap_or_else(|err| panic!("{context}: serde_json rejected pretty: {err}"));
        assert_eq!(parsed_pretty, expected, "{context}: pretty parse");
    }
}

#[test]
fn serializer_float_formatting_matches_serde_json() {
    let mut rng = Lcg::new(0x510e_527f_ade6_82d1);
    let mut checked = 0usize;
    while checked < 2500 {
        let bits = rng.next();
        let value = f64::from_bits(bits);
        if !value.is_finite() {
            continue;
        }
        checked += 1;
        let dom = Value::F64(value);
        let compact = to_string(&dom);
        let pretty = to_string_pretty(&dom);
        assert_eq!(
            compact,
            serde_json::to_string(&value).unwrap(),
            "bits {bits:#018x} value {value:?}"
        );
        assert_eq!(
            pretty,
            serde_json::to_string_pretty(&value).unwrap(),
            "bits {bits:#018x} pretty"
        );
        let parsed = compact
            .parse::<f64>()
            .unwrap_or_else(|err| panic!("bits {bits:#018x}: {compact:?} unparsable: {err}"));
        assert_eq!(
            parsed.to_bits(),
            bits,
            "bits {bits:#018x}: roundtrip through {compact:?}"
        );
    }
}

#[test]
fn serializer_escaping_choices_match_serde_json() {
    let mut all = String::new();
    for byte in 0u8..0x80 {
        all.push(char::from(byte));
    }
    all.push_str(
        "\u{0080}\u{07ff}\u{0800}\u{2028}\u{2029}\u{d7ff}\u{e000}\u{fffd}\u{ffff}\u{10000}\\
         u{10ffff}😀",
    );

    let texts = [
        String::new(),
        "\"".to_owned(),
        "\\".to_owned(),
        "/".to_owned(),
        "\u{0}".to_owned(),
        "\u{1f}".to_owned(),
        "\u{7f}".to_owned(),
        "\u{2028}\u{2029}".to_owned(),
        "héllo 日本 😀".to_owned(),
        all,
    ];
    for (index, text) in texts.iter().enumerate() {
        let dom = Value::Str(Str::Dynamic(text.clone()));
        let expected = serde_json::to_string(text).unwrap();
        assert_eq!(to_string(&dom), expected, "escape[{index}]");
        assert_eq!(
            serde_json::to_string(&JsonValue::String(text.clone())).unwrap(),
            expected,
            "escape[{index}] value"
        );
        assert_eq!(
            serde_json::from_str::<String>(&expected).unwrap(),
            text.as_str(),
            "escape[{index}] roundtrip"
        );
    }

    // Keys take the same escaping path.
    let key = "k\"e\\y\n\t\u{0}\u{1f}é😀\u{2028}";
    let mut map = solitary_json::Map::new();
    map.insert(
        Str::Dynamic(key.to_owned()),
        Value::Str(Str::Dynamic("v\t\"".to_owned())),
    );
    let value = Value::Object(map);
    let expected = reference_for_output(&value);
    assert_eq!(to_string(&value), serde_json::to_string(&expected).unwrap());
    assert_eq!(
        to_string_pretty(&value),
        serde_json::to_string_pretty(&expected).unwrap()
    );
}

#[test]
fn serializer_non_finite_floats_emit_null_like_serde_json() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(to_string(&Value::F64(value)), "null");
        assert_eq!(to_string_pretty(&Value::F64(value)), "null");
        // serde_json's serializer emits null for non-finite top-level floats.
        assert_eq!(serde_json::to_string(&value).unwrap(), "null");
    }
}

#[test]
fn number_scan_primitive_boundaries_match_serde_json() {
    let tokens = [
        "99999999",
        "100000000",
        "9999999999999999",
        "10000000000000000",
        "12345678901234567",
        "18446744073709551614",
        "18446744073709551615",
        "18446744073709551616",
        "10000000000000000000",
        "-9223372036854775807",
        "-9223372036854775808",
        "-9223372036854775809",
        "170141183460469231731687303715884105727",
        "-170141183460469231731687303715884105728",
        "-170141183460469231731687303715884105729",
        "340282366920938463463374607431768211455",
        "340282366920938463463374607431768211456",
        "0.1234567",
        "0.12345678",
        "0.123456789012345",
        "0.1234567890123456",
        "1.1234567890123456e1",
        "-999.999999999999999",
        "1234567890123456e-7",
        "12345678901234567e-7",
        "9999999999999999999e22",
        "9999999999999999999e-22",
        "1e-99999999999999999999",
        "-1e-99999999999999999999",
    ];
    for (index, token) in tokens.iter().enumerate() {
        compare_number_token(token, &format!("scan-boundary[{index}] {token}"));
        let doc = format!("[0, {token}]");
        let dom = from_str(&doc).unwrap();
        let reference: JsonValue = serde_json::from_str(&doc).unwrap();
        assert_exact(&dom, &reference, &doc);
    }
}
