# Changelog

All notable changes to `ordstate` are documented in this file.

## [1.4.0] - 2026-12-13

Hardening, performance, and polyglot parity release on **C ABI `1.0`** and **Replay Schema `v5`** (MSRV **Rust `1.90.0`**), resolving **#160–#170** across every crate and binding.

### Breaking / Behaviour Notes
- **`ordstate-core` (#166, #167)**:
  - `RegistryConfig::for_orders(n)` (plus Go `DefaultConfig(n)` and Python `RegistryConfig(n)` when `max_aliases` is omitted) now sizes `max_aliases` to `max_orders * (3 + max_aliases_per_order)` (`7n` by default, capped at `MAX_CONFIG_ALIASES`), increasing initial alias-table RSS by ~40% so `n/n` live orders sustain continuous replace churn and concurrent cancels.
  - `ClientInput::OnExecution` treats `reported_leaves == Some(0)` with `effective_cum < order_qty` as a reconciliation contradiction across all `reported_status` values (since `OnExecution` never closes an order), and `needs_reconciliation` remains latched until cleared by an authoritative `OnOrderSnapshot`.
  - **Replay Schema `v5` (`REPLAY_SCHEMA_VERSION = 5`)**: Refusing `reopen: true` on partial FOK/AON busts/corrections and the authoritative-snapshot/execution guard updates change reducer transitions, so `REPLAY_SCHEMA_VERSION` is bumped to `5` (`v0`–`v4` logs are rejected cleanly with `ReplayError::UnsupportedSchemaVersion`).
- **`ordstate-contingent` (#163, #168)**:
  - `MultiLegError` is now `#[non_exhaustive]` (matching `ContingentError`), `LegState` gained `pub term_qty_scale: Option<u8>`, and `OrchestratorConfig::{next_group_id, next_cancel_seq}` / `MultiLegConfig::{next_id, next_cancel_seq}` changed from `u64` to `Option<u64>` so counter exhaustion round-trips distinctly through `config()` / `with_config()`.
- **`ordstate-py` (#169)**:
  - `OrderSnapshot` and `VenueOrderSnapshot` now implement value-based `__eq__` (returning `NotImplemented` for foreign types) without `__hash__`, making them unhashable.

### Performance
- **`ordstate-contingent` (#164)**: Replaced the quadratic `O(N^2)` per-update full-leg scan in `MultiLegTracker::on_order_update` with an embedded `Option<Box<MultiLegAggregate>>` activated for strategies with `> 8` legs (`O(log K)` per update, `O(K)` memory; 4,000-leg pass ~61.3 ms → ~0.15 ms, ~403x speedup), while keeping a zero-heap direct linear scan for `<= 8` legs.
- **`ordstate-orderbook` (#170)**: Moved deferred stops out of active trigger indexes with per-side invalidation generation counters and watermarks so subsequent trade prints skip already-deferred stops in O(1) while the opposing book side and ledger capacity are unchanged (active-market opposing-side updates invalidate the watermark and re-check; explicit `evaluate_stops` always re-evaluates crossed deferred stops).
- **`ordstate-go` (#169)**: Eliminated per-call `C.CBytes` + `C.free` allocations on `OnReplaced`, `OnExecutionReport`, `OnTradeCancel`, `OnTradeCorrect`, `OnOrderSnapshot`, and `OnCanceledReport` by reusing per-handle scratch slots (`0 allocs/op` on duplicate `OnExecutionReport`).

### Fixed
- **`ordstate-core` (#161, #166, #167)**:
  - Unified the conflicting zero-leaves guard in `apply_correction_reported_status` across missing, active, `Filled` (`'2'`), and unknown (`'Z'`) statuses when `eff_cum < order_qty`, emitting `ReconciliationRequired(ConflictingCorrection)` and blocking premature `ClientPurge` (#161).
  - Applied the same zero-leaves contradiction guard to authoritative `OnOrderSnapshot`, `AdoptOrder`, and `OnExecution` with `reported_status: None` (#166).
  - Latched `history_incomplete` and cutover metadata before computing `AllOrNonePartialClosure` on authoritative snapshots so the check sees the snapshot's `cum_accounted` (#161).
  - Deduplicated `AllOrNonePartialClosure` on `LateFillAfterClose` when effective cumulative quantity does not change, accounting for ledger-eviction-induced `history_incomplete` before comparing (#161).
  - Stabilized `OrderView.leaves_qty` to a single scale (`max(acct_qty_scale, accepted_qty_scale)`) across closed, `reported_leaves`, and computed branches (#161).
  - Tracked a dedicated `cum_baseline_reset_boundary` on `OrderState` so delayed fills after a baseline-resetting replace are compared against the reset boundary even after later non-reset restatements/replaces. Without observation boundaries, boundaryless late pre-reset fills (`#155` item 5) and boundaryless post-reset fills without `reported_cum` (`#161` item 5) are indistinguishable; we preserve the `#155` baseline adjustment so a boundaryless late pre-reset bust does not leave a permanent un-clearable `Gap`, while flagging `ReconciliationRequired(ConflictingCorrection)` and `needs_reconciliation = true` whenever busting or correcting an ambiguously attributed fill shrinks `cum_baseline` (#161).
  - Emitted `CancelTimer`/`ScheduleTimer`, `TermsConverged`, `Overfill`, `OrderClosed` (on closure changes), and `ReconciliationRequired(UnexpectedFactOnClosed)` (on venue-closed reopens) on authoritative `OnOrderSnapshot`, emitted `Overfill` on `AdoptOrder`, and documented `export_order` → `AdoptOrder` handover requirements for pending requests and `needs_reconciliation` (#166).
  - Sized `RegistryConfig::for_orders(n)` `max_aliases` to `max_orders * (3 + max_aliases_per_order)` so `n/n` live orders sustain continuous replace churn and concurrent cancels; emitted `CancelTimer` on unsolicited `EngineExpire`; rejected `reopen: true` on partial FOK/AON busts and corrections; validated `pending_replace` on `VenueImportOrder`; aligned imported venue `OrderView.cum_reported` to `0`; and documented down-replace clamping + reopening bust interaction in `docs/fix-deviations.md` (#167).
- **`ordstate-contingent` (#160, #162, #163, #168)**:
  - Kept `DualFillAnomaly` groups active for cancel-rejection follow-up (`CancelRejected` + bounded retries up to `CancelFailed`) and post-anomaly fill reporting, and protected them from `purge_terminal_group` while any bound leg remains open (#160).
  - Re-emitted `CancelOrder` at `DualFillAnomaly` for still-working legs whose earlier cancel had already reached `CancelFailed` (#160).
  - Reported `UnprotectedPosition` when an already-`Filled` exit over-executes after an entry bust to zero and the sibling cancel fails, and when an `OnFirstFill` working-entry cancel fails while both exits are terminal with `exits > entry` (#160).
  - Suppressed interim `UnprotectedPosition` for `Degraded` brackets and working-entry `CancelingSibling` brackets while no leg cancel has failed (#160).
  - Normalized quantity scales in `MultiLegLegState::completed_units()`, `unit_bounds()`, and `RatioImbalance` bounds while preserving exact fractional imbalance detection (#162).
  - Added typed `CounterExhausted` errors for strategy/group/request ID counters with atomic batch pre-checks so counters never saturate, overwrite live entries, or emit duplicate `ClOrdId`s (#163, #168).
  - Handled post-terminal busts and late fills on `Completed`/`Canceled` groups before purge, quantized `ResizeOrder.new_qty` to each child's `term_qty_scale`, and separated cancel/replace `ClOrdId` prefixes (`-cxl-g` vs `-rpl-g`) so distinct `id_prefix` values cannot collide (#168).
- **`ordstate-orderbook` (#170)**:
  - Rejected `display_qty` with `IOC`/`FOK`/`ALL_OR_NONE` and duplicate per-group `ClOrdId`s at `register_oto`/`register_bracket` time.
  - Ordered simultaneously-crossed stops deterministically by stop-price priority then FIFO arm sequence instead of `OrderKey`.
  - Routed `cancel_order` on rejected unmapped FOK contingent children through the registry so it returns `CancelRejected(TooLateToCancel)` instead of `UnknownOrder`, and hardened `expire_due_internal` against mid-loop errors.
- **`ordstate-py` & `ordstate-go` (#169)**:
  - Added `reported_status` and `alias_segment` to Python `ClientRegistry.on_execution`, `reported_leaves`/`reported_avg_px` to `on_canceled`, `cl_ord_id`/`venue_order_id` to `on_replaced`, and full getters + constructors + `copy`/`deepcopy`/`pickle` support on `OrderSnapshot`, `VenueOrderSnapshot`, and `ObsBoundary`.
  - Added `ClientCanceled` + `ClientRegistry.OnCanceledReport` in Go carrying `ReportedCum`, `ReportedLeaves`, `ReportedAvgPx`, and `ObsBoundary`.

## [1.3.0] - 2026-12-11

Feature, hardening, and polyglot parity release on **C ABI `1.0`** and **Replay Schema `v4`** (MSRV **Rust `1.90.0`**), resolving **#50–#158** across every crate and binding.

### Breaking / Migration Notes (#62, #92, #98, #107, #108, #111, #114–#119, #121, #129, #130, #139, #140, #146)
**C ABI `1.0`** remains binary-compatible with `1.0.0`–`1.2.1`, and `ordstate-core` retains Rust API compatibility with the following behaviour changes:
- **Behaviour changes in `ordstate-core`**:
  - **Replay Schema `v4` (`REPLAY_SCHEMA_VERSION = 4`, #98)**: Explicitly rejects `v0`–`v3` (`1.0.0`–`1.2.1`) input logs with `ReplayError::UnsupportedSchemaVersion { found: 3, expected: 4 }` before mutating state because reducer state transitions changed (e.g., #82 clears pending requests/aliases on non-authoritative closing snapshots).
  - **`RegistryConfig` capacity upper bounds (#84, #111)**: `validate_venue` / `validate_client` now enforce upper bounds (`MAX_CONFIG_ORDERS = 16_777_216`, `MAX_CONFIG_ALIASES = 67_108_864`, `MAX_CONFIG_ALIASES_PER_ORDER = 4_096`, `MAX_CONFIG_RETIRED_RING_SLOTS = 67_108_864` for `max_orders * max_aliases_per_order`, `MAX_CONFIG_LEDGER_ENTRIES = 67_108_864`, `MAX_CONFIG_SEEN_REPORTS = 67_108_864`) so oversized untrusted configurations return a validation error (with the exceeded limit named in both Rust errors and C ABI diagnostics) instead of aborting on OOM. Configurations above these bounds that `1.2.1` accepted will now fail validation at registry creation.
  - **Authoritative `OnOrderSnapshot` `cum_baseline` alignment (#139, #146)**: After an `OnReplaced { resets_cum_baseline: true }`, authoritative `OnOrderSnapshot` now adds the stored `cum_baseline` to `snapshot.cum_qty` (matching non-authoritative snapshots and `OnExecution` / `OnCanceled` / `OnExpired`); hosts that previously passed lifetime totals into authoritative snapshots after a baseline-resetting replace must pass the venue's post-replace `CumQty`. `cum_baseline` is captured as `max(cum_reported, cum_accounted)` at the replace and adjusted when pre-reset fills are busted or corrected. Under C ABI `1.0` / Replay Schema `v4`, `OrderSnapshot` carries lifetime `cum_qty` without a separate baseline field; see `export_order` and `ClientInput::AdoptOrder` docs for handover normalization (#145).
  - **Minimal accounting quantity scale & overflow enforcement (#139, #143, #146)**: `ClientRegistry` no longer widens `acct_qty_scale` when all eligible incoming quantities fit the current scale (and uses `Qty::minimal_scale()` when widening is required), so `OrderView::acct_qty_scale` and output/export scales stay compact. Reports requiring a scale to which `order_qty` cannot widen are refused with `NumericOverflow` + `ReconciliationRequired(NumericOverflow)` instead of being applied with truncated leaves, and stale non-authoritative snapshots are discarded (`Ignored(Stale)`) before widening arithmetic.
  - **Additional client anomaly emissions (#139, #144, #145)**: `OnExecution` emits `AllOrNonePartialClosure` on late fills for closed AON orders, `OnTradeCancel` / `OnTradeCorrect` emit `Gap` when missing quantity increases and `AllOrNonePartialClosure` when a bust/correction leaves a closed AON order partially filled, and `Overfill` / `AllOrNonePartialClosure` compare accepted and accounting scales exactly via `i128`.
- **`ordstate-contingent`**:
  - `MultiLegStatus::LeggedOut.is_terminal()` now returns `false` (previously `true` in `1.2.1`); hosts purging terminal strategies should check `MultiLegOrder::is_terminal()` instead, which accounts for whether all legs have reached closure (#87, #121).
  - `ContingentOrchestrator::with_id_prefix`, `ContingentOrchestrator::with_config`, `MultiLegTracker::with_id_prefix`, and `MultiLegTracker::with_config` now return `Result<Self, _>` and reject empty prefixes or prefixes longer than 17 bytes (orchestrator) / 22 bytes (multi-leg) (#61).
  - `OrchestratorConfig` and `MultiLegConfig` added `max_cancel_retries: u32` (#58).
  - `LegState` and `MultiLegLegState` added `cancel_pending_observed: bool`, `cancel_retry_count: u32`, and `cancel_failed: bool` (#58).
  - `LegState` additionally gained ten public fields (`blueprint_display_qty`, `blueprint_min_qty`, `active_display_qty`, `active_min_qty`, `confirmed_qty`, `resize_requested_qty`, `resize_pending_observed`, `resize_retry_count`, `resize_failed`, `last_failed_resize_qty`) and `ContingentGroup` gained `over_exec_notified_qty`: breaking for downstream code that constructs these structs directly with literal syntax (#107, #116, #118).
  - `ContingentAction::ResizeOrder` now carries `new_display_qty: FieldUpdate<NonZeroQty>` and `new_min_qty: FieldUpdate<NonZeroQty>` (#118).
  - `GroupStatus` added `Degraded` (#59); `ContingentEvent` added `ProtectiveLegClosed`, `CancelFailed`, `StopTriggerDeferred`, `ResizeRejected`, and `ResizeFailed` (#58, #59, #76, #107); `MultiLegEvent` added `CancelFailed` (#58, #87); `MultiLegError` added `TooManyLegs { count, max }` (`MAX_MULTILEG_LEGS = 65_535`).
  - Terminal status changes: groups that previously ended `Completed` or `Canceled` with unequal entry/exit quantities now end `UnprotectedPosition` or `DualFillAnomaly` (#108, #117); `UnprotectedPosition` is emitted once per condition rather than repeated on each cancel retry (#116).
  - Hosts that do not feed pending-replace views into `ContingentOrchestrator` must call `ContingentOrchestrator::on_resize_rejected` so rejected exit resizes are observed and retried/reported (#107).
  - Bracket exits are resized while the group is `CancelingSibling` (sizing the remaining exit to `entry - sibling` when a sibling closes with fills), resize retry budgets are tracked per target quantity (`last_failed_resize_qty` is also updated on `ResizeRejected`), and an `OnFullFill` bracket whose single exit fills its oversized blueprint quantity now ends `Completed` instead of `UnprotectedPosition` (#140, #146, #147).
- **`ordstate-orderbook`**:
  - `BridgeError` added `OrderRejected(OrdRejReason)` (#88).
  - Passive orders that cannot acquire shared ledger capacity are now rejected with `BridgeError::LedgerCapacityExceeded` instead of returning `Ok` in an already-canceled state (#115).
  - `register_oco` now returns `BridgeError::Unsupported` when both legs already violate the OCO policy (#114).
  - A FOK bracket exit that cannot fill at submission is now recorded as `Rejected` and moves the group to `Degraded` with the sibling exit clamped to remaining position (instead of tearing down to `UnprotectedPosition`); `register_multileg` now validates `target_qty` scale compatibility at registration; and cascade propagation is iterative, which can change intra-call `GroupCompleted` event order when one call completes multiple groups (#140, #146).
- **`ordstate-py`**:
  - `OrderSnapshot(..., cum_qty)`, `ClientRegistry.on_order_snapshot(..., authoritative)`, `ClientRegistry.on_cancel_reject(..., response_to)`, and `VenueRegistry.engine_bust` / `engine_correct(..., *, reopen)` are now required parameters without unsafe defaults (#65, #86).
  - Empty identifiers (`""`) now raise `ValueError`, and unknown keys in `price_spec` dicts raise `ValueError` (#86).
  - The flat replace keys of `send_replace_request` outputs (`new_limit_px`, `new_stop_px`, `new_expire_at`, `new_display_qty`, `new_min_qty`, and `new_price_spec` for both `CLEAR` and `Set(None)`) now carry `CLEAR` instead of `None` when clearing a field (behaviour change for hosts that treated `None` as "clear or keep"; #119, #129).

### Added
- **`ordstate-core`**: `Qty::minimal_scale`, `Qty::rescale_exact`, `LedgerPool::is_exec_in_baseline`, `LedgerPool::mark_order_baseline_reset`, and `ledger::update_export_boundary_on_exec` (#139, #146).
- **`ordstate-go`**: Full `PriceSpec` (`Trail`/`Peg`) support on `VenueNewOrder` and `ClientNewOrder`, `ObsBoundary` support across `OrderSnapshot` (import/export) and client fact inputs (#99), `ClientExecution` / `OnExecutionReport` with explicit `FreshnessProven` and broker-reported totals (#103), complete lifecycle coverage (`lifecycle.go`) across `VenueRegistry` and `ClientRegistry` (#90), full `Output` payload decoding (anomaly quantities, `Side`/`OrdType`/`TIF`, tri-state `ReplaceTerms`, `ReqKind`, `AliasCollision`), `Output.EventTerms()` on-demand arena decoder, `Output.MarshalJSON()` (omitting inapplicable `Side`/`OrdType`/`TIF` and embedding decoded `EventTerms`), and complete `OrderView` field parity including term/accepted/accounting scales and remaining capacities (#109, #120, #129).
- **`ordstate-py`**: Tri-state `CLEAR` sentinel and exported `_ClearType` with `copy`/`deepcopy`/`pickle` support across `client_replace_request`, `send_replace`, `on_replaced`, and `on_restated` (#85, #119, #121); `ObsBoundary` class and optional `obs_boundary` parameter across `OrderSnapshot` (including `export_order`) and client facts (#102); `price_spec` support across inputs/views/terms, full `replace_terms` in `send_replace_request`, `OrderView.term_price_scale` / `OrderView.term_qty_scale` getters (#129), scale-normalized `__hash__`/copy/pickle (all protocols `0..=5`) on `Price` & `Qty` (#119), and complete `_ordstate.pyi` type stubs (#66, #86).
- **`ordstate-contingent`**: `ContingentOrchestrator::on_resize_rejected`, `ContingentEvent::ResizeRejected` / `ResizeFailed` (#107), `MAX_MULTILEG_LEGS` (`65_535`) bound, and `MultiLegTracker::on_cancel_rejected_with_event` + `drain_pending_events()` (#87).
- **`ordstate-orderbook`**: Deterministic `BridgeClock` + `expire_due(now)` with buffered exactly-once expiry delivery across failed calls, `try_new_with_id_prefix`, `drain_pending_events()`, and dedicated CI job (`OrderBook-rs bridge`) in `.github/workflows/ci.yml` (#54, #55, #77).

### Performance
- **`ordstate-orderbook`**: Passive order submission no longer scales linearly with resting price-level depth (`O(1)` fast path vs previous `O(depth)` scan, #113).
- **`ordstate-go`**: Single per-call arena string copy and lazy on-demand `EventTerms` decoding eliminate hot-path term allocations and update the Go hot-path throughput/allocation numbers in `BENCHMARKS.md` (#120).

### Fixed
- **`ordstate-core` & `ordstate-ffi`**:
  - Zero-allocation exact dry-run alias capacity preflight (`AliasIndex::would_exceed_capacity`) and `MAX_OUTPUTS_PER_CALL = 8` output folding in `OnOrderSnapshot` (#63, #64).
  - Preserved pinned `active_venue_order_id` on `OnReplaced` with old+new venue IDs (#75) and on proven `OnOrderSnapshot` promotions; owner-checked retired alias removal so order A never unbinds live order B's `ClOrdId` (#79); retired `pending_replace` alias on `NumericOverflow` (#80).
  - Computed `i128` widened notional directly in `sum_order_notional`, `on_trade_cancel`, and `on_trade_correct` to prevent spurious `widen_price` overflows across disparate fill scales (#81).
  - Non-authoritative closing `OnOrderSnapshot` now emits `CancelTimer` and `OrderClosed` and clears/retires pending requests (#82); `on_adopt_order` incorporates `PriceSpec` offset scales (#83).
  - Validated `VenueImportOrder` notional and added fallible `try_reserve_exact` + capacity upper bounds so oversized `create` configs return errors instead of aborting (#84).
  - Set `ordstate-ffi` shared library SONAME / `install_name` major version to `1` (`libordstate.so.1` / `@rpath/libordstate.1.dylib`) and staged versioned symlinks in `release.yml` (#91).
  - Fixed `README.md` Rust Quick Start (with doctest), single-feature test builds, rustdoc links, and C header enum range comments (#93).
  - Allowed negative notional on `VenueImportOrder` so credit-spread / negative-price snapshots round-trip cleanly through `export_order` → `VenueImportOrder` (#110).
  - Replaced the `O(max_aliases_per_order)` retired-alias ring duplicate scan with an `O(1)` hash-table flag check, optimized `purge_order` to `O(retired_len)`, and surfaced exact `RegistryConfig` limit names in validation errors and C ABI creation diagnostics (#111).
  - Made `ClientRegistry` execution/correction notional widening order-independent across disparate price scales, stopped `AdoptOrder` from widening `term_price_scale` to `avg_px.scale()`, and emitted `Gap` + `AllOrNonePartialClosure` on non-authoritative closing `OnOrderSnapshot` (#112).
  - Updated `README.md`, `ordstate-go/README.md`, `REPLAY_SCHEMA_VERSION` rustdoc, and `CHANGELOG.md` for `1.3.0` (#121, #130).
  - Avoided repeating `Gap` / `AllOrNonePartialClosure` on identical non-authoritative snapshots, fixed `Gap` calculation after a cum-baseline reset, and preserved finer-scale `cum` values (#132).
  - Certified exported `obs_boundary` in `ClientRegistry::export_order` across contiguous post-cutover executions while emitting `None` across sequence gaps, incomparable epochs, or boundaryless anchors to prevent fill double-counting across adoption (#136); promoted `LocalInference` rejections to `VenueFact` on causally valid non-authoritative closed snapshots (#137).
  - Prevented unnecessary accounting-scale widening, checked stale/regressed snapshots before widening arithmetic, unified `cum_baseline` across authoritative/non-authoritative snapshots and pre-reset busts/corrections, and emitted `AllOrNonePartialClosure` on late fills and `Gap` on busts/corrections (#139).
  - Included eligible `reported_cum` / `reported_leaves` in `target_q_scale` (using `Qty::minimal_scale()` to avoid spurious wire-precision overflows) and surfaced unrepresentable eligible totals via `NumericOverflow` + `ReconciliationRequired` (#143); replaced `order_qty_at_acct_scale()` prerequisites in `Overfill` and `AllOrNonePartialClosure` checks with exact cross-scale `i128` comparisons preserving native scales (#144); returned `obs_boundary: None` from `export_order` when `cutover` is `None`, emitted `AllOrNonePartialClosure` on closed AON busts/corrections, deduplicated `AllOrNonePartialClosure` on repeated identical authoritative snapshots, and documented the `resets_cum_baseline` handover contract on `OrderSnapshot::cum_qty`, `export_order`, and `AdoptOrder` (#145, #146).
  - Committed valid `OnCanceled` and `OnExpired` broker closures (including `CancelTimer`, `OrderClosed`, and pending-request retirement) even when optional `reported_cum` / `reported_leaves` cannot be rescaled, while still flagging `NumericOverflow`, `ReconciliationRequired`, and `QueryOrder` (#150); emitted `ClientOutput::Overfill` on upward `OnTradeCorrect` when `cum_accounted` exceeds `order_qty` across scales (#151).
  - Prevented uncorroborated zero `reported_leaves` on conflicting `OnTradeCorrect` / `OnTradeCancel` from marking open orders `Filled` / purgeable while keeping `ReconciliationRequired(ConflictingCorrection)` (#153); emitted `AllOrNonePartialClosure` on closed-partial `AdoptOrder` and late `ALL_OR_NONE` flag adoption, deduplicated it across unchanged closures, restored the zero-copy `OnExecution` hot path (removing redundant 832-byte `OrderState` copies when no widening is needed), applied minimal-scale widening to `AdoptOrder`, marked late pre-reset fills in-baseline so subsequent busts do not leave a permanent `Gap`, and returned exact `leaves_qty` at `accepted_qty_scale` when finer than `acct_qty_scale` (#155).
  - Prevented contradictory zero `reported_leaves` on ordinary `OnExecution` (and explicit open-status `OnTradeCorrect` / `OnTradeCancel`) from making open orders `Filled` / purgeable, flagging reconciliation instead (#157); kept causally post-reset executions (`obs_boundary >= last_terms_boundary`) outside the pre-reset cumulative baseline even when they omit `CumQty` (#158).
- **`ordstate-contingent`**:
  - Kept `TriggerPolicy::OnFirstFill` groups alive while `Entry` remains open, resized exits down on trade busts, and clamped `display_qty`/`min_qty` (#57); observed `has_pending_cancel` before retrying and bounded retries (#58); fixed `OnFullFill` OCO single-leg fill during `cancel_group` and single protective leg closure (`Degraded`) (#59); processed post-terminal trade busts/price corrections in `MultiLegTracker` (#60); validated `id_prefix` atomically (#61); covered partially filled protective exit cancel, entry bust below exit fills, and `cancel_group` with filled entry (#78); aligned `LeggedOut` terminal/purge semantics and coalesced cancel-reject retry (#87); canceled open OTO/Bracket exits on entry bust to zero under `OnFirstFill` and resized/canceled exits on entry busts under `OnFullFill` (#105).
  - Tracked and retried/reported rejected exit resizes (`on_resize_rejected`, `ResizeRejected`, `ResizeFailed`, #107); reported `UnprotectedPosition` / `DualFillAnomaly` when `OnFullFill` exits close partially filled or fills arrive during `cancel_group` / after entry bust to zero (#108, #117); deduplicated `UnprotectedPosition` notifications across cancel retries (#116); carried `new_display_qty` and `new_min_qty` on `ResizeOrder` (#118); serialized pending exit resizes while a replace is in flight (#125); avoided false-positive `UnprotectedPosition` on flat-ending groups and duplicate over-execution events (#127); kept `CancelingSibling` bracket exits synced to remaining position, completed oversized `OnFullFill` single-exit brackets cleanly, and tracked resize retry budgets per target quantity (#140); disarmed unbound covered sibling exits and eliminated interim/contradictory events while preserving `CancelingSibling` (#147); canceled still-working legs when transitioning to `DualFillAnomaly` and reported over-execution `UnprotectedPosition` when entry is busted to zero or a sibling cancel fails (#154).
- **`ordstate-orderbook`**:
  - Routed IOC limits through `OrderBook::match_limit_order` (#50); exact price-time FIFO index in `preflight_match_capacity` with lazy level walking, per-trade iceberg replenishment priority tracking (#101), O(1) non-crossing fast path, indexed stop lookups, and `allow_venue_ledger_eviction` degradable-history alignment (#51, #56, #73, #89); `ResizeOrder` cascade handling (#52); isolated stop/child cascade failures without orphaning sibling legs (#53, #74); isolated internal cancel/replace IDs (#54); auto-canceled ledger-exhausted resting makers, switched icebergs to `ReserveOrder`, and emitted `StopTriggerDeferred` (#76); triggered immediate cascades on `register_*` for pre-filled legs (#77); surfaced registry rejects as `BridgeError::OrderRejected` (#88).
  - Rejected passive orders with `BridgeError::LedgerCapacityExceeded` when ledger capacity is exhausted (#115); seeded `register_multileg` legs from existing fills with atomic rollback on seed failure (#114, #126); prevented brackets from submitting a sibling exit after the first exit already closed the position and ensured stop-loss registration / event preservation in `register_bracket` (#114, #131); made cascade propagation iterative, degraded FOK exit rejections with remaining-position clamping, and validated `register_multileg` `target_qty` scales upfront (#140); routed zero-remaining degraded bracket cascades through `cancel_group` so covered brackets finalize and purge cleanly (#147).
- **`ordstate-go` & `ordstate-py`**:
  - Populated `Output.OrdType` and `Output.TIF` on `EmitExecReport` when event terms are present and implemented `Output.MarshalJSON()` so JSON logging never emits misleading zero `Side`/`OrdType`/`TIF` or drops `EventTerms` (#129).
  - Scoped `ordstate-py` scale-error hints so `term_price_scale` / `term_qty_scale` guidance is shown only where applicable (not on adopted/imported orders), normalized trailing decimal zeros when an explicit scale is passed, exposed `OrderView.term_price_scale` / `OrderView.term_qty_scale`, and mapped `new_price_spec` `Set(None)` to `CLEAR` on flat `send_replace_request` dicts (#119, #129).

## [1.2.1] - 2026-12-10

Comprehensive correctness, performance, and polyglot API release on **C ABI `1.0`** and **Replay Schema `v3`** (MSRV **Rust `1.90.0`**), resolving 30 issues (**#14–#45**) across all crates and bindings.

> **Compatibility note (#62):** `ordstate-contingent 1.2.1` introduced `MultiLegAction` for `cancel_remaining_legs` and new non-exhaustive/exhaustive enum variants (`GroupStatus::UnprotectedPosition`, `MultiLegStatus::PartiallyFilledClosed`), and `ordstate-orderbook 1.2.1` added `BridgeError::CancelRejected`. `ordstate-core` and C ABI `1.0` remained strictly additive and backwards-compatible.

### Added
- **`ordstate-core`**: `Qty::minimal_scale`, `Qty::rescale_exact`, `LedgerPool::is_exec_in_baseline`, `LedgerPool::mark_order_baseline_reset`, and `ledger::update_export_boundary_on_exec` (#139, #146).
- **`ordstate-core`**: `VenueRegistry::order_notional`, `ClientRegistry::order_notional`, and `RawNotional` re-exported in `prelude` (#18).
- **`ordstate-contingent`**: `MultiLegTracker::on_order_update_with_notional` (#18), `GroupStatus::UnprotectedPosition` + `ContingentAction::ResizeOrder` (#25), `on_cancel_rejected` (#27), `OrchestratorConfig` / `MultiLegConfig` with configurable ID prefixes and persistable counters (#28), `MultiLegStatus::PartiallyFilledClosed` (#29).
- **`ordstate-orderbook`**: `purge_terminal_order`, `purge_terminal_contingent_group`, `purge_terminal_multileg` (#17), `submit_limit_with_expiry` (#19), `Stop`/`StopLimit`/`Market` child order cascade support (#23).
- **`ordstate-go`**: `HasExpireAt` on `VenueNewOrder`/`ClientNewOrder`, decoded `Outputs` on `ApplyOutcome`, and `ErrOrderRejected`/`*RejectError` for venue wire rejects (#41).
- **`ordstate-py`**: Full `VenueRegistry` (18/18) and `ClientRegistry` (20/20) input coverage, `VenueOrderSnapshot`/`OrderSnapshot` (#45), structured output dicts for all 16 client outputs + reject reasons (#42), max-scale inference across all prices/quantities (#43).

### Fixed
- **`ordstate-core` & `ordstate-ffi`**: Atomic alias preflight on `BufferTooSmall` (#31), output-buffer preflight before commit in `replay_record` (#32), preserved `history_incomplete` on self-evicted seen-reports (#33), adopted order `exec_inst` handling (#34), FFI output record mantissa rescaling to labelled scales (#38).
- **`ordstate-contingent`**: `OnFullFill` OCO partial-fill handling (#26), scale widening and exact cross-multiplied ratio checks (#30).
- **`ordstate-orderbook`**: Preflight ledger capacity check (#14), immediate iceberg fill propagation (#15), clean FOK rejection (#16), upfront DAY expiry validation (#19), rejected-cancel guard (#22).

### Performance
- **`ordstate-core`**: `O(1)` `LedgerPool::find_exec_by_ref` & per-order `anchor_epoch` (#35), single-hash table lookups and eliminated redundant 832-byte `OrderState` copies (#36), compact 16-byte `seen_index` buckets and 10,000-live-order benchmark (#37).
- **`ordstate-ffi`**: Eliminated full-registry deep-clone on small output/arena buffers (#39), `O(page)` cursor-resumed `ordstate_*_iter_orders` (#40).
- **`ordstate-contingent`**: `O(1)` fast path on unchanged leg views and single-pass aggregate scan (#20).
- **`ordstate-py`**: `pyo3::intern!` dict keys and zero-alloc enum parsing (#44).

## [1.2.0] - 2026-12-10

Additive feature release on **C ABI `1.0`** and **Replay Schema `v3`** (100% backwards-compatible with `1.0.0` / `1.1.0`).

### Added
- **`ordstate-core`**: `Qty::minimal_scale`, `Qty::rescale_exact`, `LedgerPool::is_exec_in_baseline`, `LedgerPool::mark_order_baseline_reset`, and `ledger::update_export_boundary_on_exec` (#139, #146).
- **`ordstate-contingent` crate**: Pure, deterministic (`#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`) contingent & multi-leg orchestration crate layered cleanly above `ordstate-core`, supporting **OCO** (One-Cancels-Other with `OcoCancelPolicy::{OnFirstFill, OnFullFill}` and simultaneous `DualFillAnomaly` detection), **OTO** (One-Triggers-Other with `TriggerPolicy::{OnFullFill, OnFirstFill}`), **Bracket (OTOCO)**, and **Native Multi-Leg (`MultiLegTracker`)** with per-leg fills, ratio-balance tracking, `LeggedOut` risk detection, and exact signed net cashflow accounting across both `ClientRegistry` and `VenueRegistry`.
- **`ordstate-orderbook` crate**: `#![forbid(unsafe_code)]` integration bridge (`OrderBookVenue`) connecting `ordstate-core::VenueRegistry` and `ordstate-contingent` (OCO, OTO, Bracket, Multi-Leg) with [`orderbook-rs`](https://github.com/joaquinbejar/OrderBook-rs) live L3 matching.
- Updated `docs/images/order-types-and-states-1.png` to reflect all 7 `OrdType`s, 7 `TimeInForce` values, 4 execution modifiers, and `ordstate-contingent` strategies.

## [1.1.0] - 2026-12-05

Additive performance release on **C ABI `1.0`** and **Replay Schema `v3`** (100% backwards-compatible with `1.0.0`).

### Added
- **`ordstate-core`**: `Qty::minimal_scale`, `Qty::rescale_exact`, `LedgerPool::is_exec_in_baseline`, `LedgerPool::mark_order_baseline_reset`, and `ledger::update_export_boundary_on_exec` (#139, #146).
- **Zero-copy input dispatch (`apply_ref`) and opt-out replay recording (`apply_no_record`, `set_replay_recording`, `replay_recording`)** on `VenueRegistry` and `ClientRegistry` (and exposed in `ordstate-py`). Replay recording stays enabled (`true`) by default.
- **`StagedOutputs::flush_one`** fast path avoiding 4 KB stack staging array initialization on single-output hot-path transitions (`ClientNewOrder`, `EngineAcceptNew` without timer, `VenuePurge`).
- Cross-language benchmark suite (`ordstate-core/benches/throughput_bench.rs`, `ordstate-go/bench_test.go`, `ordstate-py/benches/bench_ordstate.py`) and `BENCHMARKS.md`.

### Performance
- **Rust core (`ordstate-core`)**: `venue_4apply_lifecycle` improved from `82.4 ns/op` (`11.66 M ops/s`) to **`70.0 ns/op` (`13.69 M ops/s`)** with replay enabled, and **`63.5 ns/op` (`15.70 M ops/s`, +34.6%)** via `apply_no_record`. `client_4apply_no_record` reaches **`82.4 ns/op` (`11.65 M ops/s`)**, and `venue_lookup_and_view` reaches **`27.3 ns/op` (`33.88 M ops/s`)**.
- **Go (`ordstate-go`)**: reusable CGo scratch buffers reduce allocations by **95.5%** and improve throughput **2.92×** (`1.87 M → 5.45 M ops/s`).

## [1.0.0] - 2026-12-05

First stable release of `ordstate-core` and `ordstate-ffi`, freezing the Rust `1.x` API, **C ABI `1.0`**, and **Replay Schema `v3`** (MSRV **Rust `1.90.0`**).

- Validated by a 5-target libFuzzer campaign (98.8M+ executions across `fuzz_venue_apply`, `fuzz_client_apply`, `fuzz_ffi_venue`, `fuzz_ffi_client`, and `fuzz_replay_codec`, 0 crashes), 20k/200k-case property suites, exhaustive BFS, Miri, C11/C++20 ASan+UBSan, Go `cgo -race`, Java 22 Panama FFM, Windows LLP64 canaries, and multi-broker synthetic profile simulations.
- Includes all changes from `1.0.0-rc.1` below.

## [1.0.0-rc.1] - 2026-12-04

Release candidate for the stable `1.0` Rust API and **C ABI `1.0`**.

### Breaking Changes
- **C ABI `1.0`:** Bumped `ORDSTATE_ABI_VERSION_MAJOR = 1`, `ORDSTATE_ABI_VERSION_MINOR = 0` and added `struct_size: u32` at offset `0` to both arena term blocks (`ordstate_event_terms_t` remains 144 B; `ordstate_replace_terms_t` is now 152 B).
- **Rust SemVer freeze (`#[non_exhaustive]`):** Marked `VenueInput`, `VenueOutput`, `ClientInput`, and `ClientOutput` as `#[non_exhaustive]` so future `1.x` minor releases can add variants without breaking downstream crates.
- **Replay Schema `v3` (`REPLAY_SCHEMA_VERSION = 3`):** Explicitly rejects `v0`/`v1`/`v2` logs with `ReplayError::UnsupportedSchemaVersion`.
- **MSRV `1.90.0`:** Raised Minimum Supported Rust Version from `1.85.0` to `1.90.0`.

### Fixed
- **Re-arm timer on `LocalClosureReversed`:** When `OnAckNew`, `OnExecution`, `OnReplaced`, or `OnOrderSnapshot` reverses a `LocalInference` closure on an order with `expire_at`, `ClientRegistry` now bumps `deadline_rev` and emits `ScheduleTimer` (updated `docs/transitions.md`).

### Added
- **`ordstate-core`**: `Qty::minimal_scale`, `Qty::rescale_exact`, `LedgerPool::is_exec_in_baseline`, `LedgerPool::mark_order_baseline_reset`, and `ledger::update_export_boundary_on_exec` (#139, #146).
- Native prebuilt release artifacts workflow (`.github/workflows/release.yml`) for `linux-x86_64`, `linux-aarch64`, `macos-arm64`, and `windows-x86_64` with clean-environment C11 smoke tests and `SHA256SUMS.txt`.
- C ABI Criterion benchmark (`ordstate-ffi/benches/ffi_apply_bench.rs`) measuring full lifecycle including 144-byte `ordstate_event_terms_t` arena write and `memcpy` decode.
- Synthetic multi-broker profile simulation suite (`ordstate-core/tests/broker_trace_sim.rs`) covering tastytrade, IBKR, IG, Hyperliquid, and all 7 `OrdType`s, 7 `TimeInForce` values, and execution modifiers (validated via synthetic simulation).
- `CONTRIBUTING.md` (MIT + DCO) and reproducible multi-target fuzz campaign script (`scripts/run_fuzz_campaign.sh`).

## [0.2.1] - 2026-12-03

Patch release on **C ABI `0.2`** (binary-compatible with `0.2.0`) with **Replay Schema `v2`**.

### Replay Compatibility
- **Replay Schema `v2`** (`REPLAY_SCHEMA_VERSION = 2`): explicitly rejects `v0` (`0.1.0`) and `v1` (`0.2.0`) logs with `ReplayError::UnsupportedSchemaVersion { found: 0 | 1, expected: 2 }` because client trade-correction reducer state transitions changed (clearing pending requests/aliases on closing corrections, bumping `deadline_rev` on reopen, and flagging `needs_reconciliation` when `reported_status` is omitted with `leaves == 0`).

### Fixed
- **Client closing corrections clear pending requests & check `ALL_OR_NONE`:** `ClientRegistry::on_trade_cancel` and `on_trade_correct` now clear in-flight `pending_cancel` and `pending_replace` (retiring their aliases) and emit `AllOrNonePartialClosure` when a terminal `reported_status` closes an `ALL_OR_NONE` order at partial quantity.
- **Client correction reopen re-arms timer and notifies host:** When a trade bust/correction with `OrdStatus` `New`/`PartiallyFilled` and `reported_leaves > 0` reopens a closed order, `ClientRegistry` now bumps `deadline_rev`, emits `ScheduleTimer` if `expire_at` is set, and emits `ReconciliationRequired(UnexpectedFactOnClosed)`.
- **Client bust/correction without `reported_status`:** When `reported_status` is omitted (`None`) while `reported_leaves == Some(0)` on an unfilled open order, `ClientRegistry` flags `needs_reconciliation = true` and emits `ReconciliationRequired(ConflictingCorrection)`.
- **Reference model test alignments:** Aligned `ref_venue.rs` with FIX replace-down-to-filled staging (`new_qty <= cum_executed` staged as `PendingReplace` and clamped to `cum_executed` on `EngineAcceptReplace`), and aligned `ref_client.rs` to preserve `pending_cancel` across `OnReplaced`.

### Documentation & CI
- Documented broker `OrdStatus(39)` expectations on trade corrections and omitted-field semantics on `OnOrderSnapshot` in `docs/fix-deviations.md`.
- Added scheduled randomized CI workflow (`.github/workflows/nightly.yml`) running high-case `proptest` suites (`PROPTEST_CASES=20000`) and periodic libFuzzer runs across all 5 fuzz targets.

## [0.2.0] - 2026-12-03

Pre-1.0 release introducing C ABI `0.2` and Replay Schema `v1`.

### Breaking Changes
- **C ABI `0.2`** breaks binary compatibility with `0.1`; bindings enforce `ORDSTATE_ABI_VERSION_MAJOR == 0 && ORDSTATE_ABI_VERSION_MINOR == 2` and strict `struct_size` checks.
- **Replay Schema `v1`** rejects Schema `0` logs (`ReplayError::UnsupportedSchemaVersion { found: 0, expected: 1 }`) and updates the config digest domain tag to `ordstate-config-v2`.

### Added
- **`ordstate-core`**: `Qty::minimal_scale`, `Qty::rescale_exact`, `LedgerPool::is_exec_in_baseline`, `LedgerPool::mark_order_baseline_reset`, and `ledger::update_export_boundary_on_exec` (#139, #146).
- Auction times-in-force (`TimeInForce::AtTheOpen`, `TimeInForce::AtTheClose`).
- Execution modifiers (`ExecInstFlags::POST_ONLY`, `ExecInstFlags::ALL_OR_NONE`, `display_qty`, `min_qty`).
- Trailing and pegged order types (`OrdType::TrailingStop`, `OrdType::TrailingStopLimit`, `OrdType::Pegged`) and `PriceSpec::{None, Trail, Peg}`.
- `VenueInput::EngineRestate` with monotonic `restate_rev` and extended `EngineTriggerStop` trigger reporting.
- Uniform tri-state `FieldUpdate<T>` (`Keep` / `Set` / `Clear`) resolved at `EngineAcceptReplace` commit time.
- Bounded C ABI arena terms (`ordstate_event_terms_t`, `ordstate_replace_terms_t`, `<= 1024 B` worst-case per call).
- 17 runnable end-to-end examples in `examples/`.

### Fixed (also affecting `0.1.0`)
- Fixed `ClientRegistry::on_trade_cancel` / `on_trade_correct` not transitioning order closure when `reported_status` reported `Canceled`/`Expired`/`Rejected` (present in `0.1.0`).
- Fixed `ClientRegistry::on_order_snapshot` overwriting `expire_at` with `None` on `Day`/`Gtd` orders when omitted by broker snapshots (present in `0.1.0`).
- Preserved immutable `exec_inst` flags on `ClientRegistry::on_order_snapshot`.

## [0.1.0] - 2026-12-02

- Initial pre-1.0 release of `ordstate-core` and `ordstate-ffi` (C ABI `0.1`, Replay Schema `v0`).
