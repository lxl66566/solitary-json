//! Integration tests for typed serde deserialization of strict JSON.

#![cfg(feature = "serde")]

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    ffi::CString,
    hash::{Hash, Hasher},
};

use serde::Deserialize;
use solitary_json::{Error, ErrorKind, Map, Str, Value, de};

#[derive(Deserialize, PartialEq, Debug)]
struct Inner {
    name: String,
    tags: Option<Vec<String>>,
}

#[derive(Deserialize, PartialEq, Debug)]
struct Outer {
    inner: Inner,
    counts: HashMap<String, i64>,
    ratios: BTreeMap<u8, f64>,
    fallback: Option<Inner>,
}

#[derive(Deserialize, PartialEq, Debug)]
struct Newtype(u32);

#[derive(Deserialize, PartialEq, Eq, Hash, Debug)]
enum E {
    A,
    B(i32),
    C(String),
    D(u8, u8),
    S { x: u8, y: u8 },
}

#[derive(Deserialize, PartialEq, Debug)]
struct Pair {
    a: u8,
    b: u8,
}

#[derive(Deserialize, PartialEq, Debug, Default)]
struct Config {
    name: String,
    #[serde(default = "default_retries")]
    retries: u32,
    note: Option<String>,
    #[serde(skip)]
    transient: u8,
}

fn default_retries() -> u32 {
    3
}

/// Float-keyed maps need a wrapper: floats are neither `Hash` nor `Ord`.
#[derive(PartialEq, Debug)]
struct F64Key(f64);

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

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a float map key")
            }

            fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
                Ok(F64Key(v))
            }
        }
        deserializer.deserialize_f64(V)
    }
}

#[derive(PartialEq, Debug)]
struct F32Key(f32);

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

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a float map key")
            }

            fn visit_f32<E>(self, v: f32) -> Result<Self::Value, E> {
                Ok(F32Key(v))
            }
        }
        deserializer.deserialize_f32(V)
    }
}

fn assert_custom_contains(err: &Error, needle: &str) {
    match err.kind() {
        ErrorKind::Custom(message) => assert!(
            message.contains(needle),
            "custom error {message:?} lacks {needle:?}"
        ),
        other => panic!("expected custom error containing {needle:?}, got {other:?}"),
    }
}

#[test]
fn nested_structs_and_collections() {
    let src = r#"{
        "inner": { "name": "hal", "tags": ["a", "b"] },
        "counts": { "x": 1, "y": -2 },
        "ratios": { "0": 0.5, "3": 5.0, "7": 7 },
        "fallback": null
    }"#;
    let value: Outer = de::from_str(src).unwrap();
    let expected = Outer {
        inner: Inner {
            name: "hal".into(),
            tags: Some(vec!["a".into(), "b".into()]),
        },
        counts: [("x".to_string(), 1), ("y".to_string(), -2)].into(),
        ratios: [(0, 0.5), (3, 5.0), (7, 7.0)].into(),
        fallback: None,
    };
    assert_eq!(value, expected);
}

#[test]
fn struct_skips_defaults_optionals_and_unknown_fields() {
    let src = r#"{
        "name": "demo",
        "note": "hi",
        "extra": { "nested": [true, null, { "k": 1.5 }] },
        "ignored": "text"
    }"#;
    let config: Config = de::from_str(src).unwrap();
    assert_eq!(config, Config {
        name: "demo".into(),
        retries: 3,
        note: Some("hi".into()),
        transient: 0,
    });

    let minimal: Config = de::from_str(r#"{ "name": "x" }"#).unwrap();
    assert_eq!(minimal, Config {
        name: "x".into(),
        retries: 3,
        note: None,
        transient: 0,
    });
}

#[test]
fn ignored_fields_still_validate_json() {
    let cases = [
        (
            r#"{"name":"x","bad":[1,]}"#,
            ErrorKind::Syntax("trailing comma".into()),
        ),
        (r#"{"name":"x","bad":"\x"}"#, ErrorKind::InvalidEscape),
        (
            r#"{"name":"x","bad":tru}"#,
            ErrorKind::Syntax("unknown literal".into()),
        ),
        (r#"{"name":"x","bad":01}"#, ErrorKind::InvalidNumber),
        (
            r#"{"name":"x","bad":{"a":1,}}"#,
            ErrorKind::Syntax("trailing comma".into()),
        ),
        (r#"{"name":"x","bad":-}"#, ErrorKind::InvalidNumber),
        (
            r#"{"name":"x","bad":"\uD800"}"#,
            ErrorKind::InvalidUnicodeEscape,
        ),
    ];
    for (src, expected_kind) in cases {
        let err = de::from_str::<Config>(src).unwrap_err();
        assert_eq!(err.kind(), &expected_kind, "src {src:?}");
    }
}

#[test]
fn newtype_struct() {
    assert_eq!(de::from_str::<Newtype>("41").unwrap(), Newtype(41));
    let err = de::from_str::<Newtype>("[42]").unwrap_err();
    assert_custom_contains(&err, "invalid type: sequence");
}

#[test]
fn newtype_and_option_map_keys() {
    #[derive(Deserialize, PartialEq, Eq, Hash, Debug)]
    struct Name(String);

    let map: HashMap<Name, u8> = de::from_str(r#"{"a":1,"b":2}"#).unwrap();
    assert_eq!(map.get(&Name("a".into())), Some(&1));
    assert_eq!(map.get(&Name("b".into())), Some(&2));

    // Map keys are always strings, so an Option key is always Some.
    let map: HashMap<Option<String>, u8> = de::from_str(r#"{"a":1,"b":2}"#).unwrap();
    assert_eq!(map.get(&Some("a".to_string())), Some(&1));
    assert_eq!(map.len(), 2);
}

#[test]
fn enums_in_every_form() {
    assert_eq!(de::from_str::<E>(r#""A""#).unwrap(), E::A);
    assert_eq!(de::from_str::<E>(r#"{"A":null}"#).unwrap(), E::A);
    assert_eq!(de::from_str::<E>(r#"{"B":-1}"#).unwrap(), E::B(-1));
    assert_eq!(de::from_str::<E>(r#"{"C":"x"}"#).unwrap(), E::C("x".into()));
    assert_eq!(de::from_str::<E>(r#"{"D":[1,2]}"#).unwrap(), E::D(1, 2));
    assert_eq!(de::from_str::<E>(r#"{"S":{"x":1,"y":2}}"#).unwrap(), E::S {
        x: 1,
        y: 2
    });
    // Escaped variant names reach the identifier visitor unescaped.
    assert_eq!(
        de::from_str::<E>(r#"{"\u0043":"y"}"#).unwrap(),
        E::C("y".into())
    );
}

#[test]
fn enum_errors() {
    let err = de::from_str::<E>(r#""Z""#).unwrap_err();
    assert_custom_contains(&err, "unknown variant");
    let err = de::from_str::<E>(r#"{"Z":1}"#).unwrap_err();
    assert_custom_contains(&err, "unknown variant");
    let err = de::from_str::<E>(r#"{"A":1}"#).unwrap_err();
    assert_custom_contains(&err, "invalid type");
    let err = de::from_str::<E>(r#""B""#).unwrap_err();
    assert_custom_contains(&err, "invalid type");
    assert!(matches!(
        de::from_str::<E>(r#"{"B":1,"B":2}"#).unwrap_err().kind(),
        ErrorKind::Syntax(_)
    ));
}

#[test]
fn enum_map_keys_are_unit_variants() {
    let map: HashMap<E, u8> = de::from_str(r#"{"A":1}"#).unwrap();
    assert_eq!(map.get(&E::A), Some(&1));
    let err = de::from_str::<HashMap<E, u8>>("{").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::UnexpectedEof);
}

#[test]
fn field_mismatch_and_missing_fields() {
    let err = de::from_str::<Pair>(r#"{"a":1}"#).unwrap_err();
    assert_custom_contains(&err, "missing field `b`");
    let err = de::from_str::<Pair>(r#"{"a":1,"b":"s"}"#).unwrap_err();
    assert_custom_contains(&err, "invalid type");
    assert_eq!(de::from_str::<Pair>(r#"{"a":1,"b":2}"#).unwrap(), Pair {
        a: 1,
        b: 2,
    });
    // Serde structs also accept the array form of the sequence visitor.
    assert_eq!(de::from_str::<Pair>("[1,2]").unwrap(), Pair { a: 1, b: 2 });
    assert!(de::from_str::<Pair>("[1,2,3]").is_err());
}

#[test]
fn tuple_and_struct_lengths_are_enforced() {
    assert_eq!(de::from_str::<(u8, u8)>("[1,2]").unwrap(), (1, 2));
    assert!(de::from_str::<(u8, u8)>("[1]").is_err());
    assert!(de::from_str::<(u8, u8)>("[1,2,3]").is_err());
    assert_eq!(de::from_str::<[u8; 2]>("[1,2]").unwrap(), [1, 2]);
    assert!(de::from_str::<[u8; 2]>("[1]").is_err());
    assert!(de::from_str::<[u8; 2]>("[1,2,3]").is_err());
}

#[test]
fn type_errors_carry_cursor_offsets() {
    let err = de::from_str::<bool>("1").unwrap_err();
    assert_custom_contains(&err, "invalid type");
    assert_eq!((err.offset(), err.line(), err.column()), (1, 1, 2));

    let err = de::from_str::<Vec<bool>>("[true, 1]").unwrap_err();
    assert_custom_contains(&err, "invalid type");
    assert_eq!((err.offset(), err.line(), err.column()), (8, 1, 9));

    // Missing-field errors surface at the closing brace.
    let err = de::from_str::<Pair>("{\n\"a\":1\n}").unwrap_err();
    assert_custom_contains(&err, "missing field `b`");
    assert_eq!((err.offset(), err.line(), err.column()), (8, 3, 1));

    // Grammar errors keep their own precise offsets.
    let err = de::from_str::<Value>("{\n  \"a\": tru\n}").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::Syntax("unknown literal".into()));
    assert_eq!((err.offset(), err.line(), err.column()), (9, 2, 8));
}

/// A custom visitor error is located at the cursor where it surfaced.
#[test]
fn custom_visitor_error_is_located() {
    #[derive(Debug)]
    struct Boom;
    impl<'de> Deserialize<'de> for Boom {
        fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            struct V;
            impl serde::de::Visitor<'_> for V {
                type Value = Boom;

                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("boom")
                }

                fn visit_u64<E>(self, _v: u64) -> Result<Boom, E>
                where
                    E: serde::de::Error,
                {
                    Err(E::custom("boom"))
                }
            }
            deserializer.deserialize_u64(V)
        }
    }
    let err = de::from_str::<Boom>("  7 ").unwrap_err();
    assert_custom_contains(&err, "boom");
    assert_eq!((err.offset(), err.line(), err.column()), (3, 1, 4));
}

#[test]
fn trailing_and_syntax_errors() {
    let err = de::from_str::<u64>("1 2").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::TrailingCharacters);
    assert_eq!(err.offset(), 2);
    let err = de::from_str::<Value>("[1]]").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::TrailingCharacters);
    assert_eq!(err.offset(), 3);
    let err = de::from_str::<Value>("[1 2]").unwrap_err();
    assert!(matches!(err.kind(), ErrorKind::Syntax(_)));
    assert_eq!(err.offset(), 3);
    let err = de::from_str::<Value>("").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(err.offset(), 0);
    let err = de::from_str::<Value>(" \n ").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(err.offset(), 3);
}

#[test]
fn borrowed_and_owned_strings() {
    #[derive(Deserialize, Debug)]
    struct Borrowed<'a> {
        s: &'a str,
    }

    let borrowed: Borrowed = de::from_str(r#"{"s":"borrowed"}"#).unwrap();
    assert_eq!(borrowed.s, "borrowed");

    // Escaped input owns its unescaped buffer, so a borrowed &str fails.
    let err = de::from_str::<Borrowed>(r#"{"s":"bo\u0072rowed"}"#).unwrap_err();
    assert_custom_contains(&err, "expected a borrowed string");

    // Cow works for both forms (serde's Cow impl owns its string).
    let cow: Cow<'_, str> = de::from_str(r#""clean""#).unwrap();
    assert_eq!(cow, "clean");
    let cow: Cow<'_, str> = de::from_str(r#""a\nb""#).unwrap();
    assert_eq!(cow, "a\nb");

    // Str preserves the borrow when no escape was present.
    let clean: Str = de::from_str(r#""clean""#).unwrap();
    assert!(matches!(clean, Str::Static("clean")));
    let dirty: Str = de::from_str(r#""a\nb""#).unwrap();
    assert!(matches!(dirty, Str::Dynamic(_)));
    assert_eq!(dirty.as_str(), "a\nb");
}

#[test]
fn escape_decoding_and_rejection() {
    assert_eq!(
        de::from_str::<String>(r#""\"\\\/\b\f\n\r\t""#).unwrap(),
        "\"\\/\u{8}\u{c}\n\r\t"
    );
    assert_eq!(de::from_str::<String>(r#""\uD83D\uDE00""#).unwrap(), "😀");
    assert_eq!(de::from_str::<String>(r#""\u0000""#).unwrap(), "\0");
    assert_eq!(
        de::from_str::<String>(r#""\uDBFF\uDFFF""#).unwrap(),
        "\u{10ffff}"
    );
    assert_eq!(de::from_str::<String>(r#""\uD7FF""#).unwrap(), "\u{d7ff}");

    for bad in [r#""\x""#, r#""\v""#, r#""\0""#, r#""\'""#, r#""\a""#] {
        let err = de::from_str::<String>(bad).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::InvalidEscape, "doc {bad}");
    }
    for bad in [
        r#""\u12""#,
        r#""\uD800""#,
        r#""\uD800\u0041""#,
        r#""\uDC00""#,
        r#""\uZZZZ""#,
    ] {
        let err = de::from_str::<String>(bad).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::InvalidUnicodeEscape, "doc {bad}");
    }
    for bad in ["\"a\nb\"", "\"a\tb\"", "\"a\0b\""] {
        let err = de::from_str::<String>(bad).unwrap_err();
        assert!(
            matches!(err.kind(), ErrorKind::Syntax(message) if message.contains("control")),
            "doc {bad:?}: {err:?}"
        );
    }
    let err = de::from_str::<String>("\"abc").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::UnterminatedString);
    assert_eq!(err.offset(), 0);
    for doc in ["\"a\\", "\"\\", "\"a\\\\", "\"a\\n\\"] {
        let err = de::from_str::<String>(doc).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::UnterminatedString, "doc {doc:?}");
        assert_eq!(err.offset(), 0, "doc {doc:?}");
    }
}

#[test]
fn chars_and_units() {
    assert_eq!(de::from_str::<char>(r#""a""#).unwrap(), 'a');
    assert_eq!(de::from_str::<char>(r#""\uD83D\uDE00""#).unwrap(), '😀');
    assert!(de::from_str::<char>(r#""ab""#).is_err());
    assert!(de::from_str::<char>(r#""""#).is_err());
    assert!(de::from_str::<char>("1").is_err());

    assert_eq!(de::from_str::<()>("null").unwrap(), ());
    assert!(de::from_str::<()>("0").is_err());
}

#[test]
fn wide_integer_values() {
    #[derive(Deserialize, Debug, PartialEq)]
    struct Wide {
        a: u128,
        b: i128,
    }
    let wide: Wide =
        de::from_str(r#"{"a":18446744073709551616,"b":-170141183460469231731687303715884105728}"#)
            .unwrap();
    assert_eq!(wide, Wide {
        a: 1_u128 << 64,
        b: i128::MIN,
    });
    assert_eq!(
        de::from_str::<u128>("340282366920938463463374607431768211455").unwrap(),
        u128::MAX
    );
    assert_eq!(
        de::from_str::<i128>("170141183460469231731687303715884105727").unwrap(),
        i128::MAX
    );
    assert_eq!(
        de::from_str::<Vec<u128>>("[1,18446744073709551616]").unwrap(),
        vec![1, 1_u128 << 64]
    );

    // Past 128 bits is a number error.
    assert_eq!(
        de::from_str::<u128>("340282366920938463463374607431768211456")
            .unwrap_err()
            .kind(),
        &ErrorKind::InvalidNumber
    );
    assert_eq!(
        de::from_str::<i128>("-170141183460469231731687303715884105729")
            .unwrap_err()
            .kind(),
        &ErrorKind::InvalidNumber
    );
    // Range and sign mismatches are serde value errors.
    let err = de::from_str::<u128>("-1").unwrap_err();
    assert_custom_contains(&err, "invalid value");
    let err = de::from_str::<i128>("340282366920938463463374607431768211455").unwrap_err();
    assert_custom_contains(&err, "invalid value");
    // Float spellings are type errors for integer targets.
    for doc in ["1.0", "1e3"] {
        let err = de::from_str::<u128>(doc).unwrap_err();
        assert_custom_contains(&err, "invalid type");
    }
}

#[test]
fn short_integer_boundaries_and_overflow() {
    assert_eq!(de::from_str::<i8>("127").unwrap(), i8::MAX);
    assert_eq!(de::from_str::<i8>("-128").unwrap(), i8::MIN);
    assert_eq!(de::from_str::<u8>("255").unwrap(), u8::MAX);
    assert_eq!(de::from_str::<i16>("-32768").unwrap(), i16::MIN);
    assert_eq!(de::from_str::<u16>("65535").unwrap(), u16::MAX);
    assert_eq!(de::from_str::<i32>("-2147483648").unwrap(), i32::MIN);
    assert_eq!(de::from_str::<u32>("4294967295").unwrap(), u32::MAX);
    assert_eq!(
        de::from_str::<i64>("-9223372036854775808").unwrap(),
        i64::MIN
    );
    assert_eq!(
        de::from_str::<u64>("18446744073709551615").unwrap(),
        u64::MAX
    );

    for src in ["128", "-129"] {
        let err = de::from_str::<i8>(src).unwrap_err();
        assert_custom_contains(&err, "invalid value");
    }
    for src in ["256", "-1"] {
        let err = de::from_str::<u8>(src).unwrap_err();
        assert_custom_contains(&err, "invalid value");
    }
    let err = de::from_str::<i64>("18446744073709551615").unwrap_err();
    assert_custom_contains(&err, "invalid value");
    let err = de::from_str::<u64>("-1").unwrap_err();
    assert_custom_contains(&err, "invalid value");
}

#[test]
fn f32_rounds_once_and_preserves_negative_zero() {
    assert_eq!(de::from_str::<f32>("1.5").unwrap(), 1.5);
    assert_eq!(de::from_str::<f32>("16777217").unwrap(), 16_777_216.0);
    assert_eq!(
        de::from_str::<f32>("18446744073709551616").unwrap(),
        1.844_674_4e19
    );
    // Sits just above the f32 midpoint 1 + 2^-24; direct f32 rounds up,
    // while an f64 round trip would tie to even (1.0).
    assert_eq!(
        de::from_str::<f32>("1.0000000596046448").unwrap(),
        1.000_000_1
    );
    assert_eq!(
        de::from_str::<Vec<f32>>("[1.0000000596046448,1.0]").unwrap(),
        vec![1.000_000_1, 1.0]
    );
    assert_eq!(
        de::from_str::<f64>("1.7976931348623157e308").unwrap(),
        f64::MAX
    );
    assert_eq!(de::from_str::<f64>("0.1").unwrap(), 0.1);

    let neg_zero = de::from_str::<f64>("-0.0").unwrap();
    assert_eq!(neg_zero.to_bits(), (-0.0_f64).to_bits());
    let neg_zero_exp = de::from_str::<f64>("-0e0").unwrap();
    assert_eq!(neg_zero_exp.to_bits(), (-0.0_f64).to_bits());
    let neg_zero_f32 = de::from_str::<f32>("-0.0").unwrap();
    assert_eq!(neg_zero_f32.to_bits(), (-0.0_f32).to_bits());
    // Integer -0 folds to I64(0), so the f64 value is positive zero.
    let int_zero = de::from_str::<f64>("-0").unwrap();
    assert!(int_zero == 0.0 && !int_zero.is_sign_negative());

    let err = de::from_str::<f32>(r#""x""#).unwrap_err();
    assert_custom_contains(&err, "invalid type: string");
}

#[test]
fn float_overflow_is_rejected_and_underflow_keeps_sign() {
    for doc in [
        "1e309",
        "-1e309",
        "1e400",
        "-1e400",
        "1e99999999999999999999",
    ] {
        for err in [
            de::from_str::<f64>(doc).unwrap_err(),
            de::from_str::<Value>(doc).unwrap_err(),
            de::from_str::<u64>(doc).unwrap_err(),
        ] {
            assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "doc {doc}");
            assert_eq!(err.offset(), 0, "doc {doc}");
        }
    }
    let huge = "9".repeat(1000);
    for err in [
        de::from_str::<f64>(&huge).unwrap_err(),
        de::from_str::<Value>(&huge).unwrap_err(),
        de::from_str::<u128>(&huge).unwrap_err(),
    ] {
        assert_eq!(err.kind(), &ErrorKind::InvalidNumber);
    }
    let big_finite = format!("1{}", "0".repeat(300));
    let Value::F64(f) = de::from_str::<Value>(&big_finite).unwrap() else {
        panic!("expected f64 fallback");
    };
    assert_eq!(f, 1e300);

    // 1e39 is finite in f64 but overflows f32.
    assert_eq!(de::from_str::<f64>("1e39").unwrap(), 1e39);
    assert_eq!(
        de::from_str::<f32>("1e39").unwrap_err().kind(),
        &ErrorKind::InvalidNumber
    );
    assert_eq!(de::from_str::<f32>("3.4028235e38").unwrap(), f32::MAX);
    assert_eq!(
        de::from_str::<f32>("3.5e38").unwrap_err().kind(),
        &ErrorKind::InvalidNumber
    );

    // Underflow to zero is accepted and keeps its sign.
    assert_eq!(
        de::from_str::<f64>("1e-400").unwrap().to_bits(),
        0.0_f64.to_bits()
    );
    assert_eq!(
        de::from_str::<f64>("-1e-400").unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(
        de::from_str::<f32>("-1e-50").unwrap().to_bits(),
        (-0.0_f32).to_bits()
    );
    assert_eq!(
        de::from_str::<f64>("0e99999999999999999999")
            .unwrap()
            .to_bits(),
        0.0_f64.to_bits()
    );
}

#[test]
fn token_boundaries_match_strict_grammar() {
    for doc in [
        "1~", "1/2", "1'2", "1!2", "1@2", "1*2", "1a", "1_000", "1+2", "0x10", "1e2~",
    ] {
        for err in [
            de::from_str::<Value>(doc).unwrap_err(),
            de::from_str::<serde::de::IgnoredAny>(doc).unwrap_err(),
        ] {
            assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "doc {doc}");
            assert_eq!(err.offset(), 0, "doc {doc}");
        }
    }
    for doc in ["1}", "1:", "1\""] {
        let err = de::from_str::<Value>(doc).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::TrailingCharacters, "doc {doc}");
        assert_eq!(err.offset(), 1, "doc {doc}");
    }
    for doc in ["truex", "falsey", "nullx", "true1"] {
        let err = de::from_str::<Value>(doc).unwrap_err();
        assert_eq!(
            err.kind(),
            &ErrorKind::Syntax("unknown literal".into()),
            "doc {doc}"
        );
        assert_eq!(err.offset(), 0, "doc {doc}");
    }
    for doc in ["true\"", "true]", "true:"] {
        let err = de::from_str::<Value>(doc).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::TrailingCharacters, "doc {doc}");
        assert_eq!(err.offset(), 4, "doc {doc}");
    }
}

#[test]
fn value_dom_variants_and_duplicate_keys() {
    let value: Value = de::from_str(
        r#"{"a":1,"b":-2,"c":1.5,"d":18446744073709551615,"e":-9223372036854775808,"f":18446744073709551616}"#,
    )
    .unwrap();
    let Value::Object(map) = value else {
        panic!("expected object");
    };
    assert_eq!(map.get("a"), Some(&Value::U64(1)));
    assert_eq!(map.get("b"), Some(&Value::I64(-2)));
    assert_eq!(map.get("c"), Some(&Value::F64(1.5)));
    assert_eq!(map.get("d"), Some(&Value::U64(u64::MAX)));
    assert_eq!(map.get("e"), Some(&Value::I64(i64::MIN)));
    assert_eq!(
        map.get("f"),
        Some(&Value::F64(18_446_744_073_709_551_616.0))
    );

    let neg_int_zero: Value = de::from_str("-0").unwrap();
    assert!(matches!(neg_int_zero, Value::I64(0)));
    let neg_float_zero: Value = de::from_str("-0.0").unwrap();
    assert!(matches!(neg_float_zero, Value::F64(f) if f == 0.0 && f.is_sign_negative()));

    let value: Value = de::from_str(r#"{"a":1,"b":2,"a":3}"#).unwrap();
    let Value::Object(map) = value else {
        panic!("expected object");
    };
    let keys: Vec<&str> = map.keys().map(Str::as_str).collect();
    assert_eq!(keys, ["a", "b"]);
    assert_eq!(map.get("a"), Some(&Value::U64(3)));
}

#[test]
fn map_deserializes_with_dom_duplicate_semantics() {
    let map: Map = de::from_str(r#"{"a":1,"b":[2],"a":3}"#).unwrap();
    let keys: Vec<&str> = map.keys().map(Str::as_str).collect();
    assert_eq!(keys, ["a", "b"]);
    assert_eq!(map.get("a"), Some(&Value::U64(3)));

    let clean: Map = de::from_str(r#"{"plain":1}"#).unwrap();
    assert!(matches!(clean.keys().next(), Some(Str::Static("plain"))));
    let dirty: Map = de::from_str(r#"{"a\nb":"x"}"#).unwrap();
    assert!(matches!(dirty.keys().next(), Some(Str::Dynamic(_))));
    assert_eq!(dirty.get("a\nb"), Some(&Value::Str(Str::Static("x"))));
}

fn assert_single_key<T>(doc: &'static str, expected: &T)
where
    T: Deserialize<'static> + Hash + Eq + PartialEq + std::fmt::Debug,
{
    let map: HashMap<T, u8> = de::from_str(doc).unwrap();
    assert_eq!(map.len(), 1, "doc {doc}");
    let key = map.into_keys().next().unwrap();
    assert_eq!(&key, expected, "doc {doc}");
}

macro_rules! bad_key {
    ($ty:ty, $expecting:expr, $doc:expr) => {{
        let err = de::from_str::<HashMap<$ty, u8>>($doc).unwrap_err();
        match err.kind() {
            ErrorKind::Custom(message) => {
                assert!(
                    message.contains("invalid value") && message.contains($expecting),
                    "doc {}: {message:?}",
                    $doc
                );
            },
            other => panic!("doc {}: unexpected {other:?}", $doc),
        }
    }};
}

#[test]
fn map_key_bool_and_number_branches() {
    let map: HashMap<bool, u8> = de::from_str(r#"{"true":1,"false":2}"#).unwrap();
    assert_eq!((map[&true], map[&false]), (1, 2));
    let err = de::from_str::<HashMap<bool, u8>>(r#"{"yes":1}"#).unwrap_err();
    assert_custom_contains(&err, "invalid type: string \"yes\"");
    assert_custom_contains(&err, "expected a boolean");

    assert_single_key::<i8>(r#"{"127":1}"#, &i8::MAX);
    assert_single_key::<i8>(r#"{"-128":1}"#, &i8::MIN);
    assert_single_key::<i16>(r#"{"-32768":1}"#, &i16::MIN);
    assert_single_key::<i32>(r#"{"2147483647":1}"#, &i32::MAX);
    assert_single_key::<i64>(r#"{"-9223372036854775808":1}"#, &i64::MIN);
    assert_single_key::<u8>(r#"{"255":1}"#, &u8::MAX);
    assert_single_key::<u16>(r#"{"65535":1}"#, &u16::MAX);
    assert_single_key::<u32>(r#"{"4294967295":1}"#, &u32::MAX);
    assert_single_key::<u64>(r#"{"18446744073709551615":1}"#, &u64::MAX);
    assert_single_key::<i128>(
        r#"{"170141183460469231731687303715884105727":1}"#,
        &i128::MAX,
    );
    assert_single_key::<u128>(
        r#"{"340282366920938463463374607431768211455":1}"#,
        &u128::MAX,
    );

    assert_single_key::<F64Key>(r#"{"1.5e3":1}"#, &F64Key(1500.0));
    assert_single_key::<F64Key>(r#"{"1.7976931348623157e308":1}"#, &F64Key(f64::MAX));
    assert_single_key::<F32Key>(r#"{"2.5":1}"#, &F32Key(2.5));
    assert_single_key::<F32Key>(r#"{"1.0000000596046448":1}"#, &F32Key(1.000_000_1));

    // -0 narrows to signless zero for all key targets.
    assert_single_key::<u8>(r#"{"-0":1}"#, &0);
    let map: HashMap<F64Key, u8> = de::from_str(r#"{"-0":1}"#).unwrap();
    let zero = map.into_keys().next().unwrap().0;
    assert!(zero == 0.0 && !zero.is_sign_negative());

    bad_key!(i8, "expected i8", r#"{"128":1}"#);
    bad_key!(u8, "expected u8", r#"{"-1":1}"#);
    bad_key!(i64, "expected i64", r#"{"x":1}"#);
    bad_key!(i64, "expected i64", r#"{"1.5":1}"#);
    bad_key!(i64, "expected i64", r#"{"1e3":1}"#);
    bad_key!(i64, "expected i64", r#"{"01":1}"#);
    bad_key!(i64, "expected i64", r#"{"+1":1}"#);
    bad_key!(u64, "expected u64", r#"{"0x10":1}"#);
    bad_key!(F64Key, "expected f64", r#"{"abc":1}"#);
    bad_key!(F64Key, "expected f64", r#"{"Infinity":1}"#);
    bad_key!(F64Key, "expected f64", r#"{"NaN":1}"#);
    bad_key!(F64Key, "expected f64", r#"{"1.":1}"#);
    bad_key!(F64Key, "expected f64", r#"{".5":1}"#);
    bad_key!(F64Key, "expected f64", r#"{"1e400":1}"#);
    bad_key!(F32Key, "expected f32", r#"{"abc":1}"#);
    bad_key!(F32Key, "expected f32", r#"{"1e39":1}"#);
    bad_key!(
        i128,
        "expected i128",
        r#"{"340282366920938463463374607431768211456":1}"#
    );
}

#[test]
fn map_keys_must_be_quoted_strings() {
    for doc in ["{1:2}", "{true:1}", "{a:1}"] {
        let err = de::from_str::<HashMap<String, u8>>(doc).unwrap_err();
        assert!(
            matches!(err.kind(), ErrorKind::Syntax(message) if message.contains("key must be a string")),
            "doc {doc}: {err:?}"
        );
    }
}

#[test]
fn borrowed_str_map_keys() {
    let map: HashMap<&str, u8> = de::from_str(r#"{"a":1,"b":2}"#).unwrap();
    assert_eq!(map.get("a"), Some(&1));
    assert_eq!(map.get("b"), Some(&2));
    let err = de::from_str::<HashMap<&str, u8>>(r#"{"a\nb":1}"#).unwrap_err();
    assert_custom_contains(&err, "expected a borrowed string");
}

#[test]
fn bytes_accept_string_and_array_forms() {
    // Escape-free string content borrows.
    let bytes: &[u8] = de::from_str(r#""abc""#).unwrap();
    assert_eq!(bytes, b"abc");
    // Escaped content unescapes into an owned buffer.
    let cstring: CString = de::from_str(r#""a\tb""#).unwrap();
    assert_eq!(cstring.to_bytes(), b"a\tb");
    let err = de::from_str::<CString>(r#""a\u0000b""#).unwrap_err();
    assert_custom_contains(&err, "nul byte");
    // A borrowed byte slice cannot accept escaped (owned) content.
    let err = de::from_str::<&[u8]>(r#""a\nb""#).unwrap_err();
    assert_custom_contains(&err, "expected a borrowed byte array");
    // Sequence targets keep rejecting strings.
    let err = de::from_str::<Vec<u8>>(r#""abc""#).unwrap_err();
    assert_custom_contains(&err, "invalid type: string");
    // The array form works for byte vectors.
    assert_eq!(de::from_str::<Vec<u8>>("[1,2,3]").unwrap(), vec![1, 2, 3]);
    assert_eq!(de::from_str::<Vec<u8>>("[]").unwrap(), Vec::<u8>::new());
}

#[test]
fn flattened_struct_field() {
    #[derive(Deserialize, PartialEq, Debug)]
    struct Flat {
        name: String,
        #[serde(flatten)]
        extra: BTreeMap<String, u32>,
    }

    let value: Flat = de::from_str(r#"{"name":"x","a":1,"b":2}"#).unwrap();
    assert_eq!(value, Flat {
        name: "x".into(),
        extra: [("a".to_string(), 1), ("b".to_string(), 2)].into(),
    });
    let err = de::from_str::<Flat>(r#"{"a":1}"#).unwrap_err();
    assert_custom_contains(&err, "missing field `name`");
}

#[test]
fn depth_limit() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            const LIMIT: usize = solitary_json::MAX_DEPTH;
            let flat = format!("{}{}", "[".repeat(LIMIT), "]".repeat(LIMIT));
            let deep = format!("{}{}", "[".repeat(LIMIT + 1), "]".repeat(LIMIT + 1));
            assert!(
                de::from_str::<serde::de::IgnoredAny>(&flat).is_ok(),
                "depth {LIMIT} must parse"
            );
            let err = de::from_str::<serde::de::IgnoredAny>(&deep).unwrap_err();
            assert_eq!(err.kind(), &ErrorKind::DepthLimitExceeded);
            assert_eq!(err.offset(), LIMIT);

            let ok: Value = de::from_str(&flat).unwrap();
            assert!(ok.is_array());
            let err = de::from_str::<Value>(&deep).unwrap_err();
            assert_eq!(err.kind(), &ErrorKind::DepthLimitExceeded);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn from_slice_validates_utf8() {
    let err = de::from_slice::<Value>(b"{\"a\":\"\xff\"}").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::InvalidUtf8);
    assert_eq!(err.offset(), 6);

    let ok: Vec<u8> = de::from_slice(b"[1,2]").unwrap();
    assert_eq!(ok, vec![1, 2]);
    let text: String = de::from_slice(b"\"h\xc3\xa9\" ").unwrap();
    assert_eq!(text, "hé");
}

#[test]
fn deserialize_any_visitor_gets_dom_consistent_numbers() {
    #[derive(Debug, PartialEq)]
    enum Any {
        U64(u64),
        I64(i64),
        F64(f64),
        Str(String),
        Bool(bool),
        Null,
    }

    struct AnyVisitor;
    impl<'de> serde::de::Visitor<'de> for AnyVisitor {
        type Value = Any;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("any")
        }

        fn visit_unit<E>(self) -> Result<Any, E> {
            Ok(Any::Null)
        }

        fn visit_bool<E>(self, v: bool) -> Result<Any, E> {
            Ok(Any::Bool(v))
        }

        fn visit_u64<E>(self, v: u64) -> Result<Any, E> {
            Ok(Any::U64(v))
        }

        fn visit_i64<E>(self, v: i64) -> Result<Any, E> {
            Ok(Any::I64(v))
        }

        fn visit_f64<E>(self, v: f64) -> Result<Any, E> {
            Ok(Any::F64(v))
        }

        fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Any, E> {
            Ok(Any::Str(v.to_owned()))
        }

        fn visit_str<E>(self, v: &str) -> Result<Any, E> {
            Ok(Any::Str(v.to_owned()))
        }
    }

    struct AnyTarget(Any);
    impl<'de> Deserialize<'de> for AnyTarget {
        fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            deserializer.deserialize_any(AnyVisitor).map(AnyTarget)
        }
    }

    let parse = |s: &str| de::from_str::<AnyTarget>(s).unwrap().0;
    assert_eq!(parse("1"), Any::U64(1));
    assert_eq!(parse("-1"), Any::I64(-1));
    assert_eq!(parse("-0"), Any::I64(0));
    assert_eq!(parse("18446744073709551615"), Any::U64(u64::MAX));
    assert_eq!(
        parse("18446744073709551616"),
        Any::F64(18_446_744_073_709_551_616.0)
    );
    assert_eq!(
        parse("-9223372036854775809"),
        Any::F64(-9_223_372_036_854_775_808.0)
    );
    assert_eq!(parse("1.5"), Any::F64(1.5));
    assert_eq!(parse("true"), Any::Bool(true));
    assert_eq!(parse("null"), Any::Null);
    assert_eq!(parse(r#""hi""#), Any::Str("hi".into()));
}

#[test]
fn integer_scanner_wide_and_overflow_paths() {
    for (doc, expected) in [
        ("-9999999999999999999", -9_999_999_999_999_999_999_i128),
        ("-18446744073709551615", -18_446_744_073_709_551_615_i128),
        ("18446744073709551615", i128::from(u64::MAX)),
        ("18446744073709551616", 18_446_744_073_709_551_616_i128),
    ] {
        assert_eq!(de::from_str::<i128>(doc).unwrap(), expected, "doc {doc}");
    }
    assert_eq!(
        de::from_str::<u64>("18446744073709551615").unwrap(),
        u64::MAX
    );
    assert_eq!(
        de::from_str::<u128>("340282366920938463463374607431768211455").unwrap(),
        u128::MAX
    );
    assert_eq!(
        de::from_str::<u128>("340282366920938463463374607431768211456")
            .unwrap_err()
            .kind(),
        &ErrorKind::InvalidNumber
    );
    assert_custom_contains(
        &de::from_str::<i64>("-9999999999999999999").unwrap_err(),
        "expected i64",
    );
    // Pure integers outside the DOM narrow ranges fall back to f64.
    let Value::F64(f) = de::from_str::<Value>("-9999999999999999999").unwrap() else {
        panic!("expected f64 fallback");
    };
    let expected = "-9999999999999999999".parse::<f64>().unwrap();
    assert_eq!(f.to_bits(), expected.to_bits());
    // Map keys use the same wide-integer decoding path.
    let map: HashMap<i128, u8> = de::from_str(r#"{"-18446744073709551615":1}"#).unwrap();
    assert_eq!(map.get(&-18_446_744_073_709_551_615_i128), Some(&1));
}

#[test]
fn map_key_scanner_boundaries_and_decoding() {
    for len in 0..=24_usize {
        let key = "k".repeat(len);
        let doc = format!(r#"{{"{key}":1,"{key}x":2}}"#);
        let map: HashMap<String, u8> = de::from_str(&doc).unwrap();
        assert_eq!(map.len(), 2, "len {len}");
        assert_eq!(map.get(&key), Some(&1), "len {len}");
        assert_eq!(map.get(&format!("{key}x")), Some(&2), "len {len}");
    }
    for prefix in ["", "a", "abcdefg", "abcdefgh"] {
        for (raw, decoded) in [("", ""), ("\\n", "\n"), ("\\u03bb", "\u{3bb}"), ("é", "é")] {
            let key = format!("{prefix}{raw}{prefix}");
            let doc = format!(r#"{{ "{key}" : 7 }}"#);
            let map: HashMap<String, u8> = de::from_str(&doc).unwrap();
            let expected = format!("{prefix}{decoded}{prefix}");
            assert_eq!(map.get(&expected), Some(&7), "key {key:?}");
        }
    }
    for pos in [0_usize, 7, 8, 9, 15, 16, 31] {
        let mut key = "k".repeat(40);
        key.insert(pos, '\n');
        let doc = format!(r#"{{"{key}":1}}"#);
        let err = de::from_str::<HashMap<String, u8>>(&doc).unwrap_err();
        assert!(
            matches!(err.kind(), ErrorKind::Syntax(message) if message.contains("control")),
            "pos {pos}: {err:?}"
        );
        assert_eq!(err.offset(), pos + 2, "pos {pos}");
    }
}

#[test]
fn typed_number_scanner_boundaries() {
    for len in 1..=24_usize {
        let digits = format!("1{}", "0".repeat(len - 1));
        let expected: u128 = digits.parse().unwrap();
        assert_eq!(
            de::from_str::<u128>(&digits).unwrap(),
            expected,
            "digits {digits}"
        );
        let negative = format!("-{digits}");
        let expected_negative: i128 = negative.parse().unwrap();
        assert_eq!(
            de::from_str::<i128>(&negative).unwrap(),
            expected_negative,
            "negative {negative}"
        );
    }
    for frac_len in [1_usize, 7, 8, 9, 15, 16, 17, 24] {
        let doc = format!("0.{}1", "0".repeat(frac_len - 1));
        let expected = doc.parse::<f64>().unwrap();
        let ours = de::from_str::<f64>(&doc).unwrap();
        assert_eq!(ours.to_bits(), expected.to_bits(), "frac {doc}");
    }
    for bad in ["01", "-01", "1a", "1.2.3", "1e", "1e+"] {
        let err = de::from_str::<f64>(bad).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "bad {bad}");
        assert_eq!(err.offset(), 0, "bad {bad}");
    }
}

#[test]
fn option_and_literal_boundaries() {
    assert_eq!(de::from_str::<Option<u8>>("null").unwrap(), None);
    assert_eq!(de::from_str::<Option<u8>>(" \n null \t").unwrap(), None);
    assert_eq!(de::from_str::<Option<u8>>(" 7 ").unwrap(), Some(7));
    assert_eq!(de::from_str::<Option<Option<u8>>>("null").unwrap(), None);
    for doc in ["", "  \n"] {
        let err = de::from_str::<Option<u8>>(doc).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::UnexpectedEof, "doc {doc:?}");
        assert_eq!(err.offset(), doc.len(), "doc {doc:?}");
    }
    for doc in ["nul", "nullx", "null1"] {
        let err = de::from_str::<Option<u8>>(doc).unwrap_err();
        assert_eq!(
            err.kind(),
            &ErrorKind::Syntax("unknown literal".into()),
            "doc {doc}"
        );
        assert_eq!(err.offset(), 0, "doc {doc}");
    }
    assert!(de::from_str::<bool>(" true ").unwrap());
    assert!(!de::from_str::<bool>("\nfalse\t").unwrap());
    for doc in ["tru", "truex", "fals", "falsex"] {
        let err = de::from_str::<bool>(doc).unwrap_err();
        assert_eq!(
            err.kind(),
            &ErrorKind::Syntax("unknown literal".into()),
            "doc {doc}"
        );
        assert_eq!(err.offset(), 0, "doc {doc}");
    }
}

#[test]
fn escaped_string_growth_matches_decoded_value() {
    let raw = format!("{}{}", "prefix-".repeat(4), "\\n\\u03bb\\\"\\/".repeat(10));
    let doc = format!("\"{raw}\"");
    let expected = format!("{}{}", "prefix-".repeat(4), "\nλ\"/".repeat(10));
    assert_eq!(de::from_str::<String>(&doc).unwrap(), expected);
}

#[test]
fn nested_scanner_error_offsets_match_ignored_any() {
    let cases: &[(&str, ErrorKind, usize)] = &[
        ("[1.]", ErrorKind::InvalidNumber, 1),
        ("{\"a\":1e}", ErrorKind::InvalidNumber, 5),
        (" [ - ]", ErrorKind::InvalidNumber, 3),
        ("{\"a\":01}", ErrorKind::InvalidNumber, 5),
        ("[tru]", ErrorKind::Syntax("unknown literal".into()), 1),
        (
            "{ \"a\" : truex }",
            ErrorKind::Syntax("unknown literal".into()),
            8,
        ),
        ("[ \"a\\x\" ]", ErrorKind::InvalidEscape, 4),
        ("[ \"\\uD800\" ]", ErrorKind::InvalidUnicodeEscape, 3),
        ("[ \"a\\uD800\" ]", ErrorKind::InvalidUnicodeEscape, 4),
        (
            "[ \"a\u{1}\" ]",
            ErrorKind::Syntax("control character in string".into()),
            4,
        ),
    ];
    for &(doc, ref kind, offset) in cases {
        for err in [
            de::from_str::<Value>(doc).unwrap_err(),
            de::from_str::<serde::de::IgnoredAny>(doc).unwrap_err(),
        ] {
            assert_eq!(err.kind(), kind, "doc {doc:?}");
            assert_eq!(err.offset(), offset, "doc {doc:?}");
        }
        assert!(serde_json::from_str::<serde_json::Value>(doc).is_err());
    }
}

#[test]
fn swar_clean_and_escaped_strings_keep_borrow_contracts() {
    for len in [0_usize, 1, 7, 8, 9, 15, 16, 17, 31, 32] {
        let expected = "a".repeat(len);
        let clean = format!("\"{expected}\"");
        let value: Value = de::from_str(&clean).unwrap();
        assert!(matches!(value, Value::Str(Str::Static(_))), "len {len}");
        let borrowed: &str = de::from_str(&clean).unwrap();
        assert_eq!(borrowed, expected);
        let bytes: &[u8] = de::from_str(&clean).unwrap();
        assert_eq!(bytes, expected.as_bytes());

        let escaped = format!("\"\\u0061{}\"", "b".repeat(len));
        let value: Value = de::from_str(&escaped).unwrap();
        assert!(
            matches!(value, Value::Str(Str::Dynamic(_))),
            "escaped len {len}"
        );
        let decoded: String = de::from_str(&escaped).unwrap();
        assert_eq!(decoded, format!("a{}", "b".repeat(len)));

        let key = "k".repeat(len);
        let doc = format!(r#"{{"{key}":1}}"#);
        let map: HashMap<&str, u8> = de::from_str(&doc).unwrap();
        assert_eq!(map.get(key.as_str()), Some(&1), "key len {len}");
    }
}

#[test]
fn skipped_numbers_stay_unrounded_and_wide_targets_stay_exact() {
    #[derive(Debug, Deserialize, PartialEq)]
    struct OnlyKept {
        keep: u8,
    }
    let huge = "9".repeat(400);
    for doc in [
        r#"{"keep":7,"skip":1e309}"#.to_owned(),
        r#"{"keep":7,"skip":-1e99999999999999999999}"#.to_owned(),
        r#"{"keep":7,"skip":340282366920938463463374607431768211456}"#.to_owned(),
        format!(r#"{{"keep":7,"skip":{huge}}}"#),
    ] {
        let only: OnlyKept = de::from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e:?}"));
        assert_eq!(only, OnlyKept { keep: 7 }, "{doc}");
        let _: serde::de::IgnoredAny = de::from_str(&doc).unwrap();
    }
    for (doc, offset) in [
        (r#"{"keep":7,"skip":1e2x}"#, 17),
        (r#"{"keep":7,"skip":01}"#, 17),
        (r#"{"keep":7,"skip":1.}"#, 17),
        (r#"{"keep":7,"skip":-}"#, 17),
    ] {
        let err = de::from_str::<OnlyKept>(doc).unwrap_err();
        assert_eq!(err.kind(), &ErrorKind::InvalidNumber, "{doc}");
        assert_eq!(err.offset(), offset, "{doc}");
    }

    // Wide integer keys keep their exact 128-bit values; overflow past the
    // target width stays an invalid value, and float keys reject overflow in
    // both f32 and f64 targets.
    let u128_keys: HashMap<u128, u8> = de::from_str(
        r#"{"0":1,"18446744073709551616":2,"340282366920938463463374607431768211455":3}"#,
    )
    .unwrap();
    assert_eq!(u128_keys.get(&u128::MAX), Some(&3));
    assert_eq!(u128_keys.get(&(1_u128 << 64)), Some(&2));
    assert!(
        de::from_str::<HashMap<u128, u8>>(r#"{"340282366920938463463374607431768211456":1}"#)
            .is_err()
    );
    assert!(de::from_str::<HashMap<F32Key, u8>>(r#"{"3.4028235e38":1}"#).is_ok());
    assert!(de::from_str::<HashMap<F32Key, u8>>(r#"{"3.5e38":1}"#).is_err());
    assert!(de::from_str::<HashMap<F64Key, u8>>(r#"{"1.7976931348623157e308":1}"#).is_ok());
    assert!(de::from_str::<HashMap<F64Key, u8>>(r#"{"1e309":1}"#).is_err());
}

#[test]
fn compact_separator_and_number_selector_fast_paths() {
    #[derive(Deserialize, PartialEq, Debug)]
    struct Flags {
        a: bool,
        b: bool,
    }

    assert_eq!(
        de::from_str::<Flags>(r#"{"a":true,"b":false}"#).unwrap(),
        Flags { a: true, b: false }
    );
    assert_eq!(
        de::from_str::<Vec<bool>>("[true,false,true]").unwrap(),
        vec![true, false, true]
    );
    assert_eq!(
        de::from_str::<Vec<bool>>(" [ true , false , true ] ").unwrap(),
        vec![true, false, true]
    );

    for doc in ["truefalse", "falsetrue", "true0", "false_"] {
        let err = de::from_str::<bool>(doc).unwrap_err();
        assert_eq!(
            err.kind(),
            &ErrorKind::Syntax("unknown literal".into()),
            "doc {doc:?}"
        );
        assert_eq!(err.offset(), 0, "doc {doc:?}");
    }
    let err = de::from_str::<Vec<bool>>("[true,falsex]").unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::Syntax("unknown literal".into()));
    assert_eq!(err.offset(), 6);

    for doc in [".", "/"] {
        let expected = if doc == "." {
            ErrorKind::InvalidNumber
        } else {
            ErrorKind::Syntax("expected value".into())
        };
        for err in [
            de::from_str::<f64>(doc).unwrap_err(),
            de::from_str::<i64>(doc).unwrap_err(),
        ] {
            assert_eq!(err.kind(), &expected, "doc {doc:?}");
            assert_eq!(err.offset(), 0, "doc {doc:?}");
        }
    }
}

#[test]
fn map_key_scan_errors_keep_locations() {
    let cases = [
        (r#"{"a":1,"bc"#, ErrorKind::UnterminatedString, 7),
        (r#"{"a":1, "bc"#, ErrorKind::UnterminatedString, 8),
        (r#"{"a":1,"b\q":2}"#, ErrorKind::InvalidEscape, 9),
        (r#"{"a\q":1}"#, ErrorKind::InvalidEscape, 3),
    ];
    for (doc, expected, offset) in cases {
        let err = de::from_str::<HashMap<String, u8>>(doc).unwrap_err();
        assert_eq!(err.kind(), &expected, "doc {doc:?}");
        assert_eq!(err.offset(), offset, "doc {doc:?}");
    }
}
