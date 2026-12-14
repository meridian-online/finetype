//! Native Rust formatters for DuckDB numeric vector values.
//!
//! Numeric leaves (`TINYINT`..`UBIGINT`, `HUGEINT`/`UHUGEINT`, `FLOAT`,
//! `DOUBLE`, `DECIMAL(w, s)`, `BIGNUM`) are read directly from DuckDB's typed
//! vectors and formatted here to match DuckDB's `::VARCHAR` representation on
//! finite values:
//!
//! - `DECIMAL(w, s)` preserves trailing scale zeros (`5.00`, `-0.05`, `0.00`).
//! - Whole-valued finite `FLOAT`/`DOUBLE` preserves `.0` (`100.0`, `0.0`,
//!   `-0.0`), and scientific magnitudes match DuckDB's `e+XX`/`e-0X` exponent
//!   formatting.
//! - Non-finite floats (`NaN`, `Infinity`, `-Infinity`) return `None` so they
//!   are skipped on the native sampling path rather than polluting text-model
//!   samples. Numeric parity with `col::VARCHAR` and `FROM finetype_profile('tbl')`
//!   applies to columns of finite values.

/// Reconstructs a signed 128-bit integer from DuckDB's `{ lower, upper }` pair.
pub fn hugeint_to_i128(lower: u64, upper: i64) -> i128 {
    ((upper as i128) << 64) | (lower as u128 as i128)
}

/// Reconstructs an unsigned 128-bit integer from DuckDB's `{ lower, upper }` pair.
pub fn uhugeint_to_u128(lower: u64, upper: u64) -> u128 {
    ((upper as u128) << 64) | (lower as u128)
}

/// Formats a finite `f64` to match DuckDB's `DOUBLE::VARCHAR` representation.
/// Returns `None` for `NaN`, `+inf`, and `-inf`.
pub fn format_f64(v: f64) -> Option<String> {
    if !v.is_finite() {
        return None;
    }
    if v == 0.0 {
        return Some(if v.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        });
    }
    let abs = v.abs();
    if !(1e-4..1e16).contains(&abs) {
        Some(format_scientific(&format!("{v:e}")))
    } else {
        let mut s = v.to_string();
        if !s.contains('.') && !s.contains('e') && !s.contains('E') {
            s.push_str(".0");
        }
        Some(s)
    }
}

/// Formats a finite `f32` to match DuckDB's `FLOAT::VARCHAR` representation.
/// Returns `None` for `NaN`, `+inf`, and `-inf`.
pub fn format_f32(v: f32) -> Option<String> {
    if !v.is_finite() {
        return None;
    }
    if v == 0.0 {
        return Some(if v.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        });
    }
    let abs = v.abs();
    if !(1e-4..1e16).contains(&abs) {
        Some(format_scientific(&format!("{v:e}")))
    } else {
        let mut s = v.to_string();
        if !s.contains('.') && !s.contains('e') && !s.contains('E') {
            s.push_str(".0");
        }
        Some(s)
    }
}

/// Normalises Rust's `{:e}` output (`1e20`, `1e-5`) to DuckDB's format
/// (`1e+20`, `1e-05`, two-digit minimum exponent with explicit sign).
fn format_scientific(raw: &str) -> String {
    let Some((mantissa, exp_str)) = raw.split_once('e') else {
        return raw.to_string();
    };
    let (sign, digits) = if let Some(rest) = exp_str.strip_prefix('-') {
        ('-', rest)
    } else {
        ('+', exp_str.strip_prefix('+').unwrap_or(exp_str))
    };
    if digits.len() < 2 {
        format!("{mantissa}e{sign}0{digits}")
    } else {
        format!("{mantissa}e{sign}{digits}")
    }
}

/// Formats an unscaled DuckDB `DECIMAL` integer with `scale` fractional digits,
/// preserving trailing zeros (e.g. `(500, 2)` -> `"5.00"`, `(-5, 2)` -> `"-0.05"`).
pub fn format_decimal(unscaled: i128, scale: u8) -> String {
    let negative = unscaled < 0;
    let mag: u128 = unscaled.unsigned_abs();
    let scale = scale as usize;
    if scale == 0 {
        return if negative {
            format!("-{mag}")
        } else {
            mag.to_string()
        };
    }
    let digits = mag.to_string();
    let mut out = String::with_capacity(digits.len().max(scale) + 3);
    if negative {
        out.push('-');
    }
    if digits.len() <= scale {
        out.push_str("0.");
        for _ in 0..(scale - digits.len()) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let split = digits.len() - scale;
        out.push_str(&digits[..split]);
        out.push('.');
        out.push_str(&digits[split..]);
    }
    out
}

/// Converts a decoded DuckDB `BIGNUM` (big-endian unsigned magnitude bytes plus
/// sign flag from `duckdb_v2_bignum_decode`) to a base-10 decimal string.
pub fn format_bignum_magnitude(be_bytes: &[u8], is_negative: bool) -> String {
    // Strip any leading zero bytes.
    let first_nonzero = be_bytes.iter().position(|&b| b != 0);
    let Some(start) = first_nonzero else {
        return "0".to_string();
    };
    let mag = &be_bytes[start..];

    // Base-10^9 limbs in little-endian limb order (least significant first).
    const BASE: u64 = 1_000_000_000;
    let mut limbs: Vec<u32> = Vec::with_capacity((mag.len() * 3) / 11 + 2);
    for &byte in mag {
        let mut carry = byte as u64;
        for limb in &mut limbs {
            let acc = (*limb as u64) * 256 + carry;
            *limb = (acc % BASE) as u32;
            carry = acc / BASE;
        }
        while carry > 0 {
            limbs.push((carry % BASE) as u32);
            carry /= BASE;
        }
    }

    let mut out = String::with_capacity(limbs.len() * 9 + 1);
    if is_negative {
        out.push('-');
    }
    if let Some((&most_sig, rest)) = limbs.split_last() {
        use std::fmt::Write;
        let _ = write!(out, "{most_sig}");
        for &limb in rest.iter().rev() {
            let _ = write!(out, "{limb:09}");
        }
    } else {
        out.push('0');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_f64_matches_duckdb_and_skips_non_finite() {
        assert_eq!(format_f64(0.0).as_deref(), Some("0.0"));
        assert_eq!(format_f64(-0.0).as_deref(), Some("-0.0"));
        assert_eq!(format_f64(100.0).as_deref(), Some("100.0"));
        assert_eq!(format_f64(-42.5).as_deref(), Some("-42.5"));
        assert_eq!(format_f64(1e15).as_deref(), Some("1000000000000000.0"));
        assert_eq!(format_f64(1e16).as_deref(), Some("1e+16"));
        assert_eq!(format_f64(1e20).as_deref(), Some("1e+20"));
        assert_eq!(format_f64(1e-4).as_deref(), Some("0.0001"));
        assert_eq!(format_f64(1e-5).as_deref(), Some("1e-05"));
        assert_eq!(format_f64(f64::NAN), None);
        assert_eq!(format_f64(f64::INFINITY), None);
        assert_eq!(format_f64(f64::NEG_INFINITY), None);
    }

    #[test]
    fn format_f32_matches_duckdb_and_skips_non_finite() {
        assert_eq!(format_f32(0.0).as_deref(), Some("0.0"));
        assert_eq!(format_f32(-0.0).as_deref(), Some("-0.0"));
        assert_eq!(format_f32(100.0).as_deref(), Some("100.0"));
        assert_eq!(format_f32(1e7).as_deref(), Some("10000000.0"));
        assert_eq!(format_f32(1e8).as_deref(), Some("100000000.0"));
        assert_eq!(format_f32(1.5e9).as_deref(), Some("1500000000.0"));
        assert_eq!(format_f32(1e15).as_deref(), Some("1000000000000000.0"));
        assert_eq!(format_f32(1e16).as_deref(), Some("1e+16"));
        assert_eq!(format_f32(1e-4).as_deref(), Some("0.0001"));
        assert_eq!(format_f32(1e-5).as_deref(), Some("1e-05"));
        assert_eq!(format_f32(f32::NAN), None);
        assert_eq!(format_f32(f32::INFINITY), None);
        assert_eq!(format_f32(f32::NEG_INFINITY), None);
    }

    #[test]
    fn format_decimal_preserves_scale_and_signs() {
        assert_eq!(format_decimal(500, 2), "5.00");
        assert_eq!(format_decimal(-5, 2), "-0.05");
        assert_eq!(format_decimal(0, 2), "0.00");
        assert_eq!(format_decimal(12345, 0), "12345");
        assert_eq!(format_decimal(-12345, 0), "-12345");
        assert_eq!(format_decimal(-12345, 3), "-12.345");
        assert_eq!(format_decimal(1, 6), "0.000001");
        // i128::MIN must not overflow when negated.
        assert_eq!(
            format_decimal(i128::MIN, 4),
            "-17014118346046923173168730371588410.5728"
        );
    }

    #[test]
    fn hugeint_and_uhugeint_reconstruct_128_bit_values() {
        assert_eq!(hugeint_to_i128(0, 0), 0);
        assert_eq!(hugeint_to_i128(u64::MAX, -1), -1);
        assert_eq!(hugeint_to_i128(0, i64::MIN), i128::MIN);
        assert_eq!(hugeint_to_i128(u64::MAX, i64::MAX), i128::MAX);
        assert_eq!(uhugeint_to_u128(0, 0), 0);
        assert_eq!(uhugeint_to_u128(u64::MAX, u64::MAX), u128::MAX);
    }

    #[test]
    fn format_bignum_handles_zero_small_and_multi_limb_values() {
        assert_eq!(format_bignum_magnitude(&[0], false), "0");
        assert_eq!(format_bignum_magnitude(&[], false), "0");
        assert_eq!(format_bignum_magnitude(&[0x2A], false), "42");
        assert_eq!(format_bignum_magnitude(&[0x2A], true), "-42");
        // 123456789012345678901234567890 in big-endian hex:
        // 0x018ee90ff6c373e0ee4e3f0ad2
        let bytes = [
            0x01, 0x8e, 0xe9, 0x0f, 0xf6, 0xc3, 0x73, 0xe0, 0xee, 0x4e, 0x3f, 0x0a, 0xd2,
        ];
        assert_eq!(
            format_bignum_magnitude(&bytes, false),
            "123456789012345678901234567890"
        );
        assert_eq!(
            format_bignum_magnitude(&bytes, true),
            "-123456789012345678901234567890"
        );
    }
}
