//! Differential number scan tests across DOM parsing, typed deserialization,
//! lazy validation, map keys, and `serde_json`.

#![cfg(feature = "serde")]

use std::collections::HashMap;

use serde::{Deserialize, de::IgnoredAny};
use serde_json::Value as JsonValue;
use solitary_json::{ErrorKind, Value, de, from_str, get};

#[allow(clippy::cast_precision_loss)] // integer targets compare through their f64 fallback
fn dom_f64_bits(value: &Value<'_>) -> u64 {
    match value {
        Value::F64(f) => f.to_bits(),
        Value::U64(u) => (*u as f64).to_bits(),
        Value::I64(i) => (*i as f64).to_bits(),
        other => panic!("unexpected DOM value {other:?}"),
    }
}

fn assert_dom_values_equal(a: &Value<'_>, b: &Value<'_>, context: &str) {
    match (a, b) {
        (Value::F64(x), Value::F64(y)) => assert_eq!(x.to_bits(), y.to_bits(), "{context}"),
        _ => assert_eq!(a, b, "{context}"),
    }
}

fn assert_number_errors_agree(doc: &str, offset: usize, line: usize, column: usize) {
    let errors = [
        from_str(doc).unwrap_err(),
        de::from_str::<Value>(doc).unwrap_err(),
        de::from_str::<IgnoredAny>(doc).unwrap_err(),
        get(doc, &[]).unwrap_err(),
    ];
    for err in errors {
        assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "doc {doc:?}");
        assert_eq!(err.offset(), offset, "doc {doc:?}");
        assert_eq!(err.line(), line, "doc {doc:?}");
        assert_eq!(err.column(), column, "doc {doc:?}");
    }
}

#[test]
fn strict_grammar_and_locations_agree_across_paths() {
    for bad in [
        "-",
        "+",
        "+1",
        ".5",
        "5.",
        "01",
        "-01",
        "00",
        "0x10",
        "-0x10",
        "1.e3",
        ".e3",
        "1e",
        "1e+",
        "1e-",
        "--1",
        "1.2.3",
        "1..2",
        "1a",
        "123abc",
        "1_000",
        "-Infinity",
        "1e2x",
        "0x",
        "1+2",
    ] {
        assert_number_errors_agree(bad, 0, 1, 1);
        let err = de::from_str::<f64>(bad).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "f64 {bad:?}");
        assert_eq!(err.offset(), 0, "f64 {bad:?}");
    }
    for (doc, offset, line, column) in [
        ("[1, 01]", 4, 1, 5),
        ("{\"a\": 1.}", 6, 1, 7),
        ("[ 1e+, 2]", 2, 1, 3),
        ("[0x10]", 1, 1, 2),
        ("[true, -0.]", 7, 1, 8),
        ("\n  1e+", 3, 2, 3),
        ("[\n  1e+,\n  2]", 4, 2, 3),
        ("{\n  \"a\": 1.2.3\n}", 9, 2, 8),
    ] {
        assert_number_errors_agree(doc, offset, line, column);
    }
}

#[test]
fn integer_narrowing_wide_targets_and_lazy_match_dom_and_serde_json() {
    let tokens = [
        "0",
        "-0",
        "1",
        "-1",
        "9223372036854775807",
        "-9223372036854775808",
        "9223372036854775808",
        "-9223372036854775809",
        "18446744073709551615",
        "18446744073709551616",
        "-18446744073709551616",
        "10000000000000000000",
        "170141183460469231731687303715884105727",
        "-170141183460469231731687303715884105728",
        "-170141183460469231731687303715884105729",
        "340282366920938463463374607431768211455",
        "340282366920938463463374607431768211456",
        "-340282366920938463463374607431768211456",
        "99999999999999999999",
        "100000000000000000000",
    ];
    for token in tokens {
        let dom = from_str(token).unwrap_or_else(|e| panic!("DOM {token}: {e:?}"));
        let via_de: Value<'_> =
            de::from_str(token).unwrap_or_else(|e| panic!("de Value {token}: {e:?}"));
        assert_dom_values_equal(&via_de, &dom, token);

        let lazy = get(token, &[]).unwrap().unwrap();
        assert_eq!(lazy.raw(), token, "{token}");
        match &dom {
            Value::U64(u) => assert_eq!(lazy.as_u64(), Some(*u), "{token}"),
            Value::I64(i) => assert_eq!(lazy.as_i64(), Some(*i), "{token}"),
            Value::F64(f) => {
                assert_eq!(lazy.as_f64().unwrap().to_bits(), f.to_bits(), "{token}");
            },
            other => panic!("{token}: unexpected DOM {other:?}"),
        }

        let ours_f64 = de::from_str::<f64>(token).unwrap();
        assert_eq!(ours_f64.to_bits(), dom_f64_bits(&dom), "f64 {token}");
        if token != "-0" {
            let reference_f64 = serde_json::from_str::<f64>(token).unwrap();
            assert_eq!(
                ours_f64.to_bits(),
                reference_f64.to_bits(),
                "serde_json f64 {token}"
            );
        }
        de::from_str::<IgnoredAny>(token).unwrap();

        // A number is also valid embedded in a container at a non-zero offset.
        let doc = format!("[0, {token}]");
        let array_dom = from_str(&doc).unwrap();
        let array_de: Value<'_> = de::from_str(&doc).unwrap();
        assert_dom_values_equal(&array_de[1], &array_dom[1], &doc);

        // Integer targets are exact through 128 bits and agree with serde_json
        // apart from `-0`, which this crate narrows to integer zero.
        if token == "-0" {
            assert_eq!(de::from_str::<u128>("-0").ok(), Some(0));
            assert_eq!(de::from_str::<i128>("-0").ok(), Some(0));
            assert_eq!(de::from_str::<u64>("-0").ok(), Some(0));
            assert_eq!(de::from_str::<i64>("-0").ok(), Some(0));
        } else {
            assert_eq!(
                de::from_str::<u128>(token).ok(),
                serde_json::from_str::<u128>(token).ok(),
                "u128 target {token}"
            );
            assert_eq!(
                de::from_str::<i128>(token).ok(),
                serde_json::from_str::<i128>(token).ok(),
                "i128 target {token}"
            );
            assert_eq!(
                de::from_str::<u64>(token).ok(),
                serde_json::from_str::<u64>(token).ok(),
                "u64 target {token}"
            );
            assert_eq!(
                de::from_str::<i64>(token).ok(),
                serde_json::from_str::<i64>(token).ok(),
                "i64 target {token}"
            );
        }
    }

    for token in [
        "340282366920938463463374607431768211456",
        "-170141183460469231731687303715884105729",
        "-340282366920938463463374607431768211456",
        "999999999999999999999999999999999999999999999",
    ] {
        for err in [
            de::from_str::<u128>(token).unwrap_err(),
            de::from_str::<i128>(token).unwrap_err(),
        ] {
            assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "wide {token}");
            assert_eq!(err.offset(), 0, "wide {token}");
        }
    }
    assert_eq!(
        de::from_str::<u128>("340282366920938463463374607431768211455").unwrap(),
        u128::MAX
    );
    assert_eq!(
        de::from_str::<i128>("-170141183460469231731687303715884105728").unwrap(),
        i128::MIN
    );
    assert!(
        de::from_str::<HashMap<u128, u8>>(r#"{"340282366920938463463374607431768211455":1}"#)
            .is_ok()
    );
    assert!(
        de::from_str::<HashMap<u128, u8>>(r#"{"340282366920938463463374607431768211456":1}"#)
            .is_err()
    );
    assert!(
        de::from_str::<HashMap<i128, u8>>(r#"{"-170141183460469231731687303715884105728":1}"#)
            .is_ok()
    );
    assert!(
        de::from_str::<HashMap<i128, u8>>(r#"{"-170141183460469231731687303715884105729":1}"#)
            .is_err()
    );
}

#[test]
fn f64_and_f32_rounding_reject_overflow_and_keep_underflow_sign() {
    for token in [
        "0.1",
        "-0.1",
        "1e23",
        "1e-23",
        "9007199254740993.0",
        "9007199254740993e0",
        "1.7976931348623157e308",
        "2.2250738585072014e-308",
        "5e-324",
        "-5e-324",
        "1e-324",
        "-1e-324",
        "1e-400",
        "-1e-400",
        "-0.0",
        "-0e0",
    ] {
        let ours = de::from_str::<f64>(token).unwrap();
        let reference = token.parse::<f64>().unwrap();
        assert_eq!(ours.to_bits(), reference.to_bits(), "f64 {token}");
        assert_eq!(
            ours.to_bits(),
            serde_json::from_str::<f64>(token).unwrap().to_bits(),
            "serde_json f64 {token}"
        );
        let dom = from_str(token).unwrap();
        assert_eq!(dom_f64_bits(&dom), reference.to_bits(), "DOM {token}");
    }
    for token in [
        "1e309",
        "-1e309",
        "1e400",
        "-1e400",
        "1e99999999999999999999",
        "1.7976931348623159e308",
    ] {
        for err in [
            from_str(token).unwrap_err(),
            de::from_str::<f64>(token).unwrap_err(),
            de::from_str::<Value>(token).unwrap_err(),
        ] {
            assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "overflow {token}");
            assert_eq!(err.offset(), 0, "overflow {token}");
        }
        assert!(de::from_str::<IgnoredAny>(token).is_ok());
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
        "1e-400",
    ] {
        let ours = de::from_str::<f32>(token).unwrap();
        let reference = token.parse::<f32>().unwrap();
        assert_eq!(ours.to_bits(), reference.to_bits(), "f32 {token}");
    }
    for token in ["1e39", "-1e39", "3.5e38", "-3.5e38"] {
        let err = de::from_str::<f32>(token).unwrap_err();
        assert_eq!(
            err.kind(),
            &ErrorKind::InvalidNumber,
            "f32 overflow {token}"
        );
        assert_eq!(err.offset(), 0, "f32 overflow {token}");
    }
    // Integer -0 narrows to the signless integer zero.
    let zero = de::from_str::<f64>("-0").unwrap();
    assert!(zero == 0.0 && zero.is_sign_positive());
}

#[derive(PartialEq, Eq, Hash)]
struct F64Key(u64);

impl<'de> Deserialize<'de> for F64Key {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let value = f64::deserialize(de)?;
        Ok(Self(value.to_bits()))
    }
}

#[test]
fn numeric_map_keys_follow_strict_number_grammar() {
    let keys: HashMap<u128, u8> = de::from_str(
        r#"{"0":1,"18446744073709551616":2,"340282366920938463463374607431768211455":3}"#,
    )
    .unwrap();
    assert_eq!(keys.get(&0), Some(&1));
    assert_eq!(keys.get(&(1_u128 << 64)), Some(&2));
    assert_eq!(keys.get(&u128::MAX), Some(&3));

    let negative: HashMap<i128, u8> = de::from_str(r#"{"-0":1,"-9223372036854775809":2}"#).unwrap();
    assert_eq!(negative.get(&0), Some(&1));
    assert_eq!(negative.get(&-9_223_372_036_854_775_809_i128), Some(&2));

    assert!(de::from_str::<HashMap<u128, u8>>(r#"{"-1":1}"#).is_err());
    for doc in [
        r#"{"340282366920938463463374607431768211456":1}"#,
        r#"{"-170141183460469231731687303715884105729":1}"#,
        r#"{"01":1}"#,
        r#"{"+1":1}"#,
        r#"{"1.5":1}"#,
        r#"{"1e3":1}"#,
        r#"{" 1":1}"#,
        r#"{"1 ":1}"#,
        r#"{"1x":1}"#,
        r#"{"":1}"#,
    ] {
        assert!(
            de::from_str::<HashMap<u128, u8>>(doc).is_err(),
            "u128 key {doc}"
        );
        assert!(
            de::from_str::<HashMap<i128, u8>>(doc).is_err(),
            "i128 key {doc}"
        );
    }

    // Direct float-key deserialization through a wrapper map; finite
    // spellings work, overflow and malformed tokens are invalid values.
    let parsed: HashMap<F64Key, u8> = de::from_str(
        r#"{"1.5":1,"1.7976931348623157e308":2,"1e-400":3,"340282366920938463463374607431768211455":4}"#,
    )
    .unwrap();
    assert_eq!(parsed.get(&F64Key(1.5_f64.to_bits())), Some(&1));
    assert_eq!(parsed.get(&F64Key(f64::MAX.to_bits())), Some(&2));
    assert_eq!(parsed.get(&F64Key(0.0_f64.to_bits())), Some(&3));
    assert_eq!(
        parsed.get(&F64Key(
            "340282366920938463463374607431768211455"
                .parse::<f64>()
                .unwrap()
                .to_bits()
        )),
        Some(&4)
    );
    let huge_key = format!(r#"{{"{}":1}}"#, "9".repeat(400));
    for doc in [
        r#"{"1e309":1}"#,
        r#"{"-1e309":1}"#,
        r#"{"-1.7976931348623159e308":1}"#,
        r#"{"01":1}"#,
        r#"{"1.2.3":1}"#,
        huge_key.as_str(),
    ] {
        assert!(
            de::from_str::<HashMap<F64Key, u8>>(doc).is_err(),
            "f64 key {doc}"
        );
    }
}

#[derive(Debug, Deserialize)]
struct Kept {
    a: u8,
}

#[test]
fn skipped_numbers_validate_grammar_without_rounding() {
    for doc in [
        r#"{"a":1,"bad":1e309}"#,
        r#"{"a":1,"bad":-1e99999999999999999999}"#,
        r#"{"a":1,"bad":340282366920938463463374607431768211456}"#,
        r#"{"a":1,"bad":[1.5e400,-0]}"#,
        r#"{"a":1,"bad":99999999999999999999999999999999999999999999999999}"#,
    ] {
        let kept: Kept = de::from_str(doc).unwrap_or_else(|e| panic!("{doc}: {e:?}"));
        assert_eq!(kept.a, 1, "{doc}");
        de::from_str::<IgnoredAny>(doc).unwrap();
    }
    for (doc, offset) in [
        (r#"{"a":1,"bad":1e2x}"#, 13),
        (r#"{"a":1,"bad":01}"#, 13),
        (r#"{"a":1,"bad":1.}"#, 13),
        (r#"{"a":1,"bad":-}"#, 13),
    ] {
        let err = de::from_str::<Kept>(doc).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "{doc}");
        assert_eq!(err.offset(), offset, "{doc}");
    }
}

#[test]
fn generated_number_sweep_matches_std_and_dom() {
    let mut state = 0x0123_4567_89ab_cdef_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for i in 0..360_u32 {
        let neg = next() & 1 == 1;
        let int_len = 1 + usize::try_from(next() % 18).unwrap();
        let frac_len = usize::try_from(next() % 19).unwrap();
        let has_exp = frac_len == 0 || next() & 1 == 1;
        let exponent = i32::try_from(next() % 81).unwrap() - 40;
        let mut token = String::with_capacity(48);
        if neg {
            token.push('-');
        }
        token.push(char::from(b'1' + u8::try_from(next() % 9).unwrap()));
        for _ in 1..int_len {
            token.push(char::from(b'0' + u8::try_from(next() % 10).unwrap()));
        }
        if frac_len > 0 {
            token.push('.');
            for _ in 0..frac_len {
                token.push(char::from(b'0' + u8::try_from(next() % 10).unwrap()));
            }
        }
        if has_exp {
            token.push(if next() & 1 == 0 {
                'e'
            } else {
                'E'
            });
            token.push_str(&exponent.to_string());
        }

        let bits = token.parse::<f64>().unwrap().to_bits();
        if (bits >> 52) & 0x7ff == 0x7ff {
            for err in [
                from_str(&token).unwrap_err(),
                de::from_str::<Value>(&token).unwrap_err(),
                de::from_str::<f64>(&token).unwrap_err(),
            ] {
                assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "{token}");
                assert_eq!(err.offset(), 0, "{token}");
            }
            de::from_str::<IgnoredAny>(&token).unwrap();
            continue;
        }
        let dom = from_str(&token).unwrap_or_else(|e| panic!("{token}: {e:?}"));
        let via_de: Value<'_> =
            de::from_str(&token).unwrap_or_else(|e| panic!("de {token}: {e:?}"));
        assert_dom_values_equal(&via_de, &dom, &token);
        let reference_f64 = token.parse::<f64>().unwrap();
        assert_eq!(
            de::from_str::<f64>(&token).unwrap().to_bits(),
            reference_f64.to_bits(),
            "f64 {token}"
        );
        assert_eq!(dom_f64_bits(&dom), reference_f64.to_bits(), "DOM {token}");
        de::from_str::<IgnoredAny>(&token).unwrap();

        // Shift the token inside an array so the 16-byte fraction window sees
        // padding and structural bytes after the literal.
        let pad = " ".repeat(usize::try_from(i % 9).unwrap());
        let doc = format!("[{pad}{token}{pad},0,0,0,0,0,0,0,0,0,0,0]");
        let array_dom = from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e:?}"));
        let array_de: Value<'_> = de::from_str(&doc).unwrap_or_else(|e| panic!("de {doc}: {e:?}"));
        assert_dom_values_equal(&array_de[0], &array_dom[0], &doc);
        assert_eq!(
            dom_f64_bits(&array_dom[0]),
            reference_f64.to_bits(),
            "padded {doc}"
        );

        if i % 13 == 0 {
            let json: JsonValue = serde_json::from_str(&token).unwrap();
            assert_eq!(
                json.as_f64().unwrap().to_bits(),
                reference_f64.to_bits(),
                "serde_json {token}"
            );
        }
    }
}
