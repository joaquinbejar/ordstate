//! Criterion benchmarks for hot-path `VenueRegistry::apply`, `ClientRegistry::apply`,
//! and alias-table churn.

use std::time::Instant;

use criterion::{Criterion, black_box, criterion_group, criterion_main};
use ordstate_core::prelude::*;

fn bench_venue_fill_and_purge(c: &mut Criterion) {
    let mut reg =
        VenueRegistry::try_new(RegistryConfig::for_orders(1024, [0x11; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"AAPL").expect("inst");
    let px = Price::try_new(15000, 2).expect("px");
    let qty = Qty::try_new(100, 0).expect("qty");
    let nz_qty = NonZeroQty::try_new(100, 0).expect("nz");
    let mut seq = 0u64;

    c.bench_function("venue_new_ack_fill_purge", |b| {
        b.iter(|| {
            seq += 1;
            let cl_bytes = seq.to_le_bytes();
            let cl = ClOrdId::try_new(&cl_bytes).expect("cl");
            let re = ExecId::try_new(&cl_bytes).expect("re");
            let k = reg
                .apply(
                    VenueInput::ClientNewOrder {
                        cl_ord_id: cl,
                        report_exec_id: re,
                        instrument_id: inst,
                        side: Side::Buy,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Gtc,
                        term_price_scale: 2,
                        term_qty_scale: 0,
                        qty,
                        limit_px: Some(px),
                        stop_px: None,
                        expire_at: None,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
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
                        key: k,
                        exec_id: re,
                        venue_order_id: VenueOrderId::try_new(&cl_bytes).expect("v"),
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("ack");

            let _ = reg
                .apply(
                    VenueInput::EngineFill {
                        key: k,
                        exec_id: re,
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
                        key: k,
                        confirm_discard_history: true,
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("purge");
            let _ = black_box(res);
        });
    });
}

fn bench_client_exec_cycle(c: &mut Criterion) {
    let mut reg =
        ClientRegistry::try_new(RegistryConfig::for_orders(1024, [0x22; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"MSFT").expect("inst");
    let px = Price::try_new(40000, 2).expect("px");
    let nz_qty = NonZeroQty::try_new(50, 0).expect("nz");
    let mut seq = 0u64;

    c.bench_function("client_send_ack_exec_purge", |b| {
        b.iter(|| {
            seq += 1;
            let id_bytes = seq.to_le_bytes();
            let cl = ClOrdId::try_new(&id_bytes).expect("cl");
            let vid = VenueOrderId::try_new(&id_bytes).expect("v");
            let eid = ExecId::try_new(&id_bytes).expect("e");
            let k = reg
                .apply(
                    ClientInput::SendNew {
                        cl_ord_id: cl,
                        instrument_id: inst,
                        side: Side::Sell,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Gtc,
                        term_price_scale: 2,
                        term_qty_scale: 0,
                        qty: nz_qty,
                        limit_px: Some(px),
                        stop_px: None,
                        expire_at: None,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        user_data: UserData(seq),
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("send")
                .key
                .expect("k");

            let _ = reg
                .apply(
                    ClientInput::OnAckNew {
                        target: OrderRef::Key(k),
                        cl_ord_id: None,
                        venue_order_id: Some(vid),
                        obs_boundary: Some(ObsBoundary::try_new(1, 1).expect("ob")),
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("ack");

            let _ = reg
                .apply(
                    ClientInput::OnExecution {
                        target: OrderRef::Key(k),
                        cl_ord_id: None,
                        venue_order_id: Some(vid),
                        obs_boundary: Some(ObsBoundary::try_new(1, 2).expect("ob")),
                        exec_id: eid,
                        last_qty: nz_qty,
                        last_px: px,
                        reported_cum: Some(nz_qty.as_qty()),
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
                        key: k,
                        confirm_discard_history: true,
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("purge");
            let _ = black_box(res);
        });
    });
}

fn bench_alias_churn(c: &mut Criterion) {
    let mut cfg = RegistryConfig::for_orders(64, [0x33; 16]);
    cfg.max_aliases = 256;
    cfg.max_aliases_per_order = 8;
    let mut reg = VenueRegistry::try_new(cfg).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"NVDA").expect("inst");
    let px = Price::try_new(12000, 2).expect("px");
    let qty = Qty::try_new(100, 0).expect("qty");

    let mut active_cl = ClOrdId::try_new(b"CHURN-0").expect("cl");
    let k = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: active_cl,
                report_exec_id: ExecId::try_new(b"CR-0").expect("re"),
                instrument_id: inst,
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty,
                limit_px: Some(px),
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
                exec_id: ExecId::try_new(b"CA-0").expect("ack"),
                venue_order_id: VenueOrderId::try_new(b"CV-0").expect("vid"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");

    let mut seq = 10u64;
    c.bench_function("venue_alias_replace_churn", |b| {
        b.iter(|| {
            seq += 1;
            let raw = seq.to_le_bytes();
            let next_cl = ClOrdId::try_new(&raw).expect("cl");
            let rep_e = ExecId::try_new(&raw).expect("re");
            let next_vid = VenueOrderId::try_new(&raw).expect("vid");
            let _ = reg
                .apply(
                    VenueInput::ClientReplaceRequest {
                        cl_ord_id: next_cl,
                        orig_cl_ord_id: active_cl,
                        report_exec_id: rep_e,
                        new_qty: qty,
                        new_limit_px: FieldUpdate::Set(px),
                        new_stop_px: FieldUpdate::Keep,
                        new_expire_at: FieldUpdate::Keep,
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("replace req");
            let res = reg
                .apply(
                    VenueInput::EngineAcceptReplace {
                        key: k,
                        exec_id: rep_e,
                        req_cl_ord_id: next_cl,
                        new_venue_order_id: Some(next_vid),
                        ts: Timestamp(seq),
                    },
                    &mut buf,
                )
                .expect("accept replace");
            active_cl = next_cl;
            let _ = black_box(res);
        });
    });
}

fn bench_p50_p99_latency_report(_c: &mut Criterion) {
    let mut reg =
        VenueRegistry::try_new(RegistryConfig::for_orders(1024, [0x44; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let inst = InstrumentId::try_new(b"AAPL").expect("inst");
    let px = Price::try_new(15000, 2).expect("px");
    let qty = Qty::try_new(100, 0).expect("qty");
    let nz_qty = NonZeroQty::try_new(100, 0).expect("nz");

    let mut samples_ns = Vec::with_capacity(10_000);
    for seq in 1u64..=10_000 {
        let raw = seq.to_le_bytes();
        let cl = ClOrdId::try_new(&raw).expect("cl");
        let re = ExecId::try_new(&raw).expect("re");
        let vid = VenueOrderId::try_new(&raw).expect("v");

        let t0 = Instant::now();
        let k = reg
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cl,
                    report_exec_id: re,
                    instrument_id: inst,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty,
                    limit_px: Some(px),
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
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
                    key: k,
                    exec_id: re,
                    venue_order_id: vid,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("ack");
        let _ = reg
            .apply(
                VenueInput::EngineFill {
                    key: k,
                    exec_id: re,
                    last_qty: nz_qty,
                    last_px: px,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("fill");
        let _ = black_box(
            reg.apply(
                VenueInput::VenuePurge {
                    key: k,
                    confirm_discard_history: true,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("purge"),
        );
        samples_ns.push(t0.elapsed().as_nanos() as u64);
    }
    samples_ns.sort_unstable();
    let p50 = samples_ns[samples_ns.len() / 2];
    let p99 = samples_ns[(samples_ns.len() * 99) / 100];
    eprintln!(
        "venue_4apply_cycle (10k samples): p50 = {p50} ns (~{} ns/apply), p99 = {p99} ns (~{} ns/apply)",
        p50 / 4,
        p99 / 4
    );

    // Client 4-apply cycle p50/p99
    let mut creg =
        ClientRegistry::try_new(RegistryConfig::for_orders(1024, [0x45; 16])).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut c_samples = Vec::with_capacity(10_000);
    for seq in 1u64..=10_000 {
        let raw = seq.to_le_bytes();
        let cl = ClOrdId::try_new(&raw).expect("cl");
        let vid = VenueOrderId::try_new(&raw).expect("v");
        let eid = ExecId::try_new(&raw).expect("e");
        let t0 = Instant::now();
        let k = creg
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cl,
                    instrument_id: inst,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: nz_qty,
                    limit_px: Some(px),
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(seq),
                    ts: Timestamp(seq),
                },
                &mut cbuf,
            )
            .expect("send")
            .key
            .expect("k");
        let _ = creg
            .apply(
                ClientInput::OnAckNew {
                    target: OrderRef::Key(k),
                    cl_ord_id: None,
                    venue_order_id: Some(vid),
                    obs_boundary: Some(ObsBoundary::try_new(1, 1).expect("ob")),
                    ts: Timestamp(seq),
                },
                &mut cbuf,
            )
            .expect("ack");
        let _ = creg
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(k),
                    cl_ord_id: None,
                    venue_order_id: Some(vid),
                    obs_boundary: Some(ObsBoundary::try_new(1, 2).expect("ob")),
                    exec_id: eid,
                    last_qty: nz_qty,
                    last_px: px,
                    reported_cum: Some(nz_qty.as_qty()),
                    reported_leaves: Some(Qty::ZERO),
                    reported_avg_px: Some(px),
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: false,
                    ts: Timestamp(seq),
                },
                &mut cbuf,
            )
            .expect("exec");
        let _ = black_box(
            creg.apply(
                ClientInput::ClientPurge {
                    key: k,
                    confirm_discard_history: true,
                    ts: Timestamp(seq),
                },
                &mut cbuf,
            )
            .expect("purge"),
        );
        c_samples.push(t0.elapsed().as_nanos() as u64);
    }
    c_samples.sort_unstable();
    let cp50 = c_samples[c_samples.len() / 2];
    let cp99 = c_samples[(c_samples.len() * 99) / 100];
    eprintln!(
        "client_4apply_cycle (10k samples): p50 = {cp50} ns (~{} ns/apply), p99 = {cp99} ns (~{} ns/apply)",
        cp50 / 4,
        cp99 / 4
    );

    // Alias replace churn p50/p99
    let mut cfg = RegistryConfig::for_orders(64, [0x46; 16]);
    cfg.max_aliases = 256;
    cfg.max_aliases_per_order = 8;
    let mut areg = VenueRegistry::try_new(cfg).expect("areg");
    let mut active_cl = ClOrdId::try_new(b"PCHURN-0").expect("cl");
    let ak = areg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: active_cl,
                report_exec_id: ExecId::try_new(b"PR-0").expect("re"),
                instrument_id: inst,
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty,
                limit_px: Some(px),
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
    let _ = areg
        .apply(
            VenueInput::EngineAcceptNew {
                key: ak,
                exec_id: ExecId::try_new(b"PA-0").expect("ack"),
                venue_order_id: VenueOrderId::try_new(b"PV-0").expect("vid"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");
    let mut a_samples = Vec::with_capacity(10_000);
    for seq in 10u64..10_010 {
        let raw = seq.to_le_bytes();
        let next_cl = ClOrdId::try_new(&raw).expect("cl");
        let rep_e = ExecId::try_new(&raw).expect("re");
        let next_vid = VenueOrderId::try_new(&raw).expect("vid");
        let t0 = Instant::now();
        let _ = areg
            .apply(
                VenueInput::ClientReplaceRequest {
                    cl_ord_id: next_cl,
                    orig_cl_ord_id: active_cl,
                    report_exec_id: rep_e,
                    new_qty: qty,
                    new_limit_px: FieldUpdate::Set(px),
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("replace req");
        let _ = black_box(
            areg.apply(
                VenueInput::EngineAcceptReplace {
                    key: ak,
                    exec_id: rep_e,
                    req_cl_ord_id: next_cl,
                    new_venue_order_id: Some(next_vid),
                    ts: Timestamp(seq),
                },
                &mut buf,
            )
            .expect("accept replace"),
        );
        a_samples.push(t0.elapsed().as_nanos() as u64);
        active_cl = next_cl;
    }
    a_samples.sort_unstable();
    let ap50 = a_samples[a_samples.len() / 2];
    let ap99 = a_samples[(a_samples.len() * 99) / 100];
    eprintln!(
        "alias_replace_churn (10k samples): p50 = {ap50} ns (~{} ns/apply), p99 = {ap99} ns (~{} ns/apply)",
        ap50 / 2,
        ap99 / 2
    );
}

criterion_group!(
    benches,
    bench_venue_fill_and_purge,
    bench_client_exec_cycle,
    bench_alias_churn,
    bench_p50_p99_latency_report
);
criterion_main!(benches);
