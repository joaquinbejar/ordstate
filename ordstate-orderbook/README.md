# ordstate-orderbook

Deterministic integration bridge connecting [`ordstate-core`](../ordstate-core) (`VenueRegistry`) and [`ordstate-contingent`](../ordstate-contingent) (`ContingentOrchestrator` + `MultiLegTracker`) with [`orderbook-rs`](https://github.com/joaquinbejar/OrderBook-rs) (`OrderBook`).

- **Zero-unsafe (`#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`)**.
- **Isolated MSRV (`1.95`)**: Excluded from the root `ordstate` workspace so `ordstate-core`, `ordstate-contingent`, and `ordstate-ffi` retain MSRV `1.90.0` with minimal dependencies.
- **Full End-to-End Flow**:
  - `OrderBookVenue::submit_limit`, `submit_iceberg`, `submit_market`, `cancel_order`
  - Automatic `TradeResult` → `VenueInput::EngineFill` attribution for both taker and resting maker orders
  - Automatic contingent cascades: OCO sibling cancellation removes the losing leg from both the live `OrderBook` and `VenueRegistry`; OTO/Bracket triggers place armed child orders directly onto the live `OrderBook`
  - Native Multi-Leg per-leg fill tracking and exact `i128` signed net cashflow accounting across live L3 fills

## Execution-Ledger Capacity Limits

With `RegistryConfig::allow_venue_ledger_eviction = false` (the default), `VenueRegistry` enforces bounded per-order (`max_execs_per_order`, default `16`) and shared (`max_ledger_entries`, `max_seen_reports`) execution history pools:

- Before matching, `OrderBookVenue` preflights exact price-time capacity so an incoming order whose fills would exceed `max_execs_per_order`, `max_ledger_entries`, or `max_seen_reports` is rejected with `StorageError::LedgerCapacityExceeded` before touching the book.
- Any resting maker whose `ledger_remaining_share` reaches `0` after a partial fill is unsolicited-canceled from the book and registry so it never freezes its price level.
- Crossed stop orders whose activation exceeds current ledger capacity remain pending and emit `ContingentEvent::StopTriggerDeferred` once on deferral. Subsequent trade prints skip already-deferred stops in O(1) while the opposing book side and ledger capacity remain unchanged (and re-evaluate automatically when opposing-side liquidity changes or ledger pool capacity is freed). Calling `evaluate_stops` re-evaluates all crossed deferred stops and emits `StopTriggerDeferred` for any that remain deferred; hosts should call `evaluate_stops` to explicitly wake deferred stops.
- For workloads that allow unbounded fill counts per order with degradable execution history, enable `RegistryConfig::allow_venue_ledger_eviction = true` or increase `max_execs_per_order` / `max_ledger_entries` / `max_seen_reports`.

## Running Tests

```bash
cargo test --manifest-path ordstate-orderbook/Cargo.toml
```
