//! Caller-supplied timestamps and monotonic timer deadline revisions.

use crate::error::OrdstateError;

/// UTC timestamp in nanoseconds since Unix epoch, always supplied by the caller.
///
/// `ordstate` never reads a wall clock and never orders inputs by timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Timestamp(pub u64);

impl Timestamp {
    /// Returns the raw nanosecond count since Unix epoch.
    #[inline]
    #[must_use]
    pub const fn as_nanos(self) -> u64 {
        self.0
    }
}

/// Monotonic timer deadline revision counter per order.
///
/// Starts at `1` when an order has `expire_at.is_some()` and increments via
/// checked addition whenever `expire_at` changes or a filled order is reopened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeadlineRev(u64);

impl DeadlineRev {
    /// Initial deadline revision assigned when a timer is first armed (`1`).
    pub const INITIAL: Self = Self(1);

    /// Wraps a raw `u64` deadline revision.
    #[inline]
    #[must_use]
    pub const fn new(rev: u64) -> Self {
        Self(rev)
    }

    /// Returns the raw `u64` revision number.
    #[inline]
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Returns the next revision (`self + 1`).
    ///
    /// # Errors
    /// Returns [`OrdstateError::Math`] (`ArithmeticOverflow`) if `self == u64::MAX`.
    #[inline]
    pub fn checked_next(self) -> Result<Self, OrdstateError> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or_else(|| OrdstateError::overflow("deadline_rev + 1"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deadline_rev_increment_and_overflow() {
        assert_eq!(DeadlineRev::INITIAL.get(), 1);
        assert_eq!(DeadlineRev::INITIAL.checked_next(), Ok(DeadlineRev::new(2)));
        assert!(DeadlineRev::new(u64::MAX).checked_next().is_err());
    }
}
