//! Regression coverage for stage-2 fast paths, string span handling, and
//! container growth boundaries.

use std::fmt::Write as _;

use solitary_json::{ErrorKind, MAX_DEPTH, Str, Value, from_str};

fn expect_syntax(src: &str, message: &str, offset: usize, line: usize, column: usize) {
    let e = from_str(src).unwrap_err();
    match e.kind() {
        ErrorKind::Syntax(actual) => assert_eq!(&**actual, message, "{src:?}"),
        other => panic!("{src:?}: expected syntax error, got {other:?}"),
    }
    assert_eq!(
        (e.offset(), e.line(), e.column()),
        (offset, line, column),
        "{src:?}"
    );
}

#[test]
fn empty_container_fast_paths_preserve_errors_and_locations() {
    for (src, message, offset, line, column) in [
        ("[{} :]", "unexpected ':'", 4, 1, 5),
        (r#"{"a": {} : 1}"#, "expected ',' or '}'", 9, 1, 10),
        ("[[}]]", "unexpected '}'", 2, 1, 3),
        ("[{},,]", "expected value", 4, 1, 5),
        (r#"{"a": [],,}"#, "expected string key", 9, 1, 10),
        (r#"{"a": {},"b":}"#, "expected value", 13, 1, 14),
        (
            "{\n  \"a\": [],\n  \"b\": {}\n  \"c\": 1\n}",
            "expected ',' or '}'",
            25,
            4,
            3,
        ),
    ] {
        expect_syntax(src, message, offset, line, column);
    }

    for (src, offset) in [("[] x", 3), ("{} x", 3), ("[]]", 2), ("{}\n]", 3)] {
        let e = from_str(src).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::TrailingCharacters, "{src:?}");
        assert_eq!(e.offset(), offset, "{src:?}");
    }

    // An empty container still counts as a container at the depth limit.
    let accepted = format!(
        "{}[]{}",
        "[".repeat(MAX_DEPTH - 1),
        "]".repeat(MAX_DEPTH - 1)
    );
    assert!(from_str(&accepted).is_ok());
    let deep = format!("{}[]{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    let e = from_str(&deep).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), MAX_DEPTH);

    let open = "{\"k\":".repeat(MAX_DEPTH - 1);
    let accepted_object = format!("{open}{{}}{}", "}".repeat(MAX_DEPTH - 1));
    assert!(from_str(&accepted_object).is_ok());
    let deep_open = "{\"k\":".repeat(MAX_DEPTH);
    let deep_object = format!("{deep_open}{{}}{}", "}".repeat(MAX_DEPTH));
    let e = from_str(&deep_object).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), deep_open.len());
}

#[test]
fn dirty_span_bytes_are_validated_and_decoded_across_word_boundaries() {
    for pad in [
        0_usize, 1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 23, 24, 31, 32, 33, 63, 64, 65,
    ] {
        let prefix = "x".repeat(pad);
        let src = format!(
            "\"{prefix}\\n{prefix}\\\"{prefix}\\\\{prefix}\\u0041\\u00e9\\uD83D\\uDE00{prefix}\""
        );
        let expected = format!("{prefix}\n{prefix}\"{prefix}\\{prefix}Aé\u{1f600}{prefix}");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(matches!(&v, Value::Str(Str::Dynamic(_))), "pad {pad}");
        assert_eq!(v.as_str(), Some(expected.as_str()), "pad {pad}");

        let src = format!("\"{prefix}é中\\n{prefix}😀\"");
        let expected = format!("{prefix}é中\n{prefix}😀");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert_eq!(v.as_str(), Some(expected.as_str()), "pad {pad}");

        let clean_src = format!("\"{prefix}é中😀{prefix}\"");
        let clean_expected = format!("{prefix}é中😀{prefix}");
        let v = from_str(&clean_src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(matches!(&v, Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(v.as_str(), Some(clean_expected.as_str()), "pad {pad}");

        let src = format!("\"{prefix}\\\"\\\\\"");
        let expected = format!("{prefix}\"\\");
        let v = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert_eq!(v.as_str(), Some(expected.as_str()), "pad {pad}");

        let control_at = pad + 1;
        let src = format!("\"{prefix}\x1f{prefix}\"");
        expect_syntax(
            &src,
            "control character in string",
            control_at,
            1,
            control_at + 1,
        );

        for (tail, kind) in [
            (r"\q", ErrorKind::InvalidEscape),
            (r"\u12", ErrorKind::InvalidUnicodeEscape),
            (r"\uDC00", ErrorKind::InvalidUnicodeEscape),
            (r"\uD83D\u0041", ErrorKind::InvalidUnicodeEscape),
        ] {
            let src = format!("\"{prefix}{tail}{prefix}\"");
            let e = from_str(&src).unwrap_err();
            assert_eq!(e.kind(), &kind, "pad {pad} tail {tail}");
            assert_eq!(e.offset(), control_at, "pad {pad} tail {tail}");
            assert_eq!((e.line(), e.column()), (1, control_at + 1));
        }
    }
}

#[test]
fn growth_boundaries_preserve_order_and_duplicate_semantics() {
    for len in [
        0_usize, 1, 2, 3, 4, 5, 8, 9, 10, 11, 39, 40, 41, 55, 56, 57, 71, 72, 73, 127, 128, 129,
        895, 896, 897,
    ] {
        let mut src = String::from("{");
        for i in 0..len {
            if i != 0 {
                src.push(',');
            }
            let _ = write!(src, "\"k{i}\":{i}");
        }
        if len != 0 {
            // Escaped duplicate key: last value wins at the first position.
            src.push_str(",\"\\u006b0\":1000000");
        }
        src.push('}');
        let v = from_str(&src).unwrap_or_else(|e| panic!("len {len}: {e:?}"));
        let map = v.as_object().unwrap();
        assert_eq!(map.len(), len, "len {len}");
        for i in 0..len {
            let (key, value) = map.get_index(i).unwrap();
            assert_eq!(key.as_str(), format!("k{i}"), "len {len} index {i}");
            let expected = if i == 0 {
                Value::U64(1_000_000)
            } else {
                Value::U64(u64::try_from(i).unwrap())
            };
            assert_eq!(*value, expected, "len {len} index {i}");
        }

        let mut array_src = String::from("[");
        for i in 0..len {
            if i != 0 {
                array_src.push(',');
            }
            let _ = write!(array_src, "[{i},{}]", i % 7);
        }
        array_src.push(']');
        let v = from_str(&array_src).unwrap_or_else(|e| panic!("array len {len}: {e:?}"));
        let items = v.as_array().unwrap();
        assert_eq!(items.len(), len, "array len {len}");
        for (i, item) in items.iter().enumerate() {
            let nested = item.as_array().unwrap();
            assert_eq!(nested.len(), 2);
            assert_eq!(nested[0], Value::U64(u64::try_from(i).unwrap()));
            assert_eq!(nested[1], Value::U64(u64::try_from(i % 7).unwrap()));
        }
    }

    // Arrays whose first element is a container take the array-of-arrays
    // growth branch; later scalar elements still round-trip in order.
    let v = from_str("[[],1,2,3,4,5]").unwrap();
    let items = v.as_array().unwrap();
    assert_eq!(items.len(), 6);
    assert_eq!(items[0].as_array().unwrap(), &[]);
    for (i, item) in items.iter().enumerate().skip(1) {
        assert_eq!(*item, Value::U64(u64::try_from(i).unwrap()));
    }
}

#[test]
fn scalar_array_runs_preserve_values_and_error_precedence() {
    let src = r#"[1, -2.5, "a\nb", true, false, null, "clean", 3e2]"#;
    let v = from_str(src).unwrap();
    let items = v.as_array().unwrap();
    assert_eq!(items.len(), 8);
    assert_eq!(items[0], Value::U64(1));
    assert!(matches!(items[1], Value::F64(f) if f.to_bits() == (-2.5_f64).to_bits()));
    assert!(matches!(&items[2], Value::Str(Str::Dynamic(_))));
    assert_eq!(items[2].as_str(), Some("a\nb"));
    assert_eq!(items[3], Value::Bool(true));
    assert_eq!(items[4], Value::Bool(false));
    assert_eq!(items[5], Value::Null);
    assert_eq!(items[6].as_str(), Some("clean"));
    assert!(matches!(items[7], Value::F64(f) if f.to_bits() == 300.0_f64.to_bits()));

    for (src, message, offset, line, column) in [
        ("[1,2,3,]", "expected value", 7, 1, 8),
        ("[1,2 3]", "expected ',' or ']'", 5, 1, 6),
        ("[1,2}", "expected ',' or ']'", 4, 1, 5),
        (r#"["a", true, null, 1.5,]"#, "expected value", 22, 1, 23),
        (r#"["a" "b"]"#, "expected ',' or ']'", 5, 1, 6),
        ("[1,2,3,\n]", "expected value", 8, 2, 1),
    ] {
        expect_syntax(src, message, offset, line, column);
    }
    for (src, offset) in [("[1,2", 4), ("[1, true", 8)] {
        let e = from_str(src).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::UnexpectedEof, "{src:?}");
        assert_eq!(e.offset(), offset, "{src:?}");
    }
    let e = from_str("[1,2] 3").unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::TrailingCharacters);
    assert_eq!((e.offset(), e.line(), e.column()), (6, 1, 7));
    let e = from_str(r#"[1, "x\q"]"#).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidEscape);
    assert_eq!((e.offset(), e.line(), e.column()), (6, 1, 7));
}

#[test]
fn object_member_runs_and_inline_close_preserve_errors() {
    let src = r#"{"a":1,"b":"x\n","c":[2,3],"d":{"e":4},"f":{},"g":[]}"#;
    let v = from_str(src).unwrap();
    let map = v.as_object().unwrap();
    assert_eq!(map.keys().map(Str::as_str).collect::<Vec<_>>(), [
        "a", "b", "c", "d", "f", "g"
    ]);
    assert_eq!(map.get("a"), Some(&Value::U64(1)));
    assert_eq!(map.get("b").and_then(Value::as_str), Some("x\n"));
    assert_eq!(map["c"], Value::Array(vec![Value::U64(2), Value::U64(3)]));
    assert_eq!(map["d"]["e"], Value::U64(4));
    assert_eq!(map["f"], Value::Object(solitary_json::Map::new()));
    assert_eq!(map["g"], Value::Array(Vec::new()));

    for (src, message, offset, line, column) in [
        (r#"{"a":1 "b":2}"#, "expected ',' or '}'", 7, 1, 8),
        (r#"{"a":1,}"#, "expected string key", 7, 1, 8),
        (r#"{"a":{"b":1,},"c":2}"#, "expected string key", 12, 1, 13),
        (r#"{"a":[1,2] "b":3}"#, "expected ',' or '}'", 11, 1, 12),
        (r#"{"a":[] x}"#, "expected ',' or '}'", 8, 1, 9),
        (r#"{"a":1,"b":}"#, "expected value", 11, 1, 12),
        (r#"{"a":1,"b":"x",}"#, "expected string key", 15, 1, 16),
        (r#"{"a":1,,}"#, "expected string key", 7, 1, 8),
    ] {
        expect_syntax(src, message, offset, line, column);
    }
    for src in [r#"{"a":1"#, r#"{"a":"#, r#"{"a":{"b":1}"#] {
        let e = from_str(src).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::UnexpectedEof, "{src:?}");
        assert_eq!(e.offset(), src.len(), "{src:?}");
    }
    let e = from_str(r#"{"a":1} x"#).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::TrailingCharacters);
    assert_eq!((e.offset(), e.line(), e.column()), (8, 1, 9));
}

#[test]
fn mixed_member_runs_preserve_spans_order_and_spill_growth() {
    let mut src = String::from("{");
    for i in 0..48_usize {
        if i != 0 {
            src.push(',');
        }
        let key = match i % 7 {
            1 => format!("\"\\u006b{i}\""),
            _ => format!("\"k{i}\""),
        };
        let value = match i % 7 {
            0 => format!("[{{\"n\":{i}}},[ ]]"),
            2 => format!("\"x\\n{i}\""),
            3 => String::from("{ }"),
            4 => String::from("[ ]"),
            5 => format!("\"s{i}\""),
            _ => i.to_string(),
        };
        let _ = write!(src, "{key} : {value}");
    }
    src.push_str(",\"\\u006b0\":999}");
    let v = from_str(&src).unwrap_or_else(|e| panic!("{e:?}"));
    let map = v.as_object().unwrap();
    assert_eq!(map.len(), 48);
    assert_eq!(map.get_index(0).unwrap().0.as_str(), "k0");
    assert_eq!(*map.get_index(0).unwrap().1, Value::U64(999));
    for i in 0..48_usize {
        let expected_key = format!("k{i}");
        let (key, value) = map.get_index(i).unwrap();
        assert_eq!(key.as_str(), expected_key, "member {i}");
        assert_eq!(
            matches!(key, Str::Dynamic(_)),
            i % 7 == 1,
            "member {i} key storage"
        );
        match i % 7 {
            0 if i == 0 => assert_eq!(*value, Value::U64(999)),
            0 => {
                let items = value.as_array().unwrap();
                assert_eq!(items.len(), 2, "member {i}");
                assert_eq!(items[0]["n"], Value::U64(u64::try_from(i).unwrap()));
                assert_eq!(items[1].as_array().unwrap(), []);
            },
            2 => {
                let expected = format!("x\n{i}");
                assert!(matches!(value, Value::Str(Str::Dynamic(_))));
                assert_eq!(value.as_str(), Some(expected.as_str()));
            },
            3 => assert_eq!(value.as_object().unwrap().len(), 0),
            4 => assert_eq!(value.as_array().unwrap(), []),
            5 => {
                let expected = format!("s{i}");
                assert!(matches!(value, Value::Str(Str::Static(_))));
                assert_eq!(value.as_str(), Some(expected.as_str()));
            },
            1 | 6 => assert_eq!(*value, Value::U64(u64::try_from(i).unwrap())),
            _ => unreachable!("residue is in 0..7"),
        }
    }
}

#[test]
fn direct_run_structural_errors_precede_malformed_tokens() {
    for (src, message, offset) in [
        (r#"["ok" "a\q"]"#, "expected ',' or ']'", 6),
        (r#"[1,2,3 "x\q"]"#, "expected ',' or ']'", 7),
        ("[\"ok\" \"a\x01\"]", "expected ',' or ']'", 6),
        (r#"{"a":1, "b":"ok" "c\q":2}"#, "expected ',' or '}'", 17),
        (r#"{"a":{} "b\q":2}"#, "expected ',' or '}'", 8),
        (r#"{"a":[] "b\q":2}"#, "expected ',' or '}'", 8),
        (r#"{"a":1, "b" "c\q":2}"#, "expected ':'", 12),
    ] {
        expect_syntax(src, message, offset, 1, offset + 1);
    }
}

#[test]
fn unescape_covers_every_utf8_width_and_exact_capacity() {
    let pad = "x".repeat(40);
    let src = format!(
        "\"{pad}\\u0000\\u007f\\u0080\\u07ff\\u0800\\u4e2d\\uffff\\uD800\\uDC00\\n\\\"\\\\{pad}\""
    );
    let expected = format!("{pad}\0\u{7f}\u{80}\u{7ff}\u{800}中\u{ffff}\u{10000}\n\"\\{pad}");
    let v = from_str(&src).unwrap();
    assert!(matches!(&v, Value::Str(Str::Dynamic(_))));
    assert_eq!(v.as_str(), Some(expected.as_str()));
}

#[test]
fn flat_scalar_array_runs_preserve_values_storage_and_boundaries() {
    let src = r#"[["a\nb","clean"],[1,-2.5,true,false,null],[3e2,"\u03bb"],[0]]"#;
    let v = from_str(src).unwrap();
    let outer = v.as_array().unwrap();
    assert_eq!(outer.len(), 4);
    let first = outer[0].as_array().unwrap();
    assert_eq!(first.len(), 2);
    assert!(matches!(&first[0], Value::Str(Str::Dynamic(_))));
    assert_eq!(first[0].as_str(), Some("a\nb"));
    assert!(matches!(&first[1], Value::Str(Str::Static(_))));
    assert_eq!(first[1].as_str(), Some("clean"));
    let second = outer[1].as_array().unwrap();
    assert_eq!(second.len(), 5);
    assert_eq!(second[0], Value::U64(1));
    assert!(matches!(second[1], Value::F64(f) if f.to_bits() == (-2.5_f64).to_bits()));
    assert_eq!(second[2], Value::Bool(true));
    assert_eq!(second[3], Value::Bool(false));
    assert_eq!(second[4], Value::Null);
    let third = outer[2].as_array().unwrap();
    assert_eq!(third.len(), 2);
    assert!(matches!(third[0], Value::F64(f) if f.to_bits() == 300.0_f64.to_bits()));
    assert!(matches!(&third[1], Value::Str(Str::Dynamic(_))));
    assert_eq!(third[1].as_str(), Some("\u{03bb}"));
    assert_eq!(outer[3].as_array().unwrap(), &[Value::U64(0)]);

    // A non-flat sibling stops the fast run and the generic walk resumes for
    // it and for later flat siblings.
    let v = from_str(r#"[[1,2],[3,[4,5]],{"k":6},[7],"s",[8],[]]"#).unwrap();
    let items = v.as_array().unwrap();
    assert_eq!(items.len(), 7);
    assert_eq!(items[0], Value::Array(vec![Value::U64(1), Value::U64(2)]));
    assert_eq!(items[1][0], Value::U64(3));
    assert_eq!(items[1][1][0], Value::U64(4));
    assert_eq!(items[1][1][1], Value::U64(5));
    assert_eq!(items[2]["k"], Value::U64(6));
    assert_eq!(items[3], Value::Array(vec![Value::U64(7)]));
    assert_eq!(items[4].as_str(), Some("s"));
    assert_eq!(items[5], Value::Array(vec![Value::U64(8)]));
    assert_eq!(items[6], Value::Array(vec![]));

    // Arrays longer than the short-run cap use the generic frame path.
    let long = (0..10).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let src = format!("[[{long}],[10,11]]");
    let v = from_str(&src).unwrap();
    let items = v.as_array().unwrap();
    assert_eq!(items[0].as_array().unwrap().len(), 10);
    assert_eq!(items[1], Value::Array(vec![Value::U64(10), Value::U64(11)]));

    // A second-level run of flat scalar arrays still resolves each level.
    let v = from_str("[[[1,2],[3,4]],[[5,6]]]").unwrap();
    assert_eq!(v[0][0][1], Value::U64(2));
    assert_eq!(v[0][1][0], Value::U64(3));
    assert_eq!(v[1][0][1], Value::U64(6));
}

#[test]
fn flat_scalar_array_runs_preserve_error_precedence() {
    for (src, message, offset) in [
        ("[[1,2] [3,4]]", "expected ',' or ']'", 7),
        ("[[1,2],]", "expected value", 7),
        ("[[1,2],,[3,4]]", "expected value", 7),
        ("[[1,2],[3 4]]", "expected ',' or ']'", 10),
        ("[[1,2],[3,]]", "expected value", 10),
        ("[[1,2],[3}]", "expected ',' or ']'", 9),
    ] {
        expect_syntax(src, message, offset, 1, offset + 1);
    }

    // Errors inside a later flat sibling belong to that sibling's scalar.
    let src = r#"[["ok"],[1x,2]]"#;
    let e = from_str(src).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!(e.offset(), 9);
    let src = r#"[["ok"],["x\q"]]"#;
    let e = from_str(src).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidEscape);
    assert_eq!(e.offset(), 11);

    // Depth counting applies to fast-run arrays as well.
    let open = "[".repeat(MAX_DEPTH - 1);
    let close = "]".repeat(MAX_DEPTH - 1);
    let accepted = format!("{open}[1,2],[3,4]{close}");
    assert!(from_str(&accepted).is_ok());
    let deep = format!("{open}[[1,2]]{close}");
    let e = from_str(&deep).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), MAX_DEPTH);
}
