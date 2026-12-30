#![no_main]

//! Public parse/serialize invariants over arbitrary bytes:
//!
//! - `from_slice` either errors (including invalid UTF-8) or yields a DOM; it must never panic.
//! - Compact and pretty serialization of a parsed DOM must reparse to an equal DOM. Non-finite
//!   floats serialize as `null`, so the comparison treats them as `null`.
//! - `Display` renders the same bytes as `to_string`; `{:#}` matches `to_string_pretty`.
//! - Output is valid UTF-8 and, for inputs within `serde_json`'s recursion limit, accepted inputs
//!   and serialized output are accepted by `serde_json`, catching over-acceptance of non-strict
//!   syntax as well as invalid output. When `serde_json::Value` rejects an accepted input, the
//!   syntax-only `IgnoredAny` walk must accept it: `serde_json`'s default f64 conversion is not
//!   correctly rounded and rejects finite literals just below `f64::MAX` such as
//!   `1.7976931348623158e308` that solitary-json parses to `f64::MAX`, while a real syntax
//!   rejection fails the walk with both errors reported.

use libfuzzer_sys::fuzz_target;
use serde::de::IgnoredAny;
use solitary_json_fuzz::{depth, dom_eq};

/// Deepest container nesting `serde_json` accepts: its recursion budget of 128
/// is spent on the 128th container, so depth 128 is rejected.
const SERDE_JSON_MAX_DEPTH: usize = 127;

fuzz_target!(|data: &[u8]| {
    let Ok(value) = solitary_json::from_slice(data) else {
        return;
    };

    let compact = solitary_json::to_string(&value);
    assert_eq!(
        format!("{value}"),
        compact,
        "Display diverged from to_string"
    );
    let compact_bytes = solitary_json::to_vec(&value);
    assert_eq!(
        compact_bytes,
        compact.as_bytes(),
        "to_vec diverged from to_string"
    );
    assert!(
        core::str::from_utf8(&compact_bytes).is_ok(),
        "compact output is not UTF-8"
    );

    let reparsed = solitary_json::from_str(&compact).expect("compact output must reparse");
    assert!(
        dom_eq(&value, &reparsed),
        "compact round trip changed the DOM: {compact}"
    );

    let pretty = solitary_json::to_string_pretty(&value);
    assert_eq!(
        format!("{value:#}"),
        pretty,
        "alternate Display diverged from to_string_pretty"
    );
    let pretty_bytes = solitary_json::to_vec_pretty(&value);
    assert_eq!(
        pretty_bytes,
        pretty.as_bytes(),
        "to_vec_pretty diverged from to_string_pretty"
    );
    assert!(
        core::str::from_utf8(&pretty_bytes).is_ok(),
        "pretty output is not UTF-8"
    );

    let reparsed = solitary_json::from_str(&pretty).expect("pretty output must reparse");
    assert!(
        dom_eq(&value, &reparsed),
        "pretty round trip changed the DOM: {pretty}"
    );

    if depth::estimate(data) <= SERDE_JSON_MAX_DEPTH {
        match serde_json::from_slice::<serde_json::Value>(data) {
            Ok(_) => {},
            Err(value_err) => {
                let _: IgnoredAny = serde_json::from_slice(data).unwrap_or_else(|syntax_err| {
                    panic!(
                        "serde_json rejected accepted input {data:?}: {value_err}; syntax \
                         re-check: {syntax_err}"
                    )
                });
            },
        }
        let _: serde_json::Value = serde_json::from_str(&compact)
            .unwrap_or_else(|err| panic!("serde_json rejected compact output {compact:?}: {err}"));
        let _: serde_json::Value = serde_json::from_str(&pretty)
            .unwrap_or_else(|err| panic!("serde_json rejected pretty output {pretty:?}: {err}"));
    }
});
