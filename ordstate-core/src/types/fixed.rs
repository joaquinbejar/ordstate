//! Fixed-point financial arithmetic with explicit scales and checked operations.
//!
//! No `f64` and no saturating/wrapping arithmetic are permitted anywhere in
//! `ordstate-core`. Every scale is bounded to `0..=12` ([`MAX_SCALE`]).

use core::cmp::Ordering;

use crate::error::{MathError, OrdstateError};

/// Maximum supported fixed-point decimal scale (`0..=12`).
pub const MAX_SCALE: u8 = 12;

/// Powers of 10 in `i64` for exponents `0..=12`.
const POW10_I64: [i64; 13] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
    1_000_000_000,
    10_000_000_000,
    100_000_000_000,
    1_000_000_000_000,
];

/// Powers of 10 in `i128` for exponents `0..=24`.
const POW10_I128: [i128; 25] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
    1_000_000_000,
    10_000_000_000,
    100_000_000_000,
    1_000_000_000_000,
    10_000_000_000_000,
    100_000_000_000_000,
    1_000_000_000_000_000,
    10_000_000_000_000_000,
    100_000_000_000_000_000,
    1_000_000_000_000_000_000,
    10_000_000_000_000_000_000,
    100_000_000_000_000_000_000,
    1_000_000_000_000_000_000_000,
    10_000_000_000_000_000_000_000,
    100_000_000_000_000_000_000_000,
    1_000_000_000_000_000_000_000_000,
];

/// Validates that a fixed-point scale is within `0..=MAX_SCALE`.
///
/// # Errors
/// Returns [`MathError::ScaleOutOfRange`] if `scale > MAX_SCALE`.
#[inline]
pub const fn validate_scale(scale: u8) -> Result<u8, MathError> {
    if scale > MAX_SCALE {
        return Err(MathError::ScaleOutOfRange {
            scale,
            max: MAX_SCALE,
        });
    }
    Ok(scale)
}

/// Returns `10^exp` as `i64` for `exp <= 12`.
///
/// # Errors
/// Returns [`MathError::ScaleOutOfRange`] if `exp > MAX_SCALE`.
#[inline]
pub fn pow10_i64(exp: u8) -> Result<i64, MathError> {
    POW10_I64
        .get(usize::from(exp))
        .copied()
        .ok_or(MathError::ScaleOutOfRange {
            scale: exp,
            max: MAX_SCALE,
        })
}

/// Returns `10^exp` as `i128` for `exp <= 24`.
///
/// # Errors
/// Returns [`MathError::ScaleOutOfRange`] if `exp > 24`.
#[inline]
pub fn pow10_i128(exp: u8) -> Result<i128, MathError> {
    POW10_I128
        .get(usize::from(exp))
        .copied()
        .ok_or(MathError::ScaleOutOfRange {
            scale: exp,
            max: MAX_SCALE * 2,
        })
}

/// Internal scaled price mantissa stored at an order's scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct RawPrice(pub i64);

impl RawPrice {
    /// Returns the raw `i64` mantissa.
    #[inline]
    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }

    /// Widens this mantissa by `delta` decimal places (`self * 10^delta`).
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`] or [`MathError::ArithmeticOverflow`].
    #[inline]
    pub fn checked_widen(self, delta: u8) -> Result<Self, MathError> {
        let factor = pow10_i64(delta)?;
        self.0
            .checked_mul(factor)
            .map(Self)
            .ok_or(MathError::ArithmeticOverflow { op: "widen_price" })
    }
}

/// Internal scaled quantity mantissa stored at an order's scale (`>= 0` for quantities).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct RawQty(pub i64);

impl RawQty {
    /// Zero raw quantity.
    pub const ZERO: Self = Self(0);

    /// Returns the raw `i64` mantissa.
    #[inline]
    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }

    /// Checked addition of two raw quantities at the same scale.
    ///
    /// # Errors
    /// Returns [`MathError::ArithmeticOverflow`] on `i64` overflow.
    #[inline]
    pub fn checked_add(self, rhs: Self) -> Result<Self, MathError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or(MathError::ArithmeticOverflow { op: "raw_qty_add" })
    }

    /// Checked subtraction of two raw quantities at the same scale.
    ///
    /// # Errors
    /// Returns [`MathError::ArithmeticOverflow`] on `i64` overflow.
    #[inline]
    pub fn checked_sub(self, rhs: Self) -> Result<Self, MathError> {
        self.0
            .checked_sub(rhs.0)
            .map(Self)
            .ok_or(MathError::ArithmeticOverflow { op: "raw_qty_sub" })
    }

    /// Widens this mantissa by `delta` decimal places (`self * 10^delta`).
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`] or [`MathError::ArithmeticOverflow`].
    #[inline]
    pub fn checked_widen(self, delta: u8) -> Result<Self, MathError> {
        let factor = pow10_i64(delta)?;
        self.0
            .checked_mul(factor)
            .map(Self)
            .ok_or(MathError::ArithmeticOverflow { op: "widen_qty" })
    }

    /// Multiplies this raw quantity by a raw price into a [`RawNotional`] (`i128`).
    ///
    /// # Errors
    /// Returns [`MathError::ArithmeticOverflow`] on `i128` overflow.
    #[inline]
    pub fn checked_mul_price(self, px: RawPrice) -> Result<RawNotional, MathError> {
        i128::from(self.0)
            .checked_mul(i128::from(px.0))
            .map(RawNotional)
            .ok_or(MathError::ArithmeticOverflow {
                op: "qty_mul_price",
            })
    }
}

/// Internal accumulated notional (`i128`, scale = `acct_price_scale + acct_qty_scale`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct RawNotional(pub i128);

impl RawNotional {
    /// Zero notional.
    pub const ZERO: Self = Self(0);

    /// Returns the raw `i128` notional value.
    #[inline]
    #[must_use]
    pub const fn get(self) -> i128 {
        self.0
    }

    /// Checked addition of two notionals at the same combined scale.
    ///
    /// # Errors
    /// Returns [`MathError::ArithmeticOverflow`] on `i128` overflow.
    #[inline]
    pub fn checked_add(self, rhs: Self) -> Result<Self, MathError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or(MathError::ArithmeticOverflow { op: "notional_add" })
    }

    /// Checked subtraction of two notionals at the same combined scale.
    ///
    /// # Errors
    /// Returns [`MathError::ArithmeticOverflow`] on `i128` overflow.
    #[inline]
    pub fn checked_sub(self, rhs: Self) -> Result<Self, MathError> {
        self.0
            .checked_sub(rhs.0)
            .map(Self)
            .ok_or(MathError::ArithmeticOverflow { op: "notional_sub" })
    }

    /// Widens this notional by `delta` decimal places (`self * 10^delta`, `delta <= 24`).
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`] or [`MathError::ArithmeticOverflow`].
    #[inline]
    pub fn checked_widen(self, delta: u8) -> Result<Self, MathError> {
        let factor = pow10_i128(delta)?;
        self.0
            .checked_mul(factor)
            .map(Self)
            .ok_or(MathError::ArithmeticOverflow {
                op: "widen_notional",
            })
    }

    /// Splits the `i128` notional into `(low_u64, high_i64)` in two's complement.
    #[inline]
    #[must_use]
    pub const fn to_lo_hi(self) -> (u64, i64) {
        (self.0 as u64, (self.0 >> 64) as i64)
    }

    /// Reconstructs a [`RawNotional`] from `(low_u64, high_i64)` in two's complement.
    #[inline]
    #[must_use]
    pub const fn from_lo_hi(lo: u64, hi: i64) -> Self {
        Self(((hi as i128) << 64) | (lo as i128))
    }
}

/// Signed fixed-point price (`mantissa * 10^-scale`, `scale <= 12`).
///
/// Negative and zero prices are valid (e.g., credit/even package combo orders).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Price {
    mantissa: i64,
    scale: u8,
}

impl Price {
    /// Creates a new fixed-point `Price`.
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`] if `scale > 12`.
    #[inline]
    pub const fn try_new(mantissa: i64, scale: u8) -> Result<Self, MathError> {
        if scale > MAX_SCALE {
            return Err(MathError::ScaleOutOfRange {
                scale,
                max: MAX_SCALE,
            });
        }
        Ok(Self { mantissa, scale })
    }

    /// Returns the signed mantissa.
    #[inline]
    #[must_use]
    pub const fn mantissa(self) -> i64 {
        self.mantissa
    }

    /// Returns the decimal scale (`0..=12`).
    #[inline]
    #[must_use]
    pub const fn scale(self) -> u8 {
        self.scale
    }

    /// Exact mathematical equality across different scales (`1.2 == 1.20`).
    #[inline]
    #[must_use]
    pub fn scaled_eq(self, other: Self) -> bool {
        scaled_cmp_i64(self.mantissa, self.scale, other.mantissa, other.scale) == Ordering::Equal
    }

    /// Exact mathematical comparison across different scales.
    #[inline]
    #[must_use]
    pub fn scaled_cmp(self, other: Self) -> Ordering {
        scaled_cmp_i64(self.mantissa, self.scale, other.mantissa, other.scale)
    }

    /// Upscales this price to a command's immutable `target_scale`.
    ///
    /// Coarser scales upscale losslessly (checked); finer scales return
    /// [`MathError::ScaleMismatch`].
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`], [`MathError::ScaleMismatch`], or
    /// [`MathError::ArithmeticOverflow`].
    #[inline]
    pub fn rescale_to_command_scale(self, target_scale: u8) -> Result<RawPrice, MathError> {
        validate_scale(target_scale)?;
        if self.scale > target_scale {
            return Err(MathError::ScaleMismatch {
                got: self.scale,
                expected: target_scale,
            });
        }
        RawPrice(self.mantissa).checked_widen(target_scale - self.scale)
    }

    /// Rescales this price upward to `target_scale >= self.scale` (lossless, checked).
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`], [`MathError::ScaleMismatch`], or
    /// [`MathError::ArithmeticOverflow`].
    #[inline]
    pub fn widen_to(self, target_scale: u8) -> Result<RawPrice, MathError> {
        self.rescale_to_command_scale(target_scale)
    }
}

/// Non-negative fixed-point quantity (`mantissa >= 0`, `scale <= 12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Qty {
    mantissa: i64,
    scale: u8,
}

impl Qty {
    /// Zero quantity at scale `0`.
    pub const ZERO: Self = Self {
        mantissa: 0,
        scale: 0,
    };

    /// Creates a new non-negative fixed-point `Qty`.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Math`] if `scale > 12`, or
    /// [`OrdstateError::Validation`] if `mantissa < 0`.
    #[inline]
    pub fn try_new(mantissa: i64, scale: u8) -> Result<Self, OrdstateError> {
        validate_scale(scale)?;
        if mantissa < 0 {
            return Err(OrdstateError::validation("quantity must be non-negative"));
        }
        Ok(Self { mantissa, scale })
    }

    /// Returns the non-negative mantissa.
    #[inline]
    #[must_use]
    pub const fn mantissa(self) -> i64 {
        self.mantissa
    }

    /// Returns the decimal scale (`0..=12`).
    #[inline]
    #[must_use]
    pub const fn scale(self) -> u8 {
        self.scale
    }

    /// Returns `true` if `mantissa == 0`.
    #[inline]
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.mantissa == 0
    }

    /// Exact mathematical equality across different scales (`1.2 == 1.20`).
    #[inline]
    #[must_use]
    pub fn scaled_eq(self, other: Self) -> bool {
        scaled_cmp_i64(self.mantissa, self.scale, other.mantissa, other.scale) == Ordering::Equal
    }

    /// Exact mathematical comparison across different scales.
    #[inline]
    #[must_use]
    pub fn scaled_cmp(self, other: Self) -> Ordering {
        scaled_cmp_i64(self.mantissa, self.scale, other.mantissa, other.scale)
    }

    /// Upscales this quantity to a command's immutable `target_scale`.
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`], [`MathError::ScaleMismatch`], or
    /// [`MathError::ArithmeticOverflow`].
    #[inline]
    pub fn rescale_to_command_scale(self, target_scale: u8) -> Result<RawQty, MathError> {
        validate_scale(target_scale)?;
        if self.scale > target_scale {
            return Err(MathError::ScaleMismatch {
                got: self.scale,
                expected: target_scale,
            });
        }
        RawQty(self.mantissa).checked_widen(target_scale - self.scale)
    }

    /// Rescales this quantity upward to `target_scale >= self.scale` (lossless, checked).
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`], [`MathError::ScaleMismatch`], or
    /// [`MathError::ArithmeticOverflow`].
    #[inline]
    pub fn widen_to(self, target_scale: u8) -> Result<RawQty, MathError> {
        self.rescale_to_command_scale(target_scale)
    }

    /// Minimal decimal scale (`0..=self.scale`) required to represent this quantity losslessly.
    ///
    /// Trailing base-10 zeros are stripped; zero has minimal scale `0`.
    #[inline]
    #[must_use]
    pub const fn minimal_scale(self) -> u8 {
        if self.mantissa == 0 {
            return 0;
        }
        let mut m = self.mantissa;
        let mut s = self.scale;
        while s > 0 && m % 10 == 0 {
            m /= 10;
            s -= 1;
        }
        s
    }

    /// Rescales this quantity losslessly to `target_scale` if exact.
    ///
    /// - If `self.scale <= target_scale`, widens (`self.mantissa * 10^(target_scale - self.scale)`).
    /// - If `self.scale > target_scale`, narrows (`self.mantissa / 10^(self.scale - target_scale)`)
    ///   when `self.mantissa` is an exact multiple of `10^(self.scale - target_scale)`.
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`] if `target_scale > 12`,
    /// [`MathError::ScaleMismatch`] if narrowing would lose precision, or
    /// [`MathError::ArithmeticOverflow`] if widening overflows `i64`.
    #[inline]
    pub fn rescale_exact(self, target_scale: u8) -> Result<RawQty, MathError> {
        validate_scale(target_scale)?;
        if self.scale <= target_scale {
            RawQty(self.mantissa).checked_widen(target_scale - self.scale)
        } else {
            let factor = pow10_i64(self.scale - target_scale)?;
            if self.mantissa % factor == 0 {
                Ok(RawQty(self.mantissa / factor))
            } else {
                Err(MathError::ScaleMismatch {
                    got: self.scale,
                    expected: target_scale,
                })
            }
        }
    }
}

/// Strictly positive fixed-point quantity (`mantissa > 0`, `scale <= 12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NonZeroQty {
    mantissa: i64,
    scale: u8,
}

impl NonZeroQty {
    /// Creates a strictly positive fixed-point `NonZeroQty`.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Math`] if `scale > 12`, or
    /// [`OrdstateError::Validation`] if `mantissa <= 0`.
    #[inline]
    pub fn try_new(mantissa: i64, scale: u8) -> Result<Self, OrdstateError> {
        validate_scale(scale)?;
        if mantissa <= 0 {
            return Err(OrdstateError::validation(
                "quantity must be strictly positive",
            ));
        }
        Ok(Self { mantissa, scale })
    }

    /// Converts a non-zero [`Qty`] into [`NonZeroQty`].
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if `qty.mantissa() <= 0`.
    #[inline]
    pub fn try_from_qty(qty: Qty) -> Result<Self, OrdstateError> {
        Self::try_new(qty.mantissa(), qty.scale())
    }

    /// Converts into a non-negative [`Qty`].
    #[inline]
    #[must_use]
    pub const fn as_qty(self) -> Qty {
        Qty {
            mantissa: self.mantissa,
            scale: self.scale,
        }
    }

    /// Returns the strictly positive mantissa.
    #[inline]
    #[must_use]
    pub const fn mantissa(self) -> i64 {
        self.mantissa
    }

    /// Returns the decimal scale (`0..=12`).
    #[inline]
    #[must_use]
    pub const fn scale(self) -> u8 {
        self.scale
    }

    /// Exact mathematical equality across different scales.
    #[inline]
    #[must_use]
    pub fn scaled_eq(self, other: Self) -> bool {
        self.as_qty().scaled_eq(other.as_qty())
    }

    /// Upscales this quantity to a command's immutable `target_scale`.
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`], [`MathError::ScaleMismatch`], or
    /// [`MathError::ArithmeticOverflow`].
    #[inline]
    pub fn rescale_to_command_scale(self, target_scale: u8) -> Result<RawQty, MathError> {
        self.as_qty().rescale_to_command_scale(target_scale)
    }

    /// Rescales this quantity upward to `target_scale >= self.scale` (lossless, checked).
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`], [`MathError::ScaleMismatch`], or
    /// [`MathError::ArithmeticOverflow`].
    #[inline]
    pub fn widen_to(self, target_scale: u8) -> Result<RawQty, MathError> {
        self.as_qty().widen_to(target_scale)
    }
}

/// Exact comparison of two fixed-point values `(m1, s1)` and `(m2, s2)` with `s1, s2 <= 12`.
///
/// Uses `i128` widening so `i64::MAX * 10^12` never overflows.
#[inline]
#[must_use]
pub fn scaled_cmp_i64(m1: i64, s1: u8, m2: i64, s2: u8) -> Ordering {
    let max_s = if s1 >= s2 { s1 } else { s2 };
    let f1 = POW10_I128
        .get(usize::from(max_s - s1))
        .copied()
        .unwrap_or(1);
    let f2 = POW10_I128
        .get(usize::from(max_s - s2))
        .copied()
        .unwrap_or(1);
    let lhs = i128::from(m1) * f1;
    let rhs = i128::from(m2) * f2;
    lhs.cmp(&rhs)
}

/// Exact equality of two fixed-point values `(m1, s1)` and `(m2, s2)` with `s1, s2 <= 12`.
#[inline]
#[must_use]
pub fn scaled_eq_i64(m1: i64, s1: u8, m2: i64, s2: u8) -> bool {
    scaled_cmp_i64(m1, s1, m2, s2) == Ordering::Equal
}

/// Computes average fill price `notional / cum_qty` using integer symmetric
/// round-half-to-even at `acct_price_scale`.
///
/// `notional` is scaled by `acct_price_scale + acct_qty_scale` and `cum_qty` is
/// scaled by `acct_qty_scale`, so the quotient directly has scale `acct_price_scale`.
/// Returns `Ok(None)` when `cum_qty <= 0`.
///
/// # Errors
/// Returns [`MathError::ScaleOutOfRange`] if `acct_price_scale > 12`, or
/// [`MathError::ArithmeticOverflow`] if the rounded quotient overflows `i64`.
pub fn avg_px_half_even(
    notional: RawNotional,
    cum_qty: RawQty,
    acct_price_scale: u8,
) -> Result<Option<Price>, MathError> {
    validate_scale(acct_price_scale)?;
    if cum_qty.0 <= 0 {
        return Ok(None);
    }

    let n = notional.0;
    let d = i128::from(cum_qty.0);
    let q = n / d;
    let r = n % d;

    // `cum_qty > 0`, so `d` fits in `u64` and `2 * |r| < 2 * d` fits comfortably in `u128`.
    let abs_r = r.unsigned_abs();
    let d_u128 = d.unsigned_abs();
    let two_abs_r = abs_r
        .checked_mul(2)
        .ok_or(MathError::ArithmeticOverflow { op: "avg_px_rem" })?;

    let round_away = match two_abs_r.cmp(&d_u128) {
        Ordering::Greater => true,
        Ordering::Equal => (q % 2) != 0,
        Ordering::Less => false,
    };

    let rounded = if round_away {
        let step: i128 = if n >= 0 { 1 } else { -1 };
        q.checked_add(step)
            .ok_or(MathError::ArithmeticOverflow { op: "avg_px_round" })?
    } else {
        q
    };

    let mantissa =
        i64::try_from(rounded).map_err(|_| MathError::ArithmeticOverflow { op: "avg_px_i64" })?;
    Price::try_new(mantissa, acct_price_scale).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn test_scale_bounds_and_command_rescaling() {
        assert!(Price::try_new(100, 13).is_err());
        assert!(Qty::try_new(100, 13).is_err());
        assert!(Qty::try_new(-1, 2).is_err());
        assert!(NonZeroQty::try_new(0, 2).is_err());
        assert!(NonZeroQty::try_new(-5, 2).is_err());

        // Negative and zero combo prices are valid.
        let credit = Price::try_new(-125, 2).expect("negative price valid");
        assert_eq!(credit.rescale_to_command_scale(4), Ok(RawPrice(-12_500)));
        assert_eq!(
            credit.rescale_to_command_scale(1),
            Err(MathError::ScaleMismatch {
                got: 2,
                expected: 1
            })
        );

        let zero_px = Price::try_new(0, 0).expect("zero price valid");
        assert_eq!(zero_px.rescale_to_command_scale(2), Ok(RawPrice(0)));
    }

    #[test]
    fn test_exact_scaled_equality() {
        let p1 = Price::try_new(12, 1).expect("1.2");
        let p2 = Price::try_new(120, 2).expect("1.20");
        let p3 = Price::try_new(1200, 3).expect("1.200");
        assert!(p1.scaled_eq(p2));
        assert!(p2.scaled_eq(p3));
        assert!(p1.scaled_eq(p3));

        let n1 = Price::try_new(-125, 2).expect("-1.25");
        let n2 = Price::try_new(-1250, 3).expect("-1.250");
        assert!(n1.scaled_eq(n2));
        assert_eq!(n1.scaled_cmp(p1), Ordering::Less);
    }

    #[test]
    fn test_avg_px_half_even_ties_both_signs() {
        // 5 / 2 = 2.5 -> ties to even -> 2
        assert_eq!(
            avg_px_half_even(RawNotional(5), RawQty(2), 2),
            Ok(Some(Price::try_new(2, 2).expect("valid")))
        );
        // 7 / 2 = 3.5 -> ties to even -> 4
        assert_eq!(
            avg_px_half_even(RawNotional(7), RawQty(2), 2),
            Ok(Some(Price::try_new(4, 2).expect("valid")))
        );
        // -5 / 2 = -2.5 -> symmetric ties to even -> -2
        assert_eq!(
            avg_px_half_even(RawNotional(-5), RawQty(2), 2),
            Ok(Some(Price::try_new(-2, 2).expect("valid")))
        );
        // -7 / 2 = -3.5 -> symmetric ties to even -> -4
        assert_eq!(
            avg_px_half_even(RawNotional(-7), RawQty(2), 2),
            Ok(Some(Price::try_new(-4, 2).expect("valid")))
        );
        // Zero cum_qty -> None
        assert_eq!(avg_px_half_even(RawNotional(0), RawQty(0), 2), Ok(None));
    }

    #[test]
    fn test_notional_lo_hi_roundtrip() {
        for &v in &[
            0i128,
            1,
            -1,
            i128::MAX,
            i128::MIN,
            0x1234_5678_9abc_def0_1122_3344,
        ] {
            let n = RawNotional(v);
            let (lo, hi) = n.to_lo_hi();
            assert_eq!(RawNotional::from_lo_hi(lo, hi), n);
        }
    }

    #[test]
    fn test_widening_overflow_returns_err() {
        let huge = RawPrice(i64::MAX);
        assert_eq!(
            huge.checked_widen(1),
            Err(MathError::ArithmeticOverflow { op: "widen_price" })
        );
        let huge_n = RawNotional(i128::MAX);
        assert_eq!(
            huge_n.checked_widen(1),
            Err(MathError::ArithmeticOverflow {
                op: "widen_notional"
            })
        );
    }

    proptest! {
        #[test]
        fn prop_trailing_zeros_scaled_eq(m in -1_000_000i64..=1_000_000i64, s in 0u8..=6u8, extra in 0u8..=6u8) {
            let p1 = Price::try_new(m, s).expect("valid");
            let widened = RawPrice(m).checked_widen(extra).expect("no overflow in range");
            let p2 = Price::try_new(widened.get(), s + extra).expect("valid");
            prop_assert!(p1.scaled_eq(p2));
            prop_assert_eq!(p1.scaled_cmp(p2), Ordering::Equal);
        }

        #[test]
        fn prop_avg_px_symmetric_sign(n in -1_000_000_000i128..=1_000_000_000i128, q in 1i64..=1_000_000i64) {
            let pos = avg_px_half_even(RawNotional(n), RawQty(q), 2).expect("ok").expect("some");
            let neg = avg_px_half_even(RawNotional(-n), RawQty(q), 2).expect("ok").expect("some");
            prop_assert_eq!(pos.mantissa(), -neg.mantissa());
        }
    }
}
