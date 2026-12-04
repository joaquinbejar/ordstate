//! Multi-order property-based tests driving `VenueRegistry` and `ClientRegistry`
//! against independent `BTreeMap` reference models (`RefVenueModel`, `RefClientModel`).

#![cfg(all(feature = "venue", feature = "client"))]

#[path = "common/ref_client.rs"]
mod ref_client;
#[path = "common/ref_venue.rs"]
mod ref_venue;

use ordstate_core::prelude::*;
use proptest::prelude::*;
use ref_client::RefClientModel;
use ref_venue::RefVenueModel;

fn cid(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("cl")
}
fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("vid")
}
fn eid(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("eid")
}
fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("inst")
}
fn q(n: i64) -> Qty {
    Qty::try_new(n, 0).expect("qty")
}
fn nzq(n: i64) -> NonZeroQty {
    NonZeroQty::try_new(n, 0).expect("nzq")
}
fn px(n: i64) -> Price {
    Price::try_new(n, 2).expect("px")
}

#[derive(Debug, Clone)]
enum VenueOp {
    New {
        slot: u8,
        qty: i64,
        stop: bool,
    },
    AcceptNew {
        slot: u8,
    },
    RejectNew {
        slot: u8,
    },
    TriggerStop {
        slot: u8,
    },
    CancelReq {
        slot: u8,
    },
    AcceptCancel {
        slot: u8,
        unsolicited: bool,
    },
    RejectCancel {
        slot: u8,
    },
    ReplaceReq {
        slot: u8,
        new_qty: i64,
    },
    AcceptReplace {
        slot: u8,
    },
    RejectReplace {
        slot: u8,
    },
    Fill {
        slot: u8,
        qty: i64,
    },
    Bust {
        slot: u8,
        reopen: bool,
    },
    Correct {
        slot: u8,
        new_qty: i64,
        reopen: bool,
    },
    Expire {
        slot: u8,
    },
    Purge {
        slot: u8,
    },
}

fn arb_venue_op() -> impl Strategy<Value = VenueOp> {
    prop_oneof![
        (0u8..4, 2i64..=10, any::<bool>()).prop_map(|(slot, qty, stop)| VenueOp::New {
            slot,
            qty,
            stop
        }),
        (0u8..4).prop_map(|slot| VenueOp::AcceptNew { slot }),
        (0u8..4).prop_map(|slot| VenueOp::RejectNew { slot }),
        (0u8..4).prop_map(|slot| VenueOp::TriggerStop { slot }),
        (0u8..4).prop_map(|slot| VenueOp::CancelReq { slot }),
        (0u8..4, any::<bool>())
            .prop_map(|(slot, unsolicited)| VenueOp::AcceptCancel { slot, unsolicited }),
        (0u8..4).prop_map(|slot| VenueOp::RejectCancel { slot }),
        (0u8..4, 1i64..=12).prop_map(|(slot, new_qty)| VenueOp::ReplaceReq { slot, new_qty }),
        (0u8..4).prop_map(|slot| VenueOp::AcceptReplace { slot }),
        (0u8..4).prop_map(|slot| VenueOp::RejectReplace { slot }),
        (0u8..4, 1i64..=5).prop_map(|(slot, qty)| VenueOp::Fill { slot, qty }),
        (0u8..4, any::<bool>()).prop_map(|(slot, reopen)| VenueOp::Bust { slot, reopen }),
        (0u8..4, 1i64..=4, any::<bool>()).prop_map(|(slot, new_qty, reopen)| VenueOp::Correct {
            slot,
            new_qty,
            reopen
        }),
        (0u8..4).prop_map(|slot| VenueOp::Expire { slot }),
        (0u8..4).prop_map(|slot| VenueOp::Purge { slot }),
    ]
}

#[derive(Debug, Clone)]
enum ClientOp {
    SendNew { slot: u8, qty: i64 },
    SendCancel { slot: u8 },
    SendReplace { slot: u8, new_qty: i64 },
    SendFailed { slot: u8 },
    OnAckNew { slot: u8 },
    OnRejectNew { slot: u8 },
    OnExecution { slot: u8, qty: i64, dup_last: bool },
    OnCanceled { slot: u8 },
    OnExpired { slot: u8 },
    OnReplaced { slot: u8, new_qty: i64 },
    OnCancelReject { slot: u8 },
    OnTradeCancel { slot: u8 },
    OnTradeCorrect { slot: u8, new_qty: i64 },
    OnAuthSnapshot { slot: u8, cum: i64, canceled: bool },
    Purge { slot: u8 },
}

fn arb_client_op() -> impl Strategy<Value = ClientOp> {
    prop_oneof![
        (0u8..4, 2i64..=10).prop_map(|(slot, qty)| ClientOp::SendNew { slot, qty }),
        (0u8..4).prop_map(|slot| ClientOp::SendCancel { slot }),
        (0u8..4, 2i64..=12).prop_map(|(slot, new_qty)| ClientOp::SendReplace { slot, new_qty }),
        (0u8..4).prop_map(|slot| ClientOp::SendFailed { slot }),
        (0u8..4).prop_map(|slot| ClientOp::OnAckNew { slot }),
        (0u8..4).prop_map(|slot| ClientOp::OnRejectNew { slot }),
        (0u8..4, 1i64..=5, any::<bool>()).prop_map(|(slot, qty, dup_last)| {
            ClientOp::OnExecution {
                slot,
                qty,
                dup_last,
            }
        }),
        (0u8..4).prop_map(|slot| ClientOp::OnCanceled { slot }),
        (0u8..4).prop_map(|slot| ClientOp::OnExpired { slot }),
        (0u8..4, 2i64..=12).prop_map(|(slot, new_qty)| ClientOp::OnReplaced { slot, new_qty }),
        (0u8..4).prop_map(|slot| ClientOp::OnCancelReject { slot }),
        (0u8..4).prop_map(|slot| ClientOp::OnTradeCancel { slot }),
        (0u8..4, 1i64..=4).prop_map(|(slot, new_qty)| ClientOp::OnTradeCorrect { slot, new_qty }),
        (0u8..4, 0i64..=10, any::<bool>()).prop_map(|(slot, cum, canceled)| {
            ClientOp::OnAuthSnapshot {
                slot,
                cum,
                canceled,
            }
        }),
        (0u8..4).prop_map(|slot| ClientOp::Purge { slot }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn prop_venue_matches_independent_reference_model(ops in prop::collection::vec(arb_venue_op(), 1..40)) {
        let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(8, [0x77; 16])).expect("reg");
        let mut model = RefVenueModel::default();
        let mut slot_keys: [Option<OrderKey>; 4] = [None; 4];
        let mut seq = 1u64;

        for op in ops {
            seq += 1;
            let ts = Timestamp(seq * 100);
            match op {
                VenueOp::New { slot, qty, stop } => {
                    let s = usize::from(slot);
                    if slot_keys[s].is_some() {
                        continue;
                    }
                    let cl = cid(&format!("VC-{seq}"));
                    let input = VenueInput::ClientNewOrder {
                        cl_ord_id: cl,
                        report_exec_id: eid(&format!("VR-{seq}")),
                        instrument_id: inst("AAPL"),
                        side: Side::Buy,
                        ord_type: if stop { OrdType::StopLimit } else { OrdType::Limit },
                        tif: TimeInForce::Day,
                        term_price_scale: 2,
                        term_qty_scale: 0,
                        qty: q(qty),
                        limit_px: Some(px(10000)),
                        stop_px: if stop { Some(px(9900)) } else { None },
                        expire_at: Some(Timestamp(1_000_000)),
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        user_data: UserData(seq),
                        ts,
                    };
                    model.apply_step(&input, &mut reg);
                    slot_keys[s] = reg.resolve_cl_ord_id(&cl);
                }
                VenueOp::AcceptNew { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)] {
                        model.apply_step(
                            &VenueInput::EngineAcceptNew {
                                key,
                                exec_id: eid(&format!("VE-{seq}")),
                                venue_order_id: vid(&format!("VV-{seq}")),
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::RejectNew { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)] {
                        model.apply_step(
                            &VenueInput::EngineRejectNew {
                                key,
                                exec_id: eid(&format!("VE-{seq}")),
                                reason: OrdRejReason::Other,
                                venue_code: 1,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::TriggerStop { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)] {
                        model.apply_step(&VenueInput::EngineTriggerStop { key, exec_id: None, triggered_stop_px: None, activated_limit_px: None, ts }, &mut reg);
                    }
                }
                VenueOp::CancelReq { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        let orig = o.active_cl;
                        model.apply_step(
                            &VenueInput::ClientCancelRequest {
                                cl_ord_id: cid(&format!("VCX-{seq}")),
                                orig_cl_ord_id: orig,
                                report_exec_id: eid(&format!("VR-{seq}")),
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::AcceptCancel { slot, unsolicited } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        let req = if unsolicited { None } else { o.pending_cancel };
                        model.apply_step(
                            &VenueInput::EngineAcceptCancel {
                                key,
                                exec_id: eid(&format!("VE-{seq}")),
                                req_cl_ord_id: req,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::RejectCancel { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                        && let Some(req) = o.pending_cancel
                    {
                        model.apply_step(
                            &VenueInput::EngineRejectCancel {
                                key,
                                req_cl_ord_id: req,
                                reason: CxlRejReason::TooLateToCancel,
                                venue_code: 1,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::ReplaceReq { slot, new_qty } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        let orig = o.active_cl;
                        let spx = o.stop_px.map(px);
                        model.apply_step(
                            &VenueInput::ClientReplaceRequest {
                                cl_ord_id: cid(&format!("VRP-{seq}")),
                                orig_cl_ord_id: orig,
                                report_exec_id: eid(&format!("VR-{seq}")),
                                new_qty: q(new_qty),
                                new_limit_px: FieldUpdate::Set(px(10100)),
                                new_stop_px: FieldUpdate::from_option(spx),
                                new_expire_at: FieldUpdate::Set(Timestamp(1_000_000)),
                                new_display_qty: FieldUpdate::Keep,
                                new_min_qty: FieldUpdate::Keep,
                                new_price_spec: FieldUpdate::Keep,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::AcceptReplace { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                        && let Some((req, _, _, _, _)) = o.pending_replace
                    {
                        model.apply_step(
                            &VenueInput::EngineAcceptReplace {
                                key,
                                exec_id: eid(&format!("VE-{seq}")),
                                req_cl_ord_id: req,
                                new_venue_order_id: Some(vid(&format!("VV-{seq}"))),
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::RejectReplace { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                        && let Some((req, _, _, _, _)) = o.pending_replace
                    {
                        model.apply_step(
                            &VenueInput::EngineRejectReplace {
                                key,
                                req_cl_ord_id: req,
                                reason: CxlRejReason::TooLateToCancel,
                                venue_code: 2,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::Fill { slot, qty } => {
                    if let Some(key) = slot_keys[usize::from(slot)] {
                        model.apply_step(
                            &VenueInput::EngineFill {
                                key,
                                exec_id: eid(&format!("VE-{seq}")),
                                last_qty: nzq(qty),
                                last_px: px(10000),
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::Bust { slot, reopen } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                        && let Some(&target_eid) = o.active_execs.keys().next()
                    {
                        model.apply_step(
                            &VenueInput::EngineBust {
                                key,
                                exec_id: eid(&format!("VE-{seq}")),
                                exec_ref_id: target_eid,
                                reopen,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::Correct {
                    slot,
                    new_qty,
                    reopen,
                } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                        && let Some(&target_eid) = o.active_execs.keys().next()
                    {
                        model.apply_step(
                            &VenueInput::EngineCorrect {
                                key,
                                exec_id: eid(&format!("VE-{seq}")),
                                exec_ref_id: target_eid,
                                new_qty: nzq(new_qty),
                                new_px: px(10050),
                                reopen,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::Expire { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)] {
                        model.apply_step(
                            &VenueInput::EngineExpire {
                                key,
                                exec_id: eid(&format!("VE-{seq}")),
                                expected_deadline_rev: None,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                VenueOp::Purge { slot } => {
                    let s = usize::from(slot);
                    if let Some(key) = slot_keys[s] {
                        model.apply_step(
                            &VenueInput::VenuePurge {
                                key,
                                confirm_discard_history: true,
                                ts,
                            },
                            &mut reg,
                        );
                        if !model.orders.contains_key(&key) {
                            slot_keys[s] = None;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn prop_client_matches_independent_reference_model(ops in prop::collection::vec(arb_client_op(), 1..40)) {
        let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x88; 16])).expect("reg");
        let mut model = RefClientModel::default();
        let mut slot_keys: [Option<OrderKey>; 4] = [None; 4];
        let mut seq = 1u64;

        for op in ops {
            seq += 1;
            let ts = Timestamp(seq * 100);
            let ob = Some(ObsBoundary::try_new(1, seq).expect("ob"));
            match op {
                ClientOp::SendNew { slot, qty } => {
                    let s = usize::from(slot);
                    if slot_keys[s].is_some() {
                        continue;
                    }
                    let cl = cid(&format!("CC-{seq}"));
                    model.apply_step(
                        &ClientInput::SendNew {
                            cl_ord_id: cl,
                            instrument_id: inst("AAPL"),
                            side: Side::Buy,
                            ord_type: OrdType::Limit,
                            tif: TimeInForce::Day,
                            term_price_scale: 2,
                            term_qty_scale: 0,
                            qty: nzq(qty),
                            limit_px: Some(px(10000)),
                            stop_px: None,
                            expire_at: Some(Timestamp(1_000_000)),
                            exec_inst: ExecInstFlags::NONE,
                            display_qty: None,
                            min_qty: None,
                            price_spec: PriceSpec::None,
                            user_data: UserData(seq),
                            ts,
                        },
                        &mut reg,
                    );
                    slot_keys[s] = reg.resolve_cl_ord_id(&cl);
                }
                ClientOp::SendCancel { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)] {
                        model.apply_step(
                            &ClientInput::SendCancel {
                                req_cl_ord_id: cid(&format!("CCX-{seq}")),
                                target: OrderRef::Key(key),
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::SendReplace { slot, new_qty } => {
                    if let Some(key) = slot_keys[usize::from(slot)] {
                        model.apply_step(
                            &ClientInput::SendReplace {
                                req_cl_ord_id: cid(&format!("CRP-{seq}")),
                                target: OrderRef::Key(key),
                                new_qty: nzq(new_qty),
                                new_limit_px: FieldUpdate::Set(px(10100)),
                                new_stop_px: FieldUpdate::Keep,
                                new_expire_at: FieldUpdate::Set(Timestamp(1_000_000)),
                                new_display_qty: FieldUpdate::Keep,
                                new_min_qty: FieldUpdate::Keep,
                                new_price_spec: FieldUpdate::Keep,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::SendFailed { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        let req = o
                            .pending_cancel
                            .or_else(|| o.pending_replace.map(|(c, _)| c))
                            .unwrap_or(o.active_cl);
                        model.apply_step(
                            &ClientInput::SendFailed {
                                req_cl_ord_id: req,
                                reason: LocalRejectReason::TransportDisconnected,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::OnAckNew { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        let cl = o.active_cl;
                        model.apply_step(
                            &ClientInput::OnAckNew {
                                target: OrderRef::Key(key),
                                cl_ord_id: Some(cl),
                                venue_order_id: Some(vid(&format!("CV-{seq}"))),
                                obs_boundary: ob,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::OnRejectNew { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        let cl = o.active_cl;
                        model.apply_step(
                            &ClientInput::OnRejectNew {
                                target: OrderRef::Key(key),
                                cl_ord_id: Some(cl),
                                venue_order_id: None,
                                obs_boundary: ob,
                                reason: OrdRejReason::Other,
                                venue_code: 1,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::OnExecution {
                    slot,
                    qty,
                    dup_last,
                } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        // Avoid applying post-snapshot executions without freshness_proven in this model check.
                        if o.history_incomplete {
                            continue;
                        }
                        let exec_id = if dup_last {
                            o.active_execs
                                .keys()
                                .next()
                                .copied()
                                .unwrap_or_else(|| eid(&format!("CE-{seq}")))
                        } else {
                            eid(&format!("CE-{seq}"))
                        };
                        let next_cum = o.cum_accounted() + if dup_last && o.seen_execs.contains(&exec_id) { 0 } else { qty };
                        model.apply_step(
                            &ClientInput::OnExecution {
                                target: OrderRef::Key(key),
                                cl_ord_id: Some(o.active_cl),
                                venue_order_id: o.active_vid,
                                obs_boundary: ob,
                                exec_id,
                                last_qty: nzq(qty),
                                last_px: px(10000),
                                reported_cum: Some(q(next_cum)),
                                reported_leaves: None,
                                reported_avg_px: None,
                                reported_status: None,
                                alias_segment: None,
                                freshness_proven: false,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::OnCanceled { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        model.apply_step(
                            &ClientInput::OnCanceled {
                                target: OrderRef::Key(key),
                                cl_ord_id: Some(o.active_cl),
                                venue_order_id: o.active_vid,
                                obs_boundary: ob,
                                reported_cum: None,
                                reported_leaves: Some(q(0)),
                                reported_avg_px: None,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::OnExpired { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        model.apply_step(
                            &ClientInput::OnExpired {
                                target: OrderRef::Key(key),
                                cl_ord_id: Some(o.active_cl),
                                venue_order_id: o.active_vid,
                                obs_boundary: ob,
                                reported_cum: None,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::OnReplaced { slot, new_qty } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                        && let Some((req, _)) = o.pending_replace
                    {
                        model.apply_step(
                            &ClientInput::OnReplaced {
                                target: OrderRef::Key(key),
                                cl_ord_id: Some(req),
                                venue_order_id: o.active_vid,
                                obs_boundary: ob,
                                req_cl_ord_id: Some(req),
                                unsolicited: false,
                                new_venue_order_id: Some(vid(&format!("CV-{seq}"))),
                                new_qty: nzq(new_qty),
                                new_limit_px: FieldUpdate::Set(px(10100)),
                                new_stop_px: FieldUpdate::Keep,
                                new_expire_at: FieldUpdate::Set(Timestamp(1_000_000)),
                                new_display_qty: FieldUpdate::Keep,
                                new_min_qty: FieldUpdate::Keep,
                                new_price_spec: FieldUpdate::Keep,
                                resets_cum_baseline: false,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::OnCancelReject { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        if let Some(req) = o.pending_cancel {
                            model.apply_step(
                                &ClientInput::OnCancelReject {
                                    target: OrderRef::Key(key),
                                    cl_ord_id: Some(o.active_cl),
                                    venue_order_id: o.active_vid,
                                    obs_boundary: ob,
                                    req_cl_ord_id: req,
                                    response_to: CxlRejResponseTo::Cancel,
                                    reason: CxlRejReason::TooLateToCancel,
                                    reported_status: None,
                                    venue_code: 1,
                                    ts,
                                },
                                &mut reg,
                            );
                        } else if let Some((req, _)) = o.pending_replace {
                            model.apply_step(
                                &ClientInput::OnCancelReject {
                                    target: OrderRef::Key(key),
                                    cl_ord_id: Some(o.active_cl),
                                    venue_order_id: o.active_vid,
                                    obs_boundary: ob,
                                    req_cl_ord_id: req,
                                    response_to: CxlRejResponseTo::CancelReplace,
                                    reason: CxlRejReason::TooLateToCancel,
                                    reported_status: None,
                                    venue_code: 1,
                                    ts,
                                },
                                &mut reg,
                            );
                        }
                    }
                }
                ClientOp::OnTradeCancel { slot } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                        && !o.history_incomplete
                        && let Some(&target_eid) = o.active_execs.keys().next()
                    {
                        model.apply_step(
                            &ClientInput::OnTradeCancel {
                                target: OrderRef::Key(key),
                                cl_ord_id: Some(o.active_cl),
                                venue_order_id: o.active_vid,
                                obs_boundary: ob,
                                exec_id: eid(&format!("CEB-{seq}")),
                                exec_ref_id: target_eid,
                                rev_num: None,
                                reported_cum: None,
                                reported_leaves: None,
                                reported_status: None,
                                freshness_proven: false,
                                predecessor_proven: false,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::OnTradeCorrect { slot, new_qty } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                        && !o.history_incomplete
                        && let Some(&target_eid) = o.active_execs.keys().next()
                    {
                        model.apply_step(
                            &ClientInput::OnTradeCorrect {
                                target: OrderRef::Key(key),
                                cl_ord_id: Some(o.active_cl),
                                venue_order_id: o.active_vid,
                                obs_boundary: ob,
                                exec_id: eid(&format!("CEC-{seq}")),
                                exec_ref_id: target_eid,
                                rev_num: None,
                                new_qty: nzq(new_qty),
                                new_px: px(10050),
                                reported_cum: None,
                                reported_leaves: None,
                                reported_status: None,
                                freshness_proven: false,
                                predecessor_proven: false,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::OnAuthSnapshot {
                    slot,
                    cum,
                    canceled,
                } => {
                    if let Some(key) = slot_keys[usize::from(slot)]
                        && let Some(o) = model.orders.get(&key)
                    {
                        // Authoritative snapshot cannot roll back an already closed VenueFact order.
                        if o.closure != ClosureState::Open {
                            continue;
                        }
                        let snap_cum = cum.min(o.order_qty);
                        let closure = if canceled {
                            ClosureState::Canceled
                        } else {
                            ClosureState::Open
                        };
                        model.apply_step(
                            &ClientInput::OnOrderSnapshot {
                                target: OrderRef::Key(key),
                                cl_ord_id: Some(o.active_cl),
                                venue_order_id: o.active_vid,
                                snapshot: OrderSnapshot {
                                    side: Side::Buy,
                                    ord_type: OrdType::Limit,
                                    tif: TimeInForce::Day,
                                    ack: AckState::Acknowledged,
                                    closure,
                                    reported_status: None,
                                    order_qty: nzq(o.order_qty),
                                    limit_px: Some(px(10000)),
                                    stop_px: None,
                                    expire_at: Some(Timestamp(1_000_000)),
                                    is_triggered: false,
                                    exec_inst: ExecInstFlags::NONE,
                                    display_qty: None,
                                    min_qty: None,
                                    price_spec: PriceSpec::None,
                                    cum_qty: q(snap_cum),
                                    leaves_qty: None,
                                    avg_px: None,
                                    obs_boundary: ob,
                                },
                                authoritative: true,
                                cutover_proven: true,
                                resolved_cancel_req_id: None,
                                resolved_replace_req_id: None,
                                ts,
                            },
                            &mut reg,
                        );
                    }
                }
                ClientOp::Purge { slot } => {
                    let s = usize::from(slot);
                    if let Some(key) = slot_keys[s] {
                        model.apply_step(
                            &ClientInput::ClientPurge {
                                key,
                                confirm_discard_history: true,
                                ts,
                            },
                            &mut reg,
                        );
                        if !model.orders.contains_key(&key) {
                            slot_keys[s] = None;
                        }
                    }
                }
            }
        }
    }

    /// Exercises out-of-order sequences, multiple epochs, boundaryless facts,
    /// freshness barriers after authoritative snapshots, and unordered rollback guards.
    #[test]
    fn prop_client_watermarks_freshness_and_rollbacks(
        events in prop::collection::vec((0u8..=5, 0u64..=2, 0u64..=8, 1i64..=3, any::<bool>()), 1..25)
    ) {
        let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x99; 16])).expect("reg");
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let k = reg
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cid("WM-0"),
                    instrument_id: inst("AAPL"),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: nzq(10),
                    limit_px: Some(px(10000)),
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

        let mut cutover: Option<(u64, u64)> = None;
        let mut unbounded_anchor = false;
        let mut last_lc: Option<(u64, u64)> = None;
        let mut closed_by_venue = false;

        let advance_lc = |last_lc: &mut Option<(u64, u64)>, ob: Option<ObsBoundary>| {
            if let Some(b) = ob {
                match *last_lc {
                    None => *last_lc = Some((b.epoch(), b.seq().get())),
                    Some((e, s)) if b.epoch() == e && b.seq().get() >= s => {
                        *last_lc = Some((e, b.seq().get()));
                    }
                    _ => {}
                }
            }
        };

        for (i, (kind, epoch, seq_raw, qty, flag)) in events.into_iter().enumerate() {
            let ts = Timestamp(10 + i as u64);
            let ob = if seq_raw == 0 {
                None
            } else {
                Some(ObsBoundary::try_new(epoch, seq_raw).expect("ob"))
            };
            let is_pre_cutover = match (cutover, ob) {
                (Some((ce, cs)), Some(b)) => b.epoch() == ce && b.seq().get() <= cs,
                _ => false,
            };
            let is_stale_lc = match (last_lc, ob) {
                (Some((le, ls)), Some(b)) => b.epoch() == le && b.seq().get() < ls,
                _ => false,
            };

            match kind {
                0 => {
                    // OnAckNew
                    let r = reg
                        .apply(
                            ClientInput::OnAckNew {
                                target: OrderRef::Key(k),
                                cl_ord_id: Some(cid("WM-0")),
                                venue_order_id: Some(vid("WM-V")),
                                obs_boundary: ob,
                                ts,
                            },
                            &mut buf,
                        )
                        .expect("ack");
                    if is_pre_cutover || is_stale_lc {
                        prop_assert!(matches!(
                            r.outcome,
                            Outcome::Ignored(IgnoreReason::PreCutoverBackfill | IgnoreReason::Stale)
                        ));
                    } else if matches!(r.outcome, Outcome::Applied) {
                        advance_lc(&mut last_lc, ob);
                    }
                }
                1 => {
                    // OnExecution with freshness_proven = flag
                    let prev_cum = reg.get_order(k).expect("v").cum_accounted.mantissa();
                    let r = reg
                        .apply(
                            ClientInput::OnExecution {
                                target: OrderRef::Key(k),
                                cl_ord_id: Some(cid("WM-0")),
                                venue_order_id: Some(vid("WM-V")),
                                obs_boundary: ob,
                                exec_id: eid(&format!("WME-{i}")),
                                last_qty: nzq(qty),
                                last_px: px(10000),
                                reported_cum: None,
                                reported_leaves: None,
                                reported_avg_px: None,
                                reported_status: None,
                                alias_segment: None,
                                freshness_proven: flag,
                                ts,
                            },
                            &mut buf,
                        )
                        .expect("exec");
                    if is_pre_cutover {
                        prop_assert_eq!(r.outcome, Outcome::Ignored(IgnoreReason::PreCutoverBackfill));
                        prop_assert_eq!(reg.get_order(k).expect("v").cum_accounted.mantissa(), prev_cum);
                    } else if unbounded_anchor && !flag {
                        // Boundaryless anchor without freshness_proven must refuse double-counting!
                        prop_assert_eq!(r.outcome, Outcome::Uncertain(UncertainReason::EvictedLedgerUnproven));
                        prop_assert_eq!(reg.get_order(k).expect("v").cum_accounted.mantissa(), prev_cum);
                    } else if matches!(r.outcome, Outcome::Applied) && !is_stale_lc {
                        advance_lc(&mut last_lc, ob);
                    }
                }
                2 => {
                    // OnCanceled
                    let r = reg
                        .apply(
                            ClientInput::OnCanceled {
                                target: OrderRef::Key(k),
                                cl_ord_id: Some(cid("WM-0")),
                                venue_order_id: Some(vid("WM-V")),
                                obs_boundary: ob,
                                reported_cum: None,
                                reported_leaves: Some(q(0)),
                                reported_avg_px: None,
                                ts,
                            },
                            &mut buf,
                        )
                        .expect("cancel");
                    if is_pre_cutover || is_stale_lc {
                        prop_assert!(matches!(
                            r.outcome,
                            Outcome::Ignored(IgnoreReason::PreCutoverBackfill | IgnoreReason::Stale)
                        ));
                    } else if matches!(r.outcome, Outcome::Applied) {
                        closed_by_venue = true;
                        advance_lc(&mut last_lc, ob);
                    }
                }
                _ => {
                    // Authoritative OnOrderSnapshot (with cutover_proven = flag)
                    let prev = reg.get_order(k).expect("v");
                    let snap_cum = qty.min(10);
                    let snap_closure = if flag { ClosureState::Open } else { prev.closure };
                    let r = reg
                        .apply(
                            ClientInput::OnOrderSnapshot {
                                target: OrderRef::Key(k),
                                cl_ord_id: Some(cid("WM-0")),
                                venue_order_id: Some(vid("WM-V")),
                                snapshot: OrderSnapshot {
                                    side: Side::Buy,
                                    ord_type: OrdType::Limit,
                                    tif: TimeInForce::Gtc,
                                    ack: AckState::Acknowledged,
                                    closure: snap_closure,
                                    reported_status: None,
                                    order_qty: nzq(10),
                                    limit_px: Some(px(10000)),
                                    stop_px: None,
                                    expire_at: None,
                                    is_triggered: false,
                                    exec_inst: ExecInstFlags::NONE,
                                    display_qty: None,
                                    min_qty: None,
                                    price_spec: PriceSpec::None,
                                    cum_qty: q(snap_cum),
                                    leaves_qty: None,
                                    avg_px: None,
                                    obs_boundary: ob,
                                },
                                authoritative: true,
                                cutover_proven: flag,
                                resolved_cancel_req_id: None,
                                resolved_replace_req_id: None,
                                ts,
                            },
                            &mut buf,
                        )
                        .expect("snap");
                    // Unproven boundaryless rollback of closed order or cum_qty must be refused!
                    if !flag && ob.is_none() && (snap_cum < prev.cum_accounted.mantissa() || (closed_by_venue && snap_closure == ClosureState::Open)) {
                        prop_assert_eq!(r.outcome, Outcome::Uncertain(UncertainReason::UnorderedSnapshotRollback));
                    } else if matches!(r.outcome, Outcome::Applied) {
                        if let Some(b) = ob {
                            cutover = Some((b.epoch(), b.seq().get()));
                            unbounded_anchor = false;
                            last_lc = Some((b.epoch(), b.seq().get()));
                        } else {
                            unbounded_anchor = true;
                            if flag {
                                cutover = None;
                            }
                        }
                        closed_by_venue = snap_closure != ClosureState::Open;
                    }
                }
            }
            reg.check_invariants().expect("client invariants");
        }
    }

    #[test]
    fn prop_v02_venue_trailing_restate_and_client_extended_inputs(
        ops in prop::collection::vec((0u8..12, 1u64..8, 1i64..=4, any::<bool>()), 1..40),
    ) {
        // 1. Venue v0.2 TrailingStopLimit + ALL_OR_NONE + monotonic EngineRestate + EngineTriggerStop.
        let mut vreg = VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x41; 16])).expect("vreg");
        let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];
        let trail_spec = PriceSpec::Trail(TrailSpec {
            offset: TrailOffset::Bps(100),
            limit_offset: Some(px(50)),
        });
        let vk = vreg
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cid("VTSL-0"),
                    report_exec_id: eid("VTSL-R0"),
                    instrument_id: inst("NVDA"),
                    side: Side::Sell,
                    ord_type: OrdType::TrailingStopLimit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: q(6),
                    limit_px: None,
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                    display_qty: None,
                    min_qty: None,
                    price_spec: trail_spec,
                    user_data: UserData(1),
                    ts: Timestamp(1),
                },
                &mut vbuf,
            )
            .expect("vnew")
            .key
            .expect("vk");

        // 2. Client v0.2 covering remaining inputs: SendAmbiguous, OrderNotFound, OnRestated, AdoptOrder, ClientTimer.
        let mut creg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x42; 16])).expect("creg");
        let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];
        let ck = creg
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cid("CTSL-0"),
                    instrument_id: inst("NVDA"),
                    side: Side::Sell,
                    ord_type: OrdType::TrailingStopLimit,
                    tif: TimeInForce::Day,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: nzq(6),
                    limit_px: None,
                    stop_px: None,
                    expire_at: Some(Timestamp(500)),
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: trail_spec,
                    user_data: UserData(2),
                    ts: Timestamp(1),
                },
                &mut cbuf,
            )
            .expect("cnew")
            .key
            .expect("ck");

        let mut max_restate_rev = 0u64;
        for (i, (op, rev, qty_v, flag)) in ops.into_iter().enumerate() {
            let seq = (i + 2) as u64;
            let ts = Timestamp(seq * 10);
            match op {
                0 => {
                    let _ = vreg.apply(
                        VenueInput::EngineAcceptNew {
                            key: vk,
                            exec_id: eid(&format!("VA-{seq}")),
                            venue_order_id: vid(&format!("VV-{seq}")),
                            ts,
                        },
                        &mut vbuf,
                    );
                }
                1 | 2 => {
                    let prev_view = vreg.get_order(vk).expect("v");
                    let res = vreg.apply(
                        VenueInput::EngineRestate {
                            key: vk,
                            exec_id: eid(&format!("VRS-{seq}")),
                            reason: ExecRestatementReason::BrokerOption,
                            restate_rev: rev,
                            new_stop_px: px(10_000 + (rev as i64) * 50),
                            ts,
                        },
                        &mut vbuf,
                    );
                    if rev <= max_restate_rev && prev_view.ack == AckState::Acknowledged && !prev_view.closure.is_closed() && prev_view.cum_executed.mantissa() < prev_view.order_qty.mantissa() {
                        if let Ok(ar) = res {
                            prop_assert_eq!(ar.outcome, Outcome::Ignored(IgnoreReason::Stale));
                        }
                    } else if let Ok(ar) = res
                        && matches!(ar.outcome, Outcome::Applied)
                    {
                        max_restate_rev = max_restate_rev.max(rev);
                    }
                }
                3 => {
                    let _ = vreg.apply(
                        VenueInput::EngineTriggerStop {
                            key: vk,
                            exec_id: Some(eid(&format!("VTRG-{seq}"))),
                            triggered_stop_px: Some(px(10_200)),
                            activated_limit_px: Some(px(10_150)),
                            ts,
                        },
                        &mut vbuf,
                    );
                }
                4 => {
                    let _ = vreg.apply(
                        VenueInput::EngineFill {
                            key: vk,
                            exec_id: eid(&format!("VF-{seq}")),
                            last_qty: nzq(qty_v),
                            last_px: px(10_150),
                            ts,
                        },
                        &mut vbuf,
                    );
                }
                5 => {
                    let _ = vreg.apply(
                        VenueInput::EngineAcceptCancel {
                            key: vk,
                            exec_id: eid(&format!("VCX-{seq}")),
                            req_cl_ord_id: None,
                            ts,
                        },
                        &mut vbuf,
                    );
                }
                6 => {
                    let _ = creg.apply(
                        ClientInput::SendAmbiguous {
                            req_cl_ord_id: cid("CTSL-0"),
                            ts,
                        },
                        &mut cbuf,
                    );
                }
                7 => {
                    let _ = creg.apply(
                        ClientInput::OrderNotFound {
                            target: OrderRef::Key(ck),
                            req_cl_ord_id: cid("CTSL-0"),
                            after_completed_send: flag,
                            obs_boundary: ObsBoundary::try_new(1, seq).ok(),
                            ts,
                        },
                        &mut cbuf,
                    );
                }
                8 => {
                    let _ = creg.apply(
                        ClientInput::OnRestated {
                            target: OrderRef::Key(ck),
                            cl_ord_id: None,
                            venue_order_id: Some(vid("CV-TSL")),
                            obs_boundary: ObsBoundary::try_new(1, seq).ok(),
                            restatement_reason: if flag {
                                ExecRestatementReason::TriggerActivated
                            } else {
                                ExecRestatementReason::BrokerOption
                            },
                            triggered: flag,
                            new_qty: Some(nzq(6)),
                            new_limit_px: flag.then(|| px(10_150)),
                            new_stop_px: Some(px(10_200)),
                            new_display_qty: FieldUpdate::Keep,
                            new_min_qty: FieldUpdate::Keep,
                            new_price_spec: FieldUpdate::Keep,
                            reported_status: Some(ReportedStatus::new(b'0')),
                            ts,
                        },
                        &mut cbuf,
                    );
                }
                9 => {
                    let _ = creg.apply(
                        ClientInput::ClientTimer {
                            key: ck,
                            deadline_rev: DeadlineRev::INITIAL,
                            now: Timestamp(if flag { 600 } else { 100 }),
                        },
                        &mut cbuf,
                    );
                }
                _ => {
                    let _ = creg.apply(
                        ClientInput::AdoptOrder {
                            cl_ord_id: Some(cid(&format!("ADOPT-{seq}"))),
                            venue_order_id: Some(vid(&format!("VADOPT-{seq}"))),
                            instrument_id: inst("AAPL"),
                            snapshot: OrderSnapshot {
                                side: Side::Buy,
                                ord_type: OrdType::Pegged,
                                tif: TimeInForce::Gtc,
                                ack: AckState::Acknowledged,
                                closure: ClosureState::Open,
                                reported_status: Some(ReportedStatus::new(b'0')),
                                order_qty: nzq(10),
                                limit_px: Some(px(15_000)),
                                stop_px: None,
                                expire_at: None,
                                is_triggered: false,
                                exec_inst: ExecInstFlags::NONE,
                                display_qty: None,
                                min_qty: None,
                                price_spec: PriceSpec::Peg(PegSpec {
                                    ref_price: PegRefPrice::Midpoint,
                                    offset: None,
                                }),
                                cum_qty: q(0),
                                leaves_qty: Some(q(10)),
                                avg_px: None,
                                obs_boundary: ObsBoundary::try_new(1, seq).ok(),
                            },
                            user_data: UserData(seq),
                            ts,
                        },
                        &mut cbuf,
                    );
                }
            }
            vreg.check_invariants().expect("v02 venue invariants");
            creg.check_invariants().expect("v02 client invariants");
        }
    }
}
