# ordstate-orderbook

Deterministic integration bridge connecting [`ordstate-core`](../ordstate-core) (`VenueRegistry`) and [`ordstate-contingent`](../ordstate-contingent) (`ContingentOrchestrator` + `MultiLegTracker`) with [`orderbook-rs`](https://github.com/joaquinbejar/OrderBook-rs) (`OrderBook`).

- **Zero-unsafe (`#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`)**.
- **Isolated MSRV (`1.95`)**: Excluded from the root `ordstate` workspace so `ordstate-core`, `ordstate-contingent`, and `ordstate-ffi` retain MSRV `1.90.0` with minimal dependencies.
- **Full End-to-End Flow**:
  - `OrderBookVenue::submit_limit`, `submit_iceberg`, `submit_market`, `cancel_order`
  - Automatic `TradeResult` → `VenueInput::EngineFill` attribution for both taker and resting maker orders
  - Automatic contingent cascades: OCO sibling cancellation removes the losing leg from both the live `OrderBook` and `VenueRegistry`; OTO/Bracket triggers place armed child orders directly onto the live `OrderBook`
  - Native Multi-Leg per-leg fill tracking and exact `i128` signed net cashflow accounting across live L3 fills

## Running Tests

```bash
cargo test --manifest-path ordstate-orderbook/Cargo.toml
```
