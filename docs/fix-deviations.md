# FIX 4.4 Semantics and Documented Deviations

This document specifies how `ordstate` maps FIX 4.4 Vol. 4 Appendix D order state
transitions (`OrdStatus` tag 39 and `ExecType` tag 150) onto its orthogonal product
state, together with every intentional deviation.

## 1. `OrdStatus` (Tag 39) Precedence

`ordstate` projects `OrdStatus` as a total function of the orthogonal product state
(`ack`, `closure`, `pending_cancel`, `pending_replace`, `cum_qty`, `order_qty`).
The first matching guard determines the projected status:

| Priority | Condition | Projected `OrdStatus` | FIX Tag 39 |
|---|---|---|---|
| 1 | `closure == Rejected` | `Rejected` | `'8'` |
| 2 | `closure == Canceled` | `Canceled` | `'4'` |
| 3 | `closure == Expired` | `Expired` | `'C'` |
| 4 | `pending_cancel.is_some()` | `PendingCancel` | `'6'` |
| 5 | `pending_replace.is_some()` | `PendingReplace` | `'E'` |
| 6 | `cum_qty >= order_qty` (while `closure == Open`) | `Filled` | `'2'` |
| 7 | `ack == PendingNew` and `cum_qty == 0` | `PendingNew` | `'A'` |
| 8 | `cum_qty > 0` (and `< order_qty`) | `PartiallyFilled` | `'1'` |
| 9 | Otherwise (`ack == Acked`, `cum_qty == 0`, `closure == Open`) | `New` | `'0'` |

### Precedence Notes vs FIX 4.4 Appendix D

- **Pending cancel / pending replace over partial or full fill:** In FIX 4.4 Appendix D
  (scenarios D19, D21, D26, D29, D31), an in-flight cancel or replace request takes
  precedence over `PartiallyFilled` and `New` until resolved. While a cancel or replace
  is still pending and a fill arrives that brings `cum_qty == order_qty`, `ordstate`
  keeps `PendingCancel` / `PendingReplace` until the engine resolves the pending
  request (either rejecting it as `TooLateToCancel` / `UnknownOrder`, which immediately
  projects `Filled`, or closing the order).
- **Cancel over replace:** When both a cancel and a replace request are simultaneously
  in flight, `PendingCancel` (`'6'`) has higher priority than `PendingReplace` (`'E'`),
  matching FIX 4.4 Appendix D priority ordering (`PendingCancel` > `PendingReplace`).
- **Pre-ack partial fill:** If a fill arrives while `ack == PendingNew` (reordered
  venue messages on the client side), `cum_qty > 0` projects `PartiallyFilled` (`'1'`)
  or `Filled` (`'2'`) rather than hiding executed quantity behind `PendingNew`.

## 2. Reopen by Replace or Trade Bust

- **Replace raising quantity after full fill:** In FIX 4.4 Appendix D (scenario D34),
  a replace request that increases `order_qty` above `cum_qty` on a filled order is
  rejected by most venues unless explicitly supported. `ordstate` rejects replaces on
  filled orders on the venue side; on the client side, if an authoritative broker
  reports a valid replace raising `order_qty` above `cum_qty`, `closure` remains `Open`
  and projected status becomes `PartiallyFilled`.
- **Trade bust / cancel after full fill:** A post-fill trade bust (`ExecType = 'H'`)
  that reduces `cum_qty` below `order_qty` while `closure == Open` naturally reopens
  the order to `PartiallyFilled` or `New` without a special-case status override.

## 3. Stop-Order Triggering and Tag 150 (`ExecType`)

- FIX 4.4 does not define a dedicated `ExecType` value for stop triggering; venues
  typically emit `ExecType = 'D'` (`Restated`, with `ExecRestatementReason`) or proceed
  directly to execution reports.
- On the venue side, `ordstate` models stop activation via an explicit `EngineTriggerStop`
  input (rejecting fills against an untriggered stop order and rejecting `stop_px`
  modifications after trigger). Plain `Stop` / `StopLimit` orders trigger silently
  (emitting `StopTriggered` only), while `TrailingStop` / `TrailingStopLimit` orders
  emit both `StopTriggered` and `EmitExecReport(Restated, ExecRestatementReason::TriggerActivated)`
  carrying the locked `stop_px` and activated `limit_px`.
- Trailing stop price updates before trigger are modeled via `EngineRestate` with a
  strictly positive per-order monotonic `restate_rev` counter.
- On the client side, `OnRestated` (`ExecType = 'D'`) updates accepted terms and
  latches `is_triggered = true` (forward-only under the unified rollback guard) when
  `triggered == true` or `restatement_reason == TriggerActivated`.

## 4. Documented Deviations from Strict FIX 4.4

1. **No `Stopped` (`'7'`), `Suspended` (`'9'`), `Calculated` (`'B'`), or `DoneForDay` (`'3'`) as core lifecycle states:**
   `ordstate` models core order lifecycle states only; non-core venue statuses reported
   on the wire are preserved as raw `ReportedStatus(u8)` bytes on client facts without
   expanding the core product state.
2. **Client-side overfill handling:** A structurally valid broker execution whose
   cumulative quantity exceeds `order_qty` is applied on the client side (preserving
   broker truth) and surfaces an explicit `Overfill` anomaly rather than rejecting the
   broker fact. On the venue side, overfills are rejected as typed errors leaving state
   unchanged.
3. **Orthogonal trade correction accounting:** Trade cancels (`ExecType = 'H'`) and
   trade corrects (`ExecType = 'G'`) operate against a bounded execution ledger and
   freshness barrier so out-of-order reports and authoritative snapshots never double-count
   executed quantity.
4. **Trailing stops, pegged orders, and execution modifiers (`v0.2`):**
   - `OrdType::Pegged` maps to FIX 4.4 `OrdType(40) = 'P'` with `PegDifference(211)` and
     `ExecInst(18)` (`'R'` Primary, `'P'` Market, `'M'` Midpoint, `'L'` Last).
   - `OrdType::TrailingStop` and `OrdType::TrailingStopLimit` have no single FIX 4.4
     `OrdType(40)` byte (`OrdType::to_fix_byte()` returns `None`; adapters map them via
     `ExecInst(18) = 'a'` or FIX 5.0 `PegPriceType(1094) = 8`).
   - `TimeInForce::AtTheOpen` (`'2'`) and `TimeInForce::AtTheClose` (`'7'`) map directly
     to FIX 4.4 tag 59; optional `expire_at` represents effective order expiry, never
     the auction admission cutoff.
   - `ExecInstFlags::POST_ONLY` (adapter policy: commonly FIX 4.4 `ExecInst(18) = '6'`)
     and `ExecInstFlags::ALL_OR_NONE` (`ExecInst(18) = 'G'`), along with `MaxFloor(111)`
     (`display_qty`) and `MinQty(110)` (`min_qty`), are modeled as orthogonal order terms.
     `ALL_OR_NONE` enforces the same partial-closure guard as `Fok` on `VenueRegistry`
     (allowing multi-print atomic fills) and emits `AllOrNonePartialClosure` on `ClientRegistry`.
5. **Broker `OrdStatus(39)` on trade busts and corrections (`OnTradeCancel` / `OnTradeCorrect`):**
   - Adapters **should always pass `reported_status`** (`OrdStatus` tag 39) on
     `OnTradeCancel` and `OnTradeCorrect` so `ClientRegistry` can close the order
     deterministically when a bust/correction transitions an order to `Canceled`, `Expired`,
     or `Rejected` (for example, a busted `Fok` fill).
   - If `reported_status` is omitted (`None`) while `reported_leaves == Some(0)` on an
     unfilled open order, `ClientRegistry` cannot infer the terminal closure state and
     flags `needs_reconciliation = true` with `ReconciliationRequired(ConflictingCorrection)`.
6. **Omitted fields in `OnOrderSnapshot`:**
   - Broker REST/status snapshots frequently omit immutable or order-type-specific fields.
     `ClientRegistry::on_order_snapshot` treats `exec_inst == ExecInstFlags::NONE`,
     `price_spec == PriceSpec::None`, and `expire_at == None` (on `Day`/`Gtd` orders) as
     *not reported* and preserves the stored order values rather than erasing them.
   - `exec_inst` is immutable for the lifetime of an order; adapters using `AdoptOrder`
     should populate any known `exec_inst` flags at adoption time.
7. **Venue down-replace below `cum_executed` and subsequent reopening bust:**
   - When `VenueRegistry` accepts a replace whose `new_qty <= cum_executed`
     (`EngineAcceptReplace`), `order_qty` is clamped to `cum_executed` and the order
     immediately transitions to `Filled` (`leaves_qty = 0`), matching standard FIX 4.4
     Appendix D practice (scenarios D24/D25).
   - The pre-clamp requested quantity is not retained separately in `OrderState`.
     Consequently, a subsequent `EngineBust` or `EngineCorrect` with
     `reopen: true` reopens the order up to the clamped `order_qty` (`cum_executed` at
     replace time), not the discarded lower requested quantity. Matching engines that do
     not wish to re-expose quantity after a down-replace should pass `reopen: false` on
     post-fill busts or corrections.
8. **FOK / `ALL_OR_NONE` reopening bust or correction (`VenueRegistry`):**
   - `VenueRegistry` refuses `EngineBust` and `EngineCorrect` with `reopen: true` whenever
     the resulting cumulative quantity satisfies `0 < new_cum < order_qty` on a
     `TimeInForce::Fok` or `ExecInstFlags::ALL_OR_NONE` order (returning
     `TransitionError::FokPartialClosure` or `TransitionError::AllOrNonePartialClosure`),
     guaranteeing that an open FOK/AON order is never left partially filled.
   - Consequently, multi-fill FOK/AON orders cannot be busted back to unfilled one fill at
     a time with `reopen: true`; hosts busting or reducing fills on a multi-fill FOK/AON
     order must close it with `reopen: false` (transitioning to `ClosureState::Canceled`).
