# Changelog

All notable changes to `ordstate` are documented in this file.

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
