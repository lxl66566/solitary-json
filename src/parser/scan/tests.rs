use super::{escape::copy_bytes, *};

fn naive_interest(bytes: &[u8], from: usize) -> Option<usize> {
    bytes
        .get(from..)?
        .iter()
        .position(|&b| b == b'"' || b == b'\\' || b < 0x20)
        .map(|k| from + k)
}

#[test]
fn find_interest_matches_naive() {
    for pad in 0..=40_usize {
        for needle in [b'"', b'\\', 0x00, 0x01, 0x0a, 0x1f, 0x20, 0x0e, 0x7f, 0x80] {
            let mut bytes = vec![b'a'; pad];
            bytes.push(needle);
            bytes.extend_from_slice(b"tail");
            for from in 0..=bytes.len() + 9 {
                assert_eq!(
                    find_interest(&bytes, from),
                    naive_interest(&bytes, from),
                    "pad {pad} needle {needle:#04x} from {from}"
                );
            }
        }
    }
    let all: Vec<u8> = (0_u8..=255).collect();
    for from in 0..=all.len() {
        assert_eq!(find_interest(&all, from), naive_interest(&all, from));
    }
    for len in 0..=48_usize {
        let bytes = vec![b'a'; len];
        for from in 0..=len + 9 {
            assert_eq!(find_interest(&bytes, from), None, "len {len} from {from}");
        }
    }
    assert_eq!(find_interest(b"abc\x01\x20", 0), Some(3));
    assert_eq!(find_interest(b"", 0), None);
}

#[test]
fn find_interest_adjacent_borrow_cases_match_naive() {
    // A match in one lane borrows into the next; the adjacent bytes quote^1
    // (`#`), backslash^1 (`]`), and `0x20` after a control byte are the
    // lanes that can look interested under a borrow.
    let patterns: &[&[u8]] = &[
        b"\x00#",
        b"\"#",
        b"\\]",
        b"\x1f ",
        b"\x00 ",
        b"\x01]#\x20\xff\x7f",
        b"#]\x20",
    ];
    for offset in [0_usize, 7, 8, 15, 16, 17, 23, 24] {
        for pattern in patterns {
            let mut bytes = vec![b'a'; offset];
            bytes.extend_from_slice(pattern);
            bytes.extend_from_slice(b"tail-tail");
            for from in 0..=bytes.len() + 9 {
                assert_eq!(
                    find_interest(&bytes, from),
                    naive_interest(&bytes, from),
                    "offset {offset} pattern {pattern:02x?} from {from}"
                );
            }
            for from in 0..=bytes.len() {
                for end in from..=bytes.len() {
                    assert_eq!(
                        find_dirty_interest(&bytes, from, end),
                        naive_dirty(&bytes, from, end),
                        "dirty offset {offset} pattern {pattern:02x?} from {from} end {end}"
                    );
                }
            }
        }
    }
}

#[test]
fn find_interest8_matches_naive_window_or_falls_back() {
    fn check(bytes: &[u8]) {
        let len = bytes.len();
        for from in 0..=len + 9 {
            let expected = naive_interest(bytes, from);
            let short = find_interest8(bytes, from);
            if from + 8 <= len {
                let in_window = expected.filter(|&h| h < from + 8);
                assert_eq!(
                    short,
                    in_window.unwrap_or(usize::MAX),
                    "from {from} bytes {bytes:?}"
                );
            } else {
                assert_eq!(
                    short,
                    expected.unwrap_or(usize::MAX),
                    "tail from {from} bytes {bytes:?}"
                );
            }
        }
    }
    for len in 0..=40_usize {
        check(&vec![b'a'; len]);
        for pos in 0..len {
            for special in [b'"', b'\\', 0x00, 0x1f] {
                let mut bytes = vec![b'a'; len];
                bytes[pos] = special;
                check(&bytes);
            }
        }
    }
}

fn naive_dirty(bytes: &[u8], from: usize, end: usize) -> Option<usize> {
    bytes[from..end]
        .iter()
        .position(|&b| b == b'\\' || b < 0x20)
        .map(|k| from + k)
}

#[test]
fn find_dirty_interest_matches_naive() {
    for pad in 0..=40_usize {
        for needle in [
            b'\\', 0x00, 0x01, 0x0a, 0x1f, 0x20, 0x22, 0x5b, 0x5d, 0x7f, 0x80, 0xff,
        ] {
            let mut bytes = vec![b'a'; pad];
            bytes.push(needle);
            bytes.extend_from_slice(b"tail-tail-tail");
            for from in 0..=bytes.len() {
                for end in from..=bytes.len() {
                    assert_eq!(
                        find_dirty_interest(&bytes, from, end),
                        naive_dirty(&bytes, from, end),
                        "pad {pad} needle {needle:#04x} from {from} end {end}"
                    );
                }
            }
        }
    }
    assert_eq!(find_dirty_interest(b"", 0, 0), None);
    assert_eq!(find_dirty_interest(b"abcdefgh", 0, 8), None);
    assert_eq!(find_dirty_interest(b"abcdefg\\", 0, 8), Some(7));
    assert_eq!(find_dirty_interest(b"abcdefghijklmno\\", 0, 16), Some(15));
}

#[test]
fn scan_string_returns_value_and_end() {
    let doc = br#"xx "a\n\u03bb\uD83D\uDE00\\" yy"#;
    let open = 3;
    let scanned = scan_string(doc, open).unwrap();
    assert_eq!(scanned.value.as_str(), "a\n\u{03bb}\u{1f600}\\");
    assert!(matches!(scanned.value, Str::Dynamic(_)));
    assert_eq!(scanned.end, doc.len() - 3);
    assert_eq!(&doc[scanned.end..], b" yy");

    let clean = b"xx \"hello \xc3\xa9\" yy";
    let scanned = scan_string(clean, 3).unwrap();
    assert_eq!(scanned.value.as_str(), "hello \u{e9}");
    assert!(matches!(scanned.value, Str::Static(_)));
    assert_eq!(scanned.end, clean.len() - 3);

    let empty = b"\"\"";
    let scanned = scan_string(empty, 0).unwrap();
    assert_eq!(scanned.value.as_str(), "");
    assert!(matches!(scanned.value, Str::Static(_)));
    assert_eq!(scanned.end, 2);
}

#[test]
fn scan_string_and_validation_report_same_errors() {
    let cases: &[(&[u8], usize, ErrorKind, usize)] = &[
        (b"\"abc", 0, ErrorKind::UnterminatedString, 0),
        (
            b"xx\"a\nb\"",
            2,
            ErrorKind::Syntax("control character in string".into()),
            4,
        ),
        (b"\"a\\q\"", 0, ErrorKind::InvalidEscape, 2),
        (b"\"a\\u12\"", 0, ErrorKind::InvalidUnicodeEscape, 2),
        (b"\"\\uD800\"", 0, ErrorKind::InvalidUnicodeEscape, 1),
        (b"\"\\uDC00\"", 0, ErrorKind::InvalidUnicodeEscape, 1),
        (b"\"\\uD800\\u0041\"", 0, ErrorKind::InvalidUnicodeEscape, 1),
        (b"\"\\", 0, ErrorKind::UnterminatedString, 0),
        (b"\"a\\", 0, ErrorKind::UnterminatedString, 0),
        (b"v\"a\\", 2, ErrorKind::UnterminatedString, 2),
        (b"\"\\\\", 0, ErrorKind::UnterminatedString, 0),
        (b"\"a\\n\\", 0, ErrorKind::UnterminatedString, 0),
        (b"\"a\\\"", 0, ErrorKind::UnterminatedString, 0),
    ];
    for &(doc, open, ref kind, offset) in cases {
        for err in [
            scan_string(doc, open).unwrap_err(),
            scan_string_end(doc, open).unwrap_err(),
        ] {
            assert_eq!(err.kind(), kind, "doc {doc:?}");
            assert_eq!(err.offset(), offset, "doc {doc:?}");
        }
    }
    let multiline = b"line1\n  \"bad\\x\"";
    let err = scan_string_end(multiline, 8).unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::InvalidEscape);
    assert_eq!(err.line(), 2);
    assert_eq!(err.column(), 7);
}

#[test]
fn scan_string_end_accepts_valid_documents() {
    for doc in [
        &b"\"\""[..],
        b"\"plain\"",
        b"\"a\\n\\u0041\\uD83D\\uDE00\\\\\"",
        b"\"raw \xc3\xa9\"",
        b"\"tail\\\"quote\"",
    ] {
        let scanned = scan_string(doc, 0).unwrap();
        assert_eq!(scan_string_end(doc, 0).unwrap(), scanned.end, "doc {doc:?}");
    }
}

#[test]
fn scan_paths_agree_across_block_boundaries() {
    let mut bodies = Vec::new();
    for pad in [0_usize, 1, 7, 8, 9, 15, 16, 17, 23, 24, 25, 31, 32] {
        let fill = "a".repeat(pad);
        bodies.extend([
            format!("\"{fill}\""),
            format!("\"{fill}\u{e9}\u{1f600}\""),
            format!("\"{fill}\\n\""),
            format!("\"{fill}\\u03bb\\uD83D\\uDE00{fill}\""),
            format!("\"\\\"{fill}\\\\\""),
            format!("\"{fill}\u{7f}\u{2028}\""),
            format!("\"{fill}\n{fill}\""),
            format!("\"{fill}\\q{fill}\""),
            format!("\"{fill}\\u12G{fill}\""),
            format!("\"{fill}\\uD800{fill}\""),
            format!("\"{fill}\\uD83D\\u0041{fill}\""),
            format!("\"{fill}\u{1}\""),
            format!("\"{fill}"),
            format!("\"{fill}\\"),
            format!("\"{fill}\\\\"),
        ]);
    }
    for body in bodies {
        for prefix in ["", " \n  "] {
            let doc = format!("{prefix}{body}");
            let open = prefix.len();
            let bytes = doc.as_bytes();
            match (scan_string(bytes, open), scan_string_end(bytes, open)) {
                (Ok(scanned), Ok(end)) => {
                    assert_eq!(scanned.end, end, "doc {doc:?}");
                    let close = end - 1;
                    let via_close = scan_string_to_close(bytes, open, close)
                        .unwrap_or_else(|e| panic!("doc {doc:?}: {e}"));
                    assert_eq!(via_close.as_str(), scanned.value.as_str(), "doc {doc:?}");
                },
                (Err(full), Err(validated)) => {
                    assert_eq!(full.kind(), validated.kind(), "doc {doc:?}");
                    assert_eq!(full.offset(), validated.offset(), "doc {doc:?}");
                    assert_eq!(full.line(), validated.line(), "doc {doc:?}");
                    assert_eq!(full.column(), validated.column(), "doc {doc:?}");
                },
                (full, validated) => {
                    panic!("doc {doc:?}: scan={full:?} validation={validated:?}");
                },
            }
        }
    }
}

#[test]
fn scan_paths_agree_exhaustively_on_short_bodies() {
    const ALPHABET: &[u8] = b"a\"\\u0D8z\n";
    let mut body = Vec::new();
    for len in 0..=4_usize {
        let count = ALPHABET.len().pow(u32::try_from(len).unwrap());
        for mut code in 0..count {
            body.clear();
            for _ in 0..len {
                body.push(ALPHABET[code % ALPHABET.len()]);
                code /= ALPHABET.len();
            }
            let mut doc = Vec::with_capacity(len + 2);
            doc.push(b'"');
            doc.extend_from_slice(&body);
            doc.push(b'"');
            match (scan_string(&doc, 0), scan_string_end(&doc, 0)) {
                (Ok(scanned), Ok(end)) => {
                    assert_eq!(scanned.end, end, "doc {doc:?}");
                    let close = end - 1;
                    let via_close = scan_string_to_close(&doc, 0, close)
                        .unwrap_or_else(|e| panic!("doc {doc:?}: {e}"));
                    assert_eq!(via_close.as_str(), scanned.value.as_str(), "doc {doc:?}");
                },
                (Err(full), Err(validated)) => {
                    assert_eq!(full.kind(), validated.kind(), "doc {doc:?}");
                    assert_eq!(full.offset(), validated.offset(), "doc {doc:?}");
                    assert_eq!(full.line(), validated.line(), "doc {doc:?}");
                    assert_eq!(full.column(), validated.column(), "doc {doc:?}");
                },
                (full, validated) => {
                    panic!("doc {doc:?}: scan={full:?} validation={validated:?}");
                },
            }
        }
    }
}

#[test]
fn copy_bytes_matches_naive_copy_and_stays_in_bounds() {
    let src: Vec<u8> = (0_u8..64)
        .map(|b| b.wrapping_mul(37).wrapping_add(11))
        .collect();
    for len in 0..=40_usize {
        for dst_off in [0_usize, 1, 3, 8] {
            let mut dst = vec![0xa5_u8; 64];
            // SAFETY: `src[..len]` and `dst[dst_off..dst_off + len]` are
            // valid, disjoint ranges for every combination above.
            unsafe { copy_bytes(src.as_ptr(), dst.as_mut_ptr().add(dst_off), len) };
            assert_eq!(&dst[dst_off..dst_off + len], &src[..len], "len {len}");
            assert!(dst[..dst_off].iter().all(|&b| b == 0xa5), "len {len}");
            assert!(dst[dst_off + len..].iter().all(|&b| b == 0xa5), "len {len}");
        }
    }
}

#[test]
fn scan_string_to_close_decodes_and_validates() {
    let clean = b"\"plain\"";
    let value = scan_string_to_close(clean, 0, 6).unwrap();
    assert_eq!(value.as_str(), "plain");
    assert!(matches!(value, Str::Static(_)));

    let long_clean = b"\"0123456789abcdefghij\"";
    let value = scan_string_to_close(long_clean, 0, long_clean.len() - 1).unwrap();
    assert_eq!(value.as_str(), "0123456789abcdefghij");
    assert!(matches!(value, Str::Static(_)));

    let escaped = b"\"a\\n\\u03bb\\uD83D\\uDE00\"";
    let close = escaped.len() - 1;
    let value = scan_string_to_close(escaped, 0, close).unwrap();
    assert_eq!(value.as_str(), "a\n\u{03bb}\u{1f600}");
    assert!(matches!(value, Str::Dynamic(_)));

    let control = b"\"a\nb\"";
    let err = scan_string_to_close(control, 0, 4).unwrap_err();
    assert_eq!(
        err.kind(),
        &ErrorKind::Syntax("control character in string".into())
    );
    assert_eq!(err.offset(), 2);

    let bad = b"\"a\\q\"";
    let err = scan_string_to_close(bad, 0, 4).unwrap_err();
    assert_eq!(err.kind(), &ErrorKind::InvalidEscape);
    assert_eq!(err.offset(), 2);
}

#[test]
fn scan_string_to_close_matches_full_scan_errors() {
    let docs: &[&[u8]] = &[
        b"\"a\\q\"",
        b"\"a\\u12G\"",
        b"\"a\\u12\"",
        b"\"a\\uD800x\"",
        b"\"a\\uDC00\"",
        b"\"a\\uD800\\u0041\"",
        b"\"a\\n\nb\"",
        b"\"\x1f\\n\"",
    ];
    for doc in docs {
        let close = doc.len() - 1;
        let full = scan_string(doc, 0).unwrap_err();
        let bounded = scan_string_to_close(doc, 0, close).unwrap_err();
        assert_eq!(bounded.kind(), full.kind(), "doc {doc:?}");
        assert_eq!(bounded.offset(), full.offset(), "doc {doc:?}");
        assert_eq!(bounded.line(), full.line(), "doc {doc:?}");
        assert_eq!(bounded.column(), full.column(), "doc {doc:?}");
    }
}
