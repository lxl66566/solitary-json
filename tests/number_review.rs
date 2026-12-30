//! Extended decimal number parser coverage: fast fraction window parity,
//! reciprocal scaling boundaries, strict grammar errors with long trailing
//! input, integer narrowing, overflow/underflow, and deterministic
//! differential sweeps against `str::parse::<f64>()` and `serde_json`.

use solitary_json::{ErrorKind, Value, from_str};

fn std_bits(token: &str) -> u64 {
    token.parse::<f64>().unwrap().to_bits()
}

fn is_inf_bits(bits: u64) -> bool {
    (bits >> 52) & 0x7ff == 0x7ff
}

fn expect_f64_bits(token: &str, expected: u64) {
    match from_str(token).unwrap_or_else(|e| panic!("{token}: {e:?}")) {
        Value::F64(got) => assert_eq!(got.to_bits(), expected, "{token}"),
        other => panic!("{token}: expected F64({expected:#x}), got {other:?}"),
    }
}

fn expect_invalid_at(doc: &str, offset: usize) {
    let err = from_str(doc).unwrap_err();
    assert!(
        matches!(err.kind(), ErrorKind::InvalidNumber),
        "{doc}: expected InvalidNumber, got {:?}",
        err.kind()
    );
    assert_eq!(err.offset(), offset, "{doc}");
}

/// Document whose tail supplies at least 16 bytes after any short fraction,
/// forcing the 16-byte fast fraction window.
fn long_tail_array(token: &str) -> String {
    format!("[{token},0,0,0,0,0,0,0,0,0,0,0]")
}

fn check_float_token(token: &str, expect_padded: bool) {
    let bits = std_bits(token);
    if is_inf_bits(bits) {
        expect_invalid_at(token, 0);
        if expect_padded {
            let doc = long_tail_array(token);
            expect_invalid_at(&doc, 1);
        }
        return;
    }
    expect_f64_bits(token, bits);
    if expect_padded {
        let doc = long_tail_array(token);
        let value = from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e:?}"));
        match &value[0] {
            Value::F64(got) => assert_eq!(got.to_bits(), bits, "{doc}"),
            other => panic!("{doc}: expected F64, got {other:?}"),
        }
    }
}

fn check_serde_float(token: &str) {
    let bits = std_bits(token);
    if is_inf_bits(bits) {
        assert!(
            serde_json::from_str::<serde_json::Value>(token).is_err(),
            "serde_json accepted overflow {token}"
        );
    } else {
        let sj: serde_json::Value = serde_json::from_str(token).unwrap();
        assert_eq!(sj.as_f64().unwrap().to_bits(), bits, "serde_json {token}");
    }
}

#[test]
fn short_fraction_window_all_integer_parts() {
    let mut state = 0x510e_527f_ade6_82d1_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for int_part in 0..=999_u32 {
        let int_str = int_part.to_string();
        for frac_len in 1..=18_usize {
            for neg in [false, true] {
                let mut token = String::with_capacity(32);
                if neg {
                    token.push('-');
                }
                token.push_str(&int_str);
                token.push('.');
                for _ in 0..frac_len {
                    token.push(char::from(b'0' + u8::try_from(next() % 10).unwrap()));
                }
                if next() % 4 == 0 {
                    let exp = (next() % 61).cast_signed() - 30;
                    token.push(if next() & 1 == 0 {
                        'e'
                    } else {
                        'E'
                    });
                    if exp >= 0 && next() & 1 == 0 {
                        token.push('+');
                    }
                    token.push_str(&exp.to_string());
                }
                check_float_token(&token, true);
            }
        }
    }
}

#[test]
fn exhaustive_short_fraction_digit_patterns() {
    for &int_part in &[0_u32, 1, 9, 10, 99, 100, 123, 999] {
        let int_str = int_part.to_string();
        for frac_len in 1..=3_usize {
            let count = 10_usize.pow(u32::try_from(frac_len).unwrap());
            for frac_value in 0..count {
                let frac = format!("{frac_value:0frac_len$}");
                for neg in [false, true] {
                    let sign = if neg {
                        "-"
                    } else {
                        ""
                    };
                    let token = format!("{sign}{int_str}.{frac}");
                    check_float_token(&token, true);
                }
            }
        }
    }
}

#[test]
fn exhaustive_small_significands_and_exponents() {
    for sig in 0..=1000_u64 {
        for exp in -30..=30_i32 {
            let token = format!("{sig}e{exp}");
            check_float_token(&token, sig % 53 == 0);
            let neg = format!("-{token}");
            check_float_token(&neg, sig % 53 == 0);
            if sig % 53 == 0 {
                check_serde_float(&token);
                check_serde_float(&neg);
            }
        }
    }
}

#[test]
fn fast_window_grammar_errors_and_token_boundaries() {
    let bad = [
        "1.", "1.e2", "1..2", "1.2.3", "1.2e", "1.2e+", "1.2e-", "1.2e2x", "1.2x", "01.2", "00.1",
        "-.1", "-1.", "1.2_3", "1.2+3", "1.2E", "1.2e++3", "1.2e--3", "1.2e+-3", "0x1.2", "1.2\\",
        "1.2!", "1.2~", "1.2/",
    ];
    for token in bad {
        expect_invalid_at(token, 0);
        expect_invalid_at(&long_tail_array(token), 1);
    }
    // A structurally terminated number stays valid in the fast window.
    for (token, expected) in [
        ("1.5", std_bits("1.5")),
        ("-1.5e2", std_bits("-1.5e2")),
        ("0.000000000000001", std_bits("0.000000000000001")),
        ("999.999999999999999", std_bits("999.999999999999999")),
    ] {
        expect_f64_bits(token, expected);
        let doc = format!("[ {token} , 0,0,0,0,0,0,0,0,0,0,0 ]");
        match &from_str(&doc).unwrap()[0] {
            Value::F64(got) => assert_eq!(got.to_bits(), expected, "{doc}"),
            other => panic!("{doc}: expected F64, got {other:?}"),
        }
    }
    // Whitespace and structural bytes terminate the literal without error.
    for tail in ["", " ", "\t", "\n", "\r"] {
        expect_f64_bits(&format!("1.5{tail}"), std_bits("1.5"));
    }
}

#[test]
fn boundaries_subnormals_overflow_and_signed_zero() {
    for token in [
        "5e-324",
        "-5e-324",
        "1e-324",
        "-1e-324",
        "2.4703282292062327e-324",
        "2.4703282292062328e-324",
        "-2.4703282292062328e-324",
        "4.9406564584124654e-324",
        "7.410984687618698e-324",
        "2.225073858507201e-308",
        "2.2250738585072012e-308",
        "2.2250738585072014e-308",
        "1.7976931348623157e308",
        "1.7976931348623158e308",
        "-1.7976931348623158e308",
    ] {
        check_float_token(token, true);
        check_serde_float(token);
    }
    for token in [
        "1.7976931348623159e308",
        "-1.7976931348623159e308",
        "2e308",
        "-2e308",
        "1e309",
        "-1e309",
        "999.999999999999999e308",
        "-999.999999999999999e308",
        "1.5e309",
        "-1.5e309",
        "-9.007199254740993e309",
    ] {
        expect_invalid_at(token, 0);
        expect_invalid_at(&long_tail_array(token), 1);
        check_serde_float(token);
    }
    for token in [
        "0.0",
        "0e0",
        "0e400",
        "0.0e-400",
        "1e-400",
        "9.007199254740993e-400",
    ] {
        let expect = 0.0_f64.to_bits();
        expect_f64_bits(token, expect);
        check_serde_float(token);
    }
    for token in [
        "-0.0",
        "-0e0",
        "-0e400",
        "-0.0e400",
        "-0.0e-400",
        "-1e-324",
        "-1e-400",
        "-1.5e-400",
        "-0e99999999999999999999",
        "-0.0e-99999999999999999999",
        "-1.5e-99999999999999999999",
    ] {
        let expect = (-0.0_f64).to_bits();
        expect_f64_bits(token, expect);
        let doc = long_tail_array(token);
        match &from_str(&doc).unwrap()[0] {
            Value::F64(got) => assert_eq!(got.to_bits(), expect, "{doc}"),
            other => panic!("{doc}: expected F64, got {other:?}"),
        }
        check_serde_float(token);
    }
}

#[test]
fn reciprocal_ties_scaled_and_near_ties() {
    let mut tokens = Vec::new();
    for k in 1..=4_u32 {
        let pow5 = 5_u64.pow(k);
        for &m in &[
            (1_u64 << 53) + 1,
            (1_u64 << 53) + 3,
            (1_u64 << 54) - 3,
            (1_u64 << 54) - 1,
        ] {
            for shift in 0..=8_u32 {
                let Some(scale) = pow5.checked_mul(1_u64 << shift) else {
                    break;
                };
                let Some(sig) = m.checked_mul(scale) else {
                    break;
                };
                for delta in [-1_i64, 0, 1] {
                    let candidate = i128::from(sig) + i128::from(delta);
                    if candidate > i128::from(1_u64 << 53) && candidate <= i128::from(u64::MAX) {
                        tokens.push(format!("{candidate}e-{k}"));
                    }
                }
            }
        }
    }
    assert!(tokens.len() > 200);
    for (i, token) in tokens.iter().enumerate() {
        check_float_token(token, i % 7 == 0);
        let negative = format!("-{token}");
        check_float_token(&negative, i % 11 == 0);
        if i % 19 == 0 {
            let sj: serde_json::Value = serde_json::from_str(token).unwrap();
            assert_eq!(
                sj.as_f64().unwrap().to_bits(),
                std_bits(token),
                "serde_json {token}"
            );
        }
    }
    // Fast-window tokens whose 16..=18 digit accumulator exceeds 2^53 and
    // therefore reaches the reciprocal quotient path.
    for token in [
        "9.007199254740993",
        "99.999999999999999",
        "900.7199254740993",
        "999.999999999999999",
        "-9.007199254740993",
        "-999.999999999999999",
    ] {
        check_float_token(token, true);
        let doc = long_tail_array(token);
        let bits = match &from_str(&doc).unwrap()[0] {
            Value::F64(got) => got.to_bits(),
            other => panic!("{doc}: {other:?}"),
        };
        assert_eq!(bits, std_bits(token), "{doc}");
    }
}

#[test]
fn long_significands_and_digit_runs() {
    let mut long_finite = String::from("1.");
    for _ in 0..40 {
        long_finite.push_str("2345678901");
    }
    long_finite.push_str("e308");
    check_float_token(&long_finite, true);

    let zero_fraction = format!("0.{}", "0".repeat(1000));
    check_float_token(&zero_fraction, true);
    let neg_zero_fraction = format!("-0.{}", "0".repeat(1000));
    check_float_token(&neg_zero_fraction, true);

    let shifted = format!("0.{}123e403", "0".repeat(400));
    check_float_token(&shifted, true);

    let huge_integer = "9".repeat(400);
    expect_invalid_at(&huge_integer, 0);
    expect_invalid_at(&long_tail_array(&huge_integer), 1);
}

#[test]
fn random_wide_significands_and_exponents() {
    let mut state = 0xa076_1d64_78bd_642f_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for i in 0..3000_u32 {
        let neg = next() & 1 == 1;
        let int_len = 1 + usize::try_from(next() % 45).unwrap();
        let frac_len = usize::try_from(next() % 46).unwrap();
        let has_exp = if frac_len == 0 {
            next() & 1 == 1
        } else {
            next() & 3 != 0
        };
        let mut token = String::with_capacity(120);
        if neg {
            token.push('-');
        }
        let first = if int_len == 1 {
            u8::try_from(next() % 10).unwrap()
        } else {
            u8::try_from(1 + next() % 9).unwrap()
        };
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
            token.push(if next() & 1 == 0 {
                'e'
            } else {
                'E'
            });
            match next() % 5 {
                0..=2 => {
                    let exp = (next() % 81).cast_signed() - 40;
                    if exp >= 0 && next() & 1 == 0 {
                        token.push('+');
                    }
                    token.push_str(&exp.to_string());
                },
                3 => {
                    let exp = i64::try_from(next() % 1001).unwrap() - 500;
                    if exp >= 0 && next() & 1 == 0 {
                        token.push('+');
                    }
                    token.push_str(&exp.to_string());
                },
                _ => {
                    match next() % 3 {
                        0 => token.push('-'),
                        1 => token.push('+'),
                        _ => {},
                    }
                    let exp_len = 1 + usize::try_from(next() % 25).unwrap();
                    for _ in 0..exp_len {
                        token.push(char::from(b'0' + u8::try_from(next() % 10).unwrap()));
                    }
                },
            }
        }

        let bits = std_bits(&token);
        let overflow = is_inf_bits(bits);
        let float_syntax = token.contains('.') || token.contains('e') || token.contains('E');
        if overflow {
            expect_invalid_at(&token, 0);
            expect_invalid_at(&long_tail_array(&token), 1);
            if float_syntax && i % 23 == 0 {
                assert!(serde_json::from_str::<serde_json::Value>(&token).is_err());
            }
            continue;
        }
        let expected = if float_syntax {
            Value::F64(f64::from_bits(bits))
        } else {
            let (negative, magnitude) = match token.strip_prefix('-') {
                Some(rest) => (true, rest),
                None => (false, token.as_str()),
            };
            match magnitude.parse::<u64>() {
                Ok(value) if !negative => Value::U64(value),
                Ok(value) if value <= (i64::MAX as u64) + 1 =>
                {
                    #[allow(clippy::cast_possible_wrap)]
                    Value::I64((value as i64).wrapping_neg())
                },
                _ => Value::F64(f64::from_bits(bits)),
            }
        };
        let parsed = from_str(&token).unwrap_or_else(|e| panic!("{token}: {e:?}"));
        match (&parsed, &expected) {
            (Value::F64(got), Value::F64(expect)) => {
                assert_eq!(got.to_bits(), expect.to_bits(), "{token}");
            },
            _ => assert_eq!(&parsed, &expected, "{token}"),
        }
        let doc = long_tail_array(&token);
        let padded = from_str(&doc).unwrap_or_else(|e| panic!("{doc}: {e:?}"));
        match (&padded[0], &expected) {
            (Value::F64(got), Value::F64(expect)) => {
                assert_eq!(got.to_bits(), expect.to_bits(), "{doc}");
            },
            _ => assert_eq!(&padded[0], &expected, "{doc}"),
        }
        if float_syntax && i % 29 == 0 && token.len() <= 40 {
            let sj: serde_json::Value = serde_json::from_str(&token).unwrap();
            assert_eq!(sj.as_f64().unwrap().to_bits(), bits, "serde_json {token}");
        }
    }
}

#[test]
fn fast_window_remaining_length_boundary() {
    let frac_digits = "123456789012345";
    for frac_len in 1..=15_usize {
        let token = format!("7.{}", &frac_digits[..frac_len]);
        let bits = std_bits(&token);
        expect_f64_bits(&token, bits);
        let padded16 = format!("{token}{}", " ".repeat(16 - frac_len));
        assert_eq!(padded16.len() - 2, 16);
        expect_f64_bits(&padded16, bits);
        let padded15 = format!("{token}{}", " ".repeat(15 - frac_len));
        assert_eq!(padded15.len() - 2, 15);
        expect_f64_bits(&padded15, bits);
    }
    for frac_len in 1..=14_usize {
        let token = format!(
            "7.{}x{}",
            &frac_digits[..frac_len],
            " ".repeat(16 - frac_len - 1)
        );
        expect_invalid_at(&token, 0);
        expect_invalid_at(&long_tail_array(&token), 1);
    }
}

#[test]
fn long_fallback_malformed_tokens() {
    for token in [
        format!("1.{}x", "1234567890123456"),
        format!("1.{}e", "12345678901234567890"),
        "-123456789012345678901234567890.5x".to_string(),
        format!("{}e", "9".repeat(400)),
        format!("-{}.5e+", "9".repeat(400)),
    ] {
        expect_invalid_at(&token, 0);
        expect_invalid_at(&long_tail_array(&token), 1);
    }
}

#[test]
fn random_reciprocal_quotient_tokens() {
    let mut state = 0x3c6e_f372_fe94_f82b_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for i in 0..2000_u32 {
        let sig = next() | (1_u64 << 53) | 1;
        let k = 1 + next() % 22;
        let sign = if next() & 1 == 1 {
            "-"
        } else {
            ""
        };
        let token = format!("{sign}{sig}e-{k}");
        check_float_token(&token, i % 23 == 0);
        if i % 41 == 0 {
            let sj: serde_json::Value = serde_json::from_str(&token).unwrap();
            assert_eq!(
                sj.as_f64().unwrap().to_bits(),
                std_bits(&token),
                "serde_json {token}"
            );
        }
    }
}
