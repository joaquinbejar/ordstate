[![License](https://img.shields.io/badge/license-MIT-blue)](./LICENSE)
[![Crates.io](https://img.shields.io/crates/v/ordstate-core.svg)](https://crates.io/crates/ordstate-core)
[![PyPI](https://img.shields.io/pypi/v/ordstate.svg)](https://pypi.org/project/ordstate/)
[![Go Reference](https://pkg.go.dev/badge/github.com/joaquinbejar/ordstate/ordstate-go.svg)](https://pkg.go.dev/github.com/joaquinbejar/ordstate/ordstate-go)
[![Downloads](https://img.shields.io/crates/d/ordstate-core.svg)](https://crates.io/crates/ordstate-core)
[![Stars](https://img.shields.io/github/stars/joaquinbejar/ordstate.svg)](https://github.com/joaquinbejar/ordstate/stargazers)
[![Issues](https://img.shields.io/github/issues/joaquinbejar/ordstate.svg)](https://github.com/joaquinbejar/ordstate/issues)
[![PRs](https://img.shields.io/github/issues-pr/joaquinbejar/ordstate.svg)](https://github.com/joaquinbejar/ordstate/pulls)

[![Build Status](https://img.shields.io/github/actions/workflow/status/joaquinbejar/ordstate/ci.yml)](https://github.com/joaquinbejar/ordstate/actions)
[![Documentation](https://img.shields.io/docsrs/ordstate-core)](https://docs.rs/ordstate-core)

# ordstate

A deterministic, zero-allocation, embeddable order state machine written in Rust with first-class Python (`PyO3` / `abi3`), Go (`cgo`), C11, C++20, and Java 22 (Panama FFM) bindings. `ordstate` models both the **authoritative venue** perspective and the **convergent client** perspective under FIX 4.4 lifecycle semantics without performing I/O, reading wall clocks, or allocating on the hot path.

## Key Features

- **Dual-Perspective Order State Machines**:
  - **`VenueRegistry`** (authoritative): 18 typed inputs covering two-phase new-order staging, fills, trade busts and corrections, pending cancel/replace chains with deferred tri-state `FieldUpdate` resolution, trailing-stop restatements (`EngineRestate`), cancel/replace rejections, expirations, stops, and quiesced snapshot export/import.
  - **`ClientRegistry`** (convergent): 20 typed inputs handling local submission, out-of-order execution reports, cancel/replace races, unsolicited restatements (including trigger visibility), broker snapshots, observation-boundary watermarks, freshness barriers, and explicit reconciliation triggers.
- **Orthogonal Product State**: Models acknowledgement (`AckState`), non-fill closure (`ClosureState`), pending cancel/replace slots, cumulative execution ledgers, and retired `ClOrdId` / `VenueOrderId` alias chains as independent axes—eliminating ad-hoc boolean flags and invalid state combinations.
- **Zero-Allocation Hot Path**: All slabs, open-addressing hash tables, alias indices, execution ledgers, and seen-report caches are pre-allocated once at registry creation (`try_new`). Every `apply(...)` call executes with **0 heap allocations** (verified across all 38 inputs by an automated allocation-counting test suite).
- **Exact Fixed-Point Financial Arithmetic**: Pure integer fixed-point quantities (`Qty`, `NonZeroQty`, `i64` with explicit scale `0..=12`), prices (`Price`), and `i128` accumulated notional (`RawNotional`) with checked arithmetic—zero floating-point rounding and zero silent saturation.
- **Pure & Deterministic Core**: `ordstate-core` enforces `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]`, performs no I/O, holds no global mutable state, reads no wall clocks, and ships a canonical input-log replay codec (`REPLAY_SCHEMA_VERSION = 3`) with a deterministic SHA-256 `config_digest`.
- **Polyglot Native ABI (`1.0`) & Language Packages**: `ordstate-ffi` exports 65 `extern "C"` symbols with an auto-generated C11 header (`ordstate.h`), a zero-overhead C++20 RAII wrapper (`ordstate.hpp`), native Python `abi3` wheels (`ordstate` on PyPI), an idiomatic Go module (`github.com/joaquinbejar/ordstate/ordstate-go`), and Java 22 Panama Foreign Function & Memory (FFM) support.
- **Contingent & Multi-Leg Orchestration (`ordstate-contingent`)**: Pure, deterministic `#![forbid(unsafe_code)]` orchestrator layered cleanly above `ordstate-core` supporting **OCO** (One-Cancels-Other with `OnFirstFill` / `OnFullFill` policies and `DualFillAnomaly` race detection), **OTO** (One-Triggers-Other), **Bracket (OTOCO)**, and **Native Multi-Leg (`MultiLegTracker`)** with per-leg fills, ratio tracking, `LeggedOut` detection, and exact signed net cashflow notional across both `ClientRegistry` and `VenueRegistry`.
- **Machine-Checked Specifications**: Exhaustive transition tables (`docs/transitions.md`, 701 generated transitions), C11 `_Static_assert` layout canaries across all 60 concrete ABI structs (plus 2 opaque handles), Miri verification, AddressSanitizer/UBSan test suites, and 5 `cargo-fuzz` targets.

## Design Goals

1. **Deterministic & Reproducible**: Identical input streams and `RegistryConfig` values always produce byte-for-byte identical state transitions, outputs, and replay records across platforms and languages.
2. **Zero Allocation & Bounded Memory**: Fixed upper bounds on orders, aliases, ledger entries, and seen-report fingerprints are validated upfront so latency stays predictable under burst load and adversarial churn.
3. **Explicit Uncertainty Over Silent Corruption**: When a client observes stale snapshots, numeric overflows, ambiguous trade corrections, or out-of-order reports without provable observation boundaries, `ordstate` surfaces explicit `Outcome::Uncertain` / `RequestReconcile` signals rather than guessing.
4. **Protocol-Faithful FIX 4.4 Semantics**: Implements FIX 4.4 Appendix D race-condition matrices (including pending-cancel/replace vs. fill races, `OrigClOrdID` alias chaining, and `ExecId` deduplication) with every intentional deviation documented in [docs/fix-deviations.md](docs/fix-deviations.md).
5. **Minimal Dependency Footprint**: `ordstate-core` depends only on `thiserror` at runtime (no `serde`, no `tokio`, no `tracing`, no `rust_decimal`), keeping compile times fast and the trusted computing base tiny.

## Use Cases

- **Matching Engines & Exchange Gateways**: Embed `VenueRegistry` directly inside a matching engine or sequencer to own authoritative order state, validate cancel/replace chains, and emit canonical `ExecutionReport` / `OrderCancelReject` outputs.
- **Order Management Systems (OMS) & Execution Gateways**: Embed `ClientRegistry` to track broker-acknowledged state, reconcile out-of-order WebSocket/FIX feeds, and detect divergence via observation-boundary watermarks.
- **Multi-Language Trading Infrastructure**: Share one verified Rust state machine across Rust, C11, C++20, Go, and Java 22 services via a single static/shared library and flat C ABI.
- **Deterministic Simulation & Replay**: Record canonical binary input logs and replay historical sessions offline to reproduce incidents or verify strategy behavior identically.

### Scope & Non-Goals (v1)

`ordstate` is deliberately focused on deterministic order lifecycle state and accounting. It does **not** include:

- Matching engines, price-level L2/L3 order books, or market data ingestion.
- Pre-trade risk engines, buying-power checks, or instrument tick/lot registries (handled by the host at the two-phase venue admission seam).
- Order routing, FIX session/network framing, broker adapters, persistence/WAL storage, position keeping, P&L, or fees.
- Native per-leg multi-leg transitions inside `ordstate-core` (contingent orchestration for OCO, OTO, Bracket, and native per-leg Multi-Leg strategies is provided as a separate pure layer in [`ordstate-contingent`](ordstate-contingent/)).
- Async runtimes, threads, internal locks, wall clocks, or global mutable state.

## Supported Orders

An order combines **7 order types × 7 times in force** with orthogonal execution modifiers (`POST_ONLY`, `ALL_OR_NONE`, iceberg `display_qty`, `min_qty`) and trailing/pegged `PriceSpec` terms, on either side (`Buy` / `Sell`), for either a single instrument or a package combo (vertical spreads, iron condors, combo bags modeled as one order with signed or zero net price).

![Supported Orders in ordstate](docs/images/order-types-and-states-1.png)

### Order Types (`OrdType`)

| Order Type | `limit_px` | `stop_px` | `price_spec` | Behavior |
|------------|------------|-----------|--------------|----------|
| `Market` | Must be absent | Must be absent | `None` | Executes at market without a limit price. |
| `Limit` | Required | Must be absent | `None` | Rests or executes at `limit_px` or better. |
| `Stop` | Must be absent | Required | `None` | Fills are refused until the venue engine triggers the stop (`EngineTriggerStop`). |
| `StopLimit` | Required | Required | `None` | Same trigger guard; `stop_px` cannot be replaced after the stop has triggered. |
| `TrailingStop` | Must be absent | Engine-owned | `Trail` (no `limit_offset`) | Engine updates `stop_px` via `EngineRestate` (monotonic `restate_rev`) and locks it at `EngineTriggerStop`. |
| `TrailingStopLimit` | Absent until trigger | Engine-owned | `Trail` (with `limit_offset`) | Engine supplies `activated_limit_px` at `EngineTriggerStop`, emitting `Restated(TriggerActivated)` for client convergence. |
| `Pegged` | Optional (cap/floor) | Must be absent | `Peg` (`Primary`/`Market`/`Midpoint`/`Last` + optional offset) | Effective peg price is computed by the matching engine; `limit_px` acts as an optional price cap/floor. |

### Time in Force (`TimeInForce`)

| Time in Force | `expire_at` | Who Ends the Order |
|---------------|-------------|--------------------|
| `Day` | Required (caller-supplied) | Timer (`VenueTimer`), then the venue engine confirms expiry (`EngineExpire`). |
| `Gtc` | Optional | Cancel or fill. |
| `Gtd` | Required | Timer (`VenueTimer`), then the venue engine confirms expiry (`EngineExpire`). |
| `Ioc` | Optional | The matching engine: must cancel any unfilled remainder immediately. |
| `Fok` | Optional | All-or-nothing: the library refuses to cancel or expire a partially filled `Fok` order. |
| `AtTheOpen` (`OPG`) | Optional (effective expiry only) | Opening auction cross / venue expiry. |
| `AtTheClose` (`CLO`) | Optional (effective expiry only) | Closing auction cross / venue expiry. |

### Execution Modifiers

- `ExecInstFlags::POST_ONLY` (bit 0): Permitted on `Limit` and `Pegged` with `Day`/`Gtc`/`Gtd`; validated and echoed for matching-engine enforcement.
- `ExecInstFlags::ALL_OR_NONE` (bit 1): Incompatible with `Ioc`, `Fok`, and `display_qty`; enforces the same partial-closure guard as `Fok` on `VenueRegistry` (while allowing multi-print atomic fills) and emits `AllOrNonePartialClosure` on `ClientRegistry`.
- `display_qty` (`MaxFloor`, `<= order_qty`) and `min_qty` (`MinQty`, `<= order_qty`): Validated, stored, replaceable via tri-state `FieldUpdate::{Keep, Set, Clear}`, and echoed on event terms.

Also fixed in v1: order quantity is strictly positive (`NonZeroQty`), and at most **one** cancel request and **one** replace request may be in flight per order at a time.

## Domain Model & Fixed-Point Arithmetic

### Identifiers

| Type | Representation | Semantics & Scope |
|------|----------------|-------------------|
| `OrderKey` | `u64` packed (`slot_index: u32` + `generation: u32`, `0` invalid) | Stable internal handle for one logical order. Slot retires permanently if `generation == u32::MAX` on purge. |
| `ExtId` | Inline `[u8; 64]` + `len: u8` (`len <= 64`) | Opaque fixed-capacity external identifier; never truncated. |
| `ClOrdId` | Newtype over `ExtId` | Client order/request ID (FIX tag 11 / 41), unique within one registry's namespace. |
| `VenueOrderId` | Newtype over `ExtId` | Venue-assigned order ID (FIX tag 37), lineage-tracked across non-atomic swaps. |
| `ExecId` | Newtype over `ExtId` | Execution/report ID (FIX tag 17 / 19), compared by exact byte equality (never hash-only). |
| `InstrumentId` | Newtype over `ExtId` | Opaque instrument or package combo identifier stored per order. |
| `ObsBoundary` | `{ epoch: u64, seq: NonZeroU64 }` | Causal observation watermark; comparable iff `a.epoch == b.epoch`. |
| `Timestamp` | `u64` (UTC nanoseconds) | Caller-supplied timestamp; `ordstate` never reads a clock or orders inputs by timestamp. |
| `UserData` | `u64` | Opaque caller metadata per order (`0` default). |

### Exact Fixed-Point Scales

All prices and quantities use signed 64-bit integer mantissas (`i64`) with explicit base-10 scale `0..=12` (`MAX_SCALE = 12`), and accumulated notional uses `i128` (`RawNotional`, scale up to `24`):

1. **Command term scales (`term_price_scale`, `term_qty_scale`)**: Supplied at order admission and immutable for the order's lifetime; local commands always validate against them.
2. **Accepted broker term scales (`accepted_price_scale`, `accepted_qty_scale`)**: Equal to `term_*_scale` on `VenueRegistry`; on `ClientRegistry`, ordered broker facts (`OnRestated`, `OnReplaced`, `OnOrderSnapshot`) may widen them losslessly using all-or-nothing checked arithmetic.
3. **Accounting scales (`acct_price_scale`, `acct_qty_scale`)**: Govern `cum_executed`, `cum_accounted`, `cum_adjustments`, `cum_reported`, `reported_leaves`, ledger entries, and `notional`.
4. **Average price (`avg_px()`)**: Computed on demand from `notional / cum_executed` using integer symmetric half-even rounding (never stored pre-rounded). Any checked arithmetic overflow on the client preserves prior terms and surfaces `needs_reconciliation = true` + `Anomaly::NumericOverflow`.

## State Model & `OrdStatus` Projection

`ordstate` does **not** store a single mutable status enum. Instead, every order stores an **orthogonal product state** and derives the FIX 4.4 `OrdStatus` (tag 39) via a total, deterministic projection:

| Component | Stored Fields | Meaning |
|-----------|---------------|---------|
| `ack` | `AckState { Unacknowledged, Acknowledged }` | Whether the venue has acknowledged the order. |
| `closure` | `ClosureState { Open, Rejected, Canceled, Expired }`, `closure_source` | Non-fill closure state and provenance (`VenueFact` vs. `LocalInference`). |
| `terms` | `instrument_id`, `side`, `ord_type`, `tif`, scales, `order_qty`, `limit_px`, `stop_px`, `expire_at`, `deadline_rev`, `is_triggered` | Active order parameters and timer revision. |
| `accounting` | `cum_executed`, `cum_adjustments`, `cum_accounted`, `notional`, `cum_reported`, `reported_leaves`, `reported_avg_px` | Exact execution sum, downstream-accounted total, and causally ordered venue-reported view. |
| `pending_cancel` | `Option<PendingCancel { req_cl_ord_id }>` | At most one in-flight cancel request. |
| `pending_replace` | `Option<PendingReplace { req_cl_ord_id, new_* }>` | At most one in-flight replace request. |
| `watermarks` | `needs_reconciliation`, `history_incomplete`, `unbounded_anchor`, `cutover`, independent execution/lifecycle/terms/snapshot watermarks | Reconciliation flags, freshness latch, and causal ordering watermarks. |
| `aliases` | `active_cl_ord_id`, `active_venue_order_id`, bounded retired alias chain, `user_data` | Scoped identity lineage across cancel/replace chains. |

### Total 9-Value `OrdStatus` Projection (First Match Wins)

| Precedence | Product-State Condition | `OrdStatus` (FIX Tag 39) |
|------------|-------------------------|--------------------------|
| 1 | `closure == Rejected` | `Rejected` (`'8'`) |
| 2 | `closure == Canceled` | `Canceled` (`'4'`) |
| 3 | `closure == Expired` | `Expired` (`'C'`) |
| 4 | `closure == Open && pending_cancel.is_some()` | `PendingCancel` (`'6'`) |
| 5 | `closure == Open && pending_replace.is_some()` | `PendingReplace` (`'E'`) |
| 6 | `closure == Open && effective_leaves == 0 && effective_cum > 0` | `Filled` (`'2'`) |
| 7 | `closure == Open && effective_cum > 0` | `PartiallyFilled` (`'1'`) |
| 8 | `closure == Open && ack == Acknowledged` | `New` (`'0'`) |
| 9 | `closure == Open && ack == Unacknowledged` | `PendingNew` (`'A'`) |

Transition dispatch operates strictly on the underlying product state, never on projected `OrdStatus`. See [docs/fix-deviations.md](docs/fix-deviations.md) for the FIX 4.4 Appendix D precedence rules as mapped in `ordstate` and intentional refinements.

### Perspective Invariants

| Invariant | Venue (`VenueRegistry` — Authority) | Client (`ClientRegistry` — Convergent Mirror) |
|-----------|-------------------------------------|-----------------------------------------------|
| `cum_executed + leaves == order_qty` (when `Open`) | **Enforced** (`Err` on violation, including `EngineCorrect`) | **Observed** (`reported_leaves` stored as reported) |
| `cum_executed <= order_qty` | **Enforced** (`Overfill` error on fill or correction) | **Observed** (applies + `Anomaly::Overfill`; `order_qty` untouched) |
| `cum_executed` monotonicity | Monotonic except `EngineBust` / `EngineCorrect` | Monotonic except ledger-verified `OnTradeCancel` / `OnTradeCorrect` |
| Terminal absorption | `Rejected` / `Canceled` / `Expired` reject fills and commands; `Filled` accepts busts/corrections only | `VenueFact` closures keep status while absorbing late fills; `LocalInference` closures are reversed by valid venue facts |
| `ExecId` uniqueness | Strictly unique within seen-report horizon | Unique within seen-report table; guarded by freshness barrier when `history_incomplete` |
| Alias bijection & pinning | Active + pending aliases pinned; every live index entry points to its owning order | Same |

## State Transitions

### Venue Perspective (The Authority)

Admission on the venue is **two-phase**: remote client requests (`ClientNewOrder`, `ClientCancelRequest`, `ClientReplaceRequest`) stage orders or pending slots, and external engine decisions (`EngineAccept*`, `EngineReject*`, `EngineFill`, `EngineBust`, `EngineCorrect`, `EngineExpire`) commit or reject them.

![Venue Order State Transitions](docs/images/order-types-and-states-2.png)

Key reading notes:
- **Working** groups `New` (`cum == 0`) and `PartiallyFilled` (`0 < cum < order_qty`).
- A `ClientNewOrder` that fails structural validation emits an immediate `EmitExecReport(Rejected)` and allocates no order slot.
- `EngineAcceptCancel` handles both requested (`Some(req_cl_ord_id)`) and unsolicited (`None`) cancels.
- Fills require an acknowledged order (and a triggered stop for `Stop`/`StopLimit`). A full fill while a cancel or replace is in flight clears the pending slot and emits `EmitCancelReject(TooLateToCancel)`.
- `EngineTriggerStop` and `VenueTimer` do not change `OrdStatus`: the first arms the stop, and the second emits `Notification::ExpiryDue` for the host engine to confirm via `EngineExpire`.
- Terminal orders (`Filled`, `Rejected`, `Canceled`, `Expired`) remain queryable and eligible for post-trade busts/corrections until explicitly removed with `VenuePurge`.

### Client Perspective (The Convergent Mirror)

`ClientRegistry` uses the same nine `OrdStatus` values and product-state projection, but follows whatever the venue reports in arbitrary arrival order:

| Situation | Client Behavior |
|-----------|-----------------|
| Fill arrives before acknowledgement | Applied immediately; order becomes `Acknowledged` (`PendingNew` → `PartiallyFilled` or `Filled`). |
| Local send failure or immediate `OrderNotFound` | Closed as `Rejected` (`ClosureSource::LocalInference`); a later valid venue fact reopens it. |
| Fill arrives after venue closed the order | Quantity is booked, status stays `Canceled` or `Expired`, emits `Anomaly::LateFillAfterClose`. |
| Local expiry timer fires (`ClientTimer`) | Never sets `Expired` unilaterally; emits `Effect::QueryOrder` so the host queries the venue. |
| Reported cumulative qty exceeds `order_qty` | Applied, emits `Anomaly::Overfill`. |
| Venue reports status outside the 9 core states (`DoneForDay`, `Suspended`, `Stopped`, `Calculated`) | Quantities still apply, emits `Anomaly::UnsupportedStatus`. |
| Authoritative snapshot arrives (`OnOrderSnapshot`) | Order converges to the snapshot subject to observation-boundary watermark and rollback guards. |
| Report cannot be trusted or causally ordered | Not applied; flags `needs_reconciliation = true` and refuses local replaces until a snapshot clears it. |

### FIX 4.4 `ExecType` (Tag 150) → Client Input Mapping

| FIX 4.4 `ExecType` (Tag 150) | Target `ClientInput` |
|------------------------------|----------------------|
| `'0'` (`New`) | `OnAckNew` |
| `'4'` (`Canceled`) | `OnCanceled` |
| `'5'` (`Replaced`) | `OnReplaced` |
| `'6'` (`PendingCancel`) / `'E'` (`PendingReplace`) / `'A'` (`PendingNew`) | Optional `OnOrderSnapshot { authoritative: false, .. }` |
| `'8'` (`Rejected`) | `OnRejectNew` |
| `'C'` (`Expired`) | `OnExpired` |
| `'D'` (`Restated`) | `OnRestated` |
| `'F'` (`Trade`) / FIX 4.2 `'1'`, `'2'` | `OnExecution` |
| `'G'` (`TradeCorrect`) | `OnTradeCorrect` |
| `'H'` (`TradeCancel`) | `OnTradeCancel` |
| `'I'` (`OrderStatus`) | `OnOrderSnapshot` |
| `'3'` (`DoneForDay`) / `'9'` (`Suspended`) | `OnOrderSnapshot` or `OnRestated` carrying `ReportedStatus` |
| `35=9` (`OrderCancelReject`) | `OnCancelReject` |

## Workspace Architecture

```text
ordstate-cpp (header-only C++20 RAII wrapper; zero business logic)
      │
      ▼  #include "ordstate.h"
ordstate-ffi (cdylib + staticlib; ONLY crate with unsafe; 65 C11 symbols)
      │
      ▼  Rust crate dependency
ordstate-core (pure Rust; #![forbid(unsafe_code)]; no I/O, clocks, threads, async)
      ▲
      │  Rust crate dependency
ordstate-contingent (pure Rust; OCO, OTO, Bracket, Multi-Leg per-leg fills)
```

```text
ordstate/
├── ordstate-core/          # Pure Rust core (#![forbid(unsafe_code)], #![deny(missing_docs)])
│   ├── src/
│   │   ├── types/          # Fixed-point Qty/Price, IDs, enums, config, outcomes, timestamps
│   │   ├── state/          # Orthogonal OrderState, invariants, execution ledger
│   │   ├── storage/        # Generational Slab and keyed open-addressing AliasIndex
│   │   ├── venue/          # VenueRegistry, 18 VenueInput variants, VenueOutput
│   │   ├── client/         # ClientRegistry, 20 ClientInput variants, watermark reconciler
│   │   └── replay/         # Canonical binary input codec + SHA-256 config_digest
│   ├── benches/            # Criterion latency benchmarks + p50/p99 percentile suite
│   └── tests/              # Transition tables, property tests, trace replay harness
├── ordstate-contingent/    # Pure Rust orchestrator (OCO, OTO, Bracket, Multi-Leg per-leg fills)
├── ordstate-orderbook/     # Integration bridge connecting VenueRegistry + contingent with orderbook-rs
├── ordstate-ffi/           # C11 FFI crate (65 exported symbols, panic-safe boundary)
│   ├── include/ordstate.h  # cbindgen-generated C11 header
│   └── tests/              # C11 (ASan/UBSan + layout canaries), Go (cgo -race), Java 22 (FFM), zero-alloc
├── ordstate-cpp/           # Header-only C++20 RAII wrapper (include/ordstate.hpp)
├── ordstate-py/            # Python bindings via PyO3 + maturin (abi3, Python 3.9+)
├── ordstate-go/            # Idiomatic Go module via cgo + pkg-config over C ABI 1.0
├── fuzz/                   # 5 libFuzzer targets (venue, client, FFI venue, FFI client, replay codec)
└── docs/                   # Generated transition tables, ABI spec, FIX 4.4 deviations, diagrams
```

### Feature Flags (`ordstate-core`)

| Feature | Default | Description |
|---------|---------|-------------|
| `venue` | Yes | Enables `ordstate_core::venue` (`VenueRegistry`, `VenueInput`, `VenueOutput`). |
| `client` | Yes | Enables `ordstate_core::client` (`ClientRegistry`, `ClientInput`, `ClientOutput`). |
| `strict-invariants` | No | Runs full structural invariant assertions after every transition in release builds. |

You can build a minimal single-perspective core by disabling default features:

```toml
[dependencies]
ordstate-core = { version = "1.0", default-features = false, features = ["client"] }
```

## Status

`ordstate` is currently at **`v1.2.1`** (**C ABI `1.0`**, **Replay Schema `v3`**, MSRV **Rust `1.90.0`**). All verification gates—unit/property suites, zero-allocation coverage across all 38 inputs, generated transition tables (701 transitions), synthetic multi-broker profile simulations (tastytrade, IBKR, IG, Hyperliquid; validated via synthetic simulation rather than live broker captures), C11/C++20 ASan+UBSan tests, Miri FFI tests, Go `cgo -race` tests, Java 22 Panama FFM tests, Windows LLP64 layout canaries, MSRV 1.90.0, feature-matrix builds, and fuzz targets—pass.

## Quick Start

### Rust (`ordstate-core`)

Add `ordstate-core` to your `Cargo.toml`:

```toml
[dependencies]
ordstate-core = "1.0"
```

#### Venue Perspective (`VenueRegistry`)

```rust
use ordstate_core::prelude::*;

fn main() -> Result<(), OrdstateError> {
    // Pre-allocate all storage once (zero heap allocations during apply).
    let config = RegistryConfig::for_orders(1_024, [0x42; 16]);
    let mut venue = VenueRegistry::try_new(config)?;
    let mut out_buf = [None; MAX_OUTPUTS_PER_CALL];

    let cl_ord_id = ClOrdId::try_new(b"ORD-0001")?;
    let instrument = InstrumentId::try_new(b"BTC-USD")?;
    let qty = Qty::try_new(100, 0)?;
    let px = Price::try_new(50_000_00, 2)?;

    // 1. Stage incoming client order
    let res = venue.apply(
        VenueInput::ClientNewOrder {
            cl_ord_id,
            report_exec_id: ExecId::try_new(b"R-NEW-1")?,
            instrument_id: instrument,
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            exec_inst: ExecInstFlags::NONE,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty,
            limit_px: Some(px),
            stop_px: None,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            expire_at: None,
            user_data: UserData(0),
            ts: Timestamp(1_000),
        },
        &mut out_buf,
    )?;
    let key = res.key.expect("staged order key");

    // 2. Engine accepts the order and assigns a VenueOrderId
    let _ = venue.apply(
        VenueInput::EngineAcceptNew {
            key,
            exec_id: ExecId::try_new(b"E-ACK-1")?,
            venue_order_id: VenueOrderId::try_new(b"V-9001")?,
            ts: Timestamp(2_000),
        },
        &mut out_buf,
    )?;

    // 3. Engine records a partial fill
    let _ = venue.apply(
        VenueInput::EngineFill {
            key,
            exec_id: ExecId::try_new(b"E-FILL-1")?,
            last_qty: NonZeroQty::try_new(40, 0)?,
            last_px: px,
            ts: Timestamp(3_000),
        },
        &mut out_buf,
    )?;

    let view = venue.get_order(key)?;
    assert_eq!(view.cum_executed.mantissa(), 40);
    assert_eq!(view.leaves_qty.mantissa(), 60);
    Ok(())
}
```

### C11 (`ordstate-ffi`)

Build the static/shared library with `cargo build --release -p ordstate-ffi` and include [`ordstate-ffi/include/ordstate.h`](ordstate-ffi/include/ordstate.h):

```c
#include <assert.h>
#include <string.h>
#include "ordstate.h"

int main(void) {
    ordstate_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.struct_size = (uint32_t)sizeof(cfg);
    cfg.max_orders = 1024;
    cfg.max_aliases = 4096;
    cfg.max_aliases_per_order = 4;
    cfg.max_ledger_entries = 4096;
    cfg.max_execs_per_order = 16;
    cfg.max_seen_reports = 4096;
    cfg.hash_seed[0] = 0x42;

    ordstate_venue_t *venue = NULL;
    ordstate_diag_t diag;
    memset(&diag, 0, sizeof(diag));
    diag.struct_size = (uint32_t)sizeof(diag);

    assert(ordstate_venue_create(&cfg, &venue, &diag) == ORDSTATE_STATUS_OK);
    // ... submit inputs via ordstate_venue_on_client_new(...), etc.
    ordstate_venue_free(venue);
    return 0;
}
```

### C++20 (`ordstate-cpp`)

Include the header-only RAII wrapper [`ordstate-cpp/include/ordstate.hpp`](ordstate-cpp/include/ordstate.hpp) alongside `ordstate.h`:

```cpp
#include <cassert>
#include "ordstate.hpp"

int main() {
    ordstate_config_t cfg{};
    cfg.struct_size = static_cast<uint32_t>(sizeof(cfg));
    cfg.max_orders = 1024;
    cfg.max_aliases = 4096;
    cfg.max_aliases_per_order = 4;
    cfg.max_ledger_entries = 4096;
    cfg.max_execs_per_order = 16;
    cfg.max_seen_reports = 4096;
    cfg.hash_seed[0] = 0x42;

    ordstate::VenueHandle venue;
    assert(ordstate::VenueHandle::create(cfg, venue) == ORDSTATE_STATUS_OK);
    // RAII handle automatically destroys the registry on scope exit.
    return 0;
}
```

### Python (`ordstate`)

Install prebuilt `abi3` wheels from PyPI (Python 3.9+, no Rust compiler required):

```bash
pip install ordstate
```

```python
from ordstate import Price, Qty, RegistryConfig, VenueRegistry

reg = VenueRegistry(RegistryConfig(max_orders=64))
res = reg.client_new_order(
    cl_ord_id="ORD-1",
    report_exec_id="R-0",
    instrument_id="AAPL",
    side="buy",
    ord_type="limit",
    tif="gtc",
    qty=Qty.from_str("100"),
    limit_px=Price.from_str("101.25"),
    ts=1_000,
)
key = res["outputs"][0]["order_key"]
reg.engine_accept_new(key, "E-1", "VID-1", ts=2_000)
reg.engine_fill(key, "F-1", Qty.from_str("40"), Price.from_str("101.20"), ts=3_000)

view = reg.get_order(key)
assert view.ord_status == "partially_filled"
assert view.leaves_qty == Qty.from_str("60")
```

See [`ordstate-py/README.md`](ordstate-py/README.md) for full documentation.

### Go (`ordstate-go`)

Install the Go module (links against `libordstate` ABI `1.0` via `pkg-config`; prebuilt archives are attached to every [GitHub Release](https://github.com/joaquinbejar/ordstate/releases)):

```bash
go get github.com/joaquinbejar/ordstate/ordstate-go@v1.2.1
```

```go
cfg := ordstate.DefaultConfig(64)
reg, err := ordstate.NewVenueRegistry(cfg)
if err != nil {
    panic(err)
}
defer reg.Close()

out, _ := reg.ClientNewOrder(ordstate.VenueNewOrder{
    ClOrdID: "ORD-1", ReportExecID: "R-0", InstrumentID: "AAPL",
    Side: ordstate.SideBuy, OrdType: ordstate.OrdTypeLimit, TIF: ordstate.TIFGtc,
    TermPriceScale: 2, TermQtyScale: 0,
    Qty: ordstate.Qty{Mantissa: 100, Scale: 0},
    LimitPx: &ordstate.Price{Mantissa: 10125, Scale: 2},
    TS: 1_000,
})
_, _ = reg.EngineAcceptNew(out.OrderKey, "E-1", "VID-1", 2_000)
```

See [`ordstate-go/README.md`](ordstate-go/README.md) for `ordstate.pc` setup and full examples.

### Java 22 (Panama FFM)

An end-to-end Java 22 Panama FFM smoke test is included at [`ordstate-ffi/tests/java/SmokeTest.java`](ordstate-ffi/tests/java/SmokeTest.java).

## Performance Analysis

Full latency percentiles (`p50`, `p95`, `p99`, `p99.9`), sustained throughput (`ops/sec`), methodology, and reproduction commands across **Rust**, **C11 FFI**, **Go**, and **Python** live in [**`BENCHMARKS.md`**](BENCHMARKS.md).

Representative single-threaded numbers on Apple Silicon (M5 Max, release profile, `lto = "thin"`, `codegen-units = 1`; absolute numbers are hardware- and workload-dependent):

| Binding & Workload | Ops / Cycle | p50 / Mean (cycle) | Per-Transition | Sustained Throughput |
|---|---:|---:|---:|---:|
| **Rust** `venue_4apply_no_record` (`apply_no_record`) | 4 | 253.9 ns (p50) | **63.5 ns/op** | **15.70 M ops/s** |
| **Rust** `venue_4apply_lifecycle` (`New → Ack → Fill → Purge`) | 4 | 279.9 ns (p50) | **70.0 ns/op** | **13.69 M ops/s** |
| **Rust** `client_4apply_no_record` (`apply_no_record`) | 4 | 329.4 ns (p50) | **82.4 ns/op** | **11.65 M ops/s** |
| **Rust** `venue_lookup_and_view` (4,096 live orders) | 1 | 27.3 ns (p50) | **27.3 ns/op** | **33.88 M ops/s** |
| **C11 FFI** `ffi_venue_4apply` (full C ABI `1.0` + 144 B arena) | 4 | 466.9 ns (mean) | **116.7 ns/op** | **8.57 M ops/s** |
| **Go (`cgo`)** `BenchmarkVenueLifecycle4Apply` | 4 | 733.3 ns (mean) | **183.3 ns/op** | **5.45 M ops/s** |
| **Python (`PyO3`)** `python_venue_4apply` | 4 | 4,833.0 ns (p50) | **1,208.2 ns/op** | **0.79 M ops/s** |

### Memory & Allocation Guarantees

- **Zero Hot-Path Heap Allocations**: Verified by [`ordstate-ffi/tests/zero_alloc.rs`](ordstate-ffi/tests/zero_alloc.rs) using a custom `#[global_allocator]` counting wrapper across all **38 inputs** (18 venue + 20 client).
- **Predictable O(1) Storage**: Generational `Slab` + keyed open-addressing `AliasIndex` + fixed-capacity `LedgerPool` eliminate pointer chasing and dynamic resizing during trading hours.

## Documentation & Specifications

- [**Transition Tables (`docs/transitions.md`)**](docs/transitions.md) — Machine-generated reference of all 701 venue and client state transitions, verified on every CI run via `make transitions-check`.
- [**C11 ABI Specification (`docs/abi.md`)**](docs/abi.md) — Memory ownership, error codes, thread-safety contract, struct layout stability, and symbol inventory for `ordstate-ffi`.
- [**FIX 4.4 Deviations (`docs/fix-deviations.md`)**](docs/fix-deviations.md) — Explicit catalog of intentional refinements over FIX 4.4 Appendix D.

## Makefile Commands

This project includes a `Makefile` with targets for local development, cross-language testing, and pre-push verification:

### Build & Quality

```sh
make fmt               # Check rustfmt formatting
make clippy            # Run clippy across all targets and features (-D warnings)
make test              # Run full Rust test suite (--all-features --workspace)
make release           # Build release workspace binaries and libraries
make msrv              # Verify compilation on MSRV (Rust 1.90.0)
make feature-matrix    # Verify clippy across all feature combinations
```

### FFI, Sanitizers & Cross-Language Tests

```sh
make header-gen        # Regenerate ordstate-ffi/include/ordstate.h via cbindgen
make header-check      # Verify committed C11 header matches cbindgen output
make c-test            # Build and run C11 layout canaries + smoke tests (ASan + UBSan)
make cpp-test          # Build and run C++20 RAII smoke tests (ASan + UBSan)
make go-test           # Build and run Go cgo Venue + Client tests (-race)
make miri              # Run nightly Miri over ordstate-ffi
```

### Specifications, Benchmarks & Pre-Push

```sh
make transitions-gen   # Regenerate docs/transitions.md from core state machines
make transitions-check # Verify docs/transitions.md is up to date
make bench             # Compile Criterion benchmarks
make hygiene           # Run public repository hygiene checks
make pre-push          # Full local gate (fmt, clippy, test, release, header, transitions, c, cpp, miri, hygiene)
```

## Contribution and Contact

Contributions are welcome! To contribute:

1. Fork the repository.
2. Create a feature or bug-fix branch.
3. Make your changes and run `make pre-push` to verify formatting, lints, tests, headers, transition tables, sanitizers, and Miri.
4. Commit your changes and push your branch to your fork.
5. Open a pull request against `main`.

### Contact Information

- **Author**: Joaquín Béjar García
- **Email**: jb@taunais.com
- **Telegram**: [@joaquin_bejar](https://t.me/joaquin_bejar)
- **Repository**: <https://github.com/joaquinbejar/ordstate>
- **Documentation**: <https://docs.rs/ordstate-core>

**License**: MIT
