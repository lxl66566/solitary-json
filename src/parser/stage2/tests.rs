use crate::{Error, ErrorKind, MAX_DEPTH, Str, Value, parser::parse};

fn ok(src: &str) -> Value<'_> {
    parse(src.as_bytes()).unwrap()
}

fn err(src: &str) -> Error {
    parse(src.as_bytes()).unwrap_err()
}

#[test]
fn top_level_scalars() {
    assert_eq!(ok("null"), Value::Null);
    assert_eq!(ok("true"), Value::Bool(true));
    assert_eq!(ok("  42  "), Value::U64(42));
    assert_eq!(ok("-1"), Value::I64(-1));
}

#[test]
fn empty_input_is_unexpected_eof() {
    assert_eq!(err("").kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(err("").offset(), 0);
    assert_eq!(err(" \t\r\n").kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(err(" \t\r\n").offset(), 4);
}

#[test]
fn strict_containers_reject_trailing_commas() {
    let v = ok(r#"[1, {"a": [2, 3]}, "x"]"#);
    assert_eq!(v.as_array().unwrap().len(), 3);
    assert_eq!(err("[1,]").offset(), 3);
    assert_eq!(err(r#"{"a": 1,}"#).offset(), 8);
    assert_eq!(err("[,]").offset(), 1);
    assert_eq!(err(r"{,}").offset(), 1);
}

#[test]
fn duplicate_keys_keep_first_position_and_last_value() {
    let v = ok(r#"{"a": 1, "b": 2, "a": 3}"#);
    let m = v.as_object().unwrap();
    assert_eq!(m.len(), 2);
    assert_eq!(m.get_index(0).unwrap().0.as_str(), "a");
    assert_eq!(m.get_index(1).unwrap().0.as_str(), "b");
    assert_eq!(m.get("a"), Some(&Value::U64(3)));
}

#[test]
fn depth_limit() {
    let flat = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    assert!(parse(flat.as_bytes()).is_ok());
    let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
    let e = parse(deep.as_bytes()).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), MAX_DEPTH);
}

#[test]
fn strings_borrow_without_escapes() {
    assert!(matches!(ok(r#""abc""#), Value::Str(Str::Static(_))));
    assert!(matches!(ok(r#""a\nb""#), Value::Str(Str::Dynamic(_))));
    assert!(matches!(ok(r#""日本語""#), Value::Str(Str::Static(_))));
}

#[test]
fn strict_escape_set() {
    assert_eq!(
        ok(r#""\"\\\/\b\f\n\r\t\u0041\u0000""#).as_str(),
        Some("\"\\/\u{8}\u{c}\n\r\tA\0")
    );
    assert_eq!(ok(r#""\uD83D\uDE00""#).as_str(), Some("\u{1f600}"));
    assert_eq!(ok(r#""\uDBFF\uDFFF""#).as_str(), Some("\u{10ffff}"));
    assert_eq!(
        err(r#""\uD800\u0041""#).kind(),
        &ErrorKind::InvalidUnicodeEscape
    );
    assert_eq!(err(r#""\uD800""#).offset(), 1);
    assert_eq!(err(r#""\uDC00""#).kind(), &ErrorKind::InvalidUnicodeEscape);
    assert_eq!(
        err(r#""\uD800\n""#).kind(),
        &ErrorKind::InvalidUnicodeEscape
    );
    for bad in [r#""\x41""#, r#""\v""#, r#""\0""#, r#""\'""#, r#""\1""#] {
        assert_eq!(err(bad).kind(), &ErrorKind::InvalidEscape, "{bad}");
        assert_eq!(err(bad).offset(), 1, "{bad}");
    }
    for bad in [r#""\u12""#, r#""\u12G4""#, r#""\u""#, r#""\uD83D\uDE0""#] {
        assert_eq!(err(bad).kind(), &ErrorKind::InvalidUnicodeEscape, "{bad}");
        assert_eq!(err(bad).offset(), 1, "{bad}");
    }
}

#[test]
fn raw_controls_are_rejected_and_raw_utf8_is_content() {
    for bad in [
        "\"a\nb\"",
        "\"a\rb\"",
        "\"a\tb\"",
        "\"a\x00b\"",
        "\"a\x1fb\"",
    ] {
        let e = err(bad);
        assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{bad:?}");
        assert_eq!(e.offset(), 2, "{bad:?}");
    }
    assert_eq!(
        ok("\"a\u{2028}b\u{2029}\"").as_str(),
        Some("a\u{2028}b\u{2029}")
    );
    assert_eq!(ok("\"héllo\"").as_str(), Some("héllo"));
}

#[test]
fn structural_errors_have_offsets() {
    assert!(matches!(err("[1 2]").kind(), ErrorKind::Syntax(_)));
    assert_eq!(err("[1 2]").offset(), 3);
    assert_eq!(err("[1,,2]").offset(), 3);
    assert_eq!(err(r#"{"a": 1,,}"#).offset(), 8);
    assert_eq!(err("[1}").offset(), 2);
    assert_eq!(err(r#"{"a": 1]"#).offset(), 7);
    assert_eq!(err(r#"{"a" 1}"#).offset(), 5);
    assert_eq!(err(r#"{"a":}"#).offset(), 5);
    assert_eq!(err("[1").kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(err("1 2").kind(), &ErrorKind::TrailingCharacters);
    assert_eq!(err("1 2").offset(), 2);
    assert_eq!(err("{1: 2}").offset(), 1);
}

#[test]
fn object_growth_and_nested_map_stack_preserve_order() {
    use std::fmt::Write as _;
    let mut src = String::from("{\"k0\": 0");
    for i in 1..70 {
        if i % 10 == 0 {
            let _ = write!(
                src,
                ", \"k{i}\": [{{\"inner\": {i}}}, {{\"inner\": {i}, \"k0\": {i}}}]"
            );
        } else {
            let _ = write!(src, ", \"k{i}\": {i}");
        }
    }
    src.push_str(", \"k0\": 999}");
    let value = ok(&src);
    let map = value.as_object().unwrap();
    assert_eq!(map.len(), 70);
    assert_eq!(map.get_index(0).unwrap().0.as_str(), "k0");
    assert_eq!(*map.get_index(0).unwrap().1, Value::U64(999));
    for i in 0..70 {
        assert_eq!(map.get_index(i).unwrap().0.as_str(), format!("k{i}"));
    }
    for i in (10..70).step_by(10) {
        let nested = map.get(format!("k{i}").as_str()).unwrap();
        assert_eq!(nested[1]["k0"], Value::U64(u64::try_from(i).unwrap()));
    }
}

#[test]
fn mixed_container_depth_limit_counts_both_stack_kinds() {
    let mut open = String::new();
    let mut closers = Vec::with_capacity(MAX_DEPTH);
    for d in 0..MAX_DEPTH {
        if d % 2 == 0 {
            open.push_str("{\"k\":");
            closers.push(b'}');
        } else {
            open.push('[');
            closers.push(b']');
        }
    }
    let ok_src = format!(
        "{open}0{}",
        String::from_utf8(closers.iter().rev().copied().collect()).unwrap()
    );
    assert!(parse(ok_src.as_bytes()).is_ok());
    let mut deep_open = open.clone();
    deep_open.push('[');
    let e = parse(format!("{deep_open}0]").as_bytes()).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), open.len());
}

#[test]
fn error_position_reports_line_and_column() {
    let src = "{\n  \"a\": 1,\n  \"b\": }\n}";
    // `}` at byte offset 19 (0-based), line 3, column 8 (1-based).
    let e = err(src);
    assert_eq!(e.offset(), 19);
    assert_eq!(e.line(), 3);
    assert_eq!(e.column(), 8);
}

#[test]
fn array_growth_boundaries_preserve_elements() {
    for len in [
        0_usize, 1, 2, 3, 4, 5, 15, 16, 17, 63, 64, 65, 255, 256, 257, 1024, 1025, 4096, 4097,
    ] {
        let src = format!(
            "[{}]",
            (0..len)
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        let value = ok(&src);
        let items = value.as_array().unwrap();
        assert_eq!(items.len(), len);
        for (i, item) in items.iter().enumerate() {
            assert_eq!(
                *item,
                Value::U64(u64::try_from(i).unwrap()),
                "len {len} item {i}"
            );
        }
        // Growth quadruples past the 4-element initial block up to 256
        // elements, then switches to 8x growth.
        let Value::Array(storage) = &value else {
            unreachable!("array parsed as non-array");
        };
        if len == 1025 {
            assert!(storage.capacity() >= 2048, "len {len}");
        }
        if len == 4097 {
            assert!(storage.capacity() >= 16_384, "len {len}");
        }
    }
}

#[test]
fn flat_scalar_pair_run_and_fallbacks() {
    let value = ok(r#"[[1, 2], [3, 4], 5, [6, 7, 8], [-1, 2.5], ["a", "b"], [true, null]]"#);
    let items = value.as_array().unwrap();
    assert_eq!(items.len(), 7);
    assert_eq!(items[0], Value::Array(vec![Value::U64(1), Value::U64(2)]));
    assert_eq!(items[1], Value::Array(vec![Value::U64(3), Value::U64(4)]));
    assert_eq!(items[2], Value::U64(5));
    assert_eq!(
        items[3],
        Value::Array(vec![Value::U64(6), Value::U64(7), Value::U64(8)])
    );
    assert_eq!(
        items[4],
        Value::Array(vec![Value::I64(-1), Value::F64(2.5)])
    );
    assert_eq!(
        items[5].as_str(),
        None,
        "string arrays must take the generic walk"
    );
    assert_eq!(items[5][0], Value::Str("a".into()));
    assert_eq!(items[5][1], Value::Str("b".into()));
    assert_eq!(items[6], Value::Array(vec![Value::Bool(true), Value::Null]));

    for (src, message, offset) in [
        ("[[1, 2],]", "expected value", 8),
        ("[[1, 2] [3, 4]]", "expected ',' or ']'", 8),
        ("[[1, 2], [3,]]", "expected value", 12),
        ("[[1, 2], [3 4]]", "expected ',' or ']'", 12),
    ] {
        let e = err(src);
        match e.kind() {
            ErrorKind::Syntax(actual) => assert_eq!(&**actual, message, "{src}"),
            other => panic!("{src}: expected syntax error, got {other:?}"),
        }
        assert_eq!(e.offset(), offset, "{src}");
    }
    let truncated = "[[1, 2], [3, 4";
    let e = err(truncated);
    assert_eq!(e.kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(e.offset(), truncated.len());
}

#[test]
fn pair_run_handles_number_and_literal_siblings() {
    let value = ok(r"[[-1.5, 2], [true, false], [3, null], [4], [5, 6], [7, 8, 9], [-0.0, 1e2]]");
    let items = value.as_array().unwrap();
    assert_eq!(items.len(), 7);
    assert_eq!(
        items[0],
        Value::Array(vec![Value::F64(-1.5), Value::U64(2)])
    );
    assert_eq!(
        items[1],
        Value::Array(vec![Value::Bool(true), Value::Bool(false)])
    );
    assert_eq!(items[2], Value::Array(vec![Value::U64(3), Value::Null]));
    assert_eq!(items[3], Value::Array(vec![Value::U64(4)]));
    assert_eq!(items[4], Value::Array(vec![Value::U64(5), Value::U64(6)]));
    assert_eq!(
        items[5],
        Value::Array(vec![Value::U64(7), Value::U64(8), Value::U64(9)])
    );
    assert_eq!(
        items[6][0].as_f64().unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(items[6][1], Value::F64(100.0));

    for (src, offset) in [("[[1,02],[3,4]]", 4), ("[[1,2],[3x,4]]", 8)] {
        let e = err(src);
        assert_eq!(e.kind(), &ErrorKind::InvalidNumber, "{src}");
        assert_eq!(e.offset(), offset, "{src}");
    }
    let e = err("[[1,2],[tru,3]]");
    match e.kind() {
        ErrorKind::Syntax(message) => assert_eq!(&**message, "unknown literal"),
        other => panic!("expected syntax error, got {other:?}"),
    }
    assert_eq!(e.offset(), 8);
}

#[test]
fn nested_array_initial_capacity_covers_short_rings() {
    let ring_pairs = (0..31)
        .map(|i| format!("[{i},{}]", i + 1))
        .collect::<Vec<_>>()
        .join(",");
    let src = format!("[[{ring_pairs}]]");
    let value = ok(&src);
    let Value::Array(root) = &value else {
        unreachable!("root parsed as non-array");
    };
    assert!(root.capacity() >= 31);
    assert_eq!(root.len(), 1);
    let Value::Array(ring) = &root[0] else {
        unreachable!("nested value parsed as non-array");
    };
    assert!(ring.capacity() >= 31);
    assert_eq!(ring.len(), 31);
    assert_eq!(ring[0], Value::Array(vec![Value::U64(0), Value::U64(1)]));
    assert_eq!(ring[30], Value::Array(vec![Value::U64(30), Value::U64(31)]));
}

#[test]
fn structural_error_messages_and_offsets() {
    let cases = [
        (r#"{"a"}"#, "expected ':'", 4),
        (r#"{"a" 1}"#, "expected ':'", 5),
        (r#"{"a",1}"#, "expected ':'", 4),
        (r#"{"a":}"#, "expected value", 5),
        (r#"{"a":]}"#, "expected value", 5),
        ("{1:2}", "expected string key", 1),
        ("[1 2]", "expected ',' or ']'", 3),
        ("[1,]", "expected value", 3),
        ("[1,,2]", "expected value", 3),
        ("[1:", "unexpected ':'", 2),
        ("[1}", "expected ',' or ']'", 2),
        ("[}", "unexpected '}'", 1),
        ("{,}", "unexpected ','", 1),
        (r#"{"a":1 "b":2}"#, "expected ',' or '}'", 7),
        (r#"{"a":1,}"#, "expected string key", 7),
    ];
    for (src, message, offset) in cases {
        let e = err(src);
        match e.kind() {
            ErrorKind::Syntax(actual) => assert_eq!(&**actual, message, "{src}"),
            other => panic!("{src}: expected syntax error, got {other:?}"),
        }
        assert_eq!(e.offset(), offset, "{src}");
    }
    let e = err(r#"{"a""#);
    assert_eq!(e.kind(), &ErrorKind::UnexpectedEof);
    assert_eq!(e.offset(), 4);
}

#[test]
fn direct_colon_dispatch_preserves_error_precedence() {
    // Missing colon reports at the next token before that token is parsed.
    for (src, message, offset) in [
        (r#"{"a" "\q"}"#, "expected ':'", 5),
        (r#"{"a" 2.}"#, "expected ':'", 5),
        (r#"{"a":1 2.}"#, "expected ',' or '}'", 7),
        (r#"{"a":1 "b\q":2}"#, "expected ',' or '}'", 7),
    ] {
        let e = err(src);
        match e.kind() {
            ErrorKind::Syntax(actual) => assert_eq!(&**actual, message, "{src}"),
            other => panic!("{src}: expected syntax error, got {other:?}"),
        }
        assert_eq!(e.offset(), offset, "{src}");
    }
    assert_eq!(ok("{\n \"a\"\n : 1}")["a"], Value::U64(1));
    for (src, message, offset, line, column) in [
        ("{\n  \"a\": [1 2]\n}", "expected ',' or ']'", 12, 2, 11),
        (
            "{\n  \"a\": 1\n  \"b\": 2\n}",
            "expected ',' or '}'",
            13,
            3,
            3,
        ),
        ("{\n  \"a\": 1,\n  \"b\" 2\n}", "expected ':'", 18, 3, 7),
        ("{\n \"a\"\n 1}", "expected ':'", 8, 3, 2),
    ] {
        let e = err(src);
        match e.kind() {
            ErrorKind::Syntax(actual) => assert_eq!(&**actual, message, "{src}"),
            other => panic!("{src}: expected syntax error, got {other:?}"),
        }
        assert_eq!(
            (e.offset(), e.line(), e.column()),
            (offset, line, column),
            "{src}"
        );
    }
}

#[test]
fn object_member_value_dispatch_preserves_tokens_and_errors() {
    let value =
        ok(r#"{"t": true, "f": false, "n": null, "i": -12, "d": 0.5, "a": [1, 2], "o": {"k": 1}}"#);
    let map = value.as_object().unwrap();
    assert_eq!(map["t"], Value::Bool(true));
    assert_eq!(map["f"], Value::Bool(false));
    assert_eq!(map["n"], Value::Null);
    assert_eq!(map["i"], Value::I64(-12));
    assert_eq!(map["d"], Value::F64(0.5));
    assert_eq!(map["a"], Value::Array(vec![Value::U64(1), Value::U64(2)]));
    assert_eq!(map["o"]["k"], Value::U64(1));

    for (src, kind, offset) in [
        (r#"{"a": truex}"#, "unknown literal", 6),
        (r#"{"a": falsey}"#, "unknown literal", 6),
        (r#"{"a": null1}"#, "unknown literal", 6),
        (r#"{"a": x}"#, "unknown literal", 6),
        (r#"{"a": 01}"#, "invalid number", 6),
        (r#"{"a": +1}"#, "invalid number", 6),
        (r#"{"a": .5}"#, "invalid number", 6),
    ] {
        let e = err(src);
        match e.kind() {
            ErrorKind::Syntax(actual) => assert_eq!(&**actual, kind, "{src}"),
            ErrorKind::InvalidNumber if kind == "invalid number" => {},
            other => panic!("{src}: expected {kind}, got {other:?}"),
        }
        assert_eq!(e.offset(), offset, "{src}");
    }
}
