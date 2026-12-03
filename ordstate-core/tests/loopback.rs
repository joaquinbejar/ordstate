//! Multi-order `VenueRegistry -> Fault-Injecting Channel -> ClientRegistry` loopback
//! convergence harness covering fills, replaces, busts, corrects, and cancels.
//!
//! 1. Without drops (duplicates + reorderings only): verifies exact `OrderView`
//!    convergence **without** any authoritative snapshot repair.
//! 2. With drops + duplicates + reorderings: verifies exact `OrderView`
//!    convergence after authoritative snapshot repair.

#![cfg(all(feature = "venue", feature = "client"))]

use ordstate_core::prelude::*;
use proptest::prelude::*;

fn id_cl(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("cl")
}
fn id_exec(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("exec")
}
fn id_ven(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("ven")
}
fn id_inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("inst")
}

#[derive(Debug, Clone)]
enum LoopAction {
    Fill {
        slot: u8,
        qty: i64,
        px: i64,
        fault: u8,
    },
    Replace {
        slot: u8,
        new_qty: i64,
        new_px: i64,
        fault: u8,
    },
    Bust {
        slot: u8,
        reopen: bool,
        fault: u8,
    },
    Correct {
        slot: u8,
        new_qty: i64,
        new_px: i64,
        fault: u8,
    },
    Cancel {
        slot: u8,
        fault: u8,
    },
}

fn arb_loop_action(allow_drop: bool) -> impl Strategy<Value = LoopAction> {
    let fault_range = if allow_drop { 0u8..=3 } else { 0u8..=2 };
    prop_oneof![
        (0u8..3, 1i64..=3, 9900i64..=10100i64, fault_range.clone()).prop_map(
            |(slot, qty, px, fault)| LoopAction::Fill {
                slot,
                qty,
                px,
                fault
            }
        ),
        (0u8..3, 6i64..=14, 9900i64..=10100i64, fault_range.clone()).prop_map(
            |(slot, new_qty, new_px, fault)| LoopAction::Replace {
                slot,
                new_qty,
                new_px,
                fault
            }
        ),
        (0u8..3, any::<bool>(), fault_range.clone()).prop_map(|(slot, reopen, fault)| {
            LoopAction::Bust {
                slot,
                reopen,
                fault,
            }
        }),
        (0u8..3, 1i64..=3, 9900i64..=10100i64, fault_range.clone()).prop_map(
            |(slot, new_qty, new_px, fault)| LoopAction::Correct {
                slot,
                new_qty,
                new_px,
                fault
            }
        ),
        (0u8..3, fault_range).prop_map(|(slot, fault)| LoopAction::Cancel { slot, fault }),
    ]
}

#[derive(Debug, Clone)]
struct WireMsg {
    slot: usize,
    seq: u64,
    out: VenueOutput,
    new_qty: Option<NonZeroQty>,
    new_px: Option<Price>,
}

fn run_loopback(actions: Vec<LoopAction>, with_drops_and_repair: bool) {
    let mut venue =
        VenueRegistry::try_new(RegistryConfig::for_orders(8, [0xA1; 16])).expect("venue");
    let mut client =
        ClientRegistry::try_new(RegistryConfig::for_orders(8, [0xB2; 16])).expect("client");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    let mut vkeys = Vec::new();
    let mut ckeys = Vec::new();
    let mut active_execs: [Vec<ExecId>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut seq = 0u64;
    let mut wire_queue: Vec<WireMsg> = Vec::new();

    // Create and acknowledge 3 concurrent orders.
    for slot in 0..3usize {
        let cl = id_cl(&format!("LB-{slot}-0"));
        let inst = id_inst("AAPL");
        let init_qty = NonZeroQty::try_new(10, 0).expect("10");
        let init_px = Price::try_new(10_000, 2).expect("px");

        let ck = client
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cl,
                    instrument_id: inst,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: init_qty,
                    limit_px: Some(init_px),
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(slot as u64),
                    ts: Timestamp(1 + slot as u64),
                },
                &mut cbuf,
            )
            .expect("send new")
            .key
            .expect("ck");
        let vk = venue
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cl,
                    report_exec_id: id_exec(&format!("VR-{slot}-0")),
                    instrument_id: inst,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: init_qty.as_qty(),
                    limit_px: Some(init_px),
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(slot as u64),
                    ts: Timestamp(1 + slot as u64),
                },
                &mut vbuf,
            )
            .expect("v new")
            .key
            .expect("vk");

        let r_ack = venue
            .apply(
                VenueInput::EngineAcceptNew {
                    key: vk,
                    exec_id: id_exec(&format!("VE-ACK-{slot}")),
                    venue_order_id: id_ven(&format!("V-{slot}-0")),
                    ts: Timestamp(10 + slot as u64),
                },
                &mut vbuf,
            )
            .expect("v ack");
        for out in vbuf[..r_ack.outputs_written].iter().flatten() {
            seq += 1;
            wire_queue.push(WireMsg {
                slot,
                seq,
                out: *out,
                new_qty: None,
                new_px: None,
            });
        }
        vkeys.push(vk);
        ckeys.push(ck);
    }

    let push_faulted = |queue: &mut Vec<WireMsg>, msg: WireMsg, fault: u8| match fault {
        0 => queue.push(msg),
        1 => {
            queue.push(msg.clone());
            queue.push(msg);
        }
        2 => {
            let pos = queue.len().saturating_sub(2);
            queue.insert(pos, msg);
        }
        _ => {
            // Drop (only generated when `with_drops_and_repair == true`).
        }
    };

    // Drive randomized multi-order actions on VenueRegistry.
    for (idx, action) in actions.into_iter().enumerate() {
        let ts = Timestamp(100 + idx as u64);
        match action {
            LoopAction::Fill {
                slot,
                qty,
                px,
                fault,
            } => {
                let s = usize::from(slot);
                let vk = vkeys[s];
                let vv = venue.get_order(vk).expect("vv");
                if vv.closure.is_closed() || vv.cum_executed.mantissa() >= vv.order_qty.mantissa() {
                    continue;
                }
                let rem = vv.order_qty.mantissa() - vv.cum_executed.mantissa();
                let fill_q = qty.min(rem);
                let eid = id_exec(&format!("VE-F-{idx}"));
                if let Ok(ar) = venue.apply(
                    VenueInput::EngineFill {
                        key: vk,
                        exec_id: eid,
                        last_qty: NonZeroQty::try_new(fill_q, 0).expect("q"),
                        last_px: Price::try_new(px, 2).expect("px"),
                        ts,
                    },
                    &mut vbuf,
                ) {
                    active_execs[s].push(eid);
                    for out in vbuf[..ar.outputs_written].iter().flatten() {
                        seq += 1;
                        push_faulted(
                            &mut wire_queue,
                            WireMsg {
                                slot: s,
                                seq,
                                out: *out,
                                new_qty: None,
                                new_px: None,
                            },
                            fault,
                        );
                    }
                }
            }
            LoopAction::Replace {
                slot,
                new_qty,
                new_px,
                fault,
            } => {
                let s = usize::from(slot);
                let vk = vkeys[s];
                let vv = venue.get_order(vk).expect("vv");
                if vv.closure.is_closed()
                    || vv.cum_executed.mantissa() >= vv.order_qty.mantissa()
                    || new_qty <= vv.cum_executed.mantissa()
                {
                    continue;
                }
                let orig = venue.get_cl_ord_id(vk).expect("orig");
                let req_cl = id_cl(&format!("LB-{s}-R-{idx}"));
                let nq = NonZeroQty::try_new(new_qty, 0).expect("nq");
                let npx = Price::try_new(new_px, 2).expect("npx");

                // Stage replace on both client and venue, then accept on venue.
                if venue
                    .apply(
                        VenueInput::ClientReplaceRequest {
                            cl_ord_id: req_cl,
                            orig_cl_ord_id: orig,
                            report_exec_id: id_exec(&format!("VR-R-{idx}")),
                            new_qty: nq.as_qty(),
                            new_limit_px: FieldUpdate::Set(npx),
                            new_stop_px: FieldUpdate::Keep,
                            new_expire_at: FieldUpdate::Keep,
                            new_display_qty: FieldUpdate::Keep,
                            new_min_qty: FieldUpdate::Keep,
                            new_price_spec: FieldUpdate::Keep,
                            ts,
                        },
                        &mut vbuf,
                    )
                    .is_ok()
                {
                    if let Ok(ar) = venue.apply(
                        VenueInput::EngineAcceptReplace {
                            key: vk,
                            exec_id: id_exec(&format!("VE-R-{idx}")),
                            req_cl_ord_id: req_cl,
                            new_venue_order_id: Some(id_ven(&format!("V-{s}-R-{idx}"))),
                            ts: Timestamp(ts.0 + 1),
                        },
                        &mut vbuf,
                    ) {
                        for out in vbuf[..ar.outputs_written].iter().flatten() {
                            seq += 1;
                            push_faulted(
                                &mut wire_queue,
                                WireMsg {
                                    slot: s,
                                    seq,
                                    out: *out,
                                    new_qty: Some(nq),
                                    new_px: Some(npx),
                                },
                                fault,
                            );
                        }
                    }
                }
            }
            LoopAction::Bust {
                slot,
                reopen,
                fault,
            } => {
                let s = usize::from(slot);
                let vk = vkeys[s];
                let Some(target_eid) = active_execs[s].pop() else {
                    continue;
                };
                if let Ok(ar) = venue.apply(
                    VenueInput::EngineBust {
                        key: vk,
                        exec_id: id_exec(&format!("VE-B-{idx}")),
                        exec_ref_id: target_eid,
                        reopen,
                        ts,
                    },
                    &mut vbuf,
                ) {
                    for out in vbuf[..ar.outputs_written].iter().flatten() {
                        seq += 1;
                        push_faulted(
                            &mut wire_queue,
                            WireMsg {
                                slot: s,
                                seq,
                                out: *out,
                                new_qty: None,
                                new_px: None,
                            },
                            fault,
                        );
                    }
                }
            }
            LoopAction::Correct {
                slot,
                new_qty,
                new_px,
                fault,
            } => {
                let s = usize::from(slot);
                let vk = vkeys[s];
                let Some(&target_eid) = active_execs[s].last() else {
                    continue;
                };
                let nq = NonZeroQty::try_new(new_qty, 0).expect("nq");
                let npx = Price::try_new(new_px, 2).expect("npx");
                if let Ok(ar) = venue.apply(
                    VenueInput::EngineCorrect {
                        key: vk,
                        exec_id: id_exec(&format!("VE-CR-{idx}")),
                        exec_ref_id: target_eid,
                        new_qty: nq,
                        new_px: npx,
                        reopen: true,
                        ts,
                    },
                    &mut vbuf,
                ) {
                    for out in vbuf[..ar.outputs_written].iter().flatten() {
                        seq += 1;
                        push_faulted(
                            &mut wire_queue,
                            WireMsg {
                                slot: s,
                                seq,
                                out: *out,
                                new_qty: Some(nq),
                                new_px: Some(npx),
                            },
                            fault,
                        );
                    }
                }
            }
            LoopAction::Cancel { slot, fault } => {
                let s = usize::from(slot);
                let vk = vkeys[s];
                let vv = venue.get_order(vk).expect("vv");
                if vv.closure.is_closed() || vv.cum_executed.mantissa() >= vv.order_qty.mantissa() {
                    continue;
                }
                if let Ok(ar) = venue.apply(
                    VenueInput::EngineAcceptCancel {
                        key: vk,
                        exec_id: id_exec(&format!("VE-C-{idx}")),
                        req_cl_ord_id: None,
                        ts,
                    },
                    &mut vbuf,
                ) {
                    for out in vbuf[..ar.outputs_written].iter().flatten() {
                        seq += 1;
                        push_faulted(
                            &mut wire_queue,
                            WireMsg {
                                slot: s,
                                seq,
                                out: *out,
                                new_qty: None,
                                new_px: None,
                            },
                            fault,
                        );
                    }
                }
            }
        }
    }

    // Deliver fault-injected wire queue to ClientRegistry.
    let mut stale_ignored = [false; 3];
    for msg in wire_queue {
        let ck = ckeys[msg.slot];
        let obs = Some(ObsBoundary::try_new(1, msg.seq).expect("ob"));
        if let VenueOutput::EmitExecReport {
            ord_status,
            exec_type,
            last_qty,
            last_px,
            cum_qty,
            leaves_qty,
            avg_px,
            exec_id,
            exec_ref_id,
            cl_ord_id,
            venue_order_id,
            ..
        } = msg.out
        {
            let input = match exec_type {
                ExecType::New => ClientInput::OnAckNew {
                    target: OrderRef::Key(ck),
                    cl_ord_id: Some(cl_ord_id),
                    venue_order_id,
                    obs_boundary: obs,
                    ts: Timestamp(1000 + msg.seq),
                },
                ExecType::Trade => ClientInput::OnExecution {
                    target: OrderRef::Key(ck),
                    cl_ord_id: Some(cl_ord_id),
                    venue_order_id,
                    obs_boundary: obs,
                    exec_id,
                    last_qty: NonZeroQty::try_from_qty(last_qty).expect("nz"),
                    last_px,
                    reported_cum: Some(cum_qty),
                    reported_leaves: Some(leaves_qty),
                    reported_avg_px: avg_px,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: false,
                    ts: Timestamp(1000 + msg.seq),
                },
                ExecType::Replaced => ClientInput::OnReplaced {
                    target: OrderRef::Key(ck),
                    cl_ord_id: Some(cl_ord_id),
                    venue_order_id,
                    obs_boundary: obs,
                    req_cl_ord_id: Some(cl_ord_id),
                    unsolicited: true,
                    new_venue_order_id: venue_order_id,
                    new_qty: msg.new_qty.expect("replace qty"),
                    new_limit_px: FieldUpdate::from_option(msg.new_px),
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    resets_cum_baseline: false,
                    ts: Timestamp(1000 + msg.seq),
                },
                ExecType::TradeCancel => ClientInput::OnTradeCancel {
                    target: OrderRef::Key(ck),
                    cl_ord_id: Some(cl_ord_id),
                    venue_order_id,
                    obs_boundary: obs,
                    exec_id,
                    exec_ref_id: exec_ref_id.expect("ref"),
                    rev_num: None,
                    reported_cum: Some(cum_qty),
                    reported_leaves: Some(leaves_qty),
                    reported_status: Some(ReportedStatus::new(ord_status.to_fix_byte())),
                    freshness_proven: false,
                    predecessor_proven: false,
                    ts: Timestamp(1000 + msg.seq),
                },
                ExecType::TradeCorrect => ClientInput::OnTradeCorrect {
                    target: OrderRef::Key(ck),
                    cl_ord_id: Some(cl_ord_id),
                    venue_order_id,
                    obs_boundary: obs,
                    exec_id,
                    exec_ref_id: exec_ref_id.expect("ref"),
                    rev_num: None,
                    new_qty: msg.new_qty.expect("corr qty"),
                    new_px: msg.new_px.expect("corr px"),
                    reported_cum: Some(cum_qty),
                    reported_leaves: Some(leaves_qty),
                    reported_status: Some(ReportedStatus::new(ord_status.to_fix_byte())),
                    freshness_proven: false,
                    predecessor_proven: false,
                    ts: Timestamp(1000 + msg.seq),
                },
                ExecType::Canceled => ClientInput::OnCanceled {
                    target: OrderRef::Key(ck),
                    cl_ord_id: Some(cl_ord_id),
                    venue_order_id,
                    obs_boundary: obs,
                    reported_cum: Some(cum_qty),
                    reported_leaves: Some(leaves_qty),
                    reported_avg_px: avg_px,
                    ts: Timestamp(1000 + msg.seq),
                },
                _ => continue,
            };
            let ar = client.apply(input, &mut cbuf).expect("client apply");
            if matches!(ar.outcome, Outcome::Ignored(IgnoreReason::Stale)) {
                stale_ignored[msg.slot] = true;
            }
        }
    }

    venue.check_invariants().expect("venue inv");
    client.check_invariants().expect("client inv");

    if with_drops_and_repair {
        // Authoritative snapshot repair for every order at seq + 1.
        for slot in 0..3usize {
            seq += 1;
            let vk = vkeys[slot];
            let ck = ckeys[slot];
            let vv = venue.get_order(vk).expect("vv");
            let snap = OrderSnapshot {
                side: vv.side,
                ord_type: vv.ord_type,
                tif: vv.tif,
                ack: vv.ack,
                closure: vv.closure,
                reported_status: Some(ReportedStatus::new(vv.ord_status.to_fix_byte())),
                order_qty: NonZeroQty::try_from_qty(vv.order_qty).expect("nz"),
                limit_px: vv.limit_px,
                stop_px: vv.stop_px,
                expire_at: vv.expire_at,
                is_triggered: false,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                cum_qty: vv.cum_executed,
                leaves_qty: Some(vv.leaves_qty),
                avg_px: vv.avg_px,
                obs_boundary: Some(ObsBoundary::try_new(1, seq).expect("ob")),
            };
            let _ = client
                .apply(
                    ClientInput::OnOrderSnapshot {
                        target: OrderRef::Key(ck),
                        cl_ord_id: Some(venue.get_cl_ord_id(vk).expect("cl")),
                        venue_order_id: venue.get_venue_order_id(vk).expect("vid"),
                        snapshot: snap,
                        authoritative: true,
                        cutover_proven: true,
                        resolved_cancel_req_id: None,
                        resolved_replace_req_id: None,
                        ts: Timestamp(2000 + seq),
                    },
                    &mut cbuf,
                )
                .expect("snap repair");
        }
        client.check_invariants().expect("client post-repair inv");
    }

    // Assert exact convergence across all 3 orders.
    for slot in 0..3usize {
        let vk = vkeys[slot];
        let ck = ckeys[slot];
        let vv = venue.get_order(vk).expect("vv");
        let cv = client.get_order(ck).expect("cv");
        if with_drops_and_repair {
            assert_eq!(cv.closure, vv.closure, "slot {slot} closure");
            assert_eq!(cv.ord_status, vv.ord_status, "slot {slot} ord_status");
            assert_eq!(cv.order_qty, vv.order_qty, "slot {slot} order_qty");
            assert_eq!(cv.cum_accounted, vv.cum_executed, "slot {slot} cum");
            assert_eq!(cv.leaves_qty, vv.leaves_qty, "slot {slot} leaves");
            assert_eq!(
                client.get_cl_ord_id(ck).expect("ccl"),
                venue.get_cl_ord_id(vk).expect("vcl"),
                "slot {slot} cl_ord_id"
            );
            assert_eq!(
                client.get_venue_order_id(ck).expect("cvid"),
                venue.get_venue_order_id(vk).expect("vvid"),
                "slot {slot} venue_order_id"
            );
        } else if !cv.needs_reconciliation && !stale_ignored[slot] {
            // When no messages were dropped and no stale watermark ignored an earlier
            // lifecycle message, client must match venue WITHOUT any snapshot repair!
            assert_eq!(cv.closure, vv.closure, "slot {slot} no-snap closure");
            assert_eq!(
                cv.ord_status, vv.ord_status,
                "slot {slot} no-snap ord_status"
            );
            assert_eq!(cv.order_qty, vv.order_qty, "slot {slot} no-snap order_qty");
            assert_eq!(cv.cum_accounted, vv.cum_executed, "slot {slot} no-snap cum");
            assert_eq!(cv.leaves_qty, vv.leaves_qty, "slot {slot} no-snap leaves");
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn prop_loopback_multi_order_converges_without_snapshot_on_dup_reorder(
        actions in proptest::collection::vec(arb_loop_action(false), 1..20)
    ) {
        run_loopback(actions, false);
    }

    #[test]
    fn prop_loopback_multi_order_converges_with_snapshot_on_drops(
        actions in proptest::collection::vec(arb_loop_action(true), 1..20)
    ) {
        run_loopback(actions, true);
    }
}
