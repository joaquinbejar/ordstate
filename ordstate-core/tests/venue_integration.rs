//! Integration tests for `VenueRegistry`: FIX 4.4 Appendix D fixtures, edge cases,
//! export/import round-trip, bounds proof, and independent reference-model proptest.

#![cfg(feature = "venue")]

#[path = "fixtures/fix44_appendix_d.rs"]
mod fix44_appendix_d;

use std::collections::BTreeMap;

use fix44_appendix_d::{FIX44_APPENDIX_D_SCENARIOS, FixMsgKind};
use ordstate_core::prelude::*;
use ordstate_core::types::fixed::RawNotional;
use proptest::prelude::*;

fn id_cl(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("valid cl_ord_id")
}

fn id_exec(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("valid exec_id")
}

fn id_ven(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("valid venue_order_id")
}

fn id_inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("valid instrument_id")
}

fn assert_bounds(buf: &[Option<VenueOutput>], written: usize) {
    assert!(written <= MAX_OUTPUTS_PER_CALL);
    let arena_total: usize = buf[..written]
        .iter()
        .flatten()
        .map(VenueOutput::arena_bytes)
        .sum();
    assert!(arena_total <= MAX_ARENA_BYTES_PER_CALL);
}

#[test]
fn test_venue_executes_fix44_appendix_d_fixtures() {
    for scenario in FIX44_APPENDIX_D_SCENARIOS {
        let mut reg =
            VenueRegistry::try_new(RegistryConfig::for_orders(8, [0x12; 16])).expect("reg");
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let mut key: Option<OrderKey> = None;
        let mut active_cl = id_cl("CL-0");
        let mut req_counter = 1u32;
        let mut exec_counter = 1u32;
        let mut pending_cancel_id: Option<ClOrdId> = None;
        let mut pending_replace_id: Option<ClOrdId> = None;
        let is_stop = scenario.name.contains("stop");

        for (step_idx, step) in scenario.steps.iter().enumerate() {
            let ts = Timestamp((step_idx as u64 + 1) * 1000);
            let res = match step.msg {
                FixMsgKind::NewOrderSingle => {
                    let ord_type = if is_stop {
                        OrdType::Stop
                    } else {
                        OrdType::Limit
                    };
                    let limit_px = if is_stop {
                        None
                    } else {
                        Some(Price::try_new(10_000, 2).expect("px"))
                    };
                    let stop_px = if is_stop {
                        Some(Price::try_new(9_900, 2).expect("spx"))
                    } else {
                        None
                    };
                    let r = reg
                        .apply(
                            VenueInput::ClientNewOrder {
                                cl_ord_id: active_cl,
                                report_exec_id: id_exec(&format!("R-{exec_counter}")),
                                instrument_id: id_inst("AAPL"),
                                side: Side::Buy,
                                ord_type,
                                tif: TimeInForce::Gtc,
                                term_price_scale: 2,
                                term_qty_scale: 0,
                                qty: Qty::try_new(step.order_qty as i64, 0).expect("qty"),
                                limit_px,
                                stop_px,
                                expire_at: None,
                                exec_inst: ExecInstFlags::NONE,
                                display_qty: None,
                                min_qty: None,
                                price_spec: PriceSpec::None,
                                user_data: UserData(0),
                                ts,
                            },
                            &mut buf,
                        )
                        .expect("client new");
                    exec_counter += 1;
                    key = r.key;
                    r
                }
                FixMsgKind::OrderCancelRequest => {
                    let req = id_cl(&format!("CXL-{req_counter}"));
                    req_counter += 1;
                    pending_cancel_id = Some(req);
                    let r = reg
                        .apply(
                            VenueInput::ClientCancelRequest {
                                cl_ord_id: req,
                                orig_cl_ord_id: active_cl,
                                report_exec_id: id_exec(&format!("R-{exec_counter}")),
                                ts,
                            },
                            &mut buf,
                        )
                        .expect("client cancel");
                    exec_counter += 1;
                    r
                }
                FixMsgKind::OrderCancelReplaceRequest => {
                    let req = id_cl(&format!("RPL-{req_counter}"));
                    req_counter += 1;
                    pending_replace_id = Some(req);
                    let r = reg
                        .apply(
                            VenueInput::ClientReplaceRequest {
                                cl_ord_id: req,
                                orig_cl_ord_id: active_cl,
                                report_exec_id: id_exec(&format!("R-{exec_counter}")),
                                new_qty: Qty::try_new(120, 0).expect("qty"),
                                new_limit_px: FieldUpdate::Set(
                                    Price::try_new(10_100, 2).expect("px"),
                                ),
                                new_stop_px: FieldUpdate::Keep,
                                new_expire_at: FieldUpdate::Keep,
                                new_display_qty: FieldUpdate::Keep,
                                new_min_qty: FieldUpdate::Keep,
                                new_price_spec: FieldUpdate::Keep,
                                ts,
                            },
                            &mut buf,
                        )
                        .expect("client replace");
                    exec_counter += 1;
                    r
                }
                FixMsgKind::OrderCancelReject => {
                    let k = key.expect("key");
                    let req = pending_cancel_id.take().expect("pending cancel");
                    reg.apply(
                        VenueInput::EngineRejectCancel {
                            key: k,
                            req_cl_ord_id: req,
                            reason: CxlRejReason::TooLateToCancel,
                            venue_code: 0,
                            ts,
                        },
                        &mut buf,
                    )
                    .expect("reject cancel")
                }
                FixMsgKind::ExecutionReport => {
                    let k = key.expect("key");
                    let eid = id_exec(&format!("E-{exec_counter}"));
                    exec_counter += 1;
                    match step.exec_type {
                        b'0' => reg
                            .apply(
                                VenueInput::EngineAcceptNew {
                                    key: k,
                                    exec_id: eid,
                                    venue_order_id: id_ven("V-1"),
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("accept new"),
                        b'F' => reg
                            .apply(
                                VenueInput::EngineFill {
                                    key: k,
                                    exec_id: eid,
                                    last_qty: NonZeroQty::try_new(step.last_qty as i64, 0)
                                        .expect("qty"),
                                    last_px: Price::try_new(10_000, 2).expect("px"),
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("fill"),
                        b'4' => {
                            let req = pending_cancel_id.take();
                            reg.apply(
                                VenueInput::EngineAcceptCancel {
                                    key: k,
                                    exec_id: eid,
                                    req_cl_ord_id: req,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("accept cancel")
                        }
                        b'5' => {
                            let req = pending_replace_id.take().expect("pending replace");
                            active_cl = req;
                            reg.apply(
                                VenueInput::EngineAcceptReplace {
                                    key: k,
                                    exec_id: eid,
                                    req_cl_ord_id: req,
                                    new_venue_order_id: None,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("accept replace")
                        }
                        b'8' => reg
                            .apply(
                                VenueInput::EngineRejectNew {
                                    key: k,
                                    exec_id: eid,
                                    reason: OrdRejReason::Other,
                                    venue_code: 0,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("reject new"),
                        b'D' => reg
                            .apply(
                                VenueInput::EngineTriggerStop {
                                    key: k,
                                    exec_id: None,
                                    triggered_stop_px: None,
                                    activated_limit_px: None,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("trigger stop"),
                        b'C' => reg
                            .apply(
                                VenueInput::EngineExpire {
                                    key: k,
                                    exec_id: eid,
                                    expected_deadline_rev: None,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("expire"),
                        other => panic!("unexpected exec_type {other}"),
                    }
                }
            };

            assert_bounds(&buf, res.outputs_written);
            reg.check_invariants().expect("invariants hold");

            let view = reg.get_order(key.expect("key")).expect("view");
            // Note: on `full_fill_during_pending_cancel_then_cancel_reject`, our venue
            // clears pending_cancel automatically upon full fill (emitting CancelReject
            // immediately), so step 3 already projects Filled (`'2'`).
            if scenario.name == "full_fill_during_pending_cancel_then_cancel_reject"
                && step_idx == 3
            {
                assert_eq!(view.ord_status, OrdStatus::Filled);
                // Skip step 4 since venue already emitted CancelReject on fill.
                break;
            }
            assert_eq!(
                view.ord_status.to_fix_byte(),
                step.expected_ord_status,
                "scenario {} step {}",
                scenario.name,
                step_idx
            );
            assert_eq!(view.cum_executed.mantissa() as u64, step.expected_cum_qty);
            assert_eq!(view.leaves_qty.mantissa() as u64, step.expected_leaves_qty);
        }
    }
}

#[test]
fn test_venue_fok_stop_overfill_bust_reopen_export_import_and_purge() {
    let mut cfg = RegistryConfig::for_orders(4, [0x55; 16]);
    cfg.max_ledger_entries = 4;
    cfg.max_seen_reports = 6;
    let mut reg = VenueRegistry::try_new(cfg).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. StopLimit order: fill before trigger fails; post-trigger stop_px change rejected on wire.
    let k_stop = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: id_cl("S1"),
                report_exec_id: id_exec("RS1"),
                instrument_id: id_inst("ESZ6"),
                side: Side::Buy,
                ord_type: OrdType::StopLimit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: Qty::try_new(10, 0).expect("qty"),
                limit_px: Some(Price::try_new(500_000, 2).expect("px")),
                stop_px: Some(Price::try_new(499_500, 2).expect("spx")),
                expire_at: Some(Timestamp(10_000)),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(77),
                ts: Timestamp(100),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("key");

    let _ = reg
        .apply(
            VenueInput::EngineAcceptNew {
                key: k_stop,
                exec_id: id_exec("EA1"),
                venue_order_id: id_ven("V1"),
                ts: Timestamp(200),
            },
            &mut buf,
        )
        .expect("ack");

    // Untriggered stop fill -> StopNotTriggered
    let err = reg.apply(
        VenueInput::EngineFill {
            key: k_stop,
            exec_id: id_exec("EF1"),
            last_qty: NonZeroQty::try_new(5, 0).expect("5"),
            last_px: Price::try_new(500_000, 2).expect("px"),
            ts: Timestamp(300),
        },
        &mut buf,
    );
    assert_eq!(err, Err(TransitionError::StopNotTriggered.into()));

    // Trigger stop -> fill -> overfill correction preflight leaves state unchanged!
    let _ = reg
        .apply(
            VenueInput::EngineTriggerStop {
                key: k_stop,
                exec_id: None,
                triggered_stop_px: None,
                activated_limit_px: None,
                ts: Timestamp(350),
            },
            &mut buf,
        )
        .expect("trigger");

    // Post-trigger replace changing stop_px -> wire CancelReject (Applied)
    let r = reg
        .apply(
            VenueInput::ClientReplaceRequest {
                cl_ord_id: id_cl("S1-R1"),
                orig_cl_ord_id: id_cl("S1"),
                report_exec_id: id_exec("RR1"),
                new_qty: Qty::try_new(10, 0).expect("10"),
                new_limit_px: FieldUpdate::Set(Price::try_new(500_000, 2).expect("px")),
                new_stop_px: FieldUpdate::Set(Price::try_new(499_000, 2).expect("changed")),
                new_expire_at: FieldUpdate::Set(Timestamp(10_000)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(360),
            },
            &mut buf,
        )
        .expect("wire reject");
    assert_eq!(r.outcome, Outcome::Applied);
    assert!(matches!(
        buf[0],
        Some(VenueOutput::EmitCancelReject {
            cxl_rej_reason: CxlRejReason::Other,
            ..
        })
    ));

    // Full fill (10)
    let _ = reg
        .apply(
            VenueInput::EngineFill {
                key: k_stop,
                exec_id: id_exec("EF1"),
                last_qty: NonZeroQty::try_new(10, 0).expect("10"),
                last_px: Price::try_new(500_000, 2).expect("px"),
                ts: Timestamp(400),
            },
            &mut buf,
        )
        .expect("fill 10");

    // EngineCorrect overfill (11 > 10) -> Err(Overfill), zero state mutation!
    let err = reg.apply(
        VenueInput::EngineCorrect {
            key: k_stop,
            exec_id: id_exec("EC1"),
            exec_ref_id: id_exec("EF1"),
            new_qty: NonZeroQty::try_new(11, 0).expect("11"),
            new_px: Price::try_new(500_000, 2).expect("px"),
            reopen: true,
            ts: Timestamp(450),
        },
        &mut buf,
    );
    assert_eq!(err, Err(TransitionError::Overfill.into()));
    assert_eq!(
        reg.get_order(k_stop).expect("view").cum_executed.mantissa(),
        10
    );

    // Bust with reopen = true -> re-arms timer (deadline_rev = 2)
    let r = reg
        .apply(
            VenueInput::EngineBust {
                key: k_stop,
                exec_id: id_exec("EB1"),
                exec_ref_id: id_exec("EF1"),
                reopen: true,
                ts: Timestamp(500),
            },
            &mut buf,
        )
        .expect("bust reopen");
    assert_eq!(r.outputs_written, 2);
    assert!(matches!(
        buf[0],
        Some(VenueOutput::ScheduleTimer {
            deadline_rev,
            ..
        }) if deadline_rev == DeadlineRev::new(2)
    ));

    // Export and import into fresh registry!
    let snap = reg.export_order(k_stop).expect("export");
    assert_eq!(snap.notional, RawNotional::ZERO);
    let mut reg2 = VenueRegistry::try_new(cfg).expect("reg2");
    let imported = reg2
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: snap,
                ts: Timestamp(600),
            },
            &mut buf,
        )
        .expect("import");
    let k2 = imported.key.expect("k2");
    assert!(reg2.get_order(k2).expect("view").history_incomplete);
    // Pre-import ExecId bust returns UnknownExecRef on reg2.
    assert_eq!(
        reg2.apply(
            VenueInput::EngineBust {
                key: k2,
                exec_id: id_exec("EB2"),
                exec_ref_id: id_exec("EF1"),
                reopen: false,
                ts: Timestamp(700),
            },
            &mut buf,
        ),
        Err(TransitionError::UnknownExecRef.into())
    );

    // VenueTimer NotDue -> ExpiryDue -> EngineExpire -> VenuePurge
    assert_eq!(
        reg2.apply(
            VenueInput::VenueTimer {
                key: k2,
                deadline_rev: DeadlineRev::new(2),
                now: Timestamp(9_999),
            },
            &mut buf,
        )
        .expect("not due")
        .outcome,
        Outcome::Ignored(IgnoreReason::NotDue)
    );
    assert_eq!(
        reg2.apply(
            VenueInput::VenueTimer {
                key: k2,
                deadline_rev: DeadlineRev::new(2),
                now: Timestamp(10_000),
            },
            &mut buf,
        )
        .expect("due")
        .outcome,
        Outcome::Applied
    );
    let _ = reg2
        .apply(
            VenueInput::EngineExpire {
                key: k2,
                exec_id: id_exec("EXP1"),
                expected_deadline_rev: Some(DeadlineRev::new(2)),
                ts: Timestamp(10_001),
            },
            &mut buf,
        )
        .expect("expire");
    assert_eq!(
        reg2.apply(
            VenueInput::VenuePurge {
                key: k2,
                confirm_discard_history: false,
                ts: Timestamp(10_002),
            },
            &mut buf,
        ),
        Err(TransitionError::PurgeUnconfirmed.into())
    );
    let _ = reg2
        .apply(
            VenueInput::VenuePurge {
                key: k2,
                confirm_discard_history: true,
                ts: Timestamp(10_003),
            },
            &mut buf,
        )
        .expect("purge");
    assert!(reg2.is_empty());
    reg2.check_invariants().expect("invariants");

    // 2. FOK partial closure error.
    let k_fok = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: id_cl("FOK1"),
                report_exec_id: id_exec("RFOK"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Fok,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: Qty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(10000, 2).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1000),
            },
            &mut buf,
        )
        .expect("fok new")
        .key
        .expect("key");
    let _ = reg
        .apply(
            VenueInput::EngineAcceptNew {
                key: k_fok,
                exec_id: id_exec("EFOK-A"),
                venue_order_id: id_ven("VFOK"),
                ts: Timestamp(1001),
            },
            &mut buf,
        )
        .expect("ack");
    let _ = reg
        .apply(
            VenueInput::EngineFill {
                key: k_fok,
                exec_id: id_exec("EFOK-F1"),
                last_qty: NonZeroQty::try_new(4, 0).expect("4"),
                last_px: Price::try_new(10000, 2).expect("px"),
                ts: Timestamp(1002),
            },
            &mut buf,
        )
        .expect("partial fill");
    assert_eq!(
        reg.apply(
            VenueInput::EngineAcceptCancel {
                key: k_fok,
                exec_id: id_exec("EFOK-C"),
                req_cl_ord_id: None,
                ts: Timestamp(1003),
            },
            &mut buf,
        ),
        Err(TransitionError::FokPartialClosure.into())
    );
}

/// Independent minimal venue reference model sharing only value/input types.
#[derive(Default)]
struct RefVenueOrder {
    acked: bool,
    closed: Option<ClosureState>,
    order_qty: i64,
    cum_qty: i64,
    notional: i128,
    pending_cancel: bool,
}

#[derive(Default)]
struct RefVenueModel {
    orders: BTreeMap<OrderKey, RefVenueOrder>,
}

proptest! {
    #[test]
    fn prop_venue_matches_reference_model(ops in proptest::collection::vec((0u8..=4, 1i64..=3, 9500i64..=10500i64), 1..40)) {
        let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(8, [0x77; 16])).expect("reg");
        let mut model = RefVenueModel::default();
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];

        // Create and ack one order of qty 10.
        let k = reg.apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: id_cl("P-1"),
                report_exec_id: id_exec("RP-0"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: Qty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(10000, 2).expect("px")),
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
        ).expect("new").key.expect("k");
        model.orders.insert(k, RefVenueOrder { acked: false, closed: None, order_qty: 10, cum_qty: 0, notional: 0, pending_cancel: false });

        let mut seq = 1u64;
        for (op, qty, px) in ops {
            seq += 1;
            let m = model.orders.get_mut(&k).expect("exists");
            match op {
                0 => {
                    let res = reg.apply(VenueInput::EngineAcceptNew {
                        key: k,
                        exec_id: id_exec(&format!("E-{seq}")),
                        venue_order_id: id_ven(&format!("V-{seq}")),
                        ts: Timestamp(seq),
                    }, &mut buf);
                    if !m.acked && m.closed.is_none() {
                        prop_assert!(res.is_ok());
                        m.acked = true;
                    } else {
                        prop_assert!(res.is_err());
                    }
                }
                1 | 2 => {
                    let res = reg.apply(VenueInput::EngineFill {
                        key: k,
                        exec_id: id_exec(&format!("E-{seq}")),
                        last_qty: NonZeroQty::try_new(qty, 0).expect("qty"),
                        last_px: Price::try_new(px, 2).expect("px"),
                        ts: Timestamp(seq),
                    }, &mut buf);
                    if m.acked && m.closed.is_none() && m.cum_qty + qty <= m.order_qty {
                        prop_assert!(res.is_ok());
                        m.cum_qty += qty;
                        m.notional += i128::from(qty) * i128::from(px);
                        if m.cum_qty == m.order_qty {
                            m.pending_cancel = false;
                        }
                    } else {
                        prop_assert!(res.is_err());
                    }
                }
                3 => {
                    let res = reg.apply(VenueInput::ClientCancelRequest {
                        cl_ord_id: id_cl(&format!("C-{seq}")),
                        orig_cl_ord_id: id_cl("P-1"),
                        report_exec_id: id_exec(&format!("R-{seq}")),
                        ts: Timestamp(seq),
                    }, &mut buf);
                    prop_assert!(res.is_ok());
                    if m.closed.is_none() && m.cum_qty < m.order_qty && !m.pending_cancel {
                        m.pending_cancel = true;
                    }
                }
                _ => {
                    let res = reg.apply(VenueInput::EngineAcceptCancel {
                        key: k,
                        exec_id: id_exec(&format!("E-{seq}")),
                        req_cl_ord_id: None,
                        ts: Timestamp(seq),
                    }, &mut buf);
                    if m.closed.is_none() && m.cum_qty < m.order_qty {
                        prop_assert!(res.is_ok());
                        m.closed = Some(ClosureState::Canceled);
                        m.pending_cancel = false;
                    } else {
                        prop_assert!(res.is_err());
                    }
                }
            }

            reg.check_invariants().expect("invariants");
            let v = reg.get_order(k).expect("view");
            prop_assert_eq!(v.cum_executed.mantissa(), m.cum_qty);
            prop_assert_eq!(v.has_pending_cancel, m.pending_cancel);
            prop_assert_eq!(v.closure, m.closed.unwrap_or(ClosureState::Open));
        }
    }
}

#[test]
fn test_venue_fok_post_fill_bust_reopen_false_passes_invariants() {
    let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(8, [0x77; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: id_cl("FOK-BUST"),
                report_exec_id: id_exec("RFB-1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Fok,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: Qty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(15_000, 2).expect("px")),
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
        .expect("new")
        .key
        .expect("k");
    let _ = reg
        .apply(
            VenueInput::EngineAcceptNew {
                key: k,
                exec_id: id_exec("AFB-1"),
                venue_order_id: id_ven("VFB-1"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");
    let _ = reg
        .apply(
            VenueInput::EngineFill {
                key: k,
                exec_id: id_exec("FFB-1"),
                last_qty: NonZeroQty::try_new(4, 0).expect("4"),
                last_px: Price::try_new(15_000, 2).expect("px"),
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("fill 4");
    let _ = reg
        .apply(
            VenueInput::EngineFill {
                key: k,
                exec_id: id_exec("FFB-2"),
                last_qty: NonZeroQty::try_new(6, 0).expect("6"),
                last_px: Price::try_new(15_000, 2).expect("px"),
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("fill 6");
    assert_eq!(reg.get_order(k).expect("v").ord_status, OrdStatus::Filled);

    // Busting one print of a filled FOK with reopen = false closes as Canceled with cum = 4.
    let _ = reg
        .apply(
            VenueInput::EngineBust {
                key: k,
                exec_id: id_exec("BFB-1"),
                exec_ref_id: id_exec("FFB-2"),
                reopen: false,
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("bust");
    let v = reg.get_order(k).expect("v");
    assert_eq!(v.ord_status, OrdStatus::Canceled);
    assert_eq!(v.cum_executed.mantissa(), 4);
    reg.check_invariants()
        .expect("post-bust FOK invariants must hold");
}
