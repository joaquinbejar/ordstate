//! Percentile latency (`p50`, `p95`, `p99`, `p99.9`) and sustained throughput
//! (`ops/sec`) benchmark suite for `ordstate-core`.
//!
//! Run with:
//! `cargo bench --bench throughput_bench -p ordstate-core`

use std::hint::black_box;
use std::time::Instant;

use ordstate_core::prelude::*;

const WARMUP_ITERS: usize = 5_000;
const SAMPLES: usize = 20_000;
const BATCH: usize = 32;

struct BenchStats {
    name: &'static str,
    ops_per_iter: usize,
    p50_ns: f64,
    p95_ns: f64,
    p99_ns: f64,
    p999_ns: f64,
    mean_ns: f64,
    ops_per_sec: f64,
}

fn measure<F: FnMut()>(name: &'static str, ops_per_iter: usize, mut f: F) -> BenchStats {
    for _ in 0..WARMUP_ITERS {
        f();
    }

    let mut samples_ns = Vec::with_capacity(SAMPLES);
    let total_start = Instant::now();
    for _ in 0..SAMPLES {
        let t0 = Instant::now();
        for _ in 0..BATCH {
            f();
        }
        let elapsed_ns = t0.elapsed().as_nanos() as f64 / (BATCH as f64);
        samples_ns.push(elapsed_ns);
    }
    let total_secs = total_start.elapsed().as_secs_f64();

    samples_ns.sort_by(|a, b| a.total_cmp(b));
    let pct = |p: f64| -> f64 {
        let idx = ((samples_ns.len() as f64) * p) as usize;
        samples_ns[idx.min(samples_ns.len() - 1)]
    };
    let mean_ns = samples_ns.iter().sum::<f64>() / (samples_ns.len() as f64);
    let total_ops = (SAMPLES * BATCH * ops_per_iter) as f64;

    BenchStats {
        name,
        ops_per_iter,
        p50_ns: pct(0.50),
        p95_ns: pct(0.95),
        p99_ns: pct(0.99),
        p999_ns: pct(0.999),
        mean_ns,
        ops_per_sec: total_ops / total_secs,
    }
}

fn bench_venue_4apply_lifecycle() -> BenchStats {
    let mut reg =
        VenueRegistry::try_new(RegistryConfig::for_orders(1024, [0x11; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"AAPL").expect("inst");
    let px = Price::try_new(15_000, 2).expect("px");
    let qty = Qty::try_new(100, 0).expect("qty");
    let nz_qty = NonZeroQty::try_new(100, 0).expect("nz");
    let mut seq = 0u64;

    measure("venue_4apply_lifecycle (New->Ack->Fill->Purge)", 4, || {
        seq += 1;
        let id_bytes = seq.to_le_bytes();
        let cl = ClOrdId::try_new(&id_bytes).expect("cl");
        let eid = ExecId::try_new(&id_bytes).expect("eid");
        let vid = VenueOrderId::try_new(&id_bytes).expect("vid");

        let key = reg
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cl,
                    report_exec_id: eid,
                    instrument_id: inst,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    exec_inst: ExecInstFlags::NONE,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty,
                    limit_px: Some(px),
                    stop_px: None,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    expire_at: None,
                    user_data: UserData(seq),
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("new")
            .key
            .expect("key");

        let _ = reg
            .apply(
                VenueInput::EngineAcceptNew {
                    key,
                    exec_id: eid,
                    venue_order_id: vid,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("ack");

        let _ = reg
            .apply(
                VenueInput::EngineFill {
                    key,
                    exec_id: eid,
                    last_qty: nz_qty,
                    last_px: px,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("fill");

        let res = reg
            .apply(
                VenueInput::VenuePurge {
                    key,
                    confirm_discard_history: true,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("purge");
        let _ = black_box(res);
    })
}

fn bench_client_4apply_lifecycle() -> BenchStats {
    let mut reg =
        ClientRegistry::try_new(RegistryConfig::for_orders(1024, [0x22; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"MSFT").expect("inst");
    let px = Price::try_new(35_000, 2).expect("px");
    let nz_qty = NonZeroQty::try_new(100, 0).expect("nz");
    let mut seq = 0u64;

    measure(
        "client_4apply_lifecycle (SendNew->Ack->Exec->Purge)",
        4,
        || {
            seq += 1;
            let id_bytes = seq.to_le_bytes();
            let cl = ClOrdId::try_new(&id_bytes).expect("cl");
            let eid = ExecId::try_new(&id_bytes).expect("eid");
            let vid = VenueOrderId::try_new(&id_bytes).expect("vid");

            let key = reg
                .apply(
                    ClientInput::SendNew {
                        cl_ord_id: cl,
                        instrument_id: inst,
                        side: Side::Buy,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Gtc,
                        exec_inst: ExecInstFlags::NONE,
                        term_price_scale: 2,
                        term_qty_scale: 0,
                        qty: nz_qty,
                        limit_px: Some(px),
                        stop_px: None,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        expire_at: None,
                        user_data: UserData(seq),
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("send")
                .key
                .expect("key");

            let _ = reg
                .apply(
                    ClientInput::OnAckNew {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cl),
                        venue_order_id: Some(vid),
                        obs_boundary: None,
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("ack");

            let _ = reg
                .apply(
                    ClientInput::OnExecution {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cl),
                        venue_order_id: Some(vid),
                        obs_boundary: None,
                        exec_id: eid,
                        last_qty: nz_qty,
                        last_px: px,
                        reported_cum: Some(Qty::try_new(100, 0).expect("q")),
                        reported_leaves: Some(Qty::ZERO),
                        reported_avg_px: Some(px),
                        reported_status: None,
                        alias_segment: None,
                        freshness_proven: false,
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("exec");

            let res = reg
                .apply(
                    ClientInput::ClientPurge {
                        key,
                        confirm_discard_history: true,
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("purge");
            let _ = black_box(res);
        },
    )
}

fn bench_venue_replace_churn() -> BenchStats {
    let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(64, [0x33; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"NVDA").expect("inst");
    let mut px_val = 10_000_i64;
    let qty = Qty::try_new(100, 0).expect("qty");

    let mut cur_cl = ClOrdId::try_new(b"CL-0").expect("cl0");
    let key = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cur_cl,
                report_exec_id: ExecId::try_new(b"R-0").expect("r0"),
                instrument_id: inst,
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty,
                limit_px: Some(Price::try_new(px_val, 2).expect("px")),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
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
                key,
                exec_id: ExecId::try_new(b"A-0").expect("a0"),
                venue_order_id: VenueOrderId::try_new(b"V-0").expect("v0"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");

    let mut seq = 1u64;
    measure("venue_replace_churn (ReqReplace->AcceptReplace)", 2, || {
        seq += 1;
        px_val = 10_000 + (seq % 500) as i64;
        let next_bytes = seq.to_le_bytes();
        let next_cl = ClOrdId::try_new(&next_bytes).expect("cl");
        let eid = ExecId::try_new(&next_bytes).expect("eid");

        let _ = reg
            .apply(
                VenueInput::ClientReplaceRequest {
                    cl_ord_id: next_cl,
                    orig_cl_ord_id: cur_cl,
                    report_exec_id: eid,
                    new_qty: qty,
                    new_limit_px: FieldUpdate::Set(Price::try_new(px_val, 2).expect("px")),
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("req");

        let res = reg
            .apply(
                VenueInput::EngineAcceptReplace {
                    key,
                    exec_id: eid,
                    req_cl_ord_id: next_cl,
                    new_venue_order_id: None,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("acc");
        cur_cl = next_cl;
        let _ = black_box(res);
    })
}

fn bench_venue_10_partial_fills_vwap() -> BenchStats {
    let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(256, [0x44; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"BTC-USD").expect("inst");
    let qty = Qty::try_new(100, 0).expect("qty");
    let fill_qty = NonZeroQty::try_new(10, 0).expect("fq");
    let mut seq = 0u64;

    measure(
        "venue_10_partial_fills_vwap (New+Ack+10xFill+Purge)",
        13,
        || {
            seq += 1;
            let id_bytes = seq.to_le_bytes();
            let cl = ClOrdId::try_new(&id_bytes).expect("cl");
            let eid = ExecId::try_new(&id_bytes).expect("eid");
            let vid = VenueOrderId::try_new(&id_bytes).expect("vid");

            let key = reg
                .apply(
                    VenueInput::ClientNewOrder {
                        cl_ord_id: cl,
                        report_exec_id: eid,
                        instrument_id: inst,
                        side: Side::Buy,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Gtc,
                        exec_inst: ExecInstFlags::NONE,
                        term_price_scale: 2,
                        term_qty_scale: 0,
                        qty,
                        limit_px: Some(Price::try_new(5_000_000, 2).expect("px")),
                        stop_px: None,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        expire_at: None,
                        user_data: UserData(seq),
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("new")
                .key
                .expect("k");

            let _ = reg
                .apply(
                    VenueInput::EngineAcceptNew {
                        key,
                        exec_id: eid,
                        venue_order_id: vid,
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("ack");

            for i in 0u64..10 {
                let mut fbytes = [0u8; 16];
                fbytes[..8].copy_from_slice(&seq.to_le_bytes());
                fbytes[8..].copy_from_slice(&i.to_le_bytes());
                let feid = ExecId::try_new(&fbytes).expect("feid");
                let fpx = Price::try_new(4_999_000 + (i as i64) * 100, 2).expect("fpx");
                let _ = reg
                    .apply(
                        VenueInput::EngineFill {
                            key,
                            exec_id: feid,
                            last_qty: fill_qty,
                            last_px: fpx,
                            ts: Timestamp(seq),
                        },
                        &mut buf,
                    )
                    .expect("fill");
            }

            let view = reg.get_order(key).expect("view");
            let _ = black_box(view.avg_px);

            let _ = reg
                .apply(
                    VenueInput::VenuePurge {
                        key,
                        confirm_discard_history: true,
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("purge");
        },
    )
}

fn bench_replay_v3_replace_cycle() -> BenchStats {
    let cfg = RegistryConfig::for_orders(64, [0x66; 16]);
    let mut src = VenueRegistry::try_new(cfg).expect("src");
    let mut dst = VenueRegistry::try_new(cfg).expect("dst");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"AAPL").expect("inst");
    let qty = Qty::try_new(100, 0).expect("qty");

    let cl0 = ClOrdId::try_new(b"REP-0").expect("cl0");
    let key = src
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cl0,
                report_exec_id: ExecId::try_new(b"R-0").expect("r0"),
                instrument_id: inst,
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty,
                limit_px: Some(Price::try_new(15_000, 2).expect("px")),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("k");
    let _ = dst.replay_record(src.last_record(), &mut buf).expect("r0");

    let _ = src
        .apply(
            VenueInput::EngineAcceptNew {
                key,
                exec_id: ExecId::try_new(b"A-0").expect("a0"),
                venue_order_id: VenueOrderId::try_new(b"V-0").expect("v0"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");
    let _ = dst.replay_record(src.last_record(), &mut buf).expect("r1");

    // Pre-record 1024 replace pairs so replay_record decodes real unique v3 records with 0 alloc
    let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = Vec::with_capacity(1024);
    let mut cur_cl = cl0;
    for i in 1u64..=1024 {
        let next_bytes = i.to_le_bytes();
        let next_cl = ClOrdId::try_new(&next_bytes).expect("cl");
        let eid = ExecId::try_new(&next_bytes).expect("eid");
        let _ = src
            .apply(
                VenueInput::ClientReplaceRequest {
                    cl_ord_id: next_cl,
                    orig_cl_ord_id: cur_cl,
                    report_exec_id: eid,
                    new_qty: qty,
                    new_limit_px: FieldUpdate::Set(
                        Price::try_new(15_000 + (i % 100) as i64, 2).expect("px"),
                    ),
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    ts: Timestamp(i + 10),
                },
                &mut buf,
            )
            .expect("req");
        let rec_req = src.last_record().to_vec();

        let _ = src
            .apply(
                VenueInput::EngineAcceptReplace {
                    key,
                    exec_id: eid,
                    req_cl_ord_id: next_cl,
                    new_venue_order_id: None,
                    ts: Timestamp(i + 10),
                },
                &mut buf,
            )
            .expect("acc");
        let rec_acc = src.last_record().to_vec();
        pairs.push((rec_req, rec_acc));
        cur_cl = next_cl;
    }

    // Time replaying a 2-record replace pair (decode v3 + apply) by replaying the pre-recorded stream
    // across fresh snapshots of `dst` outside the timer.
    let mut samples_ns = Vec::with_capacity(200);
    let mut total_ops = 0usize;
    let mut total_secs = 0.0f64;
    for _ in 0..200 {
        let mut r = dst.clone();
        let t0 = Instant::now();
        for (a, b) in &pairs {
            let _ = black_box(r.replay_record(a, &mut buf).expect("ra"));
            let _ = black_box(r.replay_record(b, &mut buf).expect("rb"));
        }
        let dt = t0.elapsed();
        total_secs += dt.as_secs_f64();
        total_ops += pairs.len() * 2;
        samples_ns.push(dt.as_nanos() as f64 / (pairs.len() as f64));
    }
    samples_ns.sort_by(|a, b| a.total_cmp(b));
    let pct = |p: f64| -> f64 {
        let idx = ((samples_ns.len() as f64) * p) as usize;
        samples_ns[idx.min(samples_ns.len() - 1)]
    };
    let mean_ns = samples_ns.iter().sum::<f64>() / (samples_ns.len() as f64);

    BenchStats {
        name: "venue_replay_v3_replace_pair (2x decode+apply)",
        ops_per_iter: 2,
        p50_ns: pct(0.50),
        p95_ns: pct(0.95),
        p99_ns: pct(0.99),
        p999_ns: pct(0.999),
        mean_ns,
        ops_per_sec: (total_ops as f64) / total_secs,
    }
}

fn bench_hot_read_lookup() -> BenchStats {
    let mut reg =
        VenueRegistry::try_new(RegistryConfig::for_orders(10_000, [0x77; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"AAPL").expect("inst");
    let px = Price::try_new(15_000, 2).expect("px");
    let qty = Qty::try_new(100, 0).expect("qty");
    let mut ids = Vec::with_capacity(4096);
    for i in 1u64..=4096 {
        let bytes = i.to_le_bytes();
        let cl = ClOrdId::try_new(&bytes).expect("cl");
        let _ = reg
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cl,
                    report_exec_id: ExecId::try_new(&bytes).expect("re"),
                    instrument_id: inst,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    exec_inst: ExecInstFlags::NONE,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty,
                    limit_px: Some(px),
                    stop_px: None,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    expire_at: None,
                    user_data: UserData(i),
                    ts: Timestamp(i),
                },
                &mut buf,
            )
            .expect("new");
        ids.push(cl);
    }

    let mut idx = 0usize;
    measure("venue_lookup_and_view (4096 live orders)", 1, || {
        let cl = ids[idx & 4095];
        idx = idx.wrapping_add(1);
        let key = reg.resolve_cl_ord_id(&cl).expect("resolve");
        let view = reg.get_order(key).expect("view");
        let _ = black_box(view.ord_status);
    })
}

fn bench_venue_4apply_no_record() -> BenchStats {
    let mut reg =
        VenueRegistry::try_new(RegistryConfig::for_orders(1024, [0x12; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"AAPL").expect("inst");
    let px = Price::try_new(15_000, 2).expect("px");
    let qty = Qty::try_new(100, 0).expect("qty");
    let nz_qty = NonZeroQty::try_new(100, 0).expect("nz");
    let mut seq = 0u64;

    measure("venue_4apply_no_record (apply_no_record)", 4, || {
        seq += 1;
        let id_bytes = seq.to_le_bytes();
        let cl = ClOrdId::try_new(&id_bytes).expect("cl");
        let eid = ExecId::try_new(&id_bytes).expect("eid");
        let vid = VenueOrderId::try_new(&id_bytes).expect("vid");

        let new_in = VenueInput::ClientNewOrder {
            cl_ord_id: cl,
            report_exec_id: eid,
            instrument_id: inst,
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            exec_inst: ExecInstFlags::NONE,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty,
            limit_px: Some(px),
            stop_px: None,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            expire_at: None,
            user_data: UserData(seq),
            ts: Timestamp(seq),
        };
        let key = reg
            .apply_no_record(&new_in, &mut buf)
            .expect("new")
            .key
            .expect("key");

        let ack_in = VenueInput::EngineAcceptNew {
            key,
            exec_id: eid,
            venue_order_id: vid,
            ts: Timestamp(seq),
        };
        let _ = reg.apply_no_record(&ack_in, &mut buf).expect("ack");

        let fill_in = VenueInput::EngineFill {
            key,
            exec_id: eid,
            last_qty: nz_qty,
            last_px: px,
            ts: Timestamp(seq),
        };
        let _ = reg.apply_no_record(&fill_in, &mut buf).expect("fill");

        let purge_in = VenueInput::VenuePurge {
            key,
            confirm_discard_history: true,
            ts: Timestamp(seq),
        };
        let res = reg.apply_no_record(&purge_in, &mut buf).expect("purge");
        let _ = black_box(res);
    })
}

fn bench_client_4apply_no_record() -> BenchStats {
    let mut reg =
        ClientRegistry::try_new(RegistryConfig::for_orders(1024, [0x23; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"MSFT").expect("inst");
    let px = Price::try_new(35_000, 2).expect("px");
    let nz_qty = NonZeroQty::try_new(100, 0).expect("nz");
    let mut seq = 0u64;

    measure("client_4apply_no_record (apply_no_record)", 4, || {
        seq += 1;
        let id_bytes = seq.to_le_bytes();
        let cl = ClOrdId::try_new(&id_bytes).expect("cl");
        let eid = ExecId::try_new(&id_bytes).expect("eid");
        let vid = VenueOrderId::try_new(&id_bytes).expect("vid");

        let send_in = ClientInput::SendNew {
            cl_ord_id: cl,
            instrument_id: inst,
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            exec_inst: ExecInstFlags::NONE,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty,
            limit_px: Some(px),
            stop_px: None,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            expire_at: None,
            user_data: UserData(seq),
            ts: Timestamp(seq),
        };
        let key = reg
            .apply_no_record(&send_in, &mut buf)
            .expect("send")
            .key
            .expect("key");

        let ack_in = ClientInput::OnAckNew {
            target: OrderRef::Key(key),
            cl_ord_id: Some(cl),
            venue_order_id: Some(vid),
            obs_boundary: None,
            ts: Timestamp(seq),
        };
        let _ = reg.apply_no_record(&ack_in, &mut buf).expect("ack");

        let exec_in = ClientInput::OnExecution {
            target: OrderRef::Key(key),
            cl_ord_id: Some(cl),
            venue_order_id: Some(vid),
            obs_boundary: None,
            exec_id: eid,
            last_qty: nz_qty,
            last_px: px,
            reported_cum: Some(Qty::try_new(100, 0).expect("q")),
            reported_leaves: Some(Qty::ZERO),
            reported_avg_px: Some(px),
            reported_status: None,
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(seq),
        };
        let _ = reg.apply_no_record(&exec_in, &mut buf).expect("exec");

        let purge_in = ClientInput::ClientPurge {
            key,
            confirm_discard_history: true,
            ts: Timestamp(seq),
        };
        let res = reg.apply_no_record(&purge_in, &mut buf).expect("purge");
        let _ = black_box(res);
    })
}

fn make_id(prefix: u8, n: u64) -> ExtId {
    let mut buf = [0u8; 24];
    buf[0] = prefix;
    buf[1] = b'-';
    let mut x = n;
    let mut len = 2usize;
    let mut digits = [0u8; 20];
    let mut dlen = 0usize;
    loop {
        digits[dlen] = b'0' + (x % 10) as u8;
        dlen += 1;
        x /= 10;
        if x == 0 {
            break;
        }
    }
    for i in (0..dlen).rev() {
        buf[len] = digits[i];
        len += 1;
    }
    ExtId::try_from_bytes(&buf[..len]).expect("id")
}

fn bench_venue_large_population_random_access() -> BenchStats {
    const LIVE: usize = 10_000;
    let mut cfg = RegistryConfig::for_orders(LIVE as u32 + 64, [0x71; 16]);
    cfg.allow_venue_ledger_eviction = true;
    let mut reg = VenueRegistry::try_new(cfg).expect("venue");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"ES-202606").expect("inst");
    let qty = Qty::try_new(100, 0).expect("qty");
    let nz_qty = NonZeroQty::try_new(100, 0).expect("nz_qty");
    let px = Price::try_new(500_000, 2).expect("px");

    let mut keys = Vec::with_capacity(LIVE);
    let mut seq = 1u64;
    for _ in 0..LIVE {
        let cl = ClOrdId::from_ext_id(make_id(b'C', seq));
        let rej = ExecId::from_ext_id(make_id(b'R', seq));
        let ack_ex = ExecId::from_ext_id(make_id(b'A', seq));
        let vid = VenueOrderId::from_ext_id(make_id(b'V', seq));
        let k = reg
            .apply_ref(
                &VenueInput::ClientNewOrder {
                    cl_ord_id: cl,
                    instrument_id: inst,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    exec_inst: ExecInstFlags::NONE,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty,
                    limit_px: Some(px),
                    stop_px: None,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    expire_at: None,
                    user_data: UserData(seq),
                    report_exec_id: rej,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("new")
            .key
            .expect("key");
        let _ = reg
            .apply_ref(
                &VenueInput::EngineAcceptNew {
                    key: k,
                    exec_id: ack_ex,
                    venue_order_id: vid,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("ack");
        keys.push(k);
        seq += 1;
    }

    let mut rng = 0x9E37_79B9_7F4A_7C15u64;
    measure("Venue 10k-live random (fill+purge+new+ack)", 4, || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let idx = (rng as usize) % LIVE;
        let k = keys[idx];
        seq += 1;

        let _ = reg
            .apply_ref(
                &VenueInput::EngineFill {
                    key: k,
                    exec_id: ExecId::from_ext_id(make_id(b'F', seq)),
                    last_qty: nz_qty,
                    last_px: px,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("fill");
        let _ = reg
            .apply_ref(
                &VenueInput::VenuePurge {
                    key: k,
                    confirm_discard_history: true,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("purge");
        let new_k = reg
            .apply_ref(
                &VenueInput::ClientNewOrder {
                    cl_ord_id: ClOrdId::from_ext_id(make_id(b'C', seq)),
                    instrument_id: inst,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    exec_inst: ExecInstFlags::NONE,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty,
                    limit_px: Some(px),
                    stop_px: None,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    expire_at: None,
                    user_data: UserData(seq),
                    report_exec_id: ExecId::from_ext_id(make_id(b'R', seq)),
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("new")
            .key
            .expect("key");
        let res = reg
            .apply_ref(
                &VenueInput::EngineAcceptNew {
                    key: new_k,
                    exec_id: ExecId::from_ext_id(make_id(b'A', seq)),
                    venue_order_id: VenueOrderId::from_ext_id(make_id(b'V', seq)),
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("ack");
        keys[idx] = new_k;
        let _ = black_box(res);
    })
}

fn main() {
    let results = [
        bench_venue_4apply_lifecycle(),
        bench_venue_4apply_no_record(),
        bench_client_4apply_lifecycle(),
        bench_client_4apply_no_record(),
        bench_venue_replace_churn(),
        bench_venue_10_partial_fills_vwap(),
        bench_replay_v3_replace_cycle(),
        bench_hot_read_lookup(),
        bench_venue_large_population_random_access(),
    ];

    println!(
        "{:<54} | {:>9} | {:>9} | {:>9} | {:>9} | {:>12} | {:>13}",
        "Workload", "p50 (ns)", "p95 (ns)", "p99 (ns)", "p99.9(ns)", "per-op (ns)", "throughput"
    );
    println!("{}", "-".repeat(128));
    for r in &results {
        let per_op_ns = r.p50_ns / (r.ops_per_iter as f64);
        println!(
            "{:<54} | {:>9.1} | {:>9.1} | {:>9.1} | {:>9.1} | {:>12.1} | {:>9.2} M/s",
            r.name,
            r.p50_ns,
            r.p95_ns,
            r.p99_ns,
            r.p999_ns,
            per_op_ns,
            r.ops_per_sec / 1_000_000.0,
        );
        let _ = r.mean_ns;
    }
}
