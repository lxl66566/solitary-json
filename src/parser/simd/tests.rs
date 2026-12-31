#![allow(clippy::cast_possible_truncation)] // hand-written expected offsets are tiny

#[cfg(target_arch = "aarch64")]
use fearless_simd::Neon;
#[cfg(target_arch = "x86_64")]
use fearless_simd::{Avx2, Sse2, Sse4_2};
use fearless_simd::{Level, Simd, dispatch};

use super::{
    bits::{INDEX_RESERVE_BLOCKS, odd_backslash_ends, prefix_xor},
    build_index,
    classify::{classifier, classify_with, string_masks},
    scan_simd,
};
#[cfg(target_arch = "x86_64")]
use super::{
    bits::{
        block_escaped_mask, prefix_xor_clmul, push_bit_offsets, push_bit_offsets_compress_avx512,
    },
    classify::{build_avx512_lut, classify_avx512_block},
};
use crate::{
    Error, ErrorKind, Result,
    parser::stage1::{self, Span, is_token_byte},
};

type KernelFn = fn(&[u8], &mut Vec<u32>, &mut Vec<Span>, &mut Vec<Span>) -> Result<()>;

fn scan_fallback(
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    dispatch!(Level::fallback(), simd => scan_simd(simd, bytes, index, spans, dirty_spans))
}

#[cfg(target_arch = "x86_64")]
fn scan_sse2(
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    // SAFETY: SSE2 (with sse/fxsr) is the x86_64 baseline.
    dispatch!(Level::Sse2(unsafe { Sse2::assume_supported() }), simd => scan_simd(simd, bytes, index, spans, dirty_spans))
}

#[cfg(target_arch = "x86_64")]
fn scan_sse4_2(
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    // SAFETY: pushed into `kernels()` only after detecting every feature
    // this token requires.
    dispatch!(Level::Sse4_2(unsafe { Sse4_2::assume_supported() }), simd => scan_simd(simd, bytes, index, spans, dirty_spans))
}

#[cfg(target_arch = "x86_64")]
fn scan_avx2(
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    // SAFETY: pushed into `kernels()` only after detecting every feature
    // this token requires.
    dispatch!(Level::Avx2(unsafe { Avx2::assume_supported() }), simd => scan_simd(simd, bytes, index, spans, dirty_spans))
}

#[cfg(target_arch = "x86_64")]
fn scan_avx512(
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    // `Level::new` already checked every feature the token requires.
    let tok = Level::new()
        .as_avx512()
        .expect("pushed only when AVX-512 is available");
    dispatch!(Level::Avx512(tok), simd => scan_simd(simd, bytes, index, spans, dirty_spans))
}

#[cfg(target_arch = "aarch64")]
fn scan_neon(
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    // SAFETY: NEON is the aarch64 baseline.
    dispatch!(Level::Neon(unsafe { Neon::assume_supported() }), simd => scan_simd(simd, bytes, index, spans, dirty_spans))
}

fn scan_dispatched(
    bytes: &[u8],
    index: &mut Vec<u32>,
    spans: &mut Vec<Span>,
    dirty_spans: &mut Vec<Span>,
) -> Result<()> {
    build_index(bytes, index, spans, dirty_spans)
}

/// All kernels available on this machine, including the dispatch entry.
fn kernels() -> Vec<(&'static str, KernelFn)> {
    let mut kernels: Vec<(&'static str, KernelFn)> = vec![("fallback", scan_fallback)];
    #[cfg(target_arch = "x86_64")]
    {
        kernels.push(("sse2", scan_sse2));
        // Feature sets must match each token's `assume_supported` contract.
        let sse4_2 = std::is_x86_feature_detected!("sse4.2")
            && std::is_x86_feature_detected!("cmpxchg16b")
            && std::is_x86_feature_detected!("popcnt");
        if sse4_2 {
            kernels.push(("sse4.2", scan_sse4_2));
        }
        let avx2 = std::is_x86_feature_detected!("avx2")
            && std::is_x86_feature_detected!("bmi1")
            && std::is_x86_feature_detected!("bmi2")
            && std::is_x86_feature_detected!("cmpxchg16b")
            && std::is_x86_feature_detected!("f16c")
            && std::is_x86_feature_detected!("fma")
            && std::is_x86_feature_detected!("lzcnt")
            && std::is_x86_feature_detected!("movbe")
            && std::is_x86_feature_detected!("popcnt")
            && std::is_x86_feature_detected!("xsave");
        if avx2 {
            kernels.push(("avx2", scan_avx2));
        }
        if Level::new().as_avx512().is_some() {
            kernels.push(("avx512", scan_avx512));
        }
    }
    #[cfg(target_arch = "aarch64")]
    kernels.push(("neon", scan_neon));
    kernels.push(("dispatch", scan_dispatched));
    kernels
}

/// Every kernel must agree with the canonical scalar stage 1 on both the
/// result and the full index and string-table contents (including the
/// partial contents left behind on error).
fn differential(bytes: &[u8]) {
    let mut oracle = Vec::new();
    let mut oracle_spans = Vec::new();
    let mut oracle_dirty = Vec::new();
    let expected = stage1::build_index(bytes, &mut oracle, &mut oracle_spans, &mut oracle_dirty);
    for (label, kernel) in kernels() {
        let mut got = Vec::new();
        let mut got_spans = Vec::new();
        let mut got_dirty = Vec::new();
        let result = kernel(bytes, &mut got, &mut got_spans, &mut got_dirty);
        assert!(
            result == expected,
            "{label}: result {result:?} != oracle {expected:?} for {bytes:02x?}"
        );
        assert!(
            got == oracle,
            "{label}: index {got:?} != oracle {oracle:?} for {bytes:02x?}"
        );
        assert!(
            got_spans == oracle_spans,
            "{label}: spans {got_spans:?} != oracle {oracle_spans:?} for {bytes:02x?}"
        );
        assert!(
            got_dirty == oracle_dirty,
            "{label}: dirty spans {got_dirty:?} != oracle {oracle_dirty:?} for {bytes:02x?}"
        );
    }
}

fn idx(bytes: &[u8]) -> Vec<u32> {
    let mut v = Vec::new();
    build_index(bytes, &mut v, &mut Vec::new(), &mut Vec::new()).unwrap();
    v
}

fn err(bytes: &[u8]) -> Error {
    let mut v = Vec::new();
    build_index(bytes, &mut v, &mut Vec::new(), &mut Vec::new()).unwrap_err()
}

/// Every classification strategy must reproduce the scalar byte classes
/// and the lazy string-dirty mask for every byte value at every lane
/// position in a 64-byte block.
fn classifier_matches_scalar<S: Simd>(simd: S) {
    let classifier = classifier(simd);
    let mut probe = [b'a'; 64];
    probe[0] = b'"';
    probe[1] = b'\\';
    probe[2] = 0x01;
    probe[63] = b'"';
    let (dirty_only, no_quotes) = string_masks::<_, false>(&classifier, &probe, 0);
    assert_eq!(dirty_only, (1_u64 << 1) | (1_u64 << 2));
    assert_eq!(no_quotes, 0);
    // The second background fills the neighbor byte's low nibble with
    // ones, exercising high-nibble index bits that table repetition must
    // ignore.
    for background in [0x41_u8, 0x4f] {
        let mut buf = [background; 64];
        for b in 0_u8..=255 {
            for lane in 0..64 {
                buf[lane] = b;
                let compress = classifier.is_avx512();
                #[cfg(target_arch = "x86_64")]
                let (first, tok, special) = if compress {
                    classify_avx512_block(&buf, 0)
                } else {
                    classify_with(&classifier, &buf, 0)
                };
                #[cfg(not(target_arch = "x86_64"))]
                let (first, tok, special) = classify_with(&classifier, &buf, 0);
                let (dirty, quotes) = string_masks::<_, true>(&classifier, &buf, 0);
                buf[lane] = background;
                let expected = stage1::CLASSES[b as usize];
                let expected_ws = u64::from(expected & stage1::class::WS != 0);
                let expected_rare = u64::from(
                    expected
                        & (stage1::class::WS | stage1::class::TOKEN | stage1::class::STRUCTURAL)
                        == 0,
                );
                let expected_first = if compress {
                    expected_rare
                } else {
                    expected_ws
                };
                let expected_tok = u64::from(expected & stage1::class::TOKEN != 0);
                let expected_special = u64::from(expected & stage1::class::STRUCTURAL != 0);
                let shift = lane;
                assert_eq!(
                    first >> shift & 1,
                    expected_first,
                    "class byte {b:#04x} lane {lane}"
                );
                assert_eq!(
                    tok >> shift & 1,
                    expected_tok,
                    "tok byte {b:#04x} lane {lane}"
                );
                assert_eq!(
                    special >> shift & 1,
                    expected_special,
                    "special byte {b:#04x} lane {lane}"
                );
                let expected_dirty = b == b'\\' || b < 0x20;
                let expected_mask = if expected_dirty {
                    1_u64 << lane
                } else {
                    0
                };
                assert_eq!(dirty, expected_mask, "dirty byte {b:#04x} lane {lane}");
                let expected_quote = if b == b'"' {
                    1_u64 << lane
                } else {
                    0
                };
                assert_eq!(quotes, expected_quote, "quote byte {b:#04x} lane {lane}");
            }
        }
    }
}

#[test]
fn classifier_tables_match_scalar() {
    dispatch!(Level::fallback(), simd => classifier_matches_scalar(simd));
    #[cfg(target_arch = "x86_64")]
    {
        dispatch!(Level::Sse2(unsafe { Sse2::assume_supported() }), simd => classifier_matches_scalar(simd));
        let sse4_2 = std::is_x86_feature_detected!("sse4.2")
            && std::is_x86_feature_detected!("cmpxchg16b")
            && std::is_x86_feature_detected!("popcnt");
        if sse4_2 {
            dispatch!(Level::Sse4_2(unsafe { Sse4_2::assume_supported() }), simd => classifier_matches_scalar(simd));
        }
        let avx2 = std::is_x86_feature_detected!("avx2")
            && std::is_x86_feature_detected!("bmi1")
            && std::is_x86_feature_detected!("bmi2")
            && std::is_x86_feature_detected!("cmpxchg16b")
            && std::is_x86_feature_detected!("f16c")
            && std::is_x86_feature_detected!("fma")
            && std::is_x86_feature_detected!("lzcnt")
            && std::is_x86_feature_detected!("movbe")
            && std::is_x86_feature_detected!("popcnt")
            && std::is_x86_feature_detected!("xsave");
        if avx2 {
            dispatch!(Level::Avx2(unsafe { Avx2::assume_supported() }), simd => classifier_matches_scalar(simd));
        }
        if let Some(tok) = Level::new().as_avx512() {
            dispatch!(Level::Avx512(tok), simd => classifier_matches_scalar(simd));
        }
    }
    #[cfg(target_arch = "aarch64")]
    dispatch!(Level::Neon(unsafe { Neon::assume_supported() }), simd => classifier_matches_scalar(simd));
    // The dispatched kernel also runs the selected native strategy.
    let level = Level::new();
    if !level.is_fallback() {
        dispatch!(level, simd => classifier_matches_scalar(simd));
    }
}

#[test]
fn empty_and_whitespace_only() {
    assert_eq!(idx(b""), Vec::<u32>::new());
    assert_eq!(idx(b" \t\r\n"), Vec::<u32>::new());
    differential(b"");
    differential(b" \t\r\n");
}

#[test]
fn token_starts_after_every_separator_kind() {
    for sep in ["\t", "\n", "\r", " "] {
        let input = format!("a{sep}b");
        differential(input.as_bytes());
        assert_eq!(idx(input.as_bytes()), vec![0, 1 + sep.len() as u32]);
    }
    for sep in ["{", "}", "[", "]", ",", ":"] {
        let input = format!("a{sep}b");
        differential(input.as_bytes());
        assert_eq!(idx(input.as_bytes()), vec![0, 1, 2]);
    }
    assert_eq!(idx(b"a\"b\""), vec![0, 1]);
    differential(b"a\"b\"");
    differential(b"abc");
    assert_eq!(idx(b"abc"), vec![0]);
    differential(b" abc");
    assert_eq!(idx(b" abc"), vec![1]);
}

#[test]
fn json5_forms_are_not_special_to_stage1() {
    // Slash, single quote, and non-ASCII bytes form token runs outside
    // strings; stage 2 rejects their grammar.
    assert_eq!(idx(b"a//c\nb"), vec![0, 5]);
    assert_eq!(idx(b"a/*c*/b"), vec![0]);
    assert_eq!(idx(b"a'b'"), vec![0]);
    differential(b"a//c\nb");
    differential(b"a/*c*/b");
    differential(b"a'b'");
    // Vertical tab and form feed are not JSON whitespace: illegal bytes.
    for bad in [&b"\x0b"[..], &b"\x0c"[..], &b"1\x0b2"[..], &b"1\x0c2"[..]] {
        assert!(
            matches!(err(bad).kind(), ErrorKind::Syntax(_)),
            "{bad:02x?}"
        );
        differential(bad);
    }
    // Non-ASCII outside strings is illegal.
    for bad in ["é".as_bytes(), b"1\xc2\xa02", b"true\x80"] {
        assert!(
            matches!(err(bad).kind(), ErrorKind::Syntax(_)),
            "{bad:02x?}"
        );
        differential(bad);
    }
}

#[test]
fn structural_and_token_masks_across_blocks() {
    // Long token run crossing 64-byte boundaries.
    let long_number = format!("1{}", "0".repeat(200));
    differential(long_number.as_bytes());
    assert_eq!(idx(long_number.as_bytes()), vec![0]);
    // Long string crossing blocks with escapes and controls.
    let long_string = format!("\"{}\\\"{}\"", "a".repeat(70), "b".repeat(70));
    differential(long_string.as_bytes());
    let dirty = format!("\"{}\n{}\"", "a".repeat(70), "b".repeat(70));
    differential(dirty.as_bytes());
    let ctrl = format!("\"{}\x01{}\"", "a".repeat(70), "b".repeat(70));
    differential(ctrl.as_bytes());
    // Dense structures and alternating tokens/quotes around boundaries.
    let mut mixed = String::new();
    for k in 0..40 {
        use std::fmt::Write as _;
        let _ = write!(
            mixed,
            "{{\"k{k}\": [1, 2.5e-3, true, null, \"v{k}\"], \"x\": false}}"
        );
    }
    differential(mixed.as_bytes());
    // Every prefix alignment around the first two blocks.
    for pad in 0..=80 {
        let src = format!("{}[1, \"ab\\\"cd\", true]", " ".repeat(pad));
        differential(src.as_bytes());
    }
}

#[test]
fn backslash_run_parity_across_vector_chunks() {
    // A quote preceded by a backslash run of every length, at every
    // alignment relative to the 16/32/64-byte vector chunks. Odd runs
    // escape the quote and leave a valid string; even runs close early.
    for pad in [0_usize, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65] {
        for run in 0..=140_usize {
            let src = format!("{}\"{}\"x\"", " ".repeat(pad), "\\".repeat(run));
            differential(src.as_bytes());
            if run % 2 == 1 {
                let expected = format!("{}\"x", "\\".repeat((run - 1) / 2));
                let v = crate::from_str(&src).unwrap();
                assert_eq!(v.as_str(), Some(expected.as_str()), "pad {pad} run {run}");
            } else {
                assert!(crate::from_str(&src).is_err(), "pad {pad} run {run}");
            }
        }
    }
}

#[test]
fn control_bytes_across_vector_chunks() {
    // A raw control byte inside a string disqualifies the span and is
    // reported by stage 2 at its exact offset, at every chunk alignment.
    for pad in [0_usize, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65] {
        for len in [0_usize, 1, 15, 16, 17, 31, 32, 63, 64, 65, 100] {
            let src = format!("{}\"{}\x01{}\"", " ".repeat(pad), "a".repeat(len), "bbb");
            differential(src.as_bytes());
            let e = crate::from_str(&src).unwrap_err();
            assert!(
                matches!(e.kind(), ErrorKind::Syntax(_)),
                "pad {pad} len {len}"
            );
            assert_eq!(e.offset(), pad + 1 + len, "pad {pad} len {len}");
        }
    }
}

#[test]
fn strings_and_escapes_at_block_boundaries() {
    // A closing quote, backslash, and control at every position relative
    // to a block boundary; the trailing partial block goes through the
    // scalar handoff.
    for len in 1..=140 {
        for tail in ["", "x", "\n", "\"", "\\\""] {
            let src = format!("\"{}e\"{}", "a".repeat(len), tail);
            differential(src.as_bytes());
        }
        // Backslash run ending exactly at block boundaries.
        let src = format!("\"{}\\\"q\"", "a".repeat(len));
        differential(src.as_bytes());
        let src = format!("\"{}{}\"", "\\".repeat(len / 2), "a".repeat(len % 3));
        differential(src.as_bytes());
    }
}

#[test]
fn unterminated_and_invalid_inputs_match_oracle() {
    for input in [
        &b"\""[..],
        b"\"abc",
        b"\"a\\",
        b"\"a\\\"",
        b"\"abc\x01def\"",
        b"\"abc\x7fdef\"",
        b"[1, 2, \"unterminated]",
        b"{",
        b"[",
    ] {
        differential(input);
    }
    assert_eq!(err(b"\"abc").kind(), &ErrorKind::UnterminatedString);
    assert_eq!(err(b"\"abc").offset(), 0);
}

#[test]
fn prefix_xor_tracks_quote_parity() {
    for mask in [
        0_u64,
        1,
        3,
        u64::MAX,
        0x8000_0000_0000_0001,
        0xaaaa_aaaa_aaaa_aaaa,
        0x0123_4567_89ab_cdef,
    ] {
        let mut expected = 0_u64;
        let mut parity = 0_u64;
        for bit in 0..64 {
            parity ^= (mask >> bit) & 1;
            expected |= parity << bit;
        }
        assert_eq!(prefix_xor(mask), expected, "mask {mask:#018x}");
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn avx512_lut_matches_scalar_classes() {
    let lut = build_avx512_lut();
    for b in 0_u8..128 {
        let classes = stage1::CLASSES[b as usize];
        let expected_tok = classes & stage1::class::TOKEN != 0;
        let expected_special = classes & stage1::class::STRUCTURAL != 0;
        let expected_ws = classes & stage1::class::WS != 0;
        let code = lut[b as usize];
        assert_eq!(code & 0x80 != 0, expected_tok, "token {b:#04x}");
        assert_eq!(code & 0x40 != 0, expected_special, "special {b:#04x}");
        assert_eq!(code & 0x20 != 0, expected_ws, "ws {b:#04x}");
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn prefix_xor_clmul_matches_scalar() {
    if !std::is_x86_feature_detected!("avx") || !std::is_x86_feature_detected!("pclmulqdq") {
        return;
    }
    for mask in [
        0_u64,
        1,
        3,
        u64::MAX,
        0x8000_0000_0000_0001,
        0xaaaa_aaaa_aaaa_aaaa,
        0x0123_4567_89ab_cdef,
        0xffff_0000_ffff_0000,
    ] {
        assert_eq!(
            unsafe { prefix_xor_clmul(mask) },
            prefix_xor(mask),
            "mask {mask:#018x}"
        );
    }
}

#[test]
fn dense_clean_string_blocks_match_oracle() {
    // Documents whose blocks hold several quotes (the batch path), a
    // trailing block-crossing opener, JSON whitespace, and fallbacks for
    // raw controls, escapes, DEL and non-ASCII content.
    let cases: &[&str] = &[
        r#"["a","b","c","d","e"]"#,
        "[\"a\",\n\"b\",  \"c\",\r\n\"d\",\"e\"]",
        r#"["","","",""]"#,
        r#"["a","b","c","d","unterminated"#,
        "[\"a\u{7f}\",\"b\",\"c\",\"d\"]",
        "[\"a\u{00e9}\",\"b\",\"c\",\"d\"]",
        "[\"a\\\"b\",\"c\",\"d\",\"e\"]",
    ];
    for case in cases {
        for pad in 0..=80 {
            differential(format!("{}{case}", " ".repeat(pad)).as_bytes());
            differential(format!("{case}{}", " ".repeat(pad)).as_bytes());
        }
    }
}

#[test]
fn dirty_blocks_batch_escapes_and_controls_like_oracle() {
    // Dense blocks with backslashes, escaped quotes and raw controls inside
    // strings exercise the escape-aware dirty batch at every alignment.
    let escaped = format!("[{}]", [r#""a\nb","c\"d","e\tf","g\\h""#; 24].join(","));
    let dirty_quotes = format!("[{}]", [r#""a\"b\"c""#; 24].join(","));
    let controls = format!("[{}]", ["\"a\u{1}b\"", "\"c\t\td\""].join(",").repeat(24));
    let mixed = format!("[{}]", [r#""x\ny","z","\"q\"","r\u0041""#; 24].join(","));
    for case in [
        escaped.as_str(),
        dirty_quotes.as_str(),
        controls.as_str(),
        mixed.as_str(),
    ] {
        for pad in 0..=130 {
            differential(format!("{}{}", " ".repeat(pad), case).as_bytes());
        }
    }
    // A backslash outside strings is a token byte; that delimiter state
    // must stay on the walk path.
    for pad in 0..=70 {
        let doc = format!("{}x\\y\"a\\nb\",\"c\",\"d\"", " ".repeat(pad));
        differential(doc.as_bytes());
    }
}

#[test]
fn single_decision_blocks_match_oracle() {
    // One quote in a block opens a string that closes past the block.
    for pad in 0..=140 {
        let doc = format!("{}[1,2,3,\"{}\" , true]", " ".repeat(pad), "z".repeat(80));
        differential(doc.as_bytes());
        // A single non-quote decision byte is illegal after the preceding
        // tokens in the same block are emitted.
        let bad = format!("{}!q{}", " ".repeat(pad), "x".repeat(80));
        differential(bad.as_bytes());
        let bad = format!("{}[1,2,{}", " ".repeat(pad), "\u{1}".repeat(80));
        differential(bad.as_bytes());
    }
}

#[test]
fn single_string_blocks_match_oracle() {
    // One-string blocks exercise the two-quote fast path for clean and
    // empty content and fall back for escapes, controls, DEL and UTF-8.
    for body in [
        "a",
        "",
        "abc",
        "a\\\"b",
        "a\nb",
        "a\tb",
        "\u{65e5}\u{672c}\u{8a9e}",
        "a\u{7f}",
    ] {
        let src = format!("\"{body}\"");
        for pad in 0..=70 {
            differential(format!("{}{src}{}", " ".repeat(pad), " ".repeat(70 - pad)).as_bytes());
            differential(format!("{}{src}", " ".repeat(pad)).as_bytes());
        }
    }
}

#[test]
fn dense_block_quote_patterns_match_oracle() {
    // Dense clean blocks with adjacent empty strings, odd and even quote
    // counts, structural/token separators, and a trailing opener. Every
    // padding moves the block boundaries across the pattern.
    let cases: &[&str] = &[
        r#"["","","","","",""]"#,
        r#"["","","","",""]"#,
        r#"[1,"a",[2],"b",{"k":"c"},"d",3,"e"]"#,
        r#"["a" , "b" , "c" , "d" , "e" , "f" ]"#,
        r#""a""b""c""d""e""f""#,
        r#"["aa","bb","cc","dd","ee","ff","gg"]"#,
        r#"{"a":"b","c":"d","e":"f","g":"h"}"#,
    ];
    for case in cases {
        for pad in 0..=130 {
            differential(format!("{}{case}", " ".repeat(pad)).as_bytes());
        }
    }
}

#[test]
fn dense_block_boundary_quote_positions_match_oracle() {
    // Dense clean blocks whose trailing opener sits at byte 63 and whose
    // closer lands just past or well past the block.
    let head = "[\"aa\",\"bb\",\"cc\",\"dd\",";
    assert!(head.len() < 63);
    let gap = 63 - head.len();
    for body_len in [0_usize, 1, 2, 15, 16, 31, 32, 47, 62, 63, 64, 65, 100] {
        let doc = format!("{head}{}\"{}\"]", " ".repeat(gap), "a".repeat(body_len));
        assert_eq!(doc.as_bytes()[63], b'"');
        differential(doc.as_bytes());
    }
    // A dense clean block whose final closer sits at byte 63.
    let head = "[\"aa\",\"bb\",\"cc\",\"dd\",\"";
    assert!(head.len() < 63);
    let body_len = 63 - head.len();
    let doc = format!("{head}{}\"]", "a".repeat(body_len));
    assert_eq!(doc.as_bytes()[63], b'"');
    differential(doc.as_bytes());
}

#[test]
fn single_string_block_boundary_and_token_carry_match_oracle() {
    // Token runs crossing into a block holding one clean string, both in
    // a continuing block and in the block that starts the string.
    for token_len in [63_usize, 64, 65, 70, 126, 127, 128, 129] {
        for tail in ["yz", "y"] {
            let mut doc = format!("{}\"a\"{tail}", "x".repeat(token_len));
            doc.push_str(&" ".repeat(70));
            differential(doc.as_bytes());
        }
    }
    // One-string blocks at the boundaries, with dirty content, escapes,
    // whitespace controls and dirty bytes outside the string.
    let block = |offset: usize, bytes: &[u8]| {
        let mut block = vec![b' '; 64];
        block[offset..offset + bytes.len()].copy_from_slice(bytes);
        block
    };
    differential(&block(0, b"\"\""));
    differential(&block(62, b"\"\""));
    differential(&block(1, b"\"a\""));
    for ctrl in *b"\t\n\r" {
        differential(&block(0, &[b'"', b'a', ctrl, b'"']));
        differential(&block(0, &[ctrl, b'"', b'a', b'"']));
    }
    differential(&block(0, b"\"a\\\"b\""));
    // Strings opening near the block end and closing after the boundary.
    for open in 60..64 {
        for body_len in [0_usize, 1, 15, 16, 31, 32, 63, 64, 65] {
            let mut doc = block(open, b"\"");
            doc.extend(std::iter::repeat_n(b'a', body_len));
            doc.extend_from_slice(b"\"]");
            differential(&doc);
        }
    }
}

#[test]
fn walk_raw_cursor_commits_before_error_and_cross_block_jump() {
    // Three decision bytes in one block keep it off the batch and direct
    // paths; the walk writes quote openers through a raw cursor and must
    // commit them before reporting an illegal byte.
    for pad in 0..=130 {
        differential(format!("{}\"a\"\x01", " ".repeat(pad)).as_bytes());
        differential(format!("{}\"a\"\"b\"\x01", " ".repeat(pad)).as_bytes());
    }
    // A walk fast-close followed by an opener crossing the block end must
    // commit both raw openers before jumping to the closing quote.
    let head = "[\"a\", \"";
    for pad in 0..=130 {
        let src = format!("{}{head}{}\"]", " ".repeat(pad), "b".repeat(70));
        differential(src.as_bytes());
    }
}

#[test]
fn random_differential() {
    // Deterministic corpus of mixed documents plus arbitrary byte noise:
    // the scalar oracle and every SIMD backend must agree bit for bit.
    let pieces: &[&[u8]] = &[
        b"1",
        b"2.5",
        b"-1e+3",
        b"true",
        b"null",
        b",",
        b":",
        b"[",
        b"]",
        b"{",
        b"}",
        b" ",
        b"\t",
        b"\n",
        b"\r",
        b"\"abc\"",
        b"\"a\\\"b\"",
        b"\"\"",
        b"\"unterminated",
        b"\"\x01\"",
        "\"日本語\"".as_bytes(),
        b"!",
        b"'",
        b"/",
        b"\x0b",
        b"\x0c",
        b"\x7f",
        b"\xc3\xa9",
    ];
    let mut state = 0x243f_6a88_85a3_08d3_u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize
    };
    for _ in 0..600 {
        let n = next() % 14;
        let mut input = Vec::new();
        for _ in 0..=n {
            input.extend_from_slice(pieces[next() % pieces.len()]);
        }
        // Pad with whitespace at both ends and at a random prefix length
        // so block alignments vary.
        let pad = next() % 67;
        let mut padded = vec![b' '; pad];
        padded.extend_from_slice(&input);
        padded.extend_from_slice(&vec![b' '; next() % 7]);
        differential(&padded);
        differential(&input);
    }
    for _ in 0..400 {
        let len = next() % 160;
        let mut input = Vec::with_capacity(len);
        for _ in 0..len {
            input.push((next() & 0xff) as u8);
        }
        differential(&input);
    }
}

#[test]
fn rare_decision_walk_matches_oracle_across_blocks() {
    let cases: &[&str] = &[
        r#"["a","b",{"k":"v"},"",true,12]"#,
        r#"["a","b\"c","d"]"#,
        "[\"a\x01b\",\"c\",\"d\"]",
        "[\"a\",\"b\",\x01]",
        "[\"a\",\"b\",\x7f]",
        "\"a\"\"b\"\"c\"",
        r#"{"a":[1,2,3],"b":{"c":"d"},"e":[true,false,null]}"#,
    ];
    for case in cases {
        for pad in 0..=140 {
            let padded = format!("{}{case}", " ".repeat(pad));
            differential(padded.as_bytes());
        }
    }
}

/// Expected escaped-byte mask from backslash-run parity: bit `i` is set
/// when byte `i` follows an odd-length run of backslashes.
fn expected_escaped(bs: u64, prev_odd: bool) -> u64 {
    let mut out = 0_u64;
    let mut odd = prev_odd;
    for i in 0..64 {
        if (bs >> i) & 1 != 0 {
            odd = !odd;
        } else {
            if odd {
                out |= 1_u64 << i;
            }
            odd = false;
        }
    }
    out
}

#[cfg(target_arch = "x86_64")]
#[test]
fn block_escaped_mask_matches_run_parity() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..2000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        assert_eq!(
            block_escaped_mask(state),
            odd_backslash_ends(state, false),
            "bs {state:#018x}"
        );
    }
}

#[test]
fn odd_backslash_ends_matches_run_parity() {
    let edges = [
        0_u64,
        1,
        u64::MAX,
        u64::MAX >> 1,
        u64::MAX << 1,
        0x5555_5555_5555_5555,
        0xaaaa_aaaa_aaaa_aaaa,
        0x8000_0000_0000_0000,
        0xc000_0000_0000_0001,
    ];
    for bs in edges {
        for prev in [false, true] {
            assert_eq!(
                odd_backslash_ends(bs, prev),
                expected_escaped(bs, prev),
                "bs {bs:#018x} prev {prev}"
            );
        }
    }
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..2000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        for prev in [false, true] {
            assert_eq!(
                odd_backslash_ends(state, prev),
                expected_escaped(state, prev),
                "bs {state:#018x} prev {prev}"
            );
        }
    }
}

#[test]
fn isolated_and_mixed_backslash_runs_match_oracle() {
    for pad in [
        0_usize, 1, 2, 14, 15, 16, 17, 30, 31, 32, 33, 62, 63, 64, 65, 127, 128,
    ] {
        let prefix = " ".repeat(pad);
        for unit in [r"\a", r"a\", r"\\a", r"\\\a", r"\a\\b\"] {
            let body = unit.repeat(80);
            differential(format!("{prefix}\"{body}\"").as_bytes());
            differential(format!("{prefix}[\"{body}\",\"ok\"]").as_bytes());
        }
    }
}

#[test]
fn fast_close_qcut_63_with_dirty_prefix_and_tail() {
    for lead in [0_usize, 1, 8, 21] {
        for cut in [8_usize, 16, 32, 47, 61, 62] {
            if cut < lead + 6 {
                continue;
            }
            for dirty in [&b"\"a\\b\""[..], &b"\"a\x01b\""[..], b"\"ab\""] {
                let mut block = vec![b' '; 64];
                block[lead..lead + dirty.len()].copy_from_slice(dirty);
                block[cut] = b'"';
                for b in &mut block[cut + 1..63] {
                    *b = b'x';
                }
                block[63] = b'"';
                let mut doc = String::from_utf8(block).unwrap();
                doc.push_str("true,\"tail\"");
                differential(doc.as_bytes());
                doc.push_str(&" ".repeat(70));
                differential(doc.as_bytes());
            }
        }
    }
}

#[test]
fn clean_string_fast_path_block_matrix_matches_oracle() {
    // Every open/close pair inside one block, with clean bodies and with
    // a backslash or control byte at either body end.
    for cut in 0_usize..=62 {
        for qcut in (cut + 1)..=63 {
            let body_len = qcut - cut - 1;
            let mut src = vec![b' '; cut];
            src.push(b'"');
            src.extend(std::iter::repeat_n(b'a', body_len));
            src.push(b'"');
            src.resize(src.len().max(70), b' ');
            differential(&src);
            if body_len != 0 {
                let mut backslash = src.clone();
                backslash[cut + 1] = b'\\';
                differential(&backslash);
                let mut control = src.clone();
                control[qcut - 1] = 0x1f;
                differential(&control);
            }
        }
    }
}

#[test]
fn clean_string_fast_path_and_fallbacks_match_oracle() {
    let bodies = [
        "",
        "a",
        "hello world",
        r#"a\"b"#,
        "a\tb",
        "a\nb",
        "a\u{7f}b",
        "a\u{2028}b",
        "日本語",
        "x",
    ];
    for body in bodies {
        for pad in [0_usize, 1, 15, 16, 31, 32, 63, 64, 65] {
            let src = format!("{}[\"{body}\", \"tail\", 1]", " ".repeat(pad));
            differential(src.as_bytes());
        }
    }
    for len in [1_usize, 15, 31, 32, 61, 62, 63, 64, 65] {
        let src = format!("[\"{}\",\"ok\"]", "a".repeat(len));
        differential(src.as_bytes());
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn avx512_compress_offsets_match_scalar() {
    if Level::new().as_avx512().is_none() {
        return;
    }
    let mut masks = vec![
        0_u64,
        1,
        u64::MAX,
        0x8000_0000_0000_0000,
        0x0101_0101_0101_0101,
        0xaaaa_aaaa_aaaa_aaaa,
        0x0123_4567_89ab_cdef,
    ];
    for bit in 0..64 {
        masks.push(1_u64 << bit);
        masks.push((1_u64 << bit) - 1);
        masks.push(u64::MAX << bit);
    }
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..500 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        masks.push(state);
    }
    for bits in masks {
        for base in [0_usize, 64, 70, 4096] {
            let mut got = Vec::with_capacity(64);
            let mut want = Vec::with_capacity(64);
            // SAFETY: the AVX-512 token check above proves the features.
            unsafe { push_bit_offsets_compress_avx512(&mut got, base, bits) };
            push_bit_offsets(&mut want, base, bits);
            assert_eq!(got, want, "bits {bits:#018x} base {base}");
        }
    }
}

#[test]
fn non_ascii_clean_strings_batch_across_alignments() {
    // Non-ASCII bytes land in the decision mask; inside clean strings they
    // must batch like quote-only blocks.
    for pad in 0..=80 {
        let src = format!("{}[\"é\", \"日本語\", \"aébc\", \"x\"]", " ".repeat(pad));
        differential(src.as_bytes());
        let v = crate::from_str(&src).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 4);
        assert_eq!(v[2].as_str(), Some("aébc"));
    }
    let long = format!("[\"{}\", \"{}\"]", "é".repeat(80), "日".repeat(80));
    differential(long.as_bytes());
    assert_eq!(
        crate::from_str(&long).unwrap()[0]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        80
    );
}

#[test]
fn token_boundary_helper_matches_scalar() {
    for b in 0_u8..=255 {
        assert_eq!(
            is_token_byte(b),
            stage1::CLASSES[b as usize] & stage1::class::TOKEN != 0
        );
    }
    // Scalar skip vs SIMD skip on strings at every alignment.
    for len in 0..120 {
        for body in [
            format!("\"{}\"", "a".repeat(len)),
            format!("\"{}\\\"x\"", "a".repeat(len)),
            format!("\"{}\x01\"", "a".repeat(len)),
            format!("\"{}\\\\{}", "a".repeat(len), "b".repeat(len % 5)),
        ] {
            let bytes = body.as_bytes();
            let mut idx = Vec::new();
            let mut spans = Vec::new();
            let mut dirty = Vec::new();
            let res = build_index(bytes, &mut idx, &mut spans, &mut dirty);
            let mut oidx = Vec::new();
            let mut ospans = Vec::new();
            let mut odirty = Vec::new();
            let ores = stage1::build_index(bytes, &mut oidx, &mut ospans, &mut odirty);
            assert_eq!(res, ores);
            assert_eq!(idx, oidx);
            assert_eq!(spans, ospans);
            assert_eq!(dirty, odirty);
        }
    }
}

#[test]
fn span_cursors_commit_across_batches_and_error_paths() {
    let mut items = Vec::new();
    for i in 0..3000_usize {
        items.push(format!("\"s{i}_{}\"", "x".repeat(i % 17)));
        if i % 7 == 0 {
            items.push(format!("\"e{i}\\n\\\"\""));
        }
    }
    let doc = format!("[{}]", items.join(","));
    assert!(doc.len() > INDEX_RESERVE_BLOCKS * 64);
    differential(doc.as_bytes());
    assert_eq!(
        crate::from_str(&doc).unwrap().as_array().unwrap().len(),
        items.len()
    );
    // A stage-1 failure after several span batches must leave the same partial
    // index and span tables as the scalar oracle.
    let unterminated = format!("[{},\"open", items.join(","));
    differential(unterminated.as_bytes());
    // Escaped strings with and without a quote in a chunk.
    let escaped = format!(
        "\"{}\"",
        "\\n".repeat(100) + &"b".repeat(70) + "\\\"" + &"c".repeat(80)
    );
    differential(escaped.as_bytes());
    assert!(crate::from_str(&escaped).unwrap().as_str().is_some());
}
