//! Differential string scan tests across DOM parsing, typed deserialization,
//! and lazy validation.

#![cfg(feature = "serde")]

use std::collections::HashMap;

use serde::de::IgnoredAny;
use solitary_json::{ErrorKind, Str, Value, de, from_slice, from_str, get};

fn assert_dom_and_de_errors_agree(
    doc: &str,
    kind: &ErrorKind,
    offset: usize,
    line: usize,
    column: usize,
) {
    let errors = [
        from_str(doc).unwrap_err(),
        from_slice(doc.as_bytes()).unwrap_err(),
        de::from_str::<Value>(doc).unwrap_err(),
        de::from_slice::<Value>(doc.as_bytes()).unwrap_err(),
        de::from_str::<IgnoredAny>(doc).unwrap_err(),
    ];
    for err in errors {
        assert_eq!(err.kind(), kind, "doc {doc:?}");
        assert_eq!(err.offset(), offset, "doc {doc:?}");
        assert_eq!(err.line(), line, "doc {doc:?}");
        assert_eq!(err.column(), column, "doc {doc:?}");
    }
}

fn assert_errors_agree(doc: &str, kind: &ErrorKind, offset: usize, line: usize, column: usize) {
    assert_dom_and_de_errors_agree(doc, kind, offset, line, column);
    let err = get(doc, &[]).unwrap_err();
    assert_eq!(err.kind(), kind, "doc {doc:?}");
    assert_eq!(err.offset(), offset, "doc {doc:?}");
    assert_eq!(err.line(), line, "doc {doc:?}");
    assert_eq!(err.column(), column, "doc {doc:?}");
}

#[test]
fn string_content_matches_across_paths_and_key_uses() {
    let mut cases = vec![
        (String::new(), String::new()),
        (
            r#"\"\\\/\b\f\n\r\t\u0041\u0000"#.to_owned(),
            "\"\\/\u{8}\u{c}\n\r\tA\0".to_owned(),
        ),
        (r"\uD83D\uDE00".to_owned(), "\u{1f600}".to_owned()),
        ("héllo 😀".to_owned(), "héllo 😀".to_owned()),
    ];
    for len in [0_usize, 1, 7, 8, 9, 15, 16, 17, 23, 24, 31, 32, 33, 40] {
        let clean = "a".repeat(len);
        cases.push((clean.clone(), clean));
        let early = format!(r"\n{}", "b".repeat(len));
        cases.push((early, format!("\n{}", "b".repeat(len))));
        let late = format!(r"{}λ", "c".repeat(len));
        cases.push((late, format!("{}λ", "c".repeat(len))));
        let unicode = format!(r"{}\u03bb\uD83D\uDE00", "d".repeat(len));
        cases.push((unicode, format!("{}λ\u{1f600}", "d".repeat(len))));
    }

    for (source_body, expected) in cases {
        let doc = format!("\"{source_body}\"");
        let dom = from_str(&doc).unwrap();
        assert_eq!(dom.as_str(), Some(expected.as_str()), "doc {doc:?}");
        assert_eq!(from_slice(doc.as_bytes()).unwrap(), dom, "doc {doc:?}");

        let serde_value: Value = de::from_str(&doc).unwrap();
        assert_eq!(serde_value, dom, "doc {doc:?}");
        let decoded: String = de::from_str(&doc).unwrap();
        assert_eq!(decoded, expected, "doc {doc:?}");
        let lazy = get(&doc, &[]).unwrap().unwrap();
        assert_eq!(lazy.as_str(), Some(expected.as_str()), "doc {doc:?}");
        assert_eq!(lazy.raw(), doc, "doc {doc:?}");

        let key_doc = format!("{{\"{source_body}\":7}}");
        let dom_key = from_str(&key_doc).unwrap();
        assert_eq!(
            dom_key.get(expected.as_str()),
            Some(&Value::U64(7)),
            "key doc {key_doc:?}"
        );
        let map: HashMap<String, u8> = de::from_str(&key_doc).unwrap();
        assert_eq!(map.get(expected.as_str()), Some(&7), "key doc {key_doc:?}");
        let lazy_key = get(&key_doc, &[expected.as_str()]).unwrap().unwrap();
        assert_eq!(lazy_key.as_u64(), Some(7), "key doc {key_doc:?}");
    }
}

#[test]
fn string_errors_agree_across_paths_at_block_boundaries() {
    // `\n "` puts the opening quote at offset 2, line 2 column 2.
    let open = 2;
    let content_start = open + 1;
    let control_kind = ErrorKind::Syntax("control character in string".into());
    for pad in [0_usize, 1, 7, 8, 9, 15, 16, 17, 23, 24, 31, 32] {
        let fill = "a".repeat(pad);
        let control = format!("\n \"{fill}\n\"");
        let offset = content_start + pad;
        assert_errors_agree(&control, &control_kind, offset, 2, offset);

        let bad_escape = format!("\n \"{fill}\\q\"");
        assert_errors_agree(&bad_escape, &ErrorKind::InvalidEscape, offset, 2, offset);

        let unterminated = format!("\n \"{fill}");
        assert_errors_agree(&unterminated, &ErrorKind::UnterminatedString, open, 2, open);

        let bad_unicode = format!("\n \"{fill}\\uD800\"");
        assert_errors_agree(
            &bad_unicode,
            &ErrorKind::InvalidUnicodeEscape,
            offset,
            2,
            offset,
        );
    }

    for bad in [r"\u12", r"\u12G4", r"\uDC00", r"\uD800x", r"\uD800\n"] {
        let doc = format!("\n \"prefix{bad}\"");
        let offset = doc.find('\\').unwrap();
        assert_errors_agree(&doc, &ErrorKind::InvalidUnicodeEscape, offset, 2, offset);
    }
}

#[test]
fn object_key_and_skipped_value_errors_agree() {
    for pad in [0_usize, 7, 8, 9, 16, 31] {
        let fill = "a".repeat(pad);
        let bad_key = format!("{{\n \"{fill}\\x\": 1}}");
        let offset = bad_key.find('\\').unwrap();
        assert_errors_agree(&bad_key, &ErrorKind::InvalidEscape, offset, 2, offset - 1);
        let map_err = de::from_str::<HashMap<String, u8>>(&bad_key).unwrap_err();
        assert_eq!(map_err.kind(), &ErrorKind::InvalidEscape);
        assert_eq!(map_err.offset(), offset);
        assert_eq!(map_err.line(), 2);
        assert_eq!(map_err.column(), offset - 1);

        let bad_value = format!("{{\n \"k\": \"{fill}\\x\"}}");
        let offset = bad_value.find('\\').unwrap();
        assert_errors_agree(&bad_value, &ErrorKind::InvalidEscape, offset, 2, offset - 1);
        let skipped = de::from_str::<IgnoredAny>(&bad_value).unwrap_err();
        assert_eq!(skipped.kind(), &ErrorKind::InvalidEscape);
        assert_eq!(skipped.offset(), offset);
        assert_eq!(skipped.line(), 2);
        assert_eq!(skipped.column(), offset - 1);
    }
}

#[test]
fn dangling_backslash_at_eof_agrees_for_dom_and_de() {
    let kind = ErrorKind::UnterminatedString;
    let mut docs = Vec::new();
    for pad in [0_usize, 1, 7, 8, 9, 15, 16, 17, 23, 24, 31, 32, 33, 200] {
        let fill = "a".repeat(pad);
        for trailing in 1..=4_usize {
            let body = format!("{fill}{}", "\\".repeat(trailing));
            docs.push((format!("\"{body}"), 0, 1, 1));
            docs.push((format!("\n  \"{body}"), 3, 2, 3));
            docs.push((format!("[\"{body}"), 1, 1, 2));
            docs.push((format!("{{\"{body}"), 1, 1, 2));
            docs.push((format!("{{\"k\":\"{body}"), 5, 1, 6));
        }
    }
    for (doc, open, line, column) in docs {
        assert_dom_and_de_errors_agree(&doc, &kind, open, line, column);
    }
    for pad in [0_usize, 7, 8, 15, 16, 31] {
        for trailing in 1..=4_usize {
            let doc = format!("\"{}{}", "a".repeat(pad), "\\".repeat(trailing));
            let err = de::from_str::<String>(&doc).unwrap_err();
            assert_eq!(err.kind(), &kind, "doc {doc:?}");
            assert_eq!(err.offset(), 0, "doc {doc:?}");
            assert_eq!((err.line(), err.column()), (1, 1), "doc {doc:?}");
        }
    }
}

#[test]
fn edge_bytes_keep_borrow_and_match_across_paths_at_block_boundaries() {
    // Raw DEL, boundary code points, and high UTF-8 bytes are legal string
    // content; the SWAR masks must not treat them as quote, backslash, or
    // control bytes across word and block boundaries.
    for pad in [0_usize, 1, 7, 8, 9, 15, 16, 17, 23, 24, 31, 32, 33] {
        for unit in [
            "\u{7f}", "\u{80}", "\u{7ff}", "\u{800}", "\u{2028}", "é", "😀",
        ] {
            let prefix = "a".repeat(pad);
            let content = format!("{prefix}{unit}{prefix}");
            let doc = format!("\"{content}\"");
            let dom = from_str(&doc).unwrap_or_else(|e| panic!("doc {doc:?}: {e}"));
            assert_eq!(dom.as_str(), Some(content.as_str()), "doc {doc:?}");
            assert_eq!(from_slice(doc.as_bytes()).unwrap(), dom, "doc {doc:?}");

            let value: Value = de::from_str(&doc).unwrap_or_else(|e| panic!("doc {doc:?}: {e}"));
            assert_eq!(value, dom, "doc {doc:?}");
            assert!(
                matches!(value, Value::Str(Str::Static(_))),
                "clean string must borrow: {doc:?}"
            );
            let borrowed: &str = de::from_str(&doc).unwrap();
            assert_eq!(borrowed, content, "doc {doc:?}");
            assert_eq!(
                de::from_str::<String>(&doc).unwrap(),
                content,
                "doc {doc:?}"
            );
            assert!(de::from_str::<IgnoredAny>(&doc).is_ok(), "doc {doc:?}");

            let lazy = get(&doc, &[]).unwrap().unwrap();
            assert_eq!(lazy.as_str(), Some(content.as_str()), "doc {doc:?}");
            assert_eq!(lazy.raw(), doc, "doc {doc:?}");

            let key_doc = format!("{{\"{content}\":1}}");
            let dom_key = from_str(&key_doc).unwrap();
            assert_eq!(
                dom_key.get(content.as_str()),
                Some(&Value::U64(1)),
                "key {key_doc:?}"
            );
            let map: HashMap<&str, u8> = de::from_str(&key_doc).unwrap();
            assert_eq!(map.get(content.as_str()), Some(&1), "key {key_doc:?}");
            let lazy_key = get(&key_doc, &[content.as_str()]).unwrap().unwrap();
            assert_eq!(lazy_key.as_u64(), Some(1), "key {key_doc:?}");
        }
    }
}

#[test]
fn escaped_strings_crossing_boundaries_decode_and_own_consistently() {
    for pad in [0_usize, 1, 7, 8, 9, 15, 16, 17, 23, 24, 31, 32] {
        let fill = "a".repeat(pad);
        let source = format!(r#"{fill}\u007f\u0080\u07ff\u0800\uD83D\uDE00\\\n\"{fill}"#);
        let expected = format!("{fill}\u{7f}\u{80}\u{7ff}\u{800}\u{1f600}\\\n\"{fill}");
        let doc = format!("\"{source}\"");
        let dom = from_str(&doc).unwrap_or_else(|e| panic!("doc {doc:?}: {e}"));
        assert_eq!(dom.as_str(), Some(expected.as_str()), "doc {doc:?}");
        assert_eq!(from_slice(doc.as_bytes()).unwrap(), dom, "doc {doc:?}");

        let value: Value = de::from_str(&doc).unwrap_or_else(|e| panic!("doc {doc:?}: {e}"));
        assert_eq!(value, dom, "doc {doc:?}");
        assert!(
            matches!(value, Value::Str(Str::Dynamic(_))),
            "escaped string must own: {doc:?}"
        );
        assert_eq!(
            de::from_str::<String>(&doc).unwrap(),
            expected,
            "doc {doc:?}"
        );
        assert!(de::from_str::<IgnoredAny>(&doc).is_ok(), "doc {doc:?}");

        let lazy = get(&doc, &[]).unwrap().unwrap();
        assert_eq!(lazy.as_str(), Some(expected.as_str()), "doc {doc:?}");
        assert_eq!(lazy.raw(), doc, "doc {doc:?}");
    }
}

#[test]
fn string_errors_after_escapes_match_across_paths_and_block_boundaries() {
    let control_kind = ErrorKind::Syntax("control character in string".into());
    for pad in 0..=33_usize {
        let fill = "a".repeat(pad);

        let control = format!("\"\\n{fill}{}\"", '\u{1f}');
        let offset = control.find('\u{1f}').unwrap();
        assert_errors_agree(&control, &control_kind, offset, 1, offset + 1);

        let bad_escape = format!("\"\\n{fill}\\q\"");
        let offset = bad_escape.rfind('\\').unwrap();
        assert_errors_agree(
            &bad_escape,
            &ErrorKind::InvalidEscape,
            offset,
            1,
            offset + 1,
        );

        let bad_unicode = format!("\"\\n{fill}\\uD800\"");
        let offset = bad_unicode.rfind('\\').unwrap();
        assert_errors_agree(
            &bad_unicode,
            &ErrorKind::InvalidUnicodeEscape,
            offset,
            1,
            offset + 1,
        );

        let after_escape = format!(r#""\\\"{fill}{c}""#, c = '\u{1f}');
        let offset = after_escape.find('\u{1f}').unwrap();
        assert_errors_agree(&after_escape, &control_kind, offset, 1, offset + 1);
    }
}
