//! Integration test suite that executes all 16 compiled example binaries in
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
fn example_01_exchange_order_types_matrix() {
    run_bin(
        "exchange_order_types_matrix",
        env!("CARGO_BIN_EXE_exchange_order_types_matrix"),
    );
}

#[test]
fn example_02_exchange_races_busts_and_handoff() {
    run_bin(
        "exchange_races_busts_and_handoff",
        env!("CARGO_BIN_EXE_exchange_races_busts_and_handoff"),
    );
}

#[test]
fn example_03_exchange_market_ioc_fok_lifecycle() {
    run_bin(
        "exchange_market_ioc_fok_lifecycle",
        env!("CARGO_BIN_EXE_exchange_market_ioc_fok_lifecycle"),
    );
}

#[test]
fn example_04_exchange_stop_and_stoplimit_triggers() {
    run_bin(
        "exchange_stop_and_stoplimit_triggers",
        env!("CARGO_BIN_EXE_exchange_stop_and_stoplimit_triggers"),
    );
}

#[test]
fn example_05_exchange_package_combos_options() {
    run_bin(
        "exchange_package_combos_options",
        env!("CARGO_BIN_EXE_exchange_package_combos_options"),
    );
}

#[test]
fn example_06_exchange_ledger_eviction_and_capacity() {
    run_bin(
        "exchange_ledger_eviction_and_capacity",
        env!("CARGO_BIN_EXE_exchange_ledger_eviction_and_capacity"),
    );
}

#[test]
fn example_07_client_oms_out_of_order_and_races() {
    run_bin(
        "client_oms_out_of_order_and_races",
        env!("CARGO_BIN_EXE_client_oms_out_of_order_and_races"),
    );
}

#[test]
fn example_08_client_reconcile_watermarks_and_snapshots() {
    run_bin(
        "client_reconcile_watermarks_and_snapshots",
        env!("CARGO_BIN_EXE_client_reconcile_watermarks_and_snapshots"),
    );
}

#[test]
fn example_09_client_fix44_appendix_d_races() {
    run_bin(
        "client_fix44_appendix_d_races",
        env!("CARGO_BIN_EXE_client_fix44_appendix_d_races"),
    );
}

#[test]
fn example_10_client_trade_bust_correct_chains() {
    run_bin(
        "client_trade_bust_correct_chains",
        env!("CARGO_BIN_EXE_client_trade_bust_correct_chains"),
    );
}

#[test]
fn example_11_client_snapshot_rollbacks_and_cutovers() {
    run_bin(
        "client_snapshot_rollbacks_and_cutovers",
        env!("CARGO_BIN_EXE_client_snapshot_rollbacks_and_cutovers"),
    );
}

#[test]
fn example_12_client_multi_broker_alias_lineage() {
    run_bin(
        "client_multi_broker_alias_lineage",
        env!("CARGO_BIN_EXE_client_multi_broker_alias_lineage"),
    );
}

#[test]
fn example_13_simulated_tape_loopback() {
    run_bin(
        "simulated_tape_loopback",
        env!("CARGO_BIN_EXE_simulated_tape_loopback"),
    );
}

#[test]
fn example_14_simulated_tape_high_volume_churn() {
    run_bin(
        "simulated_tape_high_volume_churn",
        env!("CARGO_BIN_EXE_simulated_tape_high_volume_churn"),
    );
}

#[test]
fn example_15_simulated_tape_adversarial_network() {
    run_bin(
        "simulated_tape_adversarial_network",
        env!("CARGO_BIN_EXE_simulated_tape_adversarial_network"),
    );
}

#[test]
fn example_16_edge_cases_and_invariants() {
    run_bin(
        "edge_cases_and_invariants",
        env!("CARGO_BIN_EXE_edge_cases_and_invariants"),
    );
}

#[test]
fn example_17_v02_trailing_pegged_auctions_modifiers() {
    run_bin(
        "v02_trailing_pegged_auctions_modifiers",
        env!("CARGO_BIN_EXE_v02_trailing_pegged_auctions_modifiers"),
    );
}
