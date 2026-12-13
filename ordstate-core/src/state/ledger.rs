//! Book-wide execution ledger pool, immutable seen-report fingerprint table,
//! `O(1)` `ExecId` lookup index, and shared freshness barrier predicate.

use core::cmp::Ordering;

use crate::error::{MathError, StorageError};
use crate::state::order::OrderState;
use crate::storage::table::siphash_1_3;
use crate::types::fixed::{RawNotional, RawPrice, RawQty, pow10_i64, scaled_eq_i64};
use crate::types::ids::{ExecId, ObsBoundary, OrderKey};

/// Sentinel index meaning "no linked list node".
const NONE_IDX: u32 = u32::MAX;

/// Kind of execution/correction report recorded in [`SeenReportEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ReportKind {
    /// Execution fill (`ExecType::Trade`).
    Execution = 0,
    /// Trade cancel / bust (`ExecType::TradeCancel`).
    TradeCancel = 1,
    /// Trade correct (`ExecType::TradeCorrect`).
    TradeCorrect = 2,
}

/// Uniqueness scope for the `ExecId` hash index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExecIdScope {
    /// Registry-wide uniqueness (`VenueRegistry` — library is the authority).
    RegistryWide,
    /// Per-order uniqueness (`ClientRegistry` — avoids false conflicts across brokers/orders).
    PerOrder,
}

/// Compact 16-byte open-addressing bucket for the `ExecId` seen-report index.
///
/// Stores only the 64-bit keyed hash and the 32-bit `SeenSlot` index (`NONE_IDX` = empty);
/// key equality is verified against `seen_slots[slot].entry`, cutting index memory by ~5.5x.
#[derive(Debug, Clone, Copy)]
struct SeenIndexBucket {
    hash: u64,
    slot: u32,
}

impl SeenIndexBucket {
    const EMPTY: Self = Self {
        hash: 0,
        slot: NONE_IDX,
    };

    #[inline]
    const fn is_empty(self) -> bool {
        self.slot == NONE_IDX
    }
}

#[derive(Debug, Clone)]
struct SeenIndex {
    buckets: Vec<SeenIndexBucket>,
    mask: usize,
    len: usize,
    max_entries: usize,
    k0: u64,
    k1: u64,
}

impl SeenIndex {
    fn try_new(max_entries: usize, hash_seed: [u8; 16]) -> Result<Self, StorageError> {
        let mut lo = [0u8; 8];
        let mut hi = [0u8; 8];
        lo.copy_from_slice(&hash_seed[0..8]);
        hi.copy_from_slice(&hash_seed[8..16]);
        let k0 = u64::from_le_bytes(lo);
        let k1 = u64::from_le_bytes(hi);

        let table_cap = if max_entries == 0 {
            0
        } else {
            max_entries
                .checked_mul(2)
                .map(|n| n.max(4))
                .and_then(usize::checked_next_power_of_two)
                .ok_or(StorageError::LedgerCapacityExceeded {
                    resource: "seen_report_index",
                })?
        };

        let mut buckets = Vec::new();
        buckets
            .try_reserve_exact(table_cap)
            .map_err(|_| StorageError::LedgerCapacityExceeded {
                resource: "seen_report_index",
            })?;
        buckets.resize(table_cap, SeenIndexBucket::EMPTY);

        Ok(Self {
            buckets,
            mask: table_cap.saturating_sub(1),
            len: 0,
            max_entries,
            k0,
            k1,
        })
    }

    #[inline]
    fn hash_key(&self, scope: ExecIdScope, order_key: OrderKey, exec_id: ExecId) -> u64 {
        let h_id = siphash_1_3(self.k0, self.k1, exec_id.as_bytes());
        match scope {
            ExecIdScope::RegistryWide => h_id,
            ExecIdScope::PerOrder => {
                siphash_1_3(self.k0 ^ h_id, self.k1, &order_key.to_raw().to_le_bytes())
            }
        }
    }

    #[inline]
    fn entry_matches(
        slots: &[SeenSlot],
        slot: u32,
        scope: ExecIdScope,
        order_key: OrderKey,
        exec_id: ExecId,
    ) -> bool {
        let Some(entry) = slots.get(slot as usize).and_then(|s| s.entry.as_ref()) else {
            return false;
        };
        if entry.exec_id != exec_id {
            return false;
        }
        match scope {
            ExecIdScope::RegistryWide => true,
            ExecIdScope::PerOrder => entry.order_key == order_key,
        }
    }

    #[inline]
    fn get_hashed(
        &self,
        slots: &[SeenSlot],
        scope: ExecIdScope,
        order_key: OrderKey,
        exec_id: ExecId,
        hash: u64,
    ) -> Option<u32> {
        if self.buckets.is_empty() {
            return None;
        }
        let mut idx = (hash as usize) & self.mask;
        for _ in 0..self.buckets.len() {
            let &b = self.buckets.get(idx)?;
            if b.is_empty() {
                return None;
            }
            if b.hash == hash && Self::entry_matches(slots, b.slot, scope, order_key, exec_id) {
                return Some(b.slot);
            }
            idx = (idx + 1) & self.mask;
        }
        None
    }

    #[inline]
    fn insert_if_absent_hashed(
        &mut self,
        slots: &[SeenSlot],
        scope: ExecIdScope,
        order_key: OrderKey,
        exec_id: ExecId,
        new_slot: u32,
        hash: u64,
    ) -> Result<Option<u32>, StorageError> {
        if self.buckets.is_empty() {
            return Err(StorageError::CapacityExceeded {
                resource: "seen_report_exec_id_index",
            });
        }
        let mut idx = (hash as usize) & self.mask;
        for _ in 0..self.buckets.len() {
            let Some(&b) = self.buckets.get(idx) else {
                break;
            };
            if b.is_empty() {
                if self.len >= self.max_entries {
                    return Err(StorageError::CapacityExceeded {
                        resource: "seen_report_exec_id_index",
                    });
                }
                if let Some(cell) = self.buckets.get_mut(idx) {
                    *cell = SeenIndexBucket {
                        hash,
                        slot: new_slot,
                    };
                }
                self.len += 1;
                return Ok(None);
            }
            if b.hash == hash && Self::entry_matches(slots, b.slot, scope, order_key, exec_id) {
                return Ok(Some(b.slot));
            }
            idx = (idx + 1) & self.mask;
        }
        Err(StorageError::CapacityExceeded {
            resource: "seen_report_exec_id_index",
        })
    }

    #[inline]
    fn remove_slot_hashed(&mut self, slot: u32, hash: u64) -> bool {
        if self.buckets.is_empty() {
            return false;
        }
        let mut idx = (hash as usize) & self.mask;
        let mut found = None;
        for _ in 0..self.buckets.len() {
            let Some(&b) = self.buckets.get(idx) else {
                return false;
            };
            if b.is_empty() {
                return false;
            }
            if b.hash == hash && b.slot == slot {
                found = Some(idx);
                break;
            }
            idx = (idx + 1) & self.mask;
        }
        let Some(mut hole) = found else {
            return false;
        };
        if let Some(cell) = self.buckets.get_mut(hole) {
            *cell = SeenIndexBucket::EMPTY;
        }
        self.len -= 1;

        let mut cur = (hole + 1) & self.mask;
        for _ in 0..self.buckets.len() {
            let Some(&next_b) = self.buckets.get(cur) else {
                break;
            };
            if next_b.is_empty() {
                break;
            }
            let ideal = (next_b.hash as usize) & self.mask;
            let dist_cur = cur.wrapping_sub(ideal) & self.mask;
            let dist_hole = hole.wrapping_sub(ideal) & self.mask;
            if dist_hole < dist_cur {
                if let Some(dst) = self.buckets.get_mut(hole) {
                    *dst = next_b;
                }
                if let Some(src) = self.buckets.get_mut(cur) {
                    *src = SeenIndexBucket::EMPTY;
                }
                hole = cur;
            }
            cur = (cur + 1) & self.mask;
        }
        true
    }
}

/// Immutable seen-report fingerprint stored once in the book-wide pool.
///
/// Pinned while `pinned_refs > 0` (referenced by an active [`ExecEntry`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeenReportEntry {
    /// Owning order handle.
    pub order_key: OrderKey,
    /// Full 64-byte execution/report ID.
    pub exec_id: ExecId,
    /// Report kind (`Execution`, `TradeCancel`, `TradeCorrect`).
    pub kind: ReportKind,
    /// Target `ExecId` for `TradeCancel` / `TradeCorrect` (`None` for `Execution`).
    pub ref_exec_id: Option<ExecId>,
    /// Original immutable quantity mantissa.
    pub qty: RawQty,
    /// Original immutable quantity scale.
    pub qty_scale: u8,
    /// Original immutable price mantissa.
    pub px: RawPrice,
    /// Original immutable price scale.
    pub px_scale: u8,
    /// Reference count from active [`ExecEntry`] slots (`> 0` => pinned, non-evictable).
    pub pinned_refs: u8,
}

impl SeenReportEntry {
    /// Checks exact scaled payload equality (`1.2 == 1.20`) against an incoming report.
    #[inline]
    #[must_use]
    pub fn matches_fingerprint(
        &self,
        kind: ReportKind,
        ref_exec_id: Option<ExecId>,
        qty: RawQty,
        qty_scale: u8,
        px: RawPrice,
        px_scale: u8,
    ) -> bool {
        self.kind == kind
            && self.ref_exec_id == ref_exec_id
            && scaled_eq_i64(self.qty.get(), self.qty_scale, qty.get(), qty_scale)
            && scaled_eq_i64(self.px.get(), self.px_scale, px.get(), px_scale)
    }
}

/// Active execution ledger entry referencing pinned [`SeenReportEntry`] slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecEntry {
    /// Owning order handle.
    pub order_key: OrderKey,
    /// Pinned [`SeenReportEntry`] slot of the original fill report.
    pub orig_report_slot: u32,
    /// Pinned [`SeenReportEntry`] slot of the latest revision (initially equal to `orig_report_slot`).
    pub curr_report_slot: u32,
    /// Current active quantity at `order.acct_qty_scale` (`0` when busted).
    pub qty: RawQty,
    /// Current active price mantissa at `px_scale`.
    pub px: RawPrice,
    /// Current active price scale.
    pub px_scale: u8,
    /// Number of applied revisions (busts/corrects) on this execution.
    pub rev_count: u32,
    /// Highest broker revision number seen for this execution, if supplied.
    pub last_rev_num: Option<u64>,
    /// Set `true` on every authoritative snapshot anchor (even when `delta == 0`).
    pub pre_anchor_untrusted: bool,
    /// Whether this execution has been busted (`TradeCancel`).
    pub busted: bool,
}

#[derive(Debug, Clone, Copy)]
struct SeenSlot {
    entry: Option<SeenReportEntry>,
    hash: u64,
    exec_slot: u32,
    order_prev: u32,
    order_next: u32,
    evict_prev: u32,
    evict_next: u32,
    in_evict_queue: bool,
}

impl Default for SeenSlot {
    fn default() -> Self {
        Self {
            entry: None,
            hash: 0,
            exec_slot: NONE_IDX,
            order_prev: NONE_IDX,
            order_next: NONE_IDX,
            evict_prev: NONE_IDX,
            evict_next: NONE_IDX,
            in_evict_queue: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ExecSlot {
    entry: Option<ExecEntry>,
    anchor_epoch: u64,
    baseline_epoch: u64,
    baseline_ambiguous: bool,
    order_prev: u32,
    order_next: u32,
}

impl Default for ExecSlot {
    fn default() -> Self {
        Self {
            entry: None,
            anchor_epoch: 0,
            baseline_epoch: 0,
            baseline_ambiguous: false,
            order_prev: NONE_IDX,
            order_next: NONE_IDX,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct OrderLedgerHead {
    exec_head: u32,
    exec_tail: u32,
    exec_count: u32,
    seen_head: u32,
    seen_tail: u32,
    anchor_epoch: u64,
    baseline_epoch: u64,
}

impl Default for OrderLedgerHead {
    fn default() -> Self {
        Self {
            exec_head: NONE_IDX,
            exec_tail: NONE_IDX,
            exec_count: 0,
            seen_head: NONE_IDX,
            seen_tail: NONE_IDX,
            anchor_epoch: 0,
            baseline_epoch: 0,
        }
    }
}

/// Outcome of inserting a [`SeenReportEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeenAllocOutcome {
    /// Allocated slot index in the seen-report pool.
    pub slot: u32,
    /// If an unpinned report was evicted, the [`OrderKey`] whose `history_incomplete` must latch.
    pub evicted_order: Option<OrderKey>,
}

/// Outcome of inserting an [`ExecEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecAllocOutcome {
    /// Allocated slot index in the execution ledger pool.
    pub slot: u32,
    /// `true` if the order's own oldest [`ExecEntry`] was evicted (caller must latch `history_incomplete`).
    pub evicted_self: bool,
}

/// Book-wide fixed-capacity execution ledger and seen-report fingerprint pool.
#[derive(Debug, Clone)]
pub struct LedgerPool {
    scope: ExecIdScope,
    max_execs_per_order: u32,
    seen_slots: Vec<SeenSlot>,
    seen_free: Vec<u32>,
    seen_index: SeenIndex,
    evict_head: u32,
    evict_tail: u32,
    exec_slots: Vec<ExecSlot>,
    exec_free: Vec<u32>,
    per_order: Vec<OrderLedgerHead>,
}

impl LedgerPool {
    /// Pre-allocates the book-wide ledger and seen-report pools.
    ///
    /// # Panics
    /// Panics if allocation fails. Prefer [`Self::try_new`] for fallible construction.
    #[must_use]
    pub fn new(
        scope: ExecIdScope,
        max_orders: u32,
        max_ledger_entries: u32,
        max_execs_per_order: u32,
        max_seen_reports: u32,
        hash_seed: [u8; 16],
    ) -> Self {
        Self::try_new(
            scope,
            max_orders,
            max_ledger_entries,
            max_execs_per_order,
            max_seen_reports,
            hash_seed,
        )
        .expect("LedgerPool allocation failed")
    }

    /// Fallibly pre-allocates the book-wide ledger and seen-report pools.
    ///
    /// # Errors
    /// Returns [`StorageError::LedgerCapacityExceeded`] if capacity arithmetic overflows
    /// or backing allocation fails.
    pub fn try_new(
        scope: ExecIdScope,
        max_orders: u32,
        max_ledger_entries: u32,
        max_execs_per_order: u32,
        max_seen_reports: u32,
        hash_seed: [u8; 16],
    ) -> Result<Self, StorageError> {
        let mut idx_seed = hash_seed;
        idx_seed[0] ^= 0x3C;
        idx_seed[15] ^= 0xC3;

        let seen_cap = usize::try_from(max_seen_reports).map_err(|_| {
            StorageError::LedgerCapacityExceeded {
                resource: "seen_report_pool",
            }
        })?;
        let exec_cap = usize::try_from(max_ledger_entries).map_err(|_| {
            StorageError::LedgerCapacityExceeded {
                resource: "exec_ledger_pool",
            }
        })?;
        let orders_cap =
            usize::try_from(max_orders).map_err(|_| StorageError::LedgerCapacityExceeded {
                resource: "ledger_per_order",
            })?;

        let mut seen_free = Vec::new();
        seen_free.try_reserve_exact(seen_cap).map_err(|_| {
            StorageError::LedgerCapacityExceeded {
                resource: "seen_report_pool",
            }
        })?;
        for i in (0..max_seen_reports).rev() {
            seen_free.push(i);
        }

        let mut exec_free = Vec::new();
        exec_free.try_reserve_exact(exec_cap).map_err(|_| {
            StorageError::LedgerCapacityExceeded {
                resource: "exec_ledger_pool",
            }
        })?;
        for i in (0..max_ledger_entries).rev() {
            exec_free.push(i);
        }

        let mut seen_slots = Vec::new();
        seen_slots.try_reserve_exact(seen_cap).map_err(|_| {
            StorageError::LedgerCapacityExceeded {
                resource: "seen_report_pool",
            }
        })?;
        seen_slots.resize_with(seen_cap, SeenSlot::default);

        let mut exec_slots = Vec::new();
        exec_slots.try_reserve_exact(exec_cap).map_err(|_| {
            StorageError::LedgerCapacityExceeded {
                resource: "exec_ledger_pool",
            }
        })?;
        exec_slots.resize_with(exec_cap, ExecSlot::default);

        let mut per_order = Vec::new();
        per_order.try_reserve_exact(orders_cap).map_err(|_| {
            StorageError::LedgerCapacityExceeded {
                resource: "ledger_per_order",
            }
        })?;
        per_order.resize_with(orders_cap, OrderLedgerHead::default);

        let seen_index = SeenIndex::try_new(seen_cap, idx_seed)?;

        Ok(Self {
            scope,
            max_execs_per_order,
            seen_slots,
            seen_free,
            seen_index,
            evict_head: NONE_IDX,
            evict_tail: NONE_IDX,
            exec_slots,
            exec_free,
            per_order,
        })
    }

    /// Returns the number of free slots remaining in the book-wide seen-report pool.
    #[inline]
    #[must_use]
    pub fn seen_reports_remaining(&self) -> u32 {
        #[allow(clippy::cast_possible_truncation)]
        {
            self.seen_free.len() as u32
        }
    }

    /// Returns the number of free slots remaining in the book-wide execution ledger pool.
    #[inline]
    #[must_use]
    pub fn ledger_free_remaining(&self) -> u32 {
        #[allow(clippy::cast_possible_truncation)]
        {
            self.exec_free.len() as u32
        }
    }

    /// Returns `min(max_execs_per_order - order_exec_count, free_ledger_pool)` for `order_slot`.
    #[inline]
    #[must_use]
    pub fn ledger_remaining_share(&self, order_slot: u32) -> u32 {
        let used = self
            .per_order
            .get(order_slot as usize)
            .map_or(0, |h| h.exec_count);
        let per_order_rem = self.max_execs_per_order.saturating_sub(used);
        let pool_rem = self.ledger_free_remaining();
        if per_order_rem < pool_rem {
            per_order_rem
        } else {
            pool_rem
        }
    }

    /// Computes the keyed hash for `(order_key, exec_id)` for reuse across
    /// [`Self::lookup_seen_hashed`] and [`Self::alloc_seen_report_hashed`].
    #[inline]
    #[must_use]
    pub fn hash_seen_key(&self, order_key: OrderKey, exec_id: ExecId) -> u64 {
        self.seen_index.hash_key(self.scope, order_key, exec_id)
    }

    /// Looks up a seen report by `exec_id` in `O(1)` time.
    #[inline]
    #[must_use]
    pub fn lookup_seen(
        &self,
        order_key: OrderKey,
        exec_id: ExecId,
    ) -> Option<(u32, &SeenReportEntry)> {
        let hash = self.hash_seen_key(order_key, exec_id);
        self.lookup_seen_hashed(order_key, exec_id, hash)
    }

    /// Looks up a seen report by `exec_id` in `O(1)` time using a precomputed `hash`.
    #[inline]
    #[must_use]
    pub fn lookup_seen_hashed(
        &self,
        order_key: OrderKey,
        exec_id: ExecId,
        hash: u64,
    ) -> Option<(u32, &SeenReportEntry)> {
        let slot =
            self.seen_index
                .get_hashed(&self.seen_slots, self.scope, order_key, exec_id, hash)?;
        let entry = self.seen_slots.get(slot as usize)?.entry.as_ref()?;
        Some((slot, entry))
    }

    /// Returns `true` if the active [`ExecEntry`] at `exec_slot` predates an
    /// authoritative snapshot anchor on its owning order.
    #[inline]
    #[must_use]
    pub fn is_exec_pre_anchor_untrusted(&self, exec_slot: u32) -> bool {
        let Some(slot) = self.exec_slots.get(exec_slot as usize) else {
            return false;
        };
        let Some(entry) = slot.entry.as_ref() else {
            return false;
        };
        if entry.pre_anchor_untrusted {
            return true;
        }
        let cur_epoch = self
            .per_order
            .get(entry.order_key.slot_index() as usize)
            .map_or(0, |h| h.anchor_epoch);
        slot.anchor_epoch < cur_epoch
    }

    /// Returns `true` if the active [`ExecEntry`] at `exec_slot` was recorded before a
    /// `resets_cum_baseline` replace on its owning order (and is therefore included in
    /// `OrderState::cum_baseline`).
    #[inline]
    #[must_use]
    pub fn is_exec_in_baseline(&self, exec_slot: u32) -> bool {
        let Some(slot) = self.exec_slots.get(exec_slot as usize) else {
            return false;
        };
        let Some(entry) = slot.entry.as_ref() else {
            return false;
        };
        let cur_epoch = self
            .per_order
            .get(entry.order_key.slot_index() as usize)
            .map_or(0, |h| h.baseline_epoch);
        slot.baseline_epoch < cur_epoch
    }

    /// Returns `true` if the active [`ExecEntry`] at `exec_slot` was attributed to
    /// `OrderState::cum_baseline` without a proving pre-reset observation boundary (#161).
    #[inline]
    #[must_use]
    pub fn is_exec_baseline_ambiguous(&self, exec_slot: u32) -> bool {
        self.is_exec_in_baseline(exec_slot)
            && self
                .exec_slots
                .get(exec_slot as usize)
                .is_some_and(|s| s.baseline_ambiguous)
    }

    /// Returns a shared reference to a seen report by slot index.
    #[inline]
    #[must_use]
    pub fn get_seen(&self, slot: u32) -> Option<&SeenReportEntry> {
        self.seen_slots.get(slot as usize)?.entry.as_ref()
    }

    /// Returns a shared reference to an active [`ExecEntry`] by slot index.
    #[inline]
    #[must_use]
    pub fn get_exec(&self, slot: u32) -> Option<&ExecEntry> {
        self.exec_slots.get(slot as usize)?.entry.as_ref()
    }

    /// Returns a mutable reference to an active [`ExecEntry`] by slot index.
    #[inline]
    #[must_use]
    pub fn get_exec_mut(&mut self, slot: u32) -> Option<&mut ExecEntry> {
        self.exec_slots.get_mut(slot as usize)?.entry.as_mut()
    }

    /// Finds an active [`ExecEntry`] for `order_key` whose `orig_report_slot` or
    /// `curr_report_slot` matches `exec_ref_id` in `O(1)` time.
    ///
    /// Returns `Some((exec_slot, matched_orig_only))` where `matched_orig_only` is `true`
    /// if `exec_ref_id` matched `orig_report_slot` (and not `curr_report_slot` when revised).
    #[inline]
    #[must_use]
    pub fn find_exec_by_ref(
        &self,
        order_key: OrderKey,
        exec_ref_id: ExecId,
    ) -> Option<(u32, bool)> {
        let (target_seen_slot, _) = self.lookup_seen(order_key, exec_ref_id)?;
        let exec_slot = self.seen_slots.get(target_seen_slot as usize)?.exec_slot;
        if exec_slot == NONE_IDX {
            return None;
        }
        let entry = self.exec_slots.get(exec_slot as usize)?.entry.as_ref()?;
        if entry.order_key != order_key {
            return None;
        }
        if entry.curr_report_slot == target_seen_slot {
            return Some((exec_slot, false));
        }
        if entry.orig_report_slot == target_seen_slot {
            return Some((exec_slot, true));
        }
        None
    }

    /// Allocates and indexes a [`SeenReportEntry`].
    ///
    /// If the pool is full and `allow_eviction == true`, evicts the oldest unpinned
    /// report and returns its [`OrderKey`] in [`SeenAllocOutcome::evicted_order`].
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateExecId`] if already present, or
    /// [`StorageError::LedgerCapacityExceeded`] if no free or evictable slot exists.
    pub fn alloc_seen_report(
        &mut self,
        entry: SeenReportEntry,
        allow_eviction: bool,
    ) -> Result<SeenAllocOutcome, StorageError> {
        let hash = self.hash_seen_key(entry.order_key, entry.exec_id);
        self.alloc_seen_report_hashed(entry, allow_eviction, hash)
    }

    /// Returns `true` if allocating a seen-report + execution entry for `order_key` with
    /// `allow_eviction = true` will evict one of `order_key`'s own entries or fail capacity
    /// checks and therefore latch `history_incomplete = true` on `order_key` (#161).
    #[must_use]
    pub fn will_latch_history_incomplete_on_exec(&self, order_key: OrderKey) -> bool {
        if self.seen_free.is_empty() {
            if self.evict_head == NONE_IDX {
                return true;
            }
            if self
                .seen_slots
                .get(self.evict_head as usize)
                .and_then(|s| s.entry.as_ref())
                .is_some_and(|e| e.order_key == order_key)
            {
                return true;
            }
        }
        let order_count = self
            .per_order
            .get(order_key.slot_index() as usize)
            .map_or(0, |h| h.exec_count);
        order_count >= self.max_execs_per_order || self.exec_free.is_empty()
    }

    /// Allocates and indexes a [`SeenReportEntry`] using a precomputed `hash` from
    /// [`Self::hash_seen_key`], avoiding redundant SipHash computation.
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateExecId`] if already present, or
    /// [`StorageError::LedgerCapacityExceeded`] if no free or evictable slot exists.
    pub fn alloc_seen_report_hashed(
        &mut self,
        entry: SeenReportEntry,
        allow_eviction: bool,
        hash: u64,
    ) -> Result<SeenAllocOutcome, StorageError> {
        let mut evicted_order = None;
        let slot = if let Some(free) = self.seen_free.pop() {
            free
        } else {
            if self
                .seen_index
                .get_hashed(
                    &self.seen_slots,
                    self.scope,
                    entry.order_key,
                    entry.exec_id,
                    hash,
                )
                .is_some()
            {
                return Err(StorageError::DuplicateExecId);
            }
            if allow_eviction {
                let evict_slot = self.evict_head;
                if evict_slot == NONE_IDX {
                    return Err(StorageError::LedgerCapacityExceeded {
                        resource: "seen_reports",
                    });
                }
                evicted_order = self.free_seen_slot(evict_slot);
                self.seen_free
                    .pop()
                    .ok_or(StorageError::LedgerCapacityExceeded {
                        resource: "seen_reports",
                    })?
            } else {
                return Err(StorageError::LedgerCapacityExceeded {
                    resource: "seen_reports",
                });
            }
        };

        match self.seen_index.insert_if_absent_hashed(
            &self.seen_slots,
            self.scope,
            entry.order_key,
            entry.exec_id,
            slot,
            hash,
        ) {
            Ok(None) => {}
            Ok(Some(_)) => {
                self.seen_free.push(slot);
                return Err(StorageError::DuplicateExecId);
            }
            Err(e) => {
                self.seen_free.push(slot);
                return Err(e);
            }
        }

        if let Some(s) = self.seen_slots.get_mut(slot as usize) {
            *s = SeenSlot {
                entry: Some(entry),
                hash,
                exec_slot: NONE_IDX,
                order_prev: NONE_IDX,
                order_next: NONE_IDX,
                evict_prev: NONE_IDX,
                evict_next: NONE_IDX,
                in_evict_queue: false,
            };
        }
        self.link_seen_to_order(entry.order_key.slot_index(), slot);
        if entry.pinned_refs == 0 {
            self.push_evict_tail(slot);
        }

        Ok(SeenAllocOutcome {
            slot,
            evicted_order,
        })
    }

    /// Allocates an [`ExecEntry`] for `entry.order_key` and pins both `orig_report_slot`
    /// and `curr_report_slot`.
    ///
    /// If the order reached `max_execs_per_order` or the global pool is full and
    /// `allow_eviction == true`, evicts the order's **own** oldest [`ExecEntry`]
    /// (never another order's entry).
    ///
    /// # Errors
    /// Returns [`StorageError::LedgerCapacityExceeded`] if no slot can be acquired.
    pub fn alloc_exec_entry(
        &mut self,
        entry: ExecEntry,
        allow_eviction: bool,
    ) -> Result<ExecAllocOutcome, StorageError> {
        let order_slot = entry.order_key.slot_index();
        let order_count = self
            .per_order
            .get(order_slot as usize)
            .map_or(0, |h| h.exec_count);

        let needs_self_evict = order_count >= self.max_execs_per_order || self.exec_free.is_empty();
        let mut evicted_self = false;

        if needs_self_evict {
            if !allow_eviction || self.max_execs_per_order == 0 {
                return Err(StorageError::LedgerCapacityExceeded {
                    resource: "ledger_entries",
                });
            }
            let oldest = self
                .per_order
                .get(order_slot as usize)
                .map_or(NONE_IDX, |h| h.exec_head);
            if oldest == NONE_IDX {
                // Global pool is full and this order owns no entries to evict.
                return Err(StorageError::LedgerCapacityExceeded {
                    resource: "ledger_entries",
                });
            }
            self.free_exec_slot(oldest);
            evicted_self = true;
        }

        let slot = self
            .exec_free
            .pop()
            .ok_or(StorageError::LedgerCapacityExceeded {
                resource: "ledger_entries",
            })?;

        self.pin_seen(entry.orig_report_slot);
        self.pin_seen(entry.curr_report_slot);
        if let Some(s) = self.seen_slots.get_mut(entry.orig_report_slot as usize) {
            s.exec_slot = slot;
        }
        if let Some(s) = self.seen_slots.get_mut(entry.curr_report_slot as usize) {
            s.exec_slot = slot;
        }

        let (cur_epoch, cur_baseline_epoch) = self
            .per_order
            .get(order_slot as usize)
            .map_or((0, 0), |h| (h.anchor_epoch, h.baseline_epoch));
        if let Some(s) = self.exec_slots.get_mut(slot as usize) {
            *s = ExecSlot {
                entry: Some(entry),
                anchor_epoch: cur_epoch,
                baseline_epoch: cur_baseline_epoch,
                baseline_ambiguous: false,
                order_prev: NONE_IDX,
                order_next: NONE_IDX,
            };
        }
        self.link_exec_to_order(order_slot, slot);

        Ok(ExecAllocOutcome { slot, evicted_self })
    }

    /// Updates an [`ExecEntry`]'s `curr_report_slot`, unpinning the previous slot
    /// and pinning the new slot.
    pub fn update_exec_curr_report(&mut self, exec_slot: u32, new_report_slot: u32) {
        let (orig_slot, old_slot) = match self
            .exec_slots
            .get_mut(exec_slot as usize)
            .and_then(|s| s.entry.as_mut())
        {
            Some(e) => {
                let prev = e.curr_report_slot;
                e.curr_report_slot = new_report_slot;
                (e.orig_report_slot, prev)
            }
            None => return,
        };
        if old_slot != orig_slot
            && let Some(s) = self.seen_slots.get_mut(old_slot as usize)
            && s.exec_slot == exec_slot
        {
            s.exec_slot = NONE_IDX;
        }
        if let Some(s) = self.seen_slots.get_mut(new_report_slot as usize) {
            s.exec_slot = exec_slot;
        }
        self.pin_seen(new_report_slot);
        self.unpin_seen(old_slot);
    }

    /// Marks every active [`ExecEntry`] of `order_slot` as pre-anchor untrusted in `O(1)` time
    /// by advancing the order's anchor epoch.
    ///
    /// Called on every authoritative snapshot anchor (even when `delta == 0`).
    #[inline]
    pub fn mark_order_pre_anchor_untrusted(&mut self, order_slot: u32) {
        if let Some(h) = self.per_order.get_mut(order_slot as usize) {
            h.anchor_epoch = h.anchor_epoch.saturating_add(1);
        }
    }

    /// Marks every active [`ExecEntry`] of `order_slot` as covered by `cum_baseline` in `O(1)`
    /// time by advancing the order's baseline epoch.
    ///
    /// Called when `OnReplaced { resets_cum_baseline: true }` commits.
    #[inline]
    pub fn mark_order_baseline_reset(&mut self, order_slot: u32) {
        if let Some(h) = self.per_order.get_mut(order_slot as usize) {
            h.baseline_epoch = h.baseline_epoch.saturating_add(1);
        }
    }

    /// Marks a single active [`ExecEntry`] as covered by `cum_baseline` in `O(1)` time.
    ///
    /// Used when a late pre-reset execution arrives after `OnReplaced { resets_cum_baseline: true }`
    /// and fills into the pre-reset baseline deficit (`cum_accounted <= cum_baseline`).
    #[inline]
    pub fn mark_exec_in_baseline(&mut self, exec_slot: u32) {
        if let Some(s) = self.exec_slots.get_mut(exec_slot as usize)
            && let Some(entry) = s.entry.as_ref()
            && let Some(h) = self.per_order.get(entry.order_key.slot_index() as usize)
            && h.baseline_epoch > 0
        {
            s.baseline_epoch = h.baseline_epoch - 1;
            s.baseline_ambiguous = false;
        }
    }

    /// Marks a single active [`ExecEntry`] as ambiguously covered by `cum_baseline` in `O(1)` time.
    ///
    /// Used when a boundaryless fill arrives after `OnReplaced { resets_cum_baseline: true }`
    /// within the baseline deficit and cannot be distinguished from a post-reset fill (#161).
    #[inline]
    pub fn mark_exec_in_baseline_ambiguous(&mut self, exec_slot: u32) {
        if let Some(s) = self.exec_slots.get_mut(exec_slot as usize)
            && let Some(entry) = s.entry.as_ref()
            && let Some(h) = self.per_order.get(entry.order_key.slot_index() as usize)
            && h.baseline_epoch > 0
        {
            s.baseline_epoch = h.baseline_epoch - 1;
            s.baseline_ambiguous = true;
        }
    }

    /// Checks that widening all active [`ExecEntry`] quantities for `order_slot` by
    /// `qty_delta` decimal places will not overflow `i64`.
    ///
    /// # Errors
    /// Returns [`MathError::ScaleOutOfRange`] or [`MathError::ArithmeticOverflow`].
    pub fn preflight_widen_order_execs(
        &self,
        order_slot: u32,
        qty_delta: u8,
    ) -> Result<(), MathError> {
        if qty_delta == 0 {
            return Ok(());
        }
        let factor = pow10_i64(qty_delta)?;
        let mut cur = self
            .per_order
            .get(order_slot as usize)
            .map_or(NONE_IDX, |h| h.exec_head);
        while cur != NONE_IDX {
            if let Some(s) = self.exec_slots.get(cur as usize) {
                if let Some(e) = &s.entry {
                    e.qty
                        .get()
                        .checked_mul(factor)
                        .ok_or(MathError::ArithmeticOverflow { op: "widen_ledger" })?;
                }
                cur = s.order_next;
            } else {
                break;
            }
        }
        Ok(())
    }

    /// Commits widening of all active [`ExecEntry`] quantities for `order_slot` by `qty_delta`.
    ///
    /// Caller must run [`Self::preflight_widen_order_execs`] first so this cannot fail.
    pub fn commit_widen_order_execs(&mut self, order_slot: u32, qty_delta: u8) {
        if qty_delta == 0 {
            return;
        }
        let Ok(factor) = pow10_i64(qty_delta) else {
            return;
        };
        let mut cur = self
            .per_order
            .get(order_slot as usize)
            .map_or(NONE_IDX, |h| h.exec_head);
        while cur != NONE_IDX {
            if let Some(s) = self.exec_slots.get_mut(cur as usize) {
                if let Some(e) = s.entry.as_mut()
                    && let Some(w) = e.qty.get().checked_mul(factor)
                {
                    e.qty = RawQty(w);
                }
                cur = s.order_next;
            } else {
                break;
            }
        }
    }

    /// Computes the exact sum of active `qty * px` (at `acct_price_scale + acct_qty_scale`)
    /// across all non-busted [`ExecEntry`] rows of `order_slot` for invariant verification.
    ///
    /// # Errors
    /// Returns [`MathError`] on scale or arithmetic overflow.
    pub fn sum_order_notional(
        &self,
        order_slot: u32,
        acct_price_scale: u8,
    ) -> Result<RawNotional, MathError> {
        let mut total = RawNotional::ZERO;
        let mut cur = self
            .per_order
            .get(order_slot as usize)
            .map_or(NONE_IDX, |h| h.exec_head);
        while cur != NONE_IDX {
            let Some(s) = self.exec_slots.get(cur as usize) else {
                break;
            };
            if let Some(e) = &s.entry
                && !e.busted
                && e.qty.get() > 0
            {
                let px_delta = acct_price_scale.saturating_sub(e.px_scale);
                let term = e.qty.checked_mul_price(e.px)?.checked_widen(px_delta)?;
                total = total.checked_add(term)?;
            }
            cur = s.order_next;
        }
        Ok(total)
    }

    /// Removes all [`ExecEntry`] and [`SeenReportEntry`] rows belonging to `order_key`
    /// in expected `O(k)` time (where `k` is the order's entry count), without scanning
    /// the full pool or hash table.
    pub fn purge_order(&mut self, order_key: OrderKey) {
        let order_slot = order_key.slot_index();
        // 1. Free all ExecEntries (which unpins their SeenReportEntries).
        loop {
            let head = self
                .per_order
                .get(order_slot as usize)
                .map_or(NONE_IDX, |h| h.exec_head);
            if head == NONE_IDX {
                break;
            }
            self.free_exec_slot(head);
        }
        // 2. Free all SeenReportEntries for this order.
        loop {
            let head = self
                .per_order
                .get(order_slot as usize)
                .map_or(NONE_IDX, |h| h.seen_head);
            if head == NONE_IDX {
                break;
            }
            self.free_seen_slot(head);
        }
        if let Some(h) = self.per_order.get_mut(order_slot as usize) {
            h.anchor_epoch = 0;
            h.baseline_epoch = 0;
        }
    }

    fn pin_seen(&mut self, slot: u32) {
        let was_zero = match self
            .seen_slots
            .get_mut(slot as usize)
            .and_then(|s| s.entry.as_mut())
        {
            Some(e) => {
                let z = e.pinned_refs == 0;
                e.pinned_refs = e.pinned_refs.saturating_add(1);
                z
            }
            None => return,
        };
        if was_zero {
            self.unlink_evict(slot);
        }
    }

    fn unpin_seen(&mut self, slot: u32) {
        let now_zero = match self
            .seen_slots
            .get_mut(slot as usize)
            .and_then(|s| s.entry.as_mut())
        {
            Some(e) => {
                e.pinned_refs = e.pinned_refs.saturating_sub(1);
                e.pinned_refs == 0
            }
            None => return,
        };
        if now_zero {
            self.push_evict_tail(slot);
        }
    }

    fn free_exec_slot(&mut self, slot: u32) {
        let (order_slot, orig_slot, curr_slot) = {
            let Some(s) = self.exec_slots.get(slot as usize) else {
                return;
            };
            let Some(e) = s.entry else {
                return;
            };
            (
                e.order_key.slot_index(),
                e.orig_report_slot,
                e.curr_report_slot,
            )
        };
        self.unlink_exec_from_order(order_slot, slot);
        if let Some(s) = self.exec_slots.get_mut(slot as usize) {
            s.entry = None;
            s.anchor_epoch = 0;
        }
        if let Some(s) = self.seen_slots.get_mut(orig_slot as usize)
            && s.exec_slot == slot
        {
            s.exec_slot = NONE_IDX;
        }
        if let Some(s) = self.seen_slots.get_mut(curr_slot as usize)
            && s.exec_slot == slot
        {
            s.exec_slot = NONE_IDX;
        }
        self.exec_free.push(slot);
        self.unpin_seen(orig_slot);
        self.unpin_seen(curr_slot);
    }

    fn free_seen_slot(&mut self, slot: u32) -> Option<OrderKey> {
        let (entry, hash) = {
            let s = self.seen_slots.get(slot as usize)?;
            (s.entry?, s.hash)
        };
        self.unlink_evict(slot);
        self.unlink_seen_from_order(entry.order_key.slot_index(), slot);
        self.seen_index.remove_slot_hashed(slot, hash);
        if let Some(s) = self.seen_slots.get_mut(slot as usize) {
            s.entry = None;
            s.hash = 0;
            s.exec_slot = NONE_IDX;
        }
        self.seen_free.push(slot);
        Some(entry.order_key)
    }

    fn link_exec_to_order(&mut self, order_slot: u32, slot: u32) {
        let prev_tail = match self.per_order.get_mut(order_slot as usize) {
            Some(h) => {
                let pt = h.exec_tail;
                if h.exec_head == NONE_IDX {
                    h.exec_head = slot;
                }
                h.exec_tail = slot;
                h.exec_count += 1;
                pt
            }
            None => return,
        };
        if prev_tail != NONE_IDX
            && let Some(p) = self.exec_slots.get_mut(prev_tail as usize)
        {
            p.order_next = slot;
        }
        if let Some(s) = self.exec_slots.get_mut(slot as usize) {
            s.order_prev = prev_tail;
            s.order_next = NONE_IDX;
        }
    }

    fn unlink_exec_from_order(&mut self, order_slot: u32, slot: u32) {
        let (prev, next) = match self.exec_slots.get_mut(slot as usize) {
            Some(s) => {
                let p = s.order_prev;
                let n = s.order_next;
                s.order_prev = NONE_IDX;
                s.order_next = NONE_IDX;
                (p, n)
            }
            None => return,
        };
        if prev != NONE_IDX {
            if let Some(p) = self.exec_slots.get_mut(prev as usize) {
                p.order_next = next;
            }
        } else if let Some(h) = self.per_order.get_mut(order_slot as usize) {
            h.exec_head = next;
        }
        if next != NONE_IDX {
            if let Some(n) = self.exec_slots.get_mut(next as usize) {
                n.order_prev = prev;
            }
        } else if let Some(h) = self.per_order.get_mut(order_slot as usize) {
            h.exec_tail = prev;
        }
        if let Some(h) = self.per_order.get_mut(order_slot as usize) {
            h.exec_count = h.exec_count.saturating_sub(1);
        }
    }

    fn link_seen_to_order(&mut self, order_slot: u32, slot: u32) {
        let prev_tail = match self.per_order.get_mut(order_slot as usize) {
            Some(h) => {
                let pt = h.seen_tail;
                if h.seen_head == NONE_IDX {
                    h.seen_head = slot;
                }
                h.seen_tail = slot;
                pt
            }
            None => return,
        };
        if prev_tail != NONE_IDX
            && let Some(p) = self.seen_slots.get_mut(prev_tail as usize)
        {
            p.order_next = slot;
        }
        if let Some(s) = self.seen_slots.get_mut(slot as usize) {
            s.order_prev = prev_tail;
            s.order_next = NONE_IDX;
        }
    }

    fn unlink_seen_from_order(&mut self, order_slot: u32, slot: u32) {
        let (prev, next) = match self.seen_slots.get_mut(slot as usize) {
            Some(s) => {
                let p = s.order_prev;
                let n = s.order_next;
                s.order_prev = NONE_IDX;
                s.order_next = NONE_IDX;
                (p, n)
            }
            None => return,
        };
        if prev != NONE_IDX {
            if let Some(p) = self.seen_slots.get_mut(prev as usize) {
                p.order_next = next;
            }
        } else if let Some(h) = self.per_order.get_mut(order_slot as usize) {
            h.seen_head = next;
        }
        if next != NONE_IDX {
            if let Some(n) = self.seen_slots.get_mut(next as usize) {
                n.order_prev = prev;
            }
        } else if let Some(h) = self.per_order.get_mut(order_slot as usize) {
            h.seen_tail = prev;
        }
    }

    fn push_evict_tail(&mut self, slot: u32) {
        if self
            .seen_slots
            .get(slot as usize)
            .is_none_or(|s| s.in_evict_queue)
        {
            return;
        }
        let prev_tail = self.evict_tail;
        if self.evict_head == NONE_IDX {
            self.evict_head = slot;
        }
        self.evict_tail = slot;
        if prev_tail != NONE_IDX
            && let Some(p) = self.seen_slots.get_mut(prev_tail as usize)
        {
            p.evict_next = slot;
        }
        if let Some(s) = self.seen_slots.get_mut(slot as usize) {
            s.evict_prev = prev_tail;
            s.evict_next = NONE_IDX;
            s.in_evict_queue = true;
        }
    }

    fn unlink_evict(&mut self, slot: u32) {
        let (prev, next) = match self.seen_slots.get_mut(slot as usize) {
            Some(s) if s.in_evict_queue => {
                let p = s.evict_prev;
                let n = s.evict_next;
                s.evict_prev = NONE_IDX;
                s.evict_next = NONE_IDX;
                s.in_evict_queue = false;
                (p, n)
            }
            _ => return,
        };
        if prev != NONE_IDX {
            if let Some(p) = self.seen_slots.get_mut(prev as usize) {
                p.evict_next = next;
            }
        } else {
            self.evict_head = next;
        }
        if next != NONE_IDX {
            if let Some(n) = self.seen_slots.get_mut(next as usize) {
                n.evict_prev = prev;
            }
        } else {
            self.evict_tail = prev;
        }
    }
}

/// Shared post-anchor / `history_incomplete` symmetric freshness barrier used
/// identically by `OnExecution`, `OnTradeCancel`, and `OnTradeCorrect`.
///
/// Returns `true` if the incoming edge is proven fresh and may be applied.
#[inline]
#[must_use]
pub fn check_freshness_barrier(
    order: &OrderState,
    obs_boundary: Option<ObsBoundary>,
    freshness_proven: bool,
) -> bool {
    if !order.history_incomplete {
        return true;
    }
    if freshness_proven {
        return true;
    }
    if order.unbounded_anchor {
        // Boundaryless authoritative anchor occurred since last bounded cutover:
        // only explicit `freshness_proven == true` passes.
        return false;
    }

    let Some(b) = obs_boundary else {
        return false;
    };

    if let Some(c) = order.cutover {
        if !b.is_comparable(c) {
            return false;
        }
        let mut floor_seq = c.seq();
        if let Some(le) = order.last_exec_boundary
            && le.is_comparable(c)
            && le.seq() > floor_seq
        {
            floor_seq = le.seq();
        }
        b.seq() > floor_seq
    } else if let Some(le) = order.last_exec_boundary {
        b.is_comparable(le) && b.seq() > le.seq()
    } else {
        false
    }
}

/// Updates `order.export_boundary_uncertified` when an execution, bust, or
/// correction is applied. Must be called BEFORE [`advance_exec_boundary`].
///
/// The exported `obs_boundary` may advance past `order.cutover` only when every
/// applied execution-ledger mutation since the last bounded authoritative anchor
/// arrives contiguously (`seq == prev + 1`) in the same epoch. Any boundaryless
/// execution, cross-epoch execution, sequence gap, or execution without a prior
/// bounded cutover marks the export boundary uncertified so `export_order` emits
/// `obs_boundary: None` rather than risking double-counting or hiding missing
/// facts across adoption.
#[inline]
pub fn update_export_boundary_on_exec(order: &mut OrderState, obs_boundary: Option<ObsBoundary>) {
    if order.unbounded_anchor || order.export_boundary_uncertified {
        order.export_boundary_uncertified = true;
        return;
    }
    let Some(c) = order.cutover else {
        order.export_boundary_uncertified = true;
        return;
    };
    let current_floor = match order.last_exec_boundary {
        Some(le) if le.is_comparable(c) && le.seq() > c.seq() => le,
        _ => c,
    };
    let is_contiguous = obs_boundary.is_some_and(|b| {
        b.is_comparable(current_floor)
            && b.seq().get() == current_floor.seq().get().saturating_add(1)
    });
    if !is_contiguous {
        order.export_boundary_uncertified = true;
    }
}

/// Shared execution watermark advance called identically on `OnExecution`,
/// `OnTradeCancel`, and `OnTradeCorrect`.
///
/// Never regresses; ignores `obs_boundary == None`.
#[inline]
pub fn advance_exec_boundary(
    order: &mut OrderState,
    obs_boundary: Option<ObsBoundary>,
    accepted_cross_epoch: bool,
) {
    let Some(b) = obs_boundary else {
        return;
    };
    match order.last_exec_boundary {
        None => {
            order.last_exec_boundary = Some(b);
        }
        Some(cur) => match b.cmp_in_epoch(cur) {
            Some(Ordering::Greater) => {
                order.last_exec_boundary = Some(b);
            }
            Some(Ordering::Less | Ordering::Equal) => {}
            None => {
                if accepted_cross_epoch {
                    order.last_exec_boundary = Some(b);
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::enums::{AckState, ClosureState, OrdType, Side, TimeInForce};
    use crate::types::ids::{ClOrdId, InstrumentId, UserData};
    use crate::types::time::DeadlineRev;

    fn make_order() -> OrderState {
        OrderState {
            ack: AckState::Acknowledged,
            closure: ClosureState::Open,
            closure_source: None,
            instrument_id: InstrumentId::try_new(b"AAPL").expect("sym"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            accepted_price_scale: 2,
            accepted_qty_scale: 0,
            order_qty: RawQty(100),
            limit_px: Some(RawPrice(15000)),
            stop_px: None,
            expire_at: None,
            deadline_rev: DeadlineRev::INITIAL,
            is_triggered: false,
            exec_inst: crate::types::modifiers::ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: crate::types::modifiers::PriceSpec::None,
            last_restate_rev: 0,
            acct_price_scale: 2,
            acct_qty_scale: 0,
            cum_executed: RawQty(0),
            cum_adjustments: 0,
            cum_accounted: RawQty(0),
            notional: RawNotional::ZERO,
            cum_reported: RawQty(0),
            reported_leaves: None,
            reported_avg_px: None,
            pending_cancel: None,
            pending_replace: None,
            needs_reconciliation: false,
            history_incomplete: false,
            unbounded_anchor: false,
            adopted: false,
            exec_inst_conflict_reported: false,
            export_boundary_uncertified: false,
            cutover: None,
            last_exec_boundary: None,
            last_lifecycle_boundary: None,
            last_terms_boundary: None,
            last_snapshot_boundary: None,
            active_cl_ord_id: ClOrdId::try_new(b"O1").expect("id"),
            active_venue_order_id: None,
            cum_baseline: RawQty::ZERO,
            cum_baseline_reset_boundary: None,
            user_data: UserData(0),
        }
    }

    #[test]
    fn test_ledger_fingerprint_dedup_pinning_correction_chain_and_purge() {
        let mut pool = LedgerPool::new(ExecIdScope::PerOrder, 4, 8, 4, 8, [0x11; 16]);
        let k0 = OrderKey::try_new(0, 1).expect("k0");
        let e1 = ExecId::try_new(b"E1").expect("e1");
        let g1 = ExecId::try_new(b"G1").expect("g1");
        let h1 = ExecId::try_new(b"H1").expect("h1");

        // Record E1 = qty 3 @ 1.2 (scale 1)
        let r1 = pool
            .alloc_seen_report(
                SeenReportEntry {
                    order_key: k0,
                    exec_id: e1,
                    kind: ReportKind::Execution,
                    ref_exec_id: None,
                    qty: RawQty(3),
                    qty_scale: 0,
                    px: RawPrice(12),
                    px_scale: 1,
                    pinned_refs: 0,
                },
                false,
            )
            .expect("alloc r1");

        // Exact scaled equality: 1.2 == 1.20
        let (_, seen) = pool.lookup_seen(k0, e1).expect("found");
        assert!(seen.matches_fingerprint(
            ReportKind::Execution,
            None,
            RawQty(3),
            0,
            RawPrice(120),
            2
        ));
        assert!(!seen.matches_fingerprint(
            ReportKind::Execution,
            None,
            RawQty(4),
            0,
            RawPrice(120),
            2
        ));

        let ex1 = pool
            .alloc_exec_entry(
                ExecEntry {
                    order_key: k0,
                    orig_report_slot: r1.slot,
                    curr_report_slot: r1.slot,
                    qty: RawQty(3),
                    px: RawPrice(120),
                    px_scale: 2,
                    rev_count: 0,
                    last_rev_num: None,
                    pre_anchor_untrusted: false,
                    busted: false,
                },
                false,
            )
            .expect("alloc ex1");

        // Both orig and curr pin r1 -> pinned_refs == 2.
        assert_eq!(pool.get_seen(r1.slot).expect("seen").pinned_refs, 2);

        // Correct E1 -> G1 = qty 4 @ 1.25
        let rg1 = pool
            .alloc_seen_report(
                SeenReportEntry {
                    order_key: k0,
                    exec_id: g1,
                    kind: ReportKind::TradeCorrect,
                    ref_exec_id: Some(e1),
                    qty: RawQty(4),
                    qty_scale: 0,
                    px: RawPrice(125),
                    px_scale: 2,
                    pinned_refs: 0,
                },
                false,
            )
            .expect("alloc rg1");
        pool.update_exec_curr_report(ex1.slot, rg1.slot);
        assert_eq!(pool.get_seen(r1.slot).expect("seen").pinned_refs, 1);
        assert_eq!(pool.get_seen(rg1.slot).expect("seen").pinned_refs, 1);

        // Lookup by G1 finds curr_report_slot (matched_orig_only == false);
        // lookup by E1 finds orig_report_slot (matched_orig_only == true).
        assert_eq!(pool.find_exec_by_ref(k0, g1), Some((ex1.slot, false)));
        assert_eq!(pool.find_exec_by_ref(k0, e1), Some((ex1.slot, true)));

        // Bust G1 -> H1
        let rh1 = pool
            .alloc_seen_report(
                SeenReportEntry {
                    order_key: k0,
                    exec_id: h1,
                    kind: ReportKind::TradeCancel,
                    ref_exec_id: Some(g1),
                    qty: RawQty(0),
                    qty_scale: 0,
                    px: RawPrice(0),
                    px_scale: 0,
                    pinned_refs: 0,
                },
                false,
            )
            .expect("alloc rh1");
        pool.update_exec_curr_report(ex1.slot, rh1.slot);
        // rg1 is now unpinned (0), r1 (orig) and rh1 (curr) stay pinned (1 each).
        assert_eq!(pool.get_seen(rg1.slot).expect("seen").pinned_refs, 0);
        assert_eq!(pool.get_seen(r1.slot).expect("seen").pinned_refs, 1);
        assert_eq!(pool.get_seen(rh1.slot).expect("seen").pinned_refs, 1);

        // Pre-anchor untrusted marking.
        pool.mark_order_pre_anchor_untrusted(k0.slot_index());
        assert!(pool.is_exec_pre_anchor_untrusted(ex1.slot));

        // Purge cleans all slots in O(k).
        pool.purge_order(k0);
        assert_eq!(pool.ledger_free_remaining(), 8);
        assert_eq!(pool.seen_reports_remaining(), 8);
        assert!(pool.lookup_seen(k0, e1).is_none());
    }

    #[test]
    fn test_freshness_barrier_3_way_and_monotonic_advance() {
        let mut o = make_order();
        let b10 = ObsBoundary::try_new(1, 10).expect("b10");
        let b15 = ObsBoundary::try_new(1, 15).expect("b15");
        let b20 = ObsBoundary::try_new(1, 20).expect("b20");
        let e2 = ObsBoundary::try_new(2, 5).expect("e2");

        // Case 1: complete history -> always passes.
        assert!(check_freshness_barrier(&o, None, false));

        // Case 2: bounded cutover at (1, 15).
        o.history_incomplete = true;
        o.cutover = Some(b15);
        assert!(!check_freshness_barrier(&o, Some(b10), false));
        assert!(!check_freshness_barrier(&o, Some(b15), false));
        assert!(check_freshness_barrier(&o, Some(b20), false));
        assert!(!check_freshness_barrier(&o, Some(e2), false));
        assert!(check_freshness_barrier(&o, Some(e2), true));

        // Case 3: unbounded anchor -> ONLY freshness_proven passes.
        o.unbounded_anchor = true;
        assert!(!check_freshness_barrier(&o, Some(b20), false));
        assert!(check_freshness_barrier(&o, None, true));

        // Monotonic advance_exec_boundary.
        advance_exec_boundary(&mut o, Some(b15), false);
        assert_eq!(o.last_exec_boundary, Some(b15));
        advance_exec_boundary(&mut o, Some(b10), false);
        assert_eq!(o.last_exec_boundary, Some(b15));
        advance_exec_boundary(&mut o, Some(b20), false);
        assert_eq!(o.last_exec_boundary, Some(b20));
        advance_exec_boundary(&mut o, Some(e2), false);
        assert_eq!(o.last_exec_boundary, Some(b20));
        advance_exec_boundary(&mut o, Some(e2), true);
        assert_eq!(o.last_exec_boundary, Some(e2));
    }

    #[test]
    fn test_venue_reject_by_default_vs_client_self_eviction() {
        let mut venue_pool = LedgerPool::new(ExecIdScope::RegistryWide, 2, 1, 1, 1, [0x22; 16]);
        let k0 = OrderKey::try_new(0, 1).expect("k0");
        let e1 = ExecId::try_new(b"E1").expect("e1");
        let e2 = ExecId::try_new(b"E2").expect("e2");

        let r1 = venue_pool
            .alloc_seen_report(
                SeenReportEntry {
                    order_key: k0,
                    exec_id: e1,
                    kind: ReportKind::Execution,
                    ref_exec_id: None,
                    qty: RawQty(1),
                    qty_scale: 0,
                    px: RawPrice(100),
                    px_scale: 0,
                    pinned_refs: 0,
                },
                false,
            )
            .expect("first ok");
        assert_eq!(r1.evicted_order, None);

        // Second seen report rejected when allow_eviction == false.
        let err = venue_pool.alloc_seen_report(
            SeenReportEntry {
                order_key: k0,
                exec_id: e2,
                kind: ReportKind::Execution,
                ref_exec_id: None,
                qty: RawQty(1),
                qty_scale: 0,
                px: RawPrice(100),
                px_scale: 0,
                pinned_refs: 0,
            },
            false,
        );
        assert_eq!(
            err,
            Err(StorageError::LedgerCapacityExceeded {
                resource: "seen_reports"
            })
        );
    }
}
