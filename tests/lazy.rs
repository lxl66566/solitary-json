//! Differential and contract tests for the zero-DOM point-lookup API.

mod common;

use std::fmt::Write as _;

use common::{Lcg, mutate_document};
use solitary_json::{
    Error, ErrorKind, MAX_DEPTH, Value, from_slice, from_str, get, get_slice, to_string,
};

fn assert_error_matches(ours: &Error, reference: &Error, context: &str) {
    assert_eq!(ours.kind(), reference.kind(), "{context}: kind");
    assert_eq!(ours.offset(), reference.offset(), "{context}: offset");
    assert_eq!(ours.line(), reference.line(), "{context}: line");
    assert_eq!(ours.column(), reference.column(), "{context}: column");
}

fn assert_result_matches(
    ours: Result<Option<solitary_json::LazyValue<'_>>, Error>,
    reference: Result<Value<'_>, Error>,
    path: &[&str],
    context: &str,
) {
    match reference {
        Ok(value) => {
            let ours = ours.unwrap_or_else(|e| panic!("{context}: unexpected error {e:?}"));
            match dom_lookup(&value, path) {
                Some(expected) => {
                    let lazy = ours.unwrap_or_else(|| panic!("{context}: expected Some"));
                    assert_lazy_matches(&lazy, expected, context);
                },
                None => assert!(ours.is_none(), "{context}: expected None, got {ours:?}"),
            }
        },
        Err(reference) => {
            let ours = ours.expect_err(&format!("{context}: expected error {reference:?}"));
            assert_error_matches(&ours, &reference, context);
        },
    }
}

fn assert_same_result(src: &str, path: &[&str], context: &str) {
    assert_result_matches(get(src, path), from_str(src), path, context);
}

fn assert_same_slice_result(src: &[u8], path: &[&str], context: &str) {
    assert_result_matches(get_slice(src, path), from_slice(src), path, context);
}

fn parse_index_segment(segment: &str) -> Option<usize> {
    let bytes = segment.as_bytes();
    if bytes.is_empty() || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }
    if !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    segment.parse().ok()
}

fn dom_lookup<'a>(value: &'a Value<'a>, path: &[&str]) -> Option<&'a Value<'a>> {
    let mut current = value;
    for &segment in path {
        current = match current {
            Value::Object(map) => map.get(segment)?,
            Value::Array(items) => {
                let index = parse_index_segment(segment)?;
                items.get(index)?
            },
            _ => return None,
        };
    }
    Some(current)
}

fn assert_lazy_matches(lazy: &solitary_json::LazyValue<'_>, expected: &Value<'_>, context: &str) {
    assert_eq!(lazy.is_null(), expected.is_null(), "{context}: is_null");
    assert_eq!(lazy.is_bool(), expected.is_bool(), "{context}: is_bool");
    assert_eq!(
        lazy.is_number(),
        expected.is_number(),
        "{context}: is_number"
    );
    assert_eq!(lazy.is_str(), expected.is_str(), "{context}: is_str");
    assert_eq!(lazy.is_array(), expected.is_array(), "{context}: is_array");
    assert_eq!(
        lazy.is_object(),
        expected.is_object(),
        "{context}: is_object"
    );
    assert_eq!(lazy.as_bool(), expected.as_bool(), "{context}: as_bool");
    assert_eq!(lazy.as_i64(), expected.as_i64(), "{context}: as_i64");
    assert_eq!(lazy.as_u64(), expected.as_u64(), "{context}: as_u64");
    match (lazy.as_f64(), expected.as_f64()) {
        (Some(ours), Some(theirs)) => {
            assert_eq!(ours.to_bits(), theirs.to_bits(), "{context}: as_f64 bits");
        },
        (ours, theirs) => assert_eq!(ours, theirs, "{context}: as_f64"),
    }
    assert_eq!(lazy.as_str(), expected.as_str(), "{context}: as_str");

    let raw_value = from_str(lazy.raw())
        .unwrap_or_else(|e| panic!("{context}: raw {:?} is invalid: {e:?}", lazy.raw()));
    assert_eq!(&raw_value, expected, "{context}: raw parses to target");
    assert_eq!(
        to_string(&raw_value),
        to_string(expected),
        "{context}: raw canonical form"
    );
    assert_eq!(lazy.to_string(), lazy.raw(), "{context}: Display");
}

#[test]
fn curated_paths_match_dom() {
    let valid = concat!(
        " \r\n{",
        "\"empty\":\"\",",
        "\"meta\":{\"name\":\"Ada\",\"tags\":[\"rust\",\"json\"],\"n\":-7},",
        "\"matrix\":[[1,2],[3.5e1,null,true]],",
        "\"quoted key\":{\"\":0},",
        "\"esc\\u0061ped\":\"line\\nbreak\\u0000\\ud83d\\ude00\",",
        "\"nums\":[0,-0,18446744073709551615,-9223372036854775808]",
        "}",
    );
    let paths: &[&[&str]] = &[
        &[],
        &["empty"],
        &["meta"],
        &["meta", "name"],
        &["meta", "tags"],
        &["meta", "tags", "0"],
        &["meta", "tags", "1"],
        &["meta", "tags", "2"],
        &["meta", "tags", "01"],
        &["meta", "tags", "-1"],
        &["meta", "tags", "+1"],
        &["meta", "tags", "x"],
        &["meta", "tags", ""],
        &["meta", "n"],
        &["matrix"],
        &["matrix", "0"],
        &["matrix", "0", "1"],
        &["matrix", "1", "0"],
        &["matrix", "1", "1"],
        &["matrix", "1", "2"],
        &["matrix", "2"],
        &["quoted key"],
        &["quoted key", ""],
        &["quoted key", "missing"],
        &["escaped"],
        &["escaped", "0"],
        &["missing"],
        &["empty", "child"],
        &["meta", "name", "child"],
        &["nums"],
        &["nums", "0"],
        &["nums", "1"],
        &["nums", "2"],
        &["nums", "3"],
        &["nums", "18446744073709551615"],
        &["nums", "18446744073709551616"],
    ];
    for path in paths {
        assert_same_result(valid, path, &format!("path {path:?}"));
    }

    let root = get(valid, &[]).unwrap().unwrap();
    assert!(root.is_object());
    assert_eq!(
        root.raw(),
        valid.trim(),
        "root raw excludes surrounding whitespace"
    );

    let meta = get(valid, &["meta"]).unwrap().unwrap();
    assert_eq!(
        meta.raw(),
        r#"{"name":"Ada","tags":["rust","json"],"n":-7}"#
    );

    let matrix = get(valid, &["matrix"]).unwrap().unwrap();
    assert_eq!(matrix.raw(), "[[1,2],[3.5e1,null,true]]");

    let escaped = get(valid, &["escaped"]).unwrap().unwrap();
    assert_eq!(escaped.raw(), r#""line\nbreak\u0000\ud83d\ude00""#);
    assert_eq!(escaped.as_str(), Some("line\nbreak\u{0}😀"));
}

#[test]
fn duplicate_keys_resolve_to_last_value() {
    let src = r#"{"a":1,"b":0,"a":{"x":[10,20]},"a":{"x":[30,40]}}"#;
    for path in [
        &["a"][..],
        &["a", "x"],
        &["a", "x", "0"],
        &["a", "x", "1"],
        &["a", "x", "2"],
        &["b"],
    ] {
        assert_same_result(src, path, &format!("duplicate {path:?}"));
    }
    let value = get(src, &["a", "x", "1"]).unwrap().unwrap();
    assert_eq!(value.as_u64(), Some(40));

    // Decoded keys and escaped spellings collapse to the same member.
    let escaped = r#"{"a":1,"\u0061":2,"a":3}"#;
    assert_eq!(get(escaped, &["a"]).unwrap().unwrap().as_u64(), Some(3));

    // A duplicate key whose value is a scalar still overrides a container path.
    let shadow = r#"{"a":{"b":1},"a":2}"#;
    assert_same_result(shadow, &["a", "b"], "shadow scalar");
    assert!(get(shadow, &["a", "b"]).unwrap().is_none());
}

#[test]
fn accessors_match_value_semantics() {
    let src = r#"{"null":null,"t":true,"f":false,"zero":0,"neg":-7,"umax":18446744073709551615,"imin":-9223372036854775808,"float":1.25,"fzero":-0.0,"str":"ok","esc":"a\tb","arr":[1],"obj":{"k":1}}"#;
    let dom = from_str(src).unwrap();
    for key in [
        "null", "t", "f", "zero", "neg", "umax", "imin", "float", "fzero", "str", "esc", "arr",
        "obj",
    ] {
        let lazy = get(src, &[key]).unwrap().unwrap();
        assert_lazy_matches(&lazy, &dom[key], key);
    }
    let umax = get(src, &["umax"]).unwrap().unwrap();
    assert_eq!(umax.as_u64(), Some(u64::MAX));
    assert_eq!(umax.as_i64(), None);
    let imin = get(src, &["imin"]).unwrap().unwrap();
    assert_eq!(imin.as_i64(), Some(i64::MIN));
    assert_eq!(imin.as_u64(), None);
    let float = get(src, &["float"]).unwrap().unwrap();
    assert_eq!(float.as_i64(), None);
    assert_eq!(float.as_u64(), None);
    assert_eq!(float.as_f64(), Some(1.25));
    let fzero = get(src, &["fzero"]).unwrap().unwrap();
    assert_eq!(fzero.as_f64().map(f64::to_bits), Some((-0.0_f64).to_bits()));
    assert!(fzero.is_number());
    assert_eq!(fzero.as_i64(), None);
    let null = get(src, &["null"]).unwrap().unwrap();
    assert!(null.is_null());
    assert_eq!(null.as_bool(), None);
    assert_eq!(null.as_str(), None);
}

#[test]
fn raw_slices_are_exact_source_text() {
    let src = "  \n{\"a\" : [ 1 , {\"b\" : \"x\\ny\"} ] , \"c\": -0.5e+2 }\t ";
    let cases = [
        (&[][..], r#"{"a" : [ 1 , {"b" : "x\ny"} ] , "c": -0.5e+2 }"#),
        (&["a"][..], r#"[ 1 , {"b" : "x\ny"} ]"#),
        (&["a", "0"][..], "1"),
        (&["a", "1"][..], r#"{"b" : "x\ny"}"#),
        (&["a", "1", "b"][..], r#""x\ny""#),
        (&["c"][..], "-0.5e+2"),
    ];
    for (path, expected) in cases {
        let lazy = get(src, path).unwrap().unwrap();
        assert_eq!(lazy.raw(), expected, "raw for {path:?}");
        assert!(src.contains(lazy.raw()), "raw must be a source slice");
    }
}

#[test]
fn absent_paths_and_invalid_segments_return_none() {
    let src = r#"{"a":[1,2],"b":null}"#;
    for path in [
        &["x"][..],
        &["a", "2"],
        &["a", "99999999999999999999999999999999999999"],
        &["a", "18446744073709551615"],
        &["a", "1", "x"],
        &["b", "x"],
        &["a", "0", "x"],
        &["a", " 0"],
        &["a", "0 "],
        &["a", "00"],
        &["a", "01"],
        &["a", "-0"],
        &["a", "+0"],
        &["a", ""],
        &["a", "x"],
    ] {
        assert!(get(src, path).unwrap().is_none(), "path {path:?}");
    }
}

#[test]
fn invalid_documents_match_from_str_errors() {
    let invalid = [
        "",
        "   \t\r\n",
        "}",
        "]",
        ",",
        ":",
        "nul",
        "nulll",
        "true false",
        "1 2",
        "[1] 2",
        "{} {}",
        "[",
        "{",
        "[1",
        "{\"a\"",
        "{\"a\":",
        "{\"a\":1",
        "[1,",
        "[1,]",
        "[,1]",
        "[1,,2]",
        "[1 2]",
        "[1}",
        "{\"a\":1]",
        "{\"a\" 1}",
        "{\"a\"::1}",
        "{\"a\":}",
        "{,}",
        "{a:1}",
        "{'a':1}",
        "// x\n1",
        "1\x0b2",
        "1\u{00a0}2",
        "é",
        "[é]",
        "\"unterminated",
        "\"bad\\x\"",
        "\"bad\\u12\"",
        "\"bad\\uD800\"",
        "\"bad\\uDC00\"",
        "\"bad\\uD800\\u0041\"",
        "\"a\nb\"",
        "\"a\u{1f}b\"",
        "[1,\"bad\\q\"]",
        "{\"a\":\"bad\\q\"}",
        "1e",
        "1e+",
        "01",
        "-01",
        "+1",
        ".5",
        "5.",
        "1.2.3",
        "0x10",
        "1e309",
        "{\"a\":1,\"b\":\"ok\"}\n trailing",
        "{\"a\":1,\"b\":\"ok\"}\x00",
    ];
    for src in invalid {
        let reference = from_str(src).expect_err(&format!("{src:?} must be invalid"));
        for path in [&[][..], &["a"][..], &["a", "0", "b"][..]] {
            let ours = get(src, path).expect_err(&format!("{src:?} path {path:?}"));
            assert_error_matches(&ours, &reference, &format!("{src:?} {path:?}"));
        }
    }
}

#[test]
fn skipped_content_is_fully_validated() {
    let invalid_after_target = [
        r#"{"a":1,"bad":"\q"}"#,
        r#"{"a":1,"bad":"\uD800"}"#,
        r#"{"a":1,"bad":"x
y"}"#,
        r#"{"a":1,"bad":[1,]}"#,
        r#"{"a":1,"bad":{"x" 2}}"#,
        r#"{"a":1,"bad":1e309}"#,
        r#"{"a":1,"bad":truefalse}"#,
        r#"{"a":1} x"#,
        r#"{"a":1,"b":2}garbage"#,
    ];
    for src in invalid_after_target {
        assert_same_result(src, &["a"], &format!("invalid after target {src:?}"));
    }
    let invalid_before_target = [
        r#"{"bad":"\q","a":1}"#,
        r#"{"bad":[1,],"a":1}"#,
        r#"{"bad":01,"a":1}"#,
    ];
    for src in invalid_before_target {
        assert_same_result(src, &["a"], &format!("invalid before target {src:?}"));
    }
}

#[test]
fn strings_escapes_unicode_and_control_errors() {
    let valid = r#"{"plain":"abc","escaped":"a\/b\b\f\n\r\t\"\\","unicode":"\u0041\u00e9\uD83D\uDE00","raw":"日本語","empty":"","ctrl":"\u0000\u001F"}"#;
    for key in ["plain", "escaped", "unicode", "raw", "empty", "ctrl"] {
        assert_same_result(valid, &[key], key);
    }
    assert_eq!(
        get(valid, &["escaped"]).unwrap().unwrap().as_str(),
        Some("a/b\u{8}\u{c}\n\r\t\"\\")
    );
    assert_eq!(
        get(valid, &["unicode"]).unwrap().unwrap().as_str(),
        Some("Aé😀")
    );
    assert_eq!(
        get(valid, &["raw"]).unwrap().unwrap().as_str(),
        Some("日本語")
    );
    assert_eq!(
        get(valid, &["ctrl"]).unwrap().unwrap().as_str(),
        Some("\u{0}\u{1f}")
    );

    // Raw escapes stay in raw(), decoded accessors return decoded text.
    let escaped = get(valid, &["escaped"]).unwrap().unwrap();
    assert_eq!(escaped.raw(), r#""a\/b\b\f\n\r\t\"\\""#);

    for bad in [
        r#""\u""#,
        r#""\u0""#,
        r#""\u000g""#,
        r#""\uD800""#,
        r#""\uD800x""#,
        r#""\uD800\u0041""#,
        r#""\uDC00""#,
        r#""\uDFFF""#,
        "\"raw\ncontrol\"",
        "\"raw\tcontrol\"",
        "\"raw\u{1}control\"",
        r#""\v""#,
    ] {
        assert_same_result(bad, &[], &format!("bad string {bad:?}"));
    }
}

#[test]
fn whitespace_crlf_and_utf8_slices() {
    let src = "\r\n\t {\r\n\"a\" : [\r\n 1 , \"é\"\r\n ] \r\n}\r\n";
    assert_same_result(src, &["a", "1"], "crlf");
    let slice = src.as_bytes();
    let lazy = get_slice(slice, &["a", "1"]).unwrap().unwrap();
    assert_eq!(lazy.as_str(), Some("é"));
    assert_eq!(lazy.raw(), "\"é\"");

    let invalid_utf8 = b"{\"a\":\"\xff\"}";
    let ours = get_slice(invalid_utf8, &["a"]).unwrap_err();
    let reference = from_slice(invalid_utf8).unwrap_err();
    assert_error_matches(&ours, &reference, "invalid utf8");

    let invalid_after_utf8 = b"{\"a\":1} \x80";
    assert_error_matches(
        &get_slice(invalid_after_utf8, &["a"]).unwrap_err(),
        &from_slice(invalid_after_utf8).unwrap_err(),
        "invalid utf8 trailing",
    );
}

#[test]
fn dangling_backslash_errors_match_from_str() {
    for pad in [0_usize, 1, 7, 8, 9, 15, 16, 17, 23, 24, 31, 32, 33, 200] {
        let fill = "a".repeat(pad);
        for trailing in 1..=4_usize {
            let body = format!("{fill}{}", "\\".repeat(trailing));
            let docs = [
                format!("\"{body}"),
                format!("\n  \"{body}"),
                format!("\r\n  \"{body}"),
                format!("[\"{body}"),
                format!("{{\"{body}"),
                format!("{{\"k\":\"{body}"),
            ];
            for doc in docs {
                for path in [&[][..], &["a"][..], &["k"][..]] {
                    assert_same_result(&doc, path, &format!("dangling {doc:?} path {path:?}"));
                }
            }
        }
    }
}

#[test]
fn malformed_strings_match_from_str_across_block_boundaries() {
    for pad in [0_usize, 1, 7, 8, 9, 15, 16, 17, 23, 24, 31, 32, 33] {
        let fill = "a".repeat(pad);
        let docs = [
            format!("\"{fill}\\q\""),
            format!("\"{fill}\\u12\""),
            format!("\"{fill}\\uD800\""),
            format!("\"{fill}\\uDC00\""),
            format!("\"{fill}\\uD800\\u0041\""),
            format!("\"{fill}\u{1f}\""),
            format!("\"{fill}\n\""),
            format!("{{\"{fill}\\q\":1}}"),
            format!("{{\"{fill}\\uD800\":1}}"),
            format!("{{\"{fill}\u{1f}\":1}}"),
            format!("{{\"k\":\"{fill}\\q\"}}"),
            format!("\r\n  {{\"{fill}\\q\":1}}"),
            format!("[\"{fill}\\uD83D\\uDE00\", \"{fill}\\q\"]"),
        ];
        for doc in docs {
            for path in [&[][..], &["a"][..], &["k"][..]] {
                assert_same_result(&doc, path, &format!("string error {doc:?} path {path:?}"));
            }
        }
    }

    for invalid in [
        &b"{\"\xff\":1}"[..],
        &b"{\"k\":\"\xff\"}"[..],
        &b"[\"a\x80\"]"[..],
        &b"{\"a\":1} \xff"[..],
    ] {
        let reference = from_slice(invalid).unwrap_err();
        for path in [&[][..], &["a"][..], &["k"][..]] {
            let ours = get_slice(invalid, path).unwrap_err();
            assert_error_matches(
                &ours,
                &reference,
                &format!("invalid utf8 {invalid:?} {path:?}"),
            );
        }
    }
}

#[test]
fn string_storage_raw_and_lazy_value_contract() {
    let src = " { \"clean\" : \"caf\u{e9} \u{1f600}\u{7f}\" , \"escaped\" : \
               \"a\\n\\uD83D\\uDE00\\\\\" , \"key\\u0000\" : \"v \u{7f}\" } ";
    let root = get(src, &[]).unwrap().unwrap();
    assert_eq!(root.raw(), src.trim());
    assert!(root.is_object());
    assert!(format!("{root:?}").contains("raw"));
    assert_eq!(root.to_string(), root.raw());

    let clean = get(src, &["clean"]).unwrap().unwrap();
    let clean_text = clean.as_str().unwrap();
    assert_eq!(clean_text, "caf\u{e9} \u{1f600}\u{7f}");
    assert_eq!(clean.raw(), "\"caf\u{e9} \u{1f600}\u{7f}\"");
    let start = src.as_ptr() as usize;
    let end = start + src.len();
    let clean_addr = clean_text.as_ptr() as usize;
    assert!(
        (start..end).contains(&clean_addr),
        "escape-free string must borrow from source"
    );

    let escaped = get(src, &["escaped"]).unwrap().unwrap();
    let escaped_text = escaped.as_str().unwrap();
    assert_eq!(escaped_text, "a\n\u{1f600}\\");
    assert_eq!(escaped.raw(), r#""a\n\uD83D\uDE00\\""#);
    let escaped_addr = escaped_text.as_ptr() as usize;
    assert!(
        !(start..end).contains(&escaped_addr),
        "escaped string must own its decoded buffer"
    );

    let clone = escaped.clone();
    assert_eq!(clone.raw(), escaped.raw());
    assert_eq!(clone.as_str(), escaped.as_str());
    assert_eq!(format!("{clone:?}"), format!("{escaped:?}"));

    let escaped_key = get(src, &["key\0"]).unwrap().unwrap();
    assert_eq!(escaped_key.as_str(), Some("v \u{7f}"));
    assert_eq!(escaped_key.raw(), "\"v \u{7f}\"");
    assert!(get(src, &["key"]).unwrap().is_none());

    let clean_key_src = "{\"k\u{e9}y\":1}";
    let clean_key = get(clean_key_src, &["k\u{e9}y"]).unwrap().unwrap();
    assert_eq!(clean_key.as_u64(), Some(1));
    assert_eq!(clean_key.raw(), "1");
}

#[test]
fn random_string_documents_match_from_str() {
    const PIECES: &[&str] = &[
        "a",
        "\u{e9}",
        "\u{1f600}",
        "\\\"",
        "\\\\",
        "\\n",
        "\\u0041",
        "\\uD83D\\uDE00",
        "\\uD800",
        "\\uDC00",
        "\\u12",
        "\\q",
        "\u{1}",
        "\n",
        "\r\n",
        "\"",
        "\\",
        "/",
        "\u{7f}",
    ];
    const PREFIXES: &[&str] = &["", "\n  ", "\r\n  "];
    let mut rng = Lcg::new(0x5d47_7c2a_91be_0f3d);
    for case in 0..800 {
        let fill = "a".repeat(rng.below(40));
        let mut fragment = String::new();
        for _ in 0..rng.below(6) {
            fragment.push_str(PIECES[rng.below(PIECES.len())]);
        }
        let prefix = PREFIXES[rng.below(PREFIXES.len())];
        let doc = match rng.below(4) {
            0 => format!("{prefix}\"{fill}{fragment}\""),
            1 => format!("{prefix}\"{fill}{fragment}"),
            2 => format!("{prefix}{{\"{fill}{fragment}\":1}}"),
            _ => format!("{prefix}{{\"k\":\"{fill}{fragment}\"}}"),
        };
        for path in [&[][..], &["a"][..], &["k"][..]] {
            assert_same_result(
                &doc,
                path,
                &format!("random string {case} {doc:?} {path:?}"),
            );
        }
    }
}

#[test]
fn depth_limit_and_max_depth_navigation() {
    let array = format!("{}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    let path_vec: Vec<&str> = vec!["0"; MAX_DEPTH];
    assert_same_result(&array, &path_vec, "max depth array");
    let root = get(&array, &[]).unwrap().unwrap();
    assert_eq!(root.raw(), array);

    let too_deep = format!(
        "{}0{}",
        "[".repeat(MAX_DEPTH + 1),
        "]".repeat(MAX_DEPTH + 1)
    );
    let reference = from_str(&too_deep).unwrap_err();
    assert_eq!(reference.kind(), &ErrorKind::DepthLimitExceeded);
    let ours = get(&too_deep, &path_vec).unwrap_err();
    assert_error_matches(&ours, &reference, "depth exceeded");

    let object = format!("{}0{}", "{\"k\":".repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH));
    let key_path: Vec<&str> = vec!["k"; MAX_DEPTH];
    assert_same_result(&object, &key_path, "max depth object");
    assert_eq!(
        get(&object, &key_path).unwrap().unwrap().raw(),
        "0",
        "leaf at max depth"
    );
}

#[test]
fn lcg_documents_match_dom_on_all_paths() {
    let mut rng = Lcg::new(0x9e37_79b9_7f4a_7c15);
    for case in 0..120 {
        let doc = random_json(&mut rng, 4);
        let dom = from_str(&doc).unwrap_or_else(|e| panic!("case {case}: {e:?} doc {doc:?}"));
        let mut paths = Vec::new();
        collect_paths(&dom, &mut Vec::new(), &mut paths, 0);
        for path in &paths {
            let borrowed: Vec<&str> = path.iter().map(String::as_str).collect();
            assert_same_result(
                &doc,
                &borrowed,
                &format!("case {case} path {path:?} doc {doc:?}"),
            );
        }
        // Probe one absent child below an object and an out-of-range array index.
        if let Value::Object(map) = &dom {
            for key in ["missing-key", ""] {
                if !map.contains_key(key) {
                    assert_same_result(&doc, &[key], &format!("case {case} missing {key:?}"));
                }
            }
        }
        failing_index_path(&dom, &doc, case);
    }
}

fn failing_index_path(dom: &Value<'_>, doc: &str, case: usize) {
    // Find any array and probe one past its end.
    fn find_array<'a>(
        value: &'a Value<'a>,
        path: &mut Vec<String>,
    ) -> Option<(Vec<String>, usize)> {
        match value {
            Value::Array(items) => Some((path.clone(), items.len())),
            Value::Object(map) => {
                for (key, child) in map {
                    path.push(key.as_str().to_owned());
                    if let Some(found) = find_array(child, path) {
                        return Some(found);
                    }
                    path.pop();
                }
                None
            },
            _ => None,
        }
    }

    let mut path = Vec::new();
    if let Some((prefix, len)) = find_array(dom, &mut path) {
        let mut with_oob = prefix.clone();
        with_oob.push(len.to_string());
        let borrowed: Vec<&str> = with_oob.iter().map(String::as_str).collect();
        assert_same_result(doc, &borrowed, &format!("case {case} out of range"));
    }
}

fn collect_paths(
    value: &Value<'_>,
    prefix: &mut Vec<String>,
    out: &mut Vec<Vec<String>>,
    depth: usize,
) {
    if depth > 8 || out.len() >= 256 {
        return;
    }
    match value {
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                prefix.push(index.to_string());
                out.push(prefix.clone());
                collect_paths(child, prefix, out, depth + 1);
                prefix.pop();
            }
        },
        Value::Object(map) => {
            for (key, child) in map {
                prefix.push(key.as_str().to_owned());
                out.push(prefix.clone());
                collect_paths(child, prefix, out, depth + 1);
                prefix.pop();
            }
        },
        _ => {},
    }
}

#[test]
fn random_mutations_match_from_str() {
    const BASES: &[&str] = &[
        r#"{"a":[1,2,3],"b":"text","c":true,"d":null}"#,
        "[0,1,2,3,4,5]",
        r#"{"nested":{"x":[1,2],"y":"str"}}"#,
        r#"["a","b","c"]"#,
        r#"{"empty":[],"obj":{}}"#,
        r#"{"dup":1,"dup":{"x":2}}"#,
        r#"{"esc":"a\nb\u0041","k\u0065y":1}"#,
        "12345",
        r#""hello world""#,
        r#""a\nb""#,
        "true",
        "null",
        "[]",
        "{}",
    ];
    let mut rng = Lcg::new(0x3c6e_f372_fe94_f82b);
    for case in 0..1200 {
        let base = BASES[rng.below(BASES.len())];
        let mutated = mutate_document(&mut rng, base);
        for path in [
            &[][..],
            &["a"][..],
            &["dup", "x"][..],
            &["nested", "x", "0"][..],
        ] {
            assert_same_result(&mutated, path, &format!("mutation {case} {mutated:?}"));
        }
    }
}

#[test]
fn random_truncations_match_from_str_errors() {
    let mut rng = Lcg::new(0xd1b5_4a32_d192_ed03);
    for case in 0..80 {
        let doc = random_json(&mut rng, 4);
        for end in 0..=doc.len() {
            if !doc.is_char_boundary(end) {
                continue;
            }
            let prefix = &doc[..end];
            let ours = get(prefix, &["a", "0"]);
            if let Ok(value) = from_str(prefix) {
                let ours = ours
                    .unwrap_or_else(|e| panic!("case {case} trunc {end}: unexpected error {e:?}"));
                match dom_lookup(&value, &["a", "0"]) {
                    Some(expected) => {
                        let lazy = ours.unwrap_or_else(|| {
                            panic!("case {case} trunc {end}: expected Some, got None")
                        });
                        assert_lazy_matches(&lazy, expected, &format!("case {case} trunc {end}"));
                    },
                    None => assert!(ours.is_none(), "case {case} trunc {end}: expected None"),
                }
            } else {
                let reference = from_str(prefix).unwrap_err();
                let err = ours.expect_err(&format!("case {case} trunc {end} {prefix:?}"));
                assert_error_matches(&err, &reference, &format!("case {case} trunc {end}"));
            }
        }
    }
}

fn random_json(rng: &mut Lcg, depth: usize) -> String {
    if depth == 0 || rng.chance(4) {
        return match rng.below(6) {
            0 => "null".to_owned(),
            1 => "true".to_owned(),
            2 => "false".to_owned(),
            3 => {
                let value = i64::try_from(rng.below(2_000_000)).unwrap() - 1_000_000;
                format!("{value}")
            },
            4 => random_number(rng),
            _ => {
                let content = random_content(rng);
                encode_string(rng, &content)
            },
        };
    }
    match rng.below(2) {
        0 => {
            let len = rng.below(5);
            let mut out = String::from("[");
            for index in 0..len {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&random_json(rng, depth - 1));
            }
            out.push(']');
            out
        },
        1 => {
            let len = rng.below(5);
            let mut out = String::from("{");
            for index in 0..len {
                if index > 0 {
                    out.push(',');
                }
                let content = random_content(rng);
                out.push_str(&encode_string(rng, &content));
                out.push(':');
                out.push_str(&random_json(rng, depth - 1));
            }
            out.push('}');
            out
        },
        _ => unreachable!(),
    }
}

fn random_number(rng: &mut Lcg) -> String {
    let mut out = String::new();
    if rng.chance(2) {
        out.push('-');
    }
    match rng.below(3) {
        0 => {
            let _ = write!(out, "{}", rng.below(100_000));
        },
        1 => {
            let _ = write!(out, "{}", rng.below(10));
            out.push('.');
            let _ = write!(out, "{:03}", rng.below(1000));
        },
        _ => {
            let _ = write!(out, "{}.{}e{}", rng.below(100), rng.below(1_000_000), {
                let exp = rng.below(60);
                i64::try_from(exp).unwrap() - 30
            });
        },
    }
    out
}

fn random_content(rng: &mut Lcg) -> String {
    const PIECES: &[&str] = &[
        "",
        "a",
        "key",
        "missing-key",
        "0",
        "01",
        "é",
        "日本語",
        "😀",
        "\"",
        "\\",
        "\n",
        "\t",
        "\u{1}",
        "/",
        " ",
    ];
    let mut out = String::new();
    let count = rng.below(4);
    for _ in 0..count {
        out.push_str(PIECES[rng.below(PIECES.len())]);
    }
    out
}

fn encode_string(rng: &mut Lcg, content: &str) -> String {
    let mut out = String::from("\"");
    for ch in content.chars() {
        let code = u32::from(ch);
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => {
                if rng.chance(2) {
                    out.push_str("\\/");
                } else {
                    out.push('/');
                }
            },
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            _ if code < 0x20 => {
                let _ = write!(out, "\\u{code:04x}");
            },
            c if code <= 0xffff => {
                if rng.chance(3) {
                    let _ = write!(out, "\\u{code:04x}");
                } else {
                    out.push(c);
                }
            },
            c => {
                if rng.chance(3) {
                    let adjusted = code - 0x1_0000;
                    let hi = 0xd800 + (adjusted >> 10);
                    let lo = 0xdc00 + (adjusted & 0x3ff);
                    let _ = write!(out, "\\u{hi:04x}\\u{lo:04x}");
                } else {
                    out.push(c);
                }
            },
        }
    }
    out.push('"');
    out
}

#[test]
fn exhaustive_structural_documents_match_from_str() {
    const ALPHABET: &[u8] = b"{}[],:\" a\\\n\t0";
    let mut doc = Vec::new();
    for len in 0..=4_usize {
        let count = ALPHABET.len().pow(u32::try_from(len).unwrap());
        for mut code in 0..count {
            doc.clear();
            for _ in 0..len {
                doc.push(ALPHABET[code % ALPHABET.len()]);
                code /= ALPHABET.len();
            }
            let src = core::str::from_utf8(&doc).unwrap();
            for path in [&[][..], &["a"][..], &["a", "0"][..]] {
                assert_same_result(src, path, &format!("structural {src:?} {path:?}"));
            }
        }
    }
}

#[test]
fn random_byte_mutations_match_from_slice() {
    const BASES: &[&[u8]] = &[
        br#"{"a":[1,2,3],"b":"text","c":true,"d":null}"#,
        br"[0,1,2,3,4,5]",
        br#"{"nested":{"x":[1,2],"y":"str"}}"#,
        br#"["a","b","c"]"#,
        br#"{"esc":"a\nb\u0041","k\u0065y":1}"#,
        br#"{"u":"\u00e9\ud83d\ude00","k":"v"}"#,
    ];
    const MUTATIONS: &[u8] = &[
        0x00, 0x01, 0x1f, 0x20, b'"', b'\\', b',', b':', b'{', b'}', b'[', b']', 0x7f, 0x80, 0xc3,
        0xa9, 0xff, b'0', b'-', b'e', b'.', b'a', b'u', b'\n',
    ];
    let mut rng = Lcg::new(0x71c3_5e8a_0d42_9b6f);
    for case in 0..8_000 {
        let base = BASES[rng.below(BASES.len())];
        let mut bytes = base.to_vec();
        match rng.below(4) {
            0 => {
                let index = rng.below(bytes.len());
                bytes[index] = MUTATIONS[rng.below(MUTATIONS.len())];
            },
            1 => {
                let index = rng.below(bytes.len() + 1);
                bytes.insert(index, MUTATIONS[rng.below(MUTATIONS.len())]);
            },
            2 => {
                let len = rng.below(bytes.len());
                bytes.truncate(len);
            },
            _ => bytes.push(MUTATIONS[rng.below(MUTATIONS.len())]),
        }
        for path in [
            &[][..],
            &["a"][..],
            &["a", "0"][..],
            &["nested", "x", "1"][..],
            &["u"][..],
        ] {
            assert_same_slice_result(&bytes, path, &format!("case {case} {bytes:?} {path:?}"));
        }
    }
}

#[test]
fn unicode_keys_duplicate_escapes_and_crlf_errors_match_dom() {
    let src = concat!(
        "{\r\n",
        "  \"k\u{e9}y\": \"raw\",\r\n",
        "  \"k\\u00e9y\": \"escaped\",\r\n",
        "  \"emoji\\uD83D\\uDE00\": {\"nested\": 1},\r\n",
        "  \"quote\\\"key\": 2,\r\n",
        "  \"back\\\\slash\": 3,\r\n",
        "  \"nul\\u0000key\": 4,\r\n",
        "  \"slash\\/key\": 5\r\n",
        "}",
    );
    let paths: &[&[&str]] = &[
        &[],
        &["k\u{e9}y"],
        &["emoji\u{1f600}"],
        &["emoji\u{1f600}", "nested"],
        &["quote\"key"],
        &["back\\slash"],
        &["nul\0key"],
        &["slash/key"],
        &["key"],
    ];
    for path in paths {
        assert_same_result(src, path, &format!("unicode key {path:?}"));
    }
    let dup = get(src, &["k\u{e9}y"]).unwrap().unwrap();
    assert_eq!(dup.as_str(), Some("escaped"));
    assert_eq!(dup.raw(), "\"escaped\"");

    let invalid = "{\r\n  \"a\": 1,\r\n  \"bad\\q\": 2\r\n}";
    let reference = from_str(invalid).unwrap_err();
    let ours = get(invalid, &["a"]).unwrap_err();
    assert_error_matches(&ours, &reference, "crlf invalid escape");
    assert_eq!(ours.line(), 3);
    assert_eq!(ours.column(), 7);
    assert_eq!(ours.offset(), invalid.find("\\q").unwrap());
    for bad in [
        "{\r\n  \"a\": 1,\r\n  \"bad\\u12\": 2\r\n}",
        "{\r\n  \"a\": 1,\r\n  \"\\uD800\": 2\r\n}",
        "[\r\n  \"ok\",\r\n  \"bad\u{1}\"\r\n]",
    ] {
        let reference = from_str(bad).unwrap_err();
        for path in [&[][..], &["a"][..]] {
            let ours = get(bad, path).unwrap_err();
            assert_error_matches(&ours, &reference, &format!("crlf {bad:?} {path:?}"));
        }
    }
}

#[test]
fn empty_containers_and_scalar_root_raw_slices() {
    let cases: &[(&str, &[&str], &str)] = &[
        (" \t{  }\r\n", &[], "{  }"),
        (" [ \r\n\t] ", &[], "[ \r\n\t]"),
        ("{ \"empty\" : { } , \"arr\" : [  ] }", &["empty"], "{ }"),
        ("{ \"empty\" : { } , \"arr\" : [  ] }", &["arr"], "[  ]"),
        (" 1.5e+2 \n", &[], "1.5e+2"),
        (" -0 ", &[], "-0"),
        (" true ", &[], "true"),
        (" null ", &[], "null"),
        (" \"a\\n\" ", &[], "\"a\\n\""),
        (" \"plain\" ", &[], "\"plain\""),
    ];
    for (src, path, expected) in cases {
        assert_same_result(src, path, &format!("raw root {src:?} {path:?}"));
        let lazy = get(src, path).unwrap().unwrap();
        assert_eq!(lazy.raw(), *expected, "raw {src:?} {path:?}");
    }
    let doc = r#"{"e":{},"a":[]}"#;
    assert_same_result(doc, &["e", "x"], "empty object miss");
    assert_same_result(doc, &["a", "0"], "empty array miss");
}

#[test]
fn mixed_depth_boundary_and_error_after_target_match_from_str() {
    let mut prefix = String::new();
    let mut suffix = String::new();
    let mut path: Vec<&str> = Vec::new();
    for level in 0..MAX_DEPTH {
        if level % 2 == 0 {
            prefix.push('[');
            suffix.insert(0, ']');
            path.push("0");
        } else {
            prefix.push_str("{\"k\":");
            suffix.insert(0, '}');
            path.push("k");
        }
    }
    let mixed = format!("{prefix}0{suffix}");
    assert_same_result(&mixed, &path, "mixed max depth");
    assert_eq!(get(&mixed, &path).unwrap().unwrap().raw(), "0");

    let too_deep = format!("[{mixed}]");
    let mut too_deep_path = vec!["0"];
    too_deep_path.extend_from_slice(&path);
    let reference = from_str(&too_deep).unwrap_err();
    assert_eq!(reference.kind(), &ErrorKind::DepthLimitExceeded);
    assert_error_matches(
        &get(&too_deep, &too_deep_path).unwrap_err(),
        &reference,
        "mixed too deep",
    );

    let after_target = format!(
        "{{\"a\":1,\"deep\":{}0{}}}",
        "[".repeat(MAX_DEPTH),
        "]".repeat(MAX_DEPTH)
    );
    let reference = from_str(&after_target).unwrap_err();
    assert_eq!(reference.kind(), &ErrorKind::DepthLimitExceeded);
    assert_error_matches(
        &get(&after_target, &["a"]).unwrap_err(),
        &reference,
        "depth error after target",
    );

    let opens = "[".repeat(MAX_DEPTH - 2);
    let closes = "]".repeat(MAX_DEPTH - 2);
    let empty_ok = format!("{{\"k\":{opens}[]{closes}}}");
    let mut empty_path = Vec::with_capacity(MAX_DEPTH - 1);
    empty_path.push("k");
    empty_path.resize(MAX_DEPTH - 1, "0");
    assert_same_result(&empty_ok, &empty_path, "empty container at max depth");
    assert_eq!(get(&empty_ok, &empty_path).unwrap().unwrap().raw(), "[]");

    let opens = "[".repeat(MAX_DEPTH - 1);
    let closes = "]".repeat(MAX_DEPTH - 1);
    let empty_too_deep = format!("{{\"k\":{opens}[]{closes}}}");
    let reference = from_str(&empty_too_deep).unwrap_err();
    assert_eq!(reference.kind(), &ErrorKind::DepthLimitExceeded);
    assert_error_matches(
        &get(&empty_too_deep, &["k"]).unwrap_err(),
        &reference,
        "empty container past max depth",
    );
}

#[test]
fn canonical_index_segments_and_numeric_object_keys_match_dom() {
    let array = "[0,1,2]";
    let max_index = usize::MAX.to_string();
    let overflow = format!("1{}", "0".repeat(40));
    for segment in [
        "0",
        "1",
        "2",
        "3",
        "00",
        "01",
        "-0",
        "+0",
        " 0",
        "0 ",
        "",
        max_index.as_str(),
        overflow.as_str(),
    ] {
        assert_same_result(array, &[segment], &format!("array segment {segment:?}"));
    }
    let object = r#"{"0":"zero","01":"leading","-0":"neg","":"empty"}"#;
    for segment in ["0", "01", "-0", "", "00"] {
        assert_same_result(object, &[segment], &format!("object segment {segment:?}"));
    }
    assert_eq!(get(object, &["0"]).unwrap().unwrap().as_str(), Some("zero"));
    assert_eq!(
        get(object, &["01"]).unwrap().unwrap().as_str(),
        Some("leading")
    );
}

#[test]
fn string_storage_and_raw_slices_across_block_boundaries() {
    for pad in [0_usize, 1, 6, 7, 8, 9, 14, 15, 16, 17, 23, 24, 31, 32, 33] {
        let fill = "a".repeat(pad);
        let clean_doc = format!("{{\"k\":\"{fill}\u{e9}\u{1f600}\"}}");
        assert_same_result(&clean_doc, &["k"], &format!("clean pad {pad}"));
        let clean = get(&clean_doc, &["k"]).unwrap().unwrap();
        let expected_clean = format!("{fill}\u{e9}\u{1f600}");
        assert_eq!(clean.as_str(), Some(expected_clean.as_str()));
        assert_eq!(clean.raw(), format!("\"{expected_clean}\""));
        let source_ptr = clean_doc.as_ptr() as usize;
        let source = source_ptr..source_ptr + clean_doc.len();
        assert!(
            source.contains(&(clean.as_str().unwrap().as_ptr() as usize)),
            "clean pad {pad} must borrow from source"
        );

        let escaped_doc = format!("{{\"k\":\"{fill}\\n\\uD83D\\uDE00\\\\\"}}");
        assert_same_result(&escaped_doc, &["k"], &format!("escaped pad {pad}"));
        let escaped = get(&escaped_doc, &["k"]).unwrap().unwrap();
        let expected_escaped = format!("{fill}\n\u{1f600}\\");
        assert_eq!(escaped.as_str(), Some(expected_escaped.as_str()));
        assert_eq!(escaped.raw(), format!("\"{fill}\\n\\uD83D\\uDE00\\\\\""));
        let escaped_ptr = escaped.as_str().unwrap().as_ptr() as usize;
        assert!(
            !source.contains(&escaped_ptr),
            "escaped pad {pad} must own its buffer"
        );
        let clone = escaped.clone();
        assert_eq!(clone.as_str(), escaped.as_str());
        assert_eq!(clone.raw(), escaped.raw());
        assert_eq!(format!("{clone:?}"), format!("{escaped:?}"));
    }
}

#[test]
fn escaped_key_spellings_duplicates_and_selected_raw_match_dom() {
    let src = concat!(
        " \n{\n",
        r#"  "j": 0,"#,
        r#"  "\u006a": 1,"#,
        r#"  "\u006A": {"\u006b": [10, {"inner": "a\u00e9"}]},"#,
        r#"  "a/b": 0,"#,
        r#"  "a\/b": 1,"#,
        r#"  "a\u002Fb": 2,"#,
        r#"  "a\u002fb": 3,"#,
        r#"  "back\\slash": 0,"#,
        r#"  "back\u005cslash": 4,"#,
        r#"  "q\"k": 0,"#,
        r#"  "q\u0022k": 5,"#,
        r#"  "line\nbreak": 0,"#,
        r#"  "line\u000abreak": 6,"#,
        r#"  "é": 0,"#,
        r#"  "\u00e9": 7,"#,
        r#"  "😀": 0,"#,
        r#"  "\uD83D\uDE00": 0,"#,
        r#"  "\ud83d\ude00": {"raw": "  tail\u0000 "},"#,
        r#"  "mix😀\uD83D\uDE01": {"k": 1},"#,
        r#"  "\u0000nul": 8,"#,
        r#"  "\\u0061": 9,"#,
        r#"  "a": 10"#,
        "\n}",
    );
    let paths: &[&[&str]] = &[
        &[],
        &["j"],
        &["j", "k"],
        &["j", "k", "0"],
        &["j", "k", "1", "inner"],
        &["a/b"],
        &["back\\slash"],
        &["q\"k"],
        &["line\nbreak"],
        &["é"],
        &["😀"],
        &["😀", "raw"],
        &["mix😀😁"],
        &["mix😀😁", "k"],
        &["\0nul"],
        &["\\u0061"],
        &["a"],
        &["j", "k", "2"],
        &["j", "k", "01"],
        &["missing"],
        &["J"],
        &["e\u{301}"],
    ];
    for path in paths {
        assert_same_result(src, path, &format!("escaped key {path:?}"));
    }
    assert_eq!(get(src, &["a/b"]).unwrap().unwrap().as_u64(), Some(3));
    assert_eq!(
        get(src, &["back\\slash"]).unwrap().unwrap().as_u64(),
        Some(4)
    );
    assert_eq!(get(src, &["q\"k"]).unwrap().unwrap().as_u64(), Some(5));
    assert_eq!(
        get(src, &["line\nbreak"]).unwrap().unwrap().as_u64(),
        Some(6)
    );
    assert_eq!(get(src, &["é"]).unwrap().unwrap().as_u64(), Some(7));
    assert_eq!(get(src, &["\0nul"]).unwrap().unwrap().as_u64(), Some(8));
    assert_eq!(get(src, &["\\u0061"]).unwrap().unwrap().as_u64(), Some(9));
    assert_eq!(get(src, &["a"]).unwrap().unwrap().as_u64(), Some(10));

    let j = get(src, &["j"]).unwrap().unwrap();
    assert_eq!(j.raw(), r#"{"\u006b": [10, {"inner": "a\u00e9"}]}"#);
    assert!(j.is_object());
    let inner = get(src, &["j", "k", "1", "inner"]).unwrap().unwrap();
    assert_eq!(inner.raw(), r#""a\u00e9""#);
    assert_eq!(inner.as_str(), Some("aé"));
    let source_ptr = src.as_ptr() as usize;
    let source = source_ptr..source_ptr + src.len();
    assert!(!source.contains(&(inner.as_str().unwrap().as_ptr() as usize)));
    let raw = get(src, &["😀", "raw"]).unwrap().unwrap();
    assert_eq!(raw.raw(), r#""  tail\u0000 ""#);
    assert_eq!(raw.as_str(), Some("  tail\0 "));
    assert!(!source.contains(&(raw.as_str().unwrap().as_ptr() as usize)));
}

#[test]
fn many_escaped_keys_separated_by_nested_values_match_dom() {
    let mut src = String::from(r#"{"item_0":{"which":"early","nested":["s0",{"deep":0}]}"#);
    for i in 1..96 {
        write!(
            src,
            r#","\u0069tem_{i}":{{"which":"v{i}","nested":["s{i}",{{"deep":{i}}}],"list":[1,2,3]}}"#
        )
        .unwrap();
    }
    // A late escaped spelling of item_0 overrides the earlier unescaped key.
    src.push_str(r#","\u0069\u0074em_0":{"which":"late","nested":["last",{"deep":99}]}"#);
    src.push('}');

    for i in 0..96 {
        let key = format!("item_{i}");
        assert_same_result(&src, &[key.as_str()], &format!("large escaped key {i}"));
        let nested = [key.as_str(), "nested", "1", "deep"];
        assert_same_result(&src, &nested, &format!("large escaped nested {i}"));
    }
    assert_same_result(&src, &["item_95", "list", "2"], "large escaped list");
    assert_eq!(
        get(&src, &["item_0", "which"]).unwrap().unwrap().as_str(),
        Some("late")
    );
    let late = get(&src, &["item_0", "nested", "1", "deep"])
        .unwrap()
        .unwrap();
    assert_eq!(late.as_u64(), Some(99));
    for path in [
        &["item_96"][..],
        &["item_95", "nested", "2"],
        &["ITEM_1"],
        &["item_95", "which", "extra"],
    ] {
        assert_same_result(&src, path, &format!("large escaped miss {path:?}"));
        assert!(get(&src, path).unwrap().is_none(), "miss {path:?}");
    }
}

#[test]
fn malformed_escaped_keys_match_from_str_errors() {
    let invalid = [
        r#"{"ok":1,"bad\q":2}"#,
        "{\r\n  \"ok\": 1,\r\n  \"bad\\u12\": 2\r\n}",
        r#"{"ok":1,"\uD800":2}"#,
        r#"{"ok":1,"\uDC00":2}"#,
        r#"{"ok":1,"\uD800\u0041":2}"#,
        r#"{"\u0069tem_0":1,"\u0069tem_1":2,"bad\u000g":3}"#,
        r#"{"\q":1,"ok":2}"#,
        "{\"ok\":1,\"bad\nkey\":2}",
        "{\"ok\":1,\"bad\tkey\":2}",
        "{\"ok\":1,\"bad\\",
        r#"{"ok":1,"\uDBFF\uE000":2}"#,
        "{\"ok\":1,\"bad\u{0}key\":2}",
        "{\"ok\":1,\"bad\u{1f}key\":2}",
        r#"{"ok":1,"\uD800\uD7FF":2}"#,
        r#"{"ok":1,"\U0041":2}"#,
    ];
    for src in invalid {
        let reference = from_str(src).expect_err(&format!("{src:?} must be invalid"));
        for path in [&[][..], &["ok"][..], &["item_0"][..], &["missing"][..]] {
            let ours = get(src, path).expect_err(&format!("{src:?} path {path:?}"));
            assert_error_matches(&ours, &reference, &format!("{src:?} {path:?}"));
            let slice =
                get_slice(src.as_bytes(), path).expect_err(&format!("{src:?} slice path {path:?}"));
            assert_error_matches(&slice, &reference, &format!("{src:?} slice {path:?}"));
        }
    }
}

#[test]
fn escaped_key_edge_forms_prefixes_and_duplicate_order_match_dom() {
    let src = concat!(
        "{\n",
        r#"  "a": 0,"#,
        r#"  "a\u0062": 1,"#,
        r#"  "a\u0062c": 2,"#,
        r#"  "ab": 3,"#,
        r#"  "\u0000": 4,"#,
        r#"  "\u0008\u000c\u000a\u000d\u0009": 5,"#,
        r#"  "\b\f\n\r\t": 6,"#,
        r#"  "\u001F": 7,"#,
        r#"  "\u007F": 8,"#,
        r#"  "\u0080": 9,"#,
        r#"  "\u2028": 10,"#,
        r#"  "\uD834\uDD1E": 11,"#,
        r#"  "\ud834\udd1e": 12,"#,
        r#"  "𝄞x": 13,"#,
        r#"  "𝄞\u0078": 14,"#,
        r#"  "é\u0061": 15,"#,
        r#"  "éa": 16,"#,
        r#"  "back\\slash": 17,"#,
        r#"  "back\u005cslash": 18,"#,
        r#"  "q\"k": 19,"#,
        r#"  "q\u0022k": 20,"#,
        r#"  "sl\/ash": 21,"#,
        r#"  "sl\u002fash": 22,"#,
        r#"  "": 23,"#,
        r#"  "\u0061": 24,"#,
        r#"  "a": 25,"#,
        r#"  "del\u007f": 26,"#,
        "  \"del\u{7f}\": 27\n",
        "}",
    );
    let expected = [
        ("", 23),
        ("\0", 4),
        ("\u{8}\u{c}\n\r\t", 6),
        ("\u{1f}", 7),
        ("\u{7f}", 8),
        ("\u{80}", 9),
        ("\u{2028}", 10),
        ("𝄞", 12),
        ("𝄞x", 14),
        ("éa", 16),
        ("back\\slash", 18),
        ("q\"k", 20),
        ("sl/ash", 22),
        ("a", 25),
        ("ab", 3),
        ("abc", 2),
        ("del\u{7f}", 27),
    ];
    for (key, value) in expected {
        assert_same_result(src, &[key], &format!("edge key {key:?}"));
        assert_eq!(
            get(src, &[key]).unwrap().unwrap().as_u64(),
            Some(value),
            "{key:?}"
        );
    }
    for path in [
        &["a", "missing"][..],
        &["ab", "missing"],
        &["\u{7f}", "missing"],
        &["𝄞", "x"],
        &["e\u{301}a"],
        &["A"],
        &["back\\\\slash"],
        &["\u{301}"],
    ] {
        assert_same_result(src, path, &format!("edge miss {path:?}"));
    }
    assert_eq!(get(src, &["a"]).unwrap().unwrap().raw(), "25");
    for path in [&[""][..], &["a"][..], &["𝄞x"][..], &["back\\slash"][..]] {
        assert_same_slice_result(src.as_bytes(), path, &format!("edge slice {path:?}"));
    }
}

#[test]
fn random_escaped_key_objects_and_mutations_match_dom() {
    const KEYS: &[&str] = &[
        "",
        "a",
        "ab",
        "abc",
        "a/b",
        "é",
        "éa",
        "日本語",
        "😀",
        "😀x",
        "\0",
        "line\nbreak",
        "back\\slash",
        "quote\"k",
        "\u{8}\u{c}\r\t",
        "del\u{7f}",
        "\u{1f}",
        "𝄞",
    ];
    let mut rng = Lcg::new(0x6a09_e667_f3bc_c908);
    let pick = |rng: &mut Lcg| KEYS[rng.below(KEYS.len())];
    for case in 0..150 {
        let mut doc = String::from("{");
        let members = 1 + rng.below(12);
        for member in 0..members {
            if member > 0 {
                doc.push(',');
            }
            if rng.chance(3) {
                doc.push('\n');
            }
            let key = pick(&mut rng);
            doc.push_str(&encode_string(&mut rng, key));
            doc.push(':');
            match rng.below(5) {
                0 => {
                    let _ = write!(doc, "{}", rng.below(1000));
                },
                1 => {
                    let inner = pick(&mut rng);
                    doc.push('{');
                    doc.push_str(&encode_string(&mut rng, inner));
                    doc.push(':');
                    let value = pick(&mut rng);
                    doc.push_str(&encode_string(&mut rng, value));
                    doc.push('}');
                },
                2 => {
                    doc.push('[');
                    for item in 0..rng.below(4) {
                        if item > 0 {
                            doc.push(',');
                        }
                        let value = pick(&mut rng);
                        doc.push_str(&encode_string(&mut rng, value));
                    }
                    doc.push(']');
                },
                3 => {
                    let first = pick(&mut rng);
                    let second = pick(&mut rng);
                    doc.push('{');
                    doc.push_str(&encode_string(&mut rng, first));
                    doc.push_str(":[");
                    let value = pick(&mut rng);
                    doc.push_str(&encode_string(&mut rng, value));
                    doc.push_str("],");
                    doc.push_str(&encode_string(&mut rng, second));
                    doc.push(':');
                    let _ = write!(doc, "{}", rng.below(100));
                    doc.push('}');
                },
                _ => {
                    let value = pick(&mut rng);
                    doc.push_str(&encode_string(&mut rng, value));
                },
            }
        }
        doc.push('}');

        let dom = from_str(&doc).unwrap_or_else(|e| panic!("case {case}: {e:?} doc {doc:?}"));
        let mut paths = Vec::new();
        collect_paths(&dom, &mut Vec::new(), &mut paths, 0);
        for path in &paths {
            let borrowed: Vec<&str> = path.iter().map(String::as_str).collect();
            assert_same_result(
                &doc,
                &borrowed,
                &format!("case {case} path {path:?} doc {doc:?}"),
            );
        }
        for key in KEYS {
            assert_same_result(
                &doc,
                &[key],
                &format!("case {case} key {key:?} doc {doc:?}"),
            );
            assert_same_result(
                &doc,
                &[key, "missing"],
                &format!("case {case} nested miss {key:?} doc {doc:?}"),
            );
        }

        if case % 4 == 0 {
            for mutation in 0..2 {
                let mutated = mutate_document(&mut rng, &doc);
                for path in [
                    &[][..],
                    &["a"][..],
                    &["éa"][..],
                    &["\0"][..],
                    &["a", "missing"][..],
                ] {
                    assert_same_result(
                        &mutated,
                        path,
                        &format!("case {case} mutation {mutation} {path:?} {mutated:?}"),
                    );
                }
            }
        }
    }
}
