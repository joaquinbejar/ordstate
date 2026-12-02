Rules for writing Rust in the ordstate workspace: a standalone, embeddable order
state machine usable on both the venue side and the client side, with FIX
semantics and a stable C ABI. All code, comments, docs, commit messages, and
PR descriptions in English.

---

## Workspace Boundaries

- `ordstate-core`: pure Rust, `#![forbid(unsafe_code)]`. No I/O, no clocks, no
  threads, no async, no global state. Time enters only as data inside events.
- `ordstate-ffi`: the ONLY crate allowed to contain `unsafe`. Exposes the C ABI
  (`cdylib` + `staticlib`), owns every `#[repr(C)]` type, generates
  `include/ordstate.h` with cbindgen.
- `ordstate-cpp`: header-only C++ RAII wrapper over `ordstate.h`. No business logic.
- Dependency direction: `ordstate-ffi` → `ordstate-core`; `ordstate-cpp` → `ordstate.h`.
  `ordstate-core` never depends on `ordstate-ffi`.
- Flag any change that adds I/O, clocks, per-event heap allocation, or `dyn`
  dispatch to `ordstate-core`.

---

## Compiler Attributes

### #[must_use]
- All pure functions (transition lookup, validation, conversions, views).
- `apply()` and every function returning effects or outcomes — ignoring
  effects is always a bug.
- Builder pattern methods — message: `"builders do nothing unless .build() is called"`.

### #[inline] / #[inline(always)] / #[inline(never)]
- `#[inline]`: accessors, newtype conversions, transition-table lookup,
  invariant checks.
- `#[inline(always)]`: ONLY the transition dispatch on the `apply` hot path,
  and only with a Criterion benchmark proving the win.
- `#[inline(never)]`: error construction, FFI boundary wrappers,
  snapshot/restore, reconciliation.
- No attribute: mid-size functions (10–50 lines).

### #[cold]
- Error construction, invalid-transition paths, overfill detection,
  reconciliation of unknown orders, unreachable branches kept for safety.

### #[repr]
- `ordstate-core`: `#[repr(u8)]` on enums with stable discriminants (`Side`,
  `OrdStatus`, `ExecType`, `OrdType`, `TimeInForce`). Discriminants are part
  of the contract: append only, never reorder or reuse. Document the mapping
  to FIX tag values where one exists.
- `ordstate-ffi`: `#[repr(C)]` on every type crossing the boundary. Core types are
  never exposed directly — `ordstate-ffi` defines FFI mirrors and converts.
- Enums cross the ABI as fixed-width integers (`u8` / `u32`) and are
  validated on entry. An unknown value is a typed error, never UB. NEVER
  accept a Rust enum by value from C.

### #[derive] — exact order
```
Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default
```
Derive only what is needed. No `Ord` if ordering is meaningless. No `Default`
if no sensible default exists. `Copy` only on small POD types.

Serde (feature `serde`, `ordstate-core` only — never in `ordstate-ffi`):
- `#[serde(rename_all = "snake_case")]` on public-facing enums unless a wire
  contract says otherwise.
- `#[serde(transparent)]` for single-field newtypes.
- `#[serde(deny_unknown_fields)]` on deserialized config / input DTOs.

---

## Type Safety

- NEVER use raw primitives for domain concepts. Wrap them: `OrderId`,
  `ClOrdId`, `ExecId`, `Price`, `Qty`, `SeqNum`, `Timestamp`.
- Constructors: `new()` / `try_new()` returning `Result<Self, Error>`.
  Inner fields private — prevent validation bypass.
- `Price` and `Qty`: fixed-point integer newtypes (`i64` mantissa + explicit
  `u8` scale, `0..=12`, replacing `rust_decimal` for POD C ABI determinism).
  Order terms fix immutable command scales `(term_price_scale,
  term_qty_scale)` at admission, separate from accepted broker term scales and
  accounting scales; internal fields use `RawPrice(i64)` / `RawQty(i64)` /
  `RawNotional(i128)` newtypes.
  - Conversions to/from `rust_decimal::Decimal` only at the edge, behind
    feature `decimal`.
  - No lossy rescaling. Commands at a finer scale than the order's immutable
    term scale return `ScaleMismatch`; client facts normalize and widen
    accepted/accounting scales losslessly (all-or-nothing checked) or escalate
    to reconciliation on overflow.
- NO `f64` anywhere in `ordstate-core` or the ABI.
- Internal order key: `OrderKey` (`u64` slot + generation). External IDs:
  64-byte inline `ExtId` internally (including 65B `InstrumentId` per order);
  caller-owned pointer + length (`ordstate_bytes_t`) on C ABI input and
  byte-arena spans (`ordstate_span_t`) on output (never `[u8; 64]` in ABI
  structs); longer input is `IdTooLong`.
- `Timestamp`: `u64` nanoseconds since Unix epoch (UTC), always supplied by
  the caller.
- `NonZeroQty` (validated positive fixed-point `Qty`) for new-order and
  replace quantities; `NonZeroU64` for integer counts and sequence numbers.

---

## Arithmetic — Mandatory

- All `Price` / `Qty` / notional arithmetic: `checked_add`, `checked_sub`,
  `checked_mul`, `checked_div`. Overflow surfaces as a typed error.
- NEVER use `saturating_*` or `wrapping_*` on financial values.
- Average fill price: accumulate notional in `i128`. Every division
  explicitly chooses and documents its rounding (half-even implemented on
  integers).
- Integer counters that participate in math: checked variants as well.
- On the venue side, overfill (`cum_executed > order_qty`, on both
  `EngineFill` and `EngineCorrect`) is a typed error leaving state unchanged.
  On the client side, a structurally valid venue fact is applied without
  altering `order_qty` and emits an `Overfill` anomaly.

---

## State Machine Discipline

The state machine is the product; correctness of transitions is everything.

- FIX 4.4 `OrdStatus` / `ExecType` semantics are the reference. Every
  deviation is documented in `docs/fix-deviations.md`.
- One exhaustive transition table per perspective (`VenueRegistry`,
  `ClientRegistry`) is the single source of truth. `docs/transitions.md`
  mirrors both; tests enumerate every `(product_state, input)` pair and verify
  total `OrdStatus` projection.
- Exhaustive `match` on states and events — NO `_` wildcard arms in
  transition code.
- `apply()` is atomic: either the full transition commits and outputs are
  written, or state and metadata are unchanged and a typed error is returned.
  Explicit FFI exception: a caught panic poisons the handle
  (`ORDSTATE_STATUS_POISONED`), after which the handle must be discarded.
- Invariants checked after every transition (`check_invariants()` in debug
  and test builds; feature `strict-invariants` enables them in release):
  - venue open: `cum_executed + leaves == order_qty` and `cum_executed <=
    order_qty`; client stores observed `reported_leaves` (gated clear on
    no-leaves executions);
  - `cum_executed` monotonic except explicit bust/correct;
  - `notional` consistent with active ledger entries while
    `!history_incomplete`;
  - closed venue states reject fills/commands; closed client states absorb
    closure (`VenueFact`) while absorbing late fills/busts into accounting;
  - `ExecId` uniqueness enforced within immutable seen-report horizon and by
    the symmetric independent freshness barrier when `history_incomplete`
    (with pre-anchor entries marked untrusted as correction bases).
- Outcomes are `Applied` (emitting anomalies such as `Gap`, `Overfill`),
  `Ignored(...)` (strictly side-effect free), `Uncertain(...)`
  (reconciliation), or `Err` (caller/resource errors).
- Venue-side and client-side perspectives share one state set.
  Perspective-specific transitions are tagged and tested separately.
- Contingent orders (OCO / OTO / bracket) and multi-leg orchestration live
  above the single-order core and depend on it, never the reverse.

---

## Error Handling

- `thiserror` for typed, domain-specific errors per module
  (`state::TransitionError`, `order::ValidationError`, …). Central re-export
  under `src/error/` with a top-level `OrdstateError` aggregating via `#[from]`.
- No `anyhow`. All public functions return concrete error types.
- Error messages: lowercase, human-readable, include the offending value
  when possible.
- ZERO `.unwrap()`, `.expect()`, or unchecked `[]` indexing in production
  code. `.get()` for slices, `.ok_or_else()` for `Option` → `Result`.
- `debug_assert!` for internal invariants; `assert!` ONLY for conditions the
  type system cannot encode and that are truly unrecoverable.
- FFI:
  - Fallible exported functions return `ordstate_status_t` (pure getters like
    `ordstate_abi_version_*` return values directly) and accept an optional
    same-call `ordstate_diag_t*` out-parameter (no thread-local error state).
  - The `OrdstateError` → `ordstate_status_t` mapping is exhaustive and tested.
  - NO panic may cross the boundary: every exported function is wrapped in
    `std::panic::catch_unwind`; a caught panic in a mutating call poisons the
    handle and returns `ORDSTATE_STATUS_POISONED`. `ordstate-ffi` builds use
    `panic = "unwind"`.
  - Null pointers are checked on entry → `ORDSTATE_STATUS_NULL_POINTER`.

---

## C ABI

- Opaque handles with create/free pairs. `free(NULL)` is a no-op.
- Ownership: Rust owns all internal memory; the caller owns every buffer it
  passes in. No returned pointer outlives the next mutating call on the same
  handle unless documented.
- Pull model: effects are written into a caller-provided buffer. If capacity
  is insufficient, return `ORDSTATE_STATUS_BUFFER_TOO_SMALL` with the required
  count and leave state unchanged.
- No callbacks across the boundary.
- Thread safety: a handle is NOT thread-safe and has no OS thread affinity.
  External synchronization is required — stated in the header.
- ABI stability:
  - `ordstate_abi_version_major()`, `ordstate_abi_version_minor()` and
    `ordstate_abi_capabilities()` exported; the ABI starts at `0.1` and stays
    `0.x` until the integration gates pass;
  - every ABI struct begins with a `struct_size` field validated against its
    accepted sizes;
  - enums append-only; reserved fields in public structs;
  - additive changes bump the ABI minor; breaking changes bump the ABI major
    (and the crate major once at 1.0).
- `include/ordstate.h` is generated by cbindgen and committed; CI fails if
  regeneration produces a diff.
- Naming: functions `ordstate_*`, types `ordstate_*_t`, constants `ORDSTATE_*`.
- Every `unsafe` block: `// SAFETY:` comment. Every `unsafe fn`: `# Safety`
  doc section. `unsafe` is confined to `ordstate-ffi`.

---

## Concurrency

- `ordstate-core` is single-threaded per registry: `Send`, no internal
  locking.
- No `async`, `tokio`, or `rayon` in this workspace. Broker adapters and
  runtimes live in other projects.
- No `unsafe` for concurrency.

---

## Minimize Copies & Performance Discipline

Hot path: `apply()` for every order event.

- Zero heap allocation per `apply()` in steady state. Storage is pre-allocated
  with fixed v1 capacities (no growth) using our own safe open-addressing
  alias map; preflight all bounded resources before commit (including venue
  ledger/seen-report capacity; client ledger/seen-report pool exhaustion
  latches `history_incomplete`).
- Outputs (effects, notifications, anomalies) are written into a
  caller-provided fixed-stride buffer plus a caller-owned byte arena for
  event-scoped IDs; no `Vec` per call.
- Move ownership when storing; references for read-only access.
- Prefer monomorphized generics over `dyn Trait`. No `dyn` on the hot path.
- Criterion benchmarks (throughput and p50/p99 latency of `apply()`) are
  required for any change claiming a performance improvement.
- An allocation-counting test asserts zero allocations per `apply()`.
- No premature optimization — benchmark first.

---

## Code Organization

- One concern per file: `state/transitions.rs`, `state/invariants.rs`,
  `events/exec_report.rs`, `tif/day.rs`, `contingent/oco.rs`, etc.
- Group by domain concept, not by mechanism.
- Re-export the user-facing API from `lib.rs` and `prelude.rs`. Keep the
  prelude minimal and stable.
- Constants: module-level `const` or associated constants. No magic numbers
  — name FIX tag values and capacities.

---

## Logging & Observability

- `ordstate-core` does not log. Observability comes from returned effects and
  events.
- Optional `tracing` spans behind feature `tracing` (off by default), never
  above `DEBUG` and never inside the per-event inner path.
- Structured fields only:
  `tracing::debug!(order_id = %id, status = ?st, "transition applied")`.
- `ordstate-ffi` never logs. Library code never installs a global subscriber.
- No `println!`, `eprintln!`, `dbg!`, or the `log` crate.

---

## Documentation

- Every `pub` item: `///` doc comment with a one-line summary, then details.
  `# Errors` on fallible functions, `# Panics` if any (justify), `# Safety`
  on every `unsafe fn`.
- Every exported C function documents in its doc comment (emitted by
  cbindgen): ownership, nullability, thread safety, possible status codes.
- Include units: "nanoseconds since Unix epoch", "fixed-point, scale = n".
- Public specifications live under `docs/` (`docs/transitions.md`,
  `docs/abi.md`, `docs/fix-deviations.md`); private design rationale, ADRs,
  and review logs stay under git-ignored `.doc/`.
- Examples compile (`no_run` only when necessary) and use `?`, not
  `.unwrap()`.
- README.md generated from `README.tpl` via `cargo-readme`.

---

## Testing

- Unit tests in the same file (`#[cfg(test)] mod tests`); integration tests
  under `tests/`.
- Every test covers the happy path and all documented error cases.
- Name tests `test_<unit>_<scenario>_<expected>`, e.g.,
  `test_apply_fill_after_cancel_request_partially_fills`.
- Exhaustive transition test: every `(state, event)` pair has an asserted
  outcome.
- Property-based and model-based tests: random event sequences against a
  reference model; invariants hold after every step.
- Mandatory scenario tests: fill after cancel request, cancel reject,
  replace below `cum_qty`, unsolicited cancel, duplicate and out-of-order
  execution reports, reconciliation of unknown orders, TIF expiry.
- Fuzz targets (cargo-fuzz) for `apply()` and for every C ABI entry point.
- C test suite under `ordstate-ffi/tests/c/`, compiled against the generated
  header, run under ASan and UBSan in CI.
- Miri on `ordstate-ffi` tests.
- Deterministic tests: no wall clock, no randomness without a fixed seed.
- Benchmarks under `benches/` using Criterion.

---

## Pre-Submission Checklist

All must pass — failing any means not ready:

- `make pre-push` OR explicitly:
  - `cargo clippy --all-targets --all-features --workspace -- -D warnings`
  - `cargo fmt --all --check`
  - `cargo test --all-features --workspace`
  - `cargo build --release` (zero warnings)
  - header regeneration check (no diff in `include/ordstate.h`)
  - C test suite under ASan + UBSan
  - `cargo miri test -p ordstate-ffi`
- No `.unwrap()` / `.expect()` / unchecked indexing in production code
- `unsafe` only in `ordstate-ffi`, each block with `// SAFETY:`
- No `f64`; fixed-point newtypes for every price and quantity
- No new allocation on the `apply()` path
- `docs/transitions.md` updated if transitions changed
- ABI major/minor bumped per the ABI policy if the ABI changed
- `#[must_use]` on pure functions, `apply()`, and builders
- Doc comments on all `pub` items; `# Errors` on fallible functions
- README regenerated if the public surface changed

---

## DO NOT

- Use `todo!()` or `unimplemented!()` in submitted code.
- Add dependencies without explicit owner approval (approved for v1:
  `thiserror`, `proptest`, `criterion`, `cargo-fuzz`, `cbindgen`,
  `libfuzzer-sys`).
- Use `f64` anywhere in `ordstate-core` or the ABI.
- Use `anyhow` — all errors are concrete typed enums.
- Use `println!`, `eprintln!`, `dbg!`, or the `log` crate.
- Use `saturating_*` or `wrapping_*` arithmetic on financial values.
- Write `unsafe` outside `ordstate-ffi`.
- Let a panic cross the FFI boundary.
- Pass Rust enums, `String`, `Vec`, references, or slices across the ABI
  except through documented FFI-safe patterns (pointer + length).
- Reorder or remove enum discriminants or struct fields in a published ABI.
- Use `_` wildcard arms in transition matches.
- Add I/O, clocks, threads, or async to `ordstate-core`.
- Install a global `tracing` subscriber from library code.
