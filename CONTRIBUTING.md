# Contributing to `ordstate`

Thank you for your interest in contributing to `ordstate`.

## License & Developer Certificate of Origin (DCO)

`ordstate` is licensed under the [MIT License](LICENSE).

All contributions require a Developer Certificate of Origin (DCO) sign-off line in every commit message (`git commit -s`):

```text
Signed-off-by: Your Name <you@example.com>
```

By adding this line, you certify that you have the right to submit the work under the project's MIT license.

## Development Workflow

1. Run the full local verification suite before opening a pull request:
   ```bash
   make pre-push
   make go-test
   make msrv
   make feature-matrix
   make header-check
   ```
2. Keep `ordstate-core` free of `unsafe` code (`#![forbid(unsafe_code)]`), I/O, wall-clock reads, and hot-path heap allocations.
3. Any change to C ABI structs or symbols must regenerate `ordstate-ffi/include/ordstate.h` (`make header`) and update layout canaries (`ordstate-ffi/tests/abi_layout.rs` and `ordstate-ffi/tests/c/test_layout_canaries.c`).
4. Any change to reducer behavior that affects input-log replay must bump `REPLAY_SCHEMA_VERSION` in `ordstate-core/src/replay/codec.rs` and add a schema-rejection test.
5. Keep `docs/transitions.md` in sync with the transition tables (`make transitions-check`).
