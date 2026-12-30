#![no_main]

//! Serde and DOM serializer parity over parsed documents:
//!
//! - `from_slice` never panics on arbitrary bytes.
//! - For a parsed DOM, the root serializer and the serde serializer emit equal bytes (compact and
//!   pretty, text and bytes).
//! - Reparsing the serialized output yields an equal DOM (non-finite floats become `null`).

use libfuzzer_sys::fuzz_target;
use solitary_json_fuzz::{depth, dom_eq};

fuzz_target!(|data: &[u8]| {
    let Ok(value) = solitary_json::from_slice(data) else {
        return;
    };
    // Parse before probing so arbitrary deeply nested bytes still cover
    // `from_slice`'s no-panic guarantee; only the recursive serde serializer
    // is skipped.
    if depth::estimate(data) > depth::MAX_PROBE {
        return;
    }

    let compact = solitary_json::to_string(&value);
    let serde_compact = solitary_json::ser::to_string(&value).expect("serde compact serialization");
    assert_eq!(
        compact, serde_compact,
        "root and serde compact output diverged"
    );
    assert_eq!(
        solitary_json::to_vec(&value),
        compact.as_bytes(),
        "root to_vec diverged from to_string"
    );
    assert_eq!(
        solitary_json::ser::to_vec(&value).expect("serde compact bytes"),
        compact.as_bytes(),
        "serde to_vec diverged from to_string"
    );

    let pretty = solitary_json::to_string_pretty(&value);
    let serde_pretty =
        solitary_json::ser::to_string_pretty(&value).expect("serde pretty serialization");
    assert_eq!(
        pretty, serde_pretty,
        "root and serde pretty output diverged"
    );
    assert_eq!(
        solitary_json::to_vec_pretty(&value),
        pretty.as_bytes(),
        "root to_vec_pretty diverged from to_string_pretty"
    );
    assert_eq!(
        solitary_json::ser::to_vec_pretty(&value).expect("serde pretty bytes"),
        pretty.as_bytes(),
        "serde to_vec_pretty diverged from to_string_pretty"
    );

    let reparsed = solitary_json::from_str(&compact).expect("serialized output must reparse");
    assert!(
        dom_eq(&value, &reparsed),
        "reparse changed the DOM: {compact}"
    );
});
