//! Regression tests for GitHub issues #63 and #64.

#![cfg(feature = "client")]

use ordstate_core::prelude::*;

fn cid(s: &str) -> ClOrdId {
    ClOrdId::try_from_bytes(s.as_bytes()).expect("valid ClOrdId")
}

fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_from_bytes(s.as_bytes()).expect("valid VenueOrderId")
}

fn eid(s: &str) -> ExecId {
    ExecId::try_from_bytes(s.as_bytes()).expect("valid ExecId")
}

fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_from_bytes(s.as_bytes()).expect("valid InstrumentId")
}

fn px(raw: i64) -> Price {
    Price::try_new(raw, 2).expect("valid price")
}

fn qty(raw: i64) -> Qty {
    Qty::try_new(raw, 0).expect("valid qty")
}

fn nz_qty(raw: i64) -> NonZeroQty {
    NonZeroQty::try_new(raw, 0).expect("valid nz qty")
}

fn send_and_ack(
    reg: &mut ClientRegistry,
    cl: &str,
    venue_id: &str,
    ts: u64,
    buf: &mut [Option<ClientOutput>; MAX_OUTPUTS_PER_CALL],
) -> OrderKey {
    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid(cl),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(10000)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                ts: Timestamp(ts),
            },
            buf,
        )
        .expect("SendNew");
    let k = r.key.expect("key");
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(vid(venue_id)),
                obs_boundary: None,
                ts: Timestamp(ts + 1),
            },
            buf,
        )
        .expect("OnAckNew");
    k
}

fn apply_fill(
    reg: &mut ClientRegistry,
    k: OrderKey,
    exec: &str,
    cl: Option<&str>,
    venue_id: Option<&str>,
    ts: u64,
    buf: &mut [Option<ClientOutput>; MAX_OUTPUTS_PER_CALL],
) -> ApplyResult {
    reg.apply(
        ClientInput::OnExecution {
            target: OrderRef::Key(k),
            cl_ord_id: cl.map(cid),
            venue_order_id: venue_id.map(vid),
            obs_boundary: None,
            exec_id: eid(exec),
            last_qty: nz_qty(10),
            last_px: px(10000),
            reported_cum: None,
            reported_leaves: None,
            reported_avg_px: None,
            reported_status: None,
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(ts),
        },
        buf,
    )
    .expect("OnExecution")
}

#[test]
fn test_issue63_case1_on_replaced_rotation_and_fact_alias_exhaustion_reported() {
    let mut cfg = RegistryConfig::for_orders(3, [0x63; 16]);
    cfg.max_aliases = 12;
    cfg.max_aliases_per_order = 4;
    let mut reg = ClientRegistry::try_new(cfg).expect("client");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let ka = send_and_ack(&mut reg, "A0", "VA", 1, &mut buf);
    let kb = send_and_ack(&mut reg, "B0", "VB", 10, &mut buf);
    let kc = send_and_ack(&mut reg, "C0", "VC", 20, &mut buf);

    // 4 extra ClOrdIds on B and 4 on C => 3 + 4 + 4 = 11 of 12 ClOrdId slots used.
    for i in 1..=4 {
        let _ = apply_fill(
            &mut reg,
            kb,
            &format!("EB{i}"),
            Some(&format!("B{i}")),
            None,
            30 + i,
            &mut buf,
        );
        let _ = apply_fill(
            &mut reg,
            kc,
            &format!("EC{i}"),
            Some(&format!("C{i}")),
            None,
            40 + i,
            &mut buf,
        );
    }

    // Rotation to REQ-CL takes slot 12; FACT-CL cannot fit and MUST be reported.
    let res = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(ka),
                cl_ord_id: Some(cid("FACT-CL")),
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: Some(cid("REQ-CL")),
                unsolicited: true,
                new_venue_order_id: None,
                new_qty: nz_qty(100),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: false,
                ts: Timestamp(100),
            },
            &mut buf,
        )
        .expect("OnReplaced");

    assert_eq!(res.outcome, Outcome::Applied);
    let outs: Vec<_> = buf
        .iter()
        .take(res.outputs_written)
        .flatten()
        .copied()
        .collect();
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::TermsConverged { .. }))
    );
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::AliasCapacityExceeded { .. }))
    );
    assert!(outs.iter().any(|o| matches!(
        o,
        ClientOutput::ReconciliationRequired {
            reason: ReconcileReason::AliasCapacityExceeded,
            ..
        }
    )));
    assert!(reg.get_order(ka).expect("view").needs_reconciliation);
    assert_eq!(reg.resolve_cl_ord_id(&cid("REQ-CL")), Some(ka));
    assert_eq!(reg.resolve_cl_ord_id(&cid("FACT-CL")), None);
    assert!(reg.check_invariants().is_ok());
}

#[test]
fn test_issue63_case2_venue_rotation_evicts_retired_cl_no_false_anomaly() {
    let mut cfg = RegistryConfig::for_orders(3, [0x63; 16]);
    cfg.max_aliases = 12;
    cfg.max_aliases_per_order = 4;
    let mut reg = ClientRegistry::try_new(cfg).expect("client");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let ka = send_and_ack(&mut reg, "A0", "VA", 1, &mut buf);
    let kb = send_and_ack(&mut reg, "B0", "VB", 10, &mut buf);
    let kc = send_and_ack(&mut reg, "C0", "VC", 20, &mut buf);

    // A: 4 fills, B: 4 fills, C: 1 fill => 3 + 4 + 4 + 1 = 12 of 12 ClOrdId slots used.
    for i in 1..=4 {
        let _ = apply_fill(
            &mut reg,
            ka,
            &format!("EA{i}"),
            Some(&format!("A{i}")),
            None,
            30 + i,
            &mut buf,
        );
        let _ = apply_fill(
            &mut reg,
            kb,
            &format!("EB{i}"),
            Some(&format!("B{i}")),
            None,
            40 + i,
            &mut buf,
        );
    }
    let _ = apply_fill(&mut reg, kc, "EC1", Some("C1"), None, 50, &mut buf);

    // Binding VA2 retires VA into A's full 4-slot ring, evicting A1 from cl_table
    // and freeing the slot needed for NEW-CL. No anomaly should be reported.
    let res = apply_fill(
        &mut reg,
        ka,
        "EA5",
        Some("NEW-CL"),
        Some("VA2"),
        60,
        &mut buf,
    );
    assert_eq!(res.outcome, Outcome::Applied);
    let outs: Vec<_> = buf
        .iter()
        .take(res.outputs_written)
        .flatten()
        .copied()
        .collect();
    assert_eq!(outs.len(), 1);
    assert!(matches!(outs[0], ClientOutput::ExecutionApplied { .. }));
    assert!(!reg.get_order(ka).expect("view").needs_reconciliation);
    assert_eq!(reg.resolve_cl_ord_id(&cid("NEW-CL")), Some(ka));
    assert_eq!(reg.resolve_venue_order_id(&vid("VA2")), Some(ka));
    assert!(reg.check_invariants().is_ok());
}

#[test]
fn test_issue63_related_on_replaced_full_table_rotation_preserves_active_cl() {
    let mut cfg = RegistryConfig::for_orders(3, [0x63; 16]);
    cfg.max_aliases = 12;
    cfg.max_aliases_per_order = 4;
    let mut reg = ClientRegistry::try_new(cfg).expect("client");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let ka = send_and_ack(&mut reg, "A0", "VA", 1, &mut buf);
    let kb = send_and_ack(&mut reg, "B0", "VB", 10, &mut buf);
    let kc = send_and_ack(&mut reg, "C0", "VC", 20, &mut buf);

    // Fill all 12 ClOrdId slots across B (4), C (4), and 1 pending cancel on B (1) => 3 + 4 + 4 + 1 = 12.
    for i in 1..=4 {
        let _ = apply_fill(
            &mut reg,
            kb,
            &format!("EB{i}"),
            Some(&format!("B{i}")),
            None,
            30 + i,
            &mut buf,
        );
        let _ = apply_fill(
            &mut reg,
            kc,
            &format!("EC{i}"),
            Some(&format!("C{i}")),
            None,
            40 + i,
            &mut buf,
        );
    }
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id: cid("CXL-B"),
                target: OrderRef::Key(kb),
                ts: Timestamp(50),
            },
            &mut buf,
        )
        .expect("SendCancel");

    // Table is 12/12 full; A has 0 retired entries. Unsolicited replace with req_cl_ord_id=REQ-CL
    // and cl_ord_id=None cannot bind REQ-CL. Must report AliasCapacityExceeded and keep A0 active.
    let res = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(ka),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: Some(cid("REQ-CL")),
                unsolicited: true,
                new_venue_order_id: None,
                new_qty: nz_qty(90),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: false,
                ts: Timestamp(100),
            },
            &mut buf,
        )
        .expect("OnReplaced");

    assert_eq!(res.outcome, Outcome::Applied);
    let outs: Vec<_> = buf
        .iter()
        .take(res.outputs_written)
        .flatten()
        .copied()
        .collect();
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::AliasCapacityExceeded { .. }))
    );
    assert!(outs.iter().any(|o| matches!(
        o,
        ClientOutput::ReconciliationRequired {
            reason: ReconcileReason::AliasCapacityExceeded,
            ..
        }
    )));
    assert!(reg.get_order(ka).expect("view").needs_reconciliation);
    assert_eq!(reg.resolve_cl_ord_id(&cid("REQ-CL")), None);
    let active_cl = reg.get_cl_ord_id(ka).expect("active cl");
    assert_eq!(active_cl, cid("A0"));
    assert_eq!(reg.resolve_cl_ord_id(&active_cl), Some(ka));
    assert!(reg.check_invariants().is_ok());
}

#[test]
fn test_issue64_on_order_snapshot_worst_case_with_alias_exhaustion_fits_max_outputs() {
    let mut cfg = RegistryConfig::for_orders(1, [0x64; 16]);
    cfg.max_aliases = 4;
    cfg.max_aliases_per_order = 4;
    let mut reg = ClientRegistry::try_new(cfg).expect("client");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // GTD + ALL_OR_NONE order, acknowledged, with 3 fills carrying new cl_ord_ids (4/4 table full).
    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid("C0"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtd,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(10000)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: Some(Timestamp(10_000)),
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("SendNew");
    let k = r.key.expect("key");
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(vid("V0")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("OnAckNew");

    for i in 1..=3 {
        let _ = apply_fill(
            &mut reg,
            k,
            &format!("E{i}"),
            Some(&format!("C{i}")),
            None,
            10 + i,
            &mut buf,
        );
    }

    // Authoritative closed snapshot triggering 7 core outputs + alias exhaustion on NEW-CL.
    let snap = OrderSnapshot {
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtd,
        is_triggered: false,
        exec_inst: ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY | (1 << 30)),
        ack: AckState::Acknowledged,
        closure: ClosureState::Canceled,
        reported_status: Some(ReportedStatus::new(b'Z')),
        order_qty: nz_qty(100),
        limit_px: None,
        stop_px: None,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: Some(Timestamp(10_000)),
        cum_qty: qty(20), // below local 30 -> LevelAdjusted(-10) + AllOrNonePartialClosure
        leaves_qty: Some(qty(0)),
        avg_px: Some(px(10000)),
        obs_boundary: ObsBoundary::try_new(1, 100).ok(),
    };

    let res = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k),
                cl_ord_id: Some(cid("NEW-CL")),
                venue_order_id: None,
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(100),
            },
            &mut buf,
        )
        .expect("worst-case OnOrderSnapshot must not fail with BufferTooSmall");

    assert_eq!(res.outcome, Outcome::Applied);
    assert_eq!(res.outputs_written, MAX_OUTPUTS_PER_CALL);
    let outs: Vec<_> = buf
        .iter()
        .take(res.outputs_written)
        .flatten()
        .copied()
        .collect();
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::CancelTimer { .. }))
    );
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::OrderClosed { .. }))
    );
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::UnknownExecInst { .. }))
    );
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::InvalidTermsForOrdType { .. }))
    );
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::LevelAdjusted { .. }))
    );
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. }))
    );
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::UnsupportedStatus { .. }))
    );
    assert!(
        outs.iter()
            .any(|o| matches!(o, ClientOutput::AliasCapacityExceeded { .. }))
    );

    let view = reg.get_order(k).expect("view");
    assert_eq!(view.closure, ClosureState::Canceled);
    assert!(view.needs_reconciliation);
    assert!(reg.check_invariants().is_ok());
}
