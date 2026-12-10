# Changelog

All notable changes to `ordstate` are documented in this file.

## [1.2.1] - 2026-12-10

Patch release on **C ABI `1.0`** and **Replay Schema `v3`** fixing all 7 correctness, ergonomics, and performance issues across `ordstate-core`, `ordstate-contingent`, and `ordstate-orderbook`.

### Added
- **`VenueRegistry::order_notional` & `ClientRegistry::order_notional`** (and `RawNotional` re-exported in `ordstate_core::prelude`) for exact cumulative execution notional access without changing `OrderView` or C ABI `1.0`.
- **`MultiLegTracker::on_order_update_with_notional`** for exact multi-leg cashflow accounting across non-integer average fill prices (#18).
- **`OrderBookVenue::purge_terminal_order`** (plus `purge_terminal_contingent_group` and `purge_terminal_multileg`) for bounded-slab reclamation (#17).
- **`OrderBookVenue::submit_limit_with_expiry`** for explicit `TimeInForce::Day` and `TimeInForce::Gtd` deadlines (#19).

### Fixed
- **`ordstate-orderbook` preflight ledger capacity check (#14)**: validates taker and reachable resting maker `ledger_remaining_share` before matching on `OrderBook`, preventing book/registry divergence on `LedgerCapacityExceeded`.
- **`ordstate-orderbook` immediately matched icebergs (#15)**: uses `OrderBook::add_order_with_result` to propagate all immediate iceberg fills (full and partial) to `VenueRegistry` and contingent/multi-leg cascades.
- **`ordstate-orderbook` unfillable FOK rejection (#16)**: stages `ClientNewOrder` and submits to `OrderBook` before `EngineAcceptNew`, resolving rejected FOKs to terminal `Rejected` and removing active book mappings.
- **`ordstate-orderbook` DAY orders without `expire_at` (#19)**: rejected upfront with a clear `BridgeError::Unsupported` before touching `VenueRegistry` or `OrderBook`.

### Performance
- **`MultiLegTracker::on_order_update` (#20)**: O(1) fast path when a leg's cumulative quantity and terminal state are unchanged, and consolidated single-pass aggregate scan on real changes.

## [1.2.0] - 2026-12-10

Additive feature release on **C ABI `1.0`** and **Replay Schema `v3`** (100% backwards-compatible with `1.0.0` / `1.1.0`).

### Added
- **`ordstate-contingent` crate**: Pure, deterministic (`#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`) contingent & multi-leg orchestration crate layered cleanly above `ordstate-core`, supporting **OCO** (One-Cancels-Other with `OcoCancelPolicy::{OnFirstFill, OnFullFill}` and simultaneous `DualFillAnomaly` detection), **OTO** (One-Triggers-Other with `TriggerPolicy::{OnFullFill, OnFirstFill}`), **Bracket (OTOCO)**, and **Native Multi-Leg (`MultiLegTracker`)** with per-leg fills, ratio-balance tracking, `LeggedOut` risk detection, and exact signed net cashflow accounting across both `ClientRegistry` and `VenueRegistry`.
- **`ordstate-orderbook` crate**: `#![forbid(unsafe_code)]` integration bridge (`OrderBookVenue`) connecting `ordstate-core::VenueRegistry` and `ordstate-contingent` (OCO, OTO, Bracket, Multi-Leg) with [`orderbook-rs`](https://github.com/joaquinbejar/OrderBook-rs) live L3 matching.
- Updated `docs/images/order-types-and-states-1.png` to reflect all 7 `OrdType`s, 7 `TimeInForce` values, 4 execution modifiers, and `ordstate-contingent` strategies.

## [1.1.0] - 2026-12-05

Additive performance release on **C ABI `1.0`** and **Replay Schema `v3`** (100% backwards-compatible with `1.0.0`).

### Added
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
