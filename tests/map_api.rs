//! Object-map ergonomics, hashing contract, and compact layout tests.

use std::{hash::BuildHasher, mem::size_of};

use solitary_json::{Map, MapBuildHasher, Str, Value, to_string, value::MapEntry};

fn map_key_names(map: &Map<'_>) -> Vec<String> {
    map.keys().map(|key| key.as_str().to_owned()).collect()
}

#[test]
fn map_hasher_is_zero_sized_and_value_stays_compact() {
    assert_eq!(size_of::<MapBuildHasher>(), 0);
    #[cfg(target_pointer_width = "64")]
    {
        assert_eq!(size_of::<Map<'static>>(), 24);
        assert_eq!(size_of::<Value<'static>>(), 32);
    }
}

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn map_value_and_str_are_send_and_sync() {
    assert_send_sync::<Str<'static>>();
    assert_send_sync::<Value<'static>>();
    assert_send_sync::<Map<'static>>();
}

#[test]
fn map_key_hashes_match_str_lookups() {
    let hasher = MapBuildHasher;
    for key in ["", "a", "short", "a longer object key with spaces"] {
        let expected = hasher.hash_one(key);
        assert_eq!(hasher.hash_one(Str::Static(key)), expected);
        assert_eq!(hasher.hash_one(Str::Dynamic(key.to_owned())), expected);
    }
}

#[test]
fn map_construction_collect_extend_and_duplicate_semantics() {
    let mut map = Map::new();
    assert!(map.is_empty());
    assert_eq!(map, Map::default());

    map.insert(Str::Static("a"), Value::U64(1));
    assert_eq!(
        map.insert(Str::Dynamic(String::from("a")), Value::U64(3)),
        Some(Value::U64(1))
    );
    map.insert(Str::Static("b"), Value::U64(2));
    assert_eq!(map.len(), 2);
    assert_eq!(map.get("a"), Some(&Value::U64(3)));
    assert_eq!(map.keys().map(Str::as_str).collect::<Vec<_>>(), ["a", "b"]);

    let mut reserved = Map::with_capacity(8);
    assert!(reserved.capacity() >= 8);
    reserved.insert(Str::Static("k"), Value::Null);
    reserved.reserve(reserved.len());
    reserved.insert(
        Str::Static("n"),
        Value::U64(u64::try_from(reserved.len()).unwrap()),
    );
    assert_eq!(reserved.get("k"), Some(&Value::Null));
    assert_eq!(reserved.get("n"), Some(&Value::U64(1)));
    assert_eq!(reserved.len(), 2);

    let collected = [
        (Str::Static("x"), Value::Bool(true)),
        (Str::Static("y"), Value::U64(2)),
    ]
    .into_iter()
    .collect::<Map<'_>>();
    assert_eq!(collected.get("x"), Some(&Value::Bool(true)));

    let from_array = Map::from([
        (Str::Static("y"), Value::U64(2)),
        (Str::Static("x"), Value::Bool(true)),
    ]);
    assert_eq!(from_array, collected);

    let mut extended = Map::new();
    extended.extend([
        (Str::Static("first"), Value::U64(1)),
        (Str::Static("second"), Value::U64(2)),
        (Str::Static("first"), Value::U64(3)),
    ]);
    assert_eq!(extended.keys().map(Str::as_str).collect::<Vec<_>>(), [
        "first", "second"
    ]);
    assert_eq!(extended.get("first"), Some(&Value::U64(3)));
}

#[test]
fn map_lookup_indexing_and_mutation() {
    let mut map: Map<'_> = [
        (Str::Static("alpha"), Value::U64(1)),
        (Str::Dynamic(String::from("beta")), Value::U64(2)),
    ]
    .into_iter()
    .collect();

    assert_eq!(map.get("alpha"), Some(&Value::U64(1)));
    let beta = String::from("beta");
    assert_eq!(map.get(beta.as_str()), Some(&Value::U64(2)));
    assert_eq!(
        map.get(&Str::Dynamic(String::from("beta"))),
        Some(&Value::U64(2))
    );
    assert!(map.contains_key("alpha"));
    assert!(!map.contains_key("missing"));

    assert_eq!(map["alpha"], Value::U64(1));
    assert_eq!(map[1], Value::U64(2));
    assert_eq!(map.get_index(0).map(|(key, _)| key.as_str()), Some("alpha"));
    map["alpha"] = Value::U64(10);
    *map.get_mut("beta").unwrap() = Value::U64(20);
    assert_eq!(map["alpha"], Value::U64(10));
    assert_eq!(
        map.get_index(1).map(|(key, value)| (key.as_str(), value)),
        Some(("beta", &Value::U64(20)))
    );

    let debug = format!("{map:?}");
    assert!(debug.contains("alpha") && debug.contains("beta"));

    let object = Value::Object(map.clone());
    assert_eq!(object["alpha"], Value::U64(10));
    assert_eq!(object.get("beta"), Some(&Value::U64(20)));
}

#[test]
fn map_iteration_and_equality_ignore_insertion_order() {
    let map: Map<'_> = [
        (Str::Static("b"), Value::U64(2)),
        (Str::Static("a"), Value::U64(1)),
    ]
    .into_iter()
    .collect();

    let borrowed: Vec<(&str, u64)> = (&map)
        .into_iter()
        .map(|(key, value)| (key.as_str(), value.as_u64().unwrap()))
        .collect();
    assert_eq!(borrowed, [("b", 2), ("a", 1)]);
    assert_eq!(
        map.iter()
            .map(|(key, value)| (key.as_str(), value.as_u64().unwrap()))
            .collect::<Vec<_>>(),
        borrowed
    );

    let mut mutable = map.clone();
    for (_, value) in &mut mutable {
        *value = Value::U64(9);
    }
    assert_eq!(mutable.get("a"), Some(&Value::U64(9)));

    let reversed: Map<'_> = [
        (Str::Static("a"), Value::U64(9)),
        (Str::Static("b"), Value::U64(9)),
    ]
    .into_iter()
    .collect();
    assert_eq!(mutable, reversed);
    assert_eq!(to_string(&Value::Object(map.clone())), r#"{"b":2,"a":1}"#);

    let keys: Vec<String> = map.clone().into_keys().map(Str::into_owned).collect();
    assert_eq!(keys, [String::from("b"), String::from("a")]);
    let values: Vec<u64> = map
        .clone()
        .into_values()
        .map(|value| value.as_u64().unwrap())
        .collect();
    assert_eq!(values, [2, 1]);
    let slice = map.clone().into_boxed_slice();
    assert_eq!(slice.len(), 2);
    assert_eq!(
        slice
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_u64().unwrap()))
            .collect::<Vec<_>>(),
        [("b", 2), ("a", 1)]
    );

    let owned: Vec<(String, u64)> = map
        .into_iter()
        .map(|(key, value)| (key.into_owned(), value.as_u64().unwrap()))
        .collect();
    assert_eq!(owned, [(String::from("b"), 2), (String::from("a"), 1),]);
}

#[cfg(feature = "serde")]
#[test]
fn map_serde_roundtrip_keeps_order_and_duplicate_semantics() {
    use solitary_json::{de, ser};

    let map: Map<'_> = de::from_str(r#"{"b":2,"a":1,"\u0061":3}"#).unwrap();
    assert_eq!(map.keys().map(Str::as_str).collect::<Vec<_>>(), ["b", "a"]);
    assert!(matches!(map.keys().next(), Some(Str::Static("b"))));
    assert_eq!(map.get("a"), Some(&Value::U64(3)));
    assert_eq!(ser::to_string(&map).unwrap(), r#"{"b":2,"a":3}"#);

    let empty: Map<'_> = de::from_str("{}").unwrap();
    assert!(empty.is_empty());
    assert_eq!(ser::to_string(&empty).unwrap(), "{}");

    let from_json: Map<'_> = serde_json::from_str(r#"{"b":2,"a":1,"\u0061":3}"#).unwrap();
    assert_eq!(from_json, map);
    assert_eq!(serde_json::to_string(&map).unwrap(), r#"{"b":2,"a":3}"#);
}

#[test]
fn parsed_object_duplicate_at_small_limit_stays_small() {
    let src = r#"{"k0":0,"k1":1,"k2":2,"k3":3,"k4":4,"k5":5,"k6":6,"k7":7,"k8":8,"k4":44}"#;
    let value = solitary_json::from_str(src).unwrap();
    let map = value.as_object().unwrap();
    assert_eq!(map.len(), 9);
    assert!(map.capacity() <= 9);
    assert_eq!(
        map.get_index(4).map(|(key, value)| (key.as_str(), value)),
        Some(("k4", &Value::U64(44)))
    );
    assert_eq!(
        map_key_names(map),
        (0..9).map(|i| format!("k{i}")).collect::<Vec<_>>()
    );
}

#[test]
fn parsed_object_growth_preserves_order_and_duplicate_semantics() {
    use std::fmt::Write as _;

    let mut src = String::from("{");
    for i in 0..45_usize {
        if i != 0 {
            src.push(',');
        }
        let _ = write!(src, "\"k{i}\":{i}");
    }
    src.push_str(",\"k0\":999}");
    let value = solitary_json::from_str(&src).unwrap();
    let map = value.as_object().unwrap();
    assert_eq!(map.len(), 45);
    assert_eq!(map.get_index(0).unwrap().0.as_str(), "k0");
    assert_eq!(*map.get_index(0).unwrap().1, Value::U64(999));
    for i in 0..45_usize {
        let (key, value) = map.get_index(i).unwrap();
        assert_eq!(key.as_str(), format!("k{i}"));
        if i != 0 {
            assert_eq!(*value, Value::U64(u64::try_from(i).unwrap()));
        }
    }
}

#[test]
fn map_spills_to_large_and_preserves_duplicate_semantics() {
    let mut map = Map::new();
    for i in 0..32u64 {
        assert_eq!(
            map.insert(Str::Dynamic(format!("k{i}")), Value::U64(i)),
            None
        );
    }
    assert_eq!(map.len(), 32);
    assert!(map.capacity() >= 32);

    assert_eq!(
        map.insert(Str::Static("k0"), Value::U64(999)),
        Some(Value::U64(0))
    );
    assert_eq!(
        map.get_index(0).map(|(key, value)| (key.as_str(), value)),
        Some(("k0", &Value::U64(999)))
    );
    assert!(matches!(map.get_index(0).unwrap().0, Str::Dynamic(_)));
    assert_eq!(
        map.get_index(31).map(|(key, value)| (key.as_str(), value)),
        Some(("k31", &Value::U64(31)))
    );

    let lookup = Str::Dynamic(String::from("k5"));
    assert_eq!(map.get(&lookup), Some(&Value::U64(5)));
    assert_eq!(map.get(lookup.as_str()), Some(&Value::U64(5)));
    assert!(map.contains_key("k31"));
    assert!(!map.contains_key("missing"));
    assert_eq!(
        map.get_mut("k5")
            .map(|value| std::mem::replace(value, Value::U64(55))),
        Some(Value::U64(5))
    );
    map["k6"] = Value::U64(66);
    map[7] = Value::U64(77);
    assert_eq!(map["k5"], Value::U64(55));
    assert_eq!(map["k6"], Value::U64(66));
    assert_eq!(map[7], Value::U64(77));
    assert_eq!(map.get_index(7).map(|(key, _)| key.as_str()), Some("k7"));
    *map.get_mut("k8").unwrap() = Value::U64(88);
    assert_eq!(map.get("k8"), Some(&Value::U64(88)));
}

#[test]
fn map_small_block_capacity_and_direct_spill_headroom() {
    assert_eq!(Map::new().capacity(), 0);
    assert_eq!(Map::with_capacity(0).capacity(), 0);
    assert_eq!(Map::with_capacity(1).capacity(), 1);
    assert_eq!(Map::with_capacity(3).capacity(), 3);
    for capacity in [4, 5, 8, 9] {
        let map = Map::with_capacity(capacity);
        assert_eq!(map.capacity(), 9);
    }

    let mut map = Map::with_capacity(4);
    for i in 0..9u64 {
        assert_eq!(
            map.insert(Str::Dynamic(format!("k{i}")), Value::U64(i)),
            None
        );
    }
    assert_eq!(map.capacity(), 9);

    // The tenth member spills into an index table with room for 14 entries.
    assert_eq!(map.insert(Str::Static("k9"), Value::U64(9)), None);
    let spilled = map.capacity();
    assert!(spilled >= 14);
    for i in 10..14u64 {
        assert_eq!(
            map.insert(Str::Dynamic(format!("k{i}")), Value::U64(i)),
            None
        );
    }
    assert_eq!(map.capacity(), spilled);
    assert_eq!(map.len(), 14);
    for i in 0..14u64 {
        assert_eq!(map.get(format!("k{i}").as_str()), Some(&Value::U64(i)));
    }
}

#[test]
fn map_duplicate_key_comparison_covers_length_classes_and_byte_positions() {
    for len in 0..=24usize {
        let key: String = core::iter::repeat_n('a', len).collect();
        let mut map = Map::new();
        assert_eq!(map.insert(Str::Static(&key), Value::U64(1)), None);
        for pos in 0..len {
            let mut near = key.clone().into_bytes();
            near[pos] = b'b';
            let near = String::from_utf8(near).unwrap();
            let mut probe = map.clone();
            assert_eq!(
                probe.insert(Str::Dynamic(near), Value::U64(2)),
                None,
                "len={len} pos={pos} must stay distinct"
            );
            assert_eq!(probe.len(), 2);
        }
        assert_eq!(
            map.insert(Str::Dynamic(key.clone()), Value::U64(3)),
            Some(Value::U64(1)),
            "len={len} duplicate must update the value"
        );
        assert_eq!(map.len(), 1);
        assert_eq!(map.get(key.as_str()), Some(&Value::U64(3)));
    }

    let mut map = Map::new();
    assert_eq!(map.insert(Str::Static("é"), Value::U64(1)), None);
    assert_eq!(
        map.insert(Str::Dynamic(String::from("é")), Value::U64(2)),
        Some(Value::U64(1))
    );
    assert_eq!(map.insert(Str::Static("e\u{0301}"), Value::U64(3)), None);
    assert_eq!(map.len(), 2);
}

#[test]
fn map_reserve_and_capacity_bounds() {
    let mut map = Map::new();
    assert_eq!(map.capacity(), 0);
    map.reserve(100);
    assert!(map.capacity() >= 1);
    assert!(map.capacity() <= 9);
    map.insert(Str::Static("a"), Value::U64(1));
    map.reserve(map.len());
    assert_eq!(map.get("a"), Some(&Value::U64(1)));

    let mut same_capacity = Map::with_capacity(8);
    assert!(same_capacity.capacity() >= 8);
    same_capacity.insert(Str::Static("k"), Value::Null);
    assert_eq!(same_capacity.get("k"), Some(&Value::Null));

    let mut large = Map::with_capacity(32);
    assert!(large.capacity() >= 32);
    large.insert(Str::Static("a"), Value::U64(1));
    large.reserve(16);
    assert!(large.capacity() >= 17);
    assert_eq!(large.get("a"), Some(&Value::U64(1)));
}

#[test]
fn map_reserve_grows_partial_small_capacity() {
    // Reserving past a small map's spare capacity covers the entries already
    // present plus the request.
    let mut map = Map::new();
    map.insert(Str::Static("a"), Value::U64(1));
    assert_eq!(map.capacity(), 4);
    map.reserve(4);
    let reserved = map.capacity();
    assert!((5..=9).contains(&reserved));
    for i in 1..5u64 {
        map.insert(Str::Dynamic(format!("k{i}")), Value::U64(i + 1));
        assert_eq!(map.capacity(), reserved);
    }
    assert_eq!(map.len(), 5);
    assert_eq!(map.get("a"), Some(&Value::U64(1)));

    map.reserve(100);
    assert_eq!(map.capacity(), 9);
    for i in 5..9u64 {
        map.insert(Str::Dynamic(format!("k{i}")), Value::U64(i + 1));
        assert_eq!(map.capacity(), 9);
    }
    assert_eq!(map.len(), 9);
    for i in 1..9u64 {
        let key = format!("k{i}");
        assert_eq!(map.get(key.as_str()), Some(&Value::U64(i + 1)));
    }

    let mut exact = Map::with_capacity(3);
    exact.insert(Str::Static("a"), Value::U64(1));
    assert_eq!(exact.capacity(), 3);
    exact.reserve(3);
    assert!((4..=9).contains(&exact.capacity()));
    assert_eq!(exact.get("a"), Some(&Value::U64(1)));

    let mut hint = Map::with_capacity(1);
    hint.reserve(4);
    assert!((4..=9).contains(&hint.capacity()));
    assert_eq!(hint.len(), 0);
}

#[test]
fn map_small_capacity_stays_bounded_across_initial_heights() {
    for start in 0..=9usize {
        let mut map = Map::with_capacity(start);
        for i in 0..9u64 {
            assert_eq!(
                map.insert(Str::Dynamic(format!("k{i}")), Value::U64(i)),
                None,
                "start {start} len {i}"
            );
            assert!(map.capacity() <= 9, "start {start} len {i}");
        }
        assert_eq!(map.len(), 9);
        assert_eq!(map.insert(Str::Static("k9"), Value::U64(9)), None);
        assert_eq!(map.len(), 10);
        assert!(map.capacity() >= 10, "start {start}");
        for i in 0..10u64 {
            let key = format!("k{i}");
            assert_eq!(map.get(key.as_str()), Some(&Value::U64(i)), "start {start}");
        }
    }
}

#[test]
fn map_equality_compares_across_representations() {
    let small: Map<'_> = [
        (Str::Static("a"), Value::U64(1)),
        (Str::Static("b"), Value::U64(2)),
    ]
    .into_iter()
    .collect();
    let mut large = Map::with_capacity(32);
    large.insert(Str::Static("b"), Value::U64(2));
    large.insert(Str::Static("a"), Value::U64(1));
    assert_eq!(small, large);
    assert_eq!(large, small);
    assert_eq!(Map::new(), Map::with_capacity(32));

    let mut different = large.clone();
    different.insert(Str::Static("a"), Value::U64(3));
    assert_ne!(small, different);
    assert_ne!(different, small);

    let mut large_clone = Map::with_capacity(32);
    large_clone.clone_from(&large);
    assert_eq!(large_clone, large);
    let mut small_clone = Map::new();
    small_clone.clone_from(&small);
    assert_eq!(small_clone, small);
    let mut swapped = Map::with_capacity(0);
    swapped.clone_from(&large);
    assert_eq!(swapped, large);
    let mut shrunk = Map::with_capacity(32);
    shrunk.clone_from(&small);
    assert_eq!(shrunk, small);
}

#[test]
fn map_large_iterators_and_collect() {
    let entries: Vec<(Str<'_>, Value<'_>)> = (0..16u64)
        .map(|i| (Str::Dynamic(format!("k{i}")), Value::U64(i)))
        .collect();
    let mut map: Map<'_> = entries.iter().cloned().collect();
    let original = map.clone();
    assert_eq!(map.len(), 16);
    assert_eq!(map.keys().len(), 16);
    assert_eq!(map.keys().next().map(Str::as_str), Some("k0"));
    let mut keys = map.keys();
    assert_eq!(keys.next_back().map(Str::as_str), Some("k15"));
    assert_eq!(keys.len(), 15);
    let mut values = map.values();
    assert_eq!(values.next().and_then(Value::as_u64), Some(0));
    assert_eq!(values.next_back().and_then(Value::as_u64), Some(15));
    assert_eq!(values.len(), 14);

    for (index, (key, value)) in map.iter_mut().enumerate() {
        assert_eq!(key.as_str(), format!("k{index}"));
        *value = Value::U64(value.as_u64().unwrap() + 100);
    }
    for value in map.values_mut() {
        *value = Value::U64(value.as_u64().unwrap() + 1);
    }
    assert_eq!(map.get("k0"), Some(&Value::U64(101)));
    assert_eq!(map.get("k15"), Some(&Value::U64(116)));

    let borrowed: Vec<(&str, u64)> = (&map)
        .into_iter()
        .map(|(key, value)| (key.as_str(), value.as_u64().unwrap()))
        .collect();
    assert_eq!(borrowed.len(), 16);
    let mut reverse = map.iter();
    assert_eq!(
        reverse
            .next_back()
            .map(|(key, value)| (key.as_str(), value.as_u64().unwrap())),
        Some(("k15", 116))
    );

    let boxed = map.clone().into_boxed_slice();
    assert_eq!(boxed.len(), 16);
    let boxed_pairs: Vec<_> = boxed.iter().collect();
    assert_eq!(boxed_pairs[0].0.as_str(), "k0");
    assert_eq!(*boxed_pairs[15].1, Value::U64(116));

    let into_keys: Vec<String> = map.clone().into_keys().map(Str::into_owned).collect();
    assert_eq!(into_keys.len(), 16);
    assert_eq!(into_keys[15], "k15");
    let into_values: Vec<u64> = map
        .clone()
        .into_values()
        .map(|value| value.as_u64().unwrap())
        .collect();
    assert_eq!(into_values[0], 101);
    let mut into_iter = map.clone().into_iter();
    assert_eq!(into_iter.len(), 16);
    assert_eq!(
        into_iter
            .next()
            .map(|(key, value)| (key.as_str().to_owned(), value)),
        Some((String::from("k0"), Value::U64(101)))
    );
    assert_eq!(
        into_iter
            .next_back()
            .map(|(key, value)| (key.as_str().to_owned(), value)),
        Some((String::from("k15"), Value::U64(116)))
    );

    let mut extended = Map::new();
    extended.extend(entries.clone());
    assert_eq!(extended, original);
    let collected_again: Map<'_> = entries.into_iter().collect();
    assert_eq!(collected_again, original);
}

#[cfg(feature = "serde")]
#[test]
fn map_large_serde_roundtrip_preserves_order_and_duplicates() {
    use std::fmt::Write as _;

    use solitary_json::{de, ser};

    let mut doc = String::from("{");
    for i in 0..16 {
        write!(doc, "\"k{i}\":{i},").unwrap();
    }
    doc.push_str("\"k0\":99,\"\\u006b1\":98}");
    let map: Map<'_> = de::from_str(&doc).unwrap();
    assert_eq!(map.len(), 16);
    assert_eq!(
        map.get_index(0).map(|(key, value)| (key.as_str(), value)),
        Some(("k0", &Value::U64(99)))
    );
    assert_eq!(map.get("k1"), Some(&Value::U64(98)));
    assert_eq!(map.get("k15"), Some(&Value::U64(15)));

    let mut expected = String::from("{");
    for i in 0..16 {
        if i != 0 {
            expected.push(',');
        }
        let value = if i == 0 {
            99
        } else if i == 1 {
            98
        } else {
            i
        };
        write!(expected, "\"k{i}\":{value}").unwrap();
    }
    expected.push('}');
    assert_eq!(ser::to_string(&map).unwrap(), expected);
    assert_eq!(serde_json::to_string(&map).unwrap(), expected);

    let empty = Map::with_capacity(32);
    assert!(empty.is_empty());
    assert_eq!(ser::to_string(&empty).unwrap(), "{}");
    let roundtrip: Map<'_> = serde_json::from_str(&expected).unwrap();
    assert_eq!(roundtrip, map);
}

#[test]
fn map_small_boundary_spills_with_duplicate_semantics() {
    let mut map = Map::new();
    for i in 0..9u64 {
        assert_eq!(
            map.insert(Str::Dynamic(format!("k{i}")), Value::U64(i)),
            None
        );
    }
    assert_eq!(map.len(), 9);
    assert!(map.capacity() <= 9);

    // Updating a duplicate on a full small map stays small and keeps the key.
    assert_eq!(
        map.insert(Str::Static("k4"), Value::U64(40)),
        Some(Value::U64(4))
    );
    assert_eq!(map.len(), 9);
    assert_eq!(
        map.get_index(4).map(|(key, value)| (key.as_str(), value)),
        Some(("k4", &Value::U64(40)))
    );
    assert!(matches!(map.get_index(4).unwrap().0, Str::Dynamic(_)));

    // The tenth distinct key spills and keeps insertion order and values.
    assert_eq!(map.insert(Str::Static("k9"), Value::U64(9)), None);
    assert_eq!(map.len(), 10);
    assert!(map.capacity() >= 10);
    for index in 0..10usize {
        let key = format!("k{index}");
        let expected = if index == 4 {
            40
        } else {
            u64::try_from(index).unwrap()
        };
        assert_eq!(
            map.get_index(index)
                .map(|(key, value)| (key.as_str(), value)),
            Some((key.as_str(), &Value::U64(expected)))
        );
    }

    // Replacing a duplicate after spill updates the value at the first
    // position and keeps the original key storage.
    assert_eq!(
        map.insert(Str::Static("k1"), Value::U64(100)),
        Some(Value::U64(1))
    );
    assert_eq!(map.len(), 10);
    assert_eq!(
        map.get_index(1).map(|(key, value)| (key.as_str(), value)),
        Some(("k1", &Value::U64(100)))
    );
    assert!(matches!(map.get_index(1).unwrap().0, Str::Dynamic(_)));
    assert_eq!(
        map.insert(Str::Dynamic(String::from("k9")), Value::U64(9)),
        Some(Value::U64(9))
    );
    assert_eq!(
        map.get_index(9).map(|(key, value)| (key.as_str(), value)),
        Some(("k9", &Value::U64(9)))
    );
    assert!(matches!(map.get_index(9).unwrap().0, Str::Static(_)));

    let keys: Vec<&str> = map.keys().map(Str::as_str).collect();
    let expected_keys: Vec<String> = (0..10).map(|i| format!("k{i}")).collect();
    let expected_refs: Vec<&str> = expected_keys.iter().map(String::as_str).collect();
    assert_eq!(keys, expected_refs);
}

#[test]
fn map_reserve_small_limit_and_full_spill() {
    let mut map = Map::new();
    map.reserve(9);
    assert!(map.capacity() >= 9);
    assert!(map.capacity() <= 9);
    map.reserve(1);
    assert!(map.capacity() <= 9);

    for i in 0..9u64 {
        assert_eq!(
            map.insert(Str::Dynamic(format!("k{i}")), Value::U64(i)),
            None
        );
    }
    assert_eq!(map.len(), 9);
    assert!(map.capacity() <= 9);
    map.reserve(0);
    assert_eq!(map.len(), 9);
    assert!(map.capacity() <= 9);

    // Reserving on a full small map spills immediately and preserves entries.
    map.reserve(5);
    assert!(map.capacity() >= 14);
    assert_eq!(map.len(), 9);
    for i in 0..9u64 {
        let key = format!("k{i}");
        assert_eq!(map.get(key.as_str()), Some(&Value::U64(i)));
    }
    map.insert(Str::Static("k9"), Value::U64(9));
    assert_eq!(map.len(), 10);
    assert_eq!(
        map.get_index(9).map(|(key, value)| (key.as_str(), value)),
        Some(("k9", &Value::U64(9)))
    );
}

#[test]
fn map_extend_keeps_existing_large_capacity() {
    let mut large = Map::with_capacity(32);
    assert!(large.capacity() >= 32);
    large.extend((0..10u64).map(|i| (Str::Dynamic(format!("k{i}")), Value::U64(i))));
    assert_eq!(large.len(), 10);
    assert!(large.capacity() >= 32);
    assert_eq!(large.get("k9"), Some(&Value::U64(9)));

    let mut small = Map::with_capacity(9);
    small.extend((0..10u64).map(|i| (Str::Dynamic(format!("k{i}")), Value::U64(i))));
    assert_eq!(small.len(), 10);
    assert!(small.capacity() >= 10);
    assert_eq!(small.get("k0"), Some(&Value::U64(0)));
}

#[test]
fn map_equality_cross_repr_ignores_order_and_key_storage() {
    let small: Map<'_> = [
        (Str::Static("a"), Value::U64(1)),
        (Str::Dynamic(String::from("b")), Value::U64(2)),
    ]
    .into_iter()
    .collect();
    let mut large = Map::with_capacity(16);
    large.insert(Str::Dynamic(String::from("b")), Value::U64(2));
    large.insert(Str::Static("a"), Value::U64(1));
    assert_eq!(small, large);
    assert_eq!(large, small);

    let mut other_large = Map::with_capacity(16);
    other_large.insert(Str::Static("a"), Value::U64(1));
    other_large.insert(Str::Dynamic(String::from("b")), Value::U64(2));
    assert_eq!(large, other_large);

    other_large.insert(Str::Dynamic(String::from("c")), Value::U64(3));
    assert_ne!(large, other_large);
    assert_ne!(other_large, large);
}

fn assert_borrowed_and_owned_iterators(map: &Map<'_>, expected: &[(String, u64)]) {
    let pairs: Vec<(&str, u64)> = expected
        .iter()
        .map(|(key, value)| (key.as_str(), *value))
        .collect();
    let len = pairs.len();
    assert_eq!(map.len(), len);
    assert_eq!(map.iter().len(), len);
    assert_eq!(map.iter().size_hint(), (len, Some(len)));

    let mut iter = map.iter();
    assert_eq!(
        iter.next()
            .map(|(key, value)| (key.as_str(), value.as_u64().unwrap())),
        pairs.first().copied()
    );
    assert_eq!(iter.len(), len - 1);
    assert_eq!(
        iter.next_back()
            .map(|(key, value)| (key.as_str(), value.as_u64().unwrap())),
        pairs.last().copied()
    );
    assert_eq!(
        iter.map(|(key, value)| (key.as_str().to_owned(), value.as_u64().unwrap()))
            .collect::<Vec<_>>(),
        expected[1..len - 1]
    );

    let keys: Vec<&str> = map.keys().map(Str::as_str).collect();
    assert_eq!(keys, pairs.iter().map(|(key, _)| *key).collect::<Vec<_>>());
    let mut keys = map.keys();
    assert_eq!(keys.len(), len);
    assert_eq!(
        keys.next_back().map(Str::as_str),
        pairs.last().map(|(key, _)| *key)
    );

    let mut values = map.values();
    assert_eq!(values.len(), len);
    assert_eq!(values.next().and_then(Value::as_u64), Some(pairs[0].1));
    assert_eq!(
        values.next_back().and_then(Value::as_u64),
        Some(pairs[len - 1].1)
    );

    let mut mutable = map.clone();
    let reversed: Vec<u64> = mutable
        .values_mut()
        .rev()
        .map(|value| value.as_u64().unwrap())
        .collect();
    assert_eq!(
        reversed,
        pairs
            .iter()
            .rev()
            .map(|(_, value)| *value)
            .collect::<Vec<_>>()
    );

    let mut owned = map.clone().into_iter();
    assert_eq!(owned.len(), len);
    assert_eq!(owned.size_hint(), (len, Some(len)));
    assert_eq!(
        owned
            .next()
            .map(|(key, value)| (key.as_str().to_owned(), value.as_u64().unwrap())),
        Some(expected[0].clone())
    );
    assert_eq!(
        owned
            .next_back()
            .map(|(key, value)| (key.as_str().to_owned(), value.as_u64().unwrap())),
        Some(expected[len - 1].clone())
    );
    assert_eq!(
        owned
            .map(|(key, value)| (key.as_str().to_owned(), value.as_u64().unwrap()))
            .collect::<Vec<_>>(),
        expected[1..len - 1]
    );

    let mut into_keys = map.clone().into_keys();
    assert_eq!(into_keys.len(), len);
    assert_eq!(
        into_keys.next_back().map(Str::into_owned),
        Some(expected[len - 1].0.clone())
    );
    let mut into_values = map.clone().into_values();
    assert_eq!(into_values.len(), len);
    assert_eq!(
        into_values.next().map(|value| value.as_u64().unwrap()),
        Some(expected[0].1)
    );
    assert_eq!(
        into_values.next_back().map(|value| value.as_u64().unwrap()),
        Some(expected[len - 1].1)
    );
    assert_eq!(
        into_values
            .map(|value| value.as_u64().unwrap())
            .collect::<Vec<_>>(),
        pairs[1..len - 1]
            .iter()
            .map(|(_, value)| *value)
            .collect::<Vec<_>>()
    );

    let boxed = map.clone().into_boxed_slice();
    assert_eq!(boxed.len(), len);
    assert_eq!(
        boxed
            .iter()
            .last()
            .map(|(key, value)| (key.as_str(), value.as_u64().unwrap())),
        pairs.last().copied()
    );

    let mut exhausted = map.iter();
    for _ in 0..len {
        assert!(exhausted.next().is_some());
    }
    assert!(exhausted.next().is_none());
    assert!(exhausted.next_back().is_none());
    assert_eq!(exhausted.size_hint(), (0, Some(0)));
}

#[test]
fn map_iterators_match_across_small_and_large_representations() {
    let small_entries: Vec<(String, u64)> = (0..4u64).map(|i| (format!("s{i}"), i)).collect();
    let mut small = Map::new();
    for (key, value) in &small_entries {
        small.insert(Str::Dynamic(key.clone()), Value::U64(*value));
    }
    assert!(small.capacity() <= 9);
    assert_borrowed_and_owned_iterators(&small, &small_entries);

    let large_entries: Vec<(String, u64)> = (0..12u64).map(|i| (format!("l{i}"), i)).collect();
    let mut large = Map::with_capacity(large_entries.len());
    for (key, value) in &large_entries {
        large.insert(Str::Dynamic(key.clone()), Value::U64(*value));
    }
    assert!(large.capacity() >= 12);
    assert_borrowed_and_owned_iterators(&large, &large_entries);
}

#[test]
fn map_get_key_value_preserves_stored_keys() {
    let mut small = Map::new();
    small.insert(Str::Dynamic(String::from("a")), Value::U64(1));
    small.insert(Str::Static("b"), Value::U64(2));

    let lookup = String::from("a");
    let (key, value) = small.get_key_value(lookup.as_str()).unwrap();
    assert_eq!(key.as_str(), "a");
    assert_eq!(value, &Value::U64(1));
    assert!(matches!(key, Str::Dynamic(_)));
    assert!(small.get_key_value("missing").is_none());

    let probe = Str::Dynamic(String::from("a"));
    let (key, value) = small.get_key_value_mut(&probe).unwrap();
    assert!(matches!(key, Str::Dynamic(_)));
    *value = Value::U64(10);
    assert_eq!(small.get("a"), Some(&Value::U64(10)));
    assert!(matches!(
        small.get_key_value("b").unwrap().0,
        Str::Static(_)
    ));
    assert!(small.get_key_value_mut("missing").is_none());

    let mut large = Map::with_capacity(16);
    for i in 0..16u64 {
        let key = if i == 3 {
            Str::Static("k3")
        } else {
            Str::Dynamic(format!("k{i}"))
        };
        large.insert(key, Value::U64(i));
    }
    assert!(large.capacity() >= 16);

    let lookup = String::from("k3");
    let (key, value) = large.get_key_value(lookup.as_str()).unwrap();
    assert_eq!(key.as_str(), "k3");
    assert!(matches!(key, Str::Static(_)));
    assert_eq!(value, &Value::U64(3));
    assert!(large.get_key_value("missing").is_none());

    let (key, value) = large.get_key_value_mut("k4").unwrap();
    assert_eq!(key.as_str(), "k4");
    assert!(matches!(key, Str::Dynamic(_)));
    *value = Value::U64(40);
    assert_eq!(large.get("k4"), Some(&Value::U64(40)));
    assert!(large.get_key_value_mut(&Str::Static("missing")).is_none());
}

#[test]
fn map_entry_small_maps_and_spill() {
    let mut map = Map::new();
    assert!(matches!(map.entry(Str::Static("a")), MapEntry::Vacant(_)));
    assert_eq!(map.entry(Str::Static("a")).key().as_str(), "a");
    assert!(map.is_empty());
    {
        let entry = map.entry(Str::Static("a"));
        assert!(matches!(entry, MapEntry::Vacant(_)));
        assert_eq!(entry.key().as_str(), "a");
    }
    assert!(map.is_empty());

    let mut default_called = false;
    let value = map
        .entry(Str::Dynamic(String::from("a")))
        .or_insert_with(|| {
            default_called = true;
            Value::U64(1)
        });
    assert!(default_called);
    *value = Value::U64(2);
    assert_eq!(map.get("a"), Some(&Value::U64(2)));

    let mut closure_called = false;
    let value = map
        .entry(Str::Static("a"))
        .and_modify(|value| *value = Value::U64(5))
        .or_insert_with(|| {
            closure_called = true;
            Value::Null
        });
    assert!(!closure_called);
    assert_eq!(*value, Value::U64(5));
    assert_eq!(map.len(), 1);
    assert_eq!(map.get_index(0).unwrap().0.as_str(), "a");
    assert!(matches!(map.get_index(0).unwrap().0, Str::Dynamic(_)));

    let mut key_closure_called = false;
    let value = map.entry(Str::Static("a")).or_insert_with_key(|key| {
        key_closure_called = true;
        assert_eq!(key.as_str(), "a");
        Value::Null
    });
    assert!(!key_closure_called);
    assert_eq!(*value, Value::U64(5));

    let value = map.entry(Str::Static("b")).or_insert_with_key(|key| {
        assert_eq!(key.as_str(), "b");
        Value::U64(7)
    });
    assert_eq!(*value, Value::U64(7));

    assert_eq!(*map.entry(Str::Static("c")).or_default(), Value::Null);
    assert_eq!(
        *map.entry(Str::Static("c"))
            .and_modify(|value| *value = Value::Bool(true))
            .or_insert(Value::Null),
        Value::Bool(true)
    );
    assert_eq!(*map.entry(Str::Static("c")).or_default(), Value::Bool(true));
    assert_eq!(map.get("c"), Some(&Value::Bool(true)));

    let mut modify_called = false;
    let value = map
        .entry(Str::Static("d"))
        .and_modify(|_| modify_called = true)
        .or_insert(Value::U64(4));
    assert!(!modify_called);
    assert_eq!(*value, Value::U64(4));

    let replaced = match map.entry(Str::Static("d")) {
        MapEntry::Occupied(mut entry) => {
            assert_eq!(entry.key().as_str(), "d");
            assert_eq!(entry.get(), &Value::U64(4));
            *entry.get_mut() = Value::U64(5);
            let previous = entry.insert(Value::U64(6));
            *entry.into_mut() = Value::U64(7);
            previous
        },
        MapEntry::Vacant(_) => panic!("d must be occupied"),
    };
    assert_eq!(replaced, Value::U64(5));
    assert_eq!(map.get("d"), Some(&Value::U64(7)));
    assert_eq!(map.keys().map(Str::as_str).collect::<Vec<_>>(), [
        "a", "b", "c", "d"
    ]);

    let inserted = match map.entry(Str::Static("e")) {
        MapEntry::Occupied(_) => panic!("e must be vacant"),
        MapEntry::Vacant(entry) => {
            assert_eq!(entry.key().as_str(), "e");
            entry.insert(Value::U64(8))
        },
    };
    *inserted = Value::U64(9);
    assert_eq!(map.get("e"), Some(&Value::U64(9)));
    assert_eq!(map.len(), 5);

    let mut full = Map::new();
    for i in 0..9u64 {
        full.insert(Str::Dynamic(format!("k{i}")), Value::U64(i));
    }
    assert_eq!(full.len(), 9);
    assert!(full.capacity() <= 9);

    let value = full
        .entry(Str::Static("k4"))
        .and_modify(|value| *value = Value::U64(40))
        .or_insert(Value::Null);
    assert_eq!(*value, Value::U64(40));
    assert_eq!(full.len(), 9);
    assert!(full.capacity() <= 9);
    assert!(matches!(full.get_index(4).unwrap().0, Str::Dynamic(_)));

    let value = full.entry(Str::Static("k9")).or_insert(Value::U64(9));
    assert_eq!(*value, Value::U64(9));
    assert_eq!(full.len(), 10);
    assert!(full.capacity() >= 14);
    assert_eq!(
        map_key_names(&full),
        (0..10).map(|i| format!("k{i}")).collect::<Vec<_>>()
    );
    assert_eq!(
        full.get_index(9).map(|(key, value)| (key.as_str(), value)),
        Some(("k9", &Value::U64(9)))
    );
    assert!(matches!(full.get_index(9).unwrap().0, Str::Static(_)));
    assert!(matches!(full.get_index(4).unwrap().0, Str::Dynamic(_)));

    let mut large = Map::with_capacity(16);
    for i in 0..16u64 {
        large.insert(Str::Dynamic(format!("k{i}")), Value::U64(i));
    }
    let value = large.entry(Str::Static("k3")).or_insert(Value::Null);
    assert_eq!(*value, Value::U64(3));
    assert_eq!(large.len(), 16);
    assert!(matches!(large.get_index(3).unwrap().0, Str::Dynamic(_)));

    let value = large
        .entry(Str::Static("k16"))
        .or_insert_with(|| Value::U64(16));
    *value = Value::U64(160);
    assert_eq!(large.len(), 17);
    assert_eq!(
        large
            .get_index(16)
            .map(|(key, value)| (key.as_str(), value)),
        Some(("k16", &Value::U64(160)))
    );

    match large.entry(Str::Dynamic(String::from("k17"))) {
        MapEntry::Occupied(_) => panic!("k17 must be vacant"),
        MapEntry::Vacant(entry) => {
            *entry.insert(Value::U64(17)) = Value::U64(171);
        },
    }
    assert_eq!(large.get("k17"), Some(&Value::U64(171)));

    let mut empty_large = Map::with_capacity(16);
    let value = empty_large
        .entry(Str::Static("only"))
        .or_insert(Value::U64(1));
    *value = Value::U64(2);
    assert_eq!(empty_large.get("only"), Some(&Value::U64(2)));
    assert_eq!(
        empty_large.get_index(0).map(|(key, _)| key.as_str()),
        Some("only")
    );
}

#[test]
fn map_shift_remove_preserves_order_on_small_and_large() {
    let mut small = Map::new();
    for (key, value) in [("a", 1), ("b", 2), ("c", 3), ("d", 4)] {
        small.insert(Str::Static(key), Value::U64(value));
    }
    let lookup = String::from("b");
    assert_eq!(small.shift_remove(lookup.as_str()), Some(Value::U64(2)));
    assert_eq!(map_key_names(&small), ["a", "c", "d"]);
    assert_eq!(small.shift_remove("missing"), None);
    assert_eq!(small.shift_remove("d"), Some(Value::U64(4)));
    assert_eq!(small.shift_remove("c"), Some(Value::U64(3)));
    assert_eq!(small.len(), 1);
    assert_eq!(small.shift_remove("a"), Some(Value::U64(1)));
    assert!(small.is_empty());
    assert!(small.capacity() <= 9);

    let mut storage = Map::new();
    storage.insert(Str::Dynamic(String::from("x")), Value::U64(1));
    assert_eq!(storage.shift_remove("x"), Some(Value::U64(1)));
    assert!(storage.is_empty());

    let mut large = Map::with_capacity(32);
    for i in 0..16u64 {
        large.insert(Str::Dynamic(format!("k{i}")), Value::U64(i));
    }
    let capacity = large.capacity();
    assert!(capacity >= 32);
    assert_eq!(large.shift_remove("k3"), Some(Value::U64(3)));
    assert_eq!(large.get("k3"), None);
    assert_eq!(large.len(), 15);
    let expected: Vec<String> = (0..16)
        .filter(|i| *i != 3)
        .map(|i| format!("k{i}"))
        .collect();
    assert_eq!(map_key_names(&large), expected);
    assert_eq!(large.shift_remove(&Str::Static("missing")), None);
    assert_eq!(large.shift_remove("k15"), Some(Value::U64(15)));
    assert_eq!(
        large.get_index(13).map(|(key, _)| key.as_str()),
        Some("k14")
    );

    for key in map_key_names(&large) {
        assert!(large.shift_remove(key.as_str()).is_some());
    }
    assert!(large.is_empty());
    assert!(large.capacity() >= capacity);
    large.insert(Str::Static("fresh"), Value::U64(1));
    assert!(large.capacity() >= capacity);
    assert_eq!(
        large.get_index(0).map(|(key, value)| (key.as_str(), value)),
        Some(("fresh", &Value::U64(1)))
    );
}

#[test]
fn map_swap_remove_moves_last_member() {
    let mut small = Map::new();
    for (key, value) in [("a", 1), ("b", 2), ("c", 3), ("d", 4)] {
        small.insert(Str::Static(key), Value::U64(value));
    }
    assert_eq!(small.swap_remove("b"), Some(Value::U64(2)));
    assert_eq!(map_key_names(&small), ["a", "d", "c"]);
    assert_eq!(small.get("d"), Some(&Value::U64(4)));
    assert_eq!(small.swap_remove("a"), Some(Value::U64(1)));
    assert_eq!(map_key_names(&small), ["c", "d"]);
    assert_eq!(small.swap_remove("d"), Some(Value::U64(4)));
    assert_eq!(map_key_names(&small), ["c"]);
    assert_eq!(small.swap_remove("missing"), None);
    assert_eq!(
        small.swap_remove(&Str::Dynamic(String::from("c"))),
        Some(Value::U64(3))
    );
    assert!(small.is_empty());

    let mut large = Map::with_capacity(16);
    for i in 0..16u64 {
        large.insert(Str::Dynamic(format!("k{i}")), Value::U64(i));
    }
    let capacity = large.capacity();
    assert!(capacity >= 16);
    assert_eq!(large.swap_remove("k5"), Some(Value::U64(5)));
    let mut expected: Vec<String> = (0..16)
        .filter(|i| *i != 5 && *i != 15)
        .map(|i| format!("k{i}"))
        .collect();
    expected.insert(5, String::from("k15"));
    assert_eq!(map_key_names(&large), expected);
    assert_eq!(
        large.get_index(5).map(|(key, value)| (key.as_str(), value)),
        Some(("k15", &Value::U64(15)))
    );
    assert_eq!(large.swap_remove("k0"), Some(Value::U64(0)));
    assert_eq!(
        large.get_index(0).map(|(key, value)| (key.as_str(), value)),
        Some(("k14", &Value::U64(14)))
    );
    assert_eq!(
        large.swap_remove(&Str::Dynamic(String::from("missing"))),
        None
    );
    let remaining = map_key_names(&large);
    assert_eq!(remaining.len(), 14);
    for key in remaining {
        assert!(large.swap_remove(key.as_str()).is_some());
    }
    assert!(large.is_empty());
    assert!(large.capacity() >= capacity);
    large.insert(Str::Static("fresh"), Value::U64(1));
    assert!(large.capacity() >= capacity);
}

#[test]
fn map_retain_and_retain_mut_preserve_order() {
    let mut small = Map::new();
    for (key, value) in [("a", 1), ("b", 2), ("c", 3), ("d", 4), ("e", 5)] {
        small.insert(Str::Static(key), Value::U64(value));
    }
    let mut visited = Vec::new();
    small.retain(|key, value| {
        visited.push(key.as_str().to_owned());
        value.as_u64().unwrap() % 2 == 1
    });
    assert_eq!(visited, ["a", "b", "c", "d", "e"]);
    assert_eq!(map_key_names(&small), ["a", "c", "e"]);
    assert_eq!(small.len(), 3);

    let mut visited = Vec::new();
    small.retain_mut(|key, value| {
        visited.push(key.as_str().to_owned());
        let keep = key.as_str() != "c";
        if keep {
            *value = Value::U64(value.as_u64().unwrap() + 10);
        }
        keep
    });
    assert_eq!(visited, ["a", "c", "e"]);
    assert_eq!(map_key_names(&small), ["a", "e"]);
    assert_eq!(small.get("a"), Some(&Value::U64(11)));
    assert_eq!(small.get("e"), Some(&Value::U64(15)));
    assert_eq!(small.get("c"), None);
    small.retain(|_, _| false);
    assert!(small.is_empty());
    assert!(small.capacity() <= 9);

    let mut large = Map::with_capacity(16);
    for i in 0..16u64 {
        large.insert(Str::Dynamic(format!("k{i}")), Value::U64(i));
    }
    let capacity = large.capacity();
    assert!(capacity >= 16);
    let mut visited = Vec::new();
    large.retain_mut(|key, value| {
        visited.push(key.as_str().to_owned());
        let keep = value.as_u64().unwrap() % 3 == 0;
        if keep {
            *value = Value::U64(value.as_u64().unwrap() + 100);
        }
        keep
    });
    assert_eq!(
        visited,
        (0..16).map(|i| format!("k{i}")).collect::<Vec<_>>()
    );
    assert_eq!(map_key_names(&large), [
        "k0", "k3", "k6", "k9", "k12", "k15"
    ]);
    assert_eq!(large.get("k0"), Some(&Value::U64(100)));
    assert_eq!(large.get("k3"), Some(&Value::U64(103)));
    assert_eq!(large.get("k15"), Some(&Value::U64(115)));
    assert_eq!(large.get("k1"), None);
    assert!(matches!(
        large.get_key_value("k6").unwrap().0,
        Str::Dynamic(_)
    ));
    assert!(large.capacity() >= capacity);

    large.retain(|key, _| key.as_str() != "k6");
    assert_eq!(map_key_names(&large), ["k0", "k3", "k9", "k12", "k15"]);
    assert_eq!(large.get("k6"), None);
    assert_eq!(large.get("k9"), Some(&Value::U64(109)));
    assert!(large.capacity() >= capacity);

    large.retain(|_, _| false);
    assert!(large.is_empty());
    assert!(large.capacity() >= capacity);
    large.insert(Str::Static("z"), Value::U64(26));
    assert!(large.capacity() >= capacity);
    assert_eq!(large.get("z"), Some(&Value::U64(26)));
}

#[test]
fn map_sort_keys_sorts_small_and_large_maps() {
    let mut small = Map::new();
    small.insert(Str::Static("b"), Value::U64(2));
    small.insert(Str::Dynamic(String::from("a")), Value::U64(1));
    small.insert(Str::Static("é"), Value::U64(3));
    small.insert(Str::Static(""), Value::U64(0));
    assert!(small.capacity() <= 9);
    small.sort_keys();
    assert_eq!(map_key_names(&small), ["", "a", "b", "é"]);
    assert_eq!(small.get("a"), Some(&Value::U64(1)));
    assert_eq!(small.get("é"), Some(&Value::U64(3)));
    assert_eq!(
        small.get_index(0).map(|(_, value)| value),
        Some(&Value::U64(0))
    );
    assert!(matches!(
        small.get_key_value("a").unwrap().0,
        Str::Dynamic(_)
    ));
    assert!(small.capacity() <= 9);

    small.sort_keys();
    assert_eq!(map_key_names(&small), ["", "a", "b", "é"]);
    assert_eq!(
        small.insert(Str::Static("a"), Value::U64(10)),
        Some(Value::U64(1))
    );
    assert_eq!(map_key_names(&small), ["", "a", "b", "é"]);
    assert_eq!(
        small.get_index(1).map(|(_, value)| value),
        Some(&Value::U64(10))
    );
    small.insert(Str::Static("c"), Value::U64(4));
    assert_eq!(map_key_names(&small), ["", "a", "b", "é", "c"]);

    let keys = [
        "k9", "k3", "k15", "k0", "k7", "k12", "k1", "k14", "k5", "k10", "k2", "k13", "k4", "k11",
        "k6", "k8",
    ];
    let mut large = Map::with_capacity(16);
    for (i, key) in keys.iter().enumerate() {
        let key = if i % 2 == 0 {
            Str::Static(key)
        } else {
            Str::Dynamic((*key).to_owned())
        };
        let value = keys[i][1..].parse::<u64>().unwrap();
        large.insert(key, Value::U64(value));
    }
    let capacity = large.capacity();
    assert!(capacity >= 16);
    let mut expected = keys.to_vec();
    expected.sort_unstable();
    large.sort_keys();
    assert_eq!(map_key_names(&large), expected);
    assert_eq!(large.len(), 16);
    assert!(matches!(
        large.get_key_value("k9").unwrap().0,
        Str::Static(_)
    ));
    assert!(matches!(
        large.get_key_value("k10").unwrap().0,
        Str::Dynamic(_)
    ));
    for key in &expected {
        let value = key[1..].parse::<u64>().unwrap();
        assert_eq!(large.get(*key), Some(&Value::U64(value)));
    }
    assert!(large.capacity() >= capacity);

    assert_eq!(
        large.insert(Str::Dynamic(String::from("k1")), Value::U64(99)),
        Some(Value::U64(1))
    );
    assert_eq!(large.len(), 16);
    assert_eq!(
        large.get_index(1).map(|(key, value)| (key.as_str(), value)),
        Some(("k1", &Value::U64(99)))
    );
    assert_eq!(large.insert(Str::Static("k16"), Value::U64(16)), None);
    assert_eq!(large.len(), 17);
    assert_eq!(
        large
            .get_index(16)
            .map(|(key, value)| (key.as_str(), value)),
        Some(("k16", &Value::U64(16)))
    );
    assert_eq!(large.shift_remove("k10"), Some(Value::U64(10)));
    assert_eq!(large.get("k10"), None);
    assert_eq!(large.len(), 16);
}

fn assert_map_is_consistent(map: &Map<'_>) {
    let entries: Vec<(String, Value<'_>)> = map
        .iter()
        .map(|(key, value)| (key.as_str().to_owned(), value.clone()))
        .collect();
    assert_eq!(map.len(), entries.len());
    for (key, value) in &entries {
        assert_eq!(map.get(key.as_str()), Some(value), "lookup for {key}");
        let (stored_key, stored_value) = map.get_key_value(key.as_str()).unwrap();
        assert_eq!(stored_key.as_str(), key);
        assert_eq!(stored_value, value);
    }
}

#[test]
fn map_retain_panic_leaves_consistent_map() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let mut small = Map::new();
    for i in 0..5u64 {
        small.insert(Str::Dynamic(format!("s{i}")), Value::U64(i));
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        small.retain(|key, _| match key.as_str() {
            "s0" => false,
            "s2" => panic!("small retain panic"),
            _ => true,
        });
    }));
    assert!(result.is_err());
    assert_map_is_consistent(&small);
    assert!(small.capacity() <= 9);
    small.insert(Str::Static("fresh"), Value::U64(9));
    assert_eq!(small.get("fresh"), Some(&Value::U64(9)));

    let mut large = Map::with_capacity(16);
    for i in 0..16u64 {
        let value = if i % 4 == 0 {
            Value::Array(vec![Value::Str(Str::Dynamic(format!("v{i}")))])
        } else {
            Value::U64(i)
        };
        large.insert(Str::Dynamic(format!("k{i}")), value);
    }
    let capacity = large.capacity();
    assert!(capacity >= 16);
    let result = catch_unwind(AssertUnwindSafe(|| {
        large.retain(|key, _| match key.as_str() {
            "k0" => false,
            "k2" => panic!("large retain panic"),
            _ => true,
        });
    }));
    assert!(result.is_err());
    assert_map_is_consistent(&large);
    assert!(large.capacity() >= capacity);
    large.insert(Str::Static("fresh"), Value::U64(16));
    assert_eq!(large.get("fresh"), Some(&Value::U64(16)));
    assert_map_is_consistent(&large);
}

#[test]
fn map_entry_operations_across_large_mutations() {
    let mut large = Map::with_capacity(16);
    for i in 0..16u64 {
        let key = if i == 3 {
            Str::Dynamic(String::from("k3"))
        } else {
            Str::Dynamic(format!("k{i}"))
        };
        large.insert(key, Value::U64(i));
    }
    large.sort_keys();
    large.shift_remove("k0");
    large.swap_remove("k1");
    large.retain(|key, _| key.as_str() != "k5");

    match large.entry(Str::Static("k3")) {
        MapEntry::Occupied(mut entry) => {
            assert_eq!(entry.key().as_str(), "k3");
            assert!(matches!(entry.key(), Str::Dynamic(_)));
            assert_eq!(entry.get(), &Value::U64(3));
            *entry.get_mut() = Value::U64(30);
            assert_eq!(entry.insert(Value::U64(31)), Value::U64(30));
            assert_eq!(*entry.into_mut(), Value::U64(31));
        },
        MapEntry::Vacant(_) => panic!("k3 must be occupied"),
    }
    assert_eq!(large.get("k3"), Some(&Value::U64(31)));
    assert!(matches!(
        large.get_key_value("k3").unwrap().0,
        Str::Dynamic(_)
    ));
    assert_eq!(
        large
            .entry(Str::Static("k3"))
            .and_modify(|value| *value = Value::U64(32))
            .key()
            .as_str(),
        "k3"
    );
    assert_eq!(large.get("k3"), Some(&Value::U64(32)));

    let mut boundary = Map::with_capacity(14);
    for i in 0..14u64 {
        let key = match i {
            1 => Str::Static("b1"),
            3 => Str::Static("b3"),
            _ => Str::Dynamic(format!("b{i}")),
        };
        boundary.insert(key, Value::U64(i));
    }
    assert_eq!(boundary.len(), 14);
    let value = boundary.entry(Str::Static("b14")).or_insert(Value::U64(14));
    *value = Value::U64(140);
    assert_eq!(boundary.len(), 15);
    assert_eq!(
        boundary
            .get_index(14)
            .map(|(key, value)| (key.as_str(), value)),
        Some(("b14", &Value::U64(140)))
    );
    assert!(matches!(boundary.get_index(0).unwrap().0, Str::Dynamic(_)));
    assert!(matches!(boundary.get_index(1).unwrap().0, Str::Static(_)));
    for i in 0..14u64 {
        let key = format!("b{i}");
        assert_eq!(boundary.get(key.as_str()), Some(&Value::U64(i)));
    }

    let mut small = Map::new();
    for i in 0..8u64 {
        small.insert(Str::Dynamic(format!("k{i}")), Value::U64(i));
    }
    assert_eq!(small.shift_remove("k3"), Some(Value::U64(3)));
    assert_eq!(small.len(), 7);
    let value = small.entry(Str::Static("last")).or_insert(Value::U64(8));
    *value = Value::U64(9);
    assert_eq!(small.len(), 8);
    assert!(small.capacity() <= 9);
    assert_eq!(small.get("last"), Some(&Value::U64(9)));
    assert_eq!(
        small.get_index(7).map(|(key, value)| (key.as_str(), value)),
        Some(("last", &Value::U64(9)))
    );
}

#[test]
fn scalar_pair_arrays_drop_through_map_and_array_paths() {
    let pair = |values: [Value<'static>; 2]| Value::Array(Vec::from(values));
    let nested = Value::Array(vec![
        pair([Value::F64(1.5), Value::F64(-2.25)]),
        pair([Value::U64(1), Value::Bool(true)]),
        pair([Value::Null, Value::I64(-7)]),
        pair([
            Value::Str(Str::Dynamic("line\nbreak".to_owned())),
            Value::Str(Str::Static("tail")),
        ]),
        Value::Array({
            let mut overshoot = Vec::with_capacity(5);
            overshoot.push(Value::Str(Str::Static("left")));
            overshoot.push(Value::Str(Str::Static("right")));
            overshoot
        }),
    ]);
    assert_eq!(nested[0][1].as_f64(), Some(-2.25));
    assert_eq!(nested[3][0].as_str(), Some("line\nbreak"));
    assert_eq!(nested[4][0].as_str(), Some("left"));

    let mut small = Map::with_capacity(4);
    small.insert(Str::Static("pairs"), nested.clone());
    small.insert(Str::Static("empty"), Value::Array(Vec::new()));
    small.insert(
        Str::Static("dynamic"),
        Value::Str(Str::Dynamic("small\nvalue".to_owned())),
    );
    assert_eq!(small.get("pairs"), Some(&nested));
    drop(small);

    let static_keys = ["k0", "k1", "k2", "k3", "k4", "k5", "k6", "k7"];
    let mut large = Map::with_capacity(16);
    // The run spans 16 members; only the first eight index the static key table.
    #[allow(clippy::needless_range_loop)]
    for index in 0..16 {
        let key = if index < 8 {
            Str::Static(static_keys[index])
        } else {
            Str::Dynamic(format!("large\nkey{index}"))
        };
        let value = if index % 2 == 0 {
            nested.clone()
        } else {
            pair([
                Value::U64(index as u64),
                Value::Str(Str::Dynamic(format!("v{index}"))),
            ])
        };
        large.insert(key, value);
    }
    assert_eq!(large.len(), 16);
    assert_eq!(large.get("k0"), Some(&nested));
    assert_eq!(
        large
            .get("large\nkey9")
            .and_then(Value::as_array)
            .map(<[Value]>::len),
        Some(2)
    );
    drop(large);
}
