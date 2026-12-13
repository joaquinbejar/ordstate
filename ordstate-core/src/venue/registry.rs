//! Authoritative venue order registry (`VenueRegistry`).

use crate::error::{OrdstateError, StorageError, TransitionError};
use crate::replay::codec::{
    MAX_RECORD_BYTES, PERSPECTIVE_VENUE, decode_venue_input, encode_venue_input,
};
use crate::replay::sha256::compute_config_digest;
use crate::state::invariants::{check_venue_order_invariants, validate_order_terms};
use crate::state::ledger::{ExecEntry, ExecIdScope, LedgerPool, ReportKind, SeenReportEntry};
use crate::state::order::{OrderState, OrderView, PendingCancel, PendingReplace};
use crate::storage::alias_index::AliasIndex;
use crate::storage::slab::Slab;
use crate::types::config::RegistryConfig;
use crate::types::enums::{
    AckState, ClosureSource, ClosureState, CxlRejReason, CxlRejResponseTo, ExecRestatementReason,
    ExecType, OrdRejReason, OrdStatus, OrdType, Side, TimeInForce,
};
use crate::types::fixed::{NonZeroQty, Price, Qty, RawNotional, RawPrice, RawQty, validate_scale};
use crate::types::ids::{ClOrdId, ExecId, InstrumentId, OrderKey, VenueOrderId};
use crate::types::modifiers::{ExecInstFlags, FieldUpdate, PriceSpec};
use crate::types::outcomes::{ApplyResult, IgnoreReason, Outcome};
use crate::types::output_buf::StagedOutputs;
use crate::types::time::{DeadlineRev, Timestamp};
use crate::venue::inputs::{VenueInput, VenueOrderSnapshot};
use crate::venue::outputs::{RequestKind, VenueOutput};

/// Authoritative venue-side order state machine registry.
///
/// Pre-allocates all slab, alias, ledger, and seen-report storage once in
/// [`VenueRegistry::try_new`] and performs zero heap allocations on [`Self::apply`].
#[derive(Debug, Clone)]
pub struct VenueRegistry {
    config: RegistryConfig,
    config_digest: [u8; 32],
    slab: Slab<OrderState>,
    aliases: AliasIndex,
    ledger: LedgerPool,
    last_record_buf: [u8; MAX_RECORD_BYTES],
    last_record_len: usize,
    replay_recording: bool,
    suppress_side_effects: bool,
    arena_cap_limit: usize,
}

// Compile-time `Send` assertion (no OS thread affinity; safe to move across threads).
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<VenueRegistry>();
};

impl VenueRegistry {
    /// Creates a new pre-allocated [`VenueRegistry`].
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if `config` violates capacity minimums.
    pub fn try_new(config: RegistryConfig) -> Result<Self, OrdstateError> {
        config.validate_venue()?;
        Ok(Self {
            config_digest: compute_config_digest(PERSPECTIVE_VENUE, &config),
            slab: Slab::try_new(config.max_orders)?,
            aliases: AliasIndex::try_new(
                config.max_orders,
                config.max_aliases,
                config.max_aliases_per_order,
                config.hash_seed,
            )?,
            ledger: LedgerPool::try_new(
                ExecIdScope::RegistryWide,
                config.max_orders,
                config.max_ledger_entries,
                config.max_execs_per_order,
                config.max_seen_reports,
                config.hash_seed,
            )?,
            last_record_buf: [0u8; MAX_RECORD_BYTES],
            last_record_len: 0,
            replay_recording: true,
            suppress_side_effects: false,
            arena_cap_limit: usize::MAX,
            config,
        })
    }

    /// Returns the registry configuration.
    #[inline]
    #[must_use]
    pub const fn config(&self) -> &RegistryConfig {
        &self.config
    }

    /// Returns the canonical 32-byte SHA-256 `config_digest` for replay log headers.
    #[inline]
    #[must_use]
    pub const fn config_digest(&self) -> [u8; 32] {
        self.config_digest
    }

    /// Returns the canonical binary replay record cached by the most recent non-error `apply()`.
    ///
    /// Returns an empty slice when replay recording is disabled or after [`Self::apply_no_record`].
    #[inline]
    #[must_use]
    pub fn last_record(&self) -> &[u8] {
        self.last_record_buf
            .get(..self.last_record_len)
            .unwrap_or(&[])
    }

    /// Enables or disables automatic canonical replay record encoding on [`Self::apply`]
    /// and [`Self::apply_ref`]. Enabled (`true`) by default.
    ///
    /// Disabling replay recording skips per-transition binary encoding on the hot path
    /// and clears any cached `last_record()`.
    #[inline]
    pub fn set_replay_recording(&mut self, enabled: bool) {
        self.replay_recording = enabled;
        if !enabled {
            self.last_record_len = 0;
        }
    }

    /// Returns `true` if automatic replay record encoding is currently enabled.
    #[inline]
    #[must_use]
    pub const fn replay_recording(&self) -> bool {
        self.replay_recording
    }

    /// Decodes and replays a canonical binary input record while suppressing all side-effect outputs.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Replay`] on malformed/unsupported bytes, or any domain error from `apply`.
    #[must_use = "ignoring replay results is always a bug"]
    pub fn replay_record(
        &mut self,
        record: &[u8],
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        self.replay_record_with_arena_cap(record, out_buf, usize::MAX)
    }

    /// Decodes and replays a canonical binary input record while suppressing all side-effect
    /// outputs and enforcing an FFI byte-arena budget (`arena_cap`) atomically before commit.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Replay`] on malformed/unsupported bytes, or any domain error
    /// from `apply` (including [`StorageError::BufferTooSmall`] with zero state mutation).
    #[must_use = "ignoring replay results is always a bug"]
    pub fn replay_record_with_arena_cap(
        &mut self,
        record: &[u8],
        out_buf: &mut [Option<VenueOutput>],
        arena_cap: usize,
    ) -> Result<ApplyResult, OrdstateError> {
        let input = decode_venue_input(record)?;
        let prev_suppress = self.suppress_side_effects;
        let prev_arena = self.arena_cap_limit;
        self.suppress_side_effects = true;
        self.arena_cap_limit = arena_cap;
        let res = self.apply_inner(&input, out_buf, self.replay_recording);
        self.suppress_side_effects = prev_suppress;
        self.arena_cap_limit = prev_arena;
        res
    }

    /// Applies one [`VenueInput`] by reference while enforcing an FFI byte-arena budget
    /// (`arena_cap`) atomically before committing any state mutation.
    ///
    /// # Errors
    /// Returns [`OrdstateError`] on invalid inputs, stale `OrderKey`, capacity exhaustion,
    /// or insufficient `out_buf` / `arena_cap` capacity.
    #[inline]
    #[must_use = "ignoring venue apply results and outputs is always a bug"]
    pub fn apply_ref_with_arena_cap(
        &mut self,
        input: &VenueInput,
        out_buf: &mut [Option<VenueOutput>],
        arena_cap: usize,
    ) -> Result<ApplyResult, OrdstateError> {
        let prev_arena = self.arena_cap_limit;
        self.arena_cap_limit = arena_cap;
        let res = self.apply_inner(input, out_buf, self.replay_recording);
        self.arena_cap_limit = prev_arena;
        res
    }

    #[inline]
    fn flush_outputs(
        &self,
        staged: &StagedOutputs<VenueOutput>,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<usize, StorageError> {
        if !self.suppress_side_effects && self.arena_cap_limit == usize::MAX {
            staged.flush_to(out_buf, VenueOutput::arena_bytes)
        } else {
            staged.flush_to_filtered(
                out_buf,
                self.arena_cap_limit,
                self.suppress_side_effects,
                VenueOutput::is_side_effect,
                VenueOutput::arena_bytes,
            )
        }
    }

    #[inline]
    fn flush_one_output(
        &self,
        item: VenueOutput,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<usize, StorageError> {
        if !self.suppress_side_effects && self.arena_cap_limit == usize::MAX {
            StagedOutputs::flush_one(item, out_buf, VenueOutput::arena_bytes)
        } else {
            StagedOutputs::flush_one_filtered(
                item,
                out_buf,
                self.arena_cap_limit,
                self.suppress_side_effects,
                VenueOutput::is_side_effect,
                VenueOutput::arena_bytes,
            )
        }
    }

    /// Returns the number of currently live orders.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.slab.len()
    }

    /// Returns `true` if no live orders are stored.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.slab.is_empty()
    }

    /// Resolves a `ClOrdId` to its live [`OrderKey`].
    #[inline]
    #[must_use]
    pub fn resolve_cl_ord_id(&self, id: &ClOrdId) -> Option<OrderKey> {
        self.aliases.resolve_cl_ord_id(id)
    }

    /// Resolves a `VenueOrderId` to its live [`OrderKey`].
    #[inline]
    #[must_use]
    pub fn resolve_venue_order_id(&self, id: &VenueOrderId) -> Option<OrderKey> {
        self.aliases.resolve_venue_order_id(id)
    }

    /// Returns a read-only [`OrderView`] for `key`.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Storage`] (`StaleOrderKey`) if `key` is not live.
    #[inline]
    pub fn get_order(&self, key: OrderKey) -> Result<OrderView, OrdstateError> {
        let order = self.slab.get(key)?;
        Ok(order.to_venue_view(
            key,
            self.ledger.ledger_remaining_share(key.slot_index()),
            self.ledger.seen_reports_remaining(),
        ))
    }

    /// Returns the exact cumulative execution notional (`RawNotional`) for `key`.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Storage`] (`StaleOrderKey`) if `key` is not live.
    #[inline]
    pub fn order_notional(&self, key: OrderKey) -> Result<RawNotional, OrdstateError> {
        Ok(self.slab.get(key)?.notional)
    }

    /// Returns the active `ClOrdId` for `key`.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Storage`] (`StaleOrderKey`) if `key` is not live.
    #[inline]
    pub fn get_cl_ord_id(&self, key: OrderKey) -> Result<ClOrdId, OrdstateError> {
        Ok(self.slab.get(key)?.active_cl_ord_id)
    }

    /// Returns the active `VenueOrderId` for `key`, if assigned.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Storage`] (`StaleOrderKey`) if `key` is not live.
    #[inline]
    pub fn get_venue_order_id(&self, key: OrderKey) -> Result<Option<VenueOrderId>, OrdstateError> {
        Ok(self.slab.get(key)?.active_venue_order_id)
    }

    /// Returns the `InstrumentId` for `key`.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Storage`] (`StaleOrderKey`) if `key` is not live.
    #[inline]
    pub fn get_instrument_id(&self, key: OrderKey) -> Result<InstrumentId, OrdstateError> {
        Ok(self.slab.get(key)?.instrument_id)
    }

    /// Iterates over all live [`OrderKey`]s in ascending `slot_index` order.
    #[inline]
    pub fn iter_orders(&self) -> impl Iterator<Item = OrderKey> + '_ {
        self.slab.iter_keys()
    }

    /// Iterates over all live [`OrderKey`]s with `slot_index >= start_slot` in ascending order.
    #[inline]
    pub fn iter_orders_from(&self, start_slot: u32) -> impl Iterator<Item = OrderKey> + '_ {
        self.slab.iter_keys_from(start_slot)
    }

    /// Exports a complete [`VenueOrderSnapshot`] for quiesced host handoff.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Storage`] (`StaleOrderKey`) if `key` is not live.
    #[inline(never)]
    pub fn export_order(&self, key: OrderKey) -> Result<VenueOrderSnapshot, OrdstateError> {
        let o = self.slab.get(key)?;
        let order_qty = NonZeroQty::try_new(o.order_qty.get(), o.term_qty_scale)?;
        let limit_px = match o.limit_px {
            Some(p) => Some(Price::try_new(p.get(), o.term_price_scale)?),
            None => None,
        };
        let stop_px = match o.stop_px {
            Some(p) => Some(Price::try_new(p.get(), o.term_price_scale)?),
            None => None,
        };
        let display_qty = match o.display_qty {
            Some(q) => Some(NonZeroQty::try_new(q.get(), o.term_qty_scale)?),
            None => None,
        };
        let min_qty = match o.min_qty {
            Some(q) => Some(NonZeroQty::try_new(q.get(), o.term_qty_scale)?),
            None => None,
        };
        let cum_executed = Qty::try_new(o.cum_executed.get(), o.term_qty_scale)?;

        Ok(VenueOrderSnapshot {
            instrument_id: o.instrument_id,
            active_cl_ord_id: o.active_cl_ord_id,
            active_venue_order_id: o.active_venue_order_id,
            ack: o.ack,
            closure: o.closure,
            side: o.side,
            ord_type: o.ord_type,
            tif: o.tif,
            is_triggered: o.is_triggered,
            exec_inst: o.exec_inst,
            term_price_scale: o.term_price_scale,
            term_qty_scale: o.term_qty_scale,
            order_qty,
            limit_px,
            stop_px,
            display_qty,
            min_qty,
            price_spec: o.price_spec,
            cum_executed,
            notional: o.notional,
            expire_at: o.expire_at,
            deadline_rev: o.deadline_rev,
            last_restate_rev: o.last_restate_rev,
            user_data: o.user_data,
            pending_cancel: o.pending_cancel,
            pending_replace: o.pending_replace,
        })
    }

    /// Applies one [`VenueInput`], writing emitted outputs into `out_buf`.
    ///
    /// On any `Err`, registry state, aliases, and ledger pools remain completely unchanged.
    ///
    /// # Errors
    /// Returns [`OrdstateError`] on host/engine contract violations, capacity exhaustion,
    /// or insufficient `out_buf` length.
    #[inline]
    #[must_use = "ignoring venue apply results and outputs is always a bug"]
    pub fn apply(
        &mut self,
        input: VenueInput,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        self.apply_inner(&input, out_buf, self.replay_recording)
    }

    /// Applies one [`VenueInput`] by reference, avoiding copying the full enum across the
    /// call boundary. Respects [`Self::replay_recording`].
    ///
    /// # Errors
    /// Returns [`OrdstateError`] on host/engine contract violations, capacity exhaustion,
    /// or insufficient `out_buf` length.
    #[inline]
    #[must_use = "ignoring venue apply results and outputs is always a bug"]
    pub fn apply_ref(
        &mut self,
        input: &VenueInput,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        self.apply_inner(input, out_buf, self.replay_recording)
    }

    /// Applies one [`VenueInput`] by reference without encoding a canonical replay record
    /// into `last_record()`. Clears `last_record()` on success.
    ///
    /// # Errors
    /// Returns [`OrdstateError`] on host/engine contract violations, capacity exhaustion,
    /// or insufficient `out_buf` length.
    #[inline]
    #[must_use = "ignoring venue apply results and outputs is always a bug"]
    pub fn apply_no_record(
        &mut self,
        input: &VenueInput,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        self.apply_inner(input, out_buf, false)
    }

    fn apply_inner(
        &mut self,
        input: &VenueInput,
        out_buf: &mut [Option<VenueOutput>],
        record: bool,
    ) -> Result<ApplyResult, OrdstateError> {
        let res = match *input {
            VenueInput::ClientNewOrder {
                cl_ord_id,
                report_exec_id,
                instrument_id,
                side,
                ord_type,
                tif,
                exec_inst,
                term_price_scale,
                term_qty_scale,
                qty,
                limit_px,
                stop_px,
                display_qty,
                min_qty,
                price_spec,
                expire_at,
                user_data,
                ts,
            } => self.on_client_new(
                cl_ord_id,
                report_exec_id,
                instrument_id,
                side,
                ord_type,
                tif,
                exec_inst,
                term_price_scale,
                term_qty_scale,
                qty,
                limit_px,
                stop_px,
                display_qty,
                min_qty,
                price_spec,
                expire_at,
                user_data,
                ts,
                out_buf,
            ),
            VenueInput::ClientCancelRequest {
                cl_ord_id,
                orig_cl_ord_id,
                report_exec_id,
                ts,
            } => self.on_client_cancel(cl_ord_id, orig_cl_ord_id, report_exec_id, ts, out_buf),
            VenueInput::ClientReplaceRequest {
                cl_ord_id,
                orig_cl_ord_id,
                report_exec_id,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                ts,
            } => self.on_client_replace(
                cl_ord_id,
                orig_cl_ord_id,
                report_exec_id,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                ts,
                out_buf,
            ),
            VenueInput::EngineAcceptNew {
                key,
                exec_id,
                venue_order_id,
                ts,
            } => self.on_engine_accept_new(key, exec_id, venue_order_id, ts, out_buf),
            VenueInput::EngineRejectNew {
                key,
                exec_id,
                reason,
                venue_code,
                ts,
            } => self.on_engine_reject_new(key, exec_id, reason, venue_code, ts, out_buf),
            VenueInput::EngineAcceptCancel {
                key,
                exec_id,
                req_cl_ord_id,
                ts,
            } => self.on_engine_accept_cancel(key, exec_id, req_cl_ord_id, ts, out_buf),
            VenueInput::EngineRejectCancel {
                key,
                req_cl_ord_id,
                reason,
                venue_code,
                ts,
            } => self.on_engine_reject_cancel(key, req_cl_ord_id, reason, venue_code, ts, out_buf),
            VenueInput::EngineAcceptReplace {
                key,
                exec_id,
                req_cl_ord_id,
                new_venue_order_id,
                ts,
            } => self.on_engine_accept_replace(
                key,
                exec_id,
                req_cl_ord_id,
                new_venue_order_id,
                ts,
                out_buf,
            ),
            VenueInput::EngineRejectReplace {
                key,
                req_cl_ord_id,
                reason,
                venue_code,
                ts,
            } => self.on_engine_reject_replace(key, req_cl_ord_id, reason, venue_code, ts, out_buf),
            VenueInput::EngineFill {
                key,
                exec_id,
                last_qty,
                last_px,
                ts,
            } => self.on_engine_fill(key, exec_id, last_qty, last_px, ts, out_buf),
            VenueInput::EngineBust {
                key,
                exec_id,
                exec_ref_id,
                reopen,
                ts,
            } => self.on_engine_bust(key, exec_id, exec_ref_id, reopen, ts, out_buf),
            VenueInput::EngineCorrect {
                key,
                exec_id,
                exec_ref_id,
                new_qty,
                new_px,
                reopen,
                ts,
            } => self.on_engine_correct(
                key,
                exec_id,
                exec_ref_id,
                new_qty,
                new_px,
                reopen,
                ts,
                out_buf,
            ),
            VenueInput::EngineTriggerStop {
                key,
                exec_id,
                triggered_stop_px,
                activated_limit_px,
                ts,
            } => self.on_engine_trigger_stop(
                key,
                exec_id,
                triggered_stop_px,
                activated_limit_px,
                ts,
                out_buf,
            ),
            VenueInput::EngineRestate {
                key,
                exec_id,
                reason,
                restate_rev,
                new_stop_px,
                ts,
            } => {
                self.on_engine_restate(key, exec_id, reason, restate_rev, new_stop_px, ts, out_buf)
            }
            VenueInput::EngineExpire {
                key,
                exec_id,
                expected_deadline_rev,
                ts,
            } => self.on_engine_expire(key, exec_id, expected_deadline_rev, ts, out_buf),
            VenueInput::VenueTimer {
                key,
                deadline_rev,
                now,
            } => self.on_venue_timer(key, deadline_rev, now, out_buf),
            VenueInput::VenueImportOrder { snapshot, ts } => {
                self.on_venue_import(snapshot, ts, out_buf)
            }
            VenueInput::VenuePurge {
                key,
                confirm_discard_history,
                ts,
            } => self.on_venue_purge(key, confirm_discard_history, ts, out_buf),
        };

        if res.is_ok() {
            if record {
                if let Ok(len) = encode_venue_input(input, &mut self.last_record_buf) {
                    self.last_record_len = len;
                }
            } else {
                self.last_record_len = 0;
            }
        }

        #[cfg(feature = "strict-invariants")]
        if res.is_ok() {
            self.check_invariants()?;
        }

        res
    }

    /// Validates all order-local and registry-level invariants (notional vs ledger, alias bijection).
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if any invariant is violated.
    pub fn check_invariants(&self) -> Result<(), OrdstateError> {
        for (key, order) in self.slab.iter() {
            check_venue_order_invariants(order)?;

            // Active and pending aliases must resolve back to `key`.
            if self.aliases.resolve_cl_ord_id(&order.active_cl_ord_id) != Some(key) {
                return Err(OrdstateError::validation(
                    "active_cl_ord_id missing or points to wrong order",
                ));
            }
            if let Some(vid) = order.active_venue_order_id
                && self.aliases.resolve_venue_order_id(&vid) != Some(key)
            {
                return Err(OrdstateError::validation(
                    "active_venue_order_id missing or points to wrong order",
                ));
            }
            if let Some(pc) = order.pending_cancel
                && self.aliases.resolve_cl_ord_id(&pc.req_cl_ord_id) != Some(key)
            {
                return Err(OrdstateError::validation(
                    "pending_cancel alias missing or points to wrong order",
                ));
            }
            if let Some(pr) = order.pending_replace
                && self.aliases.resolve_cl_ord_id(&pr.req_cl_ord_id) != Some(key)
            {
                return Err(OrdstateError::validation(
                    "pending_replace alias missing or points to wrong order",
                ));
            }

            // Notional must match active ledger sum while history is complete.
            if !order.history_incomplete {
                let expected = self
                    .ledger
                    .sum_order_notional(key.slot_index(), order.acct_price_scale)?;
                if order.notional != expected {
                    return Err(OrdstateError::validation(
                        "venue order notional disagrees with active ledger sum",
                    ));
                }
            }
        }

        // Every live alias index entry must point to a live order in the slab.
        for (_, key) in self.aliases.iter_cl_ord_ids() {
            if self.slab.get(key).is_err() {
                return Err(OrdstateError::validation(
                    "dangling ClOrdId entry in alias index",
                ));
            }
        }
        for (_, key) in self.aliases.iter_venue_order_ids() {
            if self.slab.get(key).is_err() {
                return Err(OrdstateError::validation(
                    "dangling VenueOrderId entry in alias index",
                ));
            }
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn on_client_new(
        &mut self,
        cl_ord_id: ClOrdId,
        report_exec_id: ExecId,
        instrument_id: InstrumentId,
        side: Side,
        ord_type: OrdType,
        tif: TimeInForce,
        exec_inst: ExecInstFlags,
        term_price_scale: u8,
        term_qty_scale: u8,
        qty: Qty,
        limit_px: Option<Price>,
        stop_px: Option<Price>,
        display_qty: Option<Qty>,
        min_qty: Option<Qty>,
        price_spec: PriceSpec,
        expire_at: Option<Timestamp>,
        user_data: crate::types::ids::UserData,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        // Check duplicate ClOrdId -> wire reject (Applied, no slot allocated).
        let cl_hash = self.aliases.hash_cl_ord_id(&cl_ord_id);
        if self
            .aliases
            .resolve_cl_ord_id_hashed(&cl_ord_id, cl_hash)
            .is_some()
        {
            return self.emit_wire_new_reject(
                cl_ord_id,
                report_exec_id,
                OrdRejReason::DuplicateOrder,
                out_buf,
            );
        }

        // Structural validation -> wire reject (Applied, no slot allocated).
        let validated = validate_new_order_terms(
            ord_type,
            tif,
            false,
            exec_inst,
            term_price_scale,
            term_qty_scale,
            qty,
            limit_px,
            stop_px,
            display_qty,
            min_qty,
            price_spec,
            expire_at,
        );
        let Ok((raw_qty, raw_limit, raw_stop, raw_display, raw_min)) = validated else {
            return self.emit_wire_new_reject(
                cl_ord_id,
                report_exec_id,
                OrdRejReason::InvalidOrderParams,
                out_buf,
            );
        };

        // Preflight capacity and output buffer before mutating.
        if !self.slab.has_capacity() {
            return Err(StorageError::CapacityExceeded {
                resource: "order_slab",
            }
            .into());
        }
        if !self.aliases.has_cl_capacity(1) {
            return Err(StorageError::CapacityExceeded {
                resource: "cl_ord_id_index",
            }
            .into());
        }
        if out_buf.is_empty() {
            return Err(StorageError::BufferTooSmall {
                outputs_required: 1,
                arena_required: 0,
            }
            .into());
        }

        let order = OrderState {
            ack: AckState::Unacknowledged,
            closure: ClosureState::Open,
            closure_source: None,
            instrument_id,
            side,
            ord_type,
            tif,
            term_price_scale,
            term_qty_scale,
            accepted_price_scale: term_price_scale,
            accepted_qty_scale: term_qty_scale,
            order_qty: raw_qty,
            limit_px: raw_limit,
            stop_px: raw_stop,
            expire_at,
            deadline_rev: DeadlineRev::INITIAL,
            is_triggered: false,
            exec_inst,
            display_qty: raw_display,
            min_qty: raw_min,
            price_spec,
            last_restate_rev: 0,
            acct_price_scale: term_price_scale,
            acct_qty_scale: term_qty_scale,
            cum_executed: RawQty::ZERO,
            cum_adjustments: 0,
            cum_accounted: RawQty::ZERO,
            notional: RawNotional::ZERO,
            cum_reported: RawQty::ZERO,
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
            active_cl_ord_id: cl_ord_id,
            active_venue_order_id: None,
            cum_baseline: RawQty::ZERO,
            cum_baseline_reset_boundary: None,
            user_data,
        };

        let key = self.slab.alloc(order)?;
        self.aliases
            .bind_initial_cl_ord_id_hashed(key, cl_ord_id, cl_hash)?;

        let written =
            self.flush_one_output(VenueOutput::OrderStaged { order_key: key }, out_buf)?;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn emit_wire_new_reject(
        &self,
        cl_ord_id: ClOrdId,
        report_exec_id: ExecId,
        reason: OrdRejReason,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut staged = StagedOutputs::new();
        staged.push(VenueOutput::EmitExecReport {
            order_key: None,
            ord_status: OrdStatus::Rejected,
            exec_type: ExecType::Rejected,
            venue_code: 0,
            ord_rej_reason: Some(reason),
            restatement_reason: None,
            last_qty: Qty::ZERO,
            last_px: Price::try_new(0, 0)?,
            cum_qty: Qty::ZERO,
            leaves_qty: Qty::ZERO,
            avg_px: None,
            exec_id: report_exec_id,
            exec_ref_id: None,
            cl_ord_id,
            orig_cl_ord_id: None,
            venue_order_id: None,
            event_terms: None,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;
        Ok(ApplyResult {
            key: None,
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_client_cancel(
        &mut self,
        cl_ord_id: ClOrdId,
        orig_cl_ord_id: ClOrdId,
        report_exec_id: ExecId,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.aliases.resolve_cl_ord_id(&orig_cl_ord_id) else {
            return self.emit_cancel_reject_only(
                None,
                OrdStatus::Rejected,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                None,
                CxlRejResponseTo::Cancel,
                CxlRejReason::UnknownOrder,
                out_buf,
            );
        };

        let order = *self.slab.get(key)?;
        let cur_status = order.project_venue_ord_status();

        if self.aliases.resolve_cl_ord_id(&cl_ord_id).is_some() {
            return self.emit_cancel_reject_only(
                Some(key),
                cur_status,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                order.active_venue_order_id,
                CxlRejResponseTo::Cancel,
                CxlRejReason::DuplicateClOrdId,
                out_buf,
            );
        }

        if order.closure.is_closed() || order.cum_executed >= order.order_qty {
            return self.emit_cancel_reject_only(
                Some(key),
                cur_status,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                order.active_venue_order_id,
                CxlRejResponseTo::Cancel,
                CxlRejReason::TooLateToCancel,
                out_buf,
            );
        }

        if order.pending_cancel.is_some() {
            return self.emit_cancel_reject_only(
                Some(key),
                cur_status,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                order.active_venue_order_id,
                CxlRejResponseTo::Cancel,
                CxlRejReason::AlreadyPending,
                out_buf,
            );
        }

        if !self.aliases.has_cl_capacity(1) {
            return Err(StorageError::CapacityExceeded {
                resource: "cl_ord_id_index",
            }
            .into());
        }

        let mut staged = StagedOutputs::new();
        staged.push(VenueOutput::RequestStaged {
            order_key: key,
            req_cl_ord_id: cl_ord_id,
            req_kind: RequestKind::Cancel,
        })?;
        if self.config.emit_pending_cancel_report {
            let mut next = order;
            next.pending_cancel = Some(PendingCancel {
                req_cl_ord_id: cl_ord_id,
            });
            staged.push(build_exec_report(
                key,
                &next,
                ExecType::PendingCancel,
                0,
                None,
                Qty::ZERO,
                Price::try_new(0, 0)?,
                report_exec_id,
                None,
                cl_ord_id,
                Some(orig_cl_ord_id),
            )?)?;
        }
        let written = self.flush_outputs(&staged, out_buf)?;

        // Commit.
        self.aliases.pin_pending_cancel(key, cl_ord_id)?;
        let o = self.slab.get_mut(key)?;
        o.pending_cancel = Some(PendingCancel {
            req_cl_ord_id: cl_ord_id,
        });

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_client_replace(
        &mut self,
        cl_ord_id: ClOrdId,
        orig_cl_ord_id: ClOrdId,
        _report_exec_id: ExecId,
        new_qty: Qty,
        new_limit_px: FieldUpdate<Price>,
        new_stop_px: FieldUpdate<Price>,
        new_expire_at: FieldUpdate<Timestamp>,
        new_display_qty: FieldUpdate<Qty>,
        new_min_qty: FieldUpdate<Qty>,
        new_price_spec: FieldUpdate<PriceSpec>,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.aliases.resolve_cl_ord_id(&orig_cl_ord_id) else {
            return self.emit_cancel_reject_only(
                None,
                OrdStatus::Rejected,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                None,
                CxlRejResponseTo::CancelReplace,
                CxlRejReason::UnknownOrder,
                out_buf,
            );
        };

        let order = *self.slab.get(key)?;
        let cur_status = order.project_venue_ord_status();

        if self.aliases.resolve_cl_ord_id(&cl_ord_id).is_some() {
            return self.emit_cancel_reject_only(
                Some(key),
                cur_status,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                order.active_venue_order_id,
                CxlRejResponseTo::CancelReplace,
                CxlRejReason::DuplicateClOrdId,
                out_buf,
            );
        }

        if order.closure.is_closed() || order.cum_executed >= order.order_qty {
            return self.emit_cancel_reject_only(
                Some(key),
                cur_status,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                order.active_venue_order_id,
                CxlRejResponseTo::CancelReplace,
                CxlRejReason::TooLateToCancel,
                out_buf,
            );
        }

        if order.pending_replace.is_some() || order.pending_cancel.is_some() {
            return self.emit_cancel_reject_only(
                Some(key),
                cur_status,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                order.active_venue_order_id,
                CxlRejResponseTo::CancelReplace,
                CxlRejReason::AlreadyPending,
                out_buf,
            );
        }

        if order.ack == AckState::Unacknowledged {
            return self.emit_cancel_reject_only(
                Some(key),
                cur_status,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                order.active_venue_order_id,
                CxlRejResponseTo::CancelReplace,
                CxlRejReason::Other,
                out_buf,
            );
        }

        // Convert FieldUpdates to command scales and validate against current order state
        // (while storing unresolved FieldUpdates in PendingReplace for deferred commit).
        let stage_res = (|| -> Result<PendingReplace, OrdstateError> {
            let raw_qty = new_qty.rescale_to_command_scale(order.term_qty_scale)?;
            let raw_limit_upd = rescale_price_update(new_limit_px, order.term_price_scale)?;
            let raw_stop_upd = rescale_price_update(new_stop_px, order.term_price_scale)?;
            let raw_disp_upd = rescale_qty_update(new_display_qty, order.term_qty_scale)?;
            let raw_min_upd = rescale_qty_update(new_min_qty, order.term_qty_scale)?;

            let pr = PendingReplace {
                req_cl_ord_id: cl_ord_id,
                new_qty: raw_qty,
                new_limit_px: raw_limit_upd,
                new_stop_px: raw_stop_upd,
                new_expire_at,
                new_display_qty: raw_disp_upd,
                new_min_qty: raw_min_upd,
                new_price_spec,
            };
            validate_pending_replace_against_live(&order, &pr)?;
            Ok(pr)
        })();

        let Ok(pr) = stage_res else {
            return self.emit_cancel_reject_only(
                Some(key),
                cur_status,
                0,
                cl_ord_id,
                orig_cl_ord_id,
                order.active_venue_order_id,
                CxlRejResponseTo::CancelReplace,
                CxlRejReason::Other,
                out_buf,
            );
        };

        if !self.aliases.has_cl_capacity(1) {
            return Err(StorageError::CapacityExceeded {
                resource: "cl_ord_id_index",
            }
            .into());
        }

        let mut staged = StagedOutputs::new();
        staged.push(VenueOutput::RequestStaged {
            order_key: key,
            req_cl_ord_id: cl_ord_id,
            req_kind: RequestKind::Replace,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        // Commit.
        self.aliases.pin_pending_replace(key, cl_ord_id)?;
        let o = self.slab.get_mut(key)?;
        o.pending_replace = Some(pr);

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_accept_new(
        &mut self,
        key: OrderKey,
        exec_id: ExecId,
        venue_order_id: VenueOrderId,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let (
            ack,
            closure,
            has_pc,
            has_pr,
            cum_executed,
            order_qty,
            acct_qty_scale,
            avg_px,
            active_cl_ord_id,
            expire_at,
            deadline_rev,
            event_terms,
        ) = {
            let order = self.slab.get(key)?;
            (
                order.ack,
                order.closure,
                order.pending_cancel.is_some(),
                order.pending_replace.is_some(),
                order.cum_executed,
                order.order_qty,
                order.acct_qty_scale,
                order.avg_px()?,
                order.active_cl_ord_id,
                order.expire_at,
                order.deadline_rev,
                order.to_event_terms(),
            )
        };
        if ack != AckState::Unacknowledged || closure.is_closed() {
            return Err(OrdstateError::invalid_transition(
                "engine accept_new requires unacknowledged open order",
            ));
        }
        let vid_hash = self.aliases.hash_venue_order_id(&venue_order_id);
        if self
            .aliases
            .resolve_venue_order_id_hashed(&venue_order_id, vid_hash)
            .is_some()
        {
            return Err(StorageError::DuplicateVenueOrderId.into());
        }
        if !self.aliases.has_venue_capacity(1) {
            return Err(StorageError::CapacityExceeded {
                resource: "venue_order_id_index",
            }
            .into());
        }

        let leaves = order_qty.checked_sub(cum_executed).unwrap_or(RawQty::ZERO);
        let ord_status = crate::state::order::project_ord_status(
            AckState::Acknowledged,
            closure,
            has_pc,
            has_pr,
            cum_executed,
            leaves,
        );
        let report = VenueOutput::EmitExecReport {
            order_key: Some(key),
            ord_status,
            exec_type: ExecType::New,
            venue_code: 0,
            ord_rej_reason: None,
            restatement_reason: None,
            last_qty: Qty::ZERO,
            last_px: Price::try_new(0, 0)?,
            cum_qty: Qty::try_new(cum_executed.get(), acct_qty_scale)?,
            leaves_qty: Qty::try_new(leaves.get(), acct_qty_scale)?,
            avg_px,
            exec_id,
            exec_ref_id: None,
            cl_ord_id: active_cl_ord_id,
            orig_cl_ord_id: None,
            venue_order_id: Some(venue_order_id),
            event_terms: Some(event_terms),
        };
        let written = if let Some(exp) = expire_at {
            let mut staged = StagedOutputs::new();
            staged.push(report)?;
            staged.push(VenueOutput::ScheduleTimer {
                order_key: key,
                deadline_rev,
                expire_at: exp,
            })?;
            self.flush_outputs(&staged, out_buf)?
        } else {
            self.flush_one_output(report, out_buf)?
        };

        // Commit only the changed fields in place (no 832-byte copy).
        self.aliases
            .bind_venue_order_id_hashed(key, venue_order_id, vid_hash)?;
        let o = self.slab.get_mut(key)?;
        o.ack = AckState::Acknowledged;
        o.active_venue_order_id = Some(venue_order_id);

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_reject_new(
        &mut self,
        key: OrderKey,
        exec_id: ExecId,
        reason: OrdRejReason,
        venue_code: i32,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut next = *self.slab.get(key)?;
        if next.ack != AckState::Unacknowledged || next.closure.is_closed() {
            return Err(OrdstateError::invalid_transition(
                "engine reject_new requires unacknowledged open order",
            ));
        }

        let dropped_pc = next.pending_cancel.take();
        next.closure = ClosureState::Rejected;
        next.closure_source = Some(ClosureSource::VenueFact);

        let mut staged = StagedOutputs::new();
        if let Some(pc) = dropped_pc {
            staged.push(VenueOutput::EmitCancelReject {
                order_key: Some(key),
                ord_status: OrdStatus::Rejected,
                venue_code: 0,
                cl_ord_id: pc.req_cl_ord_id,
                orig_cl_ord_id: next.active_cl_ord_id,
                venue_order_id: next.active_venue_order_id,
                response_to: CxlRejResponseTo::Cancel,
                cxl_rej_reason: CxlRejReason::TooLateToCancel,
            })?;
        }
        staged.push(build_exec_report(
            key,
            &next,
            ExecType::Rejected,
            venue_code,
            Some(reason),
            Qty::ZERO,
            Price::try_new(0, 0)?,
            exec_id,
            None,
            next.active_cl_ord_id,
            None,
        )?)?;
        let written = self.flush_outputs(&staged, out_buf)?;

        // Commit.
        if dropped_pc.is_some() {
            self.aliases.retire_pending_cancel(key);
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_accept_cancel(
        &mut self,
        key: OrderKey,
        exec_id: ExecId,
        req_cl_ord_id: Option<ClOrdId>,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut next = *self.slab.get(key)?;
        if next.closure.is_closed() || next.cum_executed >= next.order_qty {
            return Err(OrdstateError::invalid_transition(
                "engine accept_cancel requires open unfilled order",
            ));
        }
        if next.tif == TimeInForce::Fok && next.cum_executed.get() > 0 {
            return Err(TransitionError::FokPartialClosure.into());
        }
        if next.exec_inst.is_all_or_none() && next.cum_executed.get() > 0 {
            return Err(TransitionError::AllOrNonePartialClosure.into());
        }
        if let Some(req) = req_cl_ord_id
            && next.pending_cancel.map(|p| p.req_cl_ord_id) != Some(req)
        {
            return Err(TransitionError::StaleRequestId.into());
        }

        let was_armed = next.ack == AckState::Acknowledged && next.expire_at.is_some();
        let prev_pc = next.pending_cancel.take();
        let prev_pr = next.pending_replace.take();
        let orig_cl = next.active_cl_ord_id;
        next.closure = ClosureState::Canceled;
        next.closure_source = Some(ClosureSource::VenueFact);

        let mut staged = StagedOutputs::new();
        // Unsolicited cancel with an in-flight pending cancel emits CancelReject for it.
        if req_cl_ord_id.is_none()
            && let Some(pc) = prev_pc
        {
            staged.push(VenueOutput::EmitCancelReject {
                order_key: Some(key),
                ord_status: OrdStatus::Canceled,
                venue_code: 0,
                cl_ord_id: pc.req_cl_ord_id,
                orig_cl_ord_id: orig_cl,
                venue_order_id: next.active_venue_order_id,
                response_to: CxlRejResponseTo::Cancel,
                cxl_rej_reason: CxlRejReason::TooLateToCancel,
            })?;
        }
        if let Some(pr) = prev_pr {
            staged.push(VenueOutput::EmitCancelReject {
                order_key: Some(key),
                ord_status: OrdStatus::Canceled,
                venue_code: 0,
                cl_ord_id: pr.req_cl_ord_id,
                orig_cl_ord_id: orig_cl,
                venue_order_id: next.active_venue_order_id,
                response_to: CxlRejResponseTo::CancelReplace,
                cxl_rej_reason: CxlRejReason::TooLateToCancel,
            })?;
        }
        if was_armed {
            staged.push(VenueOutput::CancelTimer {
                order_key: key,
                deadline_rev: next.deadline_rev,
            })?;
        }
        let report_cl = req_cl_ord_id.unwrap_or(orig_cl);
        let report_orig = req_cl_ord_id.map(|_| orig_cl);
        staged.push(build_exec_report(
            key,
            &next,
            ExecType::Canceled,
            0,
            None,
            Qty::ZERO,
            Price::try_new(0, 0)?,
            exec_id,
            None,
            report_cl,
            report_orig,
        )?)?;
        let written = self.flush_outputs(&staged, out_buf)?;

        // Commit.
        if prev_pc.is_some() {
            self.aliases.retire_pending_cancel(key);
        }
        if prev_pr.is_some() {
            self.aliases.retire_pending_replace(key);
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_reject_cancel(
        &mut self,
        key: OrderKey,
        req_cl_ord_id: ClOrdId,
        reason: CxlRejReason,
        venue_code: i32,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut next = *self.slab.get(key)?;
        if next.pending_cancel.map(|p| p.req_cl_ord_id) != Some(req_cl_ord_id) {
            return Err(TransitionError::StaleRequestId.into());
        }
        next.pending_cancel = None;
        let status = next.project_venue_ord_status();

        let mut staged = StagedOutputs::new();
        staged.push(VenueOutput::EmitCancelReject {
            order_key: Some(key),
            ord_status: status,
            venue_code,
            cl_ord_id: req_cl_ord_id,
            orig_cl_ord_id: next.active_cl_ord_id,
            venue_order_id: next.active_venue_order_id,
            response_to: CxlRejResponseTo::Cancel,
            cxl_rej_reason: reason,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        self.aliases.retire_pending_cancel(key);
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_accept_replace(
        &mut self,
        key: OrderKey,
        exec_id: ExecId,
        req_cl_ord_id: ClOrdId,
        new_venue_order_id: Option<VenueOrderId>,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut next = *self.slab.get(key)?;
        if next.ack != AckState::Acknowledged
            || next.closure.is_closed()
            || next.cum_executed >= next.order_qty
        {
            return Err(OrdstateError::invalid_transition(
                "engine accept_replace requires acknowledged open unfilled order",
            ));
        }
        let Some(pr) = next.pending_replace else {
            return Err(TransitionError::StaleRequestId.into());
        };
        if pr.req_cl_ord_id != req_cl_ord_id {
            return Err(TransitionError::StaleRequestId.into());
        }

        if let Some(vid) = new_venue_order_id {
            if let Some(existing) = self.aliases.resolve_venue_order_id(&vid) {
                if existing != key {
                    return Err(StorageError::DuplicateVenueOrderId.into());
                }
            } else if !self.aliases.has_venue_capacity(1) {
                return Err(StorageError::CapacityExceeded {
                    resource: "venue_order_id_index",
                }
                .into());
            }
        }

        // Deferred resolution & live re-validation: if re-validation fails (e.g., TrailSpec
        // mutation after EngineTriggerStop), return Err(InvalidTransition) with ZERO mutation
        // so PendingReplace stays in flight and the host clears it via EngineRejectReplace.
        let (res_limit, res_stop, res_expire, res_display, res_min, res_spec) =
            validate_pending_replace_against_live(&next, &pr).map_err(|_| {
                OrdstateError::invalid_transition(
                    "pending replace violates current live order state on accept",
                )
            })?;

        let orig_cl = next.active_cl_ord_id;
        let old_expire = next.expire_at;
        let old_rev = next.deadline_rev;

        next.pending_replace = None;
        next.active_cl_ord_id = req_cl_ord_id;
        if let Some(vid) = new_venue_order_id {
            next.active_venue_order_id = Some(vid);
        }
        next.limit_px = res_limit;
        next.stop_px = res_stop;
        next.display_qty = res_display;
        next.min_qty = res_min;
        next.price_spec = res_spec;

        let mut staged = StagedOutputs::new();
        let mut drop_pc = None;

        if pr.new_qty <= next.cum_executed {
            // Replace down to or below cum_executed immediately fills the order.
            next.order_qty = next.cum_executed;
            if let Some(dq) = next.display_qty
                && dq > next.order_qty
            {
                next.display_qty = Some(next.order_qty);
            }
            if let Some(mq) = next.min_qty
                && mq > next.order_qty
            {
                next.min_qty = Some(next.order_qty);
            }
            if old_expire.is_some() {
                staged.push(VenueOutput::CancelTimer {
                    order_key: key,
                    deadline_rev: old_rev,
                })?;
            }
            if let Some(pc) = next.pending_cancel.take() {
                drop_pc = Some(pc);
                staged.push(VenueOutput::EmitCancelReject {
                    order_key: Some(key),
                    ord_status: OrdStatus::Filled,
                    venue_code: 0,
                    cl_ord_id: pc.req_cl_ord_id,
                    orig_cl_ord_id: next.active_cl_ord_id,
                    venue_order_id: next.active_venue_order_id,
                    response_to: CxlRejResponseTo::Cancel,
                    cxl_rej_reason: CxlRejReason::TooLateToCancel,
                })?;
            }
        } else {
            next.order_qty = pr.new_qty;
            if res_expire != old_expire {
                next.expire_at = res_expire;
                next.deadline_rev = old_rev.checked_next()?;
                if old_expire.is_some() {
                    staged.push(VenueOutput::CancelTimer {
                        order_key: key,
                        deadline_rev: old_rev,
                    })?;
                }
                if let Some(new_exp) = res_expire {
                    staged.push(VenueOutput::ScheduleTimer {
                        order_key: key,
                        deadline_rev: next.deadline_rev,
                        expire_at: new_exp,
                    })?;
                }
            }
        }

        staged.push(build_exec_report(
            key,
            &next,
            ExecType::Replaced,
            0,
            None,
            Qty::ZERO,
            Price::try_new(0, 0)?,
            exec_id,
            None,
            next.active_cl_ord_id,
            Some(orig_cl),
        )?)?;
        let written = self.flush_outputs(&staged, out_buf)?;

        // Commit.
        self.aliases.rotate_active_cl_ord_id(key, req_cl_ord_id)?;
        if let Some(vid) = new_venue_order_id {
            self.aliases.bind_venue_order_id(key, vid)?;
        }
        if drop_pc.is_some() {
            self.aliases.retire_pending_cancel(key);
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_reject_replace(
        &mut self,
        key: OrderKey,
        req_cl_ord_id: ClOrdId,
        reason: CxlRejReason,
        venue_code: i32,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut next = *self.slab.get(key)?;
        if next.pending_replace.map(|p| p.req_cl_ord_id) != Some(req_cl_ord_id) {
            return Err(TransitionError::StaleRequestId.into());
        }
        next.pending_replace = None;
        let status = next.project_venue_ord_status();

        let mut staged = StagedOutputs::new();
        staged.push(VenueOutput::EmitCancelReject {
            order_key: Some(key),
            ord_status: status,
            venue_code,
            cl_ord_id: req_cl_ord_id,
            orig_cl_ord_id: next.active_cl_ord_id,
            venue_order_id: next.active_venue_order_id,
            response_to: CxlRejResponseTo::CancelReplace,
            cxl_rej_reason: reason,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        self.aliases.retire_pending_replace(key);
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_fill(
        &mut self,
        key: OrderKey,
        exec_id: ExecId,
        last_qty: NonZeroQty,
        last_px: Price,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let (
            ack,
            closure,
            ord_type,
            is_triggered,
            term_qty_scale,
            term_price_scale,
            acct_qty_scale,
            acct_price_scale,
            cum_executed,
            cum_adjustments,
            order_qty,
            notional,
            reported_avg_px,
            expire_at,
            deadline_rev,
            pending_cancel,
            pending_replace,
            active_cl_ord_id,
            active_venue_order_id,
            event_terms,
        ) = {
            let order = self.slab.get(key)?;
            (
                order.ack,
                order.closure,
                order.ord_type,
                order.is_triggered,
                order.term_qty_scale,
                order.term_price_scale,
                order.acct_qty_scale,
                order.acct_price_scale,
                order.cum_executed,
                order.cum_adjustments,
                order.order_qty,
                order.notional,
                order.reported_avg_px,
                order.expire_at,
                order.deadline_rev,
                order.pending_cancel,
                order.pending_replace,
                order.active_cl_ord_id,
                order.active_venue_order_id,
                order.to_event_terms(),
            )
        };
        if ack != AckState::Acknowledged || closure.is_closed() {
            return Err(OrdstateError::invalid_transition(
                "engine fill requires acknowledged open order",
            ));
        }
        if ord_type.is_stop_like() && !is_triggered {
            return Err(TransitionError::StopNotTriggered.into());
        }
        let exec_hash = self.ledger.hash_seen_key(key, exec_id);
        if self
            .ledger
            .lookup_seen_hashed(key, exec_id, exec_hash)
            .is_some()
        {
            return Err(StorageError::DuplicateExecId.into());
        }

        let raw_qty = last_qty.rescale_to_command_scale(term_qty_scale)?;
        let raw_px = last_px.rescale_to_command_scale(term_price_scale)?;
        let new_cum = cum_executed.checked_add(raw_qty)?;
        if new_cum > order_qty {
            return Err(TransitionError::Overfill.into());
        }
        let delta_notional = raw_qty.checked_mul_price(raw_px)?;
        let new_notional = notional.checked_add(delta_notional)?;

        // Preflight ledger & seen-report capacity (reject by default unless eviction opted in).
        if !self.config.allow_venue_ledger_eviction {
            if self.ledger.seen_reports_remaining() == 0 {
                return Err(StorageError::LedgerCapacityExceeded {
                    resource: "seen_reports",
                }
                .into());
            }
            if self.ledger.ledger_remaining_share(key.slot_index()) == 0 {
                return Err(StorageError::LedgerCapacityExceeded {
                    resource: "ledger_entries",
                }
                .into());
            }
        }

        let is_filled = new_cum == order_qty;
        let drop_pc = if is_filled { pending_cancel } else { None };
        let drop_pr = if is_filled { pending_replace } else { None };
        let leaves = order_qty.checked_sub(new_cum).unwrap_or(RawQty::ZERO);
        let ord_status = crate::state::order::project_ord_status(
            ack,
            closure,
            pending_cancel.is_some() && drop_pc.is_none(),
            pending_replace.is_some() && drop_pr.is_none(),
            new_cum,
            leaves,
        );
        let avg_px = if cum_adjustments == 0 {
            crate::types::fixed::avg_px_half_even(new_notional, new_cum, acct_price_scale)?
        } else {
            reported_avg_px
        };
        let report = VenueOutput::EmitExecReport {
            order_key: Some(key),
            ord_status,
            exec_type: ExecType::Trade,
            venue_code: 0,
            ord_rej_reason: None,
            restatement_reason: None,
            last_qty: last_qty.as_qty(),
            last_px,
            cum_qty: Qty::try_new(new_cum.get(), acct_qty_scale)?,
            leaves_qty: Qty::try_new(leaves.get(), acct_qty_scale)?,
            avg_px,
            exec_id,
            exec_ref_id: None,
            cl_ord_id: active_cl_ord_id,
            orig_cl_ord_id: None,
            venue_order_id: active_venue_order_id,
            event_terms: Some(event_terms),
        };

        let written =
            if is_filled && (expire_at.is_some() || drop_pc.is_some() || drop_pr.is_some()) {
                let mut staged = StagedOutputs::new();
                if expire_at.is_some() {
                    staged.push(VenueOutput::CancelTimer {
                        order_key: key,
                        deadline_rev,
                    })?;
                }
                if let Some(pc) = drop_pc {
                    staged.push(VenueOutput::EmitCancelReject {
                        order_key: Some(key),
                        ord_status: OrdStatus::Filled,
                        venue_code: 0,
                        cl_ord_id: pc.req_cl_ord_id,
                        orig_cl_ord_id: active_cl_ord_id,
                        venue_order_id: active_venue_order_id,
                        response_to: CxlRejResponseTo::Cancel,
                        cxl_rej_reason: CxlRejReason::TooLateToCancel,
                    })?;
                }
                if let Some(pr) = drop_pr {
                    staged.push(VenueOutput::EmitCancelReject {
                        order_key: Some(key),
                        ord_status: OrdStatus::Filled,
                        venue_code: 0,
                        cl_ord_id: pr.req_cl_ord_id,
                        orig_cl_ord_id: active_cl_ord_id,
                        venue_order_id: active_venue_order_id,
                        response_to: CxlRejResponseTo::CancelReplace,
                        cxl_rej_reason: CxlRejReason::TooLateToCancel,
                    })?;
                }
                staged.push(report)?;
                self.flush_outputs(&staged, out_buf)?
            } else {
                self.flush_one_output(report, out_buf)?
            };

        // Commit ledger & seen report (reusing precomputed hash).
        let allow_evict = self.config.allow_venue_ledger_eviction;
        let mut mark_history_incomplete = false;
        let seen_res = self.ledger.alloc_seen_report_hashed(
            SeenReportEntry {
                order_key: key,
                exec_id,
                kind: ReportKind::Execution,
                ref_exec_id: None,
                qty: raw_qty,
                qty_scale: term_qty_scale,
                px: raw_px,
                px_scale: term_price_scale,
                pinned_refs: 0,
            },
            allow_evict,
            exec_hash,
        );
        match seen_res {
            Ok(sr) => {
                if let Some(evicted_key) = sr.evicted_order {
                    if evicted_key == key {
                        mark_history_incomplete = true;
                    } else if let Ok(ev_o) = self.slab.get_mut(evicted_key) {
                        ev_o.history_incomplete = true;
                    }
                }
                match self.ledger.alloc_exec_entry(
                    ExecEntry {
                        order_key: key,
                        orig_report_slot: sr.slot,
                        curr_report_slot: sr.slot,
                        qty: raw_qty,
                        px: raw_px,
                        px_scale: term_price_scale,
                        rev_count: 0,
                        last_rev_num: None,
                        pre_anchor_untrusted: false,
                        busted: false,
                    },
                    allow_evict,
                ) {
                    Ok(er) => {
                        if er.evicted_self {
                            mark_history_incomplete = true;
                        }
                    }
                    Err(e) => {
                        if !allow_evict {
                            return Err(e.into());
                        }
                        mark_history_incomplete = true;
                    }
                }
            }
            Err(e) => {
                if !allow_evict {
                    return Err(e.into());
                }
                mark_history_incomplete = true;
            }
        }

        if drop_pc.is_some() {
            self.aliases.retire_pending_cancel(key);
        }
        if drop_pr.is_some() {
            self.aliases.retire_pending_replace(key);
        }
        // Commit only the changed fields in place (no 832-byte copy).
        let o = self.slab.get_mut(key)?;
        o.cum_executed = new_cum;
        o.cum_accounted = new_cum;
        o.notional = new_notional;
        if drop_pc.is_some() {
            o.pending_cancel = None;
        }
        if drop_pr.is_some() {
            o.pending_replace = None;
        }
        if mark_history_incomplete {
            o.history_incomplete = true;
        }

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_bust(
        &mut self,
        key: OrderKey,
        exec_id: ExecId,
        exec_ref_id: ExecId,
        reopen: bool,
        ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut next = *self.slab.get(key)?;
        if self.ledger.lookup_seen(key, exec_id).is_some() {
            return Err(StorageError::DuplicateExecId.into());
        }
        let Some((exec_slot, _)) = self.ledger.find_exec_by_ref(key, exec_ref_id) else {
            return Err(TransitionError::UnknownExecRef.into());
        };
        let entry = *self
            .ledger
            .get_exec(exec_slot)
            .ok_or(TransitionError::UnknownExecRef)?;
        if entry.busted {
            return Err(OrdstateError::invalid_transition(
                "execution is already busted",
            ));
        }
        if !self.config.allow_venue_ledger_eviction && self.ledger.seen_reports_remaining() == 0 {
            return Err(StorageError::LedgerCapacityExceeded {
                resource: "seen_reports",
            }
            .into());
        }

        let was_filled = !next.closure.is_closed() && next.cum_executed == next.order_qty;
        let old_notional = entry.qty.checked_mul_price(entry.px)?;
        let new_cum = next.cum_executed.checked_sub(entry.qty)?;
        let new_notional = next.notional.checked_sub(old_notional)?;

        // A FOK or AON order cannot be reopened into an open partially-filled state (it would
        // violate all-or-nothing semantics and could never be canceled or expired).
        if was_filled && new_cum < next.order_qty && reopen && new_cum.get() > 0 {
            if next.tif == TimeInForce::Fok {
                return Err(TransitionError::FokPartialClosure.into());
            }
            if next.exec_inst.is_all_or_none() {
                return Err(TransitionError::AllOrNonePartialClosure.into());
            }
        }

        next.cum_executed = new_cum;
        next.cum_accounted = new_cum;
        next.notional = new_notional;

        let mut staged = StagedOutputs::new();
        if was_filled && new_cum < next.order_qty {
            if reopen {
                if let Some(exp) = next.expire_at {
                    next.deadline_rev = next.deadline_rev.checked_next()?;
                    if ts < exp {
                        staged.push(VenueOutput::ScheduleTimer {
                            order_key: key,
                            deadline_rev: next.deadline_rev,
                            expire_at: exp,
                        })?;
                    } else {
                        staged.push(VenueOutput::ExpiryDue {
                            order_key: key,
                            deadline_rev: next.deadline_rev,
                        })?;
                    }
                }
            } else {
                next.closure = ClosureState::Canceled;
                next.closure_source = Some(ClosureSource::VenueFact);
            }
        }

        staged.push(build_exec_report(
            key,
            &next,
            ExecType::TradeCancel,
            0,
            None,
            Qty::ZERO,
            Price::try_new(0, 0)?,
            exec_id,
            Some(exec_ref_id),
            next.active_cl_ord_id,
            None,
        )?)?;
        let written = self.flush_outputs(&staged, out_buf)?;

        // Commit.
        let allow_evict = self.config.allow_venue_ledger_eviction;
        let sr = self.ledger.alloc_seen_report(
            SeenReportEntry {
                order_key: key,
                exec_id,
                kind: ReportKind::TradeCancel,
                ref_exec_id: Some(exec_ref_id),
                qty: RawQty::ZERO,
                qty_scale: next.term_qty_scale,
                px: RawPrice(0),
                px_scale: next.term_price_scale,
                pinned_refs: 0,
            },
            allow_evict,
        )?;
        if let Some(evicted_key) = sr.evicted_order {
            if evicted_key == key {
                next.history_incomplete = true;
            } else if let Ok(ev_o) = self.slab.get_mut(evicted_key) {
                ev_o.history_incomplete = true;
            }
        }
        self.ledger.update_exec_curr_report(exec_slot, sr.slot);
        if let Some(e) = self.ledger.get_exec_mut(exec_slot) {
            e.qty = RawQty::ZERO;
            e.busted = true;
            e.rev_count = e.rev_count.saturating_add(1);
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_engine_correct(
        &mut self,
        key: OrderKey,
        exec_id: ExecId,
        exec_ref_id: ExecId,
        new_qty: NonZeroQty,
        new_px: Price,
        reopen: bool,
        ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut next = *self.slab.get(key)?;
        if self.ledger.lookup_seen(key, exec_id).is_some() {
            return Err(StorageError::DuplicateExecId.into());
        }
        let Some((exec_slot, _)) = self.ledger.find_exec_by_ref(key, exec_ref_id) else {
            return Err(TransitionError::UnknownExecRef.into());
        };
        let entry = *self
            .ledger
            .get_exec(exec_slot)
            .ok_or(TransitionError::UnknownExecRef)?;
        if entry.busted {
            return Err(OrdstateError::invalid_transition(
                "cannot correct an already busted execution",
            ));
        }

        let raw_qty = new_qty.rescale_to_command_scale(next.term_qty_scale)?;
        let raw_px = new_px.rescale_to_command_scale(next.term_price_scale)?;
        let base_cum = next.cum_executed.checked_sub(entry.qty)?;
        let new_cum = base_cum.checked_add(raw_qty)?;
        if new_cum > next.order_qty {
            return Err(TransitionError::Overfill.into());
        }
        let old_term = entry.qty.checked_mul_price(entry.px)?;
        let new_term = raw_qty.checked_mul_price(raw_px)?;
        let new_notional = next.notional.checked_sub(old_term)?.checked_add(new_term)?;

        if !self.config.allow_venue_ledger_eviction && self.ledger.seen_reports_remaining() == 0 {
            return Err(StorageError::LedgerCapacityExceeded {
                resource: "seen_reports",
            }
            .into());
        }

        let was_filled = !next.closure.is_closed() && next.cum_executed == next.order_qty;
        next.cum_executed = new_cum;
        next.cum_accounted = new_cum;
        next.notional = new_notional;

        let mut staged = StagedOutputs::new();
        let mut drop_pc = None;
        let mut drop_pr = None;

        if !next.closure.is_closed() && new_cum == next.order_qty && !was_filled {
            if next.expire_at.is_some() {
                staged.push(VenueOutput::CancelTimer {
                    order_key: key,
                    deadline_rev: next.deadline_rev,
                })?;
            }
            if let Some(pc) = next.pending_cancel.take() {
                drop_pc = Some(pc);
                staged.push(VenueOutput::EmitCancelReject {
                    order_key: Some(key),
                    ord_status: OrdStatus::Filled,
                    venue_code: 0,
                    cl_ord_id: pc.req_cl_ord_id,
                    orig_cl_ord_id: next.active_cl_ord_id,
                    venue_order_id: next.active_venue_order_id,
                    response_to: CxlRejResponseTo::Cancel,
                    cxl_rej_reason: CxlRejReason::TooLateToCancel,
                })?;
            }
            if let Some(pr) = next.pending_replace.take() {
                drop_pr = Some(pr);
                staged.push(VenueOutput::EmitCancelReject {
                    order_key: Some(key),
                    ord_status: OrdStatus::Filled,
                    venue_code: 0,
                    cl_ord_id: pr.req_cl_ord_id,
                    orig_cl_ord_id: next.active_cl_ord_id,
                    venue_order_id: next.active_venue_order_id,
                    response_to: CxlRejResponseTo::CancelReplace,
                    cxl_rej_reason: CxlRejReason::TooLateToCancel,
                })?;
            }
        } else if was_filled && new_cum < next.order_qty {
            if reopen {
                // A FOK or AON order cannot be reopened into an open partially-filled state.
                if new_cum.get() > 0 {
                    if next.tif == TimeInForce::Fok {
                        return Err(TransitionError::FokPartialClosure.into());
                    }
                    if next.exec_inst.is_all_or_none() {
                        return Err(TransitionError::AllOrNonePartialClosure.into());
                    }
                }
                if let Some(exp) = next.expire_at {
                    next.deadline_rev = next.deadline_rev.checked_next()?;
                    if ts < exp {
                        staged.push(VenueOutput::ScheduleTimer {
                            order_key: key,
                            deadline_rev: next.deadline_rev,
                            expire_at: exp,
                        })?;
                    } else {
                        staged.push(VenueOutput::ExpiryDue {
                            order_key: key,
                            deadline_rev: next.deadline_rev,
                        })?;
                    }
                }
            } else {
                next.closure = ClosureState::Canceled;
                next.closure_source = Some(ClosureSource::VenueFact);
            }
        }

        staged.push(build_exec_report(
            key,
            &next,
            ExecType::TradeCorrect,
            0,
            None,
            new_qty.as_qty(),
            new_px,
            exec_id,
            Some(exec_ref_id),
            next.active_cl_ord_id,
            None,
        )?)?;
        let written = self.flush_outputs(&staged, out_buf)?;

        // Commit.
        let allow_evict = self.config.allow_venue_ledger_eviction;
        let sr = self.ledger.alloc_seen_report(
            SeenReportEntry {
                order_key: key,
                exec_id,
                kind: ReportKind::TradeCorrect,
                ref_exec_id: Some(exec_ref_id),
                qty: raw_qty,
                qty_scale: next.term_qty_scale,
                px: raw_px,
                px_scale: next.term_price_scale,
                pinned_refs: 0,
            },
            allow_evict,
        )?;
        if let Some(evicted_key) = sr.evicted_order {
            if evicted_key == key {
                next.history_incomplete = true;
            } else if let Ok(ev_o) = self.slab.get_mut(evicted_key) {
                ev_o.history_incomplete = true;
            }
        }
        self.ledger.update_exec_curr_report(exec_slot, sr.slot);
        if let Some(e) = self.ledger.get_exec_mut(exec_slot) {
            e.qty = raw_qty;
            e.px = raw_px;
            e.px_scale = next.term_price_scale;
            e.rev_count = e.rev_count.saturating_add(1);
        }
        if drop_pc.is_some() {
            self.aliases.retire_pending_cancel(key);
        }
        if drop_pr.is_some() {
            self.aliases.retire_pending_replace(key);
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_trigger_stop(
        &mut self,
        key: OrderKey,
        exec_id: Option<ExecId>,
        triggered_stop_px: Option<Price>,
        activated_limit_px: Option<Price>,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut next = *self.slab.get(key)?;
        if next.ack != AckState::Acknowledged
            || next.closure.is_closed()
            || next.cum_executed.get() > 0
            || !next.ord_type.is_stop_like()
            || next.is_triggered
        {
            return Err(OrdstateError::invalid_transition(
                "engine trigger_stop requires acknowledged open untriggered stop/trailing order",
            ));
        }

        let mut emit_restate_exec_id = None;
        match next.ord_type {
            OrdType::Stop | OrdType::StopLimit => {
                if exec_id.is_some() || triggered_stop_px.is_some() || activated_limit_px.is_some()
                {
                    return Err(OrdstateError::validation(
                        "plain stop/stop-limit trigger must not pass exec_id, triggered_stop_px, or activated_limit_px",
                    ));
                }
            }
            OrdType::TrailingStop => {
                let Some(eid) = exec_id else {
                    return Err(OrdstateError::validation(
                        "trailing stop trigger requires exec_id",
                    ));
                };
                let Some(spx) = triggered_stop_px else {
                    return Err(OrdstateError::validation(
                        "trailing stop trigger requires triggered_stop_px",
                    ));
                };
                if activated_limit_px.is_some() {
                    return Err(OrdstateError::validation(
                        "trailing stop trigger must not pass activated_limit_px",
                    ));
                }
                next.stop_px = Some(spx.rescale_to_command_scale(next.term_price_scale)?);
                emit_restate_exec_id = Some(eid);
            }
            OrdType::TrailingStopLimit => {
                let Some(eid) = exec_id else {
                    return Err(OrdstateError::validation(
                        "trailing stop-limit trigger requires exec_id",
                    ));
                };
                let Some(spx) = triggered_stop_px else {
                    return Err(OrdstateError::validation(
                        "trailing stop-limit trigger requires triggered_stop_px",
                    ));
                };
                let Some(lpx) = activated_limit_px else {
                    return Err(OrdstateError::validation(
                        "trailing stop-limit trigger requires activated_limit_px",
                    ));
                };
                next.stop_px = Some(spx.rescale_to_command_scale(next.term_price_scale)?);
                next.limit_px = Some(lpx.rescale_to_command_scale(next.term_price_scale)?);
                emit_restate_exec_id = Some(eid);
            }
            OrdType::Market | OrdType::Limit | OrdType::Pegged => unreachable!(),
        }

        next.is_triggered = true;

        let mut staged = StagedOutputs::new();
        staged.push(VenueOutput::StopTriggered { order_key: key })?;
        if let Some(eid) = emit_restate_exec_id {
            staged.push(build_exec_report_with_reason(
                key,
                &next,
                ExecType::Restated,
                0,
                None,
                Some(ExecRestatementReason::TriggerActivated),
                Qty::ZERO,
                Price::try_new(0, 0)?,
                eid,
                None,
                next.active_cl_ord_id,
                None,
            )?)?;
        }
        let written = self.flush_outputs(&staged, out_buf)?;

        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_engine_restate(
        &mut self,
        key: OrderKey,
        exec_id: ExecId,
        reason: ExecRestatementReason,
        restate_rev: u64,
        new_stop_px: Price,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        if restate_rev == 0 {
            return Err(OrdstateError::validation("restate_rev must be > 0"));
        }
        if reason == ExecRestatementReason::TriggerActivated {
            return Err(OrdstateError::validation(
                "engine restate cannot use TriggerActivated; use EngineTriggerStop",
            ));
        }
        let mut next = *self.slab.get(key)?;
        // Check monotonic restate_rev BEFORE !is_triggered so stale retries after trigger
        // return Ignored(Stale) instead of InvalidTransition.
        if restate_rev <= next.last_restate_rev {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Stale),
                outputs_written: 0,
            });
        }
        if next.ack != AckState::Acknowledged
            || next.closure.is_closed()
            || next.cum_executed >= next.order_qty
            || !next.ord_type.is_trailing()
            || next.is_triggered
        {
            return Err(OrdstateError::invalid_transition(
                "engine restate requires acknowledged open untriggered trailing order",
            ));
        }
        let raw_stop = new_stop_px.rescale_to_command_scale(next.term_price_scale)?;
        next.stop_px = Some(raw_stop);
        next.last_restate_rev = restate_rev;

        let mut staged = StagedOutputs::new();
        staged.push(build_exec_report_with_reason(
            key,
            &next,
            ExecType::Restated,
            0,
            None,
            Some(reason),
            Qty::ZERO,
            Price::try_new(0, 0)?,
            exec_id,
            None,
            next.active_cl_ord_id,
            None,
        )?)?;
        let written = self.flush_outputs(&staged, out_buf)?;

        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_engine_expire(
        &mut self,
        key: OrderKey,
        exec_id: ExecId,
        expected_deadline_rev: Option<DeadlineRev>,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut next = *self.slab.get(key)?;
        if next.closure.is_closed() || next.cum_executed >= next.order_qty {
            return Err(OrdstateError::invalid_transition(
                "engine expire requires open unfilled order",
            ));
        }
        if next.tif == TimeInForce::Fok && next.cum_executed.get() > 0 {
            return Err(TransitionError::FokPartialClosure.into());
        }
        if next.exec_inst.is_all_or_none() && next.cum_executed.get() > 0 {
            return Err(TransitionError::AllOrNonePartialClosure.into());
        }
        if let Some(exp_rev) = expected_deadline_rev
            && exp_rev != next.deadline_rev
        {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::StaleTimer),
                outputs_written: 0,
            });
        }

        let was_armed = next.ack == AckState::Acknowledged && next.expire_at.is_some();
        let prev_pc = next.pending_cancel.take();
        let prev_pr = next.pending_replace.take();
        next.closure = ClosureState::Expired;
        next.closure_source = Some(ClosureSource::VenueFact);

        let mut staged = StagedOutputs::new();
        if let Some(pc) = prev_pc {
            staged.push(VenueOutput::EmitCancelReject {
                order_key: Some(key),
                ord_status: OrdStatus::Expired,
                venue_code: 0,
                cl_ord_id: pc.req_cl_ord_id,
                orig_cl_ord_id: next.active_cl_ord_id,
                venue_order_id: next.active_venue_order_id,
                response_to: CxlRejResponseTo::Cancel,
                cxl_rej_reason: CxlRejReason::TooLateToCancel,
            })?;
        }
        if let Some(pr) = prev_pr {
            staged.push(VenueOutput::EmitCancelReject {
                order_key: Some(key),
                ord_status: OrdStatus::Expired,
                venue_code: 0,
                cl_ord_id: pr.req_cl_ord_id,
                orig_cl_ord_id: next.active_cl_ord_id,
                venue_order_id: next.active_venue_order_id,
                response_to: CxlRejResponseTo::CancelReplace,
                cxl_rej_reason: CxlRejReason::TooLateToCancel,
            })?;
        }
        if expected_deadline_rev.is_none() && was_armed {
            staged.push(VenueOutput::CancelTimer {
                order_key: key,
                deadline_rev: next.deadline_rev,
            })?;
        }
        staged.push(build_exec_report(
            key,
            &next,
            ExecType::Expired,
            0,
            None,
            Qty::ZERO,
            Price::try_new(0, 0)?,
            exec_id,
            None,
            next.active_cl_ord_id,
            None,
        )?)?;
        let written = self.flush_outputs(&staged, out_buf)?;

        if prev_pc.is_some() {
            self.aliases.retire_pending_cancel(key);
        }
        if prev_pr.is_some() {
            self.aliases.retire_pending_replace(key);
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_venue_timer(
        &self,
        key: OrderKey,
        deadline_rev: DeadlineRev,
        now: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let order = self.slab.get(key)?;
        if order.closure.is_closed() || order.cum_executed >= order.order_qty {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::AlreadyTerminal),
                outputs_written: 0,
            });
        }
        let Some(exp) = order.expire_at else {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::StaleTimer),
                outputs_written: 0,
            });
        };
        if deadline_rev != order.deadline_rev {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::StaleTimer),
                outputs_written: 0,
            });
        }
        if now < exp {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::NotDue),
                outputs_written: 0,
            });
        }

        let mut staged = StagedOutputs::new();
        staged.push(VenueOutput::ExpiryDue {
            order_key: key,
            deadline_rev,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_venue_import(
        &mut self,
        snap: VenueOrderSnapshot,
        ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let (raw_qty, raw_limit, raw_stop, raw_display, raw_min) = validate_new_order_terms(
            snap.ord_type,
            snap.tif,
            snap.is_triggered,
            snap.exec_inst,
            snap.term_price_scale,
            snap.term_qty_scale,
            snap.order_qty.as_qty(),
            snap.limit_px,
            snap.stop_px,
            snap.display_qty.map(NonZeroQty::as_qty),
            snap.min_qty.map(NonZeroQty::as_qty),
            snap.price_spec,
            snap.expire_at,
        )?;
        let raw_cum = snap
            .cum_executed
            .rescale_to_command_scale(snap.term_qty_scale)?;
        if raw_cum > raw_qty {
            return Err(TransitionError::Overfill.into());
        }
        if raw_cum.get() == 0 && snap.notional.get() != 0 {
            return Err(OrdstateError::validation(
                "venue import notional must be zero when cum_executed is zero",
            ));
        }

        let order = OrderState {
            ack: snap.ack,
            closure: snap.closure,
            closure_source: if snap.closure.is_closed() {
                Some(ClosureSource::VenueFact)
            } else {
                None
            },
            instrument_id: snap.instrument_id,
            side: snap.side,
            ord_type: snap.ord_type,
            tif: snap.tif,
            term_price_scale: snap.term_price_scale,
            term_qty_scale: snap.term_qty_scale,
            accepted_price_scale: snap.term_price_scale,
            accepted_qty_scale: snap.term_qty_scale,
            order_qty: raw_qty,
            limit_px: raw_limit,
            stop_px: raw_stop,
            expire_at: snap.expire_at,
            deadline_rev: snap.deadline_rev,
            is_triggered: snap.is_triggered,
            exec_inst: snap.exec_inst,
            display_qty: raw_display,
            min_qty: raw_min,
            price_spec: snap.price_spec,
            last_restate_rev: snap.last_restate_rev,
            acct_price_scale: snap.term_price_scale,
            acct_qty_scale: snap.term_qty_scale,
            cum_executed: raw_cum,
            cum_adjustments: 0,
            cum_accounted: raw_cum,
            notional: snap.notional,
            cum_reported: RawQty::ZERO,
            reported_leaves: None,
            reported_avg_px: None,
            pending_cancel: snap.pending_cancel,
            pending_replace: snap.pending_replace,
            needs_reconciliation: false,
            history_incomplete: true,
            unbounded_anchor: false,
            adopted: false,
            exec_inst_conflict_reported: false,
            export_boundary_uncertified: false,
            cutover: None,
            last_exec_boundary: None,
            last_lifecycle_boundary: None,
            last_terms_boundary: None,
            last_snapshot_boundary: None,
            active_cl_ord_id: snap.active_cl_ord_id,
            active_venue_order_id: snap.active_venue_order_id,
            cum_baseline: RawQty::ZERO,
            cum_baseline_reset_boundary: None,
            user_data: snap.user_data,
        };
        check_venue_order_invariants(&order)?;
        if let Some(ref pr) = order.pending_replace {
            validate_pending_replace_for_import(&order, pr)?;
        }
        let _ = order.avg_px()?;

        // Check duplicate aliases (including intra-snapshot duplicates).
        if self
            .aliases
            .resolve_cl_ord_id(&snap.active_cl_ord_id)
            .is_some()
        {
            return Err(StorageError::DuplicateClOrdId.into());
        }
        let mut needed_cl = 1usize;
        if let Some(pc) = snap.pending_cancel {
            if pc.req_cl_ord_id == snap.active_cl_ord_id
                || self.aliases.resolve_cl_ord_id(&pc.req_cl_ord_id).is_some()
            {
                return Err(StorageError::DuplicateClOrdId.into());
            }
            needed_cl += 1;
        }
        if let Some(pr) = snap.pending_replace {
            if pr.req_cl_ord_id == snap.active_cl_ord_id
                || snap.pending_cancel.map(|p| p.req_cl_ord_id) == Some(pr.req_cl_ord_id)
                || self.aliases.resolve_cl_ord_id(&pr.req_cl_ord_id).is_some()
            {
                return Err(StorageError::DuplicateClOrdId.into());
            }
            needed_cl += 1;
        }
        let mut needed_venue = 0usize;
        if let Some(vid) = snap.active_venue_order_id {
            if self.aliases.resolve_venue_order_id(&vid).is_some() {
                return Err(StorageError::DuplicateVenueOrderId.into());
            }
            needed_venue = 1;
        }

        if !self.slab.has_capacity() {
            return Err(StorageError::CapacityExceeded {
                resource: "order_slab",
            }
            .into());
        }
        if !self.aliases.has_cl_capacity(needed_cl) {
            return Err(StorageError::CapacityExceeded {
                resource: "cl_ord_id_index",
            }
            .into());
        }
        if needed_venue > 0 && !self.aliases.has_venue_capacity(needed_venue) {
            return Err(StorageError::CapacityExceeded {
                resource: "venue_order_id_index",
            }
            .into());
        }

        let needs_timer = !order.closure.is_closed()
            && order.cum_executed < order.order_qty
            && order.ack == AckState::Acknowledged
            && order.expire_at.is_some();
        let timer_emitted = needs_timer
            && (!self.suppress_side_effects || order.expire_at.is_some_and(|exp| ts >= exp));
        let req_outputs = if timer_emitted { 2 } else { 1 };
        if out_buf.len() < req_outputs {
            return Err(StorageError::BufferTooSmall {
                outputs_required: req_outputs,
                arena_required: 0,
            }
            .into());
        }

        // Commit.
        let key = self.slab.alloc(order)?;
        self.aliases
            .bind_initial_cl_ord_id(key, snap.active_cl_ord_id)?;
        if let Some(vid) = snap.active_venue_order_id {
            self.aliases.bind_venue_order_id(key, vid)?;
        }
        if let Some(pc) = snap.pending_cancel {
            self.aliases.pin_pending_cancel(key, pc.req_cl_ord_id)?;
        }
        if let Some(pr) = snap.pending_replace {
            self.aliases.pin_pending_replace(key, pr.req_cl_ord_id)?;
        }

        let mut staged = StagedOutputs::new();
        staged.push(VenueOutput::OrderImported { order_key: key })?;
        if needs_timer && let Some(exp) = order.expire_at {
            if ts < exp {
                staged.push(VenueOutput::ScheduleTimer {
                    order_key: key,
                    deadline_rev: order.deadline_rev,
                    expire_at: exp,
                })?;
            } else {
                staged.push(VenueOutput::ExpiryDue {
                    order_key: key,
                    deadline_rev: order.deadline_rev,
                })?;
            }
        }
        let written = self.flush_outputs(&staged, out_buf)?;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_venue_purge(
        &mut self,
        key: OrderKey,
        confirm_discard_history: bool,
        _ts: Timestamp,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let order = self.slab.get(key)?;
        if !order.is_venue_terminal() {
            return Err(TransitionError::OrderNotTerminal.into());
        }
        if !confirm_discard_history {
            return Err(TransitionError::PurgeUnconfirmed.into());
        }

        let written =
            self.flush_one_output(VenueOutput::OrderPurged { order_key: key }, out_buf)?;

        self.slab.remove(key)?;
        self.aliases.purge_order(key);
        self.ledger.purge_order(key);

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_cancel_reject_only(
        &self,
        order_key: Option<OrderKey>,
        ord_status: OrdStatus,
        venue_code: i32,
        cl_ord_id: ClOrdId,
        orig_cl_ord_id: ClOrdId,
        venue_order_id: Option<VenueOrderId>,
        response_to: CxlRejResponseTo,
        cxl_rej_reason: CxlRejReason,
        out_buf: &mut [Option<VenueOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut staged = StagedOutputs::new();
        staged.push(VenueOutput::EmitCancelReject {
            order_key,
            ord_status,
            venue_code,
            cl_ord_id,
            orig_cl_ord_id,
            venue_order_id,
            response_to,
            cxl_rej_reason,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;
        Ok(ApplyResult {
            key: order_key,
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn validate_new_order_terms(
    ord_type: OrdType,
    tif: TimeInForce,
    is_triggered: bool,
    exec_inst: ExecInstFlags,
    term_price_scale: u8,
    term_qty_scale: u8,
    qty: Qty,
    limit_px: Option<Price>,
    stop_px: Option<Price>,
    display_qty: Option<Qty>,
    min_qty: Option<Qty>,
    price_spec: PriceSpec,
    expire_at: Option<Timestamp>,
) -> Result<
    (
        RawQty,
        Option<RawPrice>,
        Option<RawPrice>,
        Option<RawQty>,
        Option<RawQty>,
    ),
    OrdstateError,
> {
    validate_scale(term_price_scale)?;
    validate_scale(term_qty_scale)?;
    let raw_qty = qty.rescale_to_command_scale(term_qty_scale)?;
    let raw_limit = match limit_px {
        Some(p) => Some(p.rescale_to_command_scale(term_price_scale)?),
        None => None,
    };
    let raw_stop = match stop_px {
        Some(p) => Some(p.rescale_to_command_scale(term_price_scale)?),
        None => None,
    };
    let raw_display = match display_qty {
        Some(q) => Some(q.rescale_to_command_scale(term_qty_scale)?),
        None => None,
    };
    let raw_min = match min_qty {
        Some(q) => Some(q.rescale_to_command_scale(term_qty_scale)?),
        None => None,
    };

    validate_order_terms(
        ord_type,
        tif,
        is_triggered,
        exec_inst,
        raw_qty,
        raw_limit,
        raw_stop,
        raw_display,
        raw_min,
        price_spec,
        expire_at,
        term_price_scale,
        false,
    )?;

    Ok((raw_qty, raw_limit, raw_stop, raw_display, raw_min))
}

fn rescale_price_update(
    upd: FieldUpdate<Price>,
    scale: u8,
) -> Result<FieldUpdate<RawPrice>, OrdstateError> {
    match upd {
        FieldUpdate::Keep => Ok(FieldUpdate::Keep),
        FieldUpdate::Clear => Ok(FieldUpdate::Clear),
        FieldUpdate::Set(p) => Ok(FieldUpdate::Set(p.rescale_to_command_scale(scale)?)),
    }
}

fn rescale_qty_update(
    upd: FieldUpdate<Qty>,
    scale: u8,
) -> Result<FieldUpdate<RawQty>, OrdstateError> {
    match upd {
        FieldUpdate::Keep => Ok(FieldUpdate::Keep),
        FieldUpdate::Clear => Ok(FieldUpdate::Clear),
        FieldUpdate::Set(q) => Ok(FieldUpdate::Set(q.rescale_to_command_scale(scale)?)),
    }
}

/// Validates structural invariants of a `PendingReplace` at `VenueImportOrder` time.
///
/// Only rejects values that can *never* be valid (`new_qty <= 0`, `display_qty`/`min_qty`
/// exceeding `new_qty`, invalid scale/term combinations for `ord_type`/`tif`/`exec_inst`, or
/// client-supplied `stop_px` on a trailing order). Live-state conflicts that can arise
/// legitimately before `export_order` — such as a pending `stop_px` or trailing `price_spec`
/// change that was staged before `EngineTriggerStop` — are intentionally permitted on import
/// and remain enforced by `validate_pending_replace_against_live` on `EngineAcceptReplace`.
fn validate_pending_replace_for_import(
    order: &OrderState,
    pr: &PendingReplace,
) -> Result<(), OrdstateError> {
    if order.ord_type.is_trailing() && !pr.new_stop_px.is_keep() {
        return Err(OrdstateError::validation(
            "trailing order stop_px is engine-owned and must be Keep on replace",
        ));
    }

    let res_limit = pr.new_limit_px.apply_to(order.limit_px);
    let res_stop = pr.new_stop_px.apply_to(order.stop_px);
    let res_expire = pr.new_expire_at.apply_to(order.expire_at);
    let res_display = pr.new_display_qty.apply_to(order.display_qty);
    let res_min = pr.new_min_qty.apply_to(order.min_qty);
    let res_spec = match pr.new_price_spec {
        FieldUpdate::Keep => order.price_spec,
        FieldUpdate::Set(s) => s,
        FieldUpdate::Clear => PriceSpec::None,
    };

    // For a triggered `TrailingStopLimit`, a pending replace staged pre-trigger may carry
    // `new_limit_px = Clear` (`res_limit = None`), while one staged post-trigger carries a
    // limit price (`res_limit = Some(_)`). Both are structurally reachable at import.
    let term_triggered = if order.ord_type == OrdType::TrailingStopLimit && order.is_triggered {
        res_limit.is_some()
    } else {
        order.is_triggered
    };

    validate_order_terms(
        order.ord_type,
        order.tif,
        term_triggered,
        order.exec_inst,
        pr.new_qty,
        res_limit,
        res_stop,
        res_display,
        res_min,
        res_spec,
        res_expire,
        order.term_price_scale,
        false,
    )
}

#[allow(clippy::type_complexity)]
fn validate_pending_replace_against_live(
    order: &OrderState,
    pr: &PendingReplace,
) -> Result<
    (
        Option<RawPrice>,
        Option<RawPrice>,
        Option<Timestamp>,
        Option<RawQty>,
        Option<RawQty>,
        PriceSpec,
    ),
    OrdstateError,
> {
    // Engine owns stop_px on trailing orders: client replace must leave new_stop_px = Keep.
    if order.ord_type.is_trailing() && !pr.new_stop_px.is_keep() {
        return Err(OrdstateError::validation(
            "trailing order stop_px is engine-owned and must be Keep on replace",
        ));
    }
    // Post-trigger immutability for stop_px and TrailSpec.
    if order.is_triggered {
        if !pr.new_stop_px.is_keep() && pr.new_stop_px.apply_to(order.stop_px) != order.stop_px {
            return Err(OrdstateError::validation(
                "stop_px cannot be modified after trigger",
            ));
        }
        if order.ord_type.is_trailing() && !pr.new_price_spec.is_keep() {
            let next_spec = match pr.new_price_spec {
                FieldUpdate::Keep => order.price_spec,
                FieldUpdate::Set(s) => s,
                FieldUpdate::Clear => PriceSpec::None,
            };
            if next_spec != order.price_spec {
                return Err(OrdstateError::validation(
                    "trail price_spec cannot be modified after trigger",
                ));
            }
        }
    }

    let res_limit = pr.new_limit_px.apply_to(order.limit_px);
    let res_stop = pr.new_stop_px.apply_to(order.stop_px);
    let res_expire = pr.new_expire_at.apply_to(order.expire_at);
    let res_display = pr.new_display_qty.apply_to(order.display_qty);
    let res_min = pr.new_min_qty.apply_to(order.min_qty);
    let res_spec = match pr.new_price_spec {
        FieldUpdate::Keep => order.price_spec,
        FieldUpdate::Set(s) => s,
        FieldUpdate::Clear => PriceSpec::None,
    };

    validate_order_terms(
        order.ord_type,
        order.tif,
        order.is_triggered,
        order.exec_inst,
        pr.new_qty,
        res_limit,
        res_stop,
        res_display,
        res_min,
        res_spec,
        res_expire,
        order.term_price_scale,
        false,
    )?;

    Ok((
        res_limit,
        res_stop,
        res_expire,
        res_display,
        res_min,
        res_spec,
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_exec_report(
    key: OrderKey,
    order: &OrderState,
    exec_type: ExecType,
    venue_code: i32,
    ord_rej_reason: Option<OrdRejReason>,
    last_qty: Qty,
    last_px: Price,
    exec_id: ExecId,
    exec_ref_id: Option<ExecId>,
    cl_ord_id: ClOrdId,
    orig_cl_ord_id: Option<ClOrdId>,
) -> Result<VenueOutput, OrdstateError> {
    build_exec_report_with_reason(
        key,
        order,
        exec_type,
        venue_code,
        ord_rej_reason,
        None,
        last_qty,
        last_px,
        exec_id,
        exec_ref_id,
        cl_ord_id,
        orig_cl_ord_id,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_exec_report_with_reason(
    key: OrderKey,
    order: &OrderState,
    exec_type: ExecType,
    venue_code: i32,
    ord_rej_reason: Option<OrdRejReason>,
    restatement_reason: Option<ExecRestatementReason>,
    last_qty: Qty,
    last_px: Price,
    exec_id: ExecId,
    exec_ref_id: Option<ExecId>,
    cl_ord_id: ClOrdId,
    orig_cl_ord_id: Option<ClOrdId>,
) -> Result<VenueOutput, OrdstateError> {
    let (cum, leaves) = order.venue_effective_quantities();
    Ok(VenueOutput::EmitExecReport {
        order_key: Some(key),
        ord_status: order.project_venue_ord_status(),
        exec_type,
        venue_code,
        ord_rej_reason,
        restatement_reason,
        last_qty,
        last_px,
        cum_qty: Qty::try_new(cum.get(), order.acct_qty_scale)?,
        leaves_qty: Qty::try_new(leaves.get(), order.acct_qty_scale)?,
        avg_px: order.avg_px()?,
        exec_id,
        exec_ref_id,
        cl_ord_id,
        orig_cl_ord_id,
        venue_order_id: order.active_venue_order_id,
        event_terms: Some(order.to_event_terms()),
    })
}
