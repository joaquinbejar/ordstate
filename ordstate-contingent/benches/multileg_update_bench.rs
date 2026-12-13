//! Release benchmark for [`MultiLegTracker::on_order_update`] scaling (#164).
//!
//! Measures a complete pass of changed-leg updates (one partial fill per leg) and
//! an unchanged-update control pass at 500, 1,000, 2,000, and 4,000 legs.
//! Times only the `on_order_update` loop (excluding strategy registration).

use std::hint::black_box;
use std::time::{Duration, Instant};

use ordstate_contingent::{MultiLegLegSpec, MultiLegTracker};
use ordstate_core::prelude::{
    ClOrdId, ClientInput, ClientRegistry, ExecInstFlags, InstrumentId, MAX_OUTPUTS_PER_CALL,
    NonZeroQty, OrdStatus, OrdType, OrderKey, OrderRef, OrderView, Price, PriceSpec, Qty,
    RegistryConfig, Side, TimeInForce, Timestamp, UserData, VenueOrderId,
};

fn build_template_view() -> OrderView {
    let mut reg =
        ClientRegistry::try_new(RegistryConfig::for_orders(4, [0xB4; 16])).expect("registry");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let res = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: ClOrdId::try_new(b"TMPL").expect("cl_ord_id"),
                instrument_id: InstrumentId::try_new(b"LEG").expect("inst"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(10, 0).expect("qty"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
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
        .expect("send new");
    let key = res.key.expect("key");
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: Some(VenueOrderId::try_new(b"V-TMPL").expect("vid")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");
    reg.get_order(key).expect("view")
}

fn setup_tracker(leg_count: usize) -> (MultiLegTracker, Vec<OrderKey>) {
    let mut tracker = MultiLegTracker::new();
    let inst = InstrumentId::try_new(b"SYM").expect("inst");
    let target_qty = NonZeroQty::try_new(10, 0).expect("qty");
    let mut keys = Vec::with_capacity(leg_count);
    let mut specs = Vec::with_capacity(leg_count);
    for i in 0..leg_count {
        let key = OrderKey::from_raw((1_u64 << 32) | (i as u64)).expect("order key");
        keys.push(key);
        specs.push(MultiLegLegSpec {
            order_key: key,
            instrument_id: inst,
            side: if i % 2 == 0 { Side::Buy } else { Side::Sell },
            ratio: 1,
            target_qty,
        });
    }
    let _ = tracker.register_multileg(&specs).expect("register");
    (tracker, keys)
}

fn bench_changed_pass(leg_count: usize, template: &OrderView, runs: usize) -> Duration {
    let mut partial_view = *template;
    partial_view.ord_status = OrdStatus::PartiallyFilled;
    partial_view.cum_executed = Qty::try_new(1, 0).expect("1");
    partial_view.cum_accounted = Qty::try_new(1, 0).expect("1");
    partial_view.leaves_qty = Qty::try_new(9, 0).expect("9");
    partial_view.avg_px = Some(Price::try_new(10_000, 2).expect("px"));

    let mut best = Duration::MAX;
    for _ in 0..runs {
        let (mut tracker, keys) = setup_tracker(leg_count);
        let start = Instant::now();
        let mut total_events = 0usize;
        for &key in &keys {
            let evs = tracker
                .on_order_update(key, black_box(&partial_view))
                .expect("update");
            total_events += evs.len();
        }
        let elapsed = start.elapsed();
        black_box(total_events);
        if elapsed < best {
            best = elapsed;
        }
    }
    best
}

fn bench_unchanged_pass(leg_count: usize, template: &OrderView, runs: usize) -> Duration {
    let mut unchanged_view = *template;
    unchanged_view.ord_status = OrdStatus::New;
    unchanged_view.cum_executed = Qty::try_new(0, 0).expect("0");
    unchanged_view.cum_accounted = Qty::try_new(0, 0).expect("0");
    unchanged_view.leaves_qty = Qty::try_new(10, 0).expect("10");

    let mut best = Duration::MAX;
    for _ in 0..runs {
        let (mut tracker, keys) = setup_tracker(leg_count);
        let start = Instant::now();
        let mut total_events = 0usize;
        for &key in &keys {
            let evs = tracker
                .on_order_update(key, black_box(&unchanged_view))
                .expect("update");
            total_events += evs.len();
        }
        let elapsed = start.elapsed();
        black_box(total_events);
        if elapsed < best {
            best = elapsed;
        }
    }
    best
}

fn main() {
    let template = build_template_view();
    let sizes = [500usize, 1_000, 2_000, 4_000];
    let runs = 5;

    println!("MultiLegTracker::on_order_update benchmark (best of {runs} runs):");
    println!(
        "{:>8} | {:>14} | {:>14} | {:>14}",
        "legs", "changed (ms)", "unchanged (ms)", "ns/leg (chg)"
    );
    println!("{:-<8}-+-{:-<14}-+-{:-<14}-+-{:-<14}", "", "", "", "");

    for &n in &sizes {
        let changed = bench_changed_pass(n, &template, runs);
        let unchanged = bench_unchanged_pass(n, &template, runs);
        let ns_per_leg = changed.as_nanos() as f64 / n as f64;
        println!(
            "{:>8} | {:>14.3} | {:>14.3} | {:>14.1}",
            n,
            changed.as_secs_f64() * 1_000.0,
            unchanged.as_secs_f64() * 1_000.0,
            ns_per_leg,
        );
    }
}
