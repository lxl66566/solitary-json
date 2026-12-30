use std::{borrow::Borrow, collections::HashSet};

use solitary_json::{Error, ErrorKind, MAX_DEPTH, Map, Str, Value, from_str};

fn ok(src: &str) -> Value<'_> {
    from_str(src).unwrap()
}

fn err(src: &str) -> Error {
    from_str(src).unwrap_err()
}

#[test]
fn defaults_and_from_conversions() {
    assert_eq!(Value::default(), Value::Null);
    assert_eq!(Str::default().as_str(), "");
    assert_eq!(Value::from(true), Value::Bool(true));
    assert_eq!(Value::from(-5_i64), Value::I64(-5));
    assert_eq!(Value::from(5_u64), Value::U64(5));
    assert_eq!(Value::from(1.5_f64), Value::F64(1.5));
    assert_eq!(Value::from("text"), Value::Str(Str::Static("text")));
    assert_eq!(
        Value::from(String::from("text")),
        Value::Str(Str::Dynamic(String::from("text")))
    );
    assert_eq!(Value::from(Str::Static("s")), Value::Str(Str::Static("s")));
    assert_eq!(
        Value::from(vec![Value::Null, Value::from(1_u64)]),
        Value::Array(vec![Value::Null, Value::from(1_u64)])
    );
    let mut map = Map::new();
    map.insert(Str::Static("k"), Value::Bool(false));
    let obj = Value::from(map);
    assert_eq!(obj["k"], Value::Bool(false));
}

#[test]
fn str_traits() {
    let static_str = Str::Static("alpha");
    let dynamic = Str::Dynamic(String::from("alpha"));
    assert_eq!(static_str, dynamic);
    assert_eq!(static_str.as_str(), "alpha");
    assert_eq!(static_str.clone().into_owned(), String::from("alpha"));
    assert_eq!(dynamic.clone().into_owned(), String::from("alpha"));
    assert_eq!(&*static_str, "alpha");
    assert_eq!(static_str.as_ref(), "alpha");
    let borrowed: &str = static_str.borrow();
    assert_eq!(borrowed, "alpha");
    assert_eq!(static_str.to_string(), "alpha");
    assert!(Str::Static("a") < Str::Static("b"));
    assert_eq!(
        Str::Static("a").cmp(&Str::Static("a")),
        std::cmp::Ordering::Equal
    );
    let set: HashSet<Str<'_>> = [Str::Static("a"), Str::Dynamic(String::from("a"))]
        .into_iter()
        .collect();
    assert_eq!(set.len(), 1);
    assert_eq!(Str::from("x").as_str(), "x");
    assert_eq!(Str::from(String::from("y")).as_str(), "y");
}

#[test]
fn value_accessors_and_variants() {
    assert!(Value::Null.is_null());
    assert!(Value::Bool(true).is_bool());
    assert!(Value::I64(-1).is_number());
    assert!(Value::U64(1).is_number());
    assert!(Value::F64(1.0).is_number());
    assert!(Value::Str(Str::Static("s")).is_str());
    assert!(Value::Array(vec![]).is_array());
    assert!(Value::Object(Map::new()).is_object());

    assert_eq!(Value::Null.as_bool(), None);
    assert_eq!(Value::Bool(true).as_bool(), Some(true));
    assert_eq!(Value::I64(-7).as_i64(), Some(-7));
    assert_eq!(Value::U64(7).as_i64(), Some(7));
    assert_eq!(Value::U64(u64::MAX).as_i64(), None);
    assert_eq!(Value::I64(-1).as_u64(), None);
    assert_eq!(Value::I64(7).as_u64(), Some(7));
    assert_eq!(Value::U64(7).as_u64(), Some(7));
    assert_eq!(Value::F64(1.0).as_i64(), None);
    assert_eq!(Value::I64(3).as_f64(), Some(3.0));
    assert_eq!(Value::U64(3).as_f64(), Some(3.0));
    assert_eq!(Value::F64(3.5).as_f64(), Some(3.5));
    assert_eq!(Value::Null.as_f64(), None);
    assert_eq!(Value::Str(Str::Static("abc")).as_str(), Some("abc"));
    assert_eq!(Value::Null.as_str(), None);

    let mut v = ok(r#"[1, "two"]"#);
    assert_eq!(v.as_array().unwrap().len(), 2);
    v.as_array_mut().unwrap().push(Value::Bool(true));
    assert_eq!(v[2], Value::Bool(true));

    let mut o = ok(r#"{"a": 1}"#);
    assert_eq!(o.as_object().unwrap().len(), 1);
    assert_eq!(o.get("a"), Some(&Value::U64(1)));
    assert_eq!(o.get("missing"), None);
    o.as_object_mut()
        .unwrap()
        .insert(Str::Static("b"), Value::U64(2));
    assert_eq!(o["b"], Value::U64(2));
    *o.get_mut("a").unwrap() = Value::U64(9);
    assert_eq!(o["a"], Value::U64(9));
}

#[test]
fn indexing_fallbacks_yield_null() {
    let v = ok(r#"{"a": [1, 2]}"#);
    assert_eq!(v["a"][0], Value::U64(1));
    assert_eq!(v["a"][1], Value::U64(2));
    assert_eq!(v["a"][2], Value::Null);
    assert_eq!(v["missing"], Value::Null);
    assert_eq!(Value::Null["x"], Value::Null);
    assert_eq!(Value::U64(5)[0], Value::Null);
    assert_eq!(v[0], Value::Null);
    assert_eq!(v.get_index(0), None);
    let mut a = ok("[10]");
    *a.get_index_mut(0).unwrap() = Value::U64(11);
    assert_eq!(a[0], Value::U64(11));
    assert_eq!(a.get_index(5), None);
}

#[test]
fn equality_rules() {
    assert_eq!(Value::Null, Value::Null);
    assert_ne!(Value::Null, Value::Bool(false));
    assert_eq!(Value::Bool(true), Value::Bool(true));
    assert_ne!(Value::Bool(true), Value::Bool(false));
    assert_eq!(Value::I64(1), Value::U64(1));
    assert_eq!(Value::U64(1), Value::I64(1));
    assert_ne!(Value::I64(-1), Value::U64(1));
    assert_ne!(Value::U64(u64::MAX), Value::I64(-1));
    assert_ne!(Value::I64(1), Value::F64(1.0));
    assert_ne!(Value::U64(1), Value::F64(1.0));
    assert_eq!(Value::F64(1.5), Value::F64(1.5));
    assert_eq!(Value::F64(-0.0), Value::F64(0.0));
    assert_ne!(Value::F64(f64::NAN), Value::F64(f64::NAN));
    assert_eq!(
        Value::Str(Str::Static("a")),
        Value::Str(Str::Dynamic("a".into()))
    );
    assert_ne!(Value::Str(Str::Static("a")), Value::Str(Str::Static("b")));
    assert_eq!(
        Value::Array(vec![Value::U64(1), Value::I64(2)]),
        Value::Array(vec![Value::U64(1), Value::U64(2)])
    );
    // Objects compare as member sets, ignoring insertion order.
    assert_eq!(ok(r#"{"a": 1, "b": 2}"#), ok(r#"{"b": 2, "a": 1}"#));
    assert_ne!(ok(r#"{"a": 1, "b": 2}"#), ok(r#"{"a": 1, "b": 3}"#));
    assert_ne!(ok(r#"{"a": 1}"#), ok(r#"{"a": 1, "b": 2}"#));
    assert_eq!(ok(r#"{"a": 1, "a": 2}"#), ok(r#"{"a": 2}"#));
}

#[test]
fn map_duplicate_keys_keep_first_position_last_value() {
    let mut map = Map::new();
    map.insert(Str::Static("a"), Value::U64(1));
    map.insert(Str::Static("b"), Value::U64(2));
    map.insert(Str::Dynamic("a".into()), Value::U64(3));
    assert_eq!(map.len(), 2);
    assert_eq!(map.get_index(0).unwrap().0.as_str(), "a");
    assert_eq!(map.get_index(1).unwrap().0.as_str(), "b");
    assert_eq!(map.get("a"), Some(&Value::U64(3)));

    let v = ok(r#"{"a": 1, "b": 2, "a": 3}"#);
    let m = v.as_object().unwrap();
    assert_eq!(m.len(), 2);
    assert_eq!(m.get_index(0).unwrap().0.as_str(), "a");
    assert_eq!(m.get_index(1).unwrap().0.as_str(), "b");
    assert_eq!(*m.get_index(0).unwrap().1, Value::U64(3));

    // Escaped keys normalize to the same member key.
    let v = ok(r#"{"a": 1, "\u0061": 2}"#);
    let m = v.as_object().unwrap();
    assert_eq!(m.len(), 1);
    assert_eq!(m.get_index(0).unwrap().0.as_str(), "a");
    assert_eq!(*m.get_index(0).unwrap().1, Value::U64(2));
}

#[test]
fn into_owned_drops_borrow_and_preserves_structure() {
    fn owned(src: &str) -> Value<'static> {
        from_str(src).unwrap().into_owned()
    }
    let v = owned(r#"{"a": [1, "two", {"b": "x\ny"}], "c": null}"#);
    assert!(matches!(&v["a"][1], Value::Str(Str::Dynamic(s)) if s == "two"));
    assert!(matches!(&v["a"][2]["b"], Value::Str(Str::Dynamic(s)) if s == "x\ny"));
    assert_eq!(v["a"][0], Value::U64(1));
    assert!(v["c"].is_null());
    let keys: Vec<&str> = v.as_object().unwrap().keys().map(Str::as_str).collect();
    assert_eq!(keys, ["a", "c"]);
}

#[test]
fn error_api_and_display() {
    let e = err("{\"a\": }");
    assert!(matches!(e.kind(), ErrorKind::Syntax(_)));
    assert_eq!(e.offset(), 6);
    assert_eq!(e.line(), 1);
    assert_eq!(e.column(), 7);
    let text = e.to_string();
    assert!(text.contains("line 1 column 7"), "{text}");

    let e = err("{\n  \"a\": }\n}");
    assert_eq!(e.kind(), &ErrorKind::Syntax("expected value".into()));
    assert_eq!(e.offset(), 9);
    assert_eq!(e.line(), 2);
    assert_eq!(e.column(), 8);

    let custom = Error::custom("boom");
    assert_eq!(custom.kind(), &ErrorKind::Custom("boom".into()));
    assert_eq!(custom.offset(), 0);
    assert_eq!(custom.line(), 0);
    assert_eq!(custom.column(), 0);
    assert_eq!(custom.to_string(), "boom");
    let _: &dyn std::error::Error = &custom;
}

#[test]
fn max_depth_export_is_usable() {
    assert_eq!(MAX_DEPTH, 1024);
    let ok_depth = format!("{}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    let v = from_str(&ok_depth).unwrap();
    assert!(v.is_array());
    let too_deep = format!(
        "{}0{}",
        "[".repeat(MAX_DEPTH + 1),
        "]".repeat(MAX_DEPTH + 1)
    );
    let e = from_str(&too_deep).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::DepthLimitExceeded);
    assert_eq!(e.offset(), MAX_DEPTH);
}

#[test]
fn errors_are_located_and_cloneable() {
    let e = err("\"abc");
    assert_eq!(e.kind(), &ErrorKind::UnterminatedString);
    assert_eq!(e, e.clone());
    let e2 = err("[1] x");
    assert_eq!(e2.kind(), &ErrorKind::TrailingCharacters);
    assert_eq!(e2.offset(), 4);
}

#[test]
fn stage1_block_boundary_string_paths() {
    let doc = r#"["clean","a\"b","c","d","e"]"#;
    for pad in 0..66 {
        let src = format!("{}{doc}", " ".repeat(pad));
        let v = from_str(&src).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 5, "pad {pad}");
        assert_eq!(v[0].as_str(), Some("clean"));
        assert_eq!(v[1].as_str(), Some("a\"b"));
        assert_eq!(v[4].as_str(), Some("e"));
    }
    let prefix = "   [\"a\",\"b\",\"c\",\"d\",";
    let unterminated = format!("{prefix}\"unterminated");
    let open = unterminated.rfind('"').unwrap();
    let e = from_str(&unterminated).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::UnterminatedString);
    assert_eq!(e.offset(), open);
    assert_eq!(e.line(), 1);
    assert_eq!(e.column(), open + 1);
}

#[test]
fn dense_clean_string_blocks_preserve_values_and_errors() {
    let clean = ["", "a", "bb", "ccc", "dddd", "eeeee", "ffffff", "ggggggg"];
    let dense = format!(
        "[{}]",
        clean
            .iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    let mixed = "[\"\",\"a\",\"bb\",\"cc\\\"c\",\"dddd\",\"eeeee\",\"ffffff\",\"ggggggg\"]";
    let bad_ctrl = "[\"a\",\"b\",\"c\",\"d\",\"e\",\"f\tg\"]";
    let unterminated = "[\"a\",\"b\",\"c\",\"d\",\"e\",\"tail";
    for pad in 0..=140 {
        let spaces = " ".repeat(pad);
        let src = format!("{spaces}{dense}");
        let value = from_str(&src).unwrap();
        let items = value.as_array().unwrap();
        assert_eq!(items.len(), clean.len(), "pad {pad}");
        for (i, expected) in clean.iter().enumerate() {
            assert_eq!(items[i].as_str(), Some(*expected), "pad {pad} item {i}");
            assert!(
                matches!(&items[i], Value::Str(Str::Static(_))),
                "pad {pad} item {i}"
            );
        }
        // One escaped element forces the block walk while clean neighbors
        // keep borrowed static storage.
        let src = format!("{spaces}{mixed}");
        let value = from_str(&src).unwrap();
        let items = value.as_array().unwrap();
        assert_eq!(items.len(), clean.len(), "pad {pad} mixed");
        for (i, expected) in clean.iter().enumerate() {
            if i == 3 {
                assert_eq!(items[i].as_str(), Some("cc\"c"), "pad {pad} mixed item {i}");
                assert!(matches!(&items[i], Value::Str(Str::Dynamic(_))));
            } else {
                assert_eq!(
                    items[i].as_str(),
                    Some(*expected),
                    "pad {pad} mixed item {i}"
                );
                assert!(matches!(&items[i], Value::Str(Str::Static(_))));
            }
        }
        let src = format!("{spaces}{bad_ctrl}");
        let e = from_str(&src).unwrap_err();
        assert!(matches!(e.kind(), ErrorKind::Syntax(_)), "pad {pad}: {e:?}");
        assert_eq!(e.offset(), src.find('\t').unwrap(), "pad {pad}");
        let src = format!("{spaces}{unterminated}");
        let open = src.rfind('"').unwrap();
        let e = from_str(&src).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::UnterminatedString, "pad {pad}");
        assert_eq!(e.offset(), open, "pad {pad}");
        assert_eq!(e.line(), 1, "pad {pad}");
        assert_eq!(e.column(), open + 1, "pad {pad}");
    }
}
