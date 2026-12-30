#![no_main]

//! The typed (serde) walk and the DOM walk must agree on every valid UTF-8
//! input: equal DOMs on success and both paths reject together on failure.
//!
//! Error classification is not compared: the DOM path's stage 1 validates all
//! strings across the whole input before stage 2 parses the root, so on inputs
//! with several defects it can report a trailing lexical error (for example an
//! unterminated string in trailing data) where the streaming serde path
//! reports the earlier grammar error. Both still reject the input.
//!
//! Inputs are depth-capped through the shared [`depth`] module: the serde
//! walk would otherwise overflow the runner stack near `MAX_DEPTH` by design.

use libfuzzer_sys::fuzz_target;
use solitary_json::Value;
use solitary_json_fuzz::{depth, dom_eq};

fuzz_target!(|data: &[u8]| {
    if depth::estimate(data) > depth::MAX_PROBE {
        return;
    }
    let Ok(src) = core::str::from_utf8(data) else {
        return;
    };
    let dom = solitary_json::from_str(src);
    let typed = solitary_json::de::from_str::<Value>(src);
    match (&dom, &typed) {
        (Ok(a), Ok(b)) => assert!(dom_eq(a, b), "DOM mismatch on {src:?}: {a:?} vs {b:?}"),
        (Err(_), Err(_)) => {},
        (Ok(a), Err(e)) => {
            panic!("DOM accepted {src:?} as {a:?}, serde rejected with {e:?}")
        },
        (Err(e), Ok(b)) => {
            panic!("serde accepted {src:?} as {b:?}, DOM rejected with {e:?}")
        },
    }
});
