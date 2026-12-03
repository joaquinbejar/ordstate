//! Generic broker trace replay harness.
//!
//! Replays canonical binary input logs from `ORDSTATE_BROKER_TRACES_DIR` when set
//! locally, and always verifies the two mandatory snapshot-inclusion acceptance
//! traces (late pre-cutover correction ignored; post-snapshot correction with
//! unverified predecessor triggering reconciliation with zero delta).

#![cfg(feature = "client")]

use ordstate_core::prelude::*;

#[test]
fn test_mandatory_snapshot_inclusion_acceptance_traces() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x51; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: ClOrdId::try_new(b"TR-1").expect("cl"),
                instrument_id: InstrumentId::try_new(b"AAPL").expect("inst"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(15000, 2).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("send")
        .key
        .expect("k");

    // E1 = 3 @ seq 10
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(VenueOrderId::try_new(b"BRK-1").expect("v")),
                obs_boundary: Some(ObsBoundary::try_new(1, 10).expect("ob")),
                exec_id: ExecId::try_new(b"E1").expect("e1"),
                last_qty: NonZeroQty::try_new(3, 0).expect("3"),
                last_px: Price::try_new(15000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(3, 0).expect("3")),
                reported_leaves: Some(Qty::try_new(7, 0).expect("7")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("exec");

    // Authoritative snapshot at seq 30 already including correction G1=4.
    let snap = OrderSnapshot {
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        ack: AckState::Acknowledged,
        closure: ClosureState::Open,
        reported_status: Some(ReportedStatus::new(b'1')),
        order_qty: NonZeroQty::try_new(10, 0).expect("10"),
        limit_px: Some(Price::try_new(15000, 2).expect("px")),
        stop_px: None,
        expire_at: None,
        is_triggered: false,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        cum_qty: Qty::try_new(4, 0).expect("4"),
        leaves_qty: Some(Qty::try_new(6, 0).expect("6")),
        avg_px: Some(Price::try_new(15000, 2).expect("px")),
        obs_boundary: Some(ObsBoundary::try_new(1, 30).expect("ob")),
    };
    let _ = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(VenueOrderId::try_new(b"BRK-1").expect("v")),
                snapshot: snap,
                authoritative: true,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(30),
            },
            &mut buf,
        )
        .expect("snap");

    // Acceptance trace 1: late correction G1 (seq 20 <= cutover 30) is ignored without double-count.
    let r1 = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(VenueOrderId::try_new(b"BRK-1").expect("v")),
                obs_boundary: Some(ObsBoundary::try_new(1, 20).expect("ob")),
                exec_id: ExecId::try_new(b"G1").expect("g1"),
                exec_ref_id: ExecId::try_new(b"E1").expect("e1"),
                rev_num: Some(1),
                new_qty: NonZeroQty::try_new(4, 0).expect("4"),
                new_px: Price::try_new(15000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(4, 0).expect("4")),
                reported_leaves: Some(Qty::try_new(6, 0).expect("6")),
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(35),
            },
            &mut buf,
        )
        .expect("late g1");
    assert_eq!(
        r1.outcome,
        Outcome::Ignored(IgnoreReason::PreCutoverBackfill)
    );
    assert_eq!(reg.get_order(k).expect("v").cum_accounted.mantissa(), 4);

    // Acceptance trace 2: post-snapshot bust (seq 40 > cutover 30) with unverified predecessor
    // triggers reconciliation with zero delta.
    let r2 = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(VenueOrderId::try_new(b"BRK-1").expect("v")),
                obs_boundary: Some(ObsBoundary::try_new(1, 40).expect("ob")),
                exec_id: ExecId::try_new(b"H1").expect("h1"),
                exec_ref_id: ExecId::try_new(b"E1").expect("e1"),
                rev_num: Some(2),
                reported_cum: Some(Qty::ZERO),
                reported_leaves: Some(Qty::try_new(10, 0).expect("10")),
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(40),
            },
            &mut buf,
        )
        .expect("untrusted h1");
    assert_eq!(
        r2.outcome,
        Outcome::Uncertain(UncertainReason::UntrustedCorrectionBase)
    );
    assert_eq!(reg.get_order(k).expect("v").cum_accounted.mantissa(), 4);
    assert!(reg.get_order(k).expect("v").needs_reconciliation);
}

#[test]
fn test_optional_private_broker_trace_replay() {
    let Ok(dir) = std::env::var("ORDSTATE_BROKER_TRACES_DIR") else {
        // Public CI runs without private broker traces; synthetic acceptance
        // traces above still execute unconditionally.
        return;
    };
    let entries = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("ORDSTATE_BROKER_TRACES_DIR={dir:?} is unreadable: {e}"));
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let mut trace_files_replayed = 0usize;

    for entry in entries {
        let entry = entry.expect("read trace dir entry");
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("bin") {
            continue;
        }
        trace_files_replayed += 1;
        let bytes = std::fs::read(&path).expect("read trace file");
        let mut reg =
            ClientRegistry::try_new(RegistryConfig::for_orders(64, [0x52; 16])).expect("reg");
        let mut pos = 0usize;
        let mut step_outcomes: Vec<String> = Vec::new();
        while pos + 4 <= bytes.len() {
            let mut len_bytes = [0u8; 4];
            len_bytes.copy_from_slice(&bytes[pos..pos + 4]);
            let rec_len = u32::from_le_bytes(len_bytes) as usize;
            pos += 4;
            assert!(
                pos + rec_len <= bytes.len(),
                "truncated trace record in {}",
                path.display()
            );
            let res = reg
                .replay_record(&bytes[pos..pos + rec_len], &mut buf)
                .expect("replay broker record");
            reg.check_invariants().expect("invariants");
            step_outcomes.push(format!("{:?}", res.outcome));
            pos += rec_len;
        }
        assert!(
            !step_outcomes.is_empty(),
            "trace file {} contained zero records",
            path.display()
        );

        // Require an adjacent `.expected` file with per-event outcomes and provenance source.
        let expected_path = path.with_extension("expected");
        assert!(
            expected_path.exists(),
            "missing required expected-outcome file {} for private trace {}",
            expected_path.display(),
            path.display()
        );
        let expected = std::fs::read_to_string(&expected_path).expect("read .expected sidecar");
        let mut seen_steps = vec![false; step_outcomes.len()];
        let mut has_provenance = false;
        for line in expected.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                panic!("invalid line in {}: {line}", expected_path.display());
            };
            let key_str = k.trim();
            if let Some(step_idx_str) = key_str
                .strip_prefix("step.")
                .and_then(|s| s.strip_suffix(".outcome"))
            {
                let idx: usize = step_idx_str.parse().expect("parse step index");
                let got = step_outcomes
                    .get(idx)
                    .unwrap_or_else(|| panic!("step {idx} out of range in {}", path.display()));
                assert!(
                    !seen_steps[idx],
                    "duplicate step.{idx}.outcome in {}",
                    expected_path.display()
                );
                seen_steps[idx] = true;
                assert_eq!(
                    got,
                    v.trim(),
                    "step {idx} outcome mismatch in {}",
                    path.display()
                );
                continue;
            }
            match key_str {
                "live_orders" => {
                    let want: usize = v.trim().parse().expect("parse live_orders");
                    assert_eq!(
                        reg.len(),
                        want,
                        "live_orders mismatch in {}",
                        path.display()
                    );
                }
                "cum_accounted" => {
                    let want: i64 = v.trim().parse().expect("parse cum_accounted");
                    let key = reg.iter_orders().next().expect("at least one live order");
                    assert_eq!(
                        reg.get_order(key).expect("view").cum_accounted.mantissa(),
                        want,
                        "cum_accounted mismatch in {}",
                        path.display()
                    );
                }
                "needs_reconciliation" => {
                    let want: bool = v.trim().parse().expect("parse needs_reconciliation");
                    let key = reg.iter_orders().next().expect("at least one live order");
                    assert_eq!(
                        reg.get_order(key).expect("view").needs_reconciliation,
                        want,
                        "needs_reconciliation mismatch in {}",
                        path.display()
                    );
                }
                "provenance_source" => {
                    assert!(
                        !v.trim().is_empty(),
                        "provenance_source must be non-empty in {}",
                        expected_path.display()
                    );
                    has_provenance = true;
                }
                other => panic!("unknown key `{other}` in {}", expected_path.display()),
            }
        }
        assert!(
            has_provenance,
            "missing required `provenance_source=...` in {}",
            expected_path.display()
        );
        for (idx, seen) in seen_steps.iter().enumerate() {
            assert!(
                *seen,
                "missing required `step.{idx}.outcome=...` in {}",
                expected_path.display()
            );
        }
    }

    assert!(
        trace_files_replayed > 0,
        "ORDSTATE_BROKER_TRACES_DIR={dir:?} contained zero .bin trace files"
    );
}
