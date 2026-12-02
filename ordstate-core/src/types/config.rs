//! Registry configuration and capacity validation.

use crate::error::OrdstateError;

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
    #[must_use]
    pub const fn for_orders(max_orders: u32, hash_seed: [u8; 16]) -> Self {
        let aliases = max_orders.saturating_mul(4);
        let ledger = max_orders.saturating_mul(4);
        Self {
            max_orders,
            max_aliases: aliases,
            max_aliases_per_order: 4,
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
        let min_aliases = self.max_orders.saturating_mul(4);
        if self.max_aliases < min_aliases {
            return Err(OrdstateError::validation(
                "max_aliases must be >= max_orders * 4",
            ));
        }
        if self.max_aliases_per_order < 4 {
            return Err(OrdstateError::validation(
                "max_aliases_per_order must be >= 4",
            ));
        }
        Ok(())
    }
}
