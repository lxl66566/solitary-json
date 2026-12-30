//! Drop-path regressions for the iterative map drop walk.

mod common;

use std::fmt::Write as _;

use common::on_worker;
use solitary_json::{MAX_DEPTH, Map, Str, Value, from_str};

fn dynamic(text: &str) -> Str<'static> {
    Str::Dynamic(text.to_owned())
}

fn sample_value(index: usize) -> Value<'static> {
    match index % 8 {
        0 => Value::Null,
        1 => Value::Bool(index % 2 == 0),
        2 => Value::I64(-i64::try_from(index).unwrap()),
        3 => Value::U64(index as u64),
        4 => Value::F64(f64::from(u32::try_from(index).unwrap()) * 0.5),
        5 => Value::Str(Str::Static("static")),
        6 => Value::Str(dynamic(&format!("dynamic-{index}"))),
        _ => Value::Array(vec![
            Value::U64(index as u64),
            Value::Object(Map::from([
                (dynamic("k"), Value::Str(dynamic("v"))),
                (Str::Static("n"), Value::Array(Vec::new())),
            ])),
        ]),
    }
}

#[test]
fn small_and_large_maps_drop_nested_storage() {
    let mut small = Map::with_capacity(4);
    for index in 0..9 {
        let key = if index == 0 {
            Str::Static("static-key")
        } else {
            dynamic(&format!("dynamic-key-{index}"))
        };
        small.insert(key, sample_value(index));
    }
    drop(small);

    let mut large = Map::with_capacity(16);
    for index in 0..64 {
        let key = if index == 0 {
            Str::Static("large-static-key")
        } else {
            dynamic(&format!("large-key-{index}"))
        };
        large.insert(key, sample_value(index));
    }
    large.insert(
        Str::Static("nested"),
        Value::Object(Map::from([(dynamic("deep"), sample_value(7))])),
    );
    drop(large);

    let mut spilled = Map::new();
    for index in 0..10 {
        spilled.insert(dynamic(&format!("spill-{index}")), sample_value(index));
    }
    drop(spilled);
}

#[test]
fn allocated_empty_containers_drop_cleanly() {
    drop(Value::Array(Vec::new()));
    drop(Value::Array(Vec::with_capacity(4)));
    let mut one = Vec::with_capacity(8);
    one.push(Value::Str(dynamic("only")));
    drop(Value::Array(one));

    drop(Value::Object(Map::new()));
    drop(Value::Object(Map::with_capacity(4)));
    drop(Value::Object(Map::with_capacity(16)));

    let mut object = Map::with_capacity(4);
    object.insert(Str::Static("a"), Value::Null);
    drop(Value::Object(object));
}

#[test]
fn consuming_map_and_boxed_slice_drop_owned_entries() {
    let mut large = Map::new();
    for index in 0..12 {
        large.insert(dynamic(&format!("consume-{index}")), sample_value(index));
    }
    let entries: Vec<_> = large.into_iter().collect();
    assert_eq!(entries.len(), 12);
    drop(entries);

    let mut small = Map::new();
    for index in 0..4 {
        small.insert(dynamic(&format!("boxed-{index}")), sample_value(index));
    }
    let slice = small.into_boxed_slice();
    assert_eq!(slice.len(), 4);
    drop(slice);

    let mut large_boxed = Map::new();
    for index in 0..12 {
        large_boxed.insert(
            dynamic(&format!("boxed-large-{index}")),
            sample_value(index),
        );
    }
    let slice = large_boxed.into_boxed_slice();
    assert_eq!(slice.len(), 12);
    drop(slice);
}

#[test]
fn partially_consumed_owned_iterators_drop_remaining_entries() {
    for len in [4usize, 16] {
        let mut map = Map::new();
        for index in 0..len {
            map.insert(dynamic(&format!("partial-{index}")), sample_value(index));
        }

        let mut entries = map.clone().into_iter();
        assert!(entries.next().is_some());
        drop(entries);

        let mut keys = map.clone().into_keys();
        assert!(keys.next().is_some());
        drop(keys);

        let mut values = map.clone().into_values();
        assert!(values.next_back().is_some());
        drop(values);
    }
}

#[test]
fn clone_from_drops_overwritten_representation() {
    let small = Map::from([
        (dynamic("small-key"), Value::Str(dynamic("small-value"))),
        (
            Str::Static("nested"),
            Value::Object(Map::from([(dynamic("inner"), sample_value(7))])),
        ),
    ]);
    let mut large = Map::with_capacity(16);
    for index in 0..16 {
        large.insert(dynamic(&format!("large-{index}")), sample_value(index));
    }

    let mut target = large.clone();
    target.clone_from(&small);
    assert_eq!(target.len(), 2);
    assert_eq!(
        target.get("small-key").and_then(Value::as_str),
        Some("small-value")
    );

    target.clone_from(&large);
    assert_eq!(target.len(), 16);
    assert_eq!(target.get("large-15"), Some(&sample_value(15)));
}

fn alternating_source(depth: usize, root_object: bool) -> String {
    let mut source = String::new();
    for level in 0..depth {
        let is_object = (level % 2 == 0) == root_object;
        if is_object {
            source.push_str("{\"k\":");
        } else {
            source.push('[');
        }
    }
    source.push('0');
    for level in (0..depth).rev() {
        let is_object = (level % 2 == 0) == root_object;
        source.push(if is_object {
            '}'
        } else {
            ']'
        });
    }
    source
}

fn wide_alternating_source(depth: usize, root_object: bool) -> String {
    let mut source = String::new();
    for level in 0..depth {
        if (level % 2 == 0) == root_object {
            source.push_str("{\"nested\":");
        } else {
            source.push('[');
        }
    }
    source.push('0');
    for level in (0..depth).rev() {
        if (level % 2 == 0) == root_object {
            for index in 0..9 {
                write!(source, ",\"k{index}\":{index}").expect("write to string");
            }
            source.push('}');
        } else {
            source.push(']');
        }
    }
    source
}

#[test]
fn wide_alternating_large_maps_drop_at_max_depth() {
    let depth = if cfg!(miri) {
        32
    } else {
        MAX_DEPTH
    };
    let array_root = wide_alternating_source(depth, false);
    on_worker(move || {
        drop(from_str(&array_root).unwrap());
    });

    let object_root = wide_alternating_source(depth, true);
    on_worker(move || {
        drop(from_str(&object_root).unwrap());
    });
}

#[test]
fn alternating_containers_drop_at_max_depth() {
    let depth = if cfg!(miri) {
        32
    } else {
        MAX_DEPTH
    };
    let array_root = alternating_source(depth, false);
    on_worker(move || {
        drop(from_str(&array_root).unwrap());
    });

    let object_root = alternating_source(depth, true);
    on_worker(move || {
        drop(from_str(&object_root).unwrap());
    });
}

fn next_random(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state >> 32
}

fn generated_scalar(state: &mut u64) -> Value<'static> {
    match next_random(state) % 6 {
        0 => Value::Null,
        1 => Value::Bool(next_random(state) % 2 == 0),
        2 => Value::I64(-i64::try_from(next_random(state) % 1000).unwrap()),
        3 => Value::U64(next_random(state) % 1000),
        4 => Value::F64(f64::from(u32::try_from(next_random(state) % 1000).unwrap()) / 8.0),
        _ => Value::Str(if next_random(state) % 2 == 0 {
            Str::Static("leaf")
        } else {
            dynamic(&format!("leaf-{}", next_random(state) % 100))
        }),
    }
}

fn generated_value(
    state: &mut u64,
    depth: usize,
    max_depth: usize,
    budget: &mut usize,
) -> Value<'static> {
    if *budget == 0 || depth >= max_depth {
        return generated_scalar(state);
    }
    *budget -= 1;
    match next_random(state) % 6 {
        0 | 1 => generated_scalar(state),
        2 | 3 => {
            let len = usize::try_from(next_random(state) % 7).unwrap();
            let mut items = if len == 0 && next_random(state) % 2 == 0 {
                Vec::with_capacity(4)
            } else {
                Vec::with_capacity(len)
            };
            for _ in 0..len {
                items.push(generated_value(state, depth + 1, max_depth, budget));
            }
            Value::Array(items)
        },
        _ => {
            let len = match next_random(state) % 8 {
                0 => 0,
                1 => 1,
                2 => 4,
                3 => 8,
                4 => 9,
                5 => 10,
                6 => 12,
                _ => 16,
            };
            let mut map = if len == 0 {
                match next_random(state) % 3 {
                    0 => Map::new(),
                    1 => Map::with_capacity(4),
                    _ => Map::with_capacity(16),
                }
            } else if next_random(state) % 2 == 0 {
                Map::new()
            } else {
                Map::with_capacity(len)
            };
            for index in 0..len {
                let key = if index == 0 && next_random(state) % 2 == 0 {
                    Str::Static("static-first")
                } else {
                    dynamic(&format!("key-{index}-{}", next_random(state) % 16))
                };
                let value = generated_value(state, depth + 1, max_depth, budget);
                map.insert(key, value);
            }
            Value::Object(map)
        },
    }
}

#[test]
fn generated_nested_values_clone_and_drop() {
    let iterations = if cfg!(miri) {
        16
    } else {
        64
    };
    let max_depth = if cfg!(miri) {
        3
    } else {
        4
    };
    let mut state = 0x9e37_79b9_7f4a_7c15;
    for _ in 0..iterations {
        let mut budget = if cfg!(miri) {
            48
        } else {
            96
        };
        let value = generated_value(&mut state, 0, max_depth, &mut budget);
        let clone = value.clone();
        assert_eq!(value, clone);
        drop(value);
        drop(clone);
    }
}
