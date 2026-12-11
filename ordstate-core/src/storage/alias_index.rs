//! Bounded, pinned alias index mapping `ClOrdId` and `VenueOrderId` namespaces
//! to live [`OrderKey`]s without per-call heap allocations.

use crate::error::StorageError;
use crate::storage::table::{OpenAddrTable, TableKey, siphash_1_3};
use crate::types::ids::{ClOrdId, ExtId, OrderKey, VenueOrderId};

impl TableKey for ExtId {
    #[inline]
    fn keyed_hash(&self, k0: u64, k1: u64) -> u64 {
        siphash_1_3(k0, k1, self.as_bytes())
    }
}

/// Which namespace an alias belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AliasNamespace {
    /// Client order / request ID (`ClOrdId`).
    ClOrdId,
    /// Venue-assigned order ID (`VenueOrderId`).
    VenueOrderId,
}

/// One alias mutation step in a client counterparty-fact commit sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasOp {
    /// Calls [`AliasIndex::bind_venue_order_id`].
    BindVenue(VenueOrderId),
    /// Calls [`AliasIndex::bind_extra_venue_order_id`].
    BindExtraVenue(VenueOrderId),
    /// Calls [`AliasIndex::rotate_active_cl_ord_id`].
    RotateActiveCl(ClOrdId),
    /// Calls [`AliasIndex::bind_extra_cl_ord_id`].
    BindExtraCl(ClOrdId),
    /// Calls [`AliasIndex::retire_pending_replace`].
    RetirePendingReplace,
    /// Calls [`AliasIndex::retire_pending_cancel`].
    RetirePendingCancel,
}

#[derive(Debug, Clone, Copy)]
struct RetiredNode {
    ns: AliasNamespace,
    id: ExtId,
}

/// Per-order fixed-capacity ring buffer of retired aliases (allocated once in a flat pool).
#[derive(Debug, Clone, Copy, Default)]
struct OrderAliasMeta {
    retired_head: u32,
    retired_len: u32,
    active_cl: Option<ClOrdId>,
    active_venue: Option<VenueOrderId>,
    pending_cancel: Option<ClOrdId>,
    pending_replace: Option<ClOrdId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AliasEntry {
    key: OrderKey,
    in_retired: bool,
}

impl AliasEntry {
    #[inline]
    const fn new(key: OrderKey) -> Self {
        Self {
            key,
            in_retired: false,
        }
    }
}

/// Dual-namespace alias index (`ClOrdId` and `VenueOrderId`) with active/pending pinning
/// and a configurable per-order retired alias horizon.
#[derive(Debug, Clone)]
pub struct AliasIndex {
    cl_table: OpenAddrTable<ExtId, AliasEntry>,
    venue_table: OpenAddrTable<ExtId, AliasEntry>,
    per_order: Vec<OrderAliasMeta>,
    retired_ring: Vec<Option<RetiredNode>>,
    max_aliases_per_order: usize,
}

impl AliasIndex {
    /// Pre-allocates the alias index for `max_orders`, `max_aliases` per namespace,
    /// and `max_aliases_per_order` retired aliases per order.
    ///
    /// # Panics
    /// Panics if capacity arithmetic overflows or allocation fails. Prefer [`Self::try_new`]
    /// for fallible construction from untrusted configuration.
    #[must_use]
    pub fn new(
        max_orders: u32,
        max_aliases: u32,
        max_aliases_per_order: u32,
        hash_seed: [u8; 16],
    ) -> Self {
        Self::try_new(max_orders, max_aliases, max_aliases_per_order, hash_seed)
            .expect("AliasIndex allocation failed")
    }

    /// Fallibly pre-allocates the alias index for `max_orders`, `max_aliases` per namespace,
    /// and `max_aliases_per_order` retired aliases per order.
    ///
    /// # Errors
    /// Returns [`StorageError::CapacityExceeded`] if capacity arithmetic overflows or
    /// backing allocation fails.
    pub fn try_new(
        max_orders: u32,
        max_aliases: u32,
        max_aliases_per_order: u32,
        hash_seed: [u8; 16],
    ) -> Result<Self, StorageError> {
        let mut venue_seed = hash_seed;
        venue_seed[0] ^= 0x5A;
        venue_seed[15] ^= 0xA5;

        let orders = usize::try_from(max_orders).map_err(|_| StorageError::CapacityExceeded {
            resource: "alias_index",
        })?;
        let per_order_cap =
            usize::try_from(max_aliases_per_order).map_err(|_| StorageError::CapacityExceeded {
                resource: "alias_index",
            })?;
        let aliases_cap =
            usize::try_from(max_aliases).map_err(|_| StorageError::CapacityExceeded {
                resource: "alias_index",
            })?;
        let ring_len = orders
            .checked_mul(per_order_cap)
            .ok_or(StorageError::CapacityExceeded {
                resource: "alias_index",
            })?;

        let mut per_order = Vec::new();
        per_order
            .try_reserve_exact(orders)
            .map_err(|_| StorageError::CapacityExceeded {
                resource: "alias_index",
            })?;
        per_order.resize_with(orders, OrderAliasMeta::default);

        let mut retired_ring = Vec::new();
        retired_ring
            .try_reserve_exact(ring_len)
            .map_err(|_| StorageError::CapacityExceeded {
                resource: "alias_index",
            })?;
        retired_ring.resize_with(ring_len, || None);

        let cl_table = OpenAddrTable::try_new(aliases_cap, hash_seed, "cl_ord_id_index")?;
        let venue_table = OpenAddrTable::try_new(aliases_cap, venue_seed, "venue_order_id_index")?;

        Ok(Self {
            cl_table,
            venue_table,
            per_order,
            retired_ring,
            max_aliases_per_order: per_order_cap,
        })
    }

    /// Computes the keyed hash for `ClOrdId` for reuse across resolve/bind calls.
    #[inline]
    #[must_use]
    pub fn hash_cl_ord_id(&self, id: &ClOrdId) -> u64 {
        self.cl_table.hash_key(id.as_ext_id())
    }

    /// Resolves a `ClOrdId` using a precomputed `hash` from [`Self::hash_cl_ord_id`].
    #[inline]
    #[must_use]
    pub fn resolve_cl_ord_id_hashed(&self, id: &ClOrdId, hash: u64) -> Option<OrderKey> {
        self.cl_table
            .get_hashed(id.as_ext_id(), hash)
            .map(|e| e.key)
    }

    /// Resolves a `ClOrdId` to its live [`OrderKey`].
    #[inline]
    #[must_use]
    pub fn resolve_cl_ord_id(&self, id: &ClOrdId) -> Option<OrderKey> {
        self.cl_table.get(id.as_ext_id()).map(|e| e.key)
    }

    /// Computes the keyed hash for `VenueOrderId` for reuse across resolve/bind calls.
    #[inline]
    #[must_use]
    pub fn hash_venue_order_id(&self, id: &VenueOrderId) -> u64 {
        self.venue_table.hash_key(id.as_ext_id())
    }

    /// Resolves a `VenueOrderId` using a precomputed `hash` from [`Self::hash_venue_order_id`].
    #[inline]
    #[must_use]
    pub fn resolve_venue_order_id_hashed(&self, id: &VenueOrderId, hash: u64) -> Option<OrderKey> {
        self.venue_table
            .get_hashed(id.as_ext_id(), hash)
            .map(|e| e.key)
    }

    /// Resolves a `VenueOrderId` to its live [`OrderKey`].
    #[inline]
    #[must_use]
    pub fn resolve_venue_order_id(&self, id: &VenueOrderId) -> Option<OrderKey> {
        self.venue_table.get(id.as_ext_id()).map(|e| e.key)
    }

    /// Returns `true` if `cl_table` has room for `additional` new entries.
    #[inline]
    #[must_use]
    pub const fn has_cl_capacity(&self, additional: usize) -> bool {
        self.cl_table.has_capacity_for(additional)
    }

    /// Returns `true` if `venue_table` has room for `additional` new entries.
    #[inline]
    #[must_use]
    pub const fn has_venue_capacity(&self, additional: usize) -> bool {
        self.venue_table.has_capacity_for(additional)
    }

    /// Returns the number of live `ClOrdId` entries.
    #[inline]
    #[must_use]
    pub const fn cl_len(&self) -> usize {
        self.cl_table.len()
    }

    /// Returns the number of live `VenueOrderId` entries.
    #[inline]
    #[must_use]
    pub const fn venue_len(&self) -> usize {
        self.venue_table.len()
    }

    /// Returns `true` if `key` currently has an active `ClOrdId` registered in `per_order`.
    #[inline]
    #[must_use]
    pub fn has_active_cl_ord_id(&self, key: OrderKey) -> bool {
        self.per_order
            .get(key.slot_index() as usize)
            .is_some_and(|m| m.active_cl.is_some())
    }

    /// Dry-runs a sequence of [`AliasOp`]s on `key` without mutating `self`.
    ///
    /// Returns `true` if any operation in `ops` would fail with
    /// [`StorageError::CapacityExceeded`], accounting for active rotations,
    /// pending retirements, and per-order retired-ring evictions in exact commit order.
    #[must_use]
    pub fn would_exceed_capacity(&self, key: OrderKey, ops: &[AliasOp]) -> bool {
        if ops.is_empty() {
            return false;
        }
        let mut v_ops = 0usize;
        let mut c_ops = 0usize;
        for op in ops {
            match op {
                AliasOp::BindVenue(_) | AliasOp::BindExtraVenue(_) => v_ops += 1,
                AliasOp::RotateActiveCl(_) | AliasOp::BindExtraCl(_) => c_ops += 1,
                AliasOp::RetirePendingReplace | AliasOp::RetirePendingCancel => {}
            }
        }
        // Fast path: when both tables have enough free slots for the worst case
        // without relying on any eviction, no op can hit capacity.
        if self.has_venue_capacity(v_ops) && self.has_cl_capacity(c_ops) {
            return false;
        }

        let slot = key.slot_index() as usize;
        let Some(&mut_meta) = self.per_order.get(slot) else {
            return false;
        };
        let mut meta = mut_meta;
        let mut cl_free = self.cl_table.free_len();
        let mut venue_free = self.venue_table.free_len();
        let cap = self.max_aliases_per_order;
        let base = slot * cap;

        // Stack-allocated virtual overlays for ring writes and table insertions/removals.
        // Every counterparty-fact handler issues at most 6 alias ops.
        let mut ring_overrides: [(usize, Option<RetiredNode>); 8] = [(0, None); 8];
        let mut ring_ov_len = 0usize;
        // `Some(in_retired)` = present and owned by `key`; `None` = removed.
        let mut table_journal: [Option<(AliasNamespace, ExtId, Option<bool>)>; 16] = [None; 16];
        let mut journal_len = 0usize;

        let lookup_entry = |ns: AliasNamespace,
                            ext: ExtId,
                            journal: &[Option<(AliasNamespace, ExtId, Option<bool>)>],
                            jlen: usize|
         -> Option<AliasEntry> {
            for i in (0..jlen).rev() {
                if let Some(Some((jns, jid, state))) = journal.get(i)
                    && *jns == ns
                    && *jid == ext
                {
                    return state.map(|in_retired| AliasEntry { key, in_retired });
                }
            }
            match ns {
                AliasNamespace::ClOrdId => self.cl_table.get(&ext),
                AliasNamespace::VenueOrderId => self.venue_table.get(&ext),
            }
        };

        let lookup = |ns: AliasNamespace,
                      ext: ExtId,
                      journal: &[Option<(AliasNamespace, ExtId, Option<bool>)>],
                      jlen: usize|
         -> Option<OrderKey> {
            lookup_entry(ns, ext, journal, jlen).map(|e| e.key)
        };

        let push_journal = |journal: &mut [Option<(AliasNamespace, ExtId, Option<bool>)>; 16],
                            jlen: &mut usize,
                            ns: AliasNamespace,
                            ext: ExtId,
                            state: Option<bool>| {
            if let Some(slot_ref) = journal.get_mut(*jlen) {
                *slot_ref = Some((ns, ext, state));
                *jlen += 1;
            }
        };

        let sim_push_retired = |meta: &mut OrderAliasMeta,
                                cl_free: &mut usize,
                                venue_free: &mut usize,
                                ring_overrides: &mut [(usize, Option<RetiredNode>); 8],
                                ring_ov_len: &mut usize,
                                journal: &mut [Option<(AliasNamespace, ExtId, Option<bool>)>;
                                         16],
                                jlen: &mut usize,
                                ns: AliasNamespace,
                                id: ExtId| {
            if cap == 0 {
                if lookup(ns, id, journal, *jlen) == Some(key) {
                    match ns {
                        AliasNamespace::ClOrdId => *cl_free += 1,
                        AliasNamespace::VenueOrderId => *venue_free += 1,
                    }
                    push_journal(journal, jlen, ns, id, None);
                }
                return;
            }
            let still_pinned = match ns {
                AliasNamespace::ClOrdId => {
                    meta.active_cl.map(|x| *x.as_ext_id()) == Some(id)
                        || meta.pending_cancel.map(|x| *x.as_ext_id()) == Some(id)
                        || meta.pending_replace.map(|x| *x.as_ext_id()) == Some(id)
                }
                AliasNamespace::VenueOrderId => {
                    meta.active_venue.map(|x| *x.as_ext_id()) == Some(id)
                }
            };
            if still_pinned {
                return;
            }

            // O(1) duplicate check: skip if already tracked in the retired ring.
            match lookup_entry(ns, id, journal, *jlen) {
                Some(entry) if entry.key == key && entry.in_retired => return,
                Some(entry) if entry.key == key => {
                    push_journal(journal, jlen, ns, id, Some(true));
                }
                _ => return,
            }

            let write_pos = if (meta.retired_len as usize) < cap {
                let pos = ((meta.retired_head as usize) + (meta.retired_len as usize)) % cap;
                meta.retired_len += 1;
                pos
            } else {
                let pos = meta.retired_head as usize;
                #[allow(clippy::cast_possible_truncation)]
                {
                    meta.retired_head = ((pos + 1) % cap) as u32;
                }
                let mut evicted = self.retired_ring.get(base + pos).copied().flatten();
                for i in (0..*ring_ov_len).rev() {
                    if let Some(&(ov_pos, ov_node)) = ring_overrides.get(i)
                        && ov_pos == pos
                    {
                        evicted = ov_node;
                        break;
                    }
                }
                if let Some(ev) = evicted {
                    let evicted_pinned = match ev.ns {
                        AliasNamespace::ClOrdId => {
                            meta.active_cl.map(|x| *x.as_ext_id()) == Some(ev.id)
                                || meta.pending_cancel.map(|x| *x.as_ext_id()) == Some(ev.id)
                                || meta.pending_replace.map(|x| *x.as_ext_id()) == Some(ev.id)
                        }
                        AliasNamespace::VenueOrderId => {
                            meta.active_venue.map(|x| *x.as_ext_id()) == Some(ev.id)
                        }
                    };
                    if evicted_pinned {
                        if lookup(ev.ns, ev.id, journal, *jlen) == Some(key) {
                            push_journal(journal, jlen, ev.ns, ev.id, Some(false));
                        }
                    } else if lookup(ev.ns, ev.id, journal, *jlen) == Some(key) {
                        match ev.ns {
                            AliasNamespace::ClOrdId => *cl_free += 1,
                            AliasNamespace::VenueOrderId => *venue_free += 1,
                        }
                        push_journal(journal, jlen, ev.ns, ev.id, None);
                    }
                }
                pos
            };

            if let Some(ov_slot) = ring_overrides.get_mut(*ring_ov_len) {
                *ov_slot = (write_pos, Some(RetiredNode { ns, id }));
                *ring_ov_len += 1;
            }
        };

        for &op in ops {
            match op {
                AliasOp::BindVenue(vid) => {
                    let ext = *vid.as_ext_id();
                    match lookup(
                        AliasNamespace::VenueOrderId,
                        ext,
                        &table_journal,
                        journal_len,
                    ) {
                        Some(existing) if existing != key => {
                            // DuplicateVenueOrderId (not capacity): no mutation.
                            continue;
                        }
                        Some(_) => {}
                        None => {
                            if venue_free == 0 {
                                return true;
                            }
                            venue_free -= 1;
                            push_journal(
                                &mut table_journal,
                                &mut journal_len,
                                AliasNamespace::VenueOrderId,
                                ext,
                                Some(false),
                            );
                        }
                    }
                    let prev = meta.active_venue.replace(vid).filter(|p| *p != vid);
                    if let Some(old) = prev {
                        sim_push_retired(
                            &mut meta,
                            &mut cl_free,
                            &mut venue_free,
                            &mut ring_overrides,
                            &mut ring_ov_len,
                            &mut table_journal,
                            &mut journal_len,
                            AliasNamespace::VenueOrderId,
                            *old.as_ext_id(),
                        );
                    }
                }
                AliasOp::BindExtraVenue(vid) => {
                    let ext = *vid.as_ext_id();
                    match lookup(
                        AliasNamespace::VenueOrderId,
                        ext,
                        &table_journal,
                        journal_len,
                    ) {
                        Some(_) => {}
                        None => {
                            if venue_free == 0 {
                                return true;
                            }
                            venue_free -= 1;
                            push_journal(
                                &mut table_journal,
                                &mut journal_len,
                                AliasNamespace::VenueOrderId,
                                ext,
                                Some(false),
                            );
                            sim_push_retired(
                                &mut meta,
                                &mut cl_free,
                                &mut venue_free,
                                &mut ring_overrides,
                                &mut ring_ov_len,
                                &mut table_journal,
                                &mut journal_len,
                                AliasNamespace::VenueOrderId,
                                ext,
                            );
                        }
                    }
                }
                AliasOp::RotateActiveCl(new_active) => {
                    let ext = *new_active.as_ext_id();
                    match lookup(AliasNamespace::ClOrdId, ext, &table_journal, journal_len) {
                        Some(existing) if existing != key => {
                            // DuplicateClOrdId (not capacity): no mutation.
                            continue;
                        }
                        Some(_) => {}
                        None => {
                            if cl_free == 0 {
                                return true;
                            }
                            cl_free -= 1;
                            push_journal(
                                &mut table_journal,
                                &mut journal_len,
                                AliasNamespace::ClOrdId,
                                ext,
                                Some(false),
                            );
                        }
                    }
                    if meta.pending_replace == Some(new_active) {
                        meta.pending_replace = None;
                    }
                    let prev = meta
                        .active_cl
                        .replace(new_active)
                        .filter(|p| *p != new_active);
                    if let Some(old) = prev {
                        sim_push_retired(
                            &mut meta,
                            &mut cl_free,
                            &mut venue_free,
                            &mut ring_overrides,
                            &mut ring_ov_len,
                            &mut table_journal,
                            &mut journal_len,
                            AliasNamespace::ClOrdId,
                            *old.as_ext_id(),
                        );
                    }
                }
                AliasOp::BindExtraCl(cl) => {
                    let ext = *cl.as_ext_id();
                    match lookup(AliasNamespace::ClOrdId, ext, &table_journal, journal_len) {
                        Some(_) => {}
                        None => {
                            if cl_free == 0 {
                                return true;
                            }
                            cl_free -= 1;
                            push_journal(
                                &mut table_journal,
                                &mut journal_len,
                                AliasNamespace::ClOrdId,
                                ext,
                                Some(false),
                            );
                            sim_push_retired(
                                &mut meta,
                                &mut cl_free,
                                &mut venue_free,
                                &mut ring_overrides,
                                &mut ring_ov_len,
                                &mut table_journal,
                                &mut journal_len,
                                AliasNamespace::ClOrdId,
                                ext,
                            );
                        }
                    }
                }
                AliasOp::RetirePendingReplace => {
                    if let Some(id) = meta.pending_replace.take() {
                        sim_push_retired(
                            &mut meta,
                            &mut cl_free,
                            &mut venue_free,
                            &mut ring_overrides,
                            &mut ring_ov_len,
                            &mut table_journal,
                            &mut journal_len,
                            AliasNamespace::ClOrdId,
                            *id.as_ext_id(),
                        );
                    }
                }
                AliasOp::RetirePendingCancel => {
                    if let Some(id) = meta.pending_cancel.take() {
                        sim_push_retired(
                            &mut meta,
                            &mut cl_free,
                            &mut venue_free,
                            &mut ring_overrides,
                            &mut ring_ov_len,
                            &mut table_journal,
                            &mut journal_len,
                            AliasNamespace::ClOrdId,
                            *id.as_ext_id(),
                        );
                    }
                }
            }
        }

        false
    }

    /// Binds and pins the initial active `ClOrdId` for a newly allocated order.
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateClOrdId`] if already bound to any order,
    /// or [`StorageError::CapacityExceeded`] if the `ClOrdId` table is full.
    pub fn bind_initial_cl_ord_id(
        &mut self,
        key: OrderKey,
        id: ClOrdId,
    ) -> Result<(), StorageError> {
        let hash = self.hash_cl_ord_id(&id);
        self.bind_initial_cl_ord_id_hashed(key, id, hash)
    }

    /// Binds and pins the initial active `ClOrdId` using a precomputed `hash`.
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateClOrdId`] if already bound to any order,
    /// or [`StorageError::CapacityExceeded`] if the `ClOrdId` table is full.
    pub fn bind_initial_cl_ord_id_hashed(
        &mut self,
        key: OrderKey,
        id: ClOrdId,
        hash: u64,
    ) -> Result<(), StorageError> {
        let ext = *id.as_ext_id();
        if self
            .cl_table
            .insert_if_absent_hashed(ext, AliasEntry::new(key), hash)?
            .is_some()
        {
            return Err(StorageError::DuplicateClOrdId);
        }
        if let Some(meta) = self.per_order.get_mut(key.slot_index() as usize) {
            *meta = OrderAliasMeta {
                active_cl: Some(id),
                ..OrderAliasMeta::default()
            };
        }
        Ok(())
    }

    /// Pins a pending cancel `ClOrdId` for `key`.
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateClOrdId`] if already bound, or [`StorageError::CapacityExceeded`].
    pub fn pin_pending_cancel(&mut self, key: OrderKey, id: ClOrdId) -> Result<(), StorageError> {
        let ext = *id.as_ext_id();
        let hash = self.cl_table.hash_key(&ext);
        if self
            .cl_table
            .insert_if_absent_hashed(ext, AliasEntry::new(key), hash)?
            .is_some()
        {
            return Err(StorageError::DuplicateClOrdId);
        }
        if let Some(meta) = self.per_order.get_mut(key.slot_index() as usize) {
            meta.pending_cancel = Some(id);
        }
        Ok(())
    }

    /// Retires the pending cancel `ClOrdId` for `key` (moving it into the retired ring).
    pub fn retire_pending_cancel(&mut self, key: OrderKey) {
        let Some(id) = self
            .per_order
            .get_mut(key.slot_index() as usize)
            .and_then(|m| m.pending_cancel.take())
        else {
            return;
        };
        self.push_retired(key, AliasNamespace::ClOrdId, *id.as_ext_id());
    }

    /// Pins a pending replace `ClOrdId` for `key`.
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateClOrdId`] if already bound, or [`StorageError::CapacityExceeded`].
    pub fn pin_pending_replace(&mut self, key: OrderKey, id: ClOrdId) -> Result<(), StorageError> {
        let ext = *id.as_ext_id();
        let hash = self.cl_table.hash_key(&ext);
        if self
            .cl_table
            .insert_if_absent_hashed(ext, AliasEntry::new(key), hash)?
            .is_some()
        {
            return Err(StorageError::DuplicateClOrdId);
        }
        if let Some(meta) = self.per_order.get_mut(key.slot_index() as usize) {
            meta.pending_replace = Some(id);
        }
        Ok(())
    }

    /// Retires the pending replace `ClOrdId` (on reject/cancel) without promoting it to active.
    pub fn retire_pending_replace(&mut self, key: OrderKey) {
        let Some(id) = self
            .per_order
            .get_mut(key.slot_index() as usize)
            .and_then(|m| m.pending_replace.take())
        else {
            return;
        };
        self.push_retired(key, AliasNamespace::ClOrdId, *id.as_ext_id());
    }

    /// Rotates `active_cl_ord_id` to `new_active` (retiring the previous active ID).
    ///
    /// If `new_active` was already pinned as `pending_replace` or already bound to `key`,
    /// it is promoted cleanly without a duplicate error.
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateClOrdId`] if bound to a different order, or
    /// [`StorageError::CapacityExceeded`] if the table is full.
    pub fn rotate_active_cl_ord_id(
        &mut self,
        key: OrderKey,
        new_active: ClOrdId,
    ) -> Result<(), StorageError> {
        let ext = *new_active.as_ext_id();
        let hash = self.cl_table.hash_key(&ext);
        if let Some(existing) =
            self.cl_table
                .insert_if_absent_hashed(ext, AliasEntry::new(key), hash)?
            && existing.key != key
        {
            return Err(StorageError::DuplicateClOrdId);
        }
        let prev_active = if let Some(meta) = self.per_order.get_mut(key.slot_index() as usize) {
            if meta.pending_replace == Some(new_active) {
                meta.pending_replace = None;
            }
            let prev = meta.active_cl.replace(new_active);
            prev.filter(|p| *p != new_active)
        } else {
            None
        };
        if let Some(old) = prev_active {
            self.push_retired(key, AliasNamespace::ClOrdId, *old.as_ext_id());
        }
        Ok(())
    }

    /// Binds or rotates `active_venue_order_id` for `key` (retiring any previous `VenueOrderId`).
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateVenueOrderId`] if bound to a different order,
    /// or [`StorageError::CapacityExceeded`] if the table is full.
    pub fn bind_venue_order_id(
        &mut self,
        key: OrderKey,
        id: VenueOrderId,
    ) -> Result<(), StorageError> {
        let hash = self.hash_venue_order_id(&id);
        self.bind_venue_order_id_hashed(key, id, hash)
    }

    /// Binds or rotates `active_venue_order_id` using a precomputed `hash`.
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateVenueOrderId`] if bound to a different order,
    /// or [`StorageError::CapacityExceeded`] if the table is full.
    pub fn bind_venue_order_id_hashed(
        &mut self,
        key: OrderKey,
        id: VenueOrderId,
        hash: u64,
    ) -> Result<(), StorageError> {
        let ext = *id.as_ext_id();
        if let Some(existing) =
            self.venue_table
                .insert_if_absent_hashed(ext, AliasEntry::new(key), hash)?
            && existing.key != key
        {
            return Err(StorageError::DuplicateVenueOrderId);
        }
        let prev_venue = if let Some(meta) = self.per_order.get_mut(key.slot_index() as usize) {
            let prev = meta.active_venue.replace(id);
            prev.filter(|p| *p != id)
        } else {
            None
        };
        if let Some(old) = prev_venue {
            self.push_retired(key, AliasNamespace::VenueOrderId, *old.as_ext_id());
        }
        Ok(())
    }

    /// Checks whether a `ClOrdId` or `VenueOrderId` collides with a *different* live order.
    ///
    /// Returns `Some(colliding_order_key)` on collision, `None` otherwise.
    #[inline]
    #[must_use]
    pub fn check_collision(
        &self,
        expected_key: OrderKey,
        cl_ord_id: Option<&ClOrdId>,
        venue_order_id: Option<&VenueOrderId>,
    ) -> Option<(OrderKey, ExtId)> {
        if let Some(cl) = cl_ord_id
            && let Some(other) = self.cl_table.get(cl.as_ext_id())
            && other.key != expected_key
        {
            return Some((other.key, *cl.as_ext_id()));
        }
        if let Some(vid) = venue_order_id
            && let Some(other) = self.venue_table.get(vid.as_ext_id())
            && other.key != expected_key
        {
            return Some((other.key, *vid.as_ext_id()));
        }
        None
    }

    /// Binds an optional `ClOrdId` as a retired alias for `key` if not already bound.
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateClOrdId`] if bound to a different order, or
    /// [`StorageError::CapacityExceeded`] if the table is full.
    pub fn bind_extra_cl_ord_id(&mut self, key: OrderKey, id: ClOrdId) -> Result<(), StorageError> {
        let ext = *id.as_ext_id();
        let hash = self.cl_table.hash_key(&ext);
        match self
            .cl_table
            .insert_if_absent_hashed(ext, AliasEntry::new(key), hash)?
        {
            Some(existing) if existing.key != key => Err(StorageError::DuplicateClOrdId),
            Some(_) => Ok(()),
            None => {
                self.push_retired(key, AliasNamespace::ClOrdId, ext);
                Ok(())
            }
        }
    }

    /// Binds an optional `VenueOrderId` as a retired alias for `key` if not already bound,
    /// without rotating the pinned `active_venue_order_id`.
    ///
    /// # Errors
    /// Returns [`StorageError::DuplicateVenueOrderId`] if bound to a different order, or
    /// [`StorageError::CapacityExceeded`] if the table is full.
    pub fn bind_extra_venue_order_id(
        &mut self,
        key: OrderKey,
        id: VenueOrderId,
    ) -> Result<(), StorageError> {
        let ext = *id.as_ext_id();
        let hash = self.venue_table.hash_key(&ext);
        match self
            .venue_table
            .insert_if_absent_hashed(ext, AliasEntry::new(key), hash)?
        {
            Some(existing) if existing.key != key => Err(StorageError::DuplicateVenueOrderId),
            Some(_) => Ok(()),
            None => {
                self.push_retired(key, AliasNamespace::VenueOrderId, ext);
                Ok(())
            }
        }
    }

    /// Removes `id` from `ns` only if the lookup table still maps it to `owner`.
    #[inline]
    fn remove_if_owner(&mut self, ns: AliasNamespace, id: &ExtId, owner: OrderKey) {
        match ns {
            AliasNamespace::ClOrdId => {
                if self.cl_table.get(id).is_some_and(|e| e.key == owner) {
                    self.cl_table.remove(id);
                }
            }
            AliasNamespace::VenueOrderId => {
                if self.venue_table.get(id).is_some_and(|e| e.key == owner) {
                    self.venue_table.remove(id);
                }
            }
        }
    }

    /// Clears `in_retired` for `id` if still owned by `owner`.
    #[inline]
    fn clear_retired_flag_if_owner(&mut self, ns: AliasNamespace, id: &ExtId, owner: OrderKey) {
        let entry = match ns {
            AliasNamespace::ClOrdId => self.cl_table.get_mut(id),
            AliasNamespace::VenueOrderId => self.venue_table.get_mut(id),
        };
        if let Some(e) = entry
            && e.key == owner
        {
            e.in_retired = false;
        }
    }

    /// Removes all active, pending, and retired aliases belonging to `key` in `O(retired_len)` time.
    pub fn purge_order(&mut self, key: OrderKey) {
        let slot = key.slot_index() as usize;
        let Some(meta) = self.per_order.get_mut(slot) else {
            return;
        };
        let taken = core::mem::take(meta);

        if let Some(cl) = taken.active_cl {
            self.remove_if_owner(AliasNamespace::ClOrdId, cl.as_ext_id(), key);
        }
        if let Some(v) = taken.active_venue {
            self.remove_if_owner(AliasNamespace::VenueOrderId, v.as_ext_id(), key);
        }
        if let Some(pc) = taken.pending_cancel {
            self.remove_if_owner(AliasNamespace::ClOrdId, pc.as_ext_id(), key);
        }
        if let Some(pr) = taken.pending_replace {
            self.remove_if_owner(AliasNamespace::ClOrdId, pr.as_ext_id(), key);
        }

        if self.max_aliases_per_order > 0 && taken.retired_len > 0 {
            let cap = self.max_aliases_per_order;
            let base = slot * cap;
            let head = taken.retired_head as usize;
            for offset in 0..(taken.retired_len as usize) {
                let rpos = (head + offset) % cap;
                if let Some(node) = self
                    .retired_ring
                    .get_mut(base + rpos)
                    .and_then(Option::take)
                {
                    self.remove_if_owner(node.ns, &node.id, key);
                }
            }
        }
    }

    fn push_retired(&mut self, key: OrderKey, ns: AliasNamespace, id: ExtId) {
        let slot = key.slot_index() as usize;
        if self.max_aliases_per_order == 0 {
            // No retired horizon: remove immediately from hash table if still owned by `key`.
            self.remove_if_owner(ns, &id, key);
            return;
        }

        let Some(meta_ref) = self.per_order.get(slot) else {
            return;
        };
        // Never retire an ID that is still pinned in active or pending slots.
        let still_pinned = match ns {
            AliasNamespace::ClOrdId => {
                meta_ref.active_cl.map(|x| *x.as_ext_id()) == Some(id)
                    || meta_ref.pending_cancel.map(|x| *x.as_ext_id()) == Some(id)
                    || meta_ref.pending_replace.map(|x| *x.as_ext_id()) == Some(id)
            }
            AliasNamespace::VenueOrderId => {
                meta_ref.active_venue.map(|x| *x.as_ext_id()) == Some(id)
            }
        };
        if still_pinned {
            return;
        }

        // O(1) duplicate check via the alias hash table instead of scanning the ring.
        {
            let entry = match ns {
                AliasNamespace::ClOrdId => self.cl_table.get_mut(&id),
                AliasNamespace::VenueOrderId => self.venue_table.get_mut(&id),
            };
            let Some(e) = entry else {
                return;
            };
            if e.key != key || e.in_retired {
                return;
            }
            e.in_retired = true;
        }

        let Some(meta) = self.per_order.get_mut(slot) else {
            return;
        };
        let cap = self.max_aliases_per_order;
        let base = slot * cap;

        let mut to_remove: Option<(AliasNamespace, ExtId)> = None;
        let mut to_clear_flag: Option<(AliasNamespace, ExtId)> = None;
        let write_pos = if (meta.retired_len as usize) < cap {
            let pos = ((meta.retired_head as usize) + (meta.retired_len as usize)) % cap;
            meta.retired_len += 1;
            pos
        } else {
            // Evict oldest retired alias for this order.
            let pos = meta.retired_head as usize;
            #[allow(clippy::cast_possible_truncation)]
            {
                meta.retired_head = ((pos + 1) % cap) as u32;
            }
            if let Some(evicted) = self.retired_ring.get_mut(base + pos).and_then(Option::take) {
                let evicted_pinned = match evicted.ns {
                    AliasNamespace::ClOrdId => {
                        meta.active_cl.map(|x| *x.as_ext_id()) == Some(evicted.id)
                            || meta.pending_cancel.map(|x| *x.as_ext_id()) == Some(evicted.id)
                            || meta.pending_replace.map(|x| *x.as_ext_id()) == Some(evicted.id)
                    }
                    AliasNamespace::VenueOrderId => {
                        meta.active_venue.map(|x| *x.as_ext_id()) == Some(evicted.id)
                    }
                };
                if evicted_pinned {
                    to_clear_flag = Some((evicted.ns, evicted.id));
                } else {
                    to_remove = Some((evicted.ns, evicted.id));
                }
            }
            pos
        };

        if let Some(cell) = self.retired_ring.get_mut(base + write_pos) {
            *cell = Some(RetiredNode { ns, id });
        }
        if let Some((ev_ns, ev_id)) = to_clear_flag {
            self.clear_retired_flag_if_owner(ev_ns, &ev_id, key);
        }
        if let Some((ev_ns, ev_id)) = to_remove {
            self.remove_if_owner(ev_ns, &ev_id, key);
        }
    }

    /// Iterates over all live `(ExtId, OrderKey)` entries in the `ClOrdId` table (for invariant checks).
    #[inline]
    pub fn iter_cl_ord_ids(&self) -> impl Iterator<Item = (ExtId, OrderKey)> + '_ {
        self.cl_table.iter().map(|(ext, e)| (ext, e.key))
    }

    /// Iterates over all live `(ExtId, OrderKey)` entries in the `VenueOrderId` table (for invariant checks).
    #[inline]
    pub fn iter_venue_order_ids(&self) -> impl Iterator<Item = (ExtId, OrderKey)> + '_ {
        self.venue_table.iter().map(|(ext, e)| (ext, e.key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_alias_index_pinning_rotation_horizon_and_purge() {
        let mut idx = AliasIndex::new(4, 32, 2, [0x42; 16]);
        let k0 = OrderKey::try_new(0, 1).expect("k0");
        let k1 = OrderKey::try_new(1, 1).expect("k1");

        let c0 = ClOrdId::try_new(b"CL-0").expect("c0");
        let c1 = ClOrdId::try_new(b"CL-1").expect("c1");
        let c2 = ClOrdId::try_new(b"CL-2").expect("c2");
        let c3 = ClOrdId::try_new(b"CL-3").expect("c3");
        let cxl = ClOrdId::try_new(b"CXL-0").expect("cxl");
        let v0 = VenueOrderId::try_new(b"VEN-0").expect("v0");

        idx.bind_initial_cl_ord_id(k0, c0).expect("bind c0");
        idx.bind_venue_order_id(k0, v0).expect("bind v0");
        idx.pin_pending_cancel(k0, cxl).expect("pin cxl");

        // Collision check against k1 detects k0's aliases.
        assert_eq!(
            idx.check_collision(k1, Some(&c0), None),
            Some((k0, *c0.as_ext_id()))
        );
        assert_eq!(
            idx.check_collision(k1, None, Some(&v0)),
            Some((k0, *v0.as_ext_id()))
        );
        assert_eq!(idx.check_collision(k0, Some(&c0), Some(&v0)), None);

        // Rotate active ClOrdId three times with retired horizon = 2:
        // c0 is evicted once c2 retires; c1, c2 remain retired; c3 & cxl remain pinned!
        idx.rotate_active_cl_ord_id(k0, c1).expect("rot c1");
        idx.rotate_active_cl_ord_id(k0, c2).expect("rot c2");
        idx.rotate_active_cl_ord_id(k0, c3).expect("rot c3");

        assert_eq!(idx.resolve_cl_ord_id(&c0), None);
        assert_eq!(idx.resolve_cl_ord_id(&c1), Some(k0));
        assert_eq!(idx.resolve_cl_ord_id(&c2), Some(k0));
        assert_eq!(idx.resolve_cl_ord_id(&c3), Some(k0));
        assert_eq!(idx.resolve_cl_ord_id(&cxl), Some(k0));
        assert_eq!(idx.resolve_venue_order_id(&v0), Some(k0));

        // Purge removes all aliases for k0 cleanly.
        idx.purge_order(k0);
        assert_eq!(idx.cl_len(), 0);
        assert_eq!(idx.venue_len(), 0);
    }
}
