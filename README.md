[![License](https://img.shields.io/badge/license-MIT-blue)](./LICENSE)
[![Crates.io](https://img.shields.io/crates/v/ordstate-core.svg)](https://crates.io/crates/ordstate-core)
[![Downloads](https://img.shields.io/crates/d/ordstate-core.svg)](https://crates.io/crates/ordstate-core)
[![Stars](https://img.shields.io/github/stars/joaquinbejar/ordstate.svg)](https://github.com/joaquinbejar/ordstate/stargazers)
[![Issues](https://img.shields.io/github/issues/joaquinbejar/ordstate.svg)](https://github.com/joaquinbejar/ordstate/issues)
[![PRs](https://img.shields.io/github/issues-pr/joaquinbejar/ordstate.svg)](https://github.com/joaquinbejar/ordstate/pulls)

[![Build Status](https://img.shields.io/github/actions/workflow/status/joaquinbejar/ordstate/ci.yml)](https://github.com/joaquinbejar/ordstate/actions)
[![Documentation](https://img.shields.io/docsrs/ordstate-core)](https://docs.rs/ordstate-core)

# ordstate

A deterministic, zero-allocation, embeddable order state machine written in Rust with first-class C11, C++20, Go (`cgo`), and Java 22 (Panama FFM) bindings. `ordstate` models both the **authoritative venue** perspective and the **convergent client** perspective under FIX 4.4 lifecycle semantics without performing I/O, reading wall clocks, or allocating on the hot path.

## Key Features

- **Dual-Perspective Order State Machines**:
  - **`VenueRegistry`** (authoritative): 17 typed inputs covering two-phase new-order staging, fills, trade busts and corrections, pending cancel/replace chains, cancel/replace rejections, expirations, stops, and quiesced snapshot export/import.
  - **`ClientRegistry`** (convergent): 20 typed inputs handling local submission, out-of-order execution reports, cancel/replace races, unsolicited restatements, broker snapshots, observation-boundary watermarks, freshness barriers, and explicit reconciliation triggers.
- **Orthogonal Product State**: Models acknowledgement (`AckState`), non-fill closure (`ClosureState`), pending cancel/replace slots, cumulative execution ledgers, and retired `ClOrdId` / `VenueOrderId` alias chains as independent axes—eliminating ad-hoc boolean flags and invalid state combinations.
- **Zero-Allocation Hot Path**: All slabs, open-addressing hash tables, alias indices, execution ledgers, and seen-report caches are pre-allocated once at registry creation (`try_new`). Every `apply(...)` call executes with **0 heap allocations** (verified across all 37 inputs by an automated allocation-counting test suite).
- **Exact Fixed-Point Financial Arithmetic**: Pure integer fixed-point quantities (`Qty`, `NonZeroQty`, `i64` with explicit scale `0..=12`), prices (`Price`), and `i128` accumulated notional (`RawNotional`) with checked arithmetic—zero floating-point rounding and zero silent saturation.
- **Pure & Deterministic Core**: `ordstate-core` enforces `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]`, performs no I/O, holds no global mutable state, reads no wall clocks, and ships a canonical input-log replay codec with a deterministic SHA-256 `config_digest`.
- **Polyglot Native ABI (`v0.1`)**: `ordstate-ffi` exports 64 `extern "C"` symbols with an auto-generated C11 header (`ordstate.h`), a zero-overhead C++20 RAII wrapper (`ordstate.hpp`), Go `cgo` integration, and Java 22 Panama Foreign Function & Memory (FFM) support.
- **Machine-Checked Specifications**: Exhaustive transition tables (`docs/transitions.md`, 669 generated transitions), 554 C11 `_Static_assert` layout canaries across 52 structs and 448 fields, Miri verification, AddressSanitizer/UBSan test suites, and 5 `cargo-fuzz` targets.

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

## Workspace Architecture

```text
ordstate/
├── ordstate-core/          # Pure Rust core (#![forbid(unsafe_code)], #![deny(missing_docs)])
│   ├── src/
│   │   ├── types/          # Fixed-point Qty/Price, IDs, enums, config, outcomes, timestamps
│   │   ├── state/          # Orthogonal OrderState, invariants, execution ledger
│   │   ├── storage/        # Generational Slab and keyed open-addressing AliasIndex
│   │   ├── venue/          # VenueRegistry, 17 VenueInput variants, VenueOutput
│   │   ├── client/         # ClientRegistry, 20 ClientInput variants, watermark reconciler
│   │   └── replay/         # Canonical binary input codec + SHA-256 config_digest
│   ├── benches/            # Criterion latency benchmarks + p50/p99 percentile suite
│   └── tests/              # Transition tables, zero-alloc, property tests, trace replay harness
├── ordstate-ffi/           # C11 FFI crate (64 exported symbols, panic-safe boundary)
│   ├── include/ordstate.h  # cbindgen-generated C11 header
│   └── tests/              # C11 (ASan/UBSan + layout canaries), Go (cgo -race), Java 22 (FFM)
├── ordstate-cpp/           # Header-only C++20 RAII wrapper (include/ordstate.hpp)
├── fuzz/                   # 5 libFuzzer targets (venue, client, ABI, replay codec, differential)
└── docs/                   # Generated transition tables, ABI spec, FIX 4.4 deviations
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
ordstate-core = { version = "0.1", default-features = false, features = ["client"] }
```

## Status

`ordstate` is currently at **`v0.1.0`** (**ABI `0.1`**, pre-1.0). All local verification gates—unit/property suites, zero-allocation coverage across all 37 inputs, generated transition tables, C11/C++20 ASan+UBSan tests, Miri FFI tests, Go `cgo -race` tests, MSRV 1.85.0, feature-matrix builds, and fuzz target compilation—pass. ABI `1.0` will be frozen after production trace validation and multi-consumer soak verification.

## Quick Start

### Rust (`ordstate-core`)

Add `ordstate-core` to your `Cargo.toml`:

```toml
[dependencies]
ordstate-core = "0.1"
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
            tif: TimeInForce::Day,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty,
            limit_px: Some(px),
            stop_px: None,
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

    let view = venue.order_view(key).expect("active order view");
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
    ordstate_venue_destroy(venue);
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

### Go (`cgo`) & Java 22 (Panama FFM)

Complete end-to-end smoke tests demonstrating registry creation, order submission, fills, and teardown are included in the repository:

- **Go (`cgo`)**: [`ordstate-ffi/tests/go/ordstate_test.go`](ordstate-ffi/tests/go/ordstate_test.go) (`make go-test`)
- **Java 22 (Panama FFM)**: [`ordstate-ffi/tests/java/SmokeTest.java`](ordstate-ffi/tests/java/SmokeTest.java)

## Performance Analysis

Benchmarks are implemented with Criterion in [`ordstate-core/benches/apply_bench.rs`](ordstate-core/benches/apply_bench.rs) covering three workloads: a 4-apply venue lifecycle cycle, a 4-apply client lifecycle cycle, and `ClOrdId` alias-replace churn.

Representative single-threaded latencies measured on Apple Silicon (release profile, `lto = "thin"`, `codegen-units = 1`, 10,000 samples per workload; absolute numbers are hardware- and workload-dependent):

| Workload | Operations / Cycle | p50 (cycle) | p50 (per `apply`) | p99 (cycle) | p99 (per `apply`) |
|----------|--------------------|-------------|-------------------|-------------|-------------------|
| `venue_4apply_cycle` | 4 (`New` → `Accept` → `Fill` → `Cancel`) | 291 ns | ~72 ns | 417 ns | ~104 ns |
| `client_4apply_cycle` | 4 (`Submit` → `Ack` → `Fill` → `Cancel`) | 333 ns | ~83 ns | 500 ns | ~125 ns |
| `alias_replace_churn` | 2 (`CancelReplace` → `Replaced`) | 167 ns | ~83 ns | 209 ns | ~104 ns |

### Memory & Allocation Guarantees

- **Zero Hot-Path Heap Allocations**: Verified by [`ordstate-ffi/tests/zero_alloc.rs`](ordstate-ffi/tests/zero_alloc.rs) using a custom `#[global_allocator]` counting wrapper across all **37 inputs** (17 venue + 20 client).
- **Predictable O(1) Storage**: Generational `Slab` + keyed open-addressing `AliasIndex` + fixed-capacity `LedgerPool` eliminate pointer chasing and dynamic resizing during trading hours.

## Documentation & Specifications

- [**Transition Tables (`docs/transitions.md`)**](docs/transitions.md) — Machine-generated reference of all 669 venue and client state transitions, verified on every CI run via `make transitions-check`.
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
make msrv              # Verify compilation on MSRV (Rust 1.85.0)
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
