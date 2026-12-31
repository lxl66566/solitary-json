use super::{
    decimal::{POW5_NEG, POW10_F64, POW10_U128, div_pow10_round},
    digits::{POW10_U64, consume_digits, consume_digits_chunk, leading_digits},
    *,
};

fn num(t: &str) -> Value<'static> {
    parse_at(t.as_bytes(), 0).unwrap()
}

fn err(t: &str) -> Error {
    parse_at(t.as_bytes(), 0).unwrap_err()
}

fn f64_bits(t: &str) -> u64 {
    let expect: f64 = t.parse().unwrap();
    match parse_at(t.as_bytes(), 0).unwrap() {
        Value::F64(got) => {
            assert_eq!(got.to_bits(), expect.to_bits(), "{t}");
            got.to_bits()
        },
        other => panic!("{t} parsed as {other:?}"),
    }
}

#[test]
fn scan_reports_bounds_and_defers_float_conversion() {
    let scanned = scan(b" [123]", 2).unwrap();
    assert_eq!(scanned.end, 5);
    assert_eq!(scanned.kind, NumberKind::U64(123));
    assert_eq!(scan(b"123,", 0).unwrap().end, 3);
    assert_eq!(scan(b"-0", 0).unwrap().kind, NumberKind::I64(0));
    assert_eq!(
        scan(b"-9223372036854775808", 0).unwrap().kind,
        NumberKind::I64(i64::MIN)
    );
    assert_eq!(
        scan(b"18446744073709551615", 0).unwrap().kind,
        NumberKind::U64(u64::MAX)
    );
    assert_eq!(
        scan(b"10000000000000000000", 0).unwrap().kind,
        NumberKind::U64(10_000_000_000_000_000_000)
    );
    assert!(matches!(
        scan(b"18446744073709551616", 0).unwrap().kind,
        NumberKind::BigInt { neg: false }
    ));
    assert!(matches!(
        scan(b"-9223372036854775809", 0).unwrap().kind,
        NumberKind::BigInt { neg: true }
    ));

    // Float spellings validate their grammar and token boundary without
    // rounding; overflow is rejected only when a caller converts.
    let overflow = scan(b"1e309", 0).unwrap();
    assert!(matches!(overflow.kind, NumberKind::Float { .. }));
    assert_eq!(
        overflow
            .kind
            .to_f64(b"1e309", 0, overflow.end)
            .unwrap_err()
            .kind(),
        &ErrorKind::InvalidNumber
    );
    let fraction = scan(b"1.5", 0).unwrap();
    assert!(matches!(fraction.kind, NumberKind::Float { .. }));
    assert_eq!(fraction.kind.to_f64(b"1.5", 0, fraction.end).unwrap(), 1.5);
    let f32_token = b"1.0000000596046448";
    let f32_scanned = scan(f32_token, 0).unwrap();
    assert_eq!(
        f32_scanned
            .kind
            .to_f32(f32_token, 0, f32_scanned.end)
            .unwrap(),
        1.000_000_1_f32
    );
    let f32_overflow = scan(b"1e39", 0).unwrap();
    assert_eq!(
        f32_overflow
            .kind
            .to_f32(b"1e39", 0, f32_overflow.end)
            .unwrap_err()
            .kind(),
        &ErrorKind::InvalidNumber
    );
    let neg_underflow = scan(b"-1e-50", 0).unwrap();
    assert_eq!(
        neg_underflow
            .kind
            .to_f32(b"-1e-50", 0, neg_underflow.end)
            .unwrap()
            .to_bits(),
        (-0.0_f32).to_bits()
    );
    let huge_zero = b"-0e99999999999999999999";
    let huge_zero_scanned = scan(huge_zero, 0).unwrap();
    assert_eq!(
        huge_zero_scanned
            .kind
            .to_f64(huge_zero, 0, huge_zero_scanned.end)
            .unwrap()
            .to_bits(),
        (-0.0_f64).to_bits()
    );

    for bad in [
        "", "-", "+1", "01", "-01", "1.", "1.e3", "1..2", "1.2e", "1e", "1e+", "1e-", "1a", "1e2x",
        "0x10", "1+2", "1_000",
    ] {
        let e = scan(bad.as_bytes(), 0).unwrap_err();
        assert_eq!(e.kind(), &ErrorKind::InvalidNumber, "{bad:?}");
        assert_eq!(e.offset(), 0, "{bad:?}");
    }
    let e = scan(b"  -01", 2).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!(e.offset(), 2);
}

#[test]
fn float_parts_pack_roundtrip_and_saturating_exponent_clamp() {
    let exps = [
        i32::MIN,
        -FloatParts::EXP_BIAS - 1,
        -FloatParts::EXP_BIAS,
        -23,
        -22,
        0,
        22,
        23,
        FloatParts::EXP_BIAS - 1,
        FloatParts::EXP_BIAS,
        i32::MAX,
    ];
    for &dec_exp in &exps {
        for acc in [0_u64, 1, 1 << 53, u64::MAX] {
            for overflow in [false, true] {
                for neg in [false, true] {
                    let parts = FloatParts {
                        acc,
                        overflow,
                        dec_exp,
                        neg,
                    };
                    let (packed_acc, meta) = parts.encode();
                    assert_eq!(packed_acc, acc);
                    let decoded = FloatParts::decode(packed_acc, meta);
                    let expected_exp =
                        dec_exp.clamp(-FloatParts::EXP_BIAS, FloatParts::EXP_BIAS - 1);
                    assert_eq!(decoded.acc, acc);
                    assert_eq!(decoded.overflow, overflow);
                    assert_eq!(decoded.neg, neg);
                    assert_eq!(decoded.dec_exp, expected_exp);
                }
            }
        }
    }
    let min_meta = FloatParts::new(1, false, i64::MIN, false).encode().1;
    assert_eq!(min_meta & FloatParts::EXP_MASK, 0);
    let max_meta = FloatParts::new(1, false, i64::MAX, false).encode().1;
    assert_eq!(max_meta & FloatParts::EXP_MASK, FloatParts::EXP_MASK);
    let (_, flags) = FloatParts::new(7, true, 0, true).encode();
    assert_eq!(flags & FloatParts::EXP_MASK, FloatParts::EXP_BIAS as u32);
    assert_eq!(flags & FloatParts::OVERFLOW_BIT, FloatParts::OVERFLOW_BIT);
    assert_eq!(flags & FloatParts::NEG_BIT, FloatParts::NEG_BIT);

    // A token exponent past `i64` saturates to the clamp boundaries and
    // falls back to parsing the token slice.
    let huge_neg = b"-1.5e-99999999999999999999";
    let scanned = scan(huge_neg, 0).unwrap();
    let NumberKind::Float { acc, meta } = scanned.kind else {
        panic!("expected Float");
    };
    let parts = FloatParts::decode(acc, meta);
    assert_eq!(parts.acc, 15);
    assert!(!parts.overflow);
    assert!(parts.neg);
    assert_eq!(parts.dec_exp, -FloatParts::EXP_BIAS);
    assert_eq!(
        scanned
            .kind
            .to_f64(huge_neg, 0, scanned.end)
            .unwrap()
            .to_bits(),
        (-0.0_f64).to_bits()
    );
    let huge_pos = b"1.5e99999999999999999999";
    let scanned = scan(huge_pos, 0).unwrap();
    let NumberKind::Float { acc, meta } = scanned.kind else {
        panic!("expected Float");
    };
    let parts = FloatParts::decode(acc, meta);
    assert_eq!(parts.dec_exp, FloatParts::EXP_BIAS - 1);
    let error = scanned.kind.to_f64(huge_pos, 0, scanned.end).unwrap_err();
    assert_eq!(error.kind(), &ErrorKind::InvalidNumber);
    assert_eq!(error.offset(), 0);
}

#[test]
fn scan_kind_and_float_window_match_scan_across_offsets() {
    for &(bytes, offset) in &[
        (b" [123]" as &[u8], 2),
        (b"[ 18446744073709551616 ]", 2),
        (b"[-0e0,1]", 1),
        (b"[ -1e-400]", 2),
        (b"[ 1e309]", 2),
    ] {
        let scanned = scan(bytes, offset).unwrap();
        let mut end = usize::MAX;
        let kind = scan_kind(bytes, offset, &mut end).unwrap();
        assert_eq!(end, scanned.end, "{bytes:?}");
        assert_eq!(kind, scanned.kind, "{bytes:?}");
    }
    for &(bytes, offset) in &[(b" [01]" as &[u8], 2), (b"[1e2x]", 1), (b"[ 1e+]", 2)] {
        let error = scan(bytes, offset).unwrap_err();
        let mut end = usize::MAX;
        let kind_error = scan_kind(bytes, offset, &mut end).unwrap_err();
        assert_eq!(end, usize::MAX, "{bytes:?}");
        assert_eq!(kind_error.kind(), error.kind());
        assert_eq!(kind_error.offset(), offset, "{bytes:?}");
    }

    // Padded token takes the 16-byte fraction window; its packed operands
    // decode back to the exact significand and exponent.
    let windowed = b"  12.3456789012345,xxxxx";
    let scanned = scan(windowed, 2).unwrap();
    assert_eq!(scanned.end, 18);
    let NumberKind::Float { acc, meta } = scanned.kind else {
        panic!("expected Float");
    };
    let parts = FloatParts::decode(acc, meta);
    assert_eq!(parts.acc, 123_456_789_012_345);
    assert_eq!(parts.dec_exp, -13);
    assert!(!parts.overflow);
    assert!(!parts.neg);
    let expected: f64 = "12.3456789012345".parse().unwrap();
    assert_eq!(
        scanned
            .kind
            .to_f64(windowed, 2, scanned.end)
            .unwrap()
            .to_bits(),
        expected.to_bits()
    );

    let neg_underflow = b"[ -1e-400]";
    let scanned = scan(neg_underflow, 2).unwrap();
    assert_eq!(scanned.end, 9);
    assert_eq!(
        scanned
            .kind
            .to_f64(neg_underflow, 2, scanned.end)
            .unwrap()
            .to_bits(),
        (-0.0_f64).to_bits()
    );
    let overflow = b"[ 1e309]";
    let scanned = scan(overflow, 2).unwrap();
    assert_eq!(
        scanned
            .kind
            .to_f64(overflow, 2, scanned.end)
            .unwrap_err()
            .offset(),
        2
    );
    let big = b"[ -18446744073709551616]";
    let scanned = scan(big, 2).unwrap();
    assert_eq!(
        scanned.kind.to_f64(big, 2, scanned.end).unwrap().to_bits(),
        (-18_446_744_073_709_551_616.0_f64).to_bits()
    );
}

#[test]
fn scan_wide_integer_magnitudes_and_clamped_exponents() {
    let max = b"340282366920938463463374607431768211455";
    let scanned = scan(max, 0).unwrap();
    assert!(matches!(scanned.kind, NumberKind::BigInt { neg: false }));
    assert_eq!(
        scanned.kind.integer_magnitude(max, 0, scanned.end),
        Some(u128::MAX)
    );

    let over = b"340282366920938463463374607431768211456";
    let scanned = scan(over, 0).unwrap();
    assert!(matches!(scanned.kind, NumberKind::BigInt { neg: false }));
    assert_eq!(scanned.kind.integer_magnitude(over, 0, scanned.end), None);

    let min = b"-170141183460469231731687303715884105728";
    let scanned = scan(min, 0).unwrap();
    assert!(matches!(scanned.kind, NumberKind::BigInt { neg: true }));
    assert_eq!(
        scanned.kind.integer_magnitude(min, 0, scanned.end),
        Some(1_u128 << 127)
    );

    let below = b"-170141183460469231731687303715884105729";
    let scanned = scan(below, 0).unwrap();
    assert_eq!(
        scanned.kind.integer_magnitude(below, 0, scanned.end),
        Some((1_u128 << 127) + 1)
    );

    // Long zero fraction with a cancelling exponent keeps the exact fast
    // path and matches the standard parser.
    let token = format!("0.{}1e40", "0".repeat(40));
    let scanned = scan(token.as_bytes(), 0).unwrap();
    let expect: f64 = token.parse().unwrap();
    assert_eq!(
        scanned
            .kind
            .to_f64(token.as_bytes(), 0, scanned.end)
            .unwrap()
            .to_bits(),
        expect.to_bits()
    );
}

#[test]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)] // bounded test arithmetic over 128/192-bit products
fn pow5_reciprocal_table_matches_ceiling_definition() {
    for (k, entry) in POW5_NEG.iter().enumerate().skip(1) {
        assert!(entry.hi >= 1 << 63, "k={k}");
        let pow5 = 5_u64.pow(k as u32);
        let bits = 64 - pow5.leading_zeros();
        let n = bits + 127;
        let lo_prod = u128::from(entry.lo) * u128::from(pow5);
        let mid = u128::from(entry.hi) * u128::from(pow5) + (lo_prod >> 64);
        let (p0, p1, p2) = (lo_prod as u64, mid as u64, (mid >> 64) as u64);
        let two_n_hi = 1_u64 << (n - 128);
        assert_eq!(p2, two_n_hi, "k={k}");
        assert_eq!(p1, 0, "k={k}");
        assert!((1..pow5).contains(&p0), "k={k}");
        let expected_bias = 1023 + 63 + ((-(k as i64) * 217_706) >> 16);
        assert_eq!(entry.exp_bias, expected_bias, "k={k}");
    }
    for (idx, (f, exact)) in POW10_F64.iter().zip(&POW10_U128).enumerate() {
        assert_eq!(*f as u128, *exact, "10^{idx}");
    }
    for (idx, pow) in POW10_U64.iter().enumerate() {
        assert_eq!(u128::from(*pow), POW10_U128[idx], "10^{idx}");
    }
}

#[test]
fn swar_batch_boundaries() {
    assert_eq!(num("99999999"), Value::U64(99_999_999));
    assert_eq!(num("10000000"), Value::U64(10_000_000));
    assert_eq!(num("123456789"), Value::U64(123_456_789));
    assert_eq!(num("123456789012345"), Value::U64(123_456_789_012_345));
    assert_eq!(num("1234567890123456"), Value::U64(1_234_567_890_123_456));
    assert_eq!(num("18446744073709551615"), Value::U64(u64::MAX));
    assert_eq!(
        num("18446744073709551616"),
        Value::F64(1.844_674_407_370_955_2e19)
    );
    assert_eq!(num("1234567.5"), Value::F64(1_234_567.5));
    assert_eq!(num("12345678.5"), Value::F64(12_345_678.5));
    assert_eq!(num("1234567e3"), Value::F64(1_234_567e3));
    assert_eq!(
        num("0.123456789012345678"),
        Value::F64(0.123_456_789_012_345_68)
    );
}

#[test]
fn integer_boundaries() {
    assert_eq!(num("0"), Value::U64(0));
    assert_eq!(num("-0"), Value::I64(0));
    assert_eq!(num("1"), Value::U64(1));
    assert_eq!(num("-1"), Value::I64(-1));
    assert_eq!(
        num("9223372036854775807"),
        Value::U64(9_223_372_036_854_775_807)
    );
    assert_eq!(num("-9223372036854775808"), Value::I64(i64::MIN));
    assert_eq!(num("18446744073709551615"), Value::U64(u64::MAX));
    assert_eq!(num_f64("18446744073709551616"), 1.844_674_407_370_955_2e19);
    // One past i64::MIN rounds to -2^63 as f64.
    match num("-9223372036854775809") {
        Value::F64(f) => {
            let expect: f64 = "-9223372036854775809".parse().unwrap();
            assert_eq!(f.to_bits(), expect.to_bits());
        },
        other => panic!("got {other:?}"),
    }
}

fn num_f64(t: &str) -> f64 {
    match num(t) {
        Value::F64(f) => f,
        other => panic!("{t} parsed as {other:?}"),
    }
}

#[test]
fn zero_sign_semantics() {
    assert_eq!(num("-0"), Value::I64(0));
    assert_eq!(
        num("-0.0").as_f64().unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(
        num("-0e0").as_f64().unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(num("0.0").as_f64().unwrap().to_bits(), 0.0_f64.to_bits());
    assert_eq!(num("0e0").as_f64().unwrap().to_bits(), 0.0_f64.to_bits());
    assert_eq!(
        num("-1e-99999999999999999999").as_f64().unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
}

#[test]
fn float_rounding_matches_std() {
    for token in [
        "0.1",
        "1e23",
        "1e-23",
        "9007199254740993.0",
        "9007199254740993e0",
        "9007199254740995e0",
        "9007199254740993.5e0",
        "-9007199254740995e0",
        "0.9999999999999999",
        "1.7976931348623157e308",
        "2.2250738585072014e-308",
        "5e-324",
        "2.5e-324",
        "1e-324",
        "3.141592653589793238462643383279",
        "0.0000000000000000009007199254740993",
        "9999999999999999999e22",
        "9999999999999999999e-22",
        "123456789012345678901234567890.123456e-20",
    ] {
        f64_bits(token);
    }
    // Deterministic sweep over mantissa/exponent windows.
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..2000 {
        let mantissa = next() % 1_000_000_000_000_000_000;
        let exp = (next() % 61).cast_signed() - 30;
        let token = format!("{mantissa}e{exp}");
        f64_bits(&token);
        let frac = format!("{}.{}e{exp}", next() % 1000, next() % 1_000_000_000);
        f64_bits(&frac);
    }
}

#[test]
fn subnormals_and_extremes() {
    assert_eq!(f64_bits("5e-324"), 1);
    assert_eq!(f64_bits("-5e-324"), 1 | (1 << 63));
    assert_eq!(f64_bits("1e-324"), 0);
    assert_eq!(f64_bits("1e308"), "1e308".parse::<f64>().unwrap().to_bits());
    assert_eq!(err("1e309").kind(), &ErrorKind::InvalidNumber);
    assert_eq!(err("-1e309").kind(), &ErrorKind::InvalidNumber);
    assert_eq!(
        err("1e99999999999999999999").kind(),
        &ErrorKind::InvalidNumber
    );
}

#[test]
fn strict_grammar_rejections() {
    for bad in [
        "",
        "-",
        "+",
        "+1",
        "01",
        "-01",
        "00",
        "0x10",
        "-0x10",
        ".5",
        "5.",
        "1.e3",
        ".e3",
        "1e",
        "1e+",
        "1e-",
        "--1",
        "1.2.3",
        "1a",
        "123abc",
        "1_000",
        "NaN",
        "Infinity",
        "-Infinity",
        "1e2x",
        "0x",
        "1+2",
    ] {
        let e = err(bad);
        assert_eq!(e.kind(), &ErrorKind::InvalidNumber, "{bad:?}");
        assert_eq!(e.offset(), 0, "{bad:?}");
    }
    assert!(parse_prefix(b" 123", 1).is_ok());
    assert_eq!(parse_prefix(b"[1]", 1).unwrap().1, 2);
}

#[test]
fn error_offset_uses_literal_start() {
    let e = parse_at(b"  nope", 2).unwrap_err();
    assert_eq!(e.offset(), 2);
    let e = parse_at(b"  -01", 2).unwrap_err();
    assert_eq!(e.offset(), 2);
    let e = parse_at(b"  1e", 2).unwrap_err();
    assert_eq!(e.kind(), &ErrorKind::InvalidNumber);
    assert_eq!(e.offset(), 2);
}

#[test]
fn exact_scaled_matches_std_at_boundaries() {
    let sigs = [
        0_u64,
        1,
        9,
        10,
        99,
        100,
        1 << 53,
        (1 << 53) + 1,
        (1 << 53) + 3,
        (1 << 54) - 1,
        999_999_999_999_999_999,
        1_000_000_000_000_000_000,
        (1 << 63) - 1,
        1 << 63,
        (1 << 63) + 1,
        9_999_999_999_999_999_999,
        u64::MAX - 1,
        u64::MAX,
    ];
    for &sig in &sigs {
        for exp in -22_i64..=22 {
            let token = format!("{sig}e{exp}");
            f64_bits(&token);
            let negative = format!("-{token}");
            f64_bits(&negative);
        }
    }
}

#[test]
fn eisel_lemire_rounding_sweep_and_ambiguous_products() {
    for &sig in &[
        (1_u64 << 53) + 1,
        (1_u64 << 53) + 2,
        (1_u64 << 53) + 3,
        (1_u64 << 54) - 1,
        u64::MAX,
    ] {
        for k in 1..=22_usize {
            let expect: f64 = format!("{sig}e-{k}").parse().unwrap();
            assert_eq!(
                div_pow10_round(sig, k, false).to_bits(),
                expect.to_bits(),
                "{sig}e-{k}"
            );
            assert_eq!(
                div_pow10_round(sig, k, true).to_bits(),
                (-expect).to_bits(),
                "-{sig}e-{k}"
            );
        }
    }
    let mut state = 0x0d1e_2f3a_4b5c_6d7e_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut ambiguous = 0_usize;
    for (k, entry) in POW5_NEG.iter().enumerate().skip(1) {
        for _ in 0..1000 {
            let sig = next() | (1 << 53) | 1;
            let lz = sig.leading_zeros();
            let prod = u128::from(sig << lz) * u128::from(entry.hi);
            if ((prod >> 64) as u64) & 0x1ff == 0x1ff {
                ambiguous += 1;
            }
            let expect: f64 = format!("{sig}e-{k}").parse().unwrap();
            assert_eq!(
                div_pow10_round(sig, k, false).to_bits(),
                expect.to_bits(),
                "{sig}e-{k}"
            );
        }
    }
    assert!(ambiguous > 0, "no ambiguous high-word products sampled");
}

#[test]
fn digit_chunk_fast_path_matches_general_scanner() {
    let digits: String = (0..40)
        .map(|k| char::from(b'0' + u8::try_from(k % 10).unwrap()))
        .collect();
    let mut bytes = Vec::new();
    for len in 0..=32 {
        bytes.clear();
        bytes.extend_from_slice(&digits.as_bytes()[..len]);
        bytes.extend_from_slice(b"xpadding-past-sixteen-bytes");
        for &(start_acc, start_overflow, start_digits) in &[
            (0_u64, false, 0_usize),
            (12_345, false, 5),
            (u64::MAX / 10, false, 19),
            (u64::MAX, true, 20),
        ] {
            let mut fast_acc = start_acc;
            let mut fast_overflow = start_overflow;
            let mut fast_digits = start_digits;
            let fast_end = if let Some(end) = consume_digits_chunk(
                &bytes,
                0,
                &mut fast_acc,
                &mut fast_overflow,
                &mut fast_digits,
            ) {
                end
            } else {
                let (end, acc, overflow, digits) =
                    consume_digits(&bytes, 0, fast_acc, fast_overflow, fast_digits);
                fast_acc = acc;
                fast_overflow = overflow;
                fast_digits = digits;
                end
            };
            let (general_end, general_acc, general_overflow, general_digits) =
                consume_digits(&bytes, 0, start_acc, start_overflow, start_digits);
            assert_eq!(fast_end, general_end, "len {len}");
            assert_eq!(fast_overflow, general_overflow, "len {len}");
            assert_eq!(fast_acc, general_acc, "len {len}");
            assert_eq!(fast_digits, general_digits, "len {len}");
        }
    }
}

#[test]
fn swar_leading_digits_matches_naive() {
    for len in 1..=24_usize {
        let token: String = (0..len)
            .map(|k| char::from(b'0' + u8::try_from(k % 10).unwrap()))
            .collect();
        let (end, acc, overflow, digits) = consume_digits(token.as_bytes(), 0, 0, false, 0);
        assert_eq!(end, len);
        assert_eq!(digits, len);
        match token.parse::<u64>() {
            Ok(expect) => {
                assert!(!overflow, "len {len}");
                assert_eq!(acc, expect, "len {len}");
            },
            Err(_) => assert!(overflow, "len {len}"),
        }
    }
    // Agreement with the scalar leading_digits result at every lane.
    for b in 0_u8..=255 {
        let word = u64::from_le_bytes([b, b'0', b'1', b'2', b'3', b'4', b'5', b'6']);
        let (_, n) = leading_digits(word);
        let expect = if b.is_ascii_digit() {
            8
        } else {
            0
        };
        assert_eq!(n, expect, "byte {b:#04x}");
    }
    let word = u64::from_le_bytes(*b"7x123456");
    assert_eq!(leading_digits(word), (7, 1));
}

#[test]
fn digit_scanner_matches_naive_across_offsets_and_shapes() {
    fn naive(bytes: &[u8]) -> (usize, u64, bool) {
        let mut acc = 0_u64;
        let mut overflow = false;
        let mut digits = 0_usize;
        for &b in bytes {
            if !b.is_ascii_digit() {
                break;
            }
            digits += 1;
            if !overflow {
                match acc
                    .checked_mul(10)
                    .and_then(|a| a.checked_add(u64::from(b - b'0')))
                {
                    Some(a) => acc = a,
                    None => overflow = true,
                }
            }
        }
        (digits, acc, overflow)
    }

    let mut state = 0x51ed_270b_9379_99f5_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let non_digits = [b' ', b'.', b'e', b'+', b'-', b',', b']', b'x', 0x80, 0xff];
    let mut bytes = Vec::new();
    for _ in 0..4096 {
        let start = (next() % 16) as usize;
        let run = (next() % 80) as usize;
        bytes.clear();
        bytes.resize(start, b' ');
        for _ in 0..run {
            bytes.push(b'0' + u8::try_from(next() % 10).unwrap());
        }
        if !bytes.is_empty() && next() & 1 == 0 {
            let pos = usize::try_from(next() % u64::try_from(bytes.len()).unwrap()).unwrap();
            let which = usize::try_from(next() % u64::try_from(non_digits.len()).unwrap()).unwrap();
            bytes[pos] = non_digits[which];
        }
        bytes.extend_from_slice(b"xpadding-to-exceed-sixteen-bytes");
        let (expect_len, expect_acc, expect_overflow) = naive(&bytes[start..]);
        let expect_end = start + expect_len;
        let (end, acc, overflow, digits) = consume_digits(&bytes, start, 0, false, 0);
        assert_eq!(end, expect_end);
        assert_eq!(digits, expect_len);
        assert_eq!(overflow, expect_overflow);
        if !overflow {
            assert_eq!(acc, expect_acc);
        }
        let mut chunk_acc = 0_u64;
        let mut chunk_overflow = false;
        let mut chunk_digits = 0_usize;
        let chunk_end = consume_digits_chunk_or_general(
            &bytes,
            start,
            &mut chunk_acc,
            &mut chunk_overflow,
            &mut chunk_digits,
        );
        assert_eq!(chunk_end, expect_end);
        assert_eq!(chunk_digits, expect_len);
        assert_eq!(chunk_overflow, expect_overflow);
        if !chunk_overflow {
            assert_eq!(chunk_acc, expect_acc);
        }
    }
}

#[test]
fn decimal_fast_paths_and_tail_boundaries_match_std() {
    let tokens = [
        "0.123456789012345",
        "12.3456789012345",
        "99.123456789012345",
        "-12.3456789012345",
        "12.34567890123456",
        "123.4567890123456",
        "12.345678901234567",
        "12.3456789012345678",
        "0.000000000000000",
        "-0.000000000000000",
        "123456789",
        "1234567890",
        "123456789012345678",
    ];
    let padded = ",padding-after-the-number";
    for token in tokens {
        for context in [
            format!("{token}{padded}"),
            format!("[{token}]"),
            token.to_string(),
        ] {
            let bytes = context.as_bytes();
            let offset = usize::from(bytes[0] == b'[');
            let (num, end) = parse_prefix(bytes, offset).unwrap();
            assert_eq!(end, offset + token.len(), "{context:?}");
            if token.contains('.') {
                let expect: f64 = token.parse().unwrap();
                let Num::F64(got) = num else {
                    panic!("expected F64 for {token:?}");
                };
                assert_eq!(got.to_bits(), expect.to_bits(), "{token:?}");
            } else if let Ok(expect) = token.parse::<u64>() {
                assert_eq!(num, Num::U64(expect), "{token:?}");
            } else {
                let Num::F64(got) = num else {
                    panic!("expected F64 for {token:?}");
                };
                let expect: f64 = token.parse().unwrap();
                assert_eq!(got.to_bits(), expect.to_bits(), "{token:?}");
            }
        }
    }
    for bad in [
        "12.3456789012345x",
        "12.3456789012345e",
        "12.3456789012345e+",
        "12..3456789012345",
        "12a.3456789012345",
        "123456789x",
    ] {
        for context in [format!("{bad}{padded}"), format!("[{bad}]")] {
            let bytes = context.as_bytes();
            let offset = usize::from(bytes[0] == b'[');
            let error = parse_prefix(bytes, offset).unwrap_err();
            assert_eq!(error.kind(), &ErrorKind::InvalidNumber, "{context:?}");
            assert_eq!(error.offset(), offset, "{context:?}");
        }
    }
    let neg_zero = b"-0.000000000000000";
    let Num::F64(got) = parse_prefix(neg_zero, 0).unwrap().0 else {
        panic!("expected F64");
    };
    assert_eq!(got.to_bits(), (-0.0_f64).to_bits());
}

#[test]
#[allow(clippy::cast_precision_loss)] // integer tokens compare through their f64 rounding
#[allow(clippy::cast_possible_truncation)] // digit counts are 14 or 15
fn short_integer_and_fourteen_digit_fraction_paths_match_std() {
    let tokens = [
        "1",
        "-1",
        "1.5",
        "9.5",
        "3.141592653589793",
        "123.45678901234567",
        "999.99999999999999",
        "-123.45678901234567",
        "-0.12345678901234567",
        "0.00000000000012345",
        "12.34567890123456",
        "-99.98765432109876",
    ];
    for token in tokens {
        let bytes = token.as_bytes();
        let expect: f64 = token.parse().unwrap();
        match parse_prefix(bytes, 0).unwrap().0 {
            Num::U64(u) => assert_eq!(u as f64, expect, "{token}"),
            Num::I64(i) => assert_eq!(i as f64, expect, "{token}"),
            Num::F64(f) => assert_eq!(f.to_bits(), expect.to_bits(), "{token}"),
        }
        // Padded beyond the 20-byte short-integer bound takes the general path.
        let padded = format!("[{token},padding-after-the-number]");
        match parse_prefix(padded.as_bytes(), 1).unwrap().0 {
            Num::U64(u) => assert_eq!(u as f64, expect, "{token}"),
            Num::I64(i) => assert_eq!(i as f64, expect, "{token}"),
            Num::F64(f) => assert_eq!(f.to_bits(), expect.to_bits(), "{token}"),
        }
    }
    // Fourteen and fifteen digit fraction windows pack the expected operands.
    for (token, digits) in [("12.34567890123456", 14_u64), ("12.345678901234567", 15)] {
        let acc = token.replace('.', "").parse::<u64>().unwrap();
        let bytes = format!("[{token},padding-after-the-number]");
        let scanned = scan(bytes.as_bytes(), 1).unwrap();
        let NumberKind::Float { acc: got, meta } = scanned.kind else {
            panic!("expected Float for {token}");
        };
        let parts = FloatParts::decode(got, meta);
        assert_eq!(parts.acc, acc, "{token}");
        assert_eq!(parts.dec_exp, -(digits as i32));
    }
}

#[test]
#[allow(clippy::cast_precision_loss)] // integer tokens compare through their f64 rounding
fn long_integer_runs_continue_after_sixteen_digits() {
    for token in [
        "1234567890123456",
        "12345678901234567890",
        "18446744073709551615",
        "18446744073709551616",
        "999999999999999999999999999999",
    ] {
        let expect = token.parse::<f64>().unwrap();
        let value = parse_at(token.as_bytes(), 0).unwrap();
        match value {
            Value::U64(u) => assert_eq!(u as f64, expect, "{token}"),
            Value::F64(f) => assert_eq!(f.to_bits(), expect.to_bits(), "{token}"),
            other => panic!("{token} parsed as {other:?}"),
        }
        let padded = format!("[{token},padding-after-the-number]");
        let value = parse_at(padded.as_bytes(), 1).unwrap();
        match value {
            Value::U64(u) => assert_eq!(u as f64, expect, "{token}"),
            Value::F64(f) => assert_eq!(f.to_bits(), expect.to_bits(), "{token}"),
            other => panic!("{token} parsed as {other:?}"),
        }
    }
}
