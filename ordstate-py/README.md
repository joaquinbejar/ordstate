# `ordstate` (Python)

Python bindings for [`ordstate-core`](https://crates.io/crates/ordstate-core) built with PyO3 and `maturin` (`abi3`, Python 3.9+).

## Features

- **Exact fixed-point math**: `Price` and `Qty` never convert through IEEE-754 floats.
- **Venue & Client perspectives**: `VenueRegistry` (authoritative) and `ClientRegistry` (convergent).
- **Deterministic replay**: every non-error transition caches its canonical binary replay record (`last_record()`), replayable via `replay_record()`.
- **Full typing**: PEP 561 `py.typed` marker and `_ordstate.pyi` stubs.

## Local Build & Test

```bash
cd ordstate-py
uv run --with maturin --with pytest maturin develop --release
uv run --with pytest pytest -v
```

## Quickstart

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
reg.engine_accept_new(key, "E-1", "V-1", ts=2_000)
reg.engine_fill(key, "F-1", Qty.from_str("40"), Price.from_str("101.20"), ts=3_000)

view = reg.get_order(key)
assert view.ord_status == "partially_filled"
assert view.cum_executed == Qty.from_str("40")
assert view.leaves_qty == Qty.from_str("60")
assert view.avg_px == Price.from_str("101.20")
```
