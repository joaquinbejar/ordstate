//! Convergent client-side order registry (`ClientRegistry`).

use core::cmp::Ordering;

use crate::client::inputs::{ClientInput, OrderSnapshot};
use crate::client::outputs::ClientOutput;
use crate::client::reconcile::{WatermarkOrder, advance_watermark, compare_watermark};
use crate::error::{MathError, OrdstateError, StorageError, TransitionError};
use crate::replay::codec::{
    MAX_RECORD_BYTES, PERSPECTIVE_CLIENT, decode_client_input, encode_client_input,
};
use crate::replay::sha256::compute_config_digest;
use crate::state::invariants::{check_client_order_invariants, validate_order_terms};
use crate::state::ledger::{
    ExecEntry, ExecIdScope, LedgerPool, ReportKind, SeenReportEntry, advance_exec_boundary,
    check_freshness_barrier, update_export_boundary_on_exec,
};
use crate::state::order::{OrderState, OrderView, PendingCancel, PendingReplace};
use crate::storage::alias_index::{AliasIndex, AliasOp};
use crate::storage::slab::Slab;
use crate::types::config::RegistryConfig;
use crate::types::enums::{
    AckState, ClosureSource, ClosureState, CxlRejReason, CxlRejResponseTo, ExecRestatementReason,
    LocalRejectReason, OrdRejReason, OrdStatus, OrdType, QueryReason, ReconcileReason,
    ReportedStatus, Side, TimeInForce,
};
use crate::types::fixed::{
    NonZeroQty, Price, Qty, RawNotional, RawPrice, RawQty, pow10_i128, scaled_cmp_i64,
    validate_scale,
};
use crate::types::ids::{
    ClOrdId, ExecId, ExtId, InstrumentId, ObsBoundary, OrderKey, OrderRef, UserData, VenueOrderId,
};
use crate::types::modifiers::{ExecInstFlags, FieldUpdate, PriceSpec, ReplaceTerms};
use crate::types::outcomes::{ApplyResult, IgnoreReason, Outcome, UncertainReason};
use crate::types::output_buf::StagedOutputs;
use crate::types::time::{DeadlineRev, Timestamp};

/// Convergent client-side order state machine registry.
///
/// Pre-allocates all slab, alias, ledger, and seen-report storage once in
/// [`ClientRegistry::try_new`] and performs zero heap allocations on [`Self::apply`].
#[derive(Debug, Clone)]
pub struct ClientRegistry {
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

// Compile-time `Send` assertion.
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<ClientRegistry>();
};

impl ClientRegistry {
    /// Creates a new pre-allocated [`ClientRegistry`].
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if `config` violates capacity minimums.
    pub fn try_new(config: RegistryConfig) -> Result<Self, OrdstateError> {
        config.validate_client()?;
        Ok(Self {
            config_digest: compute_config_digest(PERSPECTIVE_CLIENT, &config),
            slab: Slab::try_new(config.max_orders)?,
            aliases: AliasIndex::try_new(
                config.max_orders,
                config.max_aliases,
                config.max_aliases_per_order,
                config.hash_seed,
            )?,
            ledger: LedgerPool::try_new(
                ExecIdScope::PerOrder,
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
        out_buf: &mut [Option<ClientOutput>],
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
        out_buf: &mut [Option<ClientOutput>],
        arena_cap: usize,
    ) -> Result<ApplyResult, OrdstateError> {
        let input = decode_client_input(record)?;
        let prev_suppress = self.suppress_side_effects;
        let prev_arena = self.arena_cap_limit;
        self.suppress_side_effects = true;
        self.arena_cap_limit = arena_cap;
        let res = self.apply_inner(&input, out_buf, self.replay_recording);
        self.suppress_side_effects = prev_suppress;
        self.arena_cap_limit = prev_arena;
        res
    }

    /// Applies one [`ClientInput`] by reference while enforcing an FFI byte-arena budget
    /// (`arena_cap`) atomically before committing any state mutation.
    ///
    /// # Errors
    /// Returns [`OrdstateError`] on invalid local commands, stale `OrderKey`,
    /// capacity exhaustion on commands, or insufficient `out_buf` / `arena_cap` capacity.
    #[inline]
    #[must_use = "ignoring client apply results and outputs is always a bug"]
    pub fn apply_ref_with_arena_cap(
        &mut self,
        input: &ClientInput,
        out_buf: &mut [Option<ClientOutput>],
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
        staged: &StagedOutputs<ClientOutput>,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<usize, StorageError> {
        if !self.suppress_side_effects && self.arena_cap_limit == usize::MAX {
            staged.flush_to(out_buf, ClientOutput::arena_bytes)
        } else {
            staged.flush_to_filtered(
                out_buf,
                self.arena_cap_limit,
                self.suppress_side_effects,
                ClientOutput::is_side_effect,
                ClientOutput::arena_bytes,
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
        Ok(order.to_client_view(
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

    /// Returns the in-flight pending cancel request `ClOrdId`, if any.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Storage`] (`StaleOrderKey`) if `key` is not live.
    #[inline]
    pub fn get_pending_cancel_id(&self, key: OrderKey) -> Result<Option<ClOrdId>, OrdstateError> {
        Ok(self.slab.get(key)?.pending_cancel.map(|p| p.req_cl_ord_id))
    }

    /// Returns the in-flight pending replace request `ClOrdId`, if any.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Storage`] (`StaleOrderKey`) if `key` is not live.
    #[inline]
    pub fn get_pending_replace_id(&self, key: OrderKey) -> Result<Option<ClOrdId>, OrdstateError> {
        Ok(self.slab.get(key)?.pending_replace.map(|p| p.req_cl_ord_id))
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

    /// Exports an [`OrderSnapshot`] suitable for [`ClientInput::AdoptOrder`] in a fresh registry.
    ///
    /// # Causal Handover Contract (`obs_boundary`)
    /// The exported `obs_boundary` is `Some(b)` **only** when the snapshot certifies that every
    /// execution in `b.epoch()` up through `b.seq()` is already reflected in `cum_qty` (either
    /// from an authoritative bounded cutover or from contiguous `seq == prev + 1` executions
    /// applied on top of that cutover). Whenever an order has no cutover, a boundaryless anchor,
    /// a sequence gap, an incomparable-epoch execution, an unbounded execution, or
    /// non-authoritative cumulative progress since the last bounded anchor, `obs_boundary` is
    /// exported as `None`. Adopting a snapshot with `obs_boundary: None` installs an unbounded
    /// anchor, requiring either `freshness_proven: true` on subsequent fills or a fresh
    /// authoritative bounded broker snapshot to re-establish causal ordering without
    /// double-counting or hiding missing facts.
    ///
    /// # Cumulative Baseline Handover (`resets_cum_baseline`)
    /// Under C ABI `1.0` and Replay Schema `v4`, [`OrderSnapshot`] carries lifetime total
    /// `cum_qty` and does not include a separate `cum_baseline` field. `export_order` writes
    /// total cumulative executed quantity into `snapshot.cum_qty`, and [`ClientInput::AdoptOrder`]
    /// initializes the adopting registry with `cum_baseline = 0`. If the venue previously reset
    /// its per-order `CumQty` counter on a replace (`OnReplaced { resets_cum_baseline: true }`)
    /// after pre-reset cumulative quantity `B`, the venue will continue reporting post-replace
    /// quantities `C_venue` while the adopting registry expects lifetime totals `B + C_venue`.
    /// When handing over such an order, the host must either:
    /// 1. normalize subsequent broker-reported `reported_cum` / `OrderSnapshot.cum_qty` values
    ///    by adding `B` before feeding them to the adopting registry, or
    /// 2. adopt the post-replace segment as a fresh order with the venue's post-replace
    ///    `order_qty` and `cum_qty` (excluding pre-reset `B`).
    ///
    /// # Pending Requests and Reconciliation State
    /// Under C ABI `1.0` and Replay Schema `v4`, [`OrderSnapshot`] does not carry in-flight
    /// `pending_cancel` / `pending_replace` request slots or the `needs_reconciliation` flag.
    /// When the exported snapshot is passed to [`ClientInput::AdoptOrder`], the adopting
    /// registry initializes `pending_cancel = None`, `pending_replace = None`, and
    /// `needs_reconciliation = false` (unless the snapshot itself has a zero-leaves
    /// contradiction). Callers performing a registry handover should resolve any pending
    /// requests and clear `needs_reconciliation` (or inspect [`Self::get_order`] and re-query
    /// the broker after adoption) before relying on the adopted copy for purge decisions.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Storage`] (`StaleOrderKey`) if `key` is not live.
    #[inline(never)]
    pub fn export_order(&self, key: OrderKey) -> Result<OrderSnapshot, OrdstateError> {
        let o = self.slab.get(key)?;
        let (eff_cum, _) = o.client_effective_quantities();
        let eff_leaves = o.client_effective_leaves_qty();
        let obs_boundary = if o.unbounded_anchor || o.export_boundary_uncertified {
            None
        } else if let Some(c) = o.cutover {
            match o.last_exec_boundary {
                Some(le) if le.is_comparable(c) && le.seq() > c.seq() => Some(le),
                _ => Some(c),
            }
        } else {
            None
        };
        Ok(OrderSnapshot {
            side: o.side,
            ord_type: o.ord_type,
            tif: o.tif,
            is_triggered: o.is_triggered,
            exec_inst: o.exec_inst,
            ack: o.ack,
            closure: o.closure,
            reported_status: Some(ReportedStatus::new(
                o.project_client_ord_status().to_fix_byte(),
            )),
            order_qty: NonZeroQty::try_new(o.order_qty.get(), o.accepted_qty_scale)?,
            limit_px: match o.limit_px {
                Some(p) => Some(Price::try_new(p.get(), o.accepted_price_scale)?),
                None => None,
            },
            stop_px: match o.stop_px {
                Some(p) => Some(Price::try_new(p.get(), o.accepted_price_scale)?),
                None => None,
            },
            display_qty: match o.display_qty {
                Some(q) => Some(NonZeroQty::try_new(q.get(), o.accepted_qty_scale)?),
                None => None,
            },
            min_qty: match o.min_qty {
                Some(q) => Some(NonZeroQty::try_new(q.get(), o.accepted_qty_scale)?),
                None => None,
            },
            price_spec: o.price_spec,
            expire_at: o.expire_at,
            cum_qty: Qty::try_new(eff_cum.get(), o.acct_qty_scale)?,
            leaves_qty: Some(eff_leaves),
            avg_px: o.avg_px().ok().flatten(),
            obs_boundary,
        })
    }

    /// Applies one [`ClientInput`], writing emitted outputs into `out_buf`.
    ///
    /// # Errors
    /// Returns [`OrdstateError`] on invalid local commands, stale `OrderKey`,
    /// capacity exhaustion on commands, or insufficient `out_buf` length.
    #[inline]
    #[must_use = "ignoring client apply results and outputs is always a bug"]
    pub fn apply(
        &mut self,
        input: ClientInput,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        self.apply_inner(&input, out_buf, self.replay_recording)
    }

    /// Applies one [`ClientInput`] by reference, avoiding copying the full enum across the
    /// call boundary. Respects [`Self::replay_recording`].
    ///
    /// # Errors
    /// Returns [`OrdstateError`] on invalid local commands, stale `OrderKey`,
    /// capacity exhaustion on commands, or insufficient `out_buf` length.
    #[inline]
    #[must_use = "ignoring client apply results and outputs is always a bug"]
    pub fn apply_ref(
        &mut self,
        input: &ClientInput,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        self.apply_inner(input, out_buf, self.replay_recording)
    }

    /// Applies one [`ClientInput`] by reference without encoding a canonical replay record
    /// into `last_record()`. Clears `last_record()` on success.
    ///
    /// # Errors
    /// Returns [`OrdstateError`] on invalid local commands, stale `OrderKey`,
    /// capacity exhaustion on commands, or insufficient `out_buf` length.
    #[inline]
    #[must_use = "ignoring client apply results and outputs is always a bug"]
    pub fn apply_no_record(
        &mut self,
        input: &ClientInput,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        self.apply_inner(input, out_buf, false)
    }

    fn apply_inner(
        &mut self,
        input: &ClientInput,
        out_buf: &mut [Option<ClientOutput>],
        record: bool,
    ) -> Result<ApplyResult, OrdstateError> {
        let res = match *input {
            ClientInput::SendNew {
                cl_ord_id,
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
            } => self.on_send_new(
                cl_ord_id,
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
            ClientInput::SendCancel {
                req_cl_ord_id,
                target,
                ts,
            } => self.on_send_cancel(req_cl_ord_id, target, ts, out_buf),
            ClientInput::SendReplace {
                req_cl_ord_id,
                target,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                ts,
            } => self.on_send_replace(
                req_cl_ord_id,
                target,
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
            ClientInput::SendFailed {
                req_cl_ord_id,
                reason,
                ts,
            } => self.on_send_failed(req_cl_ord_id, reason, ts, out_buf),
            ClientInput::SendAmbiguous { req_cl_ord_id, ts } => {
                self.on_send_ambiguous(req_cl_ord_id, ts, out_buf)
            }
            ClientInput::OrderNotFound {
                target,
                req_cl_ord_id,
                after_completed_send,
                obs_boundary,
                ts,
            } => self.on_order_not_found(
                target,
                req_cl_ord_id,
                after_completed_send,
                obs_boundary,
                ts,
                out_buf,
            ),
            ClientInput::OnAckNew {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                ts,
            } => self.on_ack_new(target, cl_ord_id, venue_order_id, obs_boundary, ts, out_buf),
            ClientInput::OnRejectNew {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                reason,
                venue_code,
                ts,
            } => self.on_reject_new(
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                reason,
                venue_code,
                ts,
                out_buf,
            ),
            ClientInput::OnExecution {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                exec_id,
                last_qty,
                last_px,
                reported_cum,
                reported_leaves,
                reported_avg_px,
                reported_status,
                alias_segment,
                freshness_proven,
                ts,
            } => self.on_execution(
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                exec_id,
                last_qty,
                last_px,
                reported_cum,
                reported_leaves,
                reported_avg_px,
                reported_status,
                alias_segment,
                freshness_proven,
                ts,
                out_buf,
            ),
            ClientInput::OnCanceled {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                reported_cum,
                reported_leaves,
                reported_avg_px,
                ts,
            } => self.on_canceled(
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                reported_cum,
                reported_leaves,
                reported_avg_px,
                ts,
                out_buf,
            ),
            ClientInput::OnReplaced {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                req_cl_ord_id,
                unsolicited,
                new_venue_order_id,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                resets_cum_baseline,
                ts,
            } => self.on_replaced(
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                req_cl_ord_id,
                unsolicited,
                new_venue_order_id,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                resets_cum_baseline,
                ts,
                out_buf,
            ),
            ClientInput::OnExpired {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                reported_cum,
                ts,
            } => self.on_expired(
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                reported_cum,
                ts,
                out_buf,
            ),
            ClientInput::OnCancelReject {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                req_cl_ord_id,
                response_to,
                reason,
                reported_status,
                venue_code,
                ts,
            } => self.on_cancel_reject(
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                req_cl_ord_id,
                response_to,
                reason,
                reported_status,
                venue_code,
                ts,
                out_buf,
            ),
            ClientInput::OnRestated {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                restatement_reason,
                triggered,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                reported_status,
                ts,
            } => self.on_restated(
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                restatement_reason,
                triggered,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                reported_status,
                ts,
                out_buf,
            ),
            ClientInput::OnTradeCancel {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                exec_id,
                exec_ref_id,
                rev_num,
                reported_cum,
                reported_leaves,
                reported_status,
                freshness_proven,
                predecessor_proven,
                ts,
            } => self.on_trade_cancel(
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                exec_id,
                exec_ref_id,
                rev_num,
                reported_cum,
                reported_leaves,
                reported_status,
                freshness_proven,
                predecessor_proven,
                ts,
                out_buf,
            ),
            ClientInput::OnTradeCorrect {
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                exec_id,
                exec_ref_id,
                rev_num,
                new_qty,
                new_px,
                reported_cum,
                reported_leaves,
                reported_status,
                freshness_proven,
                predecessor_proven,
                ts,
            } => self.on_trade_correct(
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                exec_id,
                exec_ref_id,
                rev_num,
                new_qty,
                new_px,
                reported_cum,
                reported_leaves,
                reported_status,
                freshness_proven,
                predecessor_proven,
                ts,
                out_buf,
            ),
            ClientInput::OnOrderSnapshot {
                target,
                cl_ord_id,
                venue_order_id,
                snapshot,
                authoritative,
                cutover_proven,
                resolved_cancel_req_id,
                resolved_replace_req_id,
                ts,
            } => self.on_order_snapshot(
                target,
                cl_ord_id,
                venue_order_id,
                snapshot,
                authoritative,
                cutover_proven,
                resolved_cancel_req_id,
                resolved_replace_req_id,
                ts,
                out_buf,
            ),
            ClientInput::AdoptOrder {
                cl_ord_id,
                venue_order_id,
                instrument_id,
                snapshot,
                user_data,
                ts,
            } => self.on_adopt_order(
                cl_ord_id,
                venue_order_id,
                instrument_id,
                snapshot,
                user_data,
                ts,
                out_buf,
            ),
            ClientInput::ClientTimer {
                key,
                deadline_rev,
                now,
            } => self.on_client_timer(key, deadline_rev, now, out_buf),
            ClientInput::ClientPurge {
                key,
                confirm_discard_history,
                ts,
            } => self.on_client_purge(key, confirm_discard_history, ts, out_buf),
        };

        if res.is_ok() {
            if record {
                if let Ok(len) = encode_client_input(input, &mut self.last_record_buf) {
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

    /// Validates all order-local and registry-level invariants.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if any invariant is violated.
    pub fn check_invariants(&self) -> Result<(), OrdstateError> {
        for (key, order) in self.slab.iter() {
            check_client_order_invariants(order)?;
            if self.aliases.has_active_cl_ord_id(key)
                && self.aliases.resolve_cl_ord_id(&order.active_cl_ord_id) != Some(key)
            {
                return Err(OrdstateError::validation(
                    "active ClOrdId missing from client alias index",
                ));
            }
            if let Some(vid) = order.active_venue_order_id
                && self.aliases.resolve_venue_order_id(&vid) != Some(key)
            {
                return Err(OrdstateError::validation(
                    "active VenueOrderId missing from client alias index",
                ));
            }
            if !order.history_incomplete {
                let expected = self
                    .ledger
                    .sum_order_notional(key.slot_index(), order.acct_price_scale)?;
                if order.notional != expected {
                    return Err(OrdstateError::validation(
                        "client order notional disagrees with active ledger sum",
                    ));
                }
            }
        }
        for (_, key) in self.aliases.iter_cl_ord_ids() {
            if self.slab.get(key).is_err() {
                return Err(OrdstateError::validation(
                    "dangling ClOrdId in client alias index",
                ));
            }
        }
        for (_, key) in self.aliases.iter_venue_order_ids() {
            if self.slab.get(key).is_err() {
                return Err(OrdstateError::validation(
                    "dangling VenueOrderId in client alias index",
                ));
            }
        }
        Ok(())
    }

    fn resolve_target(&self, target: OrderRef) -> Result<Option<OrderKey>, OrdstateError> {
        match target {
            OrderRef::Key(k) => {
                let _ = self.slab.get(k)?;
                Ok(Some(k))
            }
            OrderRef::ClOrdId(id) => Ok(self.aliases.resolve_cl_ord_id(&id)),
            OrderRef::VenueOrderId(id) => Ok(self.aliases.resolve_venue_order_id(&id)),
        }
    }

    fn check_staged_collision(
        &mut self,
        key: OrderKey,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<Option<ApplyResult>, OrdstateError> {
        let Some((colliding_order_key, colliding_id)) =
            self.aliases
                .check_collision(key, cl_ord_id.as_ref(), venue_order_id.as_ref())
        else {
            return Ok(None);
        };

        let mut staged = StagedOutputs::new();
        staged.push(ClientOutput::AliasCollision {
            order_key: key,
            colliding_order_key,
            colliding_id,
        })?;
        staged.push(ClientOutput::ReconciliationRequired {
            order_key: key,
            reason: ReconcileReason::AliasCollision,
        })?;
        staged.push(ClientOutput::QueryOrder {
            order_key: key,
            reason: QueryReason::ReconciliationRequired,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        if let Ok(o) = self.slab.get_mut(key) {
            o.needs_reconciliation = true;
        }

        Ok(Some(ApplyResult {
            key: Some(key),
            outcome: Outcome::Uncertain(UncertainReason::AliasCollision),
            outputs_written: written,
        }))
    }

    fn preflight_alias_ops(
        &self,
        key: OrderKey,
        order: &mut OrderState,
        ops: &[AliasOp],
        staged: &mut StagedOutputs<ClientOutput>,
    ) -> Result<bool, OrdstateError> {
        let cap_hit = self.aliases.would_exceed_capacity(key, ops);
        if cap_hit {
            order.needs_reconciliation = true;
            // Respect the hard `MAX_OUTPUTS_PER_CALL` (8) ABI ceiling: in the worst-case
            // `OnOrderSnapshot` path (7 or 8 outputs already staged), fold the secondary
            // `ReconciliationRequired` (and, at 8/8 where `QueryOrder` is already staged,
            // `AliasCapacityExceeded`) rather than returning an unrecoverable `BufferTooSmall`.
            if staged.remaining() >= 1 {
                staged.push(ClientOutput::AliasCapacityExceeded { order_key: key })?;
            }
            if staged.remaining() >= 1 {
                staged.push(ClientOutput::ReconciliationRequired {
                    order_key: key,
                    reason: ReconcileReason::AliasCapacityExceeded,
                })?;
            }
        }
        Ok(cap_hit)
    }

    fn preflight_fact_aliases(
        &self,
        key: OrderKey,
        order: &mut OrderState,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        staged: &mut StagedOutputs<ClientOutput>,
    ) -> Result<bool, OrdstateError> {
        let mut ops = [AliasOp::RetirePendingCancel; 2];
        let mut len = 0usize;
        if let Some(vid) = venue_order_id {
            if order.active_venue_order_id.is_none() {
                if let Some(slot) = ops.get_mut(len) {
                    *slot = AliasOp::BindVenue(vid);
                    len += 1;
                }
            } else if order.active_venue_order_id != Some(vid)
                && let Some(slot) = ops.get_mut(len)
            {
                *slot = AliasOp::BindExtraVenue(vid);
                len += 1;
            }
        }
        if let Some(cl) = cl_ord_id
            && let Some(slot) = ops.get_mut(len)
        {
            *slot = AliasOp::BindExtraCl(cl);
            len += 1;
        }
        self.preflight_alias_ops(key, order, ops.get(..len).unwrap_or(&[]), staged)
    }

    fn commit_fact_aliases(
        &mut self,
        key: OrderKey,
        order: &mut OrderState,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
    ) -> bool {
        let mut cap_hit = false;
        if let Some(vid) = venue_order_id {
            if order.active_venue_order_id.is_none() {
                match self.aliases.bind_venue_order_id(key, vid) {
                    Ok(()) => order.active_venue_order_id = Some(vid),
                    Err(StorageError::CapacityExceeded { .. }) => cap_hit = true,
                    Err(_) => {}
                }
            } else if order.active_venue_order_id != Some(vid)
                && matches!(
                    self.aliases.bind_extra_venue_order_id(key, vid),
                    Err(StorageError::CapacityExceeded { .. })
                )
            {
                cap_hit = true;
            }
        }
        if let Some(cl) = cl_ord_id
            && matches!(
                self.aliases.bind_extra_cl_ord_id(key, cl),
                Err(StorageError::CapacityExceeded { .. })
            )
        {
            cap_hit = true;
        }
        cap_hit
    }

    #[allow(clippy::too_many_arguments)]
    fn on_send_new(
        &mut self,
        cl_ord_id: ClOrdId,
        instrument_id: InstrumentId,
        side: Side,
        ord_type: OrdType,
        tif: TimeInForce,
        exec_inst: ExecInstFlags,
        term_price_scale: u8,
        term_qty_scale: u8,
        qty: NonZeroQty,
        limit_px: Option<Price>,
        stop_px: Option<Price>,
        display_qty: Option<NonZeroQty>,
        min_qty: Option<NonZeroQty>,
        price_spec: PriceSpec,
        expire_at: Option<Timestamp>,
        user_data: UserData,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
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
            false,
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

        let cl_hash = self.aliases.hash_cl_ord_id(&cl_ord_id);
        if self
            .aliases
            .resolve_cl_ord_id_hashed(&cl_ord_id, cl_hash)
            .is_some()
        {
            return Err(StorageError::DuplicateClOrdId.into());
        }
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

        let (req_outputs, req_arena) = if self.suppress_side_effects {
            (0usize, 0usize)
        } else {
            (
                if expire_at.is_some() { 2 } else { 1 },
                cl_ord_id.len()
                    + instrument_id.len()
                    + crate::client::outputs::CLIENT_EVENT_TERMS_ARENA_BYTES,
            )
        };
        if out_buf.len() < req_outputs || req_arena > self.arena_cap_limit {
            return Err(StorageError::BufferTooSmall {
                outputs_required: req_outputs,
                arena_required: req_arena,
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

        let event_terms = order.to_event_terms();
        let key = self.slab.alloc(order)?;
        self.aliases
            .bind_initial_cl_ord_id_hashed(key, cl_ord_id, cl_hash)?;

        let mut staged = StagedOutputs::new();
        staged.push(ClientOutput::SendNewOrder {
            order_key: key,
            cl_ord_id,
            instrument_id,
            side,
            ord_type,
            tif,
            term_price_scale,
            term_qty_scale,
            qty: qty.as_qty(),
            limit_px,
            stop_px,
            expire_at,
            event_terms,
        })?;
        if let Some(exp) = expire_at {
            staged.push(ClientOutput::ScheduleTimer {
                order_key: key,
                deadline_rev: DeadlineRev::INITIAL,
                expire_at: exp,
            })?;
        }
        let written = self.flush_outputs(&staged, out_buf)?;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_send_cancel(
        &mut self,
        req_cl_ord_id: ClOrdId,
        target: OrderRef,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        let order = *self.slab.get(key)?;

        if self.aliases.resolve_cl_ord_id(&req_cl_ord_id).is_some() {
            return Err(StorageError::DuplicateClOrdId.into());
        }
        if order.pending_cancel.is_some() {
            return Err(TransitionError::AlreadyPending.into());
        }
        if order.closure.is_closed() {
            let local_reconcile = order.closure_source == Some(ClosureSource::LocalInference)
                && order.needs_reconciliation;
            if !local_reconcile {
                return Err(TransitionError::OrderClosed.into());
            }
        } else {
            let (cum, leaves) = order.client_effective_quantities();
            if leaves.get() == 0 && cum.get() > 0 && !order.needs_reconciliation {
                return Err(TransitionError::AlreadyFilled.into());
            }
        }
        if !self.aliases.has_cl_capacity(1) {
            return Err(StorageError::CapacityExceeded {
                resource: "cl_ord_id_index",
            }
            .into());
        }

        let mut staged = StagedOutputs::new();
        staged.push(ClientOutput::SendCancelRequest {
            order_key: key,
            req_cl_ord_id,
            orig_cl_ord_id: order.active_cl_ord_id,
            venue_order_id: order.active_venue_order_id,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        self.aliases.pin_pending_cancel(key, req_cl_ord_id)?;
        self.slab.get_mut(key)?.pending_cancel = Some(PendingCancel { req_cl_ord_id });

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_send_replace(
        &mut self,
        req_cl_ord_id: ClOrdId,
        target: OrderRef,
        new_qty: NonZeroQty,
        new_limit_px: FieldUpdate<Price>,
        new_stop_px: FieldUpdate<Price>,
        new_expire_at: FieldUpdate<Timestamp>,
        new_display_qty: FieldUpdate<NonZeroQty>,
        new_min_qty: FieldUpdate<NonZeroQty>,
        new_price_spec: FieldUpdate<PriceSpec>,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        let order = *self.slab.get(key)?;

        if order.needs_reconciliation {
            return Err(TransitionError::ReconciliationPending.into());
        }
        if order.closure.is_closed() {
            return Err(TransitionError::OrderClosed.into());
        }
        if order.pending_replace.is_some() || order.pending_cancel.is_some() {
            return Err(TransitionError::AlreadyPending.into());
        }
        if order.ack == AckState::Unacknowledged {
            return Err(OrdstateError::invalid_transition(
                "cannot replace unacknowledged order",
            ));
        }
        let (cum, leaves) = order.client_effective_quantities();
        if leaves.get() == 0 && cum.get() > 0 {
            return Err(TransitionError::AlreadyFilled.into());
        }

        // Engine owns stop_px on trailing orders.
        if order.ord_type.is_trailing() && !new_stop_px.is_keep() {
            return Err(OrdstateError::validation(
                "trailing order stop_px is engine-owned and must be Keep on replace",
            ));
        }

        let raw_qty = new_qty.rescale_to_command_scale(order.term_qty_scale)?;
        let raw_limit_upd = match new_limit_px {
            FieldUpdate::Keep => FieldUpdate::Keep,
            FieldUpdate::Clear => FieldUpdate::Clear,
            FieldUpdate::Set(p) => {
                FieldUpdate::Set(p.rescale_to_command_scale(order.term_price_scale)?)
            }
        };
        let raw_stop_upd = match new_stop_px {
            FieldUpdate::Keep => FieldUpdate::Keep,
            FieldUpdate::Clear => FieldUpdate::Clear,
            FieldUpdate::Set(p) => {
                FieldUpdate::Set(p.rescale_to_command_scale(order.term_price_scale)?)
            }
        };
        let raw_disp_upd = match new_display_qty {
            FieldUpdate::Keep => FieldUpdate::Keep,
            FieldUpdate::Clear => FieldUpdate::Clear,
            FieldUpdate::Set(q) => {
                FieldUpdate::Set(q.rescale_to_command_scale(order.term_qty_scale)?)
            }
        };
        let raw_min_upd = match new_min_qty {
            FieldUpdate::Keep => FieldUpdate::Keep,
            FieldUpdate::Clear => FieldUpdate::Clear,
            FieldUpdate::Set(q) => {
                FieldUpdate::Set(q.rescale_to_command_scale(order.term_qty_scale)?)
            }
        };

        // Validate resolved terms against current live state.
        let res_limit = raw_limit_upd.apply_to(order.limit_px);
        let res_stop = raw_stop_upd.apply_to(order.stop_px);
        let res_expire = new_expire_at.apply_to(order.expire_at);
        let res_display = raw_disp_upd.apply_to(order.display_qty);
        let res_min = raw_min_upd.apply_to(order.min_qty);
        let res_spec = match new_price_spec {
            FieldUpdate::Keep => order.price_spec,
            FieldUpdate::Set(s) => s,
            FieldUpdate::Clear => PriceSpec::None,
        };
        if order.is_triggered {
            if !raw_stop_upd.is_keep() && res_stop != order.stop_px {
                return Err(OrdstateError::validation(
                    "stop_px cannot be modified after trigger",
                ));
            }
            if order.ord_type.is_trailing() && res_spec != order.price_spec {
                return Err(OrdstateError::validation(
                    "trail price_spec cannot be modified after trigger",
                ));
            }
        }
        validate_order_terms(
            order.ord_type,
            order.tif,
            order.is_triggered,
            order.exec_inst,
            raw_qty,
            res_limit,
            res_stop,
            res_display,
            res_min,
            res_spec,
            res_expire,
            order.term_price_scale,
            false,
        )?;

        if self.aliases.resolve_cl_ord_id(&req_cl_ord_id).is_some() {
            return Err(StorageError::DuplicateClOrdId.into());
        }
        if !self.aliases.has_cl_capacity(1) {
            return Err(StorageError::CapacityExceeded {
                resource: "cl_ord_id_index",
            }
            .into());
        }

        let replace_terms = ReplaceTerms {
            new_qty,
            new_limit_px,
            new_stop_px,
            new_expire_at,
            new_display_qty,
            new_min_qty,
            new_price_spec,
        };
        let mut staged = StagedOutputs::new();
        staged.push(ClientOutput::SendReplaceRequest {
            order_key: key,
            req_cl_ord_id,
            orig_cl_ord_id: order.active_cl_ord_id,
            venue_order_id: order.active_venue_order_id,
            term_price_scale: order.term_price_scale,
            term_qty_scale: order.term_qty_scale,
            new_qty: new_qty.as_qty(),
            replace_terms,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        self.aliases.pin_pending_replace(key, req_cl_ord_id)?;
        self.slab.get_mut(key)?.pending_replace = Some(PendingReplace {
            req_cl_ord_id,
            new_qty: raw_qty,
            new_limit_px: raw_limit_upd,
            new_stop_px: raw_stop_upd,
            new_expire_at,
            new_display_qty: raw_disp_upd,
            new_min_qty: raw_min_upd,
            new_price_spec,
        });

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_send_failed(
        &mut self,
        req_cl_ord_id: ClOrdId,
        _reason: LocalRejectReason,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.aliases.resolve_cl_ord_id(&req_cl_ord_id) else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        let mut next = *self.slab.get(key)?;
        let mut staged = StagedOutputs::new();

        if next.pending_cancel.map(|p| p.req_cl_ord_id) == Some(req_cl_ord_id) {
            next.pending_cancel = None;
            self.aliases.retire_pending_cancel(key);
            *self.slab.get_mut(key)? = next;
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Applied,
                outputs_written: 0,
            });
        }
        if next.pending_replace.map(|p| p.req_cl_ord_id) == Some(req_cl_ord_id) {
            next.pending_replace = None;
            self.aliases.retire_pending_replace(key);
            *self.slab.get_mut(key)? = next;
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Applied,
                outputs_written: 0,
            });
        }
        if next.ack == AckState::Unacknowledged
            && !next.closure.is_closed()
            && next.active_cl_ord_id == req_cl_ord_id
        {
            next.closure = ClosureState::Rejected;
            next.closure_source = Some(ClosureSource::LocalInference);
            if next.expire_at.is_some() {
                staged.push(ClientOutput::CancelTimer {
                    order_key: key,
                    deadline_rev: next.deadline_rev,
                })?;
            }
            staged.push(ClientOutput::OrderClosed {
                order_key: key,
                closure: ClosureState::Rejected,
                closure_source: ClosureSource::LocalInference,
            })?;
            let written = self.flush_outputs(&staged, out_buf)?;
            *self.slab.get_mut(key)? = next;
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Applied,
                outputs_written: written,
            });
        }

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Ignored(IgnoreReason::Stale),
            outputs_written: 0,
        })
    }

    fn on_send_ambiguous(
        &mut self,
        req_cl_ord_id: ClOrdId,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.aliases.resolve_cl_ord_id(&req_cl_ord_id) else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        let order = *self.slab.get(key)?;
        let matches = (order.ack == AckState::Unacknowledged
            && !order.closure.is_closed()
            && order.active_cl_ord_id == req_cl_ord_id)
            || order.pending_cancel.map(|p| p.req_cl_ord_id) == Some(req_cl_ord_id)
            || order.pending_replace.map(|p| p.req_cl_ord_id) == Some(req_cl_ord_id);

        if !matches {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Stale),
                outputs_written: 0,
            });
        }

        let mut staged = StagedOutputs::new();
        staged.push(ClientOutput::ReconciliationRequired {
            order_key: key,
            reason: ReconcileReason::AmbiguousDelivery,
        })?;
        staged.push(ClientOutput::QueryOrder {
            order_key: key,
            reason: QueryReason::AmbiguousDelivery,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        self.slab.get_mut(key)?.needs_reconciliation = true;
        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_order_not_found(
        &mut self,
        target: OrderRef,
        req_cl_ord_id: ClOrdId,
        after_completed_send: bool,
        obs_boundary: Option<ObsBoundary>,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        let mut next = *self.slab.get(key)?;
        if next.closure.is_closed() {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::AlreadyTerminal),
                outputs_written: 0,
            });
        }

        let wm = compare_watermark(next.last_lifecycle_boundary, obs_boundary);
        if next.ack == AckState::Unacknowledged
            && next.cum_executed.get() == 0
            && next.cum_accounted.get() == 0
            && next.active_cl_ord_id == req_cl_ord_id
            && after_completed_send
            && wm != WatermarkOrder::Stale
        {
            next.closure = ClosureState::Rejected;
            next.closure_source = Some(ClosureSource::LocalInference);
            let mut staged = StagedOutputs::new();
            if next.expire_at.is_some() {
                staged.push(ClientOutput::CancelTimer {
                    order_key: key,
                    deadline_rev: next.deadline_rev,
                })?;
            }
            staged.push(ClientOutput::OrderClosed {
                order_key: key,
                closure: ClosureState::Rejected,
                closure_source: ClosureSource::LocalInference,
            })?;
            let written = self.flush_outputs(&staged, out_buf)?;
            *self.slab.get_mut(key)? = next;
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Applied,
                outputs_written: written,
            });
        }

        let mut staged = StagedOutputs::new();
        staged.push(ClientOutput::ReconciliationRequired {
            order_key: key,
            reason: ReconcileReason::AmbiguousOrderNotFound,
        })?;
        staged.push(ClientOutput::QueryOrder {
            order_key: key,
            reason: QueryReason::ReconciliationRequired,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;
        self.slab.get_mut(key)?.needs_reconciliation = true;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Uncertain(UncertainReason::AmbiguousOrderNotFound),
            outputs_written: written,
        })
    }

    fn on_ack_new(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        obs_boundary: Option<ObsBoundary>,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }

        let mut next = *self.slab.get(key)?;
        if is_pre_cutover(next.cutover, obs_boundary) {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::PreCutoverBackfill),
                outputs_written: 0,
            });
        }
        let wm = compare_watermark(next.last_lifecycle_boundary, obs_boundary);
        if wm == WatermarkOrder::Stale {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Stale),
                outputs_written: 0,
            });
        }

        let is_local_closed =
            next.closure.is_closed() && next.closure_source == Some(ClosureSource::LocalInference);
        let needs_ack =
            next.ack == AckState::Unacknowledged && (!next.closure.is_closed() || is_local_closed);
        let new_alias = venue_order_id.is_some() && next.active_venue_order_id.is_none();

        if !needs_ack && !new_alias {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Duplicate),
                outputs_written: 0,
            });
        }

        let mut staged = StagedOutputs::new();
        if is_local_closed {
            next.closure = ClosureState::Open;
            next.closure_source = None;
            staged.push(ClientOutput::LocalClosureReversed { order_key: key })?;
            if let Some(exp) = next.expire_at {
                next.deadline_rev = next.deadline_rev.checked_next()?;
                staged.push(ClientOutput::ScheduleTimer {
                    order_key: key,
                    deadline_rev: next.deadline_rev,
                    expire_at: exp,
                })?;
            }
        }
        if needs_ack {
            next.ack = AckState::Acknowledged;
            staged.push(ClientOutput::OrderAcked {
                order_key: key,
                venue_order_id,
            })?;
        }
        if wm == WatermarkOrder::ApplyFull {
            advance_watermark(&mut next.last_lifecycle_boundary, obs_boundary);
        }
        let preflight_hit =
            self.preflight_fact_aliases(key, &mut next, cl_ord_id, venue_order_id, &mut staged)?;
        let written = self.flush_outputs(&staged, out_buf)?;
        let commit_hit = self.commit_fact_aliases(key, &mut next, cl_ord_id, venue_order_id);
        debug_assert_eq!(preflight_hit, commit_hit);
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_reject_new(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        obs_boundary: Option<ObsBoundary>,
        _reason: OrdRejReason,
        _venue_code: i32,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }
        let mut next = *self.slab.get(key)?;
        if is_pre_cutover(next.cutover, obs_boundary) {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::PreCutoverBackfill),
                outputs_written: 0,
            });
        }
        let wm = compare_watermark(next.last_lifecycle_boundary, obs_boundary);
        if wm == WatermarkOrder::Stale {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Stale),
                outputs_written: 0,
            });
        }
        if next.closure == ClosureState::Rejected
            && next.closure_source == Some(ClosureSource::VenueFact)
        {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Duplicate),
                outputs_written: 0,
            });
        }

        let mut staged = StagedOutputs::new();
        let abnormal = next.ack == AckState::Acknowledged
            || (next.closure.is_closed() && next.closure_source == Some(ClosureSource::VenueFact));
        if abnormal {
            next.needs_reconciliation = true;
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::PostAckReject,
            })?;
        }
        let had_pc = next.pending_cancel.take().is_some();
        let had_pr = next.pending_replace.take().is_some();
        let was_open = !next.closure.is_closed();
        next.closure = ClosureState::Rejected;
        next.closure_source = Some(ClosureSource::VenueFact);
        if was_open && next.expire_at.is_some() {
            staged.push(ClientOutput::CancelTimer {
                order_key: key,
                deadline_rev: next.deadline_rev,
            })?;
        }
        staged.push(ClientOutput::OrderClosed {
            order_key: key,
            closure: ClosureState::Rejected,
            closure_source: ClosureSource::VenueFact,
        })?;
        if wm == WatermarkOrder::ApplyFull {
            advance_watermark(&mut next.last_lifecycle_boundary, obs_boundary);
        }
        let written = self.flush_outputs(&staged, out_buf)?;

        if had_pc {
            self.aliases.retire_pending_cancel(key);
        }
        if had_pr {
            self.aliases.retire_pending_replace(key);
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_execution(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        obs_boundary: Option<ObsBoundary>,
        exec_id: ExecId,
        last_qty: NonZeroQty,
        last_px: Price,
        reported_cum: Option<Qty>,
        reported_leaves: Option<Qty>,
        reported_avg_px: Option<Price>,
        reported_status: Option<ReportedStatus>,
        _alias_segment: Option<ExtId>,
        freshness_proven: bool,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }

        // 1. Seen-ID fingerprint check (reuse hash across lookup and allocation).
        let exec_hash = self.ledger.hash_seen_key(key, exec_id);
        if let Some((_, seen)) = self.ledger.lookup_seen_hashed(key, exec_id, exec_hash) {
            if seen.matches_fingerprint(
                ReportKind::Execution,
                None,
                RawQty(last_qty.mantissa()),
                last_qty.scale(),
                RawPrice(last_px.mantissa()),
                last_px.scale(),
            ) {
                return Ok(ApplyResult {
                    key: Some(key),
                    outcome: Outcome::Ignored(IgnoreReason::Duplicate),
                    outputs_written: 0,
                });
            }
            return self.emit_uncertain(
                key,
                UncertainReason::ConflictingExecId,
                ReconcileReason::ConflictingExecId,
                out_buf,
            );
        }

        let order = self.slab.get(key)?;

        // 2. Pre-cutover check (zero mutation).
        if is_pre_cutover(order.cutover, obs_boundary) {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::PreCutoverBackfill),
                outputs_written: 0,
            });
        }

        // 3. Shared freshness barrier.
        if !check_freshness_barrier(order, obs_boundary, freshness_proven) {
            return self.emit_uncertain(
                key,
                UncertainReason::EvictedLedgerUnproven,
                ReconcileReason::EvictedLedgerUnproven,
                out_buf,
            );
        }

        // 4. All-or-nothing checked accounting scale widening.
        //    Fast path: when no scale widening is required (the common case), compute the scalar
        //    deltas directly from `&OrderState` without cloning the 832-byte struct into a trial
        //    candidate.
        let wm = compare_watermark(order.last_lifecycle_boundary, obs_boundary);
        let terms_wm = compare_watermark(order.last_terms_boundary, obs_boundary);
        let rc_eligible = reported_cum.filter(|&rc| {
            wm == WatermarkOrder::ApplyFull
                || (wm == WatermarkOrder::ForwardOnly
                    && cmp_with_baseline(
                        order.cum_baseline,
                        rc,
                        order.cum_reported,
                        order.acct_qty_scale,
                    ) == Ordering::Greater)
        });
        let rl_eligible = reported_leaves
            .filter(|_| wm == WatermarkOrder::ApplyFull && terms_wm == WatermarkOrder::ApplyFull);

        let acct_q_scale = order.acct_qty_scale;
        let acct_p_scale = order.acct_price_scale;
        let (prev_eff_cum, _) = order.client_effective_quantities();
        let mut preferred_q_scale = preferred_acct_qty_scale(acct_q_scale, last_qty.as_qty());
        if let Some(rc) = rc_eligible {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rc);
        }
        if let Some(rl) = rl_eligible {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rl);
        }
        let target_p_scale = acct_p_scale.max(last_px.scale());
        let p_delta = target_p_scale - acct_p_scale;

        let (mut next, q_delta, raw_qty, raw_px, rescaled_rc, rescaled_rl) =
            if preferred_q_scale == acct_q_scale && p_delta == 0 {
                #[allow(clippy::type_complexity)]
                let fast_res: Result<
                    (
                        RawQty,
                        RawPrice,
                        RawQty,
                        RawQty,
                        RawNotional,
                        Option<RawQty>,
                        Option<RawQty>,
                    ),
                    MathError,
                > = (|| {
                    let rq = if last_qty.scale() == acct_q_scale {
                        RawQty(last_qty.mantissa())
                    } else {
                        last_qty.as_qty().rescale_exact(acct_q_scale)?
                    };
                    let rp = RawPrice(last_px.mantissa());
                    let px_delta = acct_p_scale.saturating_sub(last_px.scale());
                    let new_exec = order.cum_executed.checked_add(rq)?;
                    let new_acct = order.cum_accounted.checked_add(rq)?;
                    let term = rq.checked_mul_price(rp)?.checked_widen(px_delta)?;
                    let new_notional = order.notional.checked_add(term)?;
                    let rescaled_rc = match rc_eligible {
                        Some(rc) => {
                            let rc_raw = if rc.scale() == acct_q_scale {
                                RawQty(rc.mantissa())
                            } else {
                                rc.rescale_exact(acct_q_scale)?
                            };
                            Some(order.cum_baseline.checked_add(rc_raw)?)
                        }
                        None => None,
                    };
                    let rescaled_rl = match rl_eligible {
                        Some(rl) => Some(if rl.scale() == acct_q_scale {
                            RawQty(rl.mantissa())
                        } else {
                            rl.rescale_exact(acct_q_scale)?
                        }),
                        None => None,
                    };
                    Ok((
                        rq,
                        rp,
                        new_exec,
                        new_acct,
                        new_notional,
                        rescaled_rc,
                        rescaled_rl,
                    ))
                })();
                match fast_res {
                    Ok((rq, rp, new_exec, new_acct, new_notional, r_rc, r_rl)) => {
                        let mut next = *order;
                        next.cum_executed = new_exec;
                        next.cum_accounted = new_acct;
                        next.notional = new_notional;
                        (next, 0, rq, rp, r_rc, r_rl)
                    }
                    Err(_) => {
                        let mut staged = StagedOutputs::new();
                        staged.push(ClientOutput::NumericOverflow { order_key: key })?;
                        staged.push(ClientOutput::ReconciliationRequired {
                            order_key: key,
                            reason: ReconcileReason::NumericOverflow,
                        })?;
                        staged.push(ClientOutput::QueryOrder {
                            order_key: key,
                            reason: QueryReason::ReconciliationRequired,
                        })?;
                        let written = self.flush_outputs(&staged, out_buf)?;
                        self.slab.get_mut(key)?.needs_reconciliation = true;
                        return Ok(ApplyResult {
                            key: Some(key),
                            outcome: Outcome::Applied,
                            outputs_written: written,
                        });
                    }
                }
            } else {
                let mut minimal_q_scale = minimal_acct_qty_scale(acct_q_scale, last_qty.as_qty());
                if let Some(rc) = rc_eligible {
                    minimal_q_scale = minimal_acct_qty_scale(minimal_q_scale, rc);
                }
                if let Some(rl) = rl_eligible {
                    minimal_q_scale = minimal_acct_qty_scale(minimal_q_scale, rl);
                }
                let next_orig = *order;
                #[allow(clippy::type_complexity)]
                let try_widen = |target_q_scale: u8| -> Result<
                    (
                        OrderState,
                        u8,
                        RawQty,
                        RawPrice,
                        Option<RawQty>,
                        Option<RawQty>,
                    ),
                    MathError,
                > {
                    let mut cand = next_orig;
                    let q_delta = target_q_scale - cand.acct_qty_scale;
                    if q_delta > 0 || p_delta > 0 {
                        self.ledger
                            .preflight_widen_order_execs(key.slot_index(), q_delta)?;
                        if q_delta > 0 && target_q_scale > cand.accepted_qty_scale {
                            let _ = cand
                                .order_qty
                                .checked_widen(target_q_scale - cand.accepted_qty_scale)?;
                        }
                        cand.cum_executed = cand.cum_executed.checked_widen(q_delta)?;
                        cand.cum_adjustments =
                            RawQty(cand.cum_adjustments).checked_widen(q_delta)?.get();
                        cand.cum_accounted = cand.cum_accounted.checked_widen(q_delta)?;
                        cand.cum_reported = cand.cum_reported.checked_widen(q_delta)?;
                        cand.cum_baseline = cand.cum_baseline.checked_widen(q_delta)?;
                        if let Some(rl) = cand.reported_leaves {
                            cand.reported_leaves = Some(rl.checked_widen(q_delta)?);
                        }
                        cand.notional = cand.notional.checked_widen(q_delta + p_delta)?;
                        cand.acct_qty_scale = target_q_scale;
                        cand.acct_price_scale = target_p_scale;
                    }
                    let rq = last_qty.as_qty().rescale_exact(cand.acct_qty_scale)?;
                    let rp = RawPrice(last_px.mantissa());
                    let px_delta = cand.acct_price_scale.saturating_sub(last_px.scale());
                    cand.cum_executed = cand.cum_executed.checked_add(rq)?;
                    cand.cum_accounted = cand.cum_accounted.checked_add(rq)?;
                    let term = rq.checked_mul_price(rp)?.checked_widen(px_delta)?;
                    cand.notional = cand.notional.checked_add(term)?;
                    let rescaled_rc = match rc_eligible {
                        Some(rc) => {
                            let rc_raw = rc.rescale_exact(cand.acct_qty_scale)?;
                            Some(cand.cum_baseline.checked_add(rc_raw)?)
                        }
                        None => None,
                    };
                    let rescaled_rl = match rl_eligible {
                        Some(rl) => Some(rl.rescale_exact(cand.acct_qty_scale)?),
                        None => None,
                    };
                    Ok((cand, q_delta, rq, rp, rescaled_rc, rescaled_rl))
                };

                let widened_res = try_widen(preferred_q_scale).or_else(|e| {
                    if minimal_q_scale < preferred_q_scale {
                        try_widen(minimal_q_scale)
                    } else {
                        Err(e)
                    }
                });

                match widened_res {
                    Ok(v) => v,
                    Err(_) => {
                        let mut staged = StagedOutputs::new();
                        staged.push(ClientOutput::NumericOverflow { order_key: key })?;
                        staged.push(ClientOutput::ReconciliationRequired {
                            order_key: key,
                            reason: ReconcileReason::NumericOverflow,
                        })?;
                        staged.push(ClientOutput::QueryOrder {
                            order_key: key,
                            reason: QueryReason::ReconciliationRequired,
                        })?;
                        let written = self.flush_outputs(&staged, out_buf)?;
                        self.slab.get_mut(key)?.needs_reconciliation = true;
                        return Ok(ApplyResult {
                            key: Some(key),
                            outcome: Outcome::Applied,
                            outputs_written: written,
                        });
                    }
                }
            };

        let mut staged = StagedOutputs::new();

        // Implicit ack & LocalInference reversal.
        let is_local_closed =
            next.closure.is_closed() && next.closure_source == Some(ClosureSource::LocalInference);
        if is_local_closed {
            next.closure = ClosureState::Open;
            next.closure_source = None;
            staged.push(ClientOutput::LocalClosureReversed { order_key: key })?;
            if let Some(exp) = next.expire_at {
                next.deadline_rev = next.deadline_rev.checked_next()?;
                staged.push(ClientOutput::ScheduleTimer {
                    order_key: key,
                    deadline_rev: next.deadline_rev,
                    expire_at: exp,
                })?;
            }
        }
        next.ack = AckState::Acknowledged;

        update_export_boundary_on_exec(&mut next, obs_boundary);
        advance_exec_boundary(&mut next, obs_boundary, true);

        // Gated lifecycle observation updates.
        if wm == WatermarkOrder::ApplyFull {
            if let Some(total_rc) = rescaled_rc {
                next.cum_reported = total_rc;
            }
            if terms_wm == WatermarkOrder::ApplyFull {
                let (eff_cum, _) = next.client_effective_quantities();
                let conflicting_zero_leaves = !next.closure.is_closed()
                    && rescaled_rl == Some(RawQty::ZERO)
                    && scaled_cmp_i64(
                        eff_cum.get(),
                        next.acct_qty_scale,
                        next.order_qty.get(),
                        next.accepted_qty_scale,
                    ) == Ordering::Less;
                if conflicting_zero_leaves {
                    next.reported_leaves = None;
                    next.needs_reconciliation = true;
                    staged.push(ClientOutput::QueryOrder {
                        order_key: key,
                        reason: QueryReason::ReconciliationRequired,
                    })?;
                } else {
                    next.reported_leaves = rescaled_rl;
                }
            }
            if next.cum_adjustments != 0 {
                next.reported_avg_px = reported_avg_px;
            }
            advance_watermark(&mut next.last_lifecycle_boundary, obs_boundary);
        } else if wm == WatermarkOrder::ForwardOnly {
            if let Some(total_rc) = rescaled_rc
                && total_rc > next.cum_reported
            {
                next.cum_reported = total_rc;
            }
            if reported_leaves.is_some() || next.reported_leaves.is_some() {
                next.needs_reconciliation = true;
                staged.push(ClientOutput::QueryOrder {
                    order_key: key,
                    reason: QueryReason::ReconciliationRequired,
                })?;
            }
        }

        staged.push(ClientOutput::ExecutionApplied {
            order_key: key,
            exec_id,
            qty: last_qty.as_qty(),
            px: last_px,
        })?;

        if let Some(rs) = reported_status
            && rs.to_ord_status().is_none()
        {
            staged.push(ClientOutput::UnsupportedStatus {
                order_key: key,
                fix_byte: rs.fix_byte(),
            })?;
        }

        if next.cum_reported > next.cum_accounted {
            let missing = next.cum_reported.checked_sub(next.cum_accounted)?;
            staged.push(ClientOutput::Gap {
                order_key: key,
                missing_qty: Qty::try_new(missing.get(), next.acct_qty_scale)?,
            })?;
        }

        if scaled_cmp_i64(
            next.cum_accounted.get(),
            next.acct_qty_scale,
            next.order_qty.get(),
            next.accepted_qty_scale,
        ) == Ordering::Greater
        {
            staged.push(ClientOutput::Overfill {
                order_key: key,
                cum_qty: Qty::try_new(next.cum_accounted.get(), next.acct_qty_scale)?,
                order_qty: Qty::try_new(next.order_qty.get(), next.accepted_qty_scale)?,
            })?;
        }

        if next.closure.is_closed() && next.closure_source == Some(ClosureSource::VenueFact) {
            staged.push(ClientOutput::LateFillAfterClose {
                order_key: key,
                exec_id,
            })?;
            if self.ledger.will_latch_history_incomplete_on_exec(key) {
                next.history_incomplete = true;
            }
            let (new_eff_cum, _) = next.client_effective_quantities();
            if scaled_cmp_i64(
                prev_eff_cum.get(),
                acct_q_scale,
                new_eff_cum.get(),
                next.acct_qty_scale,
            ) != Ordering::Equal
            {
                maybe_push_aon_partial_closure(key, &next, &mut staged)?;
            }
        }

        let preflight_hit =
            self.preflight_fact_aliases(key, &mut next, cl_ord_id, venue_order_id, &mut staged)?;
        let written = self.flush_outputs(&staged, out_buf)?;
        let commit_hit = self.commit_fact_aliases(key, &mut next, cl_ord_id, venue_order_id);
        debug_assert_eq!(preflight_hit, commit_hit);

        // Commit widening & ledger allocation (non-preflight fallback on client).
        if q_delta > 0 {
            self.ledger
                .commit_widen_order_execs(key.slot_index(), q_delta);
        }
        match self.ledger.alloc_seen_report_hashed(
            SeenReportEntry {
                order_key: key,
                exec_id,
                kind: ReportKind::Execution,
                ref_exec_id: None,
                qty: RawQty(last_qty.mantissa()),
                qty_scale: last_qty.scale(),
                px: RawPrice(last_px.mantissa()),
                px_scale: last_px.scale(),
                pinned_refs: 0,
            },
            true,
            exec_hash,
        ) {
            Ok(sr) => {
                if let Some(ev_key) = sr.evicted_order {
                    if ev_key == key {
                        next.history_incomplete = true;
                    } else if let Ok(ev_o) = self.slab.get_mut(ev_key) {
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
                        px_scale: last_px.scale(),
                        rev_count: 0,
                        last_rev_num: None,
                        pre_anchor_untrusted: false,
                        busted: false,
                    },
                    true,
                ) {
                    Ok(er) => {
                        if er.evicted_self {
                            next.history_incomplete = true;
                        }
                        // Attribute a fill arriving after `OnReplaced { resets_cum_baseline: true }`
                        // to the pre-reset cumulative baseline when it is NOT provably post-reset
                        // relative to the dedicated `cum_baseline_reset_boundary` (independent of
                        // later non-reset restatements/replaces), still fits within the pre-reset
                        // baseline deficit, and does not report a post-reset cumulative total above
                        // the baseline (#155, #158, #161).
                        // Without comparable observation boundaries, boundaryless late pre-reset
                        // fills and post-reset fills without `reported_cum` are indistinguishable;
                        // we keep the `#155` default so boundaryless late pre-reset busts do not
                        // leave a permanent un-clearable `Gap`.
                        let provably_post_reset = matches!(
                            (next.cum_baseline_reset_boundary, obs_boundary),
                            (Some(rb), Some(ob))
                                if matches!(
                                    ob.cmp_in_epoch(rb),
                                    Some(Ordering::Greater | Ordering::Equal)
                                )
                        );
                        if !provably_post_reset
                            && next.cum_baseline.get() > 0
                            && next.cum_accounted <= next.cum_baseline
                            && rescaled_rc.is_none_or(|rc| rc <= next.cum_baseline)
                        {
                            let provably_pre_reset = matches!(
                                (next.cum_baseline_reset_boundary, obs_boundary),
                                (Some(rb), Some(ob)) if ob.cmp_in_epoch(rb) == Some(Ordering::Less)
                            );
                            if provably_pre_reset {
                                self.ledger.mark_exec_in_baseline(er.slot);
                            } else {
                                self.ledger.mark_exec_in_baseline_ambiguous(er.slot);
                            }
                        }
                    }
                    Err(_) => {
                        next.history_incomplete = true;
                    }
                }
            }
            Err(_) => {
                // Fingerprint pool full (all pinned): omit both and latch history_incomplete.
                next.history_incomplete = true;
            }
        }

        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_canceled(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        obs_boundary: Option<ObsBoundary>,
        reported_cum: Option<Qty>,
        reported_leaves: Option<Qty>,
        reported_avg_px: Option<Price>,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }
        let next = *self.slab.get(key)?;
        if is_pre_cutover(next.cutover, obs_boundary) {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::PreCutoverBackfill),
                outputs_written: 0,
            });
        }
        let wm = compare_watermark(next.last_lifecycle_boundary, obs_boundary);
        if wm == WatermarkOrder::Stale {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Stale),
                outputs_written: 0,
            });
        }

        let rc_eligible = reported_cum.filter(|&rc| {
            cmp_with_baseline(
                next.cum_baseline,
                rc,
                next.cum_reported,
                next.acct_qty_scale,
            ) == Ordering::Greater
        });

        if next.closure == ClosureState::Canceled
            && next.closure_source == Some(ClosureSource::VenueFact)
            && rc_eligible.is_none()
        {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Duplicate),
                outputs_written: 0,
            });
        }

        let orig_acct_scale = next.acct_qty_scale;
        let (prev_eff_cum, _) = next.client_effective_quantities();
        let was_closed_venue =
            next.closure.is_closed() && next.closure_source == Some(ClosureSource::VenueFact);

        let rl_eligible = reported_leaves.filter(|_| wm == WatermarkOrder::ApplyFull);
        let mut preferred_q_scale = next.acct_qty_scale;
        if let Some(rc) = rc_eligible {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rc);
        }
        if let Some(rl) = rl_eligible {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rl);
        }
        let (mut next, q_delta, rescaled_rc, rescaled_rl, reported_overflow) = if preferred_q_scale
            == next.acct_qty_scale
        {
            let fast_res: Result<(Option<RawQty>, Option<RawQty>), MathError> = (|| {
                let rescaled_rc = match rc_eligible {
                    Some(rc) => {
                        let rc_raw = if rc.scale() == next.acct_qty_scale {
                            RawQty(rc.mantissa())
                        } else {
                            rc.rescale_exact(next.acct_qty_scale)?
                        };
                        Some(next.cum_baseline.checked_add(rc_raw)?)
                    }
                    None => None,
                };
                let rescaled_rl = match rl_eligible {
                    Some(rl) => Some(if rl.scale() == next.acct_qty_scale {
                        RawQty(rl.mantissa())
                    } else {
                        rl.rescale_exact(next.acct_qty_scale)?
                    }),
                    None => None,
                };
                Ok((rescaled_rc, rescaled_rl))
            })();
            match fast_res {
                Ok((rc, rl)) => (next, 0, rc, rl, false),
                Err(_) => (next, 0, None, None, true),
            }
        } else {
            let mut minimal_q_scale = next.acct_qty_scale;
            if let Some(rc) = rc_eligible {
                minimal_q_scale = minimal_acct_qty_scale(minimal_q_scale, rc);
            }
            if let Some(rl) = rl_eligible {
                minimal_q_scale = minimal_acct_qty_scale(minimal_q_scale, rl);
            }
            let try_widen = |target_q_scale: u8| -> Result<
                (OrderState, u8, Option<RawQty>, Option<RawQty>),
                MathError,
            > {
                let mut cand = next;
                let q_delta = target_q_scale - cand.acct_qty_scale;
                if q_delta > 0 {
                    self.ledger
                        .preflight_widen_order_execs(key.slot_index(), q_delta)?;
                    if target_q_scale > cand.accepted_qty_scale {
                        let _ = cand
                            .order_qty
                            .checked_widen(target_q_scale - cand.accepted_qty_scale)?;
                    }
                    cand.cum_executed = cand.cum_executed.checked_widen(q_delta)?;
                    cand.cum_adjustments =
                        RawQty(cand.cum_adjustments).checked_widen(q_delta)?.get();
                    cand.cum_accounted = cand.cum_accounted.checked_widen(q_delta)?;
                    cand.cum_reported = cand.cum_reported.checked_widen(q_delta)?;
                    cand.cum_baseline = cand.cum_baseline.checked_widen(q_delta)?;
                    if let Some(rl) = cand.reported_leaves {
                        cand.reported_leaves = Some(rl.checked_widen(q_delta)?);
                    }
                    cand.notional = cand.notional.checked_widen(q_delta)?;
                    cand.acct_qty_scale = target_q_scale;
                }
                let rescaled_rc = match rc_eligible {
                    Some(rc) => {
                        let rc_raw = rc.rescale_exact(cand.acct_qty_scale)?;
                        Some(cand.cum_baseline.checked_add(rc_raw)?)
                    }
                    None => None,
                };
                let rescaled_rl = match rl_eligible {
                    Some(rl) => Some(rl.rescale_exact(cand.acct_qty_scale)?),
                    None => None,
                };
                Ok((cand, q_delta, rescaled_rc, rescaled_rl))
            };
            let widened_res = try_widen(preferred_q_scale).or_else(|e| {
                if minimal_q_scale < preferred_q_scale {
                    try_widen(minimal_q_scale)
                } else {
                    Err(e)
                }
            });
            match widened_res {
                Ok((cand, qd, rc, rl)) => (cand, qd, rc, rl, false),
                Err(_) => (next, 0, None, None, true),
            }
        };
        if let Some(total_rc) = rescaled_rc {
            next.cum_reported = total_rc;
        }

        let mut staged = StagedOutputs::new();
        let was_open = !next.closure.is_closed();
        let had_pc = next.pending_cancel.take().is_some();
        let had_pr = next.pending_replace.take().is_some();

        if was_open || next.closure_source == Some(ClosureSource::LocalInference) {
            next.closure = ClosureState::Canceled;
            next.closure_source = Some(ClosureSource::VenueFact);
            if was_open && next.expire_at.is_some() {
                staged.push(ClientOutput::CancelTimer {
                    order_key: key,
                    deadline_rev: next.deadline_rev,
                })?;
            }
            staged.push(ClientOutput::OrderClosed {
                order_key: key,
                closure: ClosureState::Canceled,
                closure_source: ClosureSource::VenueFact,
            })?;
        } else if next.closure != ClosureState::Canceled {
            next.needs_reconciliation = true;
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::UnexpectedFactOnClosed,
            })?;
        }

        if reported_overflow {
            next.needs_reconciliation = true;
            staged.push(ClientOutput::NumericOverflow { order_key: key })?;
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::NumericOverflow,
            })?;
            staged.push(ClientOutput::QueryOrder {
                order_key: key,
                reason: QueryReason::ReconciliationRequired,
            })?;
        }

        if wm == WatermarkOrder::ApplyFull {
            if let Some(rl_raw) = rescaled_rl {
                next.reported_leaves = Some(rl_raw);
            }
            if reported_avg_px.is_some() {
                next.reported_avg_px = reported_avg_px;
            }
            advance_watermark(&mut next.last_lifecycle_boundary, obs_boundary);
        }

        if next.cum_reported > next.cum_accounted {
            let missing = next.cum_reported.checked_sub(next.cum_accounted)?;
            staged.push(ClientOutput::Gap {
                order_key: key,
                missing_qty: Qty::try_new(missing.get(), next.acct_qty_scale)?,
            })?;
        }
        let closed_now = next.closure.is_closed() && !was_closed_venue;
        let (new_eff_cum, _) = next.client_effective_quantities();
        let eff_cum_changed = scaled_cmp_i64(
            prev_eff_cum.get(),
            orig_acct_scale,
            new_eff_cum.get(),
            next.acct_qty_scale,
        ) != Ordering::Equal;
        if closed_now || eff_cum_changed {
            maybe_push_aon_partial_closure(key, &next, &mut staged)?;
        }

        let preflight_hit =
            self.preflight_fact_aliases(key, &mut next, cl_ord_id, venue_order_id, &mut staged)?;
        let written = self.flush_outputs(&staged, out_buf)?;
        let commit_hit = self.commit_fact_aliases(key, &mut next, cl_ord_id, venue_order_id);
        debug_assert_eq!(preflight_hit, commit_hit);

        if q_delta > 0 {
            self.ledger
                .commit_widen_order_execs(key.slot_index(), q_delta);
        }

        if had_pc {
            self.aliases.retire_pending_cancel(key);
        }
        if had_pr {
            self.aliases.retire_pending_replace(key);
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_replaced(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        obs_boundary: Option<ObsBoundary>,
        req_cl_ord_id: Option<ClOrdId>,
        unsolicited: bool,
        new_venue_order_id: Option<VenueOrderId>,
        new_qty: NonZeroQty,
        new_limit_px: FieldUpdate<Price>,
        new_stop_px: FieldUpdate<Price>,
        new_expire_at: FieldUpdate<Timestamp>,
        new_display_qty: FieldUpdate<NonZeroQty>,
        new_min_qty: FieldUpdate<NonZeroQty>,
        new_price_spec: FieldUpdate<PriceSpec>,
        resets_cum_baseline: bool,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(
            key,
            cl_ord_id,
            new_venue_order_id.or(venue_order_id),
            out_buf,
        )? {
            return Ok(res);
        }

        let mut next = *self.slab.get(key)?;
        if next.closure.is_closed() && next.closure_source == Some(ClosureSource::VenueFact) {
            let mut staged = StagedOutputs::new();
            next.needs_reconciliation = true;
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::UnexpectedFactOnClosed,
            })?;
            let written = self.flush_outputs(&staged, out_buf)?;
            *self.slab.get_mut(key)? = next;
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Applied,
                outputs_written: written,
            });
        }

        let matched_pending = req_cl_ord_id.is_some()
            && next.pending_replace.map(|p| p.req_cl_ord_id) == req_cl_ord_id;

        if !matched_pending {
            if let Some(req) = req_cl_ord_id {
                if !unsolicited {
                    if self.aliases.resolve_cl_ord_id(&req) == Some(key) {
                        return Ok(ApplyResult {
                            key: Some(key),
                            outcome: Outcome::Ignored(IgnoreReason::Duplicate),
                            outputs_written: 0,
                        });
                    }
                    return self.emit_uncertain(
                        key,
                        UncertainReason::UnknownReplaceRequest,
                        ReconcileReason::UnknownReplaceRequest,
                        out_buf,
                    );
                }
            } else if !unsolicited {
                return self.emit_uncertain(
                    key,
                    UncertainReason::UnknownReplaceRequest,
                    ReconcileReason::UnknownReplaceRequest,
                    out_buf,
                );
            }
        }

        let terms_wm = compare_watermark(next.last_terms_boundary, obs_boundary);
        if !matched_pending && terms_wm == WatermarkOrder::Stale {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Stale),
                outputs_written: 0,
            });
        }

        let mut staged = StagedOutputs::new();
        let mut reopened_local = false;
        if next.closure.is_closed() && next.closure_source == Some(ClosureSource::LocalInference) {
            next.closure = ClosureState::Open;
            next.closure_source = None;
            reopened_local = true;
            staged.push(ClientOutput::LocalClosureReversed { order_key: key })?;
        }
        next.ack = AckState::Acknowledged;

        // Decoupled pending_replace completion (preserves pending_cancel!).
        if matched_pending {
            next.pending_replace = None;
        }
        let mut rotate_req_cl: Option<ClOrdId> = None;
        let mut retire_pr = false;
        let mut baseline_reset = false;

        // Apply terms & active ClOrdId rotation only if terms watermark permits.
        if terms_wm == WatermarkOrder::ApplyFull {
            let mut new_acc_q = next.accepted_qty_scale.max(new_qty.scale());
            if let FieldUpdate::Set(dq) = new_display_qty {
                new_acc_q = new_acc_q.max(dq.scale());
            }
            if let FieldUpdate::Set(mq) = new_min_qty {
                new_acc_q = new_acc_q.max(mq.scale());
            }
            let mut new_acc_p = next.accepted_price_scale;
            if let FieldUpdate::Set(lp) = new_limit_px {
                new_acc_p = new_acc_p.max(lp.scale());
            }
            if let FieldUpdate::Set(sp) = new_stop_px {
                new_acc_p = new_acc_p.max(sp.scale());
            }
            let q_delta = new_acc_q - next.accepted_qty_scale;
            let p_delta = new_acc_p - next.accepted_price_scale;

            #[allow(clippy::type_complexity)]
            let term_res = (|| -> Result<
                (
                    RawQty,
                    Option<RawPrice>,
                    Option<RawPrice>,
                    Option<RawQty>,
                    Option<RawQty>,
                ),
                MathError,
            > {
                let rq = new_qty.widen_to(new_acc_q)?;
                let rl = match new_limit_px {
                    FieldUpdate::Keep => match next.limit_px {
                        Some(old) => Some(old.checked_widen(p_delta)?),
                        None => None,
                    },
                    FieldUpdate::Set(p) => Some(p.widen_to(new_acc_p)?),
                    FieldUpdate::Clear => None,
                };
                let rs = match new_stop_px {
                    FieldUpdate::Keep => match next.stop_px {
                        Some(old) => Some(old.checked_widen(p_delta)?),
                        None => None,
                    },
                    FieldUpdate::Set(p) => Some(p.widen_to(new_acc_p)?),
                    FieldUpdate::Clear => None,
                };
                let rd = match new_display_qty {
                    FieldUpdate::Keep => match next.display_qty {
                        Some(old) => Some(old.checked_widen(q_delta)?),
                        None => None,
                    },
                    FieldUpdate::Set(q) => Some(q.widen_to(new_acc_q)?),
                    FieldUpdate::Clear => None,
                };
                let rm = match new_min_qty {
                    FieldUpdate::Keep => match next.min_qty {
                        Some(old) => Some(old.checked_widen(q_delta)?),
                        None => None,
                    },
                    FieldUpdate::Set(q) => Some(q.widen_to(new_acc_q)?),
                    FieldUpdate::Clear => None,
                };
                Ok((rq, rl, rs, rd, rm))
            })();

            match term_res {
                Ok((rq, rl, rs, rd, rm)) => {
                    let cleared_required_expire = matches!(new_expire_at, FieldUpdate::Clear)
                        && next.tif.requires_expire_at();
                    let res_expire = if cleared_required_expire {
                        next.expire_at
                    } else {
                        new_expire_at.apply_to(next.expire_at)
                    };
                    let res_spec = match new_price_spec {
                        FieldUpdate::Keep => next.price_spec,
                        FieldUpdate::Set(s) => s,
                        FieldUpdate::Clear => PriceSpec::None,
                    };
                    next.accepted_qty_scale = new_acc_q;
                    next.accepted_price_scale = new_acc_p;
                    next.order_qty = rq;
                    next.reported_leaves = None;
                    next.limit_px = rl;
                    next.stop_px = rs;
                    next.display_qty = rd;
                    next.min_qty = rm;
                    next.price_spec = res_spec;
                    if let Some(req) = req_cl_ord_id {
                        rotate_req_cl = Some(req);
                    }
                    if resets_cum_baseline {
                        next.cum_baseline = next.cum_reported.max(next.cum_accounted);
                        next.cum_baseline_reset_boundary = obs_boundary;
                        baseline_reset = true;
                    }
                    if res_expire != next.expire_at {
                        let old_exp = next.expire_at;
                        let old_rev = next.deadline_rev;
                        next.expire_at = res_expire;
                        next.deadline_rev = old_rev.checked_next()?;
                        if old_exp.is_some() && !reopened_local {
                            staged.push(ClientOutput::CancelTimer {
                                order_key: key,
                                deadline_rev: old_rev,
                            })?;
                        }
                        if let Some(exp) = res_expire {
                            staged.push(ClientOutput::ScheduleTimer {
                                order_key: key,
                                deadline_rev: next.deadline_rev,
                                expire_at: exp,
                            })?;
                        }
                    } else if reopened_local && let Some(exp) = next.expire_at {
                        next.deadline_rev = next.deadline_rev.checked_next()?;
                        staged.push(ClientOutput::ScheduleTimer {
                            order_key: key,
                            deadline_rev: next.deadline_rev,
                            expire_at: exp,
                        })?;
                    }
                    advance_watermark(&mut next.last_terms_boundary, obs_boundary);
                    let conv_l = rl.and_then(|p| Price::try_new(p.get(), new_acc_p).ok());
                    let conv_s = rs.and_then(|p| Price::try_new(p.get(), new_acc_p).ok());
                    staged.push(ClientOutput::TermsConverged {
                        order_key: key,
                        order_qty: Qty::try_new(rq.get(), new_acc_q)?,
                        limit_px: conv_l,
                        stop_px: conv_s,
                        expire_at: res_expire,
                    })?;
                    if cleared_required_expire || !client_terms_match_ord_type(&next) {
                        staged.push(ClientOutput::InvalidTermsForOrdType { order_key: key })?;
                    }
                }
                Err(_) => {
                    if matched_pending {
                        retire_pr = true;
                    }
                    next.needs_reconciliation = true;
                    staged.push(ClientOutput::NumericOverflow { order_key: key })?;
                    staged.push(ClientOutput::ReconciliationRequired {
                        order_key: key,
                        reason: ReconcileReason::NumericOverflow,
                    })?;
                }
            }
        } else if matched_pending {
            retire_pr = true;
            next.needs_reconciliation = true;
            staged.push(ClientOutput::QueryOrder {
                order_key: key,
                reason: QueryReason::ReconciliationRequired,
            })?;
        }

        let mut alias_ops = [AliasOp::RetirePendingCancel; 5];
        let mut alias_ops_len = 0usize;
        if let Some(vid) = new_venue_order_id
            && let Some(slot) = alias_ops.get_mut(alias_ops_len)
        {
            *slot = AliasOp::BindVenue(vid);
            alias_ops_len += 1;
        }
        if let Some(req) = rotate_req_cl
            && let Some(slot) = alias_ops.get_mut(alias_ops_len)
        {
            *slot = AliasOp::RotateActiveCl(req);
            alias_ops_len += 1;
        }
        if retire_pr && let Some(slot) = alias_ops.get_mut(alias_ops_len) {
            *slot = AliasOp::RetirePendingReplace;
            alias_ops_len += 1;
        }
        let effective_active_venue = new_venue_order_id.or(next.active_venue_order_id);
        if let Some(vid) = venue_order_id {
            if effective_active_venue.is_none() {
                if let Some(slot) = alias_ops.get_mut(alias_ops_len) {
                    *slot = AliasOp::BindVenue(vid);
                    alias_ops_len += 1;
                }
            } else if effective_active_venue != Some(vid)
                && let Some(slot) = alias_ops.get_mut(alias_ops_len)
            {
                *slot = AliasOp::BindExtraVenue(vid);
                alias_ops_len += 1;
            }
        }
        if let Some(cl) = cl_ord_id
            && let Some(slot) = alias_ops.get_mut(alias_ops_len)
        {
            *slot = AliasOp::BindExtraCl(cl);
            alias_ops_len += 1;
        }
        let preflight_hit = self.preflight_alias_ops(
            key,
            &mut next,
            alias_ops.get(..alias_ops_len).unwrap_or(&[]),
            &mut staged,
        )?;
        let written = self.flush_outputs(&staged, out_buf)?;
        let mut commit_hit = false;
        if let Some(vid) = new_venue_order_id {
            match self.aliases.bind_venue_order_id(key, vid) {
                Ok(()) => next.active_venue_order_id = Some(vid),
                Err(StorageError::CapacityExceeded { .. }) => commit_hit = true,
                Err(_) => {}
            }
        }
        if let Some(req) = rotate_req_cl {
            match self.aliases.rotate_active_cl_ord_id(key, req) {
                Ok(()) => next.active_cl_ord_id = req,
                Err(StorageError::CapacityExceeded { .. }) => commit_hit = true,
                Err(_) => {}
            }
        }
        if retire_pr {
            self.aliases.retire_pending_replace(key);
        }
        if self.commit_fact_aliases(key, &mut next, cl_ord_id, venue_order_id) {
            commit_hit = true;
        }
        debug_assert_eq!(preflight_hit, commit_hit);
        if baseline_reset {
            self.ledger.mark_order_baseline_reset(key.slot_index());
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_expired(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        obs_boundary: Option<ObsBoundary>,
        reported_cum: Option<Qty>,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }
        let next = *self.slab.get(key)?;
        if is_pre_cutover(next.cutover, obs_boundary) {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::PreCutoverBackfill),
                outputs_written: 0,
            });
        }
        let wm = compare_watermark(next.last_lifecycle_boundary, obs_boundary);
        if wm == WatermarkOrder::Stale {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Stale),
                outputs_written: 0,
            });
        }

        let rc_eligible = reported_cum.filter(|&rc| {
            cmp_with_baseline(
                next.cum_baseline,
                rc,
                next.cum_reported,
                next.acct_qty_scale,
            ) == Ordering::Greater
        });

        if next.closure == ClosureState::Expired
            && next.closure_source == Some(ClosureSource::VenueFact)
            && rc_eligible.is_none()
        {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Duplicate),
                outputs_written: 0,
            });
        }

        let orig_acct_scale = next.acct_qty_scale;
        let (prev_eff_cum, _) = next.client_effective_quantities();
        let was_closed_venue =
            next.closure.is_closed() && next.closure_source == Some(ClosureSource::VenueFact);

        let preferred_q_scale = match rc_eligible {
            Some(rc) => preferred_acct_qty_scale(next.acct_qty_scale, rc),
            None => next.acct_qty_scale,
        };
        let (mut next, q_delta, rescaled_rc, reported_overflow) =
            if preferred_q_scale == next.acct_qty_scale {
                let fast_res: Result<Option<RawQty>, MathError> = match rc_eligible {
                    Some(rc) => {
                        let rc_raw = if rc.scale() == next.acct_qty_scale {
                            Ok(RawQty(rc.mantissa()))
                        } else {
                            rc.rescale_exact(next.acct_qty_scale)
                        };
                        rc_raw.and_then(|r| next.cum_baseline.checked_add(r).map(Some))
                    }
                    None => Ok(None),
                };
                match fast_res {
                    Ok(rc) => (next, 0, rc, false),
                    Err(_) => (next, 0, None, true),
                }
            } else {
                let minimal_q_scale = match rc_eligible {
                    Some(rc) => minimal_acct_qty_scale(next.acct_qty_scale, rc),
                    None => next.acct_qty_scale,
                };
                let try_widen =
                    |target_q_scale: u8| -> Result<(OrderState, u8, Option<RawQty>), MathError> {
                        let mut cand = next;
                        let q_delta = target_q_scale - cand.acct_qty_scale;
                        if q_delta > 0 {
                            self.ledger
                                .preflight_widen_order_execs(key.slot_index(), q_delta)?;
                            if target_q_scale > cand.accepted_qty_scale {
                                let _ = cand
                                    .order_qty
                                    .checked_widen(target_q_scale - cand.accepted_qty_scale)?;
                            }
                            cand.cum_executed = cand.cum_executed.checked_widen(q_delta)?;
                            cand.cum_adjustments =
                                RawQty(cand.cum_adjustments).checked_widen(q_delta)?.get();
                            cand.cum_accounted = cand.cum_accounted.checked_widen(q_delta)?;
                            cand.cum_reported = cand.cum_reported.checked_widen(q_delta)?;
                            cand.cum_baseline = cand.cum_baseline.checked_widen(q_delta)?;
                            if let Some(rl) = cand.reported_leaves {
                                cand.reported_leaves = Some(rl.checked_widen(q_delta)?);
                            }
                            cand.notional = cand.notional.checked_widen(q_delta)?;
                            cand.acct_qty_scale = target_q_scale;
                        }
                        let rescaled_rc = match rc_eligible {
                            Some(rc) => {
                                let rc_raw = rc.rescale_exact(cand.acct_qty_scale)?;
                                Some(cand.cum_baseline.checked_add(rc_raw)?)
                            }
                            None => None,
                        };
                        Ok((cand, q_delta, rescaled_rc))
                    };
                let widened_res = try_widen(preferred_q_scale).or_else(|e| {
                    if minimal_q_scale < preferred_q_scale {
                        try_widen(minimal_q_scale)
                    } else {
                        Err(e)
                    }
                });
                match widened_res {
                    Ok((cand, qd, rc)) => (cand, qd, rc, false),
                    Err(_) => (next, 0, None, true),
                }
            };
        if let Some(total_rc) = rescaled_rc {
            next.cum_reported = total_rc;
        }

        let mut staged = StagedOutputs::new();
        let was_open = !next.closure.is_closed();
        let had_pc = next.pending_cancel.take().is_some();
        let had_pr = next.pending_replace.take().is_some();

        if was_open || next.closure_source == Some(ClosureSource::LocalInference) {
            next.closure = ClosureState::Expired;
            next.closure_source = Some(ClosureSource::VenueFact);
            if was_open && next.expire_at.is_some() {
                staged.push(ClientOutput::CancelTimer {
                    order_key: key,
                    deadline_rev: next.deadline_rev,
                })?;
            }
            staged.push(ClientOutput::OrderClosed {
                order_key: key,
                closure: ClosureState::Expired,
                closure_source: ClosureSource::VenueFact,
            })?;
        } else if next.closure != ClosureState::Expired {
            next.needs_reconciliation = true;
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::UnexpectedFactOnClosed,
            })?;
        }

        if reported_overflow {
            next.needs_reconciliation = true;
            staged.push(ClientOutput::NumericOverflow { order_key: key })?;
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::NumericOverflow,
            })?;
            staged.push(ClientOutput::QueryOrder {
                order_key: key,
                reason: QueryReason::ReconciliationRequired,
            })?;
        }

        if wm == WatermarkOrder::ApplyFull {
            advance_watermark(&mut next.last_lifecycle_boundary, obs_boundary);
        }
        if next.cum_reported > next.cum_accounted {
            let missing = next.cum_reported.checked_sub(next.cum_accounted)?;
            staged.push(ClientOutput::Gap {
                order_key: key,
                missing_qty: Qty::try_new(missing.get(), next.acct_qty_scale)?,
            })?;
        }
        let closed_now = next.closure.is_closed() && !was_closed_venue;
        let (new_eff_cum, _) = next.client_effective_quantities();
        let eff_cum_changed = scaled_cmp_i64(
            prev_eff_cum.get(),
            orig_acct_scale,
            new_eff_cum.get(),
            next.acct_qty_scale,
        ) != Ordering::Equal;
        if closed_now || eff_cum_changed {
            maybe_push_aon_partial_closure(key, &next, &mut staged)?;
        }
        let preflight_hit =
            self.preflight_fact_aliases(key, &mut next, cl_ord_id, venue_order_id, &mut staged)?;
        let written = self.flush_outputs(&staged, out_buf)?;
        let commit_hit = self.commit_fact_aliases(key, &mut next, cl_ord_id, venue_order_id);
        debug_assert_eq!(preflight_hit, commit_hit);

        if q_delta > 0 {
            self.ledger
                .commit_widen_order_execs(key.slot_index(), q_delta);
        }

        if had_pc {
            self.aliases.retire_pending_cancel(key);
        }
        if had_pr {
            self.aliases.retire_pending_replace(key);
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_cancel_reject(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        _obs_boundary: Option<ObsBoundary>,
        req_cl_ord_id: ClOrdId,
        response_to: CxlRejResponseTo,
        reason: CxlRejReason,
        reported_status: Option<ReportedStatus>,
        _venue_code: i32,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }
        let mut next = *self.slab.get(key)?;
        let matched = match response_to {
            CxlRejResponseTo::Cancel => {
                if next.pending_cancel.map(|p| p.req_cl_ord_id) == Some(req_cl_ord_id) {
                    next.pending_cancel = None;
                    true
                } else {
                    false
                }
            }
            CxlRejResponseTo::CancelReplace => {
                if next.pending_replace.map(|p| p.req_cl_ord_id) == Some(req_cl_ord_id) {
                    next.pending_replace = None;
                    true
                } else {
                    false
                }
            }
        };
        if !matched {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Stale),
                outputs_written: 0,
            });
        }

        let mut staged = StagedOutputs::new();
        if let Some(rs) = reported_status
            && rs.to_ord_status().is_none()
        {
            staged.push(ClientOutput::UnsupportedStatus {
                order_key: key,
                fix_byte: rs.fix_byte(),
            })?;
        }
        if reason == CxlRejReason::UnknownOrder
            && next.ack == AckState::Acknowledged
            && !next.closure.is_closed()
        {
            next.needs_reconciliation = true;
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::CancelRejectUnknownOrder,
            })?;
            staged.push(ClientOutput::QueryOrder {
                order_key: key,
                reason: QueryReason::CancelRejectUnknownOrder,
            })?;
        }

        let written = self.flush_outputs(&staged, out_buf)?;
        match response_to {
            CxlRejResponseTo::Cancel => self.aliases.retire_pending_cancel(key),
            CxlRejResponseTo::CancelReplace => self.aliases.retire_pending_replace(key),
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_restated(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        obs_boundary: Option<ObsBoundary>,
        restatement_reason: ExecRestatementReason,
        triggered: bool,
        new_qty: Option<NonZeroQty>,
        new_limit_px: Option<Price>,
        new_stop_px: Option<Price>,
        new_display_qty: FieldUpdate<NonZeroQty>,
        new_min_qty: FieldUpdate<NonZeroQty>,
        new_price_spec: FieldUpdate<PriceSpec>,
        reported_status: Option<ReportedStatus>,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }
        let mut next = *self.slab.get(key)?;
        let terms_wm = compare_watermark(next.last_terms_boundary, obs_boundary);
        let life_wm = compare_watermark(next.last_lifecycle_boundary, obs_boundary);
        if terms_wm == WatermarkOrder::Stale && life_wm == WatermarkOrder::Stale {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Stale),
                outputs_written: 0,
            });
        }

        let mut staged = StagedOutputs::new();
        if next.closure.is_closed() && next.closure_source == Some(ClosureSource::VenueFact) {
            next.needs_reconciliation = true;
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::UnexpectedFactOnClosed,
            })?;
            let written = self.flush_outputs(&staged, out_buf)?;
            *self.slab.get_mut(key)? = next;
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Applied,
                outputs_written: written,
            });
        }

        next.ack = AckState::Acknowledged;
        let signals_trigger = triggered
            || restatement_reason == ExecRestatementReason::TriggerActivated
            || (next.ord_type == OrdType::TrailingStopLimit && new_limit_px.is_some());
        if signals_trigger && next.ord_type.is_stop_like() {
            next.is_triggered = true;
        }
        if let Some(rs) = reported_status
            && rs.to_ord_status().is_none()
        {
            staged.push(ClientOutput::UnsupportedStatus {
                order_key: key,
                fix_byte: rs.fix_byte(),
            })?;
        }

        let has_term_updates = new_qty.is_some()
            || new_limit_px.is_some()
            || new_stop_px.is_some()
            || !new_display_qty.is_keep()
            || !new_min_qty.is_keep()
            || !new_price_spec.is_keep();
        if has_term_updates && terms_wm == WatermarkOrder::ApplyFull {
            let mut new_acc_q = new_qty.map_or(next.accepted_qty_scale, |q| {
                next.accepted_qty_scale.max(q.scale())
            });
            if let FieldUpdate::Set(dq) = new_display_qty {
                new_acc_q = new_acc_q.max(dq.scale());
            }
            if let FieldUpdate::Set(mq) = new_min_qty {
                new_acc_q = new_acc_q.max(mq.scale());
            }
            let mut new_acc_p = next.accepted_price_scale;
            if let Some(lp) = new_limit_px {
                new_acc_p = new_acc_p.max(lp.scale());
            }
            if let Some(sp) = new_stop_px {
                new_acc_p = new_acc_p.max(sp.scale());
            }
            let q_delta = new_acc_q - next.accepted_qty_scale;
            let p_delta = new_acc_p - next.accepted_price_scale;

            #[allow(clippy::type_complexity)]
            let widen_res = (|| -> Result<
                (
                    RawQty,
                    Option<RawPrice>,
                    Option<RawPrice>,
                    Option<RawQty>,
                    Option<RawQty>,
                ),
                MathError,
            > {
                let oq = match new_qty {
                    Some(q) => q.widen_to(new_acc_q)?,
                    None => next.order_qty.checked_widen(q_delta)?,
                };
                let lp = match new_limit_px {
                    Some(p) => Some(p.widen_to(new_acc_p)?),
                    None => match next.limit_px {
                        Some(old) => Some(old.checked_widen(p_delta)?),
                        None => None,
                    },
                };
                let sp = match new_stop_px {
                    Some(p) => Some(p.widen_to(new_acc_p)?),
                    None => match next.stop_px {
                        Some(old) => Some(old.checked_widen(p_delta)?),
                        None => None,
                    },
                };
                let dq = match new_display_qty {
                    FieldUpdate::Keep => match next.display_qty {
                        Some(old) => Some(old.checked_widen(q_delta)?),
                        None => None,
                    },
                    FieldUpdate::Set(q) => Some(q.widen_to(new_acc_q)?),
                    FieldUpdate::Clear => None,
                };
                let mq = match new_min_qty {
                    FieldUpdate::Keep => match next.min_qty {
                        Some(old) => Some(old.checked_widen(q_delta)?),
                        None => None,
                    },
                    FieldUpdate::Set(q) => Some(q.widen_to(new_acc_q)?),
                    FieldUpdate::Clear => None,
                };
                Ok((oq, lp, sp, dq, mq))
            })();

            match widen_res {
                Ok((oq, lp, sp, dq, mq)) => {
                    next.accepted_qty_scale = new_acc_q;
                    next.accepted_price_scale = new_acc_p;
                    next.order_qty = oq;
                    if new_qty.is_some() {
                        next.reported_leaves = None;
                    }
                    next.limit_px = lp;
                    next.stop_px = sp;
                    next.display_qty = dq;
                    next.min_qty = mq;
                    next.price_spec = match new_price_spec {
                        FieldUpdate::Keep => next.price_spec,
                        FieldUpdate::Set(s) => s,
                        FieldUpdate::Clear => PriceSpec::None,
                    };
                    advance_watermark(&mut next.last_terms_boundary, obs_boundary);
                    staged.push(ClientOutput::TermsConverged {
                        order_key: key,
                        order_qty: Qty::try_new(oq.get(), new_acc_q)?,
                        limit_px: match lp {
                            Some(p) => Some(Price::try_new(p.get(), new_acc_p)?),
                            None => None,
                        },
                        stop_px: match sp {
                            Some(p) => Some(Price::try_new(p.get(), new_acc_p)?),
                            None => None,
                        },
                        expire_at: next.expire_at,
                    })?;
                    if !client_terms_match_ord_type(&next) {
                        staged.push(ClientOutput::InvalidTermsForOrdType { order_key: key })?;
                    }
                }
                Err(_) => {
                    next.needs_reconciliation = true;
                    staged.push(ClientOutput::NumericOverflow { order_key: key })?;
                    staged.push(ClientOutput::ReconciliationRequired {
                        order_key: key,
                        reason: ReconcileReason::NumericOverflow,
                    })?;
                }
            }
        } else if has_term_updates && terms_wm == WatermarkOrder::ForwardOnly {
            next.needs_reconciliation = true;
            staged.push(ClientOutput::QueryOrder {
                order_key: key,
                reason: QueryReason::ReconciliationRequired,
            })?;
        }

        if life_wm == WatermarkOrder::ApplyFull {
            advance_watermark(&mut next.last_lifecycle_boundary, obs_boundary);
        }
        let preflight_hit =
            self.preflight_fact_aliases(key, &mut next, cl_ord_id, venue_order_id, &mut staged)?;
        let written = self.flush_outputs(&staged, out_buf)?;
        let commit_hit = self.commit_fact_aliases(key, &mut next, cl_ord_id, venue_order_id);
        debug_assert_eq!(preflight_hit, commit_hit);
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_trade_cancel(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        obs_boundary: Option<ObsBoundary>,
        exec_id: ExecId,
        exec_ref_id: ExecId,
        rev_num: Option<u64>,
        reported_cum: Option<Qty>,
        reported_leaves: Option<Qty>,
        reported_status: Option<ReportedStatus>,
        freshness_proven: bool,
        predecessor_proven: bool,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }

        if let Some((_, seen)) = self.ledger.lookup_seen(key, exec_id) {
            if seen.matches_fingerprint(
                ReportKind::TradeCancel,
                Some(exec_ref_id),
                RawQty::ZERO,
                0,
                RawPrice(0),
                0,
            ) {
                return Ok(ApplyResult {
                    key: Some(key),
                    outcome: Outcome::Ignored(IgnoreReason::Duplicate),
                    outputs_written: 0,
                });
            }
            return self.emit_uncertain(
                key,
                UncertainReason::ConflictingExecId,
                ReconcileReason::ConflictingExecId,
                out_buf,
            );
        }

        let next = *self.slab.get(key)?;
        if is_pre_cutover(next.cutover, obs_boundary) {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::PreCutoverBackfill),
                outputs_written: 0,
            });
        }
        if !check_freshness_barrier(&next, obs_boundary, freshness_proven) {
            return self.emit_uncertain(
                key,
                UncertainReason::EvictedLedgerUnproven,
                ReconcileReason::EvictedLedgerUnproven,
                out_buf,
            );
        }

        let Some((exec_slot, matched_orig_only)) = self.ledger.find_exec_by_ref(key, exec_ref_id)
        else {
            return self.emit_uncertain(
                key,
                UncertainReason::UnknownExecRef,
                ReconcileReason::UnknownExecRef,
                out_buf,
            );
        };
        let entry = *self
            .ledger
            .get_exec(exec_slot)
            .ok_or(TransitionError::UnknownExecRef)?;

        if self.ledger.is_exec_pre_anchor_untrusted(exec_slot) && !predecessor_proven {
            return self.emit_uncertain(
                key,
                UncertainReason::UntrustedCorrectionBase,
                ReconcileReason::UntrustedCorrectionBase,
                out_buf,
            );
        }
        if entry.busted {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::Duplicate),
                outputs_written: 0,
            });
        }
        if matched_orig_only && entry.rev_count > 0 {
            let ordered_ok = match (rev_num, entry.last_rev_num) {
                (Some(rn), Some(last)) => rn > last,
                _ => match (obs_boundary, next.last_exec_boundary) {
                    (Some(b), Some(le)) => b.cmp_in_epoch(le) == Some(Ordering::Greater),
                    _ => false,
                },
            };
            if !ordered_ok {
                return self.emit_uncertain(
                    key,
                    UncertainReason::ConflictingCorrection,
                    ReconcileReason::ConflictingCorrection,
                    out_buf,
                );
            }
        }

        let orig_acct_scale = next.acct_qty_scale;
        let (prev_eff_cum, _) = next.client_effective_quantities();
        let was_closed = next.closure.is_closed();
        let prev_missing_orig = missing_qty_raw(next.cum_reported, next.cum_accounted);
        let in_baseline = self.ledger.is_exec_in_baseline(exec_slot);
        let ambiguous_baseline = self.ledger.is_exec_baseline_ambiguous(exec_slot);
        let prev_cum_baseline_orig = next.cum_baseline;

        let wm = compare_watermark(next.last_lifecycle_boundary, obs_boundary);
        let terms_wm = compare_watermark(next.last_terms_boundary, obs_boundary);
        let rc_eligible = reported_cum.filter(|_| wm == WatermarkOrder::ApplyFull);
        let rl_eligible = reported_leaves
            .filter(|_| wm == WatermarkOrder::ApplyFull && terms_wm == WatermarkOrder::ApplyFull);

        let mut preferred_q_scale = next.acct_qty_scale;
        let mut minimal_q_scale = next.acct_qty_scale;
        if let Some(rc) = rc_eligible {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rc);
            minimal_q_scale = minimal_acct_qty_scale(minimal_q_scale, rc);
        }
        if let Some(rl) = rl_eligible {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rl);
            minimal_q_scale = minimal_acct_qty_scale(minimal_q_scale, rl);
        }

        #[allow(clippy::type_complexity)]
        let try_widen = |target_q_scale: u8| -> Result<
            (OrderState, u8, RawQty, Option<RawQty>, Option<RawQty>),
            MathError,
        > {
            let mut cand = next;
            let q_delta = target_q_scale - cand.acct_qty_scale;
            if q_delta > 0 {
                self.ledger
                    .preflight_widen_order_execs(key.slot_index(), q_delta)?;
                if target_q_scale > cand.accepted_qty_scale {
                    let _ = cand
                        .order_qty
                        .checked_widen(target_q_scale - cand.accepted_qty_scale)?;
                }
                cand.cum_executed = cand.cum_executed.checked_widen(q_delta)?;
                cand.cum_adjustments = RawQty(cand.cum_adjustments).checked_widen(q_delta)?.get();
                cand.cum_accounted = cand.cum_accounted.checked_widen(q_delta)?;
                cand.cum_reported = cand.cum_reported.checked_widen(q_delta)?;
                cand.cum_baseline = cand.cum_baseline.checked_widen(q_delta)?;
                if let Some(rl) = cand.reported_leaves {
                    cand.reported_leaves = Some(rl.checked_widen(q_delta)?);
                }
                cand.notional = cand.notional.checked_widen(q_delta)?;
                cand.acct_qty_scale = target_q_scale;
            }
            let old_q = entry.qty.checked_widen(q_delta)?;
            let px_delta = cand.acct_price_scale.saturating_sub(entry.px_scale);
            let old_term = old_q.checked_mul_price(entry.px)?.checked_widen(px_delta)?;
            cand.cum_executed = cand.cum_executed.checked_sub(old_q)?;
            cand.cum_accounted = cand.cum_accounted.checked_sub(old_q)?;
            if in_baseline {
                cand.cum_baseline = RawQty((cand.cum_baseline.get() - old_q.get()).max(0));
            }
            cand.notional = cand.notional.checked_sub(old_term)?;
            let rescaled_rc = match rc_eligible {
                Some(rc) => {
                    let rc_raw = rc.rescale_exact(cand.acct_qty_scale)?;
                    Some(cand.cum_baseline.checked_add(rc_raw)?)
                }
                None => None,
            };
            let rescaled_rl = match rl_eligible {
                Some(rl) => Some(rl.rescale_exact(cand.acct_qty_scale)?),
                None => None,
            };
            Ok((cand, q_delta, old_q, rescaled_rc, rescaled_rl))
        };

        let widen_res = try_widen(preferred_q_scale).or_else(|e| {
            if minimal_q_scale < preferred_q_scale {
                try_widen(minimal_q_scale)
            } else {
                Err(e)
            }
        });

        let (mut next, q_delta, old_q, rescaled_rc, rescaled_rl) = match widen_res {
            Ok(v) => v,
            Err(_) => {
                let mut staged = StagedOutputs::new();
                staged.push(ClientOutput::NumericOverflow { order_key: key })?;
                staged.push(ClientOutput::ReconciliationRequired {
                    order_key: key,
                    reason: ReconcileReason::NumericOverflow,
                })?;
                staged.push(ClientOutput::QueryOrder {
                    order_key: key,
                    reason: QueryReason::ReconciliationRequired,
                })?;
                let written = self.flush_outputs(&staged, out_buf)?;
                self.slab.get_mut(key)?.needs_reconciliation = true;
                return Ok(ApplyResult {
                    key: Some(key),
                    outcome: Outcome::Applied,
                    outputs_written: written,
                });
            }
        };
        if next.cum_executed.get() < 0 || next.cum_accounted.get() < 0 {
            return self.emit_uncertain(
                key,
                UncertainReason::UntrustedCorrectionBase,
                ReconcileReason::UntrustedCorrectionBase,
                out_buf,
            );
        }
        update_export_boundary_on_exec(&mut next, obs_boundary);
        advance_exec_boundary(&mut next, obs_boundary, true);

        let mut staged = StagedOutputs::new();
        let adj_bust = (i128::from(next.cum_reported.get()) - i128::from(old_q.get())).max(0);
        let adj_bust_raw =
            RawQty(
                i64::try_from(adj_bust).map_err(|_| MathError::ArithmeticOverflow {
                    op: "cum_reported delta",
                })?,
            );
        if wm == WatermarkOrder::ApplyFull {
            if terms_wm == WatermarkOrder::ApplyFull {
                next.reported_leaves = rescaled_rl;
            }
            if let Some(total_rc) = rescaled_rc {
                next.cum_reported = total_rc;
            } else {
                // When reported_cum is absent, adjust cum_reported by the net bust delta (floored at 0).
                next.cum_reported = adj_bust_raw;
            }
            advance_watermark(&mut next.last_lifecycle_boundary, obs_boundary);
        } else if wm == WatermarkOrder::ForwardOnly {
            // Incomparable/boundaryless bust: always apply the net bust delta to cum_reported
            // and clear any pre-bust reported_leaves that is now stale.
            next.cum_reported = adj_bust_raw;
            next.reported_leaves = None;
        }
        staged.push(ClientOutput::ExecutionBusted {
            order_key: key,
            exec_id,
            exec_ref_id,
        })?;
        let prev_missing = prev_missing_orig.checked_widen(q_delta)?;
        let new_missing = missing_qty_raw(next.cum_reported, next.cum_accounted);
        if new_missing > prev_missing {
            staged.push(ClientOutput::Gap {
                order_key: key,
                missing_qty: Qty::try_new(new_missing.get(), next.acct_qty_scale)?,
            })?;
        }
        let (had_pc, had_pr) = apply_correction_reported_status(
            key,
            &mut next,
            wm,
            reported_status,
            reported_leaves,
            &mut staged,
        )?;
        let prev_cum_baseline = prev_cum_baseline_orig.checked_widen(q_delta)?;
        if ambiguous_baseline && in_baseline && next.cum_baseline < prev_cum_baseline {
            next.needs_reconciliation = true;
            let already_flagged = staged.iter().any(|o| {
                matches!(
                    o,
                    ClientOutput::ReconciliationRequired {
                        reason: ReconcileReason::ConflictingCorrection,
                        ..
                    }
                )
            });
            if !already_flagged {
                staged.push(ClientOutput::ReconciliationRequired {
                    order_key: key,
                    reason: ReconcileReason::ConflictingCorrection,
                })?;
            }
        }
        let (new_eff_cum, _) = next.client_effective_quantities();
        let eff_cum_changed = scaled_cmp_i64(
            prev_eff_cum.get(),
            orig_acct_scale,
            new_eff_cum.get(),
            next.acct_qty_scale,
        ) != Ordering::Equal;
        let closed_now = !was_closed && next.closure.is_closed();
        if closed_now || (next.closure.is_closed() && eff_cum_changed) {
            maybe_push_aon_partial_closure(key, &next, &mut staged)?;
        }
        let preflight_hit =
            self.preflight_fact_aliases(key, &mut next, cl_ord_id, venue_order_id, &mut staged)?;
        let written = self.flush_outputs(&staged, out_buf)?;
        let commit_hit = self.commit_fact_aliases(key, &mut next, cl_ord_id, venue_order_id);
        debug_assert_eq!(preflight_hit, commit_hit);
        if had_pc {
            self.aliases.retire_pending_cancel(key);
        }
        if had_pr {
            self.aliases.retire_pending_replace(key);
        }

        if q_delta > 0 {
            self.ledger
                .commit_widen_order_execs(key.slot_index(), q_delta);
        }

        if let Ok(sr) = self.ledger.alloc_seen_report(
            SeenReportEntry {
                order_key: key,
                exec_id,
                kind: ReportKind::TradeCancel,
                ref_exec_id: Some(exec_ref_id),
                qty: RawQty::ZERO,
                qty_scale: 0,
                px: RawPrice(0),
                px_scale: 0,
                pinned_refs: 0,
            },
            true,
        ) {
            if let Some(ev_key) = sr.evicted_order {
                if ev_key == key {
                    next.history_incomplete = true;
                } else if let Ok(ev_o) = self.slab.get_mut(ev_key) {
                    ev_o.history_incomplete = true;
                }
            }
            self.ledger.update_exec_curr_report(exec_slot, sr.slot);
        } else {
            next.history_incomplete = true;
        }
        if let Some(e) = self.ledger.get_exec_mut(exec_slot) {
            e.qty = RawQty::ZERO;
            e.busted = true;
            e.rev_count = e.rev_count.saturating_add(1);
            if let Some(rn) = rev_num {
                e.last_rev_num = Some(e.last_rev_num.map_or(rn, |old| old.max(rn)));
            }
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_trade_correct(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        obs_boundary: Option<ObsBoundary>,
        exec_id: ExecId,
        exec_ref_id: ExecId,
        rev_num: Option<u64>,
        new_qty: NonZeroQty,
        new_px: Price,
        reported_cum: Option<Qty>,
        reported_leaves: Option<Qty>,
        reported_status: Option<ReportedStatus>,
        freshness_proven: bool,
        predecessor_proven: bool,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }

        if let Some((_, seen)) = self.ledger.lookup_seen(key, exec_id) {
            if seen.matches_fingerprint(
                ReportKind::TradeCorrect,
                Some(exec_ref_id),
                RawQty(new_qty.mantissa()),
                new_qty.scale(),
                RawPrice(new_px.mantissa()),
                new_px.scale(),
            ) {
                return Ok(ApplyResult {
                    key: Some(key),
                    outcome: Outcome::Ignored(IgnoreReason::Duplicate),
                    outputs_written: 0,
                });
            }
            return self.emit_uncertain(
                key,
                UncertainReason::ConflictingExecId,
                ReconcileReason::ConflictingExecId,
                out_buf,
            );
        }

        let next_orig = *self.slab.get(key)?;
        if is_pre_cutover(next_orig.cutover, obs_boundary) {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::PreCutoverBackfill),
                outputs_written: 0,
            });
        }
        if !check_freshness_barrier(&next_orig, obs_boundary, freshness_proven) {
            return self.emit_uncertain(
                key,
                UncertainReason::EvictedLedgerUnproven,
                ReconcileReason::EvictedLedgerUnproven,
                out_buf,
            );
        }

        let Some((exec_slot, matched_orig_only)) = self.ledger.find_exec_by_ref(key, exec_ref_id)
        else {
            return self.emit_uncertain(
                key,
                UncertainReason::UnknownExecRef,
                ReconcileReason::UnknownExecRef,
                out_buf,
            );
        };
        let entry = *self
            .ledger
            .get_exec(exec_slot)
            .ok_or(TransitionError::UnknownExecRef)?;

        if self.ledger.is_exec_pre_anchor_untrusted(exec_slot) && !predecessor_proven {
            return self.emit_uncertain(
                key,
                UncertainReason::UntrustedCorrectionBase,
                ReconcileReason::UntrustedCorrectionBase,
                out_buf,
            );
        }
        if entry.busted {
            return self.emit_uncertain(
                key,
                UncertainReason::ConflictingCorrection,
                ReconcileReason::ConflictingCorrection,
                out_buf,
            );
        }
        if matched_orig_only && entry.rev_count > 0 {
            let ordered_ok = match (rev_num, entry.last_rev_num) {
                (Some(rn), Some(last)) => rn > last,
                _ => match (obs_boundary, next_orig.last_exec_boundary) {
                    (Some(b), Some(le)) => b.cmp_in_epoch(le) == Some(Ordering::Greater),
                    _ => false,
                },
            };
            if !ordered_ok {
                return self.emit_uncertain(
                    key,
                    UncertainReason::ConflictingCorrection,
                    ReconcileReason::ConflictingCorrection,
                    out_buf,
                );
            }
        }

        let orig_acct_scale = next_orig.acct_qty_scale;
        let (prev_eff_cum, _) = next_orig.client_effective_quantities();
        let was_closed = next_orig.closure.is_closed();

        let wm = compare_watermark(next_orig.last_lifecycle_boundary, obs_boundary);
        let terms_wm = compare_watermark(next_orig.last_terms_boundary, obs_boundary);
        let rc_eligible = reported_cum.filter(|_| wm == WatermarkOrder::ApplyFull);
        let rl_eligible = reported_leaves
            .filter(|_| wm == WatermarkOrder::ApplyFull && terms_wm == WatermarkOrder::ApplyFull);

        let mut preferred_q_scale =
            preferred_acct_qty_scale(next_orig.acct_qty_scale, new_qty.as_qty());
        let mut minimal_q_scale =
            minimal_acct_qty_scale(next_orig.acct_qty_scale, new_qty.as_qty());
        if let Some(rc) = rc_eligible {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rc);
            minimal_q_scale = minimal_acct_qty_scale(minimal_q_scale, rc);
        }
        if let Some(rl) = rl_eligible {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rl);
            minimal_q_scale = minimal_acct_qty_scale(minimal_q_scale, rl);
        }
        let target_p_scale = next_orig.acct_price_scale.max(new_px.scale());
        let p_delta = target_p_scale - next_orig.acct_price_scale;

        let prev_missing_orig = missing_qty_raw(next_orig.cum_reported, next_orig.cum_accounted);
        let in_baseline = self.ledger.is_exec_in_baseline(exec_slot);
        let ambiguous_baseline = self.ledger.is_exec_baseline_ambiguous(exec_slot);
        let prev_cum_baseline_orig = next_orig.cum_baseline;

        let apply_delta_to_cum_reported = (wm == WatermarkOrder::ApplyFull
            && reported_cum.is_none())
            || wm == WatermarkOrder::ForwardOnly;

        #[allow(clippy::type_complexity)]
        let try_widen = |target_q_scale: u8| -> Result<
            (
                OrderState,
                u8,
                RawQty,
                RawPrice,
                Option<RawQty>,
                Option<RawQty>,
            ),
            MathError,
        > {
            let mut cand = next_orig;
            let q_delta = target_q_scale - cand.acct_qty_scale;
            if q_delta > 0 || p_delta > 0 {
                self.ledger
                    .preflight_widen_order_execs(key.slot_index(), q_delta)?;
                if q_delta > 0 && target_q_scale > cand.accepted_qty_scale {
                    let _ = cand
                        .order_qty
                        .checked_widen(target_q_scale - cand.accepted_qty_scale)?;
                }
                cand.cum_executed = cand.cum_executed.checked_widen(q_delta)?;
                cand.cum_adjustments = RawQty(cand.cum_adjustments).checked_widen(q_delta)?.get();
                cand.cum_accounted = cand.cum_accounted.checked_widen(q_delta)?;
                cand.cum_reported = cand.cum_reported.checked_widen(q_delta)?;
                cand.cum_baseline = cand.cum_baseline.checked_widen(q_delta)?;
                if let Some(rl) = cand.reported_leaves {
                    cand.reported_leaves = Some(rl.checked_widen(q_delta)?);
                }
                cand.notional = cand.notional.checked_widen(q_delta + p_delta)?;
                cand.acct_qty_scale = target_q_scale;
                cand.acct_price_scale = target_p_scale;
            }
            let old_q = entry.qty.checked_widen(q_delta)?;
            let px_delta = cand.acct_price_scale.saturating_sub(entry.px_scale);
            let old_term = old_q.checked_mul_price(entry.px)?.checked_widen(px_delta)?;
            let rq = new_qty.as_qty().rescale_exact(cand.acct_qty_scale)?;
            let rp = RawPrice(new_px.mantissa());
            let new_px_delta = cand.acct_price_scale.saturating_sub(new_px.scale());
            let new_term = rq.checked_mul_price(rp)?.checked_widen(new_px_delta)?;

            let new_exec = i128::from(cand.cum_executed.get()) - i128::from(old_q.get())
                + i128::from(rq.get());
            let new_acct = i128::from(cand.cum_accounted.get()) - i128::from(old_q.get())
                + i128::from(rq.get());
            cand.cum_executed =
                RawQty(
                    i64::try_from(new_exec).map_err(|_| MathError::ArithmeticOverflow {
                        op: "cum_executed correct",
                    })?,
                );
            cand.cum_accounted =
                RawQty(
                    i64::try_from(new_acct).map_err(|_| MathError::ArithmeticOverflow {
                        op: "cum_accounted correct",
                    })?,
                );
            if in_baseline {
                let delta = i128::from(rq.get()) - i128::from(old_q.get());
                let next_base = (i128::from(cand.cum_baseline.get()) + delta).max(0);
                cand.cum_baseline = RawQty(i64::try_from(next_base).map_err(|_| {
                    MathError::ArithmeticOverflow {
                        op: "cum_baseline correct",
                    }
                })?);
            }
            cand.notional = cand.notional.checked_sub(old_term)?.checked_add(new_term)?;
            if apply_delta_to_cum_reported {
                let delta = i128::from(rq.get()) - i128::from(old_q.get());
                let next_val = (i128::from(cand.cum_reported.get()) + delta).max(0);
                let adj = i64::try_from(next_val).map_err(|_| MathError::ArithmeticOverflow {
                    op: "cum_reported delta",
                })?;
                cand.cum_reported = RawQty(adj);
            }
            let rescaled_rc = match rc_eligible {
                Some(rc) => {
                    let rc_raw = rc.rescale_exact(cand.acct_qty_scale)?;
                    Some(cand.cum_baseline.checked_add(rc_raw)?)
                }
                None => None,
            };
            let rescaled_rl = match rl_eligible {
                Some(rl) => Some(rl.rescale_exact(cand.acct_qty_scale)?),
                None => None,
            };
            Ok((cand, q_delta, rq, rp, rescaled_rc, rescaled_rl))
        };

        let widen_res = try_widen(preferred_q_scale).or_else(|e| {
            if minimal_q_scale < preferred_q_scale {
                try_widen(minimal_q_scale)
            } else {
                Err(e)
            }
        });

        let (mut next, q_delta, raw_qty, raw_px, rescaled_rc, rescaled_rl) = match widen_res {
            Ok(v) => v,
            Err(_) => {
                let mut staged = StagedOutputs::new();
                staged.push(ClientOutput::NumericOverflow { order_key: key })?;
                staged.push(ClientOutput::ReconciliationRequired {
                    order_key: key,
                    reason: ReconcileReason::NumericOverflow,
                })?;
                staged.push(ClientOutput::QueryOrder {
                    order_key: key,
                    reason: QueryReason::ReconciliationRequired,
                })?;
                let written = self.flush_outputs(&staged, out_buf)?;
                self.slab.get_mut(key)?.needs_reconciliation = true;
                return Ok(ApplyResult {
                    key: Some(key),
                    outcome: Outcome::Applied,
                    outputs_written: written,
                });
            }
        };
        if next.cum_executed.get() < 0 || next.cum_accounted.get() < 0 {
            return self.emit_uncertain(
                key,
                UncertainReason::UntrustedCorrectionBase,
                ReconcileReason::UntrustedCorrectionBase,
                out_buf,
            );
        }

        update_export_boundary_on_exec(&mut next, obs_boundary);
        advance_exec_boundary(&mut next, obs_boundary, true);

        let mut staged = StagedOutputs::new();
        if wm == WatermarkOrder::ApplyFull {
            if terms_wm == WatermarkOrder::ApplyFull {
                next.reported_leaves = rescaled_rl;
            }
            if let Some(total_rc) = rescaled_rc {
                next.cum_reported = total_rc;
            }
            advance_watermark(&mut next.last_lifecycle_boundary, obs_boundary);
        } else if wm == WatermarkOrder::ForwardOnly {
            next.reported_leaves = None;
        }
        staged.push(ClientOutput::ExecutionCorrected {
            order_key: key,
            exec_id,
            exec_ref_id,
            new_qty: new_qty.as_qty(),
            new_px,
        })?;
        let prev_missing = prev_missing_orig.checked_widen(q_delta)?;
        let new_missing = missing_qty_raw(next.cum_reported, next.cum_accounted);
        if new_missing > prev_missing {
            staged.push(ClientOutput::Gap {
                order_key: key,
                missing_qty: Qty::try_new(new_missing.get(), next.acct_qty_scale)?,
            })?;
        }
        if scaled_cmp_i64(
            next.cum_accounted.get(),
            next.acct_qty_scale,
            next.order_qty.get(),
            next.accepted_qty_scale,
        ) == Ordering::Greater
        {
            staged.push(ClientOutput::Overfill {
                order_key: key,
                cum_qty: Qty::try_new(next.cum_accounted.get(), next.acct_qty_scale)?,
                order_qty: Qty::try_new(next.order_qty.get(), next.accepted_qty_scale)?,
            })?;
        }
        let (had_pc, had_pr) = apply_correction_reported_status(
            key,
            &mut next,
            wm,
            reported_status,
            reported_leaves,
            &mut staged,
        )?;
        let prev_cum_baseline = prev_cum_baseline_orig.checked_widen(q_delta)?;
        if ambiguous_baseline && in_baseline && next.cum_baseline < prev_cum_baseline {
            next.needs_reconciliation = true;
            let already_flagged = staged.iter().any(|o| {
                matches!(
                    o,
                    ClientOutput::ReconciliationRequired {
                        reason: ReconcileReason::ConflictingCorrection,
                        ..
                    }
                )
            });
            if !already_flagged {
                staged.push(ClientOutput::ReconciliationRequired {
                    order_key: key,
                    reason: ReconcileReason::ConflictingCorrection,
                })?;
            }
        }
        let (new_eff_cum, _) = next.client_effective_quantities();
        let eff_cum_changed = scaled_cmp_i64(
            prev_eff_cum.get(),
            orig_acct_scale,
            new_eff_cum.get(),
            next.acct_qty_scale,
        ) != Ordering::Equal;
        let closed_now = !was_closed && next.closure.is_closed();
        if closed_now || (next.closure.is_closed() && eff_cum_changed) {
            maybe_push_aon_partial_closure(key, &next, &mut staged)?;
        }
        let preflight_hit =
            self.preflight_fact_aliases(key, &mut next, cl_ord_id, venue_order_id, &mut staged)?;
        let written = self.flush_outputs(&staged, out_buf)?;
        let commit_hit = self.commit_fact_aliases(key, &mut next, cl_ord_id, venue_order_id);
        debug_assert_eq!(preflight_hit, commit_hit);
        if had_pc {
            self.aliases.retire_pending_cancel(key);
        }
        if had_pr {
            self.aliases.retire_pending_replace(key);
        }

        if q_delta > 0 {
            self.ledger
                .commit_widen_order_execs(key.slot_index(), q_delta);
        }
        if let Ok(sr) = self.ledger.alloc_seen_report(
            SeenReportEntry {
                order_key: key,
                exec_id,
                kind: ReportKind::TradeCorrect,
                ref_exec_id: Some(exec_ref_id),
                qty: RawQty(new_qty.mantissa()),
                qty_scale: new_qty.scale(),
                px: RawPrice(new_px.mantissa()),
                px_scale: new_px.scale(),
                pinned_refs: 0,
            },
            true,
        ) {
            if let Some(ev_key) = sr.evicted_order {
                if ev_key == key {
                    next.history_incomplete = true;
                } else if let Ok(ev_o) = self.slab.get_mut(ev_key) {
                    ev_o.history_incomplete = true;
                }
            }
            self.ledger.update_exec_curr_report(exec_slot, sr.slot);
        } else {
            next.history_incomplete = true;
        }
        if let Some(e) = self.ledger.get_exec_mut(exec_slot) {
            e.qty = raw_qty;
            e.px = raw_px;
            e.px_scale = new_px.scale();
            e.rev_count = e.rev_count.saturating_add(1);
            if let Some(rn) = rev_num {
                e.last_rev_num = Some(e.last_rev_num.map_or(rn, |old| old.max(rn)));
            }
        }
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_order_snapshot(
        &mut self,
        target: OrderRef,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        snapshot: OrderSnapshot,
        authoritative: bool,
        cutover_proven: bool,
        resolved_cancel_req_id: Option<ClOrdId>,
        resolved_replace_req_id: Option<ClOrdId>,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let Some(key) = self.resolve_target(target)? else {
            return Ok(ApplyResult {
                key: None,
                outcome: Outcome::Ignored(IgnoreReason::UnknownOrder),
                outputs_written: 0,
            });
        };
        if let Some(res) = self.check_staged_collision(key, cl_ord_id, venue_order_id, out_buf)? {
            return Ok(res);
        }
        let next = *self.slab.get(key)?;

        // 1. Ordering check against ALL 5 watermarks (authoritative NEVER bypasses ordering!).
        if let Some(b) = snapshot.obs_boundary {
            for wm in [
                next.cutover,
                next.last_exec_boundary,
                next.last_snapshot_boundary,
                next.last_lifecycle_boundary,
                next.last_terms_boundary,
            ]
            .into_iter()
            .flatten()
            {
                if let Some(ord) = b.cmp_in_epoch(wm)
                    && ord != Ordering::Greater
                {
                    return Ok(ApplyResult {
                        key: Some(key),
                        outcome: Outcome::Ignored(IgnoreReason::Stale),
                        outputs_written: 0,
                    });
                }
            }
        }

        // Non-authoritative snapshots may only move components forward.
        if !authoritative {
            // Discard stale or regressed snapshots BEFORE any widening arithmetic that could
            // trigger NumericOverflow or set needs_reconciliation.
            let regressed = (next.closure.is_closed() && !snapshot.closure.is_closed())
                || cmp_with_baseline(
                    next.cum_baseline,
                    snapshot.cum_qty,
                    next.cum_reported,
                    next.acct_qty_scale,
                ) == Ordering::Less;
            if regressed {
                return Ok(ApplyResult {
                    key: Some(key),
                    outcome: Outcome::Ignored(IgnoreReason::Stale),
                    outputs_written: 0,
                });
            }

            let orig_acct_scale = next.acct_qty_scale;
            let (prev_eff_cum, _) = next.client_effective_quantities();

            let preferred_q_scale = preferred_acct_qty_scale(next.acct_qty_scale, snapshot.cum_qty);
            let snap_cum_res = if preferred_q_scale == next.acct_qty_scale {
                let raw_snap_cum = if snapshot.cum_qty.scale() == next.acct_qty_scale {
                    Ok(RawQty(snapshot.cum_qty.mantissa()))
                } else {
                    snapshot.cum_qty.rescale_exact(next.acct_qty_scale)
                };
                raw_snap_cum
                    .and_then(|r| next.cum_baseline.checked_add(r))
                    .map(|total| (next, 0u8, total))
            } else {
                let minimal_q_scale = minimal_acct_qty_scale(next.acct_qty_scale, snapshot.cum_qty);
                let try_widen =
                    |target_q_scale: u8| -> Result<(OrderState, u8, RawQty), MathError> {
                        let mut cand = next;
                        let q_delta = target_q_scale - cand.acct_qty_scale;
                        if q_delta > 0 {
                            self.ledger
                                .preflight_widen_order_execs(key.slot_index(), q_delta)?;
                            if target_q_scale > cand.accepted_qty_scale {
                                let _ = cand
                                    .order_qty
                                    .checked_widen(target_q_scale - cand.accepted_qty_scale)?;
                            }
                            cand.cum_executed = cand.cum_executed.checked_widen(q_delta)?;
                            cand.cum_adjustments =
                                RawQty(cand.cum_adjustments).checked_widen(q_delta)?.get();
                            cand.cum_accounted = cand.cum_accounted.checked_widen(q_delta)?;
                            cand.cum_reported = cand.cum_reported.checked_widen(q_delta)?;
                            cand.cum_baseline = cand.cum_baseline.checked_widen(q_delta)?;
                            if let Some(rl) = cand.reported_leaves {
                                cand.reported_leaves = Some(rl.checked_widen(q_delta)?);
                            }
                            cand.notional = cand.notional.checked_widen(q_delta)?;
                            cand.acct_qty_scale = target_q_scale;
                        }
                        let raw_snap_cum = snapshot.cum_qty.rescale_exact(cand.acct_qty_scale)?;
                        let total_snap_cum = cand.cum_baseline.checked_add(raw_snap_cum)?;
                        Ok((cand, q_delta, total_snap_cum))
                    };
                try_widen(preferred_q_scale).or_else(|e| {
                    if minimal_q_scale < preferred_q_scale {
                        try_widen(minimal_q_scale)
                    } else {
                        Err(e)
                    }
                })
            };
            let (mut next, q_delta, snap_cum) = match snap_cum_res {
                Ok(v) => v,
                Err(_) => {
                    let mut staged = StagedOutputs::new();
                    staged.push(ClientOutput::NumericOverflow { order_key: key })?;
                    staged.push(ClientOutput::ReconciliationRequired {
                        order_key: key,
                        reason: ReconcileReason::NumericOverflow,
                    })?;
                    let written = self.flush_outputs(&staged, out_buf)?;
                    self.slab.get_mut(key)?.needs_reconciliation = true;
                    return Ok(ApplyResult {
                        key: Some(key),
                        outcome: Outcome::Applied,
                        outputs_written: written,
                    });
                }
            };
            let cum_increased = snap_cum > next.cum_reported;
            if cum_increased {
                next.cum_reported = snap_cum;
                next.export_boundary_uncertified = true;
            }
            let mut staged = StagedOutputs::new();
            let mut had_pc = false;
            let mut had_pr = false;
            let was_open = !next.closure.is_closed();
            let closed_now = snapshot.closure.is_closed()
                && (was_open || next.closure_source == Some(ClosureSource::LocalInference));
            if closed_now {
                next.closure = snapshot.closure;
                next.closure_source = Some(ClosureSource::VenueFact);
                had_pc = next.pending_cancel.take().is_some();
                had_pr = next.pending_replace.take().is_some();
                if was_open && next.expire_at.is_some() {
                    staged.push(ClientOutput::CancelTimer {
                        order_key: key,
                        deadline_rev: next.deadline_rev,
                    })?;
                }
                staged.push(ClientOutput::OrderClosed {
                    order_key: key,
                    closure: snapshot.closure,
                    closure_source: ClosureSource::VenueFact,
                })?;
            }
            if snapshot.ack == AckState::Acknowledged {
                next.ack = AckState::Acknowledged;
            }
            if cum_increased && next.cum_reported > next.cum_accounted {
                let missing = next.cum_reported.checked_sub(next.cum_accounted)?;
                staged.push(ClientOutput::Gap {
                    order_key: key,
                    missing_qty: Qty::try_new(missing.get(), next.acct_qty_scale)?,
                })?;
            }
            let (new_eff_cum, _) = next.client_effective_quantities();
            let eff_cum_changed = scaled_cmp_i64(
                prev_eff_cum.get(),
                orig_acct_scale,
                new_eff_cum.get(),
                next.acct_qty_scale,
            ) != Ordering::Equal;
            if closed_now || eff_cum_changed {
                maybe_push_aon_partial_closure(key, &next, &mut staged)?;
            }
            advance_watermark(&mut next.last_snapshot_boundary, snapshot.obs_boundary);
            let written = self.flush_outputs(&staged, out_buf)?;
            if q_delta > 0 {
                self.ledger
                    .commit_widen_order_execs(key.slot_index(), q_delta);
            }
            if had_pc {
                self.aliases.retire_pending_cancel(key);
            }
            if had_pr {
                self.aliases.retire_pending_replace(key);
            }
            *self.slab.get_mut(key)? = next;
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Applied,
                outputs_written: written,
            });
        }

        // 2. Authoritative cutover preservation & rollback guards.
        if let Some(c) = next.cutover {
            let comparable_newer =
                snapshot.obs_boundary.and_then(|b| b.cmp_in_epoch(c)) == Some(Ordering::Greater);
            if !comparable_newer && !cutover_proven {
                return self.emit_uncertain(
                    key,
                    UncertainReason::UnorderedSnapshotRollback,
                    ReconcileReason::UnorderedSnapshotRollback,
                    out_buf,
                );
            }
        }

        let has_proven_inclusion = cutover_proven
            || snapshot.obs_boundary.is_some_and(|b| {
                next.cutover
                    .is_some_and(|c| b.cmp_in_epoch(c) == Some(Ordering::Greater))
                    || next
                        .last_exec_boundary
                        .is_some_and(|le| b.cmp_in_epoch(le) == Some(Ordering::Greater))
                    || next
                        .last_lifecycle_boundary
                        .is_some_and(|ll| b.cmp_in_epoch(ll) == Some(Ordering::Greater))
            });

        // Quantity & lifecycle rollback guards when inclusion is NOT proven (checked BEFORE
        // widening arithmetic so rolled-back snapshots never emit NumericOverflow).
        if !has_proven_inclusion {
            let qty_rollback = cmp_with_baseline(
                next.cum_baseline,
                snapshot.cum_qty,
                next.cum_accounted,
                next.acct_qty_scale,
            ) == Ordering::Less;
            let closure_rollback = next.closure.is_closed()
                && next.closure_source == Some(ClosureSource::VenueFact)
                && !snapshot.closure.is_closed();
            let ack_rollback =
                next.ack == AckState::Acknowledged && snapshot.ack == AckState::Unacknowledged;
            let triggered_rollback = next.is_triggered && !snapshot.is_triggered;
            if qty_rollback || closure_rollback || ack_rollback || triggered_rollback {
                return self.emit_uncertain(
                    key,
                    UncertainReason::UnorderedSnapshotRollback,
                    ReconcileReason::UnorderedSnapshotRollback,
                    out_buf,
                );
            }
        }

        let orig_acct_scale = next.acct_qty_scale;
        let (prev_eff_cum, prev_eff_leaves) = next.client_effective_quantities();
        let orig_acc_scale = next.accepted_qty_scale;
        let orig_acc_p_scale = next.accepted_price_scale;
        let prev_order_qty = next.order_qty;
        let prev_limit_px = next.limit_px;
        let prev_stop_px = next.stop_px;
        let prev_display_qty = next.display_qty;
        let prev_min_qty = next.min_qty;
        let prev_price_spec = next.price_spec;
        let prev_expire_at = next.expire_at;
        let prev_closure = next.closure;
        let prev_closure_source = next.closure_source;
        let was_closed = prev_closure.is_closed();
        let was_filled = !was_closed && prev_eff_leaves == RawQty::ZERO && prev_eff_cum.get() > 0;
        let was_timer_active = !was_closed && !was_filled && prev_expire_at.is_some();
        let was_closed_venue =
            next.closure.is_closed() && next.closure_source == Some(ClosureSource::VenueFact);
        let was_aon = next.exec_inst.is_all_or_none();
        let was_overfilled = scaled_cmp_i64(
            next.cum_accounted.get(),
            next.acct_qty_scale,
            next.order_qty.get(),
            next.accepted_qty_scale,
        ) == Ordering::Greater;

        // Accounting scale widening for snapshot.cum_qty / snapshot.leaves_qty (only when genuinely required).
        let mut preferred_q_scale = preferred_acct_qty_scale(next.acct_qty_scale, snapshot.cum_qty);
        let mut minimal_q_scale = minimal_acct_qty_scale(next.acct_qty_scale, snapshot.cum_qty);
        if let Some(rl) = snapshot.leaves_qty {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rl);
            minimal_q_scale = minimal_acct_qty_scale(minimal_q_scale, rl);
        }
        let try_widen =
            |target_q_scale: u8| -> Result<(OrderState, u8, RawQty, Option<RawQty>), MathError> {
                let mut cand = next;
                let q_delta = target_q_scale - cand.acct_qty_scale;
                if q_delta > 0 {
                    self.ledger
                        .preflight_widen_order_execs(key.slot_index(), q_delta)?;
                    if target_q_scale > snapshot.order_qty.scale() {
                        let _ = snapshot.order_qty.widen_to(target_q_scale)?;
                    }
                    if target_q_scale > cand.accepted_qty_scale {
                        let _ = cand
                            .order_qty
                            .checked_widen(target_q_scale - cand.accepted_qty_scale)?;
                    }
                    cand.cum_executed = cand.cum_executed.checked_widen(q_delta)?;
                    cand.cum_adjustments =
                        RawQty(cand.cum_adjustments).checked_widen(q_delta)?.get();
                    cand.cum_accounted = cand.cum_accounted.checked_widen(q_delta)?;
                    cand.cum_reported = cand.cum_reported.checked_widen(q_delta)?;
                    cand.cum_baseline = cand.cum_baseline.checked_widen(q_delta)?;
                    cand.notional = cand.notional.checked_widen(q_delta)?;
                    cand.acct_qty_scale = target_q_scale;
                }
                let raw_snap_cum = snapshot.cum_qty.rescale_exact(cand.acct_qty_scale)?;
                let total_snap_cum = cand.cum_baseline.checked_add(raw_snap_cum)?;
                let raw_snap_leaves = match snapshot.leaves_qty {
                    Some(rl) => Some(rl.rescale_exact(cand.acct_qty_scale)?),
                    None => None,
                };
                Ok((cand, q_delta, total_snap_cum, raw_snap_leaves))
            };
        let snap_cum_res = try_widen(preferred_q_scale).or_else(|e| {
            if minimal_q_scale < preferred_q_scale {
                try_widen(minimal_q_scale)
            } else {
                Err(e)
            }
        });
        let (mut next, q_delta, snap_cum, snap_leaves) = match snap_cum_res {
            Ok(v) => v,
            Err(_) => {
                let mut staged = StagedOutputs::new();
                staged.push(ClientOutput::NumericOverflow { order_key: key })?;
                staged.push(ClientOutput::ReconciliationRequired {
                    order_key: key,
                    reason: ReconcileReason::NumericOverflow,
                })?;
                let written = self.flush_outputs(&staged, out_buf)?;
                self.slab.get_mut(key)?.needs_reconciliation = true;
                return Ok(ApplyResult {
                    key: Some(key),
                    outcome: Outcome::Applied,
                    outputs_written: written,
                });
            }
        };

        // Pre-compute widened terms so timer transitions see the exact post-snapshot `expire_at`.
        let mut new_acc_q = next.accepted_qty_scale.max(snapshot.order_qty.scale());
        if let Some(dq) = snapshot.display_qty {
            new_acc_q = new_acc_q.max(dq.scale());
        }
        if let Some(mq) = snapshot.min_qty {
            new_acc_q = new_acc_q.max(mq.scale());
        }
        let mut new_acc_p = next.accepted_price_scale;
        if let Some(lp) = snapshot.limit_px {
            new_acc_p = new_acc_p.max(lp.scale());
        }
        if let Some(sp) = snapshot.stop_px {
            new_acc_p = new_acc_p.max(sp.scale());
        }
        let widened_terms = match (
            snapshot.order_qty.widen_to(new_acc_q),
            snapshot.limit_px.map(|p| p.widen_to(new_acc_p)).transpose(),
            snapshot.stop_px.map(|p| p.widen_to(new_acc_p)).transpose(),
            snapshot
                .display_qty
                .map(|q| q.widen_to(new_acc_q))
                .transpose(),
            snapshot.min_qty.map(|q| q.widen_to(new_acc_q)).transpose(),
        ) {
            (Ok(oq), Ok(lp), Ok(sp), Ok(dq), Ok(mq)) => Some((oq, lp, sp, dq, mq)),
            _ => None,
        };
        let resolved_exp = if widened_terms.is_some()
            && (snapshot.expire_at.is_some() || !next.tif.requires_expire_at())
        {
            snapshot.expire_at
        } else {
            prev_expire_at
        };

        let mut staged = StagedOutputs::new();

        // Converge ack and closure. Timer transitions are derived after applying terms,
        // quantities, and effective lifecycle so `Filled` <-> `PartiallyFilled` snapshots
        // cancel/re-arm expiry timers consistently.
        let was_open = !was_closed;
        let mut reopened_venue_closed = false;
        next.ack = snapshot.ack;
        next.closure = snapshot.closure;
        next.closure_source = if snapshot.closure.is_closed() {
            Some(ClosureSource::VenueFact)
        } else {
            None
        };
        if was_open && snapshot.closure.is_closed() {
            staged.push(ClientOutput::OrderClosed {
                order_key: key,
                closure: snapshot.closure,
                closure_source: ClosureSource::VenueFact,
            })?;
        } else if !was_open && !snapshot.closure.is_closed() {
            if prev_closure_source == Some(ClosureSource::LocalInference) {
                staged.push(ClientOutput::LocalClosureReversed { order_key: key })?;
            } else {
                reopened_venue_closed = true;
                staged.push(ClientOutput::ReconciliationRequired {
                    order_key: key,
                    reason: ReconcileReason::UnexpectedFactOnClosed,
                })?;
            }
        } else if !was_open && snapshot.closure.is_closed() && snapshot.closure != prev_closure {
            staged.push(ClientOutput::OrderClosed {
                order_key: key,
                closure: snapshot.closure,
                closure_source: ClosureSource::VenueFact,
            })?;
        }

        // Exact request-ID pending-slot resolution.
        let mut clear_pc = false;
        let mut clear_pr_retire = false;
        let mut rotate_pr_cl: Option<ClOrdId> = None;

        if let Some(pr) = next.pending_replace {
            if cl_ord_id == Some(pr.req_cl_ord_id) {
                next.pending_replace = None;
                next.active_cl_ord_id = pr.req_cl_ord_id;
                rotate_pr_cl = Some(pr.req_cl_ord_id);
            } else if resolved_replace_req_id == Some(pr.req_cl_ord_id) {
                next.pending_replace = None;
                clear_pr_retire = true;
            }
        }
        if let Some(pc) = next.pending_cancel
            && resolved_cancel_req_id == Some(pc.req_cl_ord_id)
        {
            next.pending_cancel = None;
            clear_pc = true;
        }

        let mut preserved_unmatched_pending = false;
        if snapshot.closure.is_closed() {
            if has_proven_inclusion {
                if next.pending_cancel.take().is_some() {
                    clear_pc = true;
                }
                if next.pending_replace.take().is_some() {
                    clear_pr_retire = true;
                }
            } else if next.pending_cancel.is_some() || next.pending_replace.is_some() {
                preserved_unmatched_pending = true;
            }
        }

        // Converge terms & modifiers.
        if next.ord_type.is_stop_like() {
            next.is_triggered = snapshot.is_triggered;
        }
        let mut invalid_terms_emitted = false;
        if snapshot.exec_inst.has_unknown_bits() {
            staged.push(ClientOutput::UnknownExecInst {
                order_key: key,
                raw_bits: snapshot.exec_inst.bits(),
            })?;
        }
        // `exec_inst` is immutable for the order's life; for an adopted order whose initial
        // flags were unknown (`NONE`), accept the first reported known flags. Otherwise preserve
        // the stored flags and report a conflict once.
        let snap_known_exec_inst = snapshot.exec_inst.bits() & ExecInstFlags::KNOWN_MASK;
        let cur_known_exec_inst = next.exec_inst.bits() & ExecInstFlags::KNOWN_MASK;
        if snap_known_exec_inst != 0 && snap_known_exec_inst != cur_known_exec_inst {
            if next.adopted && cur_known_exec_inst == 0 {
                next.exec_inst =
                    ExecInstFlags::from_bits(next.exec_inst.bits() | snap_known_exec_inst);
            } else if !next.exec_inst_conflict_reported {
                next.exec_inst_conflict_reported = true;
                staged.push(ClientOutput::InvalidTermsForOrdType { order_key: key })?;
                invalid_terms_emitted = true;
            }
        }
        // Likewise, a snapshot with `PriceSpec::None` preserves an existing trailing/peg spec
        // when the broker status query omits it.
        if snapshot.price_spec != PriceSpec::None {
            next.price_spec = snapshot.price_spec;
        }

        if let Some((oq, lp, sp, dq, mq)) = widened_terms {
            next.accepted_qty_scale = new_acc_q;
            next.accepted_price_scale = new_acc_p;
            next.order_qty = oq;
            next.limit_px = lp;
            next.stop_px = sp;
            next.display_qty = dq;
            next.min_qty = mq;
            // Preserve `expire_at` on `Day`/`Gtd` orders when the broker status snapshot omits it.
            next.expire_at = resolved_exp;
        }
        let terms_valid = client_terms_match_ord_type(&next);
        if !invalid_terms_emitted && !terms_valid {
            staged.push(ClientOutput::InvalidTermsForOrdType { order_key: key })?;
            invalid_terms_emitted = true;
        }

        let order_qty_changed = scaled_cmp_i64(
            prev_order_qty.get(),
            orig_acc_scale,
            next.order_qty.get(),
            next.accepted_qty_scale,
        ) != Ordering::Equal;
        let terms_changed = order_qty_changed
            || !opt_scaled_i64_eq(
                prev_limit_px.map(RawPrice::get),
                orig_acc_p_scale,
                next.limit_px.map(RawPrice::get),
                next.accepted_price_scale,
            )
            || !opt_scaled_i64_eq(
                prev_stop_px.map(RawPrice::get),
                orig_acc_p_scale,
                next.stop_px.map(RawPrice::get),
                next.accepted_price_scale,
            )
            || !opt_scaled_i64_eq(
                prev_display_qty.map(RawQty::get),
                orig_acc_scale,
                next.display_qty.map(RawQty::get),
                next.accepted_qty_scale,
            )
            || !opt_scaled_i64_eq(
                prev_min_qty.map(RawQty::get),
                orig_acc_scale,
                next.min_qty.map(RawQty::get),
                next.accepted_qty_scale,
            )
            || prev_price_spec != next.price_spec
            || prev_expire_at != next.expire_at;
        if terms_changed && !invalid_terms_emitted {
            staged.push(ClientOutput::TermsConverged {
                order_key: key,
                order_qty: Qty::try_new(next.order_qty.get(), next.accepted_qty_scale)?,
                limit_px: match next.limit_px {
                    Some(p) => Some(Price::try_new(p.get(), next.accepted_price_scale)?),
                    None => None,
                },
                stop_px: match next.stop_px {
                    Some(p) => Some(Price::try_new(p.get(), next.accepted_price_scale)?),
                    None => None,
                },
                expire_at: next.expire_at,
            })?;
        }

        // Compute once-only LevelAdjusted delta.
        let delta = snap_cum
            .get()
            .checked_sub(next.cum_accounted.get())
            .ok_or_else(|| OrdstateError::overflow("snapshot.cum_qty - cum_accounted"))?;
        if delta != 0 {
            next.cum_adjustments = next
                .cum_adjustments
                .checked_add(delta)
                .ok_or_else(|| OrdstateError::overflow("cum_adjustments + delta"))?;
            next.cum_accounted = snap_cum;
            staged.push(ClientOutput::LevelAdjusted {
                order_key: key,
                delta_qty: delta,
                qty_scale: next.acct_qty_scale,
                reported_avg_px: snapshot.avg_px,
            })?;
        }
        next.cum_reported = snap_cum;
        let conflicting_zero_leaves = !next.closure.is_closed()
            && snap_leaves == Some(RawQty::ZERO)
            && scaled_cmp_i64(
                snap_cum.get(),
                next.acct_qty_scale,
                next.order_qty.get(),
                next.accepted_qty_scale,
            ) == Ordering::Less;
        next.reported_leaves = if conflicting_zero_leaves {
            None
        } else {
            snap_leaves
        };
        next.reported_avg_px = snapshot.avg_px;

        // Anchor cutover / unbounded_anchor & latch history_incomplete before computing
        // post-snapshot effective quantities so AON partial-closure checks see the snapshot's
        // authoritative cum_accounted rather than stale pre-snapshot cum_executed (#161).
        if let Some(b) = snapshot.obs_boundary {
            next.cutover = Some(b);
            next.unbounded_anchor = false;
            next.export_boundary_uncertified = false;
            next.last_exec_boundary = Some(b);
            next.last_snapshot_boundary = Some(b);
            next.last_lifecycle_boundary = Some(b);
            next.last_terms_boundary = Some(b);
        } else {
            next.unbounded_anchor = true;
            next.export_boundary_uncertified = true;
            if cutover_proven {
                next.cutover = None;
            }
        }
        next.history_incomplete = true;
        next.needs_reconciliation =
            preserved_unmatched_pending || conflicting_zero_leaves || reopened_venue_closed;

        let closed_now = snapshot.closure.is_closed() && !was_closed_venue;
        let (new_eff_cum, new_eff_leaves) = next.client_effective_quantities();
        let now_closed = next.closure.is_closed();
        let now_filled = !now_closed && new_eff_leaves == RawQty::ZERO && new_eff_cum.get() > 0;
        let now_timer_active = !now_closed && !now_filled && next.expire_at.is_some();
        if was_timer_active && !now_timer_active {
            let old_rev = next.deadline_rev;
            if !now_closed && !now_filled {
                next.deadline_rev = old_rev.checked_next()?;
            }
            staged.push(ClientOutput::CancelTimer {
                order_key: key,
                deadline_rev: old_rev,
            })?;
        } else if !was_timer_active && now_timer_active {
            if let Some(exp) = next.expire_at {
                next.deadline_rev = next.deadline_rev.checked_next()?;
                staged.push(ClientOutput::ScheduleTimer {
                    order_key: key,
                    deadline_rev: next.deadline_rev,
                    expire_at: exp,
                })?;
            }
        } else if was_timer_active
            && now_timer_active
            && next.expire_at != prev_expire_at
            && let Some(exp) = next.expire_at
        {
            let old_rev = next.deadline_rev;
            next.deadline_rev = old_rev.checked_next()?;
            staged.push(ClientOutput::CancelTimer {
                order_key: key,
                deadline_rev: old_rev,
            })?;
            staged.push(ClientOutput::ScheduleTimer {
                order_key: key,
                deadline_rev: next.deadline_rev,
                expire_at: exp,
            })?;
        }
        let eff_cum_changed = scaled_cmp_i64(
            prev_eff_cum.get(),
            orig_acct_scale,
            new_eff_cum.get(),
            next.acct_qty_scale,
        ) != Ordering::Equal;
        let aon_learned = !was_aon && next.exec_inst.is_all_or_none();
        if closed_now || eff_cum_changed || order_qty_changed || aon_learned {
            maybe_push_aon_partial_closure(key, &next, &mut staged)?;
        }

        let is_overfilled = scaled_cmp_i64(
            next.cum_accounted.get(),
            next.acct_qty_scale,
            next.order_qty.get(),
            next.accepted_qty_scale,
        ) == Ordering::Greater;
        if is_overfilled && (!was_overfilled || eff_cum_changed || order_qty_changed) {
            staged.push(ClientOutput::Overfill {
                order_key: key,
                cum_qty: Qty::try_new(next.cum_accounted.get(), next.acct_qty_scale)?,
                order_qty: Qty::try_new(next.order_qty.get(), next.accepted_qty_scale)?,
            })?;
        }

        if conflicting_zero_leaves {
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::ConflictingCorrection,
            })?;
        }

        if preserved_unmatched_pending {
            staged.push(ClientOutput::QueryOrder {
                order_key: key,
                reason: QueryReason::ReconciliationRequired,
            })?;
        }

        if let Some(rs) = snapshot.reported_status
            && rs.to_ord_status().is_none()
        {
            staged.push(ClientOutput::UnsupportedStatus {
                order_key: key,
                fix_byte: rs.fix_byte(),
            })?;
        }

        let preflight_hit =
            self.preflight_fact_aliases(key, &mut next, cl_ord_id, venue_order_id, &mut staged)?;
        let written = self.flush_outputs(&staged, out_buf)?;
        let commit_hit = self.commit_fact_aliases(key, &mut next, cl_ord_id, venue_order_id);
        debug_assert_eq!(preflight_hit, commit_hit);
        if has_proven_inclusion {
            if let Some(vid) = venue_order_id
                && next.active_venue_order_id != Some(vid)
                && self.aliases.bind_venue_order_id(key, vid).is_ok()
            {
                next.active_venue_order_id = Some(vid);
            }
            if let Some(cid) = cl_ord_id
                && rotate_pr_cl.is_none()
                && next.active_cl_ord_id != cid
                && self.aliases.rotate_active_cl_ord_id(key, cid).is_ok()
            {
                next.active_cl_ord_id = cid;
            }
        }

        // Commit widening, pending alias updates, and mark ALL existing ExecEntry rows untrusted!
        if q_delta > 0 {
            self.ledger
                .commit_widen_order_execs(key.slot_index(), q_delta);
        }
        if let Some(rot_cl) = rotate_pr_cl {
            let _ = self.aliases.rotate_active_cl_ord_id(key, rot_cl);
        }
        if clear_pr_retire {
            self.aliases.retire_pending_replace(key);
        }
        if clear_pc {
            self.aliases.retire_pending_cancel(key);
        }
        self.ledger
            .mark_order_pre_anchor_untrusted(key.slot_index());
        *self.slab.get_mut(key)? = next;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_adopt_order(
        &mut self,
        cl_ord_id: Option<ClOrdId>,
        venue_order_id: Option<VenueOrderId>,
        instrument_id: InstrumentId,
        snapshot: OrderSnapshot,
        user_data: UserData,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        if cl_ord_id.is_none() && venue_order_id.is_none() {
            return Err(OrdstateError::validation(
                "adopt_order requires cl_ord_id or venue_order_id",
            ));
        }
        if snapshot.tif.requires_expire_at() && snapshot.expire_at.is_none() {
            return Err(OrdstateError::validation(
                "adopt_order day/gtd requires expire_at",
            ));
        }

        let spec_scale = match snapshot.price_spec {
            PriceSpec::None => 0,
            PriceSpec::Trail(t) => {
                let off = match t.offset {
                    crate::types::modifiers::TrailOffset::Absolute(p) => p.scale(),
                    crate::types::modifiers::TrailOffset::Bps(_) => 0,
                };
                off.max(t.limit_offset.map_or(0, Price::scale))
            }
            PriceSpec::Peg(p) => p.offset.map_or(0, Price::scale),
        };
        let p_scale = snapshot
            .limit_px
            .map_or(0, Price::scale)
            .max(snapshot.stop_px.map_or(0, Price::scale))
            .max(spec_scale);
        let acct_p_scale = p_scale.max(snapshot.avg_px.map_or(0, Price::scale));
        let mut preferred_q_scale = snapshot
            .order_qty
            .scale()
            .max(snapshot.display_qty.map_or(0, NonZeroQty::scale))
            .max(snapshot.min_qty.map_or(0, NonZeroQty::scale));
        preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, snapshot.cum_qty);
        if let Some(rl) = snapshot.leaves_qty {
            preferred_q_scale = preferred_acct_qty_scale(preferred_q_scale, rl);
        }
        let minimal_base_q_scale = snapshot
            .order_qty
            .as_qty()
            .minimal_scale()
            .max(snapshot.cum_qty.minimal_scale())
            .max(
                snapshot
                    .display_qty
                    .map_or(0, |q| q.as_qty().minimal_scale()),
            )
            .max(snapshot.min_qty.map_or(0, |q| q.as_qty().minimal_scale()));
        let minimal_q_scale = snapshot.leaves_qty.map_or(minimal_base_q_scale, |rl| {
            minimal_base_q_scale.max(rl.minimal_scale())
        });

        #[allow(clippy::type_complexity)]
        let try_adopt_scale = |target_q: u8,
                               require_leaves: bool|
         -> Result<
            (
                u8,
                RawQty,
                RawQty,
                Option<RawQty>,
                Option<RawQty>,
                Option<RawQty>,
            ),
            MathError,
        > {
            let rq = snapshot.order_qty.as_qty().rescale_exact(target_q)?;
            let rc = snapshot.cum_qty.rescale_exact(target_q)?;
            let rd = snapshot
                .display_qty
                .and_then(|q| q.as_qty().rescale_exact(target_q).ok());
            let rm = snapshot
                .min_qty
                .and_then(|q| q.as_qty().rescale_exact(target_q).ok());
            let rl = match snapshot.leaves_qty {
                Some(leaves) if require_leaves => Some(leaves.rescale_exact(target_q)?),
                Some(leaves) => leaves.rescale_exact(target_q).ok(),
                None => None,
            };
            Ok((target_q, rq, rc, rd, rm, rl))
        };

        let (q_scale, raw_qty, raw_cum, raw_display, raw_min, raw_leaves) =
            try_adopt_scale(preferred_q_scale, true)
                .or_else(|e| {
                    if minimal_q_scale < preferred_q_scale {
                        try_adopt_scale(minimal_q_scale, true)
                    } else {
                        Err(e)
                    }
                })
                .or_else(|e| {
                    if minimal_base_q_scale < minimal_q_scale {
                        try_adopt_scale(minimal_base_q_scale, false)
                    } else {
                        Err(e)
                    }
                })?;
        let raw_limit = snapshot.limit_px.map(|p| p.widen_to(p_scale)).transpose()?;
        let raw_stop = snapshot.stop_px.map(|p| p.widen_to(p_scale)).transpose()?;

        if let Some(cl) = cl_ord_id
            && self.aliases.resolve_cl_ord_id(&cl).is_some()
        {
            return Err(StorageError::DuplicateClOrdId.into());
        }
        if let Some(vid) = venue_order_id
            && self.aliases.resolve_venue_order_id(&vid).is_some()
        {
            return Err(StorageError::DuplicateVenueOrderId.into());
        }
        if !self.slab.has_capacity() {
            return Err(StorageError::CapacityExceeded {
                resource: "order_slab",
            }
            .into());
        }
        if cl_ord_id.is_some() && !self.aliases.has_cl_capacity(1) {
            return Err(StorageError::CapacityExceeded {
                resource: "cl_ord_id_index",
            }
            .into());
        }
        if venue_order_id.is_some() && !self.aliases.has_venue_capacity(1) {
            return Err(StorageError::CapacityExceeded {
                resource: "venue_order_id_index",
            }
            .into());
        }

        let needs_timer = !snapshot.closure.is_closed() && snapshot.expire_at.is_some();
        let has_unknown_exec_inst = snapshot.exec_inst.has_unknown_bits();
        let has_invalid_terms = validate_order_terms(
            snapshot.ord_type,
            snapshot.tif,
            snapshot.is_triggered && snapshot.ord_type.is_stop_like(),
            ExecInstFlags::from_bits(snapshot.exec_inst.bits() & ExecInstFlags::KNOWN_MASK),
            raw_qty,
            raw_limit,
            raw_stop,
            raw_display,
            raw_min,
            snapshot.price_spec,
            snapshot.expire_at,
            p_scale,
            true,
        )
        .is_err();
        let has_aon_partial_closure = snapshot.exec_inst.is_all_or_none()
            && snapshot.closure.is_closed()
            && raw_cum.get() > 0
            && raw_cum.get() < raw_qty.get();
        let has_overfill = raw_cum > raw_qty;
        let conflicting_zero_leaves =
            !snapshot.closure.is_closed() && raw_leaves == Some(RawQty::ZERO) && raw_cum < raw_qty;
        let req_outputs = 1
            + usize::from(needs_timer && !self.suppress_side_effects)
            + usize::from(has_unknown_exec_inst)
            + usize::from(has_invalid_terms)
            + usize::from(has_aon_partial_closure)
            + usize::from(has_overfill)
            + usize::from(conflicting_zero_leaves);
        if out_buf.len() < req_outputs {
            return Err(StorageError::BufferTooSmall {
                outputs_required: req_outputs,
                arena_required: 0,
            }
            .into());
        }

        let active_cl = cl_ord_id.unwrap_or_else(|| {
            ClOrdId::from_ext_id(
                ExtId::try_from_bytes(&[]).unwrap_or_else(|_| *instrument_id.as_ext_id()),
            )
        });

        let order = OrderState {
            ack: snapshot.ack,
            closure: snapshot.closure,
            closure_source: if snapshot.closure.is_closed() {
                Some(ClosureSource::VenueFact)
            } else {
                None
            },
            instrument_id,
            side: snapshot.side,
            ord_type: snapshot.ord_type,
            tif: snapshot.tif,
            term_price_scale: p_scale,
            term_qty_scale: q_scale,
            accepted_price_scale: p_scale,
            accepted_qty_scale: q_scale,
            order_qty: raw_qty,
            limit_px: raw_limit,
            stop_px: raw_stop,
            expire_at: snapshot.expire_at,
            deadline_rev: DeadlineRev::INITIAL,
            is_triggered: snapshot.is_triggered && snapshot.ord_type.is_stop_like(),
            exec_inst: snapshot.exec_inst,
            display_qty: raw_display,
            min_qty: raw_min,
            price_spec: snapshot.price_spec,
            last_restate_rev: 0,
            acct_price_scale: acct_p_scale,
            acct_qty_scale: q_scale,
            cum_executed: RawQty::ZERO,
            cum_adjustments: raw_cum.get(),
            cum_accounted: raw_cum,
            notional: RawNotional::ZERO,
            cum_reported: raw_cum,
            reported_leaves: if conflicting_zero_leaves {
                None
            } else {
                raw_leaves
            },
            reported_avg_px: snapshot.avg_px,
            pending_cancel: None,
            pending_replace: None,
            needs_reconciliation: conflicting_zero_leaves,
            history_incomplete: true,
            unbounded_anchor: snapshot.obs_boundary.is_none(),
            adopted: true,
            exec_inst_conflict_reported: false,
            export_boundary_uncertified: false,
            cutover: snapshot.obs_boundary,
            last_exec_boundary: snapshot.obs_boundary,
            last_lifecycle_boundary: snapshot.obs_boundary,
            last_terms_boundary: snapshot.obs_boundary,
            last_snapshot_boundary: snapshot.obs_boundary,
            active_cl_ord_id: active_cl,
            active_venue_order_id: venue_order_id,
            cum_baseline: RawQty::ZERO,
            cum_baseline_reset_boundary: None,
            user_data,
        };

        let key = self.slab.alloc(order)?;
        if let Some(cl) = cl_ord_id {
            self.aliases.bind_initial_cl_ord_id(key, cl)?;
        }
        if let Some(vid) = venue_order_id {
            self.aliases.bind_venue_order_id(key, vid)?;
        }

        let mut staged = StagedOutputs::new();
        staged.push(ClientOutput::OrderAdopted { order_key: key })?;
        if has_unknown_exec_inst {
            staged.push(ClientOutput::UnknownExecInst {
                order_key: key,
                raw_bits: snapshot.exec_inst.bits(),
            })?;
        }
        if has_invalid_terms {
            staged.push(ClientOutput::InvalidTermsForOrdType { order_key: key })?;
        }
        if needs_timer && let Some(exp) = snapshot.expire_at {
            staged.push(ClientOutput::ScheduleTimer {
                order_key: key,
                deadline_rev: DeadlineRev::INITIAL,
                expire_at: exp,
            })?;
        }
        if has_aon_partial_closure {
            maybe_push_aon_partial_closure(key, &order, &mut staged)?;
        }
        if has_overfill {
            staged.push(ClientOutput::Overfill {
                order_key: key,
                cum_qty: Qty::try_new(raw_cum.get(), q_scale)?,
                order_qty: Qty::try_new(raw_qty.get(), q_scale)?,
            })?;
        }
        if conflicting_zero_leaves {
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::ConflictingCorrection,
            })?;
        }
        let written = self.flush_outputs(&staged, out_buf)?;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_client_timer(
        &self,
        key: OrderKey,
        deadline_rev: DeadlineRev,
        now: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let order = self.slab.get(key)?;
        if order.closure.is_closed() {
            return Ok(ApplyResult {
                key: Some(key),
                outcome: Outcome::Ignored(IgnoreReason::AlreadyTerminal),
                outputs_written: 0,
            });
        }
        let (cum, leaves) = order.client_effective_quantities();
        if leaves.get() == 0 && cum.get() > 0 {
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
        staged.push(ClientOutput::QueryOrder {
            order_key: key,
            reason: QueryReason::ExpiryOverdue,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn on_client_purge(
        &mut self,
        key: OrderKey,
        confirm_discard_history: bool,
        _ts: Timestamp,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let order = self.slab.get(key)?;
        if !order.is_client_terminal() {
            return Err(TransitionError::OrderNotTerminal.into());
        }
        if !confirm_discard_history {
            return Err(TransitionError::PurgeUnconfirmed.into());
        }

        let mut staged = StagedOutputs::new();
        staged.push(ClientOutput::OrderPurged { order_key: key })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        self.slab.remove(key)?;
        self.aliases.purge_order(key);
        self.ledger.purge_order(key);

        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Applied,
            outputs_written: written,
        })
    }

    fn emit_uncertain(
        &mut self,
        key: OrderKey,
        uncertain: UncertainReason,
        reconcile: ReconcileReason,
        out_buf: &mut [Option<ClientOutput>],
    ) -> Result<ApplyResult, OrdstateError> {
        let mut staged = StagedOutputs::new();
        staged.push(ClientOutput::ReconciliationRequired {
            order_key: key,
            reason: reconcile,
        })?;
        staged.push(ClientOutput::QueryOrder {
            order_key: key,
            reason: QueryReason::ReconciliationRequired,
        })?;
        let written = self.flush_outputs(&staged, out_buf)?;

        if let Ok(o) = self.slab.get_mut(key) {
            o.needs_reconciliation = true;
        }
        Ok(ApplyResult {
            key: Some(key),
            outcome: Outcome::Uncertain(uncertain),
            outputs_written: written,
        })
    }
}

fn apply_correction_reported_status(
    key: OrderKey,
    next: &mut OrderState,
    wm: WatermarkOrder,
    reported_status: Option<ReportedStatus>,
    reported_leaves: Option<Qty>,
    staged: &mut StagedOutputs<ClientOutput>,
) -> Result<(bool, bool), OrdstateError> {
    let mut had_pc = false;
    let mut had_pr = false;
    if let Some(rs) = reported_status {
        match rs.to_ord_status() {
            None => {
                staged.push(ClientOutput::UnsupportedStatus {
                    order_key: key,
                    fix_byte: rs.fix_byte(),
                })?;
            }
            Some(OrdStatus::Canceled | OrdStatus::Expired | OrdStatus::Rejected)
                if wm != WatermarkOrder::Stale && !next.closure.is_closed() =>
            {
                let new_closure = match rs.to_ord_status() {
                    Some(OrdStatus::Canceled) => ClosureState::Canceled,
                    Some(OrdStatus::Expired) => ClosureState::Expired,
                    _ => ClosureState::Rejected,
                };
                had_pc = next.pending_cancel.take().is_some();
                had_pr = next.pending_replace.take().is_some();
                next.closure = new_closure;
                next.closure_source = Some(ClosureSource::VenueFact);
                if next.expire_at.is_some() {
                    staged.push(ClientOutput::CancelTimer {
                        order_key: key,
                        deadline_rev: next.deadline_rev,
                    })?;
                }
                staged.push(ClientOutput::OrderClosed {
                    order_key: key,
                    closure: new_closure,
                    closure_source: ClosureSource::VenueFact,
                })?;
            }
            Some(OrdStatus::New | OrdStatus::PartiallyFilled)
                if wm == WatermarkOrder::ApplyFull
                    && next.closure.is_closed()
                    && reported_leaves.is_some_and(|rl| rl.mantissa() > 0) =>
            {
                next.closure = ClosureState::Open;
                next.closure_source = None;
                next.needs_reconciliation = true;
                staged.push(ClientOutput::ReconciliationRequired {
                    order_key: key,
                    reason: ReconcileReason::UnexpectedFactOnClosed,
                })?;
                if let Some(exp) = next.expire_at {
                    next.deadline_rev = next.deadline_rev.checked_next()?;
                    staged.push(ClientOutput::ScheduleTimer {
                        order_key: key,
                        deadline_rev: next.deadline_rev,
                        expire_at: exp,
                    })?;
                }
            }
            _ => {}
        }
    }

    // Any non-closing correction/bust with zero leaves while effective cum < order_qty
    // (including missing status, active statuses, `Filled`, or an unknown status byte)
    // contradicts the order quantity and must not mark an open order as purgeable (#153, #157, #161).
    if wm != WatermarkOrder::Stale
        && !next.closure.is_closed()
        && reported_leaves.is_some_and(|rl| rl.mantissa() == 0)
    {
        let (eff_cum, _) = next.client_effective_quantities();
        if scaled_cmp_i64(
            eff_cum.get(),
            next.acct_qty_scale,
            next.order_qty.get(),
            next.accepted_qty_scale,
        ) == Ordering::Less
        {
            if next.reported_leaves == Some(RawQty::ZERO) {
                next.reported_leaves = None;
            }
            next.needs_reconciliation = true;
            staged.push(ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::ConflictingCorrection,
            })?;
        }
    }

    Ok((had_pc, had_pr))
}

#[inline]
fn client_terms_match_ord_type(order: &OrderState) -> bool {
    validate_order_terms(
        order.ord_type,
        order.tif,
        order.is_triggered,
        ExecInstFlags::from_bits(order.exec_inst.bits() & ExecInstFlags::KNOWN_MASK),
        order.order_qty,
        order.limit_px,
        order.stop_px,
        order.display_qty,
        order.min_qty,
        order.price_spec,
        order.expire_at,
        order.accepted_price_scale,
        true,
    )
    .is_ok()
}

#[inline]
fn is_pre_cutover(cutover: Option<ObsBoundary>, obs: Option<ObsBoundary>) -> bool {
    match (cutover, obs) {
        (Some(c), Some(b)) => matches!(b.cmp_in_epoch(c), Some(Ordering::Less | Ordering::Equal)),
        _ => false,
    }
}

/// Exact comparison of `baseline (at acct_scale) + venue_qty` against `target (at acct_scale)`.
///
/// Uses `i128` scaling so valid fixed-point quantities (`scale <= 12`) never overflow.
#[inline]
fn cmp_with_baseline(baseline: RawQty, venue_qty: Qty, target: RawQty, acct_scale: u8) -> Ordering {
    let cmp_scale = acct_scale.max(venue_qty.scale());
    let f_acct = pow10_i128(cmp_scale - acct_scale).unwrap_or(1);
    let f_venue = pow10_i128(cmp_scale - venue_qty.scale()).unwrap_or(1);
    let lhs = i128::from(baseline.get()) * f_acct + i128::from(venue_qty.mantissa()) * f_venue;
    let rhs = i128::from(target.get()) * f_acct;
    lhs.cmp(&rhs)
}

/// Returns `max(cum_reported - cum_accounted, 0)` at the shared accounting scale.
#[inline]
const fn missing_qty_raw(cum_reported: RawQty, cum_accounted: RawQty) -> RawQty {
    if cum_reported.get() > cum_accounted.get() {
        RawQty(cum_reported.get() - cum_accounted.get())
    } else {
        RawQty::ZERO
    }
}

#[inline]
fn opt_scaled_i64_eq(a: Option<i64>, a_scale: u8, b: Option<i64>, b_scale: u8) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(av), Some(bv)) => scaled_cmp_i64(av, a_scale, bv, b_scale) == Ordering::Equal,
        _ => false,
    }
}

/// Emits [`ClientOutput::AllOrNonePartialClosure`] if `order` is a closed all-or-none order
/// whose effective cumulative executed quantity is strictly between `0` and `order_qty`,
/// comparing across accepted and accounting scales via exact `i128` arithmetic.
fn maybe_push_aon_partial_closure(
    key: OrderKey,
    order: &OrderState,
    staged: &mut StagedOutputs<ClientOutput>,
) -> Result<(), OrdstateError> {
    if !order.exec_inst.is_all_or_none() || !order.closure.is_closed() {
        return Ok(());
    }
    let (eff_cum, _) = order.client_effective_quantities();
    if eff_cum.get() > 0
        && scaled_cmp_i64(
            eff_cum.get(),
            order.acct_qty_scale,
            order.order_qty.get(),
            order.accepted_qty_scale,
        ) == Ordering::Less
    {
        let oq = match order.order_qty_at_acct_scale() {
            Some(oq) => Qty::try_new(oq.get(), order.acct_qty_scale)?,
            None => Qty::try_new(order.order_qty.get(), order.accepted_qty_scale)?,
        };
        staged.push(ClientOutput::AllOrNonePartialClosure {
            order_key: key,
            cum_qty: Qty::try_new(eff_cum.get(), order.acct_qty_scale)?,
            order_qty: oq,
        })?;
    }
    Ok(())
}

/// Computes the preferred target accounting quantity scale for an incoming quantity.
///
/// If `qty` fits losslessly at `acct_scale`, `acct_scale` is preserved without widening;
/// otherwise widens to `qty.scale()` so the broker's reported wire precision (e.g., `0.50`
/// at scale 2) is preserved when representable.
#[inline]
const fn preferred_acct_qty_scale(acct_scale: u8, qty: Qty) -> u8 {
    if qty.scale() <= acct_scale || qty.minimal_scale() <= acct_scale {
        acct_scale
    } else {
        qty.scale()
    }
}

/// Computes the minimal lossless target accounting quantity scale for an incoming quantity.
///
/// Used as a fallback when widening to `qty.scale()` would overflow `i64` (e.g. a large order
/// receiving `0.5` encoded with 12 wire decimals).
#[inline]
const fn minimal_acct_qty_scale(acct_scale: u8, qty: Qty) -> u8 {
    if qty.scale() <= acct_scale {
        return acct_scale;
    }
    let min_s = qty.minimal_scale();
    if min_s > acct_scale {
        min_s
    } else {
        acct_scale
    }
}
