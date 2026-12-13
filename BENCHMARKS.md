# Benchmark Results (`ordstate` v1.3.0)

Single-threaded latency percentiles (`p50`, `p95`, `p99`, `p99.9`) and sustained throughput (`ops/sec`) for `ordstate` across **Rust core (`ordstate-core`)**, **C11 FFI (`ordstate-ffi`)**, **Go (`ordstate-go`)**, and **Python (`ordstate-py`)**.

All measurements below are baseline figures captured in one session on the same host (2026-12-05) with zero synthetic skipping.

## System

| Item | Value |
|---|---|
| Host | Apple M5 Max, 18 cores, 128 GiB RAM |
| OS | macOS (`arm64`), no CPU pinning |
| Rust Toolchain | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Go Toolchain | `go1.27.4 darwin/arm64` |
| Python Runtime | CPython `3.11.18` (`abi3` release wheel) |
| Cargo Profile | `--release` (`lto = "thin"`, `codegen-units = 1`), system allocator |
| Date | 2026-12-05 |

## Methodology

- **Rust core (`ordstate-core/benches/throughput_bench.rs`)**: 5,000 warmup iterations followed by 20,000 batched samples (`32` iterations per `Instant::now()` pair so sub-tick ops stay well above the Apple timer tick of 41.67 ns). Every `apply(...)` performs **0 heap allocations** (independently verified across all 38 inputs by `ordstate-ffi/tests/zero_alloc.rs`).
- **C11 FFI (`ordstate-ffi/benches/ffi_apply_bench.rs`)**: Criterion release benchmark timing a full 4-call C ABI `1.0` lifecycle (`ClientNewOrder` → `EngineAcceptNew` → `EngineFill` with 144 B `event_terms` arena → `VenuePurge`).
- **Go (`ordstate-go/bench_test.go`)**: Standard `go test -bench=. -benchmem -benchtime=2s` linking statically against `libordstate.a`.
- **Python (`ordstate-py/benches/bench_ordstate.py`)**: 2,000 warmup iterations followed by 50,000 timed 4-apply lifecycle cycles (`time.perf_counter_ns()`).

---

## 1. Rust Core (`ordstate-core`)

| Workload | Ops / Iter | p50 (ns) | p95 (ns) | p99 (ns) | p99.9 (ns) | p50 / op (ns) | Throughput |
|---|---:|---:|---:|---:|---:|---:|---:|
| `venue_4apply_lifecycle` (`New → Ack → Fill → Purge`) | 4 | 279.9 | 354.2 | 453.1 | 946.6 | **70.0 ns** | **13.69 M ops/s** |
| `venue_4apply_no_record` (`apply_no_record`) | 4 | 253.9 | 268.2 | 319.0 | 583.3 | **63.5 ns** | **15.70 M ops/s** |
| `client_4apply_lifecycle` (`SendNew → Ack → Exec → Purge`) | 4 | 393.2 | 420.6 | 480.5 | 954.4 | **98.3 ns** | **10.07 M ops/s** |
| `client_4apply_no_record` (`apply_no_record`) | 4 | 329.4 | 397.1 | 540.4 | 1,229.2 | **82.4 ns** | **11.65 M ops/s** |
| `venue_replace_churn` (`ReqReplace → AcceptReplace`) | 2 | 192.7 | 227.8 | 368.5 | 847.7 | **96.4 ns** | **9.91 M ops/s** |
| `venue_10_partial_fills_vwap` (`New + Ack + 10×Fill + Purge`) | 13 | 1,325.5 | 1,394.5 | 1,684.9 | 3,234.4 | **102.0 ns** | **9.70 M ops/s** |
| `venue_replay_v3_replace_pair` (`2× v3 decode + apply`) | 2 | 301.2 | 313.8 | 324.6 | 329.3 | **150.6 ns** | **6.61 M ops/s** |
| `venue_lookup_and_view` (`resolve_cl_ord_id + get_order`, 4,096 live orders) | 1 | 27.3 | 32.5 | 41.7 | 148.4 | **27.3 ns** | **33.88 M ops/s** |

---

## 2. Cross-Language Comparison (4-Apply Full Order Lifecycle)

Full order lifecycle (`New → Ack → Fill → Purge`, 4 transitions per cycle):

| Binding | Perspective | Cycle Latency (4 ops) | Per-Transition Latency | Sustained Throughput | Notes |
|---|---|---:|---:|---:|---|
| **Rust (`ordstate-core`)** | Venue (`apply_no_record`) | **253.9 ns** (p50) | **63.5 ns/op** | **15.70 M ops/s** | 0 heap allocations, replay skipped |
| **Rust (`ordstate-core`)** | Venue (`apply`) | **279.9 ns** (p50) | **70.0 ns/op** | **13.69 M ops/s** | 0 heap allocations, with v3 replay |
| **Rust (`ordstate-core`)** | Client (`apply_no_record`) | **329.4 ns** (p50) | **82.4 ns/op** | **11.65 M ops/s** | 0 heap allocations, replay skipped |
| **Rust (`ordstate-core`)** | Client (`apply`) | **393.2 ns** (p50) | **98.3 ns/op** | **10.07 M ops/s** | 0 heap allocations, with v3 replay |
| **C11 FFI (`ordstate-ffi`)** | Venue | **466.9 ns** (mean) | **116.7 ns/op** | **8.57 M ops/s** | Full C ABI `1.0` + 144 B `event_terms` arena (~34 ns FFI overhead/call) |
| **Go (`ordstate-go`, cgo)** | Venue | **990.0 ns** (mean) | **247.5 ns/op** | **4.04 M ops/s** | Full payload decoding + on-demand `EventTerms` + scratch buffers (`1,832 B/op`, `9 allocs/op`) |
| **Go (`ordstate-go`, cgo)** | Client | **1,065.0 ns** (mean) | **266.3 ns/op** | **3.76 M ops/s** | Full payload decoding + on-demand `EventTerms` + scratch buffers (`1,641 B/op`, `10 allocs/op`) |
| **Python (`ordstate-py`, PyO3)** | Venue | **4,833.0 ns** (p50) | **1,208.2 ns/op** | **0.79 M ops/s** | Includes Python `dict`/`list` output construction |
| **Python (`ordstate-py`, PyO3)** | Client | **4,709.0 ns** (p50) | **1,177.2 ns/op** | **0.79 M ops/s** | Includes Python `dict`/`list` output construction |

### Bottleneck Optimization Note (`ordstate-go`)

Initial profiling of `ordstate-go` (header-only outputs) showed `2,143 ns/cycle` (`9,423 B/op`, `28 allocs/op`) caused by per-call Go heap escapes for `outBuf`/`arena` and `C.CBytes` (`malloc`/`free`) for every external ID string. Moving `outBuf`, `arena`, and a single 256-byte C-allocated ID scratch block (`4 × 64 B`) into each registry handle reduced header-only allocations by **95.5%** (`9,423 B → 424 B`, `733 ns/cycle`).

With full `Output` payload decoding across all 34 C ABI tags (ID strings, quantities/prices, `ReplaceTerms`, and arena-backed `EventTerms`), keeping hot-path C request structs in the per-registry scratch block, slicing all ID strings from a single per-call arena string copy, and decoding `EventTerms` on demand via `Output.EventTerms()` keeps the 4-apply lifecycle at **`990 ns/cycle` (`1,832 B/op`, `9 allocs/op`)** for Venue and **`1,065 ns/cycle` (`1,641 B/op`, `10 allocs/op`)** for Client (down from `1,052–1,197 ns`, `15–17 allocs/op`).

---

## Reproducing These Benchmarks

```bash
# 1. Rust core latency percentiles & throughput
cargo bench --bench throughput_bench -p ordstate-core

# 2. C11 FFI Criterion benchmark
cargo bench --bench ffi_apply_bench -p ordstate-ffi

# 3. Go (cgo) benchmark
cargo build --release -p ordstate-ffi
ROOT="$(pwd)"
sed -e "s|@PREFIX@|$ROOT|g" \
    -e "s|@INCLUDEDIR@|$ROOT/ordstate-ffi/include|g" \
    -e "s|@LIBDIR@|$ROOT/target/release|g" \
    ordstate-go/ordstate.pc.in > ordstate-go/ordstate.pc
(cd ordstate-go && PKG_CONFIG_PATH="$(pwd)" go test -bench=. -benchmem -benchtime=2s)

# 4. Python (PyO3) benchmark
(cd ordstate-py && uv venv .venv && uv pip install --python .venv/bin/python maturin && .venv/bin/maturin develop --release && .venv/bin/python benches/bench_ordstate.py)
```
