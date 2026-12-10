# ordstate-contingent

Deterministic contingent order orchestration (**OCO**, **OTO**, and **Bracket / OTOCO**) layered cleanly above [`ordstate-core`](../ordstate-core).

- **Pure & Deterministic**: `#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`, no I/O, no wall clocks, no global state, and deterministic `BTreeMap` ordering for every emitted action and event.
- **Registry-Agnostic**: Works identically with both `ordstate_core::ClientRegistry` and `ordstate_core::VenueRegistry` by observing `OrderView` snapshots.
- **Supported Strategies**:
  - **OCO (One-Cancels-Other)**: Tracks two resting sibling legs (`LegRole::OcoA`, `LegRole::OcoB`). When one leg fills under `OcoCancelPolicy::{OnFirstFill, OnFullFill}`, emits `ContingentAction::CancelOrder` for the sibling. Detects simultaneous fill races and transitions to `GroupStatus::DualFillAnomaly` with `ContingentEvent::DualFillAnomaly`.
  - **OTO (One-Triggers-Other)**: Tracks an `Entry` leg and an armed `ChildOrderSpec`. When the entry satisfies `TriggerPolicy::{OnFullFill, OnFirstFill}`, emits `ContingentAction::SubmitOrder` for the host to submit and bind via `bind_triggered_leg`. If the entry closes without triggering, disarms the child and transitions to `GroupStatus::Canceled`.
  - **Bracket (OTOCO)**: Combines an `Entry` leg with an armed OCO exit pair (`TakeProfit` + `StopLoss`). Once triggered and bound, the exit legs follow full OCO + `DualFillAnomaly` semantics.
  - **Native Multi-Leg (`MultiLegTracker`)**: Coordinates `N >= 2` independent leg orders with integer ratios (e.g. vertical spreads, 1:2:1 butterflies, iron condors), per-leg fills (`LegFillProgress`), ratio-balance tracking (`RatioImbalance`), *legged-out* risk detection (`LeggedOut`), `cancel_remaining_legs` unwind, and exact fixed-point signed net cashflow notional (`signed_net_notional_raw`).
- **Lifecycle Controls**: Explicit `cancel_group(group_id, ts)` (disarms unsubmitted children and emits `CancelOrder` for every active leg) and `purge_terminal_group(group_id)` for bounded memory.

## Usage Pattern

```rust
use ordstate_contingent::{
    ContingentAction, ContingentOrchestrator, OcoCancelPolicy,
};
use ordstate_core::prelude::*;

let mut orch = ContingentOrchestrator::new();
// 1. Register two already-submitted resting orders as an OCO pair:
//    let group_id = orch.register_oco(tp_key, sl_key, OcoCancelPolicy::OnFirstFill)?;
// 2. Whenever ClientRegistry or VenueRegistry updates an order:
//    let view = registry.get_order(key)?;
//    let step = orch.on_order_update(key, &view, ts)?;
// 3. Execute step.actions (SubmitOrder / CancelOrder) against your registry and handle step.events.
```

See [`tests/contingent_integration.rs`](tests/contingent_integration.rs) for full end-to-end OCO, OTO, Bracket, dual-fill race, `ClientRegistry`, and `VenueRegistry` examples.
