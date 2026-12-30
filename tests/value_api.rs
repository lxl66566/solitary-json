use std::{borrow::Borrow, cmp::Ordering, collections::HashSet};

use solitary_json::{Map, Str, Value, from_str, to_string};

fn ok(src: &str) -> Value<'_> {
    from_str(src).unwrap()
}

#[test]
fn from_lossless_numeric_conversions() {
    assert_eq!(Value::from(i8::MIN), Value::I64(i64::from(i8::MIN)));
    assert_eq!(Value::from(i16::MAX), Value::I64(i64::from(i16::MAX)));
    assert_eq!(Value::from(i32::MIN), Value::I64(i64::from(i32::MIN)));
    assert_eq!(Value::from(u8::MAX), Value::U64(u64::from(u8::MAX)));
    assert_eq!(Value::from(u16::MAX), Value::U64(u64::from(u16::MAX)));
    assert_eq!(Value::from(u32::MAX), Value::U64(u64::from(u32::MAX)));
    assert_eq!(Value::from(1.5_f32), Value::F64(1.5));
    assert_eq!(
        Value::from(f32::MIN_POSITIVE),
        Value::F64(f64::from(f32::MIN_POSITIVE))
    );
    assert_eq!(Value::from(f32::INFINITY), Value::F64(f64::INFINITY));
    assert!(matches!(Value::from(f32::NAN), Value::F64(f) if f.is_nan()));
}

#[test]
fn numeric_accessors_cover_boundaries() {
    assert_eq!(Value::I64(i64::MIN).as_i64(), Some(i64::MIN));
    assert_eq!(Value::I64(i64::MIN).as_u64(), None);
    assert_eq!(Value::U64(u64::MAX).as_i64(), None);
    assert_eq!(Value::U64(u64::MAX).as_u64(), Some(u64::MAX));
    let i64_max_u = u64::try_from(i64::MAX).unwrap();
    assert_eq!(Value::I64(i64::MAX).as_u64(), Some(i64_max_u));
    assert_eq!(Value::U64(i64_max_u).as_i64(), Some(i64::MAX));
    assert_eq!(Value::U64(i64_max_u + 1).as_i64(), None);
    assert_eq!(
        Value::U64(u64::MAX).as_f64(),
        Some(18_446_744_073_709_551_616.0)
    );
    assert_eq!(
        Value::I64(9_007_199_254_740_993).as_f64(),
        Some(9_007_199_254_740_992.0)
    );
    assert_eq!(
        Value::F64(-0.0).as_f64().unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(Value::F64(1.5).as_i64(), None);
    assert_eq!(Value::F64(1.5).as_u64(), None);
    for value in [
        Value::Null,
        Value::Bool(true),
        Value::Str(Str::Static("1")),
        Value::Array(Vec::new()),
        Value::Object(Map::new()),
    ] {
        assert_eq!(value.as_i64(), None);
        assert_eq!(value.as_u64(), None);
        assert_eq!(value.as_f64(), None);
    }
}

#[test]
fn indexing_missing_members_yields_null_without_inserting() {
    let mut value = ok(r#"{"a":[10,{"b":null}],"":1}"#);
    assert_eq!(value["a"][0], Value::U64(10));
    assert_eq!(value["a"][5], Value::Null);
    assert_eq!(value["a"][0]["x"], Value::Null);
    assert_eq!(value["missing"]["deeper"], Value::Null);
    assert_eq!(value[0], Value::Null);
    assert_eq!(Value::Bool(true)["a"], Value::Null);
    assert_eq!(Value::Array(vec![Value::U64(1)])["x"], Value::Null);
    assert_eq!(value[""], Value::U64(1));

    let len = value.as_object().unwrap().len();
    assert!(value.get("missing").is_none());
    assert!(value.get_mut("missing").is_none());
    assert!(value.get_index(0).is_none());
    assert!(value.get_index_mut(0).is_none());
    assert_eq!(value.as_object().unwrap().len(), len);

    let key = String::from("a");
    assert_eq!(
        value.get(key).and_then(|array| array.get_index(0)),
        Some(&Value::U64(10))
    );
    assert_eq!(
        value
            .get(Str::Static("a"))
            .and_then(|array| array.get_index(0)),
        Some(&Value::U64(10))
    );
    *value
        .get_mut("a")
        .unwrap()
        .get_index_mut(1)
        .unwrap()
        .as_object_mut()
        .unwrap()
        .get_mut("b")
        .unwrap() = Value::Bool(true);
    assert_eq!(value["a"][1]["b"], Value::Bool(true));

    assert!(Value::Null.get("a").is_none());
    assert!(Value::Null.get_mut("a").is_none());
    assert!(Value::Null.get_index(0).is_none());
    assert!(Value::Null.get_index_mut(0).is_none());
}

#[test]
fn mutable_and_slice_accessors() {
    let mut array = ok("[1, 2]");
    array.as_array_mut().unwrap().push(Value::U64(3));
    let elements = array.as_array().unwrap();
    assert_eq!(elements.len(), 3);
    assert_eq!(elements[0], Value::U64(1));
    assert_eq!(elements[2], Value::U64(3));
    assert!(array.as_object().is_none());
    assert!(array.as_object_mut().is_none());
    let taken = array.take();
    assert_eq!(taken.as_array().unwrap().len(), 3);
    assert_eq!(array, Value::Null);
    assert_eq!(array.take(), Value::Null);
    assert!(Value::Null.as_array().is_none());
    assert!(Value::Null.as_array_mut().is_none());
    assert!(Value::Null.as_str().is_none());
    assert!(Value::Null.as_bool().is_none());

    let mut object = ok(r#"{"a": 1}"#);
    object
        .as_object_mut()
        .unwrap()
        .insert(Str::Static("b"), Value::U64(2));
    *object.get_mut("a").unwrap() = Value::U64(9);
    assert_eq!(object["a"], Value::U64(9));
    assert_eq!(object["b"], Value::U64(2));
}

#[test]
fn str_static_and_dynamic_share_content_semantics() {
    let static_str = Str::Static("alpha");
    let dynamic = Str::Dynamic(String::from("alpha"));
    assert_eq!(static_str, dynamic);
    assert_eq!(dynamic, static_str);
    assert_eq!(static_str.cmp(&dynamic), Ordering::Equal);
    assert_eq!(static_str.partial_cmp(&dynamic), Some(Ordering::Equal));
    assert!(static_str >= dynamic);
    assert!(Str::Static("a") < Str::Dynamic(String::from("b")));
    assert_eq!(static_str.as_str(), "alpha");
    assert_eq!(&*static_str, "alpha");
    assert_eq!(static_str.as_ref(), "alpha");
    let borrowed: &str = dynamic.borrow();
    assert_eq!(borrowed, "alpha");
    assert_eq!(static_str.to_string(), "alpha");
    assert_eq!(format!("{static_str:>7}"), format!("{:>7}", "alpha"));
    assert_eq!(format!("{dynamic:.3}"), "alp");

    let mut set: HashSet<Str<'_>> = HashSet::new();
    set.insert(static_str.clone());
    set.insert(dynamic.clone());
    assert_eq!(set.len(), 1);
    assert!(set.contains("alpha"));
    assert!(matches!(static_str.clone(), Str::Static(_)));
    assert!(matches!(dynamic.clone(), Str::Dynamic(_)));
    assert_eq!(static_str.clone().into_owned(), String::from("alpha"));
    assert_eq!(dynamic.clone().into_owned(), String::from("alpha"));
    assert!(matches!(Str::from("x"), Str::Static("x")));
    assert!(matches!(Str::from(String::from("x")), Str::Dynamic(_)));
    assert!(matches!(Str::default(), Str::Static("")));
    assert_eq!(Str::default(), Str::from(""));
}

#[test]
fn value_equality_and_object_order() {
    let i64_max_u = u64::try_from(i64::MAX).unwrap();
    assert_eq!(Value::I64(0), Value::U64(0));
    assert_eq!(Value::I64(i64::MAX), Value::U64(i64_max_u));
    assert_eq!(Value::U64(i64_max_u), Value::I64(i64::MAX));
    assert_ne!(Value::I64(-1), Value::U64(u64::MAX));
    assert_ne!(Value::I64(i64::MAX), Value::U64(i64_max_u + 1));
    assert_ne!(Value::I64(1), Value::F64(1.0));
    assert_ne!(Value::U64(1), Value::F64(1.0));
    assert_ne!(Value::F64(1.0), Value::I64(1));
    assert_eq!(Value::F64(-0.0), Value::F64(0.0));
    assert_ne!(Value::F64(f64::NAN), Value::F64(f64::NAN));
    assert_eq!(
        Value::Str(Str::Static("s")),
        Value::Str(Str::Dynamic(String::from("s")))
    );
    assert_eq!(
        Value::Array(vec![Value::I64(1), Value::U64(2)]),
        Value::Array(vec![Value::U64(1), Value::I64(2)])
    );
    assert_ne!(Value::Null, Value::Bool(false));

    let ordered = ok(r#"{"b": [1, {"y": 2, "x": 1}], "a": 0}"#);
    let reordered = ok(r#"{"a": 0, "b": [1, {"x": 1, "y": 2}]}"#);
    assert_eq!(ordered, reordered);
    assert_eq!(to_string(&ordered), r#"{"b":[1,{"y":2,"x":1}],"a":0}"#);
    assert_eq!(to_string(&reordered), r#"{"a":0,"b":[1,{"x":1,"y":2}]}"#);
    assert_ne!(ok(r#"{"a": 1, "b": 2}"#), ok(r#"{"a": 1, "b": 3}"#));
    assert_ne!(ok(r#"{"a": 1}"#), ok(r#"{"a": 1, "b": 2}"#));
}

#[test]
fn map_duplicate_keys_keep_first_position_last_value() {
    let mut map = Map::new();
    assert_eq!(map.insert(Str::Static("a"), Value::U64(1)), None);
    map.insert(Str::Static("b"), Value::U64(2));
    assert_eq!(
        map.insert(Str::Dynamic(String::from("a")), Value::U64(3)),
        Some(Value::U64(1))
    );
    assert_eq!(map.len(), 2);
    let keys: Vec<&str> = map.keys().map(Str::as_str).collect();
    assert_eq!(keys, ["a", "b"]);
    assert_eq!(map.get("a"), Some(&Value::U64(3)));
    assert_eq!(
        map.get_index(0).map(|(_, value)| value),
        Some(&Value::U64(3))
    );

    let mut reversed = Map::new();
    reversed.insert(Str::Static("b"), Value::U64(2));
    reversed.insert(Str::Static("a"), Value::U64(3));
    assert_eq!(map, reversed);
    assert_eq!(to_string(&Value::Object(map)), r#"{"a":3,"b":2}"#);
    assert_eq!(to_string(&Value::Object(reversed)), r#"{"b":2,"a":3}"#);

    let parsed = ok(r#"{"a": 1, "b": 2, "\u0061": 3}"#);
    let parsed_map = parsed.as_object().unwrap();
    assert_eq!(parsed_map.len(), 2);
    let keys: Vec<&str> = parsed_map.keys().map(Str::as_str).collect();
    assert_eq!(keys, ["a", "b"]);
    assert_eq!(parsed_map.get("a"), Some(&Value::U64(3)));
}

#[test]
fn into_owned_owns_strings_and_keys_recursively() {
    let src = String::from(r#"{"k":[null,true,-1,2.5,"plain","a\nb",{"nested":""}],"a\tb":0}"#);
    let owned: Value<'static> = from_str(&src).unwrap().into_owned();
    drop(src);
    assert_eq!(owned["k"][0], Value::Null);
    assert_eq!(owned["k"][1], Value::Bool(true));
    assert_eq!(owned["k"][2], Value::I64(-1));
    assert_eq!(owned["k"][3], Value::F64(2.5));
    assert!(matches!(&owned["k"][4], Value::Str(Str::Dynamic(s)) if s == "plain"));
    assert!(matches!(&owned["k"][5], Value::Str(Str::Dynamic(s)) if s == "a\nb"));
    assert!(matches!(&owned["k"][6]["nested"], Value::Str(Str::Dynamic(s)) if s.is_empty()));
    let keys: Vec<&str> = owned.as_object().unwrap().keys().map(Str::as_str).collect();
    assert_eq!(keys, ["k", "a\tb"]);
    assert!(
        owned
            .as_object()
            .unwrap()
            .keys()
            .all(|key| matches!(key, Str::Dynamic(_)))
    );

    let again: Value<'static> = owned.into_owned();
    assert_eq!(
        again["k"][4],
        Value::Str(Str::Dynamic(String::from("plain")))
    );
    assert_eq!(Value::Null.into_owned(), Value::Null);
    assert_eq!(Value::Bool(false).into_owned(), Value::Bool(false));
    assert_eq!(
        Value::Array(Vec::new()).into_owned(),
        Value::Array(Vec::new())
    );
    assert_eq!(
        Value::Object(Map::new()).into_owned(),
        Value::Object(Map::new())
    );
}

#[test]
fn dom_object_map_entry_removal_retain_and_sort() {
    let mut value = ok(r#"{"b":1,"\u0061":2,"a":3,"c":4}"#);
    {
        let map = value.as_object_mut().unwrap();
        assert_eq!(map.len(), 3);
        assert_eq!(map.get("a"), Some(&Value::U64(3)));
        let (key, stored) = map.get_key_value("a").unwrap();
        assert_eq!(key.as_str(), "a");
        assert!(matches!(key, Str::Dynamic(_)));
        assert_eq!(stored, &Value::U64(3));

        *map.entry(Str::Static("a"))
            .and_modify(|value| *value = Value::U64(30))
            .or_insert(Value::Null) = Value::U64(31);
        assert_eq!(map.keys().map(Str::as_str).collect::<Vec<_>>(), [
            "b", "a", "c"
        ]);
        assert_eq!(map.get("a"), Some(&Value::U64(31)));
        assert!(matches!(map.get_key_value("a").unwrap().0, Str::Dynamic(_)));
        assert_eq!(
            *map.entry(Str::Static("d")).or_insert_with(|| Value::U64(5)),
            Value::U64(5)
        );
        assert_eq!(*map.entry(Str::Static("b")).or_default(), Value::U64(1));
    }
    assert_eq!(to_string(&value), r#"{"b":1,"a":31,"c":4,"d":5}"#);

    {
        let map = value.as_object_mut().unwrap();
        assert_eq!(map.shift_remove(&Str::Static("a")), Some(Value::U64(31)));
        assert_eq!(map.keys().map(Str::as_str).collect::<Vec<_>>(), [
            "b", "c", "d"
        ]);
        map.retain(|key, stored| {
            if key.as_str() == "c" {
                *stored = Value::U64(40);
                false
            } else {
                true
            }
        });
    }
    assert_eq!(to_string(&value), r#"{"b":1,"d":5}"#);

    {
        let map = value.as_object_mut().unwrap();
        map.insert(Str::Static("a"), Value::U64(9));
        map.sort_keys();
        assert_eq!(map.swap_remove("b"), Some(Value::U64(1)));
        map.insert(Str::Static("b"), Value::U64(7));
    }
    assert_eq!(to_string(&value), r#"{"a":9,"d":5,"b":7}"#);
}
