//! Cross-surface error consistency for DOM parsing, serde deserialization, and
//! lazy lookup across single-defect and multi-defect strict-JSON inputs.

#![cfg(feature = "serde")]

use solitary_json::{Error, ErrorKind, MAX_DEPTH, Value, de, from_slice, from_str, get, get_slice};

const PATHS: &[&[&str]] = &[
    &[],
    &["a"],
    &["a", "0"],
    &["0"],
    &["outer", "inner", "0"],
    &["missing"],
];

const SHORT_PATHS: &[&[&str]] = &[&[], &["a"], &["0"]];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KindClass {
    UnexpectedEof,
    InvalidUtf8,
    InvalidNumber,
    InvalidEscape,
    InvalidUnicodeEscape,
    UnterminatedString,
    TrailingCharacters,
    DepthLimitExceeded,
    Syntax,
    Custom,
    Other,
}

fn classify(kind: &ErrorKind) -> KindClass {
    match kind {
        ErrorKind::UnexpectedEof => KindClass::UnexpectedEof,
        ErrorKind::InvalidUtf8 => KindClass::InvalidUtf8,
        ErrorKind::InvalidNumber => KindClass::InvalidNumber,
        ErrorKind::InvalidEscape => KindClass::InvalidEscape,
        ErrorKind::InvalidUnicodeEscape => KindClass::InvalidUnicodeEscape,
        ErrorKind::UnterminatedString => KindClass::UnterminatedString,
        ErrorKind::TrailingCharacters => KindClass::TrailingCharacters,
        ErrorKind::DepthLimitExceeded => KindClass::DepthLimitExceeded,
        ErrorKind::Syntax(_) => KindClass::Syntax,
        ErrorKind::Custom(_) => KindClass::Custom,
        _ => KindClass::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    class: KindClass,
    kind: ErrorKind,
    offset: usize,
    line: usize,
    column: usize,
}

impl Snapshot {
    fn of(error: &Error) -> Self {
        Self {
            class: classify(error.kind()),
            kind: error.kind().clone(),
            offset: error.offset(),
            line: error.line(),
            column: error.column(),
        }
    }

    fn matches_class_and_location(&self, other: &Self) -> bool {
        self.class == other.class
            && self.offset == other.offset
            && self.line == other.line
            && self.column == other.column
    }

    /// Stage 1 validates the whole byte stream before stage 2 walks structure:
    /// unterminated strings and bytes outside the structural/token/whitespace
    /// alphabet abort the DOM and lazy paths before structural errors that the
    /// streaming serde path can report first. Trailing non-token bytes after a
    /// complete root agree exactly across surfaces; this allowance covers
    /// multi-defect inputs and unterminated strings in trailing data.
    fn is_stage1_global(&self) -> bool {
        match &self.kind {
            ErrorKind::UnterminatedString => true,
            ErrorKind::Syntax(message) => &**message == "unexpected character",
            _ => false,
        }
    }
}

fn located(kind: ErrorKind, offset: usize, line: usize, column: usize) -> Snapshot {
    Snapshot {
        class: classify(&kind),
        kind,
        offset,
        line,
        column,
    }
}

type Outcome = Result<(), Snapshot>;

fn map_outcome<T>(result: Result<T, Error>) -> Outcome {
    result.map(|_| ()).map_err(|error| Snapshot::of(&error))
}

fn dom_str(src: &str) -> Outcome {
    map_outcome(from_str(src))
}

fn dom_slice(bytes: &[u8]) -> Outcome {
    map_outcome(from_slice(bytes))
}

fn serde_str(src: &str) -> Outcome {
    map_outcome(de::from_str::<Value>(src))
}

fn serde_slice(bytes: &[u8]) -> Outcome {
    map_outcome(de::from_slice::<Value>(bytes))
}

fn lazy_str(src: &str, path: &[&str]) -> Outcome {
    map_outcome(get(src, path))
}

fn lazy_slice(bytes: &[u8], path: &[&str]) -> Outcome {
    map_outcome(get_slice(bytes, path))
}

/// Whether serde's outcome may differ from the DOM outcome.
///
/// On non-stage-1-global failures serde must match the DOM classification and
/// location. Syntax message wording differs between the streaming and
/// structural parsers, so `KindClass` is the cross-surface classification.
/// When the DOM aborts in stage 1 on a later defect, serde may report an
/// earlier error on a multi-defect input (documented in `de_dom_parity` and in
/// `multidefect_stage1_differences_are_explicit`).
fn serde_consistent(dom: &Outcome, serde: &Outcome) -> bool {
    match (dom, serde) {
        (Ok(()), Ok(())) => true,
        (Err(dom_err), Err(serde_err)) => {
            dom_err.matches_class_and_location(serde_err) || dom_err.is_stage1_global()
        },
        _ => false,
    }
}

fn check_core_surfaces(src: &str, paths: &[&[&str]], context: &str) -> (Outcome, Outcome) {
    let dom = dom_str(src);
    let dom_bytes = dom_slice(src.as_bytes());
    assert_eq!(dom_bytes, dom, "{context}: from_slice differs for {src:?}");

    let serde = serde_str(src);
    let serde_bytes = serde_slice(src.as_bytes());
    assert_eq!(
        serde_bytes, serde,
        "{context}: de::from_slice differs for {src:?}"
    );
    assert!(
        serde_consistent(&dom, &serde),
        "{context}: serde outcome {serde:?} differs from DOM {dom:?} for {src:?}"
    );

    for &path in paths {
        let lazy = lazy_str(src, path);
        assert_eq!(
            lazy, dom,
            "{context}: get path {path:?} differs from DOM for {src:?}"
        );
        let lazy_bytes = lazy_slice(src.as_bytes(), path);
        assert_eq!(
            lazy_bytes, dom,
            "{context}: get_slice path {path:?} differs from DOM for {src:?}"
        );
    }
    (dom, serde)
}

fn assert_core_surfaces_exact(src: &str, expected: &Outcome, context: &str) {
    let (dom, serde) = check_core_surfaces(src, PATHS, context);
    assert_eq!(&dom, expected, "{context}: DOM outcome for {src:?}");
    assert_eq!(&serde, expected, "{context}: serde outcome for {src:?}");
}

fn check_slice_surfaces(bytes: &[u8], paths: &[&[&str]], context: &str) -> (Outcome, Outcome) {
    let dom = dom_slice(bytes);
    for &path in paths {
        let lazy = lazy_slice(bytes, path);
        assert_eq!(
            lazy, dom,
            "{context}: get_slice path {path:?} differs from from_slice for {bytes:?}"
        );
    }
    let serde = serde_slice(bytes);
    assert!(
        serde_consistent(&dom, &serde),
        "{context}: de::from_slice outcome {serde:?} differs from DOM {dom:?} for {bytes:?}"
    );
    (dom, serde)
}

fn assert_root_accessors_match_dom(src: &str) {
    let dom = from_str(src).unwrap_or_else(|e| panic!("DOM rejected {src:?}: {e:?}"));
    let serde_value =
        de::from_str::<Value>(src).unwrap_or_else(|e| panic!("serde rejected {src:?}: {e:?}"));
    let lazy = get(src, &[]).unwrap().unwrap();

    assert_eq!(lazy.is_null(), dom.is_null(), "{src:?}");
    assert_eq!(lazy.is_bool(), dom.is_bool(), "{src:?}");
    assert_eq!(lazy.is_number(), dom.is_number(), "{src:?}");
    assert_eq!(lazy.is_str(), dom.is_str(), "{src:?}");
    assert_eq!(lazy.is_array(), dom.is_array(), "{src:?}");
    assert_eq!(lazy.is_object(), dom.is_object(), "{src:?}");
    assert_eq!(lazy.as_bool(), dom.as_bool(), "{src:?}");
    assert_eq!(lazy.as_i64(), dom.as_i64(), "{src:?}");
    assert_eq!(lazy.as_u64(), dom.as_u64(), "{src:?}");
    assert_eq!(lazy.as_str(), dom.as_str(), "{src:?}");
    match (lazy.as_f64(), dom.as_f64()) {
        (Some(lazy), Some(dom)) => assert_eq!(lazy.to_bits(), dom.to_bits(), "{src:?}"),
        (lazy, dom) => assert_eq!(lazy, dom, "{src:?}"),
    }

    assert_eq!(serde_value.is_null(), dom.is_null(), "{src:?}");
    assert_eq!(serde_value.as_bool(), dom.as_bool(), "{src:?}");
    assert_eq!(serde_value.as_i64(), dom.as_i64(), "{src:?}");
    assert_eq!(serde_value.as_u64(), dom.as_u64(), "{src:?}");
    assert_eq!(serde_value.as_str(), dom.as_str(), "{src:?}");
    match (serde_value.as_f64(), dom.as_f64()) {
        (Some(serde), Some(dom)) => assert_eq!(serde.to_bits(), dom.to_bits(), "{src:?}"),
        (serde, dom) => assert_eq!(serde, dom, "{src:?}"),
    }
}

#[test]
fn curated_structural_syntax_errors_agree() {
    let cases = [
        "",
        " ",
        "\t\r\n",
        "{",
        "[",
        "}",
        "]",
        ",",
        ":",
        "{\"a\":1",
        "{\"a\"",
        "{\"a\"}",
        "{\"a\":}",
        "{\"a\" 1}",
        "{\"a\":1,}",
        "{\"a\":1,,\"b\":2}",
        "{\"a\":1 \"b\":2}",
        "{a:1}",
        "{'a':1}",
        "{1:2}",
        "{\"a\"::1}",
        "{\"a\"::}",
        "{\"a\" : [}",
        "[1,]",
        "[,]",
        "[,1]",
        "[1,,2]",
        "[1 2]",
        "[1:2]",
        "[1}",
        "[1,}",
        "[}",
        "[::]",
        "{]",
        "{\"a\":1]",
        "[]:",
        "[1,2]]",
        "{\"a\":1}}",
        "[1,2}",
        "{\"a\":1] extra",
        "[1",
        "[1, true",
        "{\"a\":{\"b\":1}",
        "{\"a\":[1,2}",
        "[1,2,3",
        "[\"a\", true, null, 1.5,]",
        "[\"a\" \"b\"]",
        "[1,2,3,\n]",
        "[1\n2]",
        "{\"a\":1\n\"b\":2}",
        "{\"a\"\n1}",
        "[1\n,]",
        "{,}",
        "{,\"a\":1}",
        "{\"a\":1,,}",
        "{\"a\":{\"b\":1,},\"c\":2}",
        "// x\n1",
        "/* c */ 1",
        "{\"a\":1 // c\n}",
        "1 # comment",
    ];
    for &src in &cases {
        let _ = check_core_surfaces(src, PATHS, "structural");
    }
}

#[test]
fn curated_string_and_escape_errors_agree() {
    let cases = [
        "\"",
        "\"abc",
        "\"abc\\",
        "\"a\\q\"",
        "\"a\\q",
        "\"\\x\"",
        "\"\\a\"",
        "\"\\v\"",
        "\"\\0\"",
        "\"\\'\"",
        "\"\\8\"",
        "\"\\ \"",
        "\"\\u\"",
        "\"\\u1\"",
        "\"\\u12\"",
        "\"\\u123\"",
        "\"\\u12G4\"",
        "\"\\uZZZZ\"",
        "\"\\u{41}\"",
        "\"\\uD800\"",
        "\"\\uDBFF\"",
        "\"\\uDC00\"",
        "\"\\uDFFF\"",
        "\"\\uD800\\u0041\"",
        "\"\\uD800\\uD800\"",
        "\"\\uD800\\uDBFF\"",
        "\"\\uD800\\n\"",
        "\"\\uD800x\"",
        "\"\\uD800\\\"",
        "\"\\uDC00\\uD800\"",
        "\"\\uD800\\u12\"",
        "\"a\\u12",
        "\"\\uD800\\u12",
        "\"a\nb\"",
        "\"a\rb\"",
        "\"a\tb\"",
        "\"a\u{0}b\"",
        "\"a\u{1f}b\"",
        "[\"a\nb\"]",
        "{\"a\nb\":1}",
        "{\"a\":\"x\ny\"}",
        "[\"\\q\"]",
        "{\"\\q\":1}",
        "{\"\\u12\":1}",
        "{\"\\uD800\":1}",
        "{\"a\tb\":1}",
        "\"\\uD83D\\uDE00\"x",
    ];
    for &src in &cases {
        let _ = check_core_surfaces(src, PATHS, "string");
    }
}

#[test]
fn curated_valid_strings_agree_and_lazy_accessors_match_dom() {
    let cases = [
        r#""""#,
        r#""abc""#,
        r#""\"\\\/\b\f\n\r\tA""#,
        "\"é😀\"",
        "\"a\u{7f}b\"",
        r#""\u0000""#,
        r#""\uD83D\uDE00""#,
        r#""\uD800\uDC00""#,
        r#""a\u0062""#,
    ];
    for &src in &cases {
        let (dom, serde) = check_core_surfaces(src, PATHS, "valid string");
        assert_eq!(dom, Ok(()), "{src:?}");
        assert_eq!(serde, Ok(()), "{src:?}");
        assert_root_accessors_match_dom(src);
    }
}

#[test]
fn curated_number_and_literal_errors_agree() {
    let invalid = [
        "01",
        "00",
        "-01",
        "+1",
        "+0",
        ".5",
        "-.5",
        "1.",
        "-1.",
        "1.e2",
        "1e",
        "1e+",
        "1e-",
        "1e309",
        "-1e309",
        "1E309",
        "1e400",
        "1e99999999999999999999",
        "0x10",
        "0x1",
        "0b1",
        "0o1",
        "1_000",
        "1e1e1",
        "--1",
        "-",
        "+",
        "-+1",
        "1..2",
        "1.2.3",
        "1e+1.2",
        "1e1x",
        "1x",
        "0e0x",
        "00.1",
        "-00",
        "NaN",
        "Infinity",
        "-Infinity",
        "inf",
        "tru",
        "truex",
        "truefalse",
        "truetrue",
        "fals",
        "falsee",
        "nul",
        "nullx",
        "nulll",
        "TRUE",
        "Null",
        "False",
        "undefined",
        "nan",
        "True",
        "true false",
        "1 2",
        "[]x",
        "{}x",
        "\"a\"x",
        "1,",
        "1]",
        "1}",
        "true,",
    ];
    for &src in &invalid {
        let _ = check_core_surfaces(src, PATHS, "number/literal");
    }

    let mut huge_overflow = "9".repeat(400);
    let _ = check_core_surfaces(&huge_overflow, PATHS, "huge integer overflow");
    huge_overflow.push('0');
    let _ = check_core_surfaces(&huge_overflow, PATHS, "huge integer overflow");
}

#[test]
fn valid_number_edges_agree_and_lazy_accessors_match_dom() {
    let cases = [
        "0",
        "-0",
        "-0.0",
        "-0e0",
        "0e0",
        "1e10",
        "1e-400",
        "-1e-400",
        "0e99999999999999999999",
        "5e-324",
        "1.7976931348623157e308",
        "9007199254740993",
        "9007199254740993.0",
        "18446744073709551615",
        "18446744073709551616",
        "-9223372036854775808",
        "-9223372036854775809",
        "1e0",
        "1E+0",
    ];
    for &src in &cases {
        let (dom, serde) = check_core_surfaces(src, PATHS, "valid number");
        assert_eq!(dom, Ok(()), "{src:?}");
        assert_eq!(serde, Ok(()), "{src:?}");
        assert_root_accessors_match_dom(src);
    }
    let finite_huge = "9".repeat(300);
    let (dom, serde) = check_core_surfaces(&finite_huge, PATHS, "finite huge integer");
    assert_eq!(dom, Ok(()));
    assert_eq!(serde, Ok(()));
    assert_root_accessors_match_dom(&finite_huge);

    // Float overflow is InvalidNumber at the literal start on every surface.
    let array = "[1, 1e309]";
    let (dom, serde) = check_core_surfaces(array, PATHS, "overflow in array");
    let dom_err = dom.unwrap_err();
    assert_eq!(dom_err.kind, ErrorKind::InvalidNumber);
    assert_eq!((dom_err.offset, dom_err.line, dom_err.column), (4, 1, 5));
    assert_eq!(serde, Err(dom_err));

    let multiline = "{\n  \"a\": 1,\n  \"bad\": 1e309\n}";
    let (dom, serde) = check_core_surfaces(multiline, PATHS, "multiline overflow");
    let dom_err = dom.unwrap_err();
    assert_eq!(dom_err.kind, ErrorKind::InvalidNumber);
    assert_eq!(dom_err.offset, multiline.find("1e309").unwrap());
    assert_eq!((dom_err.line, dom_err.column), (3, 10));
    assert_eq!(serde, Err(dom_err));
}

#[test]
fn whitespace_bom_nbsp_and_control_errors_agree() {
    let cases = [
        "\u{feff}1",
        "\u{a0}1",
        "\u{2028}1",
        "\u{85}1",
        "\u{b}1",
        "\u{c}1",
        "\u{0}1",
        "\u{1f}1",
        "\u{7f}1",
        " \u{feff} 1",
        "[\u{feff}1]",
        "[1\u{a0}]",
        "{\u{a0}\"a\":1}",
        "{\"a\":\u{b}1}",
        "[1\u{0}]",
        "[1,\u{feff}2]",
        "{\"a\":1,\u{a0}\"b\":2}",
        "\u{feff}true",
        "\u{b}null",
        "\u{feff}{}",
    ];
    for &src in &cases {
        let _ = check_core_surfaces(src, PATHS, "whitespace/control");
    }
}

#[test]
fn trailing_non_token_bytes_agree_across_surfaces() {
    let cases = [
        ("true\u{e9}", 4, 1, 5),
        ("true\u{0}", 4, 1, 5),
        ("true\u{1}", 4, 1, 5),
        ("true\u{1f}", 4, 1, 5),
        ("true\u{7f}", 4, 1, 5),
        ("true\u{80}", 4, 1, 5),
        ("true\u{a0}", 4, 1, 5),
        ("true\u{feff}", 4, 1, 5),
        ("true\u{2028}", 4, 1, 5),
        ("true\u{b}", 4, 1, 5),
        ("true\u{c}", 4, 1, 5),
        ("true \u{e9}", 5, 1, 6),
        ("true\n\u{e9}", 5, 2, 1),
        ("true\r\n\u{e9}", 6, 2, 1),
        ("[]\u{e9}", 2, 1, 3),
        ("{}\u{1}", 2, 1, 3),
        ("1\u{e9}", 1, 1, 2),
        ("\"a\"\u{e9}", 3, 1, 4),
        ("null\u{e9}", 4, 1, 5),
        ("[1]\u{feff}", 3, 1, 4),
        ("[] \u{e9}", 3, 1, 4),
        ("true x\u{e9}", 6, 1, 7),
        ("true\n@\u{e9}", 6, 2, 2),
        ("[] x\u{1}", 4, 1, 5),
        ("true \"x\"\u{e9}", 8, 1, 9),
        ("true \"x\\q\"\u{1}", 10, 1, 11),
        ("true \"a\u{e9}b\"\u{1}", 11, 1, 12),
        ("true \"x\" \u{feff}", 9, 1, 10),
        ("true\u{e9} \n", 4, 1, 5),
    ];
    for (src, offset, line, column) in cases {
        let expected = Err(located(
            ErrorKind::Syntax("unexpected character".into()),
            offset,
            line,
            column,
        ));
        assert_core_surfaces_exact(src, &expected, "trailing non-token");
    }
}

#[test]
fn trailing_non_token_byte_error_kind_is_consistent_across_surfaces() {
    for src in [
        "true\u{e9}",
        "true\u{1}",
        "[]\u{feff}",
        "1\u{a0}",
        "true\n@\u{e9}",
        "true x\u{e9}",
        "true \"x\"\u{e9}",
    ] {
        let dom = dom_str(src);
        assert!(dom.is_err(), "{src:?}");
        assert_eq!(dom_slice(src.as_bytes()), dom, "{src:?}");
        assert_eq!(lazy_str(src, &[]), dom, "{src:?}");
        assert_eq!(lazy_slice(src.as_bytes(), &["a"]), dom, "{src:?}");
        assert_eq!(serde_str(src), dom, "{src:?}");
        assert_eq!(serde_slice(src.as_bytes()), dom, "{src:?}");
    }
}

#[test]
fn trailing_stage1_valid_content_agrees_across_surfaces() {
    for src in ["true ", "true \t\r\n", "[1]  \n", "{} \t", "\"a\"\n"] {
        assert_core_surfaces_exact(src, &Ok(()), "trailing whitespace");
    }

    let trailing = [
        ("true x", 5, 1, 6),
        ("1 2", 2, 1, 3),
        ("[]]", 2, 1, 3),
        ("{}x", 2, 1, 3),
        ("[] ]", 3, 1, 4),
        ("true\n@", 5, 2, 1),
        ("true\n\n  x", 8, 3, 3),
        ("true \"x\"", 5, 1, 6),
        ("null,", 4, 1, 5),
        ("\"a\" \"b\"", 4, 1, 5),
        ("[] [1]", 3, 1, 4),
        ("true \"valid\\q\"", 5, 1, 6),
        ("true \"a\u{e9}b\"", 5, 1, 6),
        ("true \"a\u{1}b\"", 5, 1, 6),
    ];
    for (src, offset, line, column) in trailing {
        let expected = Err(located(ErrorKind::TrailingCharacters, offset, line, column));
        assert_core_surfaces_exact(src, &expected, "trailing valid content");
    }

    let adjacent = [
        ("truex", ErrorKind::Syntax("unknown literal".into()), 0),
        ("truefalse", ErrorKind::Syntax("unknown literal".into()), 0),
        ("true1", ErrorKind::Syntax("unknown literal".into()), 0),
        ("null_", ErrorKind::Syntax("unknown literal".into()), 0),
        ("1x", ErrorKind::InvalidNumber, 0),
        ("[]x", ErrorKind::TrailingCharacters, 2),
        ("\"a\"x", ErrorKind::TrailingCharacters, 3),
    ];
    for (src, kind, offset) in adjacent {
        let expected = Err(located(kind, offset, 1, offset + 1));
        assert_core_surfaces_exact(src, &expected, "root token boundary");
    }
}

#[test]
fn multidefect_stage1_differences_are_explicit() {
    let cases: &[(&str, Snapshot, Snapshot)] = &[
        (
            "\"a\\q",
            Snapshot {
                class: KindClass::UnterminatedString,
                kind: ErrorKind::UnterminatedString,
                offset: 0,
                line: 1,
                column: 1,
            },
            Snapshot {
                class: KindClass::InvalidEscape,
                kind: ErrorKind::InvalidEscape,
                offset: 2,
                line: 1,
                column: 3,
            },
        ),
        (
            "\"a\\u12",
            Snapshot {
                class: KindClass::UnterminatedString,
                kind: ErrorKind::UnterminatedString,
                offset: 0,
                line: 1,
                column: 1,
            },
            Snapshot {
                class: KindClass::InvalidUnicodeEscape,
                kind: ErrorKind::InvalidUnicodeEscape,
                offset: 2,
                line: 1,
                column: 3,
            },
        ),
        (
            "{1: \"abc",
            Snapshot {
                class: KindClass::UnterminatedString,
                kind: ErrorKind::UnterminatedString,
                offset: 4,
                line: 1,
                column: 5,
            },
            Snapshot {
                class: KindClass::Syntax,
                kind: ErrorKind::Syntax("key must be a string".into()),
                offset: 1,
                line: 1,
                column: 2,
            },
        ),
        (
            "[1 2 \"abc",
            Snapshot {
                class: KindClass::UnterminatedString,
                kind: ErrorKind::UnterminatedString,
                offset: 5,
                line: 1,
                column: 6,
            },
            Snapshot {
                class: KindClass::Syntax,
                kind: ErrorKind::Syntax("expected ',' or ']'".into()),
                offset: 3,
                line: 1,
                column: 4,
            },
        ),
        (
            "{1: \u{e9}}",
            Snapshot {
                class: KindClass::Syntax,
                kind: ErrorKind::Syntax("unexpected character".into()),
                offset: 4,
                line: 1,
                column: 5,
            },
            Snapshot {
                class: KindClass::Syntax,
                kind: ErrorKind::Syntax("key must be a string".into()),
                offset: 1,
                line: 1,
                column: 2,
            },
        ),
        (
            "{1: \"a\\q",
            Snapshot {
                class: KindClass::UnterminatedString,
                kind: ErrorKind::UnterminatedString,
                offset: 4,
                line: 1,
                column: 5,
            },
            Snapshot {
                class: KindClass::Syntax,
                kind: ErrorKind::Syntax("key must be a string".into()),
                offset: 1,
                line: 1,
                column: 2,
            },
        ),
        (
            "true \"abc",
            Snapshot {
                class: KindClass::UnterminatedString,
                kind: ErrorKind::UnterminatedString,
                offset: 5,
                line: 1,
                column: 6,
            },
            Snapshot {
                class: KindClass::TrailingCharacters,
                kind: ErrorKind::TrailingCharacters,
                offset: 5,
                line: 1,
                column: 6,
            },
        ),
        (
            "true x \"abc",
            Snapshot {
                class: KindClass::UnterminatedString,
                kind: ErrorKind::UnterminatedString,
                offset: 7,
                line: 1,
                column: 8,
            },
            Snapshot {
                class: KindClass::TrailingCharacters,
                kind: ErrorKind::TrailingCharacters,
                offset: 5,
                line: 1,
                column: 6,
            },
        ),
    ];
    for (src, dom_expected, serde_expected) in cases {
        assert_eq!(dom_str(src), Err(dom_expected.clone()), "{src:?}");
        assert_eq!(
            dom_slice(src.as_bytes()),
            Err(dom_expected.clone()),
            "{src:?}"
        );
        for path in [&[][..], &["a"][..], &["0"][..]] {
            assert_eq!(
                lazy_str(src, path),
                Err(dom_expected.clone()),
                "{src:?} path {path:?}"
            );
            assert_eq!(
                lazy_slice(src.as_bytes(), path),
                Err(dom_expected.clone()),
                "{src:?} slice path {path:?}"
            );
        }
        assert_eq!(serde_str(src), Err(serde_expected.clone()), "{src:?}");
        assert_eq!(
            serde_slice(src.as_bytes()),
            Err(serde_expected.clone()),
            "{src:?}"
        );
    }

    // Closed malformed strings remain single-defect and align exactly.
    for (src, kind, offset) in [
        ("\"a\\q\"", ErrorKind::InvalidEscape, 2),
        ("\"\\q\"", ErrorKind::InvalidEscape, 1),
        ("\"\\u12\"", ErrorKind::InvalidUnicodeEscape, 1),
        ("\"\\uD800\\u0041\"", ErrorKind::InvalidUnicodeEscape, 1),
    ] {
        let expected = Snapshot {
            class: classify(&kind),
            kind,
            offset,
            line: 1,
            column: offset + 1,
        };
        assert_eq!(dom_str(src), Err(expected.clone()), "{src:?}");
        assert_eq!(lazy_str(src, &[]), Err(expected.clone()), "{src:?}");
        assert_eq!(serde_str(src), Err(expected), "{src:?}");
    }
}

#[test]
fn invalid_utf8_slice_surfaces_agree() {
    let cases: &[&[u8]] = &[
        b"\xff",
        b"\x80",
        b"\"abc\xff\"",
        b"{\"a\":1}\xff",
        b"{\"a\":1}\n\xff",
        b"\xc3",
        b"\xe2\x82",
        b"\xf0\x9f\x98",
        b"\xc0\xaf",
        b"\xed\xa0\x80",
        b"{\n  \"a\": \"\xff\"\n}",
        b"{1: \xff}",
        b"[1, \xff",
    ];
    for &bytes in cases {
        let (dom, serde) = check_slice_surfaces(bytes, PATHS, "invalid utf8");
        let dom_err = dom.unwrap_err();
        let valid_up_to = std::str::from_utf8(bytes)
            .expect_err("test byte input is invalid UTF-8")
            .valid_up_to();
        assert_eq!(dom_err.kind, ErrorKind::InvalidUtf8, "{bytes:?}");
        assert_eq!(dom_err.offset, valid_up_to, "{bytes:?}");
        assert_eq!(serde, Err(dom_err), "{bytes:?}");
    }

    let newline = b"{\"a\":1}\n\xff";
    let newline_err = dom_slice(newline).unwrap_err();
    assert_eq!(
        (newline_err.offset, newline_err.line, newline_err.column),
        (8, 2, 1)
    );
    let inside_array = b"[\n1,\n\xff]";
    let array_err = dom_slice(inside_array).unwrap_err();
    assert_eq!(
        (array_err.offset, array_err.line, array_err.column),
        (5, 3, 1)
    );

    let valid = "{\"a\":\"é😀\",\"b\":[1]}".as_bytes();
    let (dom, serde) = check_slice_surfaces(valid, PATHS, "valid utf8 bytes");
    assert_eq!(dom, Ok(()));
    assert_eq!(serde, Ok(()));
    assert_eq!(
        get_slice(valid, &["a"]).unwrap().unwrap().as_str(),
        Some("é😀")
    );
}

#[test]
fn unicode_seed_truncations_match_slice_surfaces() {
    let seed = "\"é😀\\u0041\"";
    for end in 0..=seed.len() {
        let bytes = &seed.as_bytes()[..end];
        let context = format!("unicode truncation {end}");
        let (dom, serde) = check_slice_surfaces(bytes, PATHS, &context);
        match std::str::from_utf8(bytes) {
            Ok(src) => {
                let (str_dom, str_serde) = check_core_surfaces(src, PATHS, &context);
                assert_eq!(str_dom, dom, "end {end}");
                assert_eq!(str_serde, serde, "end {end}");
            },
            Err(utf8_error) => {
                let dom_err = dom.unwrap_err();
                assert_eq!(dom_err.kind, ErrorKind::InvalidUtf8, "end {end}");
                assert_eq!(dom_err.offset, utf8_error.valid_up_to(), "end {end}");
                assert_eq!(serde, Err(dom_err), "end {end}");
            },
        }
    }
}

#[test]
fn ascii_seed_truncations_match_core_surfaces() {
    let seeds = [
        r#"{"a":[1,true,null,"x"],"b":{"c":-1.5e+2}}"#,
        "[\"\\u0041\", \"\\uD83D\\uDE00\"]",
        " { \"a\" : 1 , \"b\" : [ ] } ",
        "{\n  \"a\": 1,\n  \"b\": [2, 3]\n}\n",
        "{\"a\\u0062\":1,\"a\\n\":2}",
    ];
    for (index, seed) in seeds.iter().enumerate() {
        for end in 0..=seed.len() {
            let src = &seed[..end];
            let context = format!("ascii truncation seed {index} end {end}");
            let (dom, serde) = check_core_surfaces(src, PATHS, &context);
            if let (Err(dom_err), Err(serde_err)) = (&dom, &serde)
                && !dom_err.matches_class_and_location(serde_err)
            {
                assert_eq!(
                    dom_err.kind,
                    ErrorKind::UnterminatedString,
                    "{context}: unexpected serde divergence for {src:?}: DOM {dom_err:?} serde \
                     {serde_err:?}"
                );
            }
        }
    }
}

#[test]
fn dangling_backslash_at_eof_aligns_across_surfaces() {
    let dangling = [
        "\"abc\\",
        "\"a\\\\",
        "\"a\\\\\\",
        "\"\\\\",
        "\"\\\\\\",
        "[\"ok\",\"x\\",
        "{\"a\":\"x\\",
        "{\"a\\",
        "{\"a\":\"x\\\\",
        "{\n  \"a\": \"x\\",
    ];
    for &src in &dangling {
        let context = "dangling backslash";
        let (dom, serde) = check_core_surfaces(src, PATHS, context);
        let expected_open = src.rfind('"').unwrap();
        assert_eq!(dom, serde, "{src:?}");
        let dom_err = dom.unwrap_err();
        assert_eq!(dom_err.kind, ErrorKind::UnterminatedString, "{src:?}");
        assert_eq!(dom_err.offset, expected_open, "{src:?}");
        for path in SHORT_PATHS {
            assert_eq!(lazy_str(src, path), Err(dom_err.clone()), "{src:?}");
        }
    }

    for run in 0..=6_usize {
        let slashes = "\\".repeat(run);
        let closed = format!("\"a{slashes}\"");
        let context = format!("backslash run {run}");
        let (dom, serde) = check_core_surfaces(&closed, SHORT_PATHS, &context);
        if run % 2 == 0 {
            assert_eq!(dom, Ok(()), "{closed:?}");
            assert_eq!(serde, Ok(()), "{closed:?}");
            let expected = format!("a{}", "\\".repeat(run / 2));
            assert_eq!(
                get(&closed, &[]).unwrap().unwrap().as_str(),
                Some(expected.as_str()),
                "{closed:?}"
            );
        } else {
            assert_eq!(dom, serde, "{closed:?}");
            let dom_err = dom.unwrap_err();
            assert_eq!(dom_err.kind, ErrorKind::UnterminatedString, "{closed:?}");
            assert_eq!(dom_err.offset, 0, "{closed:?}");
        }
    }

    for run in 1..=5_usize {
        let open = format!("\"a{}", "\\".repeat(run));
        let context = format!("unclosed backslash run {run}");
        let (dom, serde) = check_core_surfaces(&open, SHORT_PATHS, &context);
        assert_eq!(dom, serde, "{open:?}");
        let dom_err = dom.unwrap_err();
        assert_eq!(dom_err.kind, ErrorKind::UnterminatedString, "{open:?}");
        assert_eq!(dom_err.offset, 0, "{open:?}");
    }
}

#[test]
fn escaped_and_duplicate_keys_agree() {
    let valid = "{\n  \"a\": 1,\n  \"\\u0061\": 2,\n  \"nested\": {\"a\": 3, \"a\": 4}\n}";
    let (dom, serde) = check_core_surfaces(valid, PATHS, "duplicate/escaped keys");
    assert_eq!(dom, Ok(()));
    assert_eq!(serde, Ok(()));
    let dom_value = from_str(valid).unwrap();
    assert_eq!(dom_value["a"], Value::U64(2));
    assert_eq!(dom_value["nested"]["a"], Value::U64(4));
    let serde_value: Value = de::from_str(valid).unwrap();
    assert_eq!(serde_value["a"], Value::U64(2));
    assert_eq!(serde_value["nested"]["a"], Value::U64(4));
    assert_eq!(
        get(valid, &["a"]).unwrap().unwrap().as_u64(),
        Some(2),
        "escaped duplicate key resolves to last value"
    );
    assert_eq!(
        get_slice(valid.as_bytes(), &["nested", "a"])
            .unwrap()
            .unwrap()
            .as_u64(),
        Some(4)
    );

    let invalid_keys = [
        "{\"\\q\":1}",
        "{\"\\u12\":1}",
        "{\"\\uD800\":1}",
        "{\"a\tb\":1}",
        "{\"a\":1,\"bad\\q\":2}",
        "{\"bad\\q\":1,\"a\":2}",
        "{\"\\u0061\":1,\"a\":\"\\uD800\"}",
        "{\"a\":1,\"nested\":{\"\\q\":2}}",
    ];
    for &src in &invalid_keys {
        let _ = check_core_surfaces(src, PATHS, "invalid key");
    }

    let crlf = "{\r\n  \"a\": 1,\r\n  \"bad\\q\": 2\r\n}";
    let (dom, serde) = check_core_surfaces(crlf, PATHS, "crlf key error");
    let dom_err = dom.unwrap_err();
    assert_eq!(dom_err.kind, ErrorKind::InvalidEscape);
    assert_eq!(dom_err.offset, crlf.find("\\q").unwrap());
    assert_eq!((dom_err.line, dom_err.column), (3, 7));
    assert_eq!(serde, Err(dom_err));
}

#[test]
fn errors_before_and_after_selected_target_agree() {
    let paths: &[&[&str]] = &[&[], &["a"], &["a", "0"], &["nested", "ok"], &["missing"]];
    let docs = [
        "{\"a\":1,\"bad\":\"\\q\"}",
        "{\"bad\":\"\\q\",\"a\":1}",
        "{\"a\":1,\"bad\":[1,]}",
        "{\"a\":1,\"bad\":{\"x\" 2}}",
        "{\"a\":1,\"bad\":1e309}",
        "{\"a\":1,\"bad\":truefalse}",
        "{\"a\":1} x",
        "{\"a\":1,\"b\":2}garbage",
        "{\"nested\":{\"ok\":[1,2]},\"bad\":\"\\uD800\"}",
        "{\"bad\":\"\\uD800\",\"nested\":{\"ok\":[1,2]}}",
    ];
    for &src in &docs {
        let (dom, serde) = check_core_surfaces(src, paths, "before/after target");
        assert!(dom.is_err(), "{src:?}");
        assert!(serde.is_err(), "{src:?}");
    }
}

#[test]
fn depth_limit_and_error_after_target_agree_under_large_stack() {
    let handle = std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let max = format!("{}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
            let (dom, serde) = check_core_surfaces(&max, SHORT_PATHS, "depth max");
            assert_eq!(dom, Ok(()));
            assert_eq!(serde, Ok(()));
            let deep_path = vec!["0"; MAX_DEPTH];
            assert_eq!(get(&max, &deep_path).unwrap().unwrap().raw(), "0");

            let too_deep = format!(
                "{}0{}",
                "[".repeat(MAX_DEPTH + 1),
                "]".repeat(MAX_DEPTH + 1)
            );
            let (dom, serde) = check_core_surfaces(&too_deep, SHORT_PATHS, "depth too deep");
            let dom_err = dom.unwrap_err();
            assert_eq!(dom_err.kind, ErrorKind::DepthLimitExceeded);
            assert_eq!(dom_err.offset, MAX_DEPTH);
            assert_eq!((dom_err.line, dom_err.column), (1, MAX_DEPTH + 1));
            assert_eq!(serde, Err(dom_err));

            let mixed = format!(
                "{{\"x\":{}{}}}",
                "[".repeat(MAX_DEPTH),
                "]".repeat(MAX_DEPTH)
            );
            let (dom, serde) = check_core_surfaces(&mixed, SHORT_PATHS, "mixed depth too deep");
            let dom_err = dom.unwrap_err();
            assert_eq!(dom_err.kind, ErrorKind::DepthLimitExceeded);
            assert_eq!(dom_err.offset, 5 + MAX_DEPTH - 1);
            assert_eq!(serde, Err(dom_err));

            let after_target = format!(
                "{{\"a\":1,\"deep\":{}{}}}",
                "[".repeat(MAX_DEPTH),
                "]".repeat(MAX_DEPTH)
            );
            let (dom, serde) =
                check_core_surfaces(&after_target, SHORT_PATHS, "depth error after target");
            let dom_err = dom.unwrap_err();
            assert_eq!(dom_err.kind, ErrorKind::DepthLimitExceeded);
            assert_eq!(serde, Err(dom_err.clone()));
            assert_eq!(lazy_str(&after_target, &["a"]), Err(dom_err));
        })
        .expect("spawn depth test thread");
    handle.join().expect("depth test thread panicked");
}

#[test]
fn lazy_value_accessors_on_valid_selected_values_match_dom() {
    let cases: &[(&str, &[&str], &str)] = &[
        ("true", &[], "true"),
        ("null", &[], "null"),
        (" -0 ", &[], "-0"),
        (" -0.0 ", &[], "-0.0"),
        (" 1e-400 ", &[], "1e-400"),
        ("{\"a\":\"x\\n\\u0041\"}", &["a"], "\"x\\n\\u0041\""),
        ("{\"a\":{\"b\":[1,2]}}", &["a", "b", "1"], "2"),
        ("{\"a\":\"\\uD83D\\uDE00\"}", &["a"], "\"\\uD83D\\uDE00\""),
    ];
    for &(src, path, raw) in cases {
        let _ = check_core_surfaces(src, PATHS, "lazy selected value");
        let lazy = get(src, path).unwrap().unwrap();
        assert_eq!(lazy.raw(), raw, "{src:?} path {path:?}");
        assert_eq!(
            lazy.raw(),
            get_slice(src.as_bytes(), path).unwrap().unwrap().raw(),
            "{src:?} path {path:?}"
        );
    }

    let escaped = get("{\"a\":\"x\\n\\u0041\"}", &["a"]).unwrap().unwrap();
    assert_eq!(escaped.as_str(), Some("x\nA"));
    let negative_zero = get("-0", &[]).unwrap().unwrap();
    assert_eq!(negative_zero.as_i64(), Some(0));
    assert_eq!(negative_zero.as_u64(), Some(0));
    assert!(negative_zero.as_f64().is_some_and(|v| v == 0.0));
    let negative_float = get("-0.0", &[]).unwrap().unwrap();
    assert_eq!(
        negative_float.as_f64().map(f64::to_bits),
        Some((-0.0_f64).to_bits())
    );
    assert_eq!(negative_float.as_i64(), None);
    assert_eq!(negative_float.as_u64(), None);
}

#[test]
fn exhaustive_short_documents_match_core_surfaces() {
    // All 69,905 byte strings of length 0..=4 over an alphabet covering every
    // JSON structural byte, quote, escape, sign/digit/exponent byte, literal
    // byte, letter, and space. DOM and lazy must match exactly; serde may only
    // diverge where the DOM aborts in stage 1 on an unterminated string.
    fn walk(alphabet: &[u8], prefix: &mut Vec<u8>, depth: usize) {
        {
            let src = std::str::from_utf8(prefix).expect("alphabet is ASCII");
            let (dom, serde) = check_core_surfaces(src, SHORT_PATHS, "exhaustive short");
            if let (Err(dom_err), Err(serde_err)) = (&dom, &serde)
                && !dom_err.matches_class_and_location(serde_err)
            {
                assert_eq!(
                    dom_err.kind,
                    ErrorKind::UnterminatedString,
                    "unexpected serde divergence for {src:?}: DOM {dom_err:?} serde {serde_err:?}"
                );
            }
        }
        if depth == 4 {
            return;
        }
        for &byte in alphabet {
            prefix.push(byte);
            walk(alphabet, prefix, depth + 1);
            prefix.pop();
        }
    }

    let alphabet = b"[]{}:,\"\\0-+enta ";
    let mut prefix = Vec::new();
    walk(alphabet, &mut prefix, 0);
}

struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound).expect("bound fits u64");
        usize::try_from(self.next() % bound).expect("remainder fits usize")
    }
}

const MUTATION_CHARS: &[char] = &[
    '[', ']', '{', '}', ':', ',', '"', '\\', '0', '1', '-', '+', 'e', 'n', 't', 'a', 'u', 'q', ' ',
    '\n', '\t', '\r', '\u{feff}', '\u{a0}', '\u{b}', '\u{1}', 'é',
];

fn mutate_chars(rng: &mut Rng, seed: &str) -> String {
    let mut chars: Vec<char> = seed.chars().collect();
    for _ in 0..=rng.below(3) {
        match rng.below(4) {
            0 => {
                if !chars.is_empty() {
                    let start = rng.below(chars.len());
                    let max_remove = (chars.len() - start).min(3);
                    let count = 1 + rng.below(max_remove);
                    chars.drain(start..start + count);
                }
            },
            1 => {
                let at = if chars.is_empty() {
                    0
                } else {
                    rng.below(chars.len() + 1)
                };
                for _ in 0..=rng.below(3) {
                    let ch = MUTATION_CHARS[rng.below(MUTATION_CHARS.len())];
                    chars.insert(at, ch);
                }
            },
            2 => {
                if !chars.is_empty() {
                    let at = rng.below(chars.len());
                    chars[at] = MUTATION_CHARS[rng.below(MUTATION_CHARS.len())];
                }
            },
            _ => {
                if !chars.is_empty() {
                    let at = rng.below(chars.len());
                    chars.truncate(at);
                }
            },
        }
    }
    chars.into_iter().collect()
}

#[test]
fn random_mutated_documents_match_core_surfaces() {
    let seeds = [
        "{\"a\":1,\"b\":[true,null,\"x\\ny\",2.5e-3],\"c\":{\"d\":false}}",
        "[1,2,3,\"abc\",{\"k\":\"\\u0041\"}]",
        "\"hello\\nworld\"",
        "{\"a\\u0062\":1,\"ab\":2}",
        "  \n[{}\t]  ",
        "{\"outer\":{\"inner\":[0,-1.5,1e10]}}",
        "\"\\uD83D\\uDE00\"",
        "[true,false,null]",
    ];
    let mut rng = Rng::new(0x5eed_0123_4567_89ab);
    let mut malformed = 0_usize;
    let mut stage1_divergences = 0_usize;
    let iterations = 4096_usize;
    for case in 0..iterations {
        let seed = seeds[rng.below(seeds.len())];
        let src = mutate_chars(&mut rng, seed);
        let context = format!("random char mutation {case}");
        let (dom, serde) = check_core_surfaces(&src, PATHS, &context);
        if dom.is_err() {
            malformed += 1;
        }
        if let (Err(dom_err), Err(serde_err)) = (&dom, &serde)
            && !dom_err.matches_class_and_location(serde_err)
        {
            stage1_divergences += 1;
        }
    }
    assert!(malformed > iterations / 2, "malformed {malformed}");
    assert!(stage1_divergences > 0, "expected documented divergences");
}

const BYTE_POOL: &[u8] = &[
    b'[', b']', b'{', b'}', b':', b',', b'"', b'\\', b'0', b'1', b' ', b'\n', 0x00, 0x01, 0x1f,
    0x7f, 0x80, 0xc0, 0xc2, 0xc3, 0xa9, 0xe0, 0xf0, 0xff,
];

fn mutate_bytes(rng: &mut Rng, seed: &[u8]) -> Vec<u8> {
    let mut bytes = seed.to_vec();
    for _ in 0..=rng.below(3) {
        match rng.below(4) {
            0 => {
                if !bytes.is_empty() {
                    let start = rng.below(bytes.len());
                    let max_remove = (bytes.len() - start).min(3);
                    let count = 1 + rng.below(max_remove);
                    bytes.drain(start..start + count);
                }
            },
            1 => {
                let at = if bytes.is_empty() {
                    0
                } else {
                    rng.below(bytes.len() + 1)
                };
                for _ in 0..=rng.below(3) {
                    let byte = BYTE_POOL[rng.below(BYTE_POOL.len())];
                    bytes.insert(at, byte);
                }
            },
            2 => {
                if !bytes.is_empty() {
                    let at = rng.below(bytes.len());
                    bytes[at] = BYTE_POOL[rng.below(BYTE_POOL.len())];
                }
            },
            _ => {
                if !bytes.is_empty() {
                    let at = rng.below(bytes.len());
                    bytes.truncate(at);
                }
            },
        }
    }
    bytes
}

#[test]
fn random_byte_mutations_match_slice_surfaces() {
    let seeds: &[&[u8]] = &[
        b"{\"a\":1,\"b\":[true,\"x\"]}",
        b"[1,2,3]",
        b"\"abc\"",
        b"{\"k\":\"\\u0041\"}",
        b"  null \n",
    ];
    let mut rng = Rng::new(0x1234_5678_9abc_def0);
    let mut malformed = 0_usize;
    let mut invalid_utf8 = 0_usize;
    let iterations = 2048_usize;
    for case in 0..iterations {
        let seed = seeds[rng.below(seeds.len())];
        let bytes = mutate_bytes(&mut rng, seed);
        let context = format!("random byte mutation {case}");
        let (dom, serde) = check_slice_surfaces(&bytes, SHORT_PATHS, &context);
        if let Err(dom_err) = &dom {
            malformed += 1;
            if dom_err.kind == ErrorKind::InvalidUtf8 {
                invalid_utf8 += 1;
            }
        }
        if let Ok(src) = std::str::from_utf8(&bytes) {
            let (str_dom, str_serde) = check_core_surfaces(src, SHORT_PATHS, &context);
            assert_eq!(str_dom, dom, "{context}: {src:?}");
            assert_eq!(str_serde, serde, "{context}: {src:?}");
        }
    }
    assert!(malformed > iterations / 2, "malformed {malformed}");
    assert!(invalid_utf8 > 0, "expected invalid UTF-8 mutations");
}
