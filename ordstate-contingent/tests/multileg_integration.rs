//! End-to-end integration tests for native multi-leg tracking with per-leg fills
//! (`ordstate_contingent::MultiLegTracker`) driven by `ordstate_core::ClientRegistry`.

use ordstate_contingent::{
    LegId, MAX_MULTILEG_PREFIX_LEN, MultiLegAction, MultiLegConfig, MultiLegError, MultiLegEvent,
    MultiLegLegSpec, MultiLegStatus, MultiLegTracker,
};
use ordstate_core::prelude::*;

fn cl(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("valid cl_ord_id")
}

fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("valid instrument_id")
}

fn exec(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("valid exec_id")
}

fn ven(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("valid venue_order_id")
}

fn px(raw: i64) -> Price {
    Price::try_new(raw, 2).expect("valid price")
}

fn nz_qty(raw: i64) -> NonZeroQty {
    NonZeroQty::try_new(raw, 0).expect("valid non-zero qty")
}

#[allow(clippy::too_many_arguments)]
fn submit_and_ack(
    reg: &mut ClientRegistry,
    cl_id: &str,
    symbol: &str,
    side: Side,
    qty: i64,
    limit: i64,
    venue_id: &str,
    ts: u64,
) -> OrderKey {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let res = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl(cl_id),
                instrument_id: inst(symbol),
                side,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(qty),
                limit_px: Some(px(limit)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("send new");
    let key = res.key.expect("order key");
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: Some(ven(venue_id)),
                obs_boundary: None,
                ts: Timestamp(ts + 1),
            },
            &mut buf,
        )
        .expect("ack new");
    key
}

fn fill(
    reg: &mut ClientRegistry,
    key: OrderKey,
    exec_id: &str,
    last_qty: i64,
    last_px: i64,
    ts: u64,
) {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec(exec_id),
                last_qty: nz_qty(last_qty),
                last_px: px(last_px),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("fill");
}

fn cancel_order(reg: &mut ClientRegistry, key: OrderKey, req_cl_ord_id: ClOrdId, ts: u64) {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id,
                target: OrderRef::Key(key),
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("send cancel");
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: None,
                reported_leaves: Some(Qty::ZERO),
                reported_avg_px: None,
                ts: Timestamp(ts + 1),
            },
            &mut buf,
        )
        .expect("on canceled");
}

#[test]
fn vertical_spread_per_leg_fills_and_signed_net_notional() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0xA1; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();

    // Vertical debit call spread: Buy 10x AAPL-200C @ 5.20, Sell 10x AAPL-210C @ 2.10.
    let k_long = submit_and_ack(&mut reg, "L1", "AAPL-200C", Side::Buy, 10, 520, "V1", 10);
    let k_short = submit_and_ack(&mut reg, "L2", "AAPL-210C", Side::Sell, 10, 210, "V2", 12);

    let ml_id = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k_long,
                instrument_id: inst("AAPL-200C"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k_short,
                instrument_id: inst("AAPL-210C"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register spread");

    assert_eq!(
        tracker.get(ml_id).expect("ml").status,
        MultiLegStatus::Working
    );

    // Long leg fills 10 first -> RatioImbalance (min=0, max=10).
    fill(&mut reg, k_long, "E1", 10, 520, 20);
    let ev1 = tracker
        .on_order_update(k_long, &reg.get_order(k_long).expect("v"))
        .expect("ev1");
    assert_eq!(
        ev1,
        vec![
            MultiLegEvent::LegFillProgress {
                multi_leg_id: ml_id,
                leg_id: LegId(0),
                order_key: k_long,
                cum_qty_raw: 10,
                target_qty_raw: 10,
            },
            MultiLegEvent::RatioImbalance {
                multi_leg_id: ml_id,
                min_units: 0,
                max_units: 10,
            },
        ]
    );
    assert_eq!(
        tracker.get(ml_id).expect("ml").status,
        MultiLegStatus::PartiallyFilled
    );
    assert!(!tracker.get(ml_id).expect("ml").is_ratio_balanced());

    // Short leg fills 10 -> MultiLegFilled, balanced, exact signed net cashflow = +2100 - 5200 = -3100.
    fill(&mut reg, k_short, "E2", 10, 210, 30);
    let ev2 = tracker
        .on_order_update(k_short, &reg.get_order(k_short).expect("v"))
        .expect("ev2");
    assert_eq!(
        ev2,
        vec![
            MultiLegEvent::LegFillProgress {
                multi_leg_id: ml_id,
                leg_id: LegId(1),
                order_key: k_short,
                cum_qty_raw: 10,
                target_qty_raw: 10,
            },
            MultiLegEvent::MultiLegFilled {
                multi_leg_id: ml_id,
            },
        ]
    );
    let order = tracker.get(ml_id).expect("ml");
    assert_eq!(order.status, MultiLegStatus::Filled);
    assert!(order.is_ratio_balanced());
    assert_eq!(order.unit_bounds(), (10, 10));
    assert_eq!(order.signed_net_notional_raw(), Some(-3100));

    tracker.purge_terminal(ml_id).expect("purge");
    assert_eq!(tracker.active_count(), 0);
}

#[test]
fn butterfly_1_2_1_ratio_tracking() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0xA2; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();

    // 5x Butterfly (1:2:1) => quantities 5, 10, 5.
    let k0 = submit_and_ack(&mut reg, "B0", "OPT-100", Side::Buy, 5, 600, "V0", 10);
    let k1 = submit_and_ack(&mut reg, "B1", "OPT-105", Side::Sell, 10, 350, "V1", 12);
    let k2 = submit_and_ack(&mut reg, "B2", "OPT-110", Side::Buy, 5, 150, "V2", 14);

    let ml_id = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("OPT-100"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(5),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("OPT-105"),
                side: Side::Sell,
                ratio: 2,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k2,
                instrument_id: inst("OPT-110"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(5),
            },
        ])
        .expect("register butterfly");

    // Partial balanced fill of 2 spread units: 2, 4, 2.
    fill(&mut reg, k0, "E0", 2, 600, 20);
    let _ = tracker
        .on_order_update(k0, &reg.get_order(k0).expect("v0"))
        .expect("u0");
    fill(&mut reg, k1, "E1", 4, 350, 21);
    let _ = tracker
        .on_order_update(k1, &reg.get_order(k1).expect("v1"))
        .expect("u1");
    fill(&mut reg, k2, "E2", 2, 150, 22);
    let _ = tracker
        .on_order_update(k2, &reg.get_order(k2).expect("v2"))
        .expect("u2");

    let snap = tracker.get(ml_id).expect("ml");
    assert_eq!(snap.status, MultiLegStatus::PartiallyFilled);
    assert!(snap.is_ratio_balanced());
    assert_eq!(snap.unit_bounds(), (2, 2));

    // Fill remaining 3 spread units: 3, 6, 3.
    fill(&mut reg, k0, "E3", 3, 600, 30);
    let _ = tracker
        .on_order_update(k0, &reg.get_order(k0).expect("v0"))
        .expect("u3");
    fill(&mut reg, k1, "E4", 6, 350, 31);
    let _ = tracker
        .on_order_update(k1, &reg.get_order(k1).expect("v1"))
        .expect("u4");
    fill(&mut reg, k2, "E5", 3, 150, 32);
    let ev_final = tracker
        .on_order_update(k2, &reg.get_order(k2).expect("v2"))
        .expect("u5");

    assert!(ev_final.contains(&MultiLegEvent::MultiLegFilled {
        multi_leg_id: ml_id
    }));
    // Net cashflow: -5*600 + 10*350 - 5*150 = -3000 + 3500 - 750 = -250.
    assert_eq!(
        tracker.get(ml_id).expect("ml").signed_net_notional_raw(),
        Some(-250)
    );
}

#[test]
fn legged_out_detection_and_cancel_remaining_legs() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0xA3; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();

    let k0 = submit_and_ack(&mut reg, "LO0", "LEG-A", Side::Buy, 10, 500, "V0", 10);
    let k1 = submit_and_ack(&mut reg, "LO1", "LEG-B", Side::Sell, 10, 400, "V1", 12);
    let k2 = submit_and_ack(&mut reg, "LO2", "LEG-C", Side::Sell, 10, 100, "V2", 14);

    let ml_id = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("LEG-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("LEG-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k2,
                instrument_id: inst("LEG-C"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register");

    // Leg 0 fills fully.
    fill(&mut reg, k0, "E0", 10, 500, 20);
    let _ = tracker
        .on_order_update(k0, &reg.get_order(k0).expect("v0"))
        .expect("u0");

    // Leg 1 is canceled with 0 fills -> LeggedOut!
    cancel_order(&mut reg, k1, cl("CXL-1"), 25);
    let ev = tracker
        .on_order_update(k1, &reg.get_order(k1).expect("v1"))
        .expect("u1");
    assert_eq!(
        ev,
        vec![MultiLegEvent::LeggedOut {
            multi_leg_id: ml_id,
            filled_legs: 1,
            short_legs: 1,
        }]
    );
    assert_eq!(
        tracker.get(ml_id).expect("ml").status,
        MultiLegStatus::LeggedOut
    );

    // Cannot purge while leg 2 is still open!
    assert_eq!(
        tracker.purge_terminal(ml_id),
        Err(MultiLegError::NotTerminal(ml_id))
    );

    // Host requests cancel_remaining_legs -> emits CancelOrder for leg 2 only.
    let actions = tracker
        .cancel_remaining_legs(ml_id, Timestamp(30))
        .expect("cancel remaining");
    assert_eq!(actions.len(), 1);
    let req_id = match &actions[0] {
        MultiLegAction::CancelLeg {
            multi_leg_id,
            leg_id,
            order_key,
            req_cl_ord_id,
            ..
        } => {
            assert_eq!(*multi_leg_id, ml_id);
            assert_eq!(*leg_id, LegId(2));
            assert_eq!(*order_key, k2);
            *req_cl_ord_id
        }
        other => panic!("expected CancelLeg, got {other:?}"),
    };

    cancel_order(&mut reg, k2, req_id, 35);
    let _ = tracker
        .on_order_update(k2, &reg.get_order(k2).expect("v2"))
        .expect("u2");

    // Now all legs are terminal -> purge succeeds.
    tracker.purge_terminal(ml_id).expect("purge after unwind");
    assert_eq!(tracker.active_count(), 0);
}

#[test]
fn multileg_all_canceled_and_error_invariants() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0xA4; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();

    let k0 = submit_and_ack(&mut reg, "C0", "SYM-A", Side::Buy, 10, 100, "V0", 1);
    let k1 = submit_and_ack(&mut reg, "C1", "SYM-B", Side::Sell, 10, 100, "V1", 2);

    // TooFewLegs
    assert_eq!(
        tracker.register_multileg(&[MultiLegLegSpec {
            order_key: k0,
            instrument_id: inst("SYM-A"),
            side: Side::Buy,
            ratio: 1,
            target_qty: nz_qty(10),
        }]),
        Err(MultiLegError::TooFewLegs { count: 1 })
    );

    // ZeroRatio
    assert_eq!(
        tracker.register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 0,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ]),
        Err(MultiLegError::ZeroRatio { leg_index: 0 })
    );

    // DuplicateOrderKey
    assert_eq!(
        tracker.register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ]),
        Err(MultiLegError::DuplicateOrderKey(k0))
    );

    let ml_id = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register");

    // OrderAlreadyBound
    assert_eq!(
        tracker.register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ]),
        Err(MultiLegError::OrderAlreadyBound {
            key: k0,
            existing: ml_id,
        })
    );

    // Cancel both legs with 0 fills -> MultiLegCanceled.
    cancel_order(&mut reg, k0, cl("X0"), 10);
    let _ = tracker
        .on_order_update(k0, &reg.get_order(k0).expect("v0"))
        .expect("u0");
    cancel_order(&mut reg, k1, cl("X1"), 12);
    let ev = tracker
        .on_order_update(k1, &reg.get_order(k1).expect("v1"))
        .expect("u1");
    assert_eq!(
        ev,
        vec![MultiLegEvent::MultiLegCanceled {
            multi_leg_id: ml_id
        }]
    );
    assert_eq!(
        tracker.get(ml_id).expect("ml").status,
        MultiLegStatus::Canceled
    );
}

#[test]
fn issue_18_exact_notional_preserves_non_integer_average_cashflow() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0xA5; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Unit price/qty scales (scale = 0):
    // Buy leg: 1 @ 100 and 1 @ 101 => exact notional = 201 (avg_px rounds half-even to 100!).
    // Sell leg: 1 @ 100 => exact notional = 100.
    // Exact signed net cashflow = +100 - 201 = -101.
    let res_buy = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("EX-B"),
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 0,
                term_qty_scale: 0,
                qty: nz_qty(2),
                limit_px: Some(Price::try_new(101, 0).expect("px")),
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
        .expect("send buy");
    let k_buy = res_buy.key.expect("k_buy");
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k_buy),
                cl_ord_id: None,
                venue_order_id: Some(ven("VB")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack buy");

    let res_sell = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("EX-S"),
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 0,
                term_qty_scale: 0,
                qty: nz_qty(1),
                limit_px: Some(Price::try_new(100, 0).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("send sell");
    let k_sell = res_sell.key.expect("k_sell");
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k_sell),
                cl_ord_id: None,
                venue_order_id: Some(ven("VS")),
                obs_boundary: None,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("ack sell");

    let ml_id = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k_buy,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 2,
                target_qty: nz_qty(2),
            },
            MultiLegLegSpec {
                order_key: k_sell,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(1),
            },
        ])
        .expect("register");

    // Fill buy 1 @ 100 and 1 @ 101.
    for (eid, p, t) in [("EB1", 100, 10), ("EB2", 101, 11)] {
        let _ = reg
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(k_buy),
                    cl_ord_id: None,
                    venue_order_id: None,
                    obs_boundary: None,
                    exec_id: exec(eid),
                    last_qty: nz_qty(1),
                    last_px: Price::try_new(p, 0).expect("p"),
                    reported_cum: None,
                    reported_leaves: None,
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: false,
                    ts: Timestamp(t),
                },
                &mut buf,
            )
            .expect("fill buy");
    }
    // Fill sell 1 @ 100.
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k_sell),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec("ES1"),
                last_qty: nz_qty(1),
                last_px: Price::try_new(100, 0).expect("p"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(12),
            },
            &mut buf,
        )
        .expect("fill sell");

    let buy_view = reg.get_order(k_buy).expect("vb");
    let buy_notional = reg.order_notional(k_buy).expect("nb");
    assert_eq!(buy_view.avg_px.expect("avg").mantissa(), 100); // half-even rounded
    assert_eq!(buy_notional.get(), 201); // exact!

    let _ = tracker
        .on_order_update_with_notional(k_buy, &buy_view, buy_notional)
        .expect("u buy");
    let ev = tracker
        .on_order_update_with_notional(
            k_sell,
            &reg.get_order(k_sell).expect("vs"),
            reg.order_notional(k_sell).expect("ns"),
        )
        .expect("u sell");

    assert!(ev.contains(&MultiLegEvent::MultiLegFilled {
        multi_leg_id: ml_id
    }));
    assert_eq!(
        tracker.get(ml_id).expect("ml").signed_net_notional_raw(),
        Some(-101)
    );
}

#[test]
fn issue_20_unchanged_updates_are_no_op_and_preserve_equivalence() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0xA6; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();

    let k0 = submit_and_ack(&mut reg, "U0", "SYM-A", Side::Buy, 10, 100, "V0", 1);
    let k1 = submit_and_ack(&mut reg, "U1", "SYM-B", Side::Sell, 10, 100, "V1", 2);
    let ml_id = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register");

    let v0 = reg.get_order(k0).expect("v0");
    for _ in 0..100 {
        let ev = tracker.on_order_update(k0, &v0).expect("noop");
        assert!(ev.is_empty());
    }
    assert_eq!(
        tracker.get(ml_id).expect("ml").status,
        MultiLegStatus::Working
    );
}

#[test]
fn issue_27_and_28_multileg_cancel_reject_and_config_persistence() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0xA7; 16])).expect("reg");
    let mut tracker1 = MultiLegTracker::with_id_prefix("ML1").expect("valid prefix");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k0 = submit_and_ack(&mut reg, "M27-0", "SYM-A", Side::Buy, 10, 100, "V0", 1);
    let k1 = submit_and_ack(&mut reg, "M27-1", "SYM-B", Side::Sell, 10, 100, "V1", 2);
    let ml1 = tracker1
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register");

    let acts1 = tracker1
        .cancel_remaining_legs(ml1, Timestamp(10))
        .expect("cancel 1");
    assert_eq!(acts1.len(), 2);
    let cxl_k0_1 = match &acts1[0] {
        MultiLegAction::CancelLeg { req_cl_ord_id, .. } => *req_cl_ord_id,
        other => panic!("expected CancelLeg, got {other:?}"),
    };

    // SendCancel (feed PendingCancel view so tracker observes cancel in flight), then OnCancelReject.
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id: cxl_k0_1,
                target: OrderRef::Key(k0),
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("send cancel");
    let _ = tracker1
        .on_order_update(k0, &reg.get_order(k0).expect("v0 pending"))
        .expect("update pending cancel");
    let _ = reg
        .apply(
            ClientInput::OnCancelReject {
                target: OrderRef::Key(k0),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: cxl_k0_1,
                response_to: CxlRejResponseTo::Cancel,
                reason: CxlRejReason::BrokerOption,
                reported_status: None,
                venue_code: 0,
                ts: Timestamp(12),
            },
            &mut buf,
        )
        .expect("reject cancel");

    // Feeding k0's view clears cancel_requested latch!
    let _ = tracker1
        .on_order_update(k0, &reg.get_order(k0).expect("v0"))
        .expect("update after reject");
    let acts2 = tracker1
        .cancel_remaining_legs(ml1, Timestamp(13))
        .expect("cancel retry");
    assert_eq!(acts2.len(), 1);
    let cxl_k0_2 = match &acts2[0] {
        MultiLegAction::CancelLeg {
            order_key,
            req_cl_ord_id,
            ..
        } => {
            assert_eq!(*order_key, k0);
            assert_ne!(*req_cl_ord_id, cxl_k0_1);
            *req_cl_ord_id
        }
        other => panic!("expected CancelLeg retry, got {other:?}"),
    };
    cancel_order(&mut reg, k0, cxl_k0_2, 14);

    // Persisting config and restarting produces non-colliding IDs on the same registry.
    let saved: MultiLegConfig = tracker1.config();
    let mut tracker2 = MultiLegTracker::with_config(saved).expect("valid config");
    let k2 = submit_and_ack(&mut reg, "M28-2", "SYM-A", Side::Buy, 10, 100, "V2", 20);
    let k3 = submit_and_ack(&mut reg, "M28-3", "SYM-B", Side::Sell, 10, 100, "V3", 21);
    let ml2 = tracker2
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k2,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k3,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register 2");
    assert_ne!(ml1, ml2);
    let acts3 = tracker2
        .cancel_remaining_legs(ml2, Timestamp(22))
        .expect("cancel 3");
    let cxl_k2 = match &acts3[0] {
        MultiLegAction::CancelLeg { req_cl_ord_id, .. } => *req_cl_ord_id,
        other => panic!("expected CancelLeg, got {other:?}"),
    };
    assert_ne!(cxl_k2, cxl_k0_1);
    assert_ne!(cxl_k2, cxl_k0_2);
    cancel_order(&mut reg, k2, cxl_k2, 23);
}

#[test]
fn issue_29_balanced_partial_fill_closed_is_terminal_and_purgeable() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0xA8; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();

    let k0 = submit_and_ack(&mut reg, "P0", "SYM-A", Side::Buy, 100, 100, "V0", 1);
    let k1 = submit_and_ack(&mut reg, "P1", "SYM-B", Side::Sell, 100, 100, "V1", 2);
    let ml_id = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(100),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(100),
            },
        ])
        .expect("register");

    // Fill 50 on each leg, then cancel both.
    fill(&mut reg, k0, "EP0", 50, 100, 10);
    let _ = tracker
        .on_order_update(k0, &reg.get_order(k0).expect("v0"))
        .expect("u0");
    fill(&mut reg, k1, "EP1", 50, 100, 11);
    let _ = tracker
        .on_order_update(k1, &reg.get_order(k1).expect("v1"))
        .expect("u1");

    cancel_order(&mut reg, k0, cl("CP0"), 20);
    let _ = tracker
        .on_order_update(k0, &reg.get_order(k0).expect("v0"))
        .expect("u2");
    cancel_order(&mut reg, k1, cl("CP1"), 22);
    let ev = tracker
        .on_order_update(k1, &reg.get_order(k1).expect("v1"))
        .expect("u3");

    assert_eq!(
        ev,
        vec![MultiLegEvent::MultiLegPartiallyFilledClosed {
            multi_leg_id: ml_id
        }]
    );
    let order = tracker.get(ml_id).expect("ml");
    assert_eq!(order.status, MultiLegStatus::PartiallyFilledClosed);
    assert!(order.status.is_terminal());
    assert!(order.is_ratio_balanced());

    tracker.purge_terminal(ml_id).expect("purge partial closed");
    assert_eq!(tracker.active_count(), 0);
}

#[test]
fn issue_30_scale_widening_and_exact_ratio_imbalance_detection() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0xA9; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Part 1: Quantity scale widens from 0 -> 2 on fractional fill of 0.50, then 99, then other leg cancels.
    let ka = submit_and_ack(&mut reg, "S30-A", "SYM-A", Side::Buy, 100, 100, "VA", 1);
    let kb = submit_and_ack(&mut reg, "S30-B", "SYM-B", Side::Sell, 100, 100, "VB", 2);
    let ml1 = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: ka,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(100),
            },
            MultiLegLegSpec {
                order_key: kb,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(100),
            },
        ])
        .expect("register 1");

    // Fractional fill 0.50 (scale 2) on leg A.
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ka),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec("E30-1"),
                last_qty: NonZeroQty::try_new(50, 2).expect("0.50"),
                last_px: px(100),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("fill 0.50");
    let ev1 = tracker
        .on_order_update(ka, &reg.get_order(ka).expect("va"))
        .expect("widened scale must not fail");
    assert!(matches!(
        ev1.first(),
        Some(MultiLegEvent::LegFillProgress {
            cum_qty_raw: 50,
            target_qty_raw: 10_000,
            ..
        })
    ));

    // Additional fill of 99 -> cum = 99.50 (9950 at scale 2).
    fill(&mut reg, ka, "E30-2", 99, 100, 11);
    let ev2 = tracker
        .on_order_update(ka, &reg.get_order(ka).expect("va"))
        .expect("second fill after widening");
    assert!(matches!(
        ev2.first(),
        Some(MultiLegEvent::LegFillProgress {
            cum_qty_raw: 9950,
            target_qty_raw: 10_000,
            ..
        })
    ));

    // Other leg cancels with 0 fills -> LeggedOut!
    cancel_order(&mut reg, kb, cl("C30-B"), 12);
    let ev3 = tracker
        .on_order_update(kb, &reg.get_order(kb).expect("vb"))
        .expect("legged out");
    assert_eq!(
        ev3,
        vec![MultiLegEvent::LeggedOut {
            multi_leg_id: ml1,
            filled_legs: 1,
            short_legs: 1,
        }]
    );
    assert_eq!(
        tracker.get(ml1).expect("ml1").status,
        MultiLegStatus::LeggedOut
    );

    // Part 2: Legs 1:2, leg C fills 1 and cancels, leg D fills 3 and cancels -> NOT balanced, LeggedOut!
    let kc = submit_and_ack(&mut reg, "S30-C", "SYM-C", Side::Buy, 5, 100, "VC", 20);
    let kd = submit_and_ack(&mut reg, "S30-D", "SYM-D", Side::Sell, 10, 100, "VD", 21);
    let ml2 = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: kc,
                instrument_id: inst("SYM-C"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(5),
            },
            MultiLegLegSpec {
                order_key: kd,
                instrument_id: inst("SYM-D"),
                side: Side::Sell,
                ratio: 2,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register 2");

    fill(&mut reg, kc, "E30-C", 1, 100, 30);
    let _ = tracker
        .on_order_update(kc, &reg.get_order(kc).expect("vc"))
        .expect("uc");
    cancel_order(&mut reg, kc, cl("C30-C"), 31);
    let _ = tracker
        .on_order_update(kc, &reg.get_order(kc).expect("vc"))
        .expect("uc cxl");

    fill(&mut reg, kd, "E30-D", 3, 100, 32);
    let ev_d = tracker
        .on_order_update(kd, &reg.get_order(kd).expect("vd"))
        .expect("ud");
    assert!(!tracker.get(ml2).expect("ml2").is_ratio_balanced());
    assert_eq!(
        ev_d.last(),
        Some(&MultiLegEvent::LeggedOut {
            multi_leg_id: ml2,
            filled_legs: 2,
            short_legs: 1,
        })
    );
    cancel_order(&mut reg, kd, cl("C30-D"), 33);
    let _ = tracker
        .on_order_update(kd, &reg.get_order(kd).expect("vd"))
        .expect("ud cxl");
    assert_eq!(
        tracker.get(ml2).expect("ml2").status,
        MultiLegStatus::LeggedOut
    );
    tracker.purge_terminal(ml2).expect("purge ml2");
}

#[test]
fn issue_58_multileg_no_spurious_latch_clear_and_bounded_cancel_retries() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x58; 16])).expect("reg");
    let mut tracker = MultiLegTracker::with_config(MultiLegConfig {
        id_prefix: String::from("ML58"),
        next_id: Some(1),
        next_cancel_seq: Some(1),
        max_cancel_retries: 2,
    })
    .expect("valid config");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k0 = submit_and_ack(&mut reg, "M58-0", "SYM-A", Side::Buy, 10, 100, "V58-0", 1);
    let k1 = submit_and_ack(&mut reg, "M58-1", "SYM-B", Side::Sell, 10, 100, "V58-1", 2);
    let ml = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register");

    let acts1 = tracker
        .cancel_remaining_legs(ml, Timestamp(10))
        .expect("cancel 1");
    assert_eq!(acts1.len(), 2);
    let mut cur_cxl_k0 = match &acts1[0] {
        MultiLegAction::CancelLeg { req_cl_ord_id, .. } => *req_cl_ord_id,
        other => panic!("expected CancelLeg, got {other:?}"),
    };

    // Part 1: Feeding k0's New view BEFORE SendCancel must NOT clear cancel_requested!
    let ev_before = tracker
        .on_order_update(k0, &reg.get_order(k0).expect("v0"))
        .expect("update before send");
    assert!(ev_before.is_empty());
    let acts_dup = tracker
        .cancel_remaining_legs(ml, Timestamp(11))
        .expect("no dup cancel");
    assert!(acts_dup.is_empty());

    // Part 2: Reject cancel repeatedly -> bounded by max_cancel_retries (2), then CancelFailed.
    let mut total_k0_cancels: u32 = 1;
    let mut cancel_failed_events = Vec::new();
    let mut ts = 20u64;
    for _ in 0..8 {
        let _ = reg
            .apply(
                ClientInput::SendCancel {
                    req_cl_ord_id: cur_cxl_k0,
                    target: OrderRef::Key(k0),
                    ts: Timestamp(ts),
                },
                &mut buf,
            )
            .expect("send cancel");
        let ev_p = tracker
            .on_order_update(k0, &reg.get_order(k0).expect("v0p"))
            .expect("update pending");
        assert!(ev_p.is_empty());
        ts += 1;

        let _ = reg
            .apply(
                ClientInput::OnCancelReject {
                    target: OrderRef::Key(k0),
                    cl_ord_id: None,
                    venue_order_id: None,
                    obs_boundary: None,
                    req_cl_ord_id: cur_cxl_k0,
                    response_to: CxlRejResponseTo::Cancel,
                    reason: CxlRejReason::BrokerOption,
                    reported_status: None,
                    venue_code: 0,
                    ts: Timestamp(ts),
                },
                &mut buf,
            )
            .expect("reject cancel");
        let ev_r = tracker
            .on_order_update(k0, &reg.get_order(k0).expect("v0r"))
            .expect("update reject");
        cancel_failed_events.extend(ev_r);
        ts += 1;

        let next_acts = tracker
            .cancel_remaining_legs(ml, Timestamp(ts))
            .expect("retry cancel");
        ts += 1;
        if let Some(MultiLegAction::CancelLeg { req_cl_ord_id, .. }) = next_acts.first() {
            total_k0_cancels += 1;
            cur_cxl_k0 = *req_cl_ord_id;
        } else {
            break;
        }
    }

    assert_eq!(total_k0_cancels, 3);
    assert_eq!(
        cancel_failed_events,
        vec![MultiLegEvent::CancelFailed {
            multi_leg_id: ml,
            leg_id: LegId(0),
            order_key: k0,
            attempts: 3,
        }]
    );
    assert!(!tracker.on_cancel_rejected(k0));
}

#[test]
fn issue_60_multileg_updates_after_terminal_trade_bust_and_price_correction() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x60; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Part 1: Trade bust after MultiLegFilled reopens strategy and reports RatioImbalance.
    let ka = submit_and_ack(&mut reg, "M60-A", "SYM-A", Side::Buy, 10, 100, "V60-A", 1);
    let kb = submit_and_ack(&mut reg, "M60-B", "SYM-B", Side::Sell, 10, 105, "V60-B", 2);
    let ml1 = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: ka,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: kb,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register 1");

    fill(&mut reg, ka, "E60-A", 10, 100, 10);
    let _ = tracker
        .on_order_update(ka, &reg.get_order(ka).expect("va"))
        .expect("ua");
    fill(&mut reg, kb, "E60-B", 10, 105, 11);
    let ev_filled = tracker
        .on_order_update(kb, &reg.get_order(kb).expect("vb"))
        .expect("ub");
    assert!(ev_filled.contains(&MultiLegEvent::MultiLegFilled { multi_leg_id: ml1 }));
    assert_eq!(
        tracker.get(ml1).expect("ml1").status,
        MultiLegStatus::Filled
    );

    // Bust leg B's fill via OnTradeCancel -> registry leg B is New, cum=0.
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(kb),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec("E60-B-BUST"),
                exec_ref_id: exec("E60-B"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(12),
            },
            &mut buf,
        )
        .expect("trade cancel");
    let vb = reg.get_order(kb).expect("vb busted");
    assert_eq!(vb.ord_status, OrdStatus::New);
    assert_eq!(vb.cum_executed.mantissa(), 0);

    let ev_bust = tracker.on_order_update(kb, &vb).expect("update after bust");
    assert_eq!(
        ev_bust,
        vec![MultiLegEvent::RatioImbalance {
            multi_leg_id: ml1,
            min_units: 0,
            max_units: 10,
        }]
    );
    let snap = tracker.get(ml1).expect("ml1");
    assert_eq!(snap.status, MultiLegStatus::PartiallyFilled);
    assert_eq!(snap.legs[1].cum_qty_raw, 0);
    assert!(!snap.is_ratio_balanced());

    // Part 2: Price correction after MultiLegFilled updates avg_px and signed_net_notional_raw
    // without emitting duplicate MultiLegFilled.
    let kc = submit_and_ack(&mut reg, "M60-C", "SYM-A", Side::Buy, 10, 100, "V60-C", 20);
    let kd = submit_and_ack(&mut reg, "M60-D", "SYM-B", Side::Sell, 10, 105, "V60-D", 21);
    let ml2 = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: kc,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: kd,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register 2");

    fill(&mut reg, kc, "E60-C", 10, 100, 22);
    let _ = tracker
        .on_order_update_with_notional(
            kc,
            &reg.get_order(kc).expect("vc"),
            reg.order_notional(kc).expect("nc"),
        )
        .expect("uc");
    fill(&mut reg, kd, "E60-D", 10, 105, 23);
    let _ = tracker
        .on_order_update_with_notional(
            kd,
            &reg.get_order(kd).expect("vd"),
            reg.order_notional(kd).expect("nd"),
        )
        .expect("ud");
    assert_eq!(
        tracker.get(ml2).expect("ml2").status,
        MultiLegStatus::Filled
    );
    assert_eq!(
        tracker.get(ml2).expect("ml2").signed_net_notional_raw(),
        Some(50)
    );

    // Price correction on leg D from 105 to 112 (net notional changes from +50 to +120).
    let _ = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(kd),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec("E60-D-CORR"),
                exec_ref_id: exec("E60-D"),
                rev_num: None,
                new_qty: nz_qty(10),
                new_px: px(112),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(24),
            },
            &mut buf,
        )
        .expect("trade correct");
    let ev_corr = tracker
        .on_order_update_with_notional(
            kd,
            &reg.get_order(kd).expect("vd corr"),
            reg.order_notional(kd).expect("nd corr"),
        )
        .expect("ud corr");
    assert!(ev_corr.is_empty());
    let snap2 = tracker.get(ml2).expect("ml2");
    assert_eq!(snap2.status, MultiLegStatus::Filled);
    assert_eq!(snap2.legs[1].avg_px, Some(px(112)));
    assert_eq!(snap2.signed_net_notional_raw(), Some(120));
}

#[test]
fn issue_61_multileg_validates_id_prefix_at_construction() {
    let err = MultiLegTracker::with_id_prefix("x".repeat(60)).expect_err("prefix too long");
    assert_eq!(
        err,
        MultiLegError::Id(IdError::IdTooLong {
            len: 60,
            max: MAX_MULTILEG_PREFIX_LEN,
        })
    );

    let empty_err = MultiLegTracker::with_id_prefix("").expect_err("empty prefix");
    assert_eq!(
        empty_err,
        MultiLegError::Id(IdError::EmptyId { field: "id_prefix" })
    );

    let cfg_err = MultiLegTracker::with_config(MultiLegConfig {
        id_prefix: "x".repeat(MAX_MULTILEG_PREFIX_LEN + 1),
        ..Default::default()
    })
    .expect_err("config prefix too long");
    assert!(matches!(
        cfg_err,
        MultiLegError::Id(IdError::IdTooLong { .. })
    ));

    // Max-length prefix with u64::MAX counters still fits within 64-byte ClOrdId!
    // Use `u64::MAX - 1` for `next_cancel_seq` so canceling both legs allocates `u64::MAX - 1`
    // and `u64::MAX` without exhausting the counter (#163).
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x61; 16])).expect("reg");
    let mut tracker = MultiLegTracker::with_config(MultiLegConfig {
        id_prefix: "m".repeat(MAX_MULTILEG_PREFIX_LEN),
        next_id: Some(u64::MAX),
        next_cancel_seq: Some(u64::MAX - 1),
        max_cancel_retries: 3,
    })
    .expect("max-len prefix valid");
    let k0 = submit_and_ack(&mut reg, "M61-0", "SYM-A", Side::Buy, 10, 100, "V61-0", 1);
    let k1 = submit_and_ack(&mut reg, "M61-1", "SYM-B", Side::Sell, 10, 100, "V61-1", 2);
    let ml = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register");
    let acts = tracker
        .cancel_remaining_legs(ml, Timestamp(3))
        .expect("cancel fits 64 bytes");
    assert_eq!(acts.len(), 2);
}

#[test]
fn multileg_rejects_above_max_legs_and_maps_last_leg_without_wrapping() {
    use ordstate_contingent::MAX_MULTILEG_LEGS;

    let mut tracker = MultiLegTracker::new();
    let sym = inst("LEG");
    let qty1 = nz_qty(1);

    // 1. Registering 65,537 legs (above MAX_MULTILEG_LEGS = 65,535) must fail cleanly
    //    without mutating the tracker.
    let too_many: Vec<MultiLegLegSpec> = (0..65_537u32)
        .map(|i| MultiLegLegSpec {
            order_key: OrderKey::try_new(i, 1).expect("valid key"),
            instrument_id: sym,
            side: Side::Buy,
            ratio: 1,
            target_qty: qty1,
        })
        .collect();
    assert_eq!(
        tracker.register_multileg(&too_many),
        Err(MultiLegError::TooManyLegs {
            count: 65_537,
            max: MAX_MULTILEG_LEGS,
        })
    );
    assert_eq!(tracker.active_count(), 0);

    // 2. Registering exactly MAX_MULTILEG_LEGS (65,535) succeeds and updating the last leg
    //    updates ONLY leg 65,534 (never wraps onto leg 0).
    let exact_max: Vec<MultiLegLegSpec> = (0..MAX_MULTILEG_LEGS as u32)
        .map(|i| MultiLegLegSpec {
            order_key: OrderKey::try_new(i, 1).expect("valid key"),
            instrument_id: sym,
            side: Side::Buy,
            ratio: 1,
            target_qty: qty1,
        })
        .collect();
    let ml_id = tracker
        .register_multileg(&exact_max)
        .expect("max legs succeeds");
    assert_eq!(tracker.active_count(), 1);

    let last_key = exact_max[MAX_MULTILEG_LEGS - 1].order_key;
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0xE2; 16])).expect("reg");
    let sample_k = submit_and_ack(&mut reg, "ML-MAX", "LEG", Side::Buy, 1, 100, "VMAX", 1);
    fill(&mut reg, sample_k, "EMAX", 1, 100, 2);
    let filled_view = reg.get_order(sample_k).expect("view");

    let evs = tracker
        .on_order_update(last_key, &filled_view)
        .expect("update last leg");
    assert!(evs.iter().any(|e| matches!(
        e,
        MultiLegEvent::LegFillProgress { leg_id, order_key, cum_qty_raw: 1, .. }
        if *leg_id == LegId((MAX_MULTILEG_LEGS - 1) as u16) && *order_key == last_key
    )));

    let ml = tracker.get(ml_id).expect("ml");
    assert_eq!(ml.legs[0].cum_qty_raw, 0);
    assert_eq!(ml.legs[MAX_MULTILEG_LEGS - 1].cum_qty_raw, 1);
}

#[test]
fn issue_87_explicit_cancel_rejected_emits_cancel_failed_and_legged_out_terminal_agreement() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x87; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();

    // 1. Explicit on_cancel_rejected_with_event and on_cancel_rejected emit CancelFailed on exhaustion.
    let ka = submit_and_ack(&mut reg, "M87-A", "LEG-A", Side::Buy, 10, 500, "VA", 1);
    let kb = submit_and_ack(&mut reg, "M87-B", "LEG-B", Side::Sell, 10, 400, "VB", 2);
    let ml1 = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: ka,
                instrument_id: inst("LEG-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: kb,
                instrument_id: inst("LEG-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register ml1");

    let initial = tracker
        .cancel_remaining_legs(ml1, Timestamp(10))
        .expect("initial cancel");
    assert_eq!(initial.len(), 2);

    // Exhaust retries on leg A via on_cancel_rejected_with_event (default max_cancel_retries = 3).
    for round in 1..=3 {
        let (allowed, ev) = tracker.on_cancel_rejected_with_event(ka);
        assert!(allowed, "round {round} should allow retry");
        assert!(ev.is_none());
        let acts = tracker
            .cancel_remaining_legs(ml1, Timestamp(10 + round))
            .expect("retry cancel");
        assert_eq!(acts.len(), 1);
    }
    let (allowed4, ev4) = tracker.on_cancel_rejected_with_event(ka);
    assert!(!allowed4);
    assert_eq!(
        ev4,
        Some(MultiLegEvent::CancelFailed {
            multi_leg_id: ml1,
            leg_id: LegId(0),
            order_key: ka,
            attempts: 4,
        })
    );
    // Subsequent call does not re-emit CancelFailed.
    assert_eq!(tracker.on_cancel_rejected_with_event(ka), (false, None));

    // Exhaust retries on leg B via bool-returning on_cancel_rejected -> buffered in drain_pending_events.
    for round in 1..=3 {
        assert!(tracker.on_cancel_rejected(kb));
        let acts = tracker
            .cancel_remaining_legs(ml1, Timestamp(20 + round))
            .expect("retry cancel b");
        assert_eq!(acts.len(), 1);
    }
    assert!(!tracker.on_cancel_rejected(kb));
    assert_eq!(
        tracker.drain_pending_events(),
        vec![MultiLegEvent::CancelFailed {
            multi_leg_id: ml1,
            leg_id: LegId(1),
            order_key: kb,
            attempts: 4,
        }]
    );

    // 2. LeggedOut is_terminal agrees with purge_terminal when a leg is still open.
    let k0 = submit_and_ack(&mut reg, "M87-0", "L0", Side::Buy, 10, 500, "V0", 30);
    let k1 = submit_and_ack(&mut reg, "M87-1", "L1", Side::Sell, 10, 400, "V1", 31);
    let k2 = submit_and_ack(&mut reg, "M87-2", "L2", Side::Sell, 10, 100, "V2", 32);
    let ml2 = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("L0"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("L1"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
            MultiLegLegSpec {
                order_key: k2,
                instrument_id: inst("L2"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10),
            },
        ])
        .expect("register ml2");

    fill(&mut reg, k0, "EX87-0", 10, 500, 33);
    let _ = tracker
        .on_order_update(k0, &reg.get_order(k0).expect("v0"))
        .expect("u0");
    cancel_order(&mut reg, k1, cl("CXL87-1"), 34);
    let ev_lo = tracker
        .on_order_update(k1, &reg.get_order(k1).expect("v1"))
        .expect("u1");
    assert_eq!(
        ev_lo,
        vec![MultiLegEvent::LeggedOut {
            multi_leg_id: ml2,
            filled_legs: 1,
            short_legs: 1,
        }]
    );

    let snap = tracker.get(ml2).expect("ml2");
    assert_eq!(snap.status, MultiLegStatus::LeggedOut);
    assert!(!snap.status.is_terminal());
    assert!(!snap.is_terminal());
    assert_eq!(
        tracker.purge_terminal(ml2),
        Err(MultiLegError::NotTerminal(ml2))
    );

    // Once leg 2 closes, order.is_terminal() is true and purge_terminal succeeds!
    cancel_order(&mut reg, k2, cl("CXL87-2"), 36);
    let _ = tracker
        .on_order_update(k2, &reg.get_order(k2).expect("v2"))
        .expect("u2");
    assert!(tracker.get(ml2).expect("ml2").is_terminal());
    tracker.purge_terminal(ml2).expect("purge terminal");
}
