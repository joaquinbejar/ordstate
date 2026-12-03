//! Integration test suite that executes every compiled example binary in
//! `examples/src/bin/` and asserts exit code 0.

#![forbid(unsafe_code)]

use std::process::Command;

fn run_bin(name: &str, bin_path: &str) {
    let output = Command::new(bin_path)
        .output()
        .unwrap_or_else(|e| panic!("failed to spawn example '{name}' at {bin_path}: {e}"));
    assert!(
        output.status.success(),
        "example '{name}' failed (status={:?}):\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn example_exchange_order_types_matrix() {
    run_bin(
        "exchange_order_types_matrix",
        env!("CARGO_BIN_EXE_exchange_order_types_matrix"),
    );
}

#[test]
fn example_exchange_races_busts_and_handoff() {
    run_bin(
        "exchange_races_busts_and_handoff",
        env!("CARGO_BIN_EXE_exchange_races_busts_and_handoff"),
    );
}

#[test]
fn example_client_oms_out_of_order_and_races() {
    run_bin(
        "client_oms_out_of_order_and_races",
        env!("CARGO_BIN_EXE_client_oms_out_of_order_and_races"),
    );
}

#[test]
fn example_client_reconcile_watermarks_and_snapshots() {
    run_bin(
        "client_reconcile_watermarks_and_snapshots",
        env!("CARGO_BIN_EXE_client_reconcile_watermarks_and_snapshots"),
    );
}

#[test]
fn example_simulated_tape_loopback() {
    run_bin(
        "simulated_tape_loopback",
        env!("CARGO_BIN_EXE_simulated_tape_loopback"),
    );
}

#[test]
fn example_edge_cases_and_invariants() {
    run_bin(
        "edge_cases_and_invariants",
        env!("CARGO_BIN_EXE_edge_cases_and_invariants"),
    );
}
