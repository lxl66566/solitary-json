use solitary_json::{Error, ErrorKind, MAX_DEPTH, Map, Str, Value, from_slice, from_str};

fn ok(src: &str) -> Value<'_> {
    from_str(src).unwrap()
}

fn err(src: &str) -> Error {
    from_str(src).unwrap_err()
}

fn assert_syntax(e: &Error) {
    assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{e:?}");
}

#[test]
fn valid_scalars_and_whitespace() {
    assert_eq!(ok("null"), Value::Null);
    assert_eq!(ok("true"), Value::Bool(true));
    assert_eq!(ok("false"), Value::Bool(false));
    assert_eq!(ok(" \t\r\n[ 1 , 2 ]\r\n\t "), ok("[1,2]"));
    assert_eq!(ok("\r\n\t null \r\n"), Value::Null);
    assert_eq!(ok(r#""text""#).as_str(), Some("text"));
    // A single value may fill the document; trailing JSON whitespace is fine.
    assert_eq!(ok("1  \t\n\r"), Value::U64(1));
    // CRLF line endings are ordinary whitespace.
    assert_eq!(ok("[\r\n1,\r\n2\r\n]"), ok("[1,2]"));
}

#[test]
fn valid_containers_and_nesting() {
    assert_eq!(ok("[]"), Value::Array(vec![]));
    assert_eq!(ok("{}"), Value::Object(Map::default()));
    let v = ok(r#"{"a": [1, 2, {"b": [true, false, null]}], "c": {}}"#);
    assert_eq!(v["a"][0], Value::U64(1));
    assert_eq!(v["a"][2]["b"][2], Value::Null);
    assert_eq!(v["c"].as_object().unwrap().len(), 0);
    assert_eq!(v.as_object().unwrap().len(), 2);
}

#[test]
fn json5_and_extensions_are_rejected() {
    for bad in [
        // Comments.
        "// comment\n1",
        "/* comment */ 1",
        "[1, // comment\n 2]",
        "[1 /* c */, 2]",
        // Single quotes.
        "'abc'",
        "{'a': 1}",
        // Unquoted keys.
        "{a: 1}",
        "{\"a\": 1, b: 2}",
        "{_a: 1}",
        "{if: 1}",
        // Trailing commas.
        "[1,]",
        "[1, 2, ]",
        "{\"a\": 1,}",
        // Number extensions.
        "+1",
        "0x10",
        "-0x10",
        "0X1f",
        "007",
        "01",
        "-01",
        ".5",
        "5.",
        "1.e3",
        "1.e+3",
        "-.5",
        "1e",
        "1e+",
        "1e-",
        "Infinity",
        "-Infinity",
        "+Infinity",
        "NaN",
        "-NaN",
        // Non-JSON whitespace.
        "1\u{00a0}2",
        "1\u{2028}2",
        "1\u{2029}2",
        "1\u{feff}2",
        "1\u{3000}2",
        "1\x0b2",
        "1\x0c2",
        "\x0b[1]",
        // Bad string escapes (JSON5 forms).
        r#""\v""#,
        r#""\0""#,
        r#""\x41""#,
        r#""\'""#,
        r#""\a""#,
        "\"line\\\ncontinuation\"",
        // Raw control characters in strings.
        "\"a\nb\"",
        "\"a\rb\"",
        "\"a\tb\"",
        "\"a\x00b\"",
        "\"a\x1fb\"",
        // Non-ASCII outside strings.
        "é",
        "[é]",
        // Trailing data / multiple roots.
        "1 2",
        "null x",
        "[1] 2",
        "{} {}",
        "{\"a\": 1} trailing",
        // Structural errors.
        "[1 2]",
        "[1,,2]",
        "[,1]",
        "{\"a\" 1}",
        "{\"a\":}",
        "{\"a\": 1,,}",
        "[1}",
        "{\"a\": 1]",
        "{]",
        "[}",
        ":",
        ",",
        "]",
        "}",
        // Empty / whitespace-only.
        "",
        " \t\r\n",
        // Bad literals.
        "tru",
        "truex",
        "false1",
        "null_",
        "true false",
    ] {
        let e = err(bad);
        assert!(
            matches!(
                e.kind(),
                ErrorKind::Syntax(_)
                    | ErrorKind::InvalidNumber
                    | ErrorKind::InvalidEscape
                    | ErrorKind::TrailingCharacters
                    | ErrorKind::UnexpectedEof
                    | ErrorKind::UnterminatedString
                    | ErrorKind::DepthLimitExceeded
            ),
            "{bad:?} -> {e:?}"
        );
    }
}

#[test]
fn strings_escapes_and_unicode() {
    assert_eq!(ok(r#""""#).as_str(), Some(""));
    assert_eq!(ok(r#""a\"b""#).as_str(), Some("a\"b"));
    assert_eq!(ok(r#""a\\b""#).as_str(), Some("a\\b"));
    assert_eq!(ok(r#""a\/b""#).as_str(), Some("a/b"));
    assert_eq!(ok(r#""\b\f\n\r\t""#).as_str(), Some("\u{8}\u{c}\n\r\t"));
    assert_eq!(ok(r#""\u0041\u00e9\u4e2d""#).as_str(), Some("Aé中"));
    assert_eq!(
        ok(r#""pre\nmid\u0041post\"end""#).as_str(),
        Some("pre\nmidApost\"end")
    );
    assert_eq!(ok("\"é\\n中\"").as_str(), Some("é\n中"));
    assert_eq!(ok(r#""\u0000""#).as_str(), Some("\0"));
    // Surrogate pairs, including the scalar-value boundaries.
    assert_eq!(ok(r#""\uD83D\uDE00""#).as_str(), Some("\u{1f600}"));
    assert_eq!(ok(r#""\uD800\uDC00""#).as_str(), Some("\u{10000}"));
    assert_eq!(ok(r#""\uDBFF\uDFFF""#).as_str(), Some("\u{10ffff}"));
    // Raw UTF-8 and DEL are legal string content.
    assert_eq!(ok("\"日本語\"").as_str(), Some("日本語"));
    assert_eq!(ok("\"\u{2028}\u{7f}\"").as_str(), Some("\u{2028}\u{7f}"));

    // Malformed escapes: offset is the backslash.
    for (bad, kind) in [
        (r#""\x41""#, ErrorKind::InvalidEscape),
        (r#""\v""#, ErrorKind::InvalidEscape),
        (r#""\0""#, ErrorKind::InvalidEscape),
        (r#""\'""#, ErrorKind::InvalidEscape),
        (r#""\8""#, ErrorKind::InvalidEscape),
        (r#""\u""#, ErrorKind::InvalidUnicodeEscape),
        (r#""\u12""#, ErrorKind::InvalidUnicodeEscape),
        (r#""\u12G4""#, ErrorKind::InvalidUnicodeEscape),
        (r#""\u{41}""#, ErrorKind::InvalidUnicodeEscape),
        (r#""\uD800""#, ErrorKind::InvalidUnicodeEscape),
        (r#""\uD800\u0041""#, ErrorKind::InvalidUnicodeEscape),
        (r#""\uD800\uD800""#, ErrorKind::InvalidUnicodeEscape),
        (r#""\uD800\n""#, ErrorKind::InvalidUnicodeEscape),
        (r#""\uDC00""#, ErrorKind::InvalidUnicodeEscape),
    ] {
        let e = err(bad);
        assert_eq!(e.kind(), &kind, "{bad}");
        assert_eq!(e.offset(), 1, "{bad}");
    }
    // Raw control byte in a string reports the control offset.
    let e = err("\"ok\x01bad\"");
    assert_syntax(&e);
    assert_eq!(e.offset(), 3);
    let e = err("\"ok\nbad\"");
    assert_syntax(&e);
    assert_eq!(e.offset(), 3);
    assert_eq!(err("\"abc").kind(), &ErrorKind::UnterminatedString);
    assert_eq!(err("\"abc").offset(), 0);
    assert_eq!(err("\"a\\\"").kind(), &ErrorKind::UnterminatedString);
    assert_eq!(err("\"a\\").kind(), &ErrorKind::UnterminatedString);
}

#[test]
fn string_borrowing_and_spans() {
    // Unescaped strings borrow from the input, including across SIMD blocks.
    for n in [0_usize, 1, 7, 15, 16, 17, 63, 64, 65, 127, 128, 129, 300] {
        let long = "a".repeat(n);
        let src = format!("[\"{long}\"]");
        let v = from_str(&src).unwrap();
        let s = &v[0];
        assert!(matches!(s, Value::Str(Str::Static(_))), "len {n}");
        assert_eq!(s.as_str().unwrap(), long);
    }
    let bytes = b"\"borrowed\"";
    let v = from_slice(bytes).unwrap();
    match v {
        Value::Str(Str::Static(s)) => {
            assert_eq!(s, "borrowed");
            assert!(
                s.as_ptr() >= bytes.as_ptr()
                    && s.as_ptr() <= bytes.as_ptr().wrapping_add(bytes.len())
            );
        },
        other => panic!("expected borrowed string, got {other:?}"),
    }
    // Raw multi-byte UTF-8 stays borrowed across vector block boundaries.
    for n in [1_usize, 7, 15, 16, 17, 31, 32, 33, 63, 64, 65] {
        let long = "é".repeat(n);
        let src = format!("[\"{long}\"]");
        let v = from_str(&src).unwrap();
        assert!(matches!(&v[0], Value::Str(Str::Static(_))), "n {n}");
        assert_eq!(v[0].as_str().unwrap(), long);
    }
    // Any escape forces an owned string, at every position around blocks.
    for pad in [0_usize, 1, 15, 16, 31, 32, 63, 64] {
        let src = format!("[\"{}\\n{}\"]", "a".repeat(pad), "b".repeat(pad));
        let v = from_str(&src).unwrap();
        assert!(matches!(&v[0], Value::Str(Str::Dynamic(_))));
        assert_eq!(
            v[0].as_str().unwrap(),
            format!("{}\n{}", "a".repeat(pad), "b".repeat(pad))
        );
    }
    // Mixed escaped and clean strings in one document.
    let src = format!(
        r#"{{"clean": "{}", "esc": "a\tb", "clean2": "{}", "esc2": "\u0041"}}"#,
        "x".repeat(70),
        "y".repeat(70)
    );
    let v = from_str(&src).unwrap();
    assert!(matches!(&v["clean"], Value::Str(Str::Static(_))));
    assert_eq!(v["esc"].as_str(), Some("a\tb"));
    assert!(matches!(&v["clean2"], Value::Str(Str::Static(_))));
    assert_eq!(v["esc2"].as_str(), Some("A"));
}

#[test]
fn number_types_and_boundaries() {
    assert_eq!(ok("0"), Value::U64(0));
    assert_eq!(ok("-0"), Value::I64(0));
    assert_eq!(ok("1"), Value::U64(1));
    assert_eq!(ok("-1"), Value::I64(-1));
    assert_eq!(
        ok("9223372036854775807"),
        Value::U64(9_223_372_036_854_775_807)
    );
    assert_eq!(ok("-9223372036854775808"), Value::I64(i64::MIN));
    assert_eq!(ok("18446744073709551615"), Value::U64(u64::MAX));
    // Integers past the 64-bit ranges fall back to correctly rounded f64.
    let v = ok("18446744073709551616");
    assert!(
        matches!(v, Value::F64(f) if f.to_bits() == "18446744073709551616".parse::<f64>().unwrap().to_bits())
    );
    let v = ok("-9223372036854775809");
    assert!(
        matches!(v, Value::F64(f) if f.to_bits() == "-9223372036854775809".parse::<f64>().unwrap().to_bits())
    );
    // Signed zero: integer spelling loses the sign; fraction/exponent keep it.
    assert_eq!(ok("-0"), Value::I64(0));
    assert!(matches!(ok("-0.0"), Value::F64(f) if f.to_bits() == (-0.0_f64).to_bits()));
    assert!(matches!(ok("-0e0"), Value::F64(f) if f.to_bits() == (-0.0_f64).to_bits()));
    assert!(matches!(ok("0.0"), Value::F64(f) if f.to_bits() == 0.0_f64.to_bits()));
}

#[test]
fn float_rounding_matches_std_bits() {
    let tokens = [
        "0.1",
        "1e23",
        "1e-23",
        "1e308",
        "1.7976931348623157e308",
        "2.2250738585072014e-308",
        "5e-324",
        "2.5e-324",
        "1e-324",
        "-5e-324",
        "9007199254740993.0",
        "9007199254740993e0",
        "9007199254740995e0",
        "9007199254740993.5e0",
        "-9007199254740995e0",
        "0.9999999999999999",
        "3.141592653589793238462643383279",
        "123456789012345678901234567890.123456e-20",
        "2.4703282292062328e-324",
    ];
    for token in tokens {
        let expect: f64 = token.parse().unwrap();
        let got = ok(token);
        let Value::F64(f) = got else {
            panic!("{token} did not parse as F64: {got:?}");
        };
        assert_eq!(f.to_bits(), expect.to_bits(), "{token}");
    }
    // Deterministic sweep over mantissas and decimal exponents.
    let mut state = 0x0123_4567_89ab_cdef_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..2000 {
        let mantissa = next() % 1_000_000_000_000_000_000;
        let exp = (next() % 61).cast_signed() - 30;
        let token = format!("{mantissa}e{exp}");
        let expect: f64 = token.parse().unwrap();
        let got = ok(&token);
        assert!(
            matches!(got, Value::F64(f) if f.to_bits() == expect.to_bits()),
            "{token}: {got:?}"
        );
    }
}

#[test]
fn number_overflow_rejected_underflow_accepted() {
    for bad in [
        "1e309",
        "-1e309",
        "1e400",
        "1e99999999999999999999",
        "-1e99999999999999999999",
    ] {
        let e = err(bad);
        assert_eq!(e.kind(), &ErrorKind::InvalidNumber, "{bad}");
        assert_eq!(e.offset(), 0, "{bad}");
    }
    let e = err("  [1e309]");
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!(e.offset(), 3);
    // Underflow to zero (signed) is finite and accepted.
    assert!(matches!(ok("1e-324"), Value::F64(f) if f.to_bits() == 0));
    assert!(matches!(ok("-1e-324"), Value::F64(f) if f.to_bits() == (-0.0_f64).to_bits()));
    assert!(matches!(ok("1e-99999999999999999999"), Value::F64(f) if f.to_bits() == 0));
    assert!(
        matches!(ok("-1e-99999999999999999999"), Value::F64(f) if f.to_bits() == (-0.0_f64).to_bits())
    );
}

#[test]
fn malformed_numbers_report_literal_start() {
    for bad in [
        "+1", "01", "-01", "00", "0x10", ".5", "5.", "1.e3", "1e", "1e+", "1e-", "--1", "1.2.3",
        "1a", "123abc", "1e2x", "Infinity", "NaN",
    ] {
        let e = err(bad);
        assert!(
            matches!(e.kind(), ErrorKind::InvalidNumber | ErrorKind::Syntax(_)),
            "{bad}: {e:?}"
        );
        assert_eq!(e.offset(), 0, "{bad}");
    }
    for bad in ["+1", "01", "-01", ".5", "5.", "1e", "1a"] {
        let e = err(&format!("[{bad}]"));
        assert_eq!(e.kind(), &ErrorKind::InvalidNumber, "{bad}");
        assert_eq!(e.offset(), 1, "{bad}");
    }
}

#[test]
fn depth_limit_arrays_and_objects() {
    let flat = format!("{}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    assert!(from_str(&flat).is_ok());
    let deep = format!(
        "{}0{}",
        "[".repeat(MAX_DEPTH + 1),
        "]".repeat(MAX_DEPTH + 1)
    );
    let e = err(&deep);
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), MAX_DEPTH);

    let obj_ok = format!("{}0{}", "{\"a\":".repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH));
    assert!(from_str(&obj_ok).is_ok());
    let obj_deep = format!(
        "{}0{}",
        "{\"a\":".repeat(MAX_DEPTH + 1),
        "}".repeat(MAX_DEPTH + 1)
    );
    let e = err(&obj_deep);
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), 5 * MAX_DEPTH);
    // Mixed containers count toward the same limit.
    let mixed = format!(
        "{}0{}",
        "[{\"a\":".repeat(MAX_DEPTH / 2 + 1),
        "}]".repeat(MAX_DEPTH / 2 + 1)
    );
    assert!(from_str(&mixed).is_err());
}

#[test]
fn duplicate_keys_and_order() {
    let v = ok(r#"{"a": 1, "b": 2, "a": 3, "c": 4, "b": 5}"#);
    let map = v.as_object().unwrap();
    assert_eq!(map.len(), 3);
    let pairs: Vec<(&str, &Value<'_>)> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
    assert_eq!(pairs, vec![
        ("a", &Value::U64(3)),
        ("b", &Value::U64(5)),
        ("c", &Value::U64(4)),
    ]);
    // Escaped keys normalize before duplicate detection.
    let v = ok(r#"{"\u0061": 1, "a": 2, "b": 3}"#);
    let map = v.as_object().unwrap();
    assert_eq!(map.len(), 2);
    assert_eq!(map.get_index(0).unwrap().0.as_str(), "a");
    assert_eq!(*map.get_index(0).unwrap().1, Value::U64(2));
    assert_eq!(map.get_index(1).unwrap().0.as_str(), "b");
}

#[test]
fn trailing_characters_and_eof_offsets() {
    assert_eq!(err("1 2").kind(), &ErrorKind::TrailingCharacters);
    assert_eq!(err("1 2").offset(), 2);
    assert_eq!(err("[1] 2").kind(), &ErrorKind::TrailingCharacters);
    assert_eq!(err("[1] 2").offset(), 4);
    assert_eq!(err("{} {}").offset(), 3);
    assert_eq!(err("null,").offset(), 4);
    assert_eq!(err("\"a\" \"b\"").offset(), 4);
    assert_eq!(err("").kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(err("").offset(), 0);
    assert_eq!(err("  \r\n").kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(err("  \r\n").offset(), 4);
    assert_eq!(err("[1, 2").kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(err("[1, 2").offset(), 5);
    assert_eq!(err("{\"a\": 1").offset(), 7);
}

#[test]
fn error_line_and_column() {
    let src = "{\n  \"a\": 1,\n  \"b\": }\n}";
    let e = err(src);
    assert_eq!(e.offset(), 19);
    assert_eq!(e.line(), 3);
    assert_eq!(e.column(), 8);

    // CRLF uses the LF for line breaks; the byte column counts from after it.
    let src = "{\r\n  \"a\": 1,\r\n  \"b\": }\r\n}";
    let e = err(src);
    assert_eq!(e.offset(), 21);
    assert_eq!(e.line(), 3);
    assert_eq!(e.column(), 8);

    let e = err("[\n1,\n0x10\n]");
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!(e.offset(), 5);
    assert_eq!(e.line(), 3);
    assert_eq!(e.column(), 1);
}

#[test]
fn from_slice_validates_utf8() {
    let bytes = b"{\"a\":\"\xff\"}";
    let e = from_slice(bytes).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidUtf8);
    assert_eq!(e.offset(), 6);
    assert_eq!(e.line(), 1);
    assert_eq!(e.column(), 7);

    // The whole slice is validated before parsing, even after a valid value.
    let e = from_slice(b"1\xff").unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidUtf8);
    assert_eq!(e.offset(), 1);

    // Invalid UTF-8 on a later line reports that line and byte column.
    let bytes = b"{\n  \"a\": \"\xff\"}";
    let e = from_slice(bytes).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidUtf8);
    assert_eq!(e.offset(), 10);
    assert_eq!(e.line(), 2);
    assert_eq!(e.column(), 9);

    assert_eq!(from_slice(b"\"ok\"").unwrap().as_str(), Some("ok"));
    assert_eq!(from_slice("\"é\"".as_bytes()).unwrap().as_str(), Some("é"));
}

#[test]
fn extreme_exponents_and_zero_mantissas() {
    // A zero mantissa times any finite exponent is zero, even when the
    // exponent does not fit i64 and overflows the float range.
    for (src, neg) in [
        ("0e99999999999999999999", false),
        ("-0e99999999999999999999", true),
        ("0e-99999999999999999999", false),
        ("-0e-99999999999999999999", true),
        ("0.0e99999999999999999999", false),
        ("-0.0e99999999999999999999", true),
        ("0.000e-99999999999999999999", false),
        ("-0.000e-99999999999999999999", true),
    ] {
        let Value::F64(f) = ok(src) else {
            panic!("{src} did not parse as F64");
        };
        assert_eq!(
            f.to_bits(),
            if neg {
                (-0.0_f64).to_bits()
            } else {
                0
            }
        );
    }
    // Long zero-filled exponent spellings evaluate to the same value.
    let token = format!("1e{}1", "0".repeat(5000));
    let Value::F64(f) = ok(&token) else {
        panic!("long exponent did not parse as F64");
    };
    assert_eq!(f.to_bits(), 10.0_f64.to_bits());

    // Huge integer manifests overflow; long fractions round like std.
    let huge_int = format!("1{}", "0".repeat(309));
    let e = err(&huge_int);
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!(e.offset(), 0);

    let long_fraction = format!("0.{}1", "0".repeat(20000));
    let Value::F64(f) = ok(&long_fraction) else {
        panic!("underflowing fraction did not parse as F64");
    };
    assert_eq!(f.to_bits(), 0);

    let digits = "14159265358979323846264338327950288419716939937510582097494459230781640628620899";
    let token = format!("1.{digits}");
    let expect: f64 = token.parse().unwrap();
    let Value::F64(f) = ok(&token) else {
        panic!("long decimal did not parse as F64");
    };
    assert_eq!(f.to_bits(), expect.to_bits());

    // Exact integer values beyond u64 fall back to rounded F64.
    for token in [
        "18446744073709551616",
        "999999999999999999999999999999",
        "-9223372036854775809",
        "-999999999999999999999999999999",
    ] {
        let expect: f64 = token.parse().unwrap();
        let Value::F64(f) = ok(token) else {
            panic!("{token} did not parse as F64");
        };
        assert_eq!(f.to_bits(), expect.to_bits(), "{token}");
    }
}

#[test]
fn duplicate_document_shapes_round_to_same_dom() {
    // Structural variety should produce identical values.
    let a = ok(r#" { "x" : [ 1 , true , null , "s" ] , "y" : { "z" : 2.5 } } "#);
    let b = ok(r#"{"y":{"z":2.5},"x":[1,true,null,"s"]}"#);
    assert_eq!(a, b);
    // Member order remains observable through iteration.
    let keys: Vec<&str> = a.as_object().unwrap().keys().map(Str::as_str).collect();
    assert_eq!(keys, ["x", "y"]);
}
