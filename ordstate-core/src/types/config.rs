//! Registry configuration and capacity validation.

use crate::error::OrdstateError;

/// Maximum permitted `max_orders` (`16_777_216`).
pub const MAX_CONFIG_ORDERS: u32 = 16_777_216;
/// Maximum permitted `max_aliases` (`67_108_864`).
pub const MAX_CONFIG_ALIASES: u32 = 67_108_864;
/// Maximum permitted `max_aliases_per_order` (`4_096`).
pub const MAX_CONFIG_ALIASES_PER_ORDER: u32 = 4_096;
/// Maximum permitted total retired alias ring slots (`max_orders * max_aliases_per_order`).
pub const MAX_CONFIG_RETIRED_RING_SLOTS: usize = 67_108_864;
/// Maximum permitted `max_ledger_entries` (`67_108_864`).
pub const MAX_CONFIG_LEDGER_ENTRIES: u32 = 67_108_864;
/// Maximum permitted `max_seen_reports` (`67_108_864`).
pub const MAX_CONFIG_SEEN_REPORTS: u32 = 67_108_864;

/// Configuration for [`crate::venue::VenueRegistry`] and [`crate::client::ClientRegistry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RegistryConfig {
    /// Maximum number of concurrent live orders (`>= 1`).
    pub max_orders: u32,
    /// Maximum total aliases per namespace (`>= max_orders * 4`).
    pub max_aliases: u32,
    /// Retired alias horizon retained per order (`>= 4`).
    pub max_aliases_per_order: u32,
    /// Maximum active execution ledger entries across the book.
    pub max_ledger_entries: u32,
    /// Maximum active execution ledger entries per order.
    pub max_execs_per_order: u32,
    /// Maximum seen-report fingerprints across the book.
    pub max_seen_reports: u32,
    /// Venue only: if `false` (default), ledger/seen-report exhaustion returns
    /// `LedgerCapacityExceeded`; if `true`, opts into eviction.
    pub allow_venue_ledger_eviction: bool,
    /// Venue only: if `true`, `ClientCancelRequest` also emits `EmitExecReport(PendingCancel)`.
    pub emit_pending_cancel_report: bool,
    /// Caller-supplied 128-bit seed for keyed open-addressing hash tables.
    pub hash_seed: [u8; 16],
}

impl RegistryConfig {
    /// Returns a sensible default configuration sized for `max_orders` orders.
    ///
    /// Sizes `max_aliases` to `max_orders * (3 + max_aliases_per_order)` (capped at
    /// [`MAX_CONFIG_ALIASES`]) so all `max_orders` live orders can sustain continuous
    /// replace churn and concurrent pending cancel/replace requests without exhausting
    /// the alias index.
    #[must_use]
    pub const fn for_orders(max_orders: u32, hash_seed: [u8; 16]) -> Self {
        let max_aliases_per_order: u32 = 4;
        // 1 active + 1 pending cancel + 1 pending replace + retired horizon per order.
        let desired_aliases = max_orders.saturating_mul(3 + max_aliases_per_order);
        let aliases = if desired_aliases > MAX_CONFIG_ALIASES {
            MAX_CONFIG_ALIASES
        } else {
            desired_aliases
        };
        let desired_ledger = max_orders.saturating_mul(4);
        let ledger = if desired_ledger > MAX_CONFIG_LEDGER_ENTRIES {
            MAX_CONFIG_LEDGER_ENTRIES
        } else {
            desired_ledger
        };
        Self {
            max_orders,
            max_aliases: aliases,
            max_aliases_per_order,
            max_ledger_entries: ledger,
            max_execs_per_order: 16,
            max_seen_reports: ledger,
            allow_venue_ledger_eviction: false,
            emit_pending_cancel_report: false,
            hash_seed,
        }
    }

    /// Validates configuration invariants for a venue registry.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if any capacity bound is violated.
    pub fn validate_venue(&self) -> Result<(), OrdstateError> {
        self.validate_common()?;
        if !self.allow_venue_ledger_eviction {
            if self.max_ledger_entries == 0 {
                return Err(OrdstateError::validation(
                    "venue max_ledger_entries must be >= 1 when eviction is disabled",
                ));
            }
            if self.max_seen_reports == 0 {
                return Err(OrdstateError::validation(
                    "venue max_seen_reports must be >= 1 when eviction is disabled",
                ));
            }
            if self.max_execs_per_order == 0 {
                return Err(OrdstateError::validation(
                    "venue max_execs_per_order must be >= 1 when eviction is disabled",
                ));
            }
        }
        Ok(())
    }

    /// Validates configuration invariants for a client registry.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if any capacity bound is violated.
    pub fn validate_client(&self) -> Result<(), OrdstateError> {
        self.validate_common()
    }

    fn validate_common(&self) -> Result<(), OrdstateError> {
        if self.max_orders == 0 {
            return Err(OrdstateError::validation("max_orders must be >= 1"));
        }
        if self.max_orders > MAX_CONFIG_ORDERS {
            return Err(OrdstateError::validation(
                "max_orders exceeds MAX_CONFIG_ORDERS (16777216)",
            ));
        }
        let min_aliases = self
            .max_orders
            .checked_mul(4)
            .ok_or_else(|| OrdstateError::validation("max_orders * 4 overflows u32"))?;
        if self.max_aliases < min_aliases {
            return Err(OrdstateError::validation(
                "max_aliases must be >= max_orders * 4",
            ));
        }
        if self.max_aliases > MAX_CONFIG_ALIASES {
            return Err(OrdstateError::validation(
                "max_aliases exceeds MAX_CONFIG_ALIASES (67108864)",
            ));
        }
        if self.max_aliases_per_order < 4 {
            return Err(OrdstateError::validation(
                "max_aliases_per_order must be >= 4",
            ));
        }
        if self.max_aliases_per_order > MAX_CONFIG_ALIASES_PER_ORDER {
            return Err(OrdstateError::validation(
                "max_aliases_per_order exceeds MAX_CONFIG_ALIASES_PER_ORDER (4096)",
            ));
        }
        let ring_slots = usize::try_from(self.max_orders)
            .ok()
            .and_then(|o| {
                usize::try_from(self.max_aliases_per_order)
                    .ok()
                    .and_then(|p| o.checked_mul(p))
            })
            .ok_or_else(|| {
                OrdstateError::validation("max_orders * max_aliases_per_order overflows")
            })?;
        if ring_slots > MAX_CONFIG_RETIRED_RING_SLOTS {
            return Err(OrdstateError::validation(
                "max_orders * max_aliases_per_order exceeds MAX_CONFIG_RETIRED_RING_SLOTS (67108864)",
            ));
        }
        if self.max_ledger_entries > MAX_CONFIG_LEDGER_ENTRIES {
            return Err(OrdstateError::validation(
                "max_ledger_entries exceeds MAX_CONFIG_LEDGER_ENTRIES (67108864)",
            ));
        }
        if self.max_seen_reports > MAX_CONFIG_SEEN_REPORTS {
            return Err(OrdstateError::validation(
                "max_seen_reports exceeds MAX_CONFIG_SEEN_REPORTS (67108864)",
            ));
        }
        Ok(())
    }
}
