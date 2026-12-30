//! Input depth pre-scan for the serde-walking targets.
//!
//! The serde walk recurses through visitor frames and the fuzz runner's main
//! thread has an 8 MiB stack, so documents approaching the parser's
//! [`solitary_json::MAX_DEPTH`] (1024) would overflow the stack by design.
//! Targets skip inputs whose container nesting exceeds [`MAX_PROBE`].

/// Skip documents whose container nesting could plausibly exceed this.
pub const MAX_PROBE: usize = 200;

/// Upper bound on container nesting; brackets inside JSON strings are ignored
/// so valid documents are estimated accurately. Malformed inputs are only
/// passed when their structural prefix is shallow.
pub fn estimate(data: &[u8]) -> usize {
    let mut depth = 0usize;
    let mut max = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for &b in data {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                max = max.max(depth);
            },
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {},
        }
    }
    max
}

#[cfg(test)]
mod tests {
    use super::{MAX_PROBE, estimate};

    #[test]
    fn counts_nested_containers() {
        assert_eq!(estimate(b""), 0);
        assert_eq!(estimate(br#"{"a":[1,{"b":[]}]}"#), 4);
        assert_eq!(estimate(b"[[[[1]]]]"), 4);
    }

    #[test]
    fn ignores_brackets_in_strings_and_escapes() {
        assert_eq!(estimate(b"\"[[[{{\""), 0);
        assert_eq!(estimate(br#"["]","\"","\\",{"a":1}]"#), 2);
    }

    #[test]
    fn saturates_on_unmatched_closers_and_probes_deep_inputs() {
        assert_eq!(estimate(b"]]]][[[["), 4);
        let deep = vec![b'['; MAX_PROBE + 1];
        assert!(estimate(&deep) > MAX_PROBE);
    }
}
