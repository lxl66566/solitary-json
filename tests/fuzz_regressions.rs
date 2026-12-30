//! Regressions from the fuzz campaign and its hand-written adversarial sweep:
//! block-boundary strings and numbers, Unicode/control edge bytes, and strict
//! error classification on malformed UTF-8 and trailing input.

use solitary_json::{
    ErrorKind, MAX_DEPTH, Str, Value, from_slice, from_str, to_string, to_string_pretty, to_vec,
    to_vec_pretty,
};

fn roundtrip(src: &str) -> Value<'static> {
    let value = from_str(src).unwrap_or_else(|e| panic!("unexpected reject {src:?}: {e:?}"));
    let compact = to_string(&value);
    let pretty = to_string_pretty(&value);
    assert_eq!(format!("{value}"), compact, "Display {src:?}");
    assert_eq!(format!("{value:#}"), pretty, "alternate Display {src:?}");
    assert_eq!(to_vec(&value), compact.as_bytes(), "to_vec {src:?}");
    assert_eq!(
        to_vec_pretty(&value),
        pretty.as_bytes(),
        "to_vec_pretty {src:?}"
    );
    let reparsed =
        from_str(&compact).unwrap_or_else(|e| panic!("compact reparse {compact:?}: {e:?}"));
    assert_eq!(value, reparsed, "compact round trip {src:?}");
    let reparsed = from_str(&pretty).unwrap_or_else(|e| panic!("pretty reparse {pretty:?}: {e:?}"));
    assert_eq!(value, reparsed, "pretty round trip {src:?}");
    value.into_owned()
}

#[test]
fn block_boundary_strings_and_escapes_roundtrip() {
    for pad in 0..=140_usize {
        let a = "a".repeat(pad);
        roundtrip(&format!("[\"{a}\\n\\u0041\\uD83D\\uDE00\"]"));
        roundtrip(&format!(r#"["{a}\"x"]"#));
        roundtrip(&format!("\"{a}\u{7f}\""));
        let backslashes = "\\".repeat(pad);
        let src = format!("\"{backslashes}\"");
        if pad % 2 == 0 {
            let v = roundtrip(&src);
            let expected = "\\".repeat(pad / 2);
            assert_eq!(v.as_str(), Some(expected.as_str()));
        } else {
            // The closing quote is escaped, so the string never terminates.
            assert_eq!(
                from_str(&src).unwrap_err().kind(),
                &ErrorKind::UnterminatedString,
                "pad {pad}"
            );
        }
    }
}

#[test]
fn long_numbers_and_exponent_extremes() {
    for n in [
        1_usize, 7, 8, 15, 16, 17, 18, 19, 20, 63, 64, 65, 128, 300, 4096,
    ] {
        for token in [
            "1".repeat(n),
            format!("-{}", "1".repeat(n)),
            format!("0.{}1", "0".repeat(n)),
        ] {
            match from_str(&token) {
                Ok(v) => {
                    assert_eq!(roundtrip(&token), v);
                },
                Err(e) => assert_eq!(e.kind(), &ErrorKind::InvalidNumber),
            }
        }
        let exp = format!("1e{}", "9".repeat(n));
        if n < 3 {
            roundtrip(&exp);
        } else {
            let e = from_str(&exp).unwrap_err();
            assert_eq!(e.kind(), &ErrorKind::InvalidNumber, "exp len {n}");
            assert_eq!(e.offset(), 0);
        }
        let nexp = format!("1e-{}", "9".repeat(n));
        let v = roundtrip(&nexp);
        if n <= 2 {
            assert!(matches!(v, Value::F64(f) if f > 0.0));
        } else {
            assert!(matches!(v, Value::F64(f) if f == 0.0));
        }
        assert_eq!(
            from_str(&format!("0{}", "1".repeat(n))).unwrap_err().kind(),
            &ErrorKind::InvalidNumber
        );
    }
}

#[test]
fn surrogate_pairs_and_invalid_escapes() {
    for hi in [0xd800_u16, 0xd83d, 0xd834, 0xdbff] {
        let lo: u16 = if hi == 0xd83d {
            0xde00
        } else {
            0xdc00
        };
        let src = format!("\"\\u{hi:04X}\\u{lo:04X}\"");
        let v = roundtrip(&src);
        let expected =
            char::from_u32(0x1_0000 + u32::from(hi - 0xd800) * 0x400 + u32::from(lo - 0xdc00))
                .unwrap()
                .to_string();
        assert_eq!(v.as_str(), Some(expected.as_str()), "{src}");
    }
    for bad in [
        r#""\uD800""#,
        r#""\uDC00""#,
        r#""\uD800\u0041""#,
        r#""\uD800\uD800""#,
        r#""\uD800\n""#,
        r#""\uD800\uDC0""#,
        r#""\uD800x""#,
    ] {
        let e = from_str(bad).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::InvalidUnicodeEscape, "{bad}");
        assert_eq!(e.offset(), 1, "{bad}");
    }
}

#[test]
fn strict_whitespace_bom_and_raw_controls() {
    for ws in [
        "\u{00a0}", "\u{1680}", "\u{2000}", "\u{2028}", "\u{2029}", "\u{202f}", "\u{205f}",
        "\u{3000}", "\u{feff}", "\u{200b}", "\u{180e}",
    ] {
        for src in [format!("{ws}1"), format!("1{ws}"), format!("[1{ws}2]")] {
            assert!(from_str(&src).is_err(), "{src:?}");
        }
        assert_eq!(
            roundtrip(&format!("\"a{ws}b\"")).as_str(),
            Some(format!("a{ws}b").as_str())
        );
    }
    for ws in [" ", "\t", "\n", "\r"] {
        roundtrip(&format!("{ws}1{ws}"));
        roundtrip(&format!("{ws}[{ws}1{ws},{ws}2{ws}]{ws}"));
    }
    assert_eq!(roundtrip("\"\\u0000\"").as_str(), Some("\0"));
    assert_eq!(roundtrip("\"\u{feff}\"").as_str(), Some("\u{feff}"));
    for bad in [
        "\u{feff}1",
        "1\u{feff}",
        "\0",
        "1\0",
        "[1\0]",
        "{\"\0\":1}",
        "\"\0\"",
    ] {
        let e = from_slice(bad.as_bytes()).unwrap_err();
        assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "{bad:?}: {e:?}");
    }
}

#[test]
fn trailing_data_and_depth_boundaries() {
    for bad in [
        "1 2",
        "1x",
        "1\u{00a0}",
        "true false",
        "null,",
        "\"a\" \"b\"",
        "[] {}",
        "{}[]",
        "[1]x",
        "1\x0b",
        "1\x00",
    ] {
        assert!(from_str(bad).is_err(), "{bad:?}");
    }
    for good in ["1", "1 ", "1\t", "1\n", "1\r\n", " [] ", "{} ", "null\t"] {
        roundtrip(good);
    }
    for d in [1_usize, 63, 64, 65, 128] {
        roundtrip(&format!("{}0{}", "[".repeat(d), "]".repeat(d)));
        roundtrip(&format!("{}0{}", "{\"k\":".repeat(d), "}".repeat(d)));
    }
    // Parsing at the documented limit succeeds; deeper input is rejected.
    for ok_depth in [
        format!("{}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH)),
        format!("{}0{}", "{\"k\":".repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH)),
    ] {
        assert!(from_str(&ok_depth).is_ok());
    }
    for deep in [MAX_DEPTH + 1, MAX_DEPTH + 2] {
        let e = from_str(&format!("{}{}", "[".repeat(deep), "]".repeat(deep))).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    }
}

#[test]
fn exact_number_fast_paths_match_std_and_serde_json() {
    let boundary_sigs = [
        0_u64,
        1,
        9,
        10,
        (1 << 53) - 1,
        1 << 53,
        (1 << 53) + 1,
        (1 << 53) + 3,
        (1 << 54) - 1,
        1_000_000_000_000_000_000,
        (1 << 63) - 1,
        1 << 63,
        9_999_999_999_999_999_999,
        u64::MAX - 1,
        u64::MAX,
    ];
    let mut tokens = Vec::new();
    for &sig in &boundary_sigs {
        for exp in -22_i64..=22 {
            tokens.push(format!("{sig}e{exp}"));
            tokens.push(format!("-{sig}e{exp}"));
        }
    }
    for token in [
        "18446744073709551615.0",
        "9007199254740993.0",
        "0.123456789012345678901234567890",
        "1.000000000000000000000000001e22",
        "-0.0",
        "-0e0",
    ] {
        tokens.push(token.to_owned());
    }
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..600 {
        let sig = next();
        let exp = (next() % 45).cast_signed() - 22;
        tokens.push(format!("{sig}e{exp}"));
    }
    for token in tokens {
        let ours = from_str(&token).unwrap_or_else(|e| panic!("ours rejected {token:?}: {e}"));
        let expect_bits = token
            .parse::<f64>()
            .unwrap_or_else(|e| panic!("std rejected {token:?}: {e}"))
            .to_bits();
        let Value::F64(value) = ours else {
            panic!("expected F64 for {token:?}");
        };
        assert_eq!(value.to_bits(), expect_bits, "{token}");
        let reference: serde_json::Value = serde_json::from_str(&token)
            .unwrap_or_else(|e| panic!("serde_json rejected {token:?}: {e}"));
        let reference_bits = reference
            .as_f64()
            .unwrap_or_else(|| panic!("serde_json non-float {token:?}"))
            .to_bits();
        assert_eq!(reference_bits, expect_bits, "serde_json {token}");
        assert_eq!(
            to_string(&Value::F64(value)),
            serde_json::to_string(&reference).unwrap(),
            "serialization {token}"
        );
    }
}

#[test]
fn block_boundary_multi_string_documents_match_serde_json() {
    for pad in 0..=140_usize {
        let spaces = " ".repeat(pad);
        let body = "x".repeat(pad % 17);
        let docs = [
            format!("{spaces}[\"a\", \"b\\\"c\", {{\"k\": \"{body}\"}}, \"\", true, 123]"),
            format!("{spaces}[\"{body}\", \"é\", {{\"k{pad}\": [\"a\",\"b\"]}}, false]"),
            format!("{spaces}{{\"a\": \"{body}\", \"b\": \"x\\n\\u0041\", \"c\": [1,2,3]}}"),
        ];
        for doc in docs {
            let ours = from_str(&doc).unwrap_or_else(|e| panic!("ours rejected {doc:?}: {e}"));
            let reference: serde_json::Value = serde_json::from_str(&doc)
                .unwrap_or_else(|e| panic!("serde_json rejected {doc:?}: {e}"));
            assert_eq!(
                to_string(&ours),
                serde_json::to_string(&reference).unwrap(),
                "{doc}"
            );
        }
        for bad in [
            format!("{spaces}[\"a\",\"b\",\x01]"),
            format!("{spaces}[\"a\",\"b\x01c\"]"),
            format!("{spaces}[\"a\",\"b\",é]"),
        ] {
            assert!(from_str(&bad).is_err(), "ours accepted {bad:?}");
            assert!(
                serde_json::from_str::<serde_json::Value>(&bad).is_err(),
                "serde accepted {bad:?}"
            );
        }
        let control = format!("{spaces}[\"a\",\"b\x01c\"]");
        assert_eq!(from_str(&control).unwrap_err().offset(), pad + 7);
    }
}

#[test]
fn invalid_utf8_offsets_match_std() {
    let invalid: &[&[u8]] = &[
        b"\xff",
        b"\"\xff\"",
        b"1\xff",
        b"\xc0\xaf",
        b"\xe0\x80\xaf",
        b"\xed\xa0\x80",
        b"\xed\xbf\xbf",
        b"\xf4\x90\x80\x80",
        b"\xf5\x80\x80\x80",
        b"\x80",
        b"\xc2",
        b"\xe2\x82",
        b"\xf0\x9f\x98",
        b"{\"a\":\"\xf0\x9f\x98\"}",
        b"[\"\x80\"]",
        b"null\xc3",
    ];
    for bytes in invalid {
        let e = from_slice(bytes).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::InvalidUtf8, "{bytes:02x?}");
        assert_eq!(
            e.offset(),
            std::str::from_utf8(bytes).unwrap_err().valid_up_to(),
            "{bytes:02x?}"
        );
    }
}

#[test]
fn dirty_string_capacity_hint_preserves_validation_and_storage() {
    for pad in [0_usize, 1, 7, 15, 16, 17, 31, 32, 63, 64, 127, 300] {
        let prefix = "a".repeat(pad);
        let tail = "b".repeat(pad * 2 + 1);
        let src = format!(
            "{{\"clean\":\"{prefix}\",\"dirty\":\"{prefix}\\n\\u0041\\uD83D\\uDE00\\\\{tail}\"}}"
        );
        let value = from_str(&src).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        assert!(matches!(&value["clean"], Value::Str(Str::Static(_))));
        assert_eq!(value["clean"].as_str(), Some(prefix.as_str()));
        assert!(matches!(&value["dirty"], Value::Str(Str::Dynamic(_))));
        let expected = format!("{prefix}\nA\u{1f600}\\{tail}");
        assert_eq!(value["dirty"].as_str(), Some(expected.as_str()));

        for (tail_escape, kind) in [
            (r"\q", ErrorKind::InvalidEscape),
            (r"\u12", ErrorKind::InvalidUnicodeEscape),
            (r"\uD800", ErrorKind::InvalidUnicodeEscape),
        ] {
            let bad = format!("\"{prefix}{tail_escape}\"");
            let e = from_str(&bad).unwrap_err();
            assert_eq!(e.kind(), &kind, "pad {pad} {tail_escape}");
            assert_eq!(e.offset(), pad + 1, "pad {pad} {tail_escape}");
        }

        let control = format!("\"{prefix}\\n\x01{tail}\"");
        let e = from_str(&control).unwrap_err();
        assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "pad {pad}: {e:?}");
        assert_eq!(e.offset(), pad + 3, "pad {pad}");
    }
}

#[test]
fn clean_fast_path_and_dirty_span_cursor_across_blocks() {
    for pad in 0..=140_usize {
        let spaces = " ".repeat(pad);
        let clean_body = "c".repeat(pad % 29);
        let escaped_body = format!("{clean_body}\\n\\u0041\\uD83D\\uDE00\\\\tail");
        let utf8_body = format!("é{clean_body}\u{7f}");
        let doc = format!(
            r#"{spaces}["","{clean_body}","{escaped_body}","{utf8_body}","{clean_body}","\uD83D\uDE00","\"","\\"]"#
        );
        let ours = from_str(&doc).unwrap_or_else(|e| panic!("pad {pad}: {e:?}"));
        let reference: serde_json::Value =
            serde_json::from_str(&doc).unwrap_or_else(|e| panic!("serde pad {pad}: {e}"));
        assert_eq!(
            to_string(&ours),
            serde_json::to_string(&reference).unwrap(),
            "pad {pad}"
        );
        let items = ours.as_array().unwrap();
        assert_eq!(items.len(), 8, "pad {pad}");
        assert!(matches!(&items[0], Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(items[0].as_str(), Some(""));
        assert!(matches!(&items[1], Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(items[1].as_str(), Some(clean_body.as_str()));
        assert!(
            matches!(&items[2], Value::Str(Str::Dynamic(_))),
            "pad {pad}"
        );
        assert_eq!(
            items[2].as_str(),
            Some(format!("{clean_body}\nA\u{1f600}\\tail").as_str()),
            "pad {pad}"
        );
        assert!(matches!(&items[3], Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(items[3].as_str(), Some(utf8_body.as_str()));
        assert!(matches!(&items[4], Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(items[4].as_str(), Some(clean_body.as_str()));
        assert_eq!(items[5].as_str(), Some("\u{1f600}"));
        assert_eq!(items[6].as_str(), Some("\""));
        assert_eq!(items[7].as_str(), Some("\\"));

        for (bad_body, marker, kind) in [
            (format!("{clean_body}\x01tail"), "\x01", None),
            (
                format!("{clean_body}\\qtail"),
                "\\q",
                Some(ErrorKind::InvalidEscape),
            ),
            (
                format!("{clean_body}\\u12"),
                "\\u12",
                Some(ErrorKind::InvalidUnicodeEscape),
            ),
            (
                format!("{clean_body}\\uD800\\u0041"),
                "\\uD800",
                Some(ErrorKind::InvalidUnicodeEscape),
            ),
        ] {
            let bad = format!("{spaces}[\"clean\",\"{bad_body}\"]");
            let e = from_str(&bad).unwrap_err();
            match kind {
                Some(kind) => assert_eq!(e.kind(), &kind, "pad {pad} {bad_body:?}"),
                None => assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "pad {pad}: {e:?}"),
            }
            assert_eq!(
                e.offset(),
                bad.find(marker).unwrap(),
                "pad {pad} {bad_body:?}"
            );
        }
    }
}

#[test]
fn block_boundary_closing_quotes_keep_static_and_dirty_spans() {
    for pad in 0..=60_usize {
        let spaces = " ".repeat(pad);
        let len = 61 - pad;
        let clean_body = "a".repeat(len);
        // The opening bracket and padding put the closing quote at byte 63 of
        // the first 64-byte block.
        let doc = format!("[{spaces}\"{clean_body}\",\"tail\"]");
        assert_eq!(doc.as_bytes()[63], b'"', "pad {pad}");
        let value = from_str(&doc).unwrap();
        let items = value.as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert!(matches!(&items[0], Value::Str(Str::Static(_))), "pad {pad}");
        assert_eq!(items[0].as_str(), Some(clean_body.as_str()));
        assert_eq!(items[1].as_str(), Some("tail"));
        let lazy = solitary_json::get(&doc, &["0"]).unwrap().unwrap();
        assert_eq!(lazy.as_str(), Some(clean_body.as_str()));

        if len >= 2 {
            let escaped_body = format!("{}\\n", "e".repeat(len - 2));
            let escaped = format!("[{spaces}\"{escaped_body}\",\"tail\"]");
            assert_eq!(escaped.as_bytes()[63], b'"', "pad {pad}");
            let value = from_str(&escaped).unwrap();
            let items = value.as_array().unwrap();
            assert!(
                matches!(&items[0], Value::Str(Str::Dynamic(_))),
                "pad {pad}"
            );
            assert_eq!(
                items[0].as_str(),
                Some(format!("{}\n", "e".repeat(len - 2)).as_str()),
                "pad {pad}"
            );
            let lazy = solitary_json::get(&escaped, &["0"]).unwrap().unwrap();
            assert_eq!(
                lazy.as_str(),
                Some(format!("{}\n", "e".repeat(len - 2)).as_str()),
                "pad {pad}"
            );
        }
    }
}
