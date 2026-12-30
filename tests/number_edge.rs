//! Number parser edge coverage: strict grammar and error offsets, integer
//! narrowing boundaries, correctly rounded floats, overflow rejection,
//! signed-zero semantics, and deterministic rounding sweeps against
//! `str::parse::<f64>()` and `serde_json`.

use solitary_json::{ErrorKind, Value, from_str};

fn expect_u64(token: &str, expected: u64) {
    match from_str(token).unwrap_or_else(|e| panic!("{token}: {e:?}")) {
        Value::U64(got) => assert_eq!(got, expected, "{token}"),
        other => panic!("{token}: expected U64({expected}), got {other:?}"),
    }
}

fn expect_i64(token: &str, expected: i64) {
    match from_str(token).unwrap_or_else(|e| panic!("{token}: {e:?}")) {
        Value::I64(got) => assert_eq!(got, expected, "{token}"),
        other => panic!("{token}: expected I64({expected}), got {other:?}"),
    }
}

fn expect_f64_bits(token: &str, expected: u64) {
    match from_str(token).unwrap_or_else(|e| panic!("{token}: {e:?}")) {
        Value::F64(got) => assert_eq!(got.to_bits(), expected, "{token}"),
        other => panic!("{token}: expected F64({expected:#x}), got {other:?}"),
    }
}

fn invalid_at(token: &str, offset: usize) {
    let err = from_str(token).unwrap_err();
    assert!(
        matches!(err.kind(), ErrorKind::InvalidNumber),
        "{token}: expected InvalidNumber, got {:?}",
        err.kind()
    );
    assert_eq!(err.offset(), offset, "{token}");
}

#[test]
fn strict_grammar_and_literal_start_offsets() {
    for bad in [
        "-",
        "+",
        "+1",
        ".5",
        "5.",
        "01",
        "-01",
        "00",
        "0x10",
        "-0x10",
        "1.e3",
        "1e",
        "1e+",
        "1e-",
        "--1",
        "1.2.3",
        "1a",
        "123abc",
        "1_000",
        "-Infinity",
        "1e2x",
        "0x",
        "1+2",
    ] {
        invalid_at(bad, 0);
    }
    for bad in ["NaN", "Infinity"] {
        let err = from_str(bad).unwrap_err();
        assert!(matches!(err.kind(), ErrorKind::Syntax(_)), "{bad}: {err:?}");
        assert_eq!(err.offset(), 0, "{bad}");
    }
    invalid_at("[1, 01]", 4);
    invalid_at("{\"a\": 1.}", 6);
    invalid_at("[ 1e+, 2]", 2);
    invalid_at("[0x10]", 1);
    invalid_at("[true, -0.]", 7);

    let v = from_str("[1,-2.5e3,0,true]").unwrap();
    assert_eq!(v[0], Value::U64(1));
    assert_eq!(v[1].as_f64().unwrap().to_bits(), (-2500.0_f64).to_bits());
    assert_eq!(v[2], Value::U64(0));
    assert_eq!(v[3], Value::Bool(true));
}

#[test]
fn integer_narrowing_boundaries() {
    expect_u64("0", 0);
    expect_i64("-0", 0);
    expect_u64("1", 1);
    expect_i64("-1", -1);
    expect_u64("9999999999999999999", 9_999_999_999_999_999_999);
    expect_u64("10000000000000000000", 10_000_000_000_000_000_000);
    expect_u64("18446744073709551615", u64::MAX);
    expect_u64("9223372036854775807", i64::MAX as u64);
    expect_i64("-9223372036854775808", i64::MIN);

    for token in [
        "18446744073709551616",
        "-9223372036854775809",
        "99999999999999999999",
        "-99999999999999999999",
    ] {
        let expect = token.parse::<f64>().unwrap().to_bits();
        expect_f64_bits(token, expect);
    }

    // `serde_json` agrees on integer classification outside `-0`.
    for token in [
        "0",
        "1",
        "-1",
        "10000000000000000000",
        "18446744073709551615",
        "18446744073709551616",
        "-9223372036854775808",
        "-9223372036854775809",
    ] {
        let sj: serde_json::Value = serde_json::from_str(token).unwrap();
        match from_str(token).unwrap() {
            Value::U64(u) => assert_eq!(sj.as_u64(), Some(u), "{token}"),
            Value::I64(i) => assert_eq!(sj.as_i64(), Some(i), "{token}"),
            Value::F64(f) => {
                assert_eq!(sj.as_f64().unwrap().to_bits(), f.to_bits(), "{token}");
            },
            other => panic!("{token}: unexpected {other:?}"),
        }
    }
}

#[test]
fn float_rounding_and_overflow() {
    for token in [
        "0.1",
        "-0.1",
        "1e23",
        "1e-23",
        "9007199254740993.0",
        "9007199254740993e0",
        "9007199254740993.5e0",
        "9007199254740995e0",
        "-9007199254740995e0",
        "0.9999999999999999",
        "1.7976931348623157e308",
        "2.2250738585072014e-308",
        "5e-324",
        "-5e-324",
        "1e-324",
        "3.141592653589793238462643383279",
        "0.0000000000000000009007199254740993",
        "9999999999999999999e22",
        "9999999999999999999e-22",
        "123456789012345678901234567890.123456e-20",
    ] {
        let expect = token.parse::<f64>().unwrap().to_bits();
        expect_f64_bits(token, expect);
        let sj: serde_json::Value = serde_json::from_str(token).unwrap();
        assert_eq!(sj.as_f64().unwrap().to_bits(), expect, "serde_json {token}");
    }

    for token in [
        "1e309",
        "-1e309",
        "1.7976931348623159e308",
        "-1.7976931348623159e308",
        "1e99999999999999999999",
        "1e99999999999999999999.0",
    ] {
        invalid_at(token, 0);
        assert!(serde_json::from_str::<serde_json::Value>(token).is_err());
    }
    invalid_at("[0, 1e309]", 4);
}

#[test]
fn signed_zero_and_subnormal_boundaries() {
    expect_i64("-0", 0);
    match from_str("0e0").unwrap() {
        Value::F64(f) => assert_eq!(f.to_bits(), 0.0_f64.to_bits()),
        other => panic!("0e0: {other:?}"),
    }
    for token in [
        "-0.0",
        "-0e0",
        "-0.000e-9",
        "-1e-324",
        "-1e-99999999999999999999",
    ] {
        expect_f64_bits(token, (-0.0_f64).to_bits());
    }
    expect_f64_bits("0.0", 0.0_f64.to_bits());
    expect_f64_bits("5e-324", 1);
    expect_f64_bits("-5e-324", 1 | (1 << 63));
    expect_f64_bits("1e-324", 0);
    expect_f64_bits(
        "2.2250738585072014e-308",
        "2.2250738585072014e-308".parse::<f64>().unwrap().to_bits(),
    );
    for token in ["-0.0", "5e-324", "-5e-324"] {
        let sj: serde_json::Value = serde_json::from_str(token).unwrap();
        assert_eq!(
            sj.as_f64().unwrap().to_bits(),
            token.parse::<f64>().unwrap().to_bits(),
            "serde_json {token}"
        );
    }
}

#[test]
fn div_pow10_round_sweep_matches_std_and_serde() {
    // Covers the `significant > 2^53` negative-exponent quotient path for
    // every accepted exponent and significand width, including both the
    // positive and negative `shift` branches.
    let mut sigs = vec![
        (1_u64 << 53) + 1,
        (1_u64 << 53) + 3,
        (1_u64 << 54) - 1,
        1 << 54,
        (1 << 54) + 1,
        10_000_000_000_000_000,
        99_999_999_999_999_999,
        100_000_000_000_000_000,
        999_999_999_999_999_999,
        1_000_000_000_000_000_000,
        (1 << 62) - 1,
        1 << 62,
        (1 << 63) - 1,
        1 << 63,
        (1 << 63) + 1,
        9_999_999_999_999_999_999,
        u64::MAX - 1,
        u64::MAX,
    ];
    let mut state = 0x243f_6a88_85a3_08d3_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..24 {
        sigs.push(next() | (1 << 53));
    }
    for &sig in &sigs {
        for k in 1..=22_u32 {
            let token = format!("{sig}e-{k}");
            let expect = token.parse::<f64>().unwrap().to_bits();
            expect_f64_bits(&token, expect);
            let sj: serde_json::Value = serde_json::from_str(&token).unwrap();
            assert_eq!(sj.as_f64().unwrap().to_bits(), expect, "serde_json {token}");
            let neg = format!("-{token}");
            let neg_expect = neg.parse::<f64>().unwrap().to_bits();
            expect_f64_bits(&neg, neg_expect);
        }
    }
}

#[test]
fn div_pow10_rounds_exact_ties_half_to_even() {
    // `sig = 5^k * m` with a 54-bit odd `m` gives the exact tie `m / 2^k`.
    // The 53-bit `q` quotient path must round half to even, including when
    // the mantissa carries into the next power of two.
    expect_f64_bits(
        "45035996273704965e-1",
        4_503_599_627_370_496.0_f64.to_bits(),
    );
    expect_f64_bits(
        "90071992547409915e-1",
        9_007_199_254_740_992.0_f64.to_bits(),
    );

    let mut odd_m = Vec::new();
    for delta in [1_u64, 3, 5, 7, 0xffff, 0x1_0001] {
        odd_m.push((1_u64 << 53) + delta);
        odd_m.push((1_u64 << 54) - delta);
    }
    let mut state = 0x6a09_e667_f3bc_c909_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..64 {
        odd_m.push((next() | (1 << 53) | 1) & ((1_u64 << 54) - 1));
    }
    odd_m.sort_unstable();
    odd_m.dedup();

    let mut pow5 = 1_u64;
    for k in 1..=4_u32 {
        pow5 *= 5;
        for &m in &odd_m {
            let tied = pow5 * m;
            for delta in [-1_i64, 0, 1] {
                let sig = tied.wrapping_add_signed(delta);
                let token = format!("{sig}e-{k}");
                let expect = token.parse::<f64>().unwrap().to_bits();
                expect_f64_bits(&token, expect);
                let neg = format!("-{token}");
                expect_f64_bits(&neg, neg.parse::<f64>().unwrap().to_bits());
                if delta == 0 {
                    let sj: serde_json::Value = serde_json::from_str(&token).unwrap();
                    assert_eq!(sj.as_f64().unwrap().to_bits(), expect, "serde_json {token}");
                }
            }
        }
    }
}

#[test]
fn deterministic_float_sweep_matches_std_and_serde() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for i in 0..3000_u32 {
        let neg = next() & 1 == 1;
        let int_len = 1 + (next() % 18) as usize;
        let frac_len = (next() % 19) as usize;
        let mut has_exp = next() & 1 == 1;
        if frac_len == 0 && !has_exp {
            has_exp = true;
        }
        let exp = (next() % 51) as i32 - 25;
        let mut token = String::with_capacity(48);
        if neg {
            token.push('-');
        }
        let first = u8::try_from(1 + next() % 9).unwrap();
        token.push(char::from(b'0' + first));
        for _ in 1..int_len {
            token.push(char::from(b'0' + u8::try_from(next() % 10).unwrap()));
        }
        if frac_len > 0 {
            token.push('.');
            for _ in 0..frac_len {
                token.push(char::from(b'0' + u8::try_from(next() % 10).unwrap()));
            }
        }
        if has_exp {
            token.push('e');
            token.push_str(&exp.to_string());
        }
        let std_bits = token.parse::<f64>().unwrap().to_bits();
        if (std_bits >> 52) & 0x7ff == 0x7ff {
            // Float overflow is rejected by both parsers, at the literal start.
            invalid_at(&token, 0);
            assert!(
                serde_json::from_str::<serde_json::Value>(&token).is_err(),
                "iteration {i}: serde_json accepted {token}"
            );
        } else {
            expect_f64_bits(&token, std_bits);
            if i % 7 == 0 {
                let sj: serde_json::Value = serde_json::from_str(&token).unwrap();
                assert_eq!(
                    sj.as_f64().unwrap().to_bits(),
                    std_bits,
                    "serde_json {token}"
                );
            }
        }
    }
}

#[test]
fn long_digit_runs_and_chunk_boundaries() {
    for len in [
        1_usize, 2, 3, 7, 8, 9, 15, 16, 17, 18, 19, 20, 21, 33, 64, 200,
    ] {
        let mut digits = String::with_capacity(len);
        let mut state = 0x0123_4567_89ab_cdef_u64 ^ len as u64;
        for _ in 0..len {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            digits.push(char::from(b'0' + u8::try_from((state >> 33) % 10).unwrap()));
        }
        if digits.starts_with('0') {
            digits.replace_range(0..1, "1");
        }
        let token = format!("{digits}e0");
        let std_bits = token.parse::<f64>().unwrap().to_bits();
        expect_f64_bits(&token, std_bits);
        if len > 1 {
            let frac_at = format!("{}.{}", &digits[..1], &digits[1..]);
            let std_bits = frac_at.parse::<f64>().unwrap().to_bits();
            expect_f64_bits(&frac_at, std_bits);
        }
    }
    // Array padding shifts where each token starts relative to 16-byte chunks.
    for pad in 0..=34_usize {
        let spaces = " ".repeat(pad);
        let src = format!("[{spaces}-65.613616999999977,{spaces}43.420273000000009]");
        let v = from_str(&src).unwrap();
        assert_eq!(
            v[0].as_f64().unwrap().to_bits(),
            "-65.613616999999977".parse::<f64>().unwrap().to_bits(),
            "pad {pad}"
        );
        assert_eq!(
            v[1].as_f64().unwrap().to_bits(),
            "43.420273000000009".parse::<f64>().unwrap().to_bits(),
            "pad {pad}"
        );
    }
}

#[test]
fn number_dispatch_after_empty_containers_and_zero_sign_exponents() {
    expect_f64_bits("-0e99999999999999999999", (-0.0_f64).to_bits());
    expect_f64_bits("-0.0e-99999999999999999999", (-0.0_f64).to_bits());

    let v = from_str("[{},18446744073709551615,-9223372036854775808,-0e0]").unwrap();
    assert_eq!(v[0].as_object().unwrap().len(), 0);
    assert_eq!(v[1], Value::U64(u64::MAX));
    assert_eq!(v[2], Value::I64(i64::MIN));
    assert!(matches!(v[3], Value::F64(f) if f.to_bits() == (-0.0_f64).to_bits()));

    invalid_at("[{},1e2x]", 4);
    invalid_at("{\"a\":{},\"b\":01}", 12);
}

#[test]
fn decimal_fast_window_and_cold_fallback_sweep() {
    // The 16-byte fast fraction window needs at least 16 bytes after the dot,
    // so each generated token is checked as a lone root (cold fallback) and
    // inside a padded array whose trailing bytes can reach the window.
    let mut state = 0x8f3a_1c2d_4e5f_6071_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for i in 0..1200_u32 {
        let neg = next() & 1 == 1;
        let int_len = 1 + (next() % 3) as usize;
        let frac_len = 1 + (next() % 16) as usize;
        let has_exp = next() & 1 == 1;
        let exp = (next() % 51) as i32 - 25;
        let mut token = String::with_capacity(32);
        if neg {
            token.push('-');
        }
        token.push(char::from(b'0' + u8::try_from(1 + next() % 9).unwrap()));
        for _ in 1..int_len {
            token.push(char::from(b'0' + u8::try_from(next() % 10).unwrap()));
        }
        token.push('.');
        for _ in 0..frac_len {
            token.push(char::from(b'0' + u8::try_from(next() % 10).unwrap()));
        }
        if has_exp {
            token.push('e');
            token.push_str(&exp.to_string());
        }

        let std_bits = token.parse::<f64>().unwrap().to_bits();
        let overflow = (std_bits >> 52) & 0x7ff == 0x7ff;
        // Root parse exercises the cold fallback (no trailing window).
        if overflow {
            invalid_at(&token, 0);
        } else {
            expect_f64_bits(&token, std_bits);
        }
        // Padded array element varies the trailing bytes after the fraction.
        let pad = i as usize % 9;
        let spaces = " ".repeat(pad);
        let doc = format!("[{spaces}{token}{spaces},1e0]");
        let root = from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e:?}"));
        if overflow {
            assert!(from_str(&doc).is_err(), "{doc}");
        } else {
            match &root[0] {
                Value::F64(got) => assert_eq!(got.to_bits(), std_bits, "{doc}"),
                other => panic!("{doc}: expected F64, got {other:?}"),
            }
        }
        if i % 17 == 0 && !overflow {
            let sj: serde_json::Value = serde_json::from_str(&token).unwrap();
            assert_eq!(
                sj.as_f64().unwrap().to_bits(),
                std_bits,
                "serde_json {token}"
            );
        }
    }
    // Slow-path shapes after a fraction and integer: exponents and invalid
    // trailing token bytes report the literal start.
    for token in [
        "1.5e2",
        "-1.5e-2",
        "12345678901234567890.5",
        "1.1234567890123456",
        "0.0000000000000001e1",
    ] {
        let expect = token.parse::<f64>().unwrap().to_bits();
        expect_f64_bits(token, expect);
        let doc = format!("[{token},0,0,0,0,0,0]");
        match &from_str(&doc).unwrap()[0] {
            Value::F64(got) => assert_eq!(got.to_bits(), expect, "{token}"),
            other => panic!("{token}: {other:?}"),
        }
    }
    invalid_at("[1.5e2x, 0]", 1);
    invalid_at("[12345678901234567890.5x, 0]", 1);
}

#[test]
fn digit_run_wide_integer_and_boundary_parity() {
    expect_u64("99999999", 99_999_999);
    expect_u64("100000000", 100_000_000);
    expect_u64("9999999999999999", 9_999_999_999_999_999);
    expect_u64("10000000000000000", 10_000_000_000_000_000);
    expect_u64("12345678901234567", 12_345_678_901_234_567);
    expect_u64("9999999999999999999", 9_999_999_999_999_999_999);
    expect_u64("10000000000000000000", 10_000_000_000_000_000_000);

    expect_i64("-9223372036854775808", i64::MIN);
    for token in [
        "-9223372036854775809",
        "18446744073709551616",
        "99999999999999999999",
        "-100000000000000000000",
        "170141183460469231731687303715884105728",
        "-170141183460469231731687303715884105729",
        "340282366920938463463374607431768211456",
    ] {
        let expect = token.parse::<f64>().unwrap().to_bits();
        expect_f64_bits(token, expect);
        let padded = format!("[0, {token}, 0.0]");
        match &from_str(&padded).unwrap()[1] {
            Value::F64(got) => assert_eq!(got.to_bits(), expect, "{padded}"),
            other => panic!("{padded}: expected F64, got {other:?}"),
        }
    }

    // Token boundaries after integer and fraction digit runs report at the
    // literal start in both flat and padded documents.
    for bad in [
        "99999999x",
        "100000000x",
        "1234567890123456x",
        "12345678901234567x",
        "18446744073709551615x",
    ] {
        invalid_at(bad, 0);
        invalid_at(&format!("[0, {bad}]"), 4);
    }
    for len in [1_usize, 7, 8, 9, 15, 16, 17, 31, 32, 33] {
        let mut digits = String::with_capacity(len + 2);
        digits.push('1');
        for i in 1..len {
            digits.push(char::from(b'0' + u8::try_from((i * 3) % 10).unwrap()));
        }
        let token = format!("{digits}.5");
        let expect = token.parse::<f64>().unwrap().to_bits();
        expect_f64_bits(&token, expect);
        let doc = format!("[{token},0,0,0,0,0,0,0,0,0]");
        match &from_str(&doc).unwrap()[0] {
            Value::F64(got) => assert_eq!(got.to_bits(), expect, "{doc}"),
            other => panic!("{doc}: expected F64, got {other:?}"),
        }
    }
}
