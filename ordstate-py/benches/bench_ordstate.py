"""Reproducible latency & throughput benchmark for the Python `ordstate` package."""

import time
from ordstate import ClientRegistry, Price, Qty, RegistryConfig, VenueRegistry

WARMUP = 2_000
ITERS = 50_000


def bench_venue_4apply():
    reg = VenueRegistry(RegistryConfig(max_orders=1024))
    qty = Qty.from_str("100")
    px = Price.from_str("150.00")

    def step(i: int):
        oid = f"PY-V-{i}"
        res = reg.client_new_order(
            cl_ord_id=oid,
            report_exec_id=oid,
            instrument_id="AAPL",
            side="buy",
            ord_type="limit",
            tif="gtc",
            qty=qty,
            limit_px=px,
            ts=i,
        )
        key = res["outputs"][0]["order_key"]
        reg.engine_accept_new(key, oid, oid, ts=i)
        reg.engine_fill(key, oid, qty, px, ts=i)
        reg.purge_order(key, ts=i)

    for i in range(1, WARMUP + 1):
        step(i)

    samples = []
    t_total0 = time.perf_counter_ns()
    for i in range(WARMUP + 1, WARMUP + ITERS + 1):
        t0 = time.perf_counter_ns()
        step(i)
        samples.append(time.perf_counter_ns() - t0)
    total_s = (time.perf_counter_ns() - t_total0) / 1e9

    samples.sort()
    p50 = samples[int(len(samples) * 0.50)]
    p99 = samples[int(len(samples) * 0.99)]
    ops_per_sec = (ITERS * 4) / total_s
    print(
        f"python_venue_4apply  | p50={p50:7.1f} ns ({p50/4:6.1f} ns/op) | "
        f"p99={p99:7.1f} ns | throughput={ops_per_sec/1e6:5.2f} M ops/s"
    )


def bench_client_4apply():
    cli = ClientRegistry(RegistryConfig(max_orders=1024))
    qty = Qty.from_str("100")
    px = Price.from_str("350.00")

    def step(i: int):
        oid = f"PY-C-{i}"
        res = cli.send_new(
            cl_ord_id=oid,
            instrument_id="MSFT",
            side="buy",
            ord_type="limit",
            tif="gtc",
            qty=qty,
            limit_px=px,
            ts=i,
        )
        key = res["outputs"][0]["order_key"]
        cli.on_ack_new(key, ts=i, cl_ord_id=oid, venue_order_id=oid)
        cli.on_execution(key, exec_id=oid, last_qty=qty, last_px=px, ts=i)
        cli.purge_order(key, ts=i)

    for i in range(1, WARMUP + 1):
        step(i)

    samples = []
    t_total0 = time.perf_counter_ns()
    for i in range(WARMUP + 1, WARMUP + ITERS + 1):
        t0 = time.perf_counter_ns()
        step(i)
        samples.append(time.perf_counter_ns() - t0)
    total_s = (time.perf_counter_ns() - t_total0) / 1e9

    samples.sort()
    p50 = samples[int(len(samples) * 0.50)]
    p99 = samples[int(len(samples) * 0.99)]
    ops_per_sec = (ITERS * 4) / total_s
    print(
        f"python_client_4apply | p50={p50:7.1f} ns ({p50/4:6.1f} ns/op) | "
        f"p99={p99:7.1f} ns | throughput={ops_per_sec/1e6:5.2f} M ops/s"
    )


if __name__ == "__main__":
    bench_venue_4apply()
    bench_client_4apply()
