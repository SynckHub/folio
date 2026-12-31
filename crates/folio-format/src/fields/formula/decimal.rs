use bigdecimal::{BigDecimal, RoundingMode, Signed, Zero, num_bigint::BigInt};

use super::{Currency, FormulaError};

// Limit intermediate storage for untrusted formulas, including chains of
// calculated fields that repeatedly square a result.
const MAX_DIGITS: u64 = 4096;
const DIVISION_DIGITS: i64 = 28;
const TIES: RoundingMode = RoundingMode::HalfUp;

pub(super) fn parse(text: &str) -> Result<BigDecimal, FormulaError> {
    if text.len() as u64 > MAX_DIGITS + 2 {
        return Err(FormulaError::Range);
    }
    bounded(text.parse().map_err(|_| FormulaError::Range)?)
}

pub(super) fn bounded(value: BigDecimal) -> Result<BigDecimal, FormulaError> {
    if value.digits() > MAX_DIGITS || value.fractional_digit_count().unsigned_abs() > MAX_DIGITS {
        return Err(FormulaError::Range);
    }
    Ok(value)
}

pub(super) fn divide(a: BigDecimal, b: BigDecimal) -> Result<BigDecimal, FormulaError> {
    if b.is_zero() {
        return Err(FormulaError::DivisionByZero);
    }
    if a.is_zero() {
        return Ok(a);
    }
    let negative = a.is_negative() != b.is_negative();
    let (numerator, a_scale) = a.into_bigint_and_scale();
    let (denominator, b_scale) = b.into_bigint_and_scale();
    let numerator = numerator.abs();
    let denominator = denominator.abs();
    let digits = |n: &BigInt| n.to_str_radix(10).len() as i64;
    let power = |n: i64| BigInt::from(10).pow(n as u32);

    // Locate the leading digit of the absolute coefficient ratio, then
    // round its 28-digit significand once using the exact remainder.
    let mut exponent = digits(&numerator) - digits(&denominator);
    let below = if exponent < 0 {
        &numerator * power(-exponent) < denominator
    } else {
        numerator < &denominator * power(exponent)
    };
    if below {
        exponent -= 1;
    }
    let shift = DIVISION_DIGITS - 1 - exponent;
    let (numerator, denominator) = if shift < 0 {
        (numerator, denominator * power(-shift))
    } else {
        (numerator * power(shift), denominator)
    };
    let mut coefficient = &numerator / &denominator;
    if (numerator % &denominator) * 2 >= denominator {
        coefficient += 1;
    }
    if negative {
        coefficient = -coefficient;
    }
    bounded(BigDecimal::new(coefficient, shift + a_scale - b_scale).normalized())
}

pub(super) fn round(value: BigDecimal, places: i64) -> Result<BigDecimal, FormulaError> {
    if places.unsigned_abs() > MAX_DIGITS {
        return Err(FormulaError::Range);
    }
    if places >= value.fractional_digit_count() {
        return Ok(value);
    }
    bounded(value.with_scale_round(places, TIES))
}

pub(super) fn plain(value: &BigDecimal) -> String {
    value.normalized().to_plain_string()
}

pub(super) fn money(value: &BigDecimal, currency: &Currency) -> String {
    value
        .with_scale_round(currency.digits() as i64, TIES)
        .to_plain_string()
}
