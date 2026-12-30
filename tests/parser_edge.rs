//! Adversarial edge regressions for the strict-JSON DOM parser and DOM
//! invariants: SIMD scan boundaries, long tokens, depth-limit boundaries,
//! error locations, strict rejection, and string storage.

use solitary_json::{Error, ErrorKind, MAX_DEPTH, Map, Str, Value, from_slice, from_str};

fn err(src: &str) -> Error {
    from_str(src).unwrap_err()
}

#[test]
fn simd_boundary_whitespace_and_structures() {
    for pad in 0..=200_usize {
        let ws: String = " \t\n\r".chars().cycle().take(pad).collect();
        let src = format!("{ws}{{\"a\":[1,true,null,\"x\"]}}{ws}");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert_eq!(v["a"][0], Value::U64(1), "pad {pad}");
        assert_eq!(v["a"][1], Value::Bool(true), "pad {pad}");
        assert_eq!(v["a"][2], Value::Null, "pad {pad}");
        assert_eq!(v["a"][3].as_str(), Some("x"), "pad {pad}");

        let spaces = " ".repeat(pad);
        let src = format!("[{spaces}1, 2{spaces}]");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert_eq!(v[0], Value::U64(1), "pad {pad}");
        assert_eq!(v[1], Value::U64(2), "pad {pad}");
    }
}

#[test]
fn simd_boundary_quote_positions_and_string_content() {
    for pad in 0..=200_usize {
        let ws = " ".repeat(pad);
        let src = format!("{ws}\"needle\"");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(matches!(&v, Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(v.as_str(), Some("needle"), "pad {pad}");

        let content = "c".repeat(pad);
        let src = format!("\"{content}\"");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(matches!(&v, Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(v.as_str(), Some(content.as_str()), "pad {pad}");

        let prefix = "s".repeat(pad);
        let body = "{},:[] ";
        let src = format!("\"{prefix}{body}\"");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(matches!(&v, Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(v.as_str(), Some(format!("{prefix}{body}").as_str()));
    }
}

#[test]
fn simd_boundary_backslash_runs() {
    for pad in 0..=200_usize {
        for run in 0..=6_usize {
            let prefix = "a".repeat(pad);
            let src = format!("\"{prefix}{}n\"", "\\".repeat(run));
            let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad} run {run}: {e:?}"));
            let mut expected = prefix;
            expected.push_str(&"\\".repeat(run / 2));
            if run % 2 == 0 {
                expected.push('n');
            } else {
                expected.push('\n');
            }
            if run == 0 {
                assert!(matches!(&v, Value::Str(Str::Static(_))), "pad {pad}");
            } else {
                assert!(
                    matches!(&v, Value::Str(Str::Dynamic(_))),
                    "pad {pad} run {run}"
                );
            }
            assert_eq!(v.as_str(), Some(expected.as_str()), "pad {pad} run {run}");
        }
    }
}

#[test]
fn simd_boundary_token_runs() {
    let long_number = "1".repeat(70);
    let expected_number: f64 = long_number.parse().unwrap();
    let overflow_number = "1".repeat(310);
    let invalid_token = "x".repeat(70);
    for pad in 0..=200_usize {
        let ws = " ".repeat(pad);
        let src = format!("{ws}true");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert_eq!(v, Value::Bool(true), "pad {pad}");
        let src = format!("{ws}false");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert_eq!(v, Value::Bool(false), "pad {pad}");
        let src = format!("{ws}null");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert_eq!(v, Value::Null, "pad {pad}");

        let src = format!("{ws}123.5e+1");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(
            matches!(v, Value::F64(f) if f.to_bits() == 1235.0_f64.to_bits()),
            "pad {pad}: {v:?}"
        );

        let src = format!("{ws}{long_number}");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(
            matches!(v, Value::F64(f) if f.to_bits() == expected_number.to_bits()),
            "pad {pad}: {v:?}"
        );

        let src = format!("{ws}{invalid_token}");
        let e = from_str(&src).unwrap_err();
        assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "pad {pad}: {e:?}");
        assert_eq!(e.offset(), pad, "pad {pad}");

        let src = format!("{ws}{overflow_number}");
        let e = from_str(&src).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::InvalidNumber, "pad {pad}");
        assert_eq!(e.offset(), pad, "pad {pad}");
    }
}

#[test]
fn simd_boundary_non_ascii_and_illegal_offsets() {
    for pad in 0..=200_usize {
        let ws = " ".repeat(pad);
        for bad in ['\u{00e9}', '\u{7f}', '\u{1f}', '\u{feff}', '\u{00a0}'] {
            let src = format!("{ws}{bad}");
            let e = from_str(&src).unwrap_err();
            assert!(
                matches!(e.kind(), ErrorKind::Syntax(_)),
                "pad {pad} {bad:?}: {e:?}"
            );
            assert_eq!(e.offset(), pad, "pad {pad} {bad:?}");
            assert_eq!(e.line(), 1, "pad {pad} {bad:?}");
            assert_eq!(e.column(), pad + 1, "pad {pad} {bad:?}");
        }

        let prefix = "x".repeat(pad);
        let src = format!("\"{prefix}\u{00e9}\u{65e5}\u{672c}\u{1f600}\"");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(matches!(&v, Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(
            v.as_str(),
            Some(format!("{prefix}\u{00e9}\u{65e5}\u{672c}\u{1f600}").as_str())
        );
    }
}

#[test]
fn long_strings_keys_and_numbers() {
    let long = "ab".repeat(5000);
    let src = format!("\"{long}\"");
    let v = from_str(&src).unwrap();
    assert!(matches!(&v, Value::Str(Str::Static(_))));
    assert_eq!(v.as_str(), Some(long.as_str()));

    let key = "k".repeat(2048);
    let escaped = format!("\\u006b{}", "k".repeat(2047));
    let src = format!("{{\"{key}\":1,\"{escaped}\":2,\"other\":3}}");
    let v = from_str(&src).unwrap();
    let map = v.as_object().unwrap();
    assert_eq!(map.len(), 2);
    let keys: Vec<&str> = map.keys().map(Str::as_str).collect();
    assert_eq!(keys, [key.as_str(), "other"]);
    assert_eq!(map.get_index(0).unwrap().1, &Value::U64(2));
    assert_eq!(map.get_index(1).unwrap().1, &Value::U64(3));
    assert!(matches!(map.keys().next().unwrap(), Str::Static(_)));
}

#[test]
fn huge_digit_counts_and_exponent_bounds() {
    let huge = format!("[{}]", "9".repeat(100_000));
    let e = from_str(&huge).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!((e.offset(), e.line(), e.column()), (1, 1, 2));

    let tiny = format!("0.{}1", "0".repeat(100_000));
    assert!(matches!(from_str(&tiny).unwrap(), Value::F64(f) if f.to_bits() == 0));
    let neg_tiny = format!("-0.{}1", "0".repeat(100_000));
    assert!(
        matches!(from_str(&neg_tiny).unwrap(), Value::F64(f) if f.to_bits() == (-0.0_f64).to_bits())
    );

    for n in [63, 64, 65, 127, 128, 129, 2048] {
        let e = from_str(&format!("1e{}", "9".repeat(n))).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::InvalidNumber, "exp len {n}");
        assert_eq!(e.offset(), 0, "exp len {n}");
        assert!(
            matches!(
                from_str(&format!("1e-{}", "9".repeat(n))).unwrap(),
                Value::F64(f) if f.to_bits() == 0
            ),
            "neg exp len {n}"
        );
        assert!(
            matches!(
                from_str(&format!("0e{}", "9".repeat(n))).unwrap(),
                Value::F64(f) if f.to_bits() == 0
            ),
            "zero mantissa len {n}"
        );
    }

    for src in ["-0e0", "-0E+0", "-0.0E-0", "-0.000e+0"] {
        let v = from_str(src).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        assert!(
            matches!(v, Value::F64(f) if f.to_bits() == (-0.0_f64).to_bits()),
            "{src}: {v:?}"
        );
    }

    let v = from_str("1.7976931348623158e308").unwrap();
    assert!(matches!(v, Value::F64(f) if f.to_bits() == f64::MAX.to_bits()));
    let e = from_str("1.7976931348623159e308").unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!(e.offset(), 0);

    let e = err("[\r\n  1e309\r\n]");
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!((e.offset(), e.line(), e.column()), (5, 2, 3));
}

#[test]
fn mixed_containers_at_max_depth_boundary() {
    let half = MAX_DEPTH / 2;
    let open = "[{\"k\":".repeat(half);
    let close = "}]".repeat(half);
    let src = format!("{open}0{close}");
    let v = from_str(&src).unwrap();
    let mut node = &v;
    for level in 0..half {
        let arr = node
            .as_array()
            .unwrap_or_else(|| panic!("level {level} not array"));
        assert_eq!(arr.len(), 1);
        node = &arr[0];
        let obj = node
            .as_object()
            .unwrap_or_else(|| panic!("level {level} not object"));
        assert_eq!(obj.len(), 1);
        node = obj.get("k").unwrap();
    }
    assert_eq!(node, &Value::U64(0));

    let too_deep = format!("{open}[0]{close}");
    let e = from_str(&too_deep).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), open.len());

    let obj_open = "{\"k\":[".repeat(half);
    let obj_close = "]}".repeat(half);
    let src = format!("{obj_open}0{obj_close}");
    let v = from_str(&src).unwrap();
    let mut node = &v;
    for level in 0..half {
        let obj = node
            .as_object()
            .unwrap_or_else(|| panic!("level {level} not object"));
        node = obj.get("k").unwrap();
        let arr = node
            .as_array()
            .unwrap_or_else(|| panic!("level {level} not array"));
        assert_eq!(arr.len(), 1);
        node = &arr[0];
    }
    assert_eq!(node, &Value::U64(0));

    let too_deep = format!("{obj_open}{{0}}{obj_close}");
    let e = from_str(&too_deep).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), obj_open.len());
}

#[test]
fn duplicate_keys_in_nested_objects() {
    let src = "{\n\"outer\": {\"a\": 1, \"b\": 2, \"a\": 3, \"\\u0062\": 4},\n\"list\": [{\"x\": \
               1, \"y\": 2, \"x\": 3}, {\"x\": 4, \"x\": 5}],\n\"nested\": {\"inner\": {\"z\": 1, \
               \"z\": 2, \"w\": 3, \"\\u007a\": 4}}\n}";
    let v = from_str(src).unwrap();
    let outer = v["outer"].as_object().unwrap();
    assert_eq!(outer.len(), 2);
    let keys: Vec<&str> = outer.keys().map(Str::as_str).collect();
    assert_eq!(keys, ["a", "b"]);
    assert_eq!(outer.get("a"), Some(&Value::U64(3)));
    assert_eq!(outer.get("b"), Some(&Value::U64(4)));

    let list = v["list"].as_array().unwrap();
    let first = list[0].as_object().unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first.keys().map(Str::as_str).collect::<Vec<_>>(), [
        "x", "y"
    ]);
    assert_eq!(first.get("x"), Some(&Value::U64(3)));
    assert_eq!(first.get("y"), Some(&Value::U64(2)));
    let second = list[1].as_object().unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second.get("x"), Some(&Value::U64(5)));

    let inner = v["nested"]["inner"].as_object().unwrap();
    assert_eq!(inner.len(), 2);
    assert_eq!(inner.keys().map(Str::as_str).collect::<Vec<_>>(), [
        "z", "w"
    ]);
    assert_eq!(inner.get("z"), Some(&Value::U64(4)));
    assert_eq!(inner.get("w"), Some(&Value::U64(3)));

    let v = from_str(r#"{"a": {"x": 1}, "b": 2, "a": {"y": 3}}"#).unwrap();
    let map = v.as_object().unwrap();
    assert_eq!(map.keys().map(Str::as_str).collect::<Vec<_>>(), ["a", "b"]);
    let a = v["a"].as_object().unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(a.get("x"), None);
    assert_eq!(a.get("y"), Some(&Value::U64(3)));

    let v = from_str(r#"{"n":{"m":1,"\u006d":2,"q":3}}"#).unwrap();
    let inner = v["n"].as_object().unwrap();
    assert_eq!(inner.keys().map(Str::as_str).collect::<Vec<_>>(), [
        "m", "q"
    ]);
    assert_eq!(inner.get("m"), Some(&Value::U64(2)));
    assert_eq!(inner.get("q"), Some(&Value::U64(3)));
}

#[test]
fn error_locations_with_crlf_multibyte_and_bare_cr() {
    let e = err("{\n  \"é\": 1,\n  \"b\": }");
    assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{e:?}");
    assert_eq!((e.offset(), e.line(), e.column()), (20, 3, 8));

    let e = err("{\r\n  \"é\": 1,\r\n  \"b\": }\r\n}");
    assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{e:?}");
    assert_eq!((e.offset(), e.line(), e.column()), (22, 3, 8));

    let e = err("{\"é\": }");
    assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{e:?}");
    assert_eq!((e.offset(), e.line(), e.column()), (7, 1, 8));

    let e = err("{\r  \"a\": }");
    assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{e:?}");
    assert_eq!((e.offset(), e.line(), e.column()), (9, 1, 10));

    let e = err("\"é\" x");
    assert_eq!(e.kind(), &ErrorKind::TrailingCharacters);
    assert_eq!((e.offset(), e.line(), e.column()), (5, 1, 6));

    let e = err("[\n  \"é\",\n  1e309\n]");
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!((e.offset(), e.line(), e.column()), (12, 3, 3));
}

#[test]
fn from_slice_invalid_utf8_positions_and_precedence() {
    for pad in 0..=200_usize {
        let mut bytes = vec![b'"'];
        bytes.resize(1 + pad, b'a');
        bytes.extend_from_slice(&[0xff, b'"']);
        let e = from_slice(&bytes).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::InvalidUtf8, "pad {pad}");
        assert_eq!(e.offset(), pad + 1, "pad {pad}");
        assert_eq!(e.line(), 1, "pad {pad}");
        assert_eq!(e.column(), pad + 2, "pad {pad}");

        let mut bytes = vec![b'"'];
        bytes.resize(1 + pad, b'b');
        bytes.extend_from_slice(&[0xe2, 0x82, b'"']);
        let e = from_slice(&bytes).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::InvalidUtf8, "pad {pad}");
        assert_eq!(e.offset(), pad + 1, "pad {pad}");
        assert_eq!(e.line(), 1, "pad {pad}");
        assert_eq!(e.column(), pad + 2, "pad {pad}");
    }

    let bytes = b"[\r\n  \"\xc3\xa9\"\xff]";
    let e = from_slice(bytes).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidUtf8);
    assert_eq!((e.offset(), e.line(), e.column()), (9, 2, 7));

    let e = from_slice(b"} \xff").unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidUtf8);
    assert_eq!((e.offset(), e.line(), e.column()), (2, 1, 3));

    let e = from_slice(b"[1, \xff").unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidUtf8);
    assert_eq!((e.offset(), e.line(), e.column()), (4, 1, 5));

    let mut bytes = vec![b'"'];
    bytes.resize(65, b'a');
    bytes.push(0xc3);
    let e = from_slice(&bytes).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidUtf8);
    assert_eq!((e.offset(), e.line(), e.column()), (65, 1, 66));

    let e = from_slice(b"\xef\xbb\xbf1").unwrap_err();
    assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{e:?}");
    assert_eq!((e.offset(), e.line(), e.column()), (0, 1, 1));

    let value = from_slice(b"\"\xef\xbb\xbf\"").unwrap();
    assert_eq!(value.as_str(), Some("\u{feff}"));

    let bytes = "\"é中\"".as_bytes();
    match from_slice(bytes).unwrap() {
        Value::Str(Str::Static(s)) => {
            assert_eq!(s, "é中");
            assert!(s.as_ptr() >= bytes.as_ptr());
            assert!(s.as_ptr() <= bytes.as_ptr().wrapping_add(bytes.len()));
        },
        other => panic!("expected borrowed string, got {other:?}"),
    }
}

#[test]
fn invalid_escapes_and_controls_across_scan_boundaries() {
    for pad in 0..=200_usize {
        let prefix = "x".repeat(pad);
        for (tail, kind) in [
            (r"\q", ErrorKind::InvalidEscape),
            (r"\u12", ErrorKind::InvalidUnicodeEscape),
            (r"\uD800", ErrorKind::InvalidUnicodeEscape),
        ] {
            let src = format!("\"{prefix}{tail}\"");
            let e = from_str(&src).unwrap_err();
            assert_eq!(e.kind(), &kind, "pad {pad} tail {tail}");
            assert_eq!(e.offset(), pad + 1, "pad {pad} tail {tail}");
            assert_eq!(e.line(), 1, "pad {pad} tail {tail}");
            assert_eq!(e.column(), pad + 2, "pad {pad} tail {tail}");
        }

        let src = format!("\"{prefix}\x01\"");
        let e = from_str(&src).unwrap_err();
        assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "pad {pad}: {e:?}");
        assert_eq!(e.offset(), pad + 1, "pad {pad}");
        assert_eq!(e.line(), 1, "pad {pad}");
        assert_eq!(e.column(), pad + 2, "pad {pad}");
    }

    for byte in 0_u8..0x20 {
        let mut src = String::from("\"a");
        src.push(char::from(byte));
        src.push_str("b\"");
        let e = err(&src);
        assert!(
            matches!(e.kind(), ErrorKind::Syntax(_)),
            "byte {byte:#04x}: {e:?}"
        );
        assert_eq!(e.offset(), 2, "byte {byte:#04x}");
        assert_eq!((e.line(), e.column()), (1, 3), "byte {byte:#04x}");
    }

    let e = err("\"a\\\nb\"");
    assert_eq!(e.kind(), &ErrorKind::InvalidEscape);
    assert_eq!((e.offset(), e.line(), e.column()), (2, 1, 3));

    for pad in [0, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 200] {
        let src = format!("\"{}a\\", "x".repeat(pad));
        let e = err(&src);
        assert_eq!(e.kind(), &ErrorKind::UnterminatedString, "pad {pad}");
        assert_eq!(e.offset(), 0, "pad {pad}");
    }
}

#[test]
fn valid_escapes_and_surrogates_across_block_boundaries() {
    for pad in 0..=100_usize {
        let prefix = "x".repeat(pad);
        let src = format!("\"{prefix}\\uD83D\\uDE00\\u0041\\\"\\\\\"");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(matches!(&v, Value::Str(Str::Dynamic(_))), "pad {pad}");
        assert_eq!(
            v.as_str(),
            Some(format!("{prefix}\u{1f600}A\"\\").as_str()),
            "pad {pad}"
        );

        let src = format!("\"{prefix}\\/\"");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(matches!(&v, Value::Str(Str::Dynamic(_))), "pad {pad}");
        assert_eq!(v.as_str(), Some(format!("{prefix}/").as_str()), "pad {pad}");
    }
    assert_eq!(
        from_str(r#""\u000b\u000c""#).unwrap().as_str(),
        Some("\u{000b}\u{000c}")
    );
}

#[test]
fn strict_rejections_nested_locations() {
    for token in [
        "+1",
        ".5",
        "1.",
        "01",
        "-01",
        "1e",
        "1e+",
        "0x10",
        "-Infinity",
        "-NaN",
    ] {
        let src = format!("[\n  {token}\n]");
        let e = err(&src);
        assert_eq!(e.kind(), &ErrorKind::InvalidNumber, "{token}: {e:?}");
        assert_eq!((e.offset(), e.line(), e.column()), (4, 2, 3), "{token}");
    }

    for token in [
        "Infinity",
        "NaN",
        "truex",
        "falsey",
        "nullx",
        "nul",
        "tru",
        "True",
        "undefined",
    ] {
        let src = format!("[\n  {token}\n]");
        let e = err(&src);
        assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{token}: {e:?}");
        assert_eq!((e.offset(), e.line(), e.column()), (4, 2, 3), "{token}");
    }
}

#[test]
fn strict_json_extensions_rejected_with_locations() {
    for (src, offset, line, column) in [
        ("// comment\n1", 0, 1, 1),
        ("/* c */ 1", 0, 1, 1),
        ("[\n  // c\n  1\n]", 4, 2, 3),
        ("{\n  'a': 1\n}", 4, 2, 3),
        ("['a']", 1, 1, 2),
        ("{\n  a: 1\n}", 4, 2, 3),
        ("[\n  1,\n]", 7, 3, 1),
        ("{\n  \"a\": 1,\n}", 12, 3, 1),
        ("\n  x", 3, 2, 3),
    ] {
        let e = err(src);
        assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{src:?}: {e:?}");
        assert_eq!(
            (e.offset(), e.line(), e.column()),
            (offset, line, column),
            "{src:?}"
        );
    }

    for (src, offset, line, column) in [
        ("1\nx", 2, 2, 1),
        ("true\nfalse", 5, 2, 1),
        ("{} []", 3, 1, 4),
        ("\"é\" x", 5, 1, 6),
    ] {
        let e = err(src);
        assert_eq!(e.kind(), &ErrorKind::TrailingCharacters, "{src:?}");
        assert_eq!(
            (e.offset(), e.line(), e.column()),
            (offset, line, column),
            "{src:?}"
        );
    }
}

#[test]
fn strict_encoding_and_whitespace_bytes_rejected() {
    for (bytes, offset, line, column) in [
        (b"\xef\xbb\xbf1".as_slice(), 0, 1, 1),
        (b"1\xef\xbb\xbf".as_slice(), 1, 1, 2),
        (b"[\xc2\xa01]".as_slice(), 1, 1, 2),
        (b"[1,\xc2\xa02]".as_slice(), 3, 1, 4),
        (b"[\x0b1]".as_slice(), 1, 1, 2),
        (b"[1,\x0c2]".as_slice(), 3, 1, 4),
        (b"[1\x002]".as_slice(), 2, 1, 3),
        (b"{\"a\":\x001}".as_slice(), 5, 1, 6),
    ] {
        let e = from_slice(bytes).unwrap_err();
        assert!(
            matches!(e.kind(), ErrorKind::Syntax(_)),
            "{bytes:02x?}: {e:?}"
        );
        assert_eq!(
            (e.offset(), e.line(), e.column()),
            (offset, line, column),
            "{bytes:02x?}"
        );
    }

    let v = from_slice("\"a\u{00a0}b\"".as_bytes()).unwrap();
    assert!(matches!(&v, Value::Str(Str::Static(_))));
    assert_eq!(v.as_str(), Some("a\u{00a0}b"));
}

#[test]
fn string_storage_variants_and_insertion_order() {
    let src = String::from(r#"["plain","a\nb","\u0041","a\/b","é",""]"#);
    let v = from_str(&src).unwrap();
    let items = v.as_array().unwrap();
    assert!(matches!(&items[0], Value::Str(Str::Static(_))));
    assert_eq!(items[0].as_str(), Some("plain"));
    assert!(matches!(&items[1], Value::Str(Str::Dynamic(_))));
    assert_eq!(items[1].as_str(), Some("a\nb"));
    assert!(matches!(&items[2], Value::Str(Str::Dynamic(_))));
    assert_eq!(items[2].as_str(), Some("A"));
    assert!(matches!(&items[3], Value::Str(Str::Dynamic(_))));
    assert_eq!(items[3].as_str(), Some("a/b"));
    assert!(matches!(&items[4], Value::Str(Str::Static(_))));
    assert_eq!(items[4].as_str(), Some("é"));
    assert!(matches!(&items[5], Value::Str(Str::Static(_))));
    assert_eq!(items[5].as_str(), Some(""));
    match &items[0] {
        Value::Str(Str::Static(s)) => {
            assert!(s.as_ptr() >= src.as_ptr());
            assert!(s.as_ptr() <= src.as_ptr().wrapping_add(src.len()));
        },
        other => panic!("expected borrowed string, got {other:?}"),
    }

    let src = String::from("{\"clean\":1,\"esc\\nkey\":2,\"\\u0063lean\":3,\"tail\":4}");
    let v = from_str(&src).unwrap();
    let map = v.as_object().unwrap();
    let keys: Vec<&str> = map.keys().map(Str::as_str).collect();
    assert_eq!(keys, ["clean", "esc\nkey", "tail"]);
    assert_eq!(map.get_index(0).unwrap().1, &Value::U64(3));
    assert_eq!(map.get_index(1).unwrap().1, &Value::U64(2));
    assert_eq!(map.get_index(2).unwrap().1, &Value::U64(4));
    assert!(matches!(map.keys().next().unwrap(), Str::Static(_)));
    assert!(matches!(map.get_index(1).unwrap().0, Str::Dynamic(_)));
    assert!(matches!(map.get_index(2).unwrap().0, Str::Static(_)));
}

#[test]
fn value_take_into_owned_and_accessor_edges() {
    let owned: Value<'static> = {
        let src = String::from(r#"{"a":"plain","b":"x\ny","c":[1,2],"d":{},"e":[]}"#);
        let mut parsed = from_str(&src).unwrap();
        let mut taken = parsed.take();
        assert!(parsed.is_null());
        assert_eq!(parsed.take(), Value::Null);
        assert_eq!(taken.get("missing"), None);

        let removed = taken.get_mut("a").unwrap().take();
        assert_eq!(removed.as_str(), Some("plain"));
        assert_eq!(taken["a"], Value::Null);
        let elem = taken.get_mut("c").unwrap().get_index_mut(0).unwrap().take();
        assert_eq!(elem, Value::U64(1));
        assert_eq!(taken["c"][0], Value::Null);
        assert!(matches!(
            taken.as_object().unwrap().keys().next().unwrap(),
            Str::Static(_)
        ));
        taken.into_owned()
    };

    assert_eq!(owned.get("a"), Some(&Value::Null));
    assert!(matches!(&owned["b"], Value::Str(Str::Dynamic(_))));
    assert_eq!(owned["b"].as_str(), Some("x\ny"));
    assert_eq!(owned["c"][0], Value::Null);
    assert_eq!(owned["c"][1], Value::U64(2));
    assert_eq!(owned["d"], Value::Object(Map::new()));
    assert_eq!(owned["e"], Value::Array(Vec::new()));
    for key in owned.as_object().unwrap().keys() {
        assert!(matches!(key, Str::Dynamic(_)), "{key:?}");
    }

    let mut scalar = Value::Bool(true);
    assert!(scalar.get("x").is_none());
    assert!(scalar.get_mut("x").is_none());
    assert!(scalar.get_index(0).is_none());
    assert!(scalar.get_index_mut(0).is_none());
    assert!(scalar.as_array_mut().is_none());
    assert!(scalar.as_object_mut().is_none());
    assert_eq!(scalar.as_str(), None);
    assert_eq!(scalar.as_i64(), None);
    assert_eq!(scalar.as_u64(), None);
    assert_eq!(scalar.as_f64(), None);
    let taken = scalar.take();
    assert_eq!(taken, Value::Bool(true));
    assert_eq!(scalar, Value::Null);
}

#[test]
fn unterminated_and_truncated_documents_at_block_boundaries() {
    for pad in 0..=200_usize {
        let ws = " ".repeat(pad);
        let e = from_str(&format!("{ws}\"open")).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::UnterminatedString, "pad {pad}");
        assert_eq!(e.offset(), pad, "pad {pad}");
        assert_eq!(e.line(), 1, "pad {pad}");
        assert_eq!(e.column(), pad + 1, "pad {pad}");

        let src = format!("{ws}[1, 2");
        let e = from_str(&src).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::UnexpectedEof, "pad {pad}");
        assert_eq!(e.offset(), src.len(), "pad {pad}");
        assert_eq!(e.line(), 1, "pad {pad}");
        assert_eq!(e.column(), src.len() + 1, "pad {pad}");
    }

    let src = "{\n  \"a\": [1,\n";
    let e = err(src);
    assert_eq!(e.kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(e.offset(), src.len());
    assert_eq!(e.line(), 3);
    assert_eq!(e.column(), 1);
}

#[test]
fn interleaved_clean_and_dirty_spans_across_blocks() {
    for pad in [
        0_usize, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129,
    ] {
        let a = format!("A{}", "a".repeat(pad));
        let b = format!("B{}", "b".repeat(pad));
        let c = format!("C{}", "c".repeat(pad));
        let dirty_key_n = format!("{b}\\n");
        let dirty_key_t = format!("{b}\\t");
        let dirty_value_1 = format!("{b}\\n\\u0041\\uD83D\\uDE00\\\\");
        let dirty_value_2 = format!("{c}\\r\\t");
        let src = format!(
            r#"{{"{a}":"{a}","{dirty_key_n}":"{dirty_value_1}","{c}":"{c}","{b}":"{b}","{dirty_key_t}":"{dirty_value_2}"}}"#
        );
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        let map = v.as_object().unwrap();
        assert_eq!(map.len(), 5, "pad {pad}");
        let expected_key_n = format!("{b}\n");
        let expected_key_t = format!("{b}\t");
        let expected_keys = [
            a.as_str(),
            expected_key_n.as_str(),
            c.as_str(),
            b.as_str(),
            expected_key_t.as_str(),
        ];
        for (i, key) in expected_keys.iter().enumerate() {
            assert_eq!(
                map.get_index(i).unwrap().0.as_str(),
                *key,
                "pad {pad} key {i}"
            );
        }
        assert!(matches!(map.get_index(0).unwrap().0, Str::Static(_)));
        assert!(matches!(map.get_index(1).unwrap().0, Str::Dynamic(_)));
        assert!(matches!(map.get_index(2).unwrap().0, Str::Static(_)));
        assert!(matches!(map.get_index(3).unwrap().0, Str::Static(_)));
        assert!(matches!(map.get_index(4).unwrap().0, Str::Dynamic(_)));
        let expected_value_1 = format!("{b}\nA\u{1f600}\\");
        let expected_value_2 = format!("{c}\r\t");
        assert_eq!(map.get_index(0).unwrap().1.as_str(), Some(a.as_str()));
        assert_eq!(
            map.get_index(1).unwrap().1.as_str(),
            Some(expected_value_1.as_str()),
            "pad {pad}"
        );
        assert_eq!(map.get_index(2).unwrap().1.as_str(), Some(c.as_str()));
        assert_eq!(map.get_index(3).unwrap().1.as_str(), Some(b.as_str()));
        assert_eq!(
            map.get_index(4).unwrap().1.as_str(),
            Some(expected_value_2.as_str()),
            "pad {pad}"
        );
        assert!(matches!(
            map.get_index(1).unwrap().1,
            Value::Str(Str::Dynamic(_))
        ));
        assert!(matches!(
            map.get_index(4).unwrap().1,
            Value::Str(Str::Dynamic(_))
        ));
    }
}

#[test]
fn empty_containers_and_direct_comma_transitions_preserve_structure_and_errors() {
    let v = from_str(r#"[{},[],{"a":{}},[[]],{"b":[]},true]"#).unwrap();
    let items = v.as_array().unwrap();
    assert_eq!(items.len(), 6);
    assert_eq!(items[0].as_object().unwrap().len(), 0);
    assert_eq!(items[1].as_array().unwrap(), []);
    assert_eq!(items[2]["a"].as_object().unwrap().len(), 0);
    assert_eq!(items[3][0].as_array().unwrap(), []);
    assert_eq!(items[4]["b"].as_array().unwrap(), []);
    assert_eq!(items[5], Value::Bool(true));

    for (src, message, offset) in [
        (r"[{},]", "expected value", 4),
        (r"[{} 1]", "expected ',' or ']'", 4),
        (r"[[],,]", "expected value", 4),
        (r#"{"a": {},}"#, "expected string key", 9),
        (r#"{"a": [], "b": 1,}"#, "expected string key", 17),
        (r#"{"a": {} x}"#, "expected ',' or '}'", 9),
        (r#"{"a": {} 1}"#, "expected ',' or '}'", 9),
    ] {
        let e = from_str(src).unwrap_err();
        match e.kind() {
            ErrorKind::Syntax(actual) => assert_eq!(&**actual, message, "{src}"),
            other => panic!("{src}: expected syntax error, got {other:?}"),
        }
        assert_eq!(e.offset(), offset, "{src}");
    }
    assert_eq!(
        from_str("{} x").unwrap_err().kind(),
        &ErrorKind::TrailingCharacters
    );
    assert_eq!(from_str("{} x").unwrap_err().offset(), 3);
    assert_eq!(
        from_str("[] x").unwrap_err().kind(),
        &ErrorKind::TrailingCharacters
    );
    assert_eq!(from_str("[] x").unwrap_err().offset(), 3);
}
