//! Client Use Case 6: Multi-Broker Alias Lineage, Non-Atomic VenueOrderId Swaps,
//! CumQty Baseline Resets & ClientPurge.
//!
//! Exercises a 6-step cancel/replace chain where the broker assigns a brand-new
//! `VenueOrderId` and resets `CumQty` on every replace (`resets_cum_baseline = true`),
//! while executions arrive referencing historical aliases, ending with `ClientPurge`.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{
    ClientTape, cl_id, exec_id, inst_id, nz_qty, obs, px, qty, venue_id,
};

fn main() {
    println!("=== Client Example 6: Multi-Broker Alias Lineage, Swaps & CumQty Resets ===");
    let mut cfg = RegistryConfig::for_orders(16, [0x44; 16]);
    cfg.max_aliases_per_order = 8;
    let mut tape = ClientTape::new(cfg);

    let (r1, _) = tape.expect_ok(
        "mb_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("MB-0"),
            instrument_id: inst_id("SPY-OPT"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Day,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(100, 0),
            limit_px: Some(px(5_00, 2)),
            stop_px: None,
            expire_at: Some(Timestamp(99_000)),
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(44),
            ts: Timestamp(100),
        },
        Outcome::Applied,
    );
    let k1 = r1.key.unwrap();
    tape.expect_ok(
        "mb_ack",
        ClientInput::OnAckNew {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("MB-0")),
            venue_order_id: Some(venue_id("VMB-0")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(110),
        },
        Outcome::Applied,
    );

    let mut seq = 1u64;
    let mut total_filled = 0i64;
    for step in 1..=6u64 {
        // Fill 10 on the current segment BEFORE replacing!
        seq += 1;
        total_filled += 10;
        let cur_cl = cl_id(&format!("MB-{}", step - 1));
        let cur_vid = venue_id(&format!("VMB-{}", step - 1));
        tape.expect_ok(
            &format!("mb_fill_{step}"),
            ClientInput::OnExecution {
                target: OrderRef::VenueOrderId(cur_vid),
                cl_ord_id: Some(cur_cl),
                venue_order_id: Some(cur_vid),
                obs_boundary: Some(obs(1, seq)),
                exec_id: exec_id(&format!("EMB-{step}")),
                last_qty: nz_qty(10, 0),
                last_px: px(5_00 + step as i64, 2),
                reported_cum: Some(qty(10, 0)), // broker resets per-segment CumQty!
                reported_leaves: Some(qty(100 - total_filled, 0)),
                reported_avg_px: None,
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: Some(ExtId::try_from_bytes(cur_vid.as_bytes()).unwrap()),
                freshness_proven: false,
                ts: Timestamp(200 + step * 10),
            },
            Outcome::Applied,
        );
        assert_eq!(
            tape.reg.get_order(k1).unwrap().cum_executed.mantissa(),
            total_filled
        );

        // Replace with a new ClOrdId + new VenueOrderId + resets_cum_baseline = true!
        let next_cl = cl_id(&format!("MB-{step}"));
        let next_vid = venue_id(&format!("VMB-{step}"));
        tape.expect_ok(
            &format!("mb_send_rep_{step}"),
            ClientInput::SendReplace {
                req_cl_ord_id: next_cl,
                target: OrderRef::Key(k1),
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Set(px(5_05 + step as i64, 2)),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Set(Timestamp(99_000)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(205 + step * 10),
            },
            Outcome::Applied,
        );
        seq += 1;
        tape.expect_ok(
            &format!("mb_on_replaced_{step}"),
            ClientInput::OnReplaced {
                target: OrderRef::VenueOrderId(cur_vid),
                cl_ord_id: Some(next_cl),
                venue_order_id: Some(cur_vid),
                obs_boundary: Some(obs(1, seq)),
                req_cl_ord_id: Some(next_cl),
                unsolicited: false,
                new_venue_order_id: Some(next_vid),
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Set(px(5_05 + step as i64, 2)),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Set(Timestamp(99_000)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: true,
                ts: Timestamp(208 + step * 10),
            },
            Outcome::Applied,
        );
        assert_eq!(tape.reg.resolve_cl_ord_id(&next_cl), Some(k1));
        assert_eq!(tape.reg.resolve_venue_order_id(&next_vid), Some(k1));
    }

    // Cancel remaining 40 and purge!
    seq += 1;
    tape.expect_ok(
        "mb_canceled",
        ClientInput::OnCanceled {
            target: OrderRef::VenueOrderId(venue_id("VMB-6")),
            cl_ord_id: Some(cl_id("MB-6")),
            venue_order_id: Some(venue_id("VMB-6")),
            obs_boundary: Some(obs(1, seq)),
            reported_cum: Some(qty(0, 0)),
            reported_leaves: Some(qty(0, 0)),
            reported_avg_px: None,
            ts: Timestamp(500),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k1).unwrap().ord_status,
        OrdStatus::Canceled
    );
    assert_eq!(tape.reg.get_order(k1).unwrap().cum_executed.mantissa(), 60);

    tape.expect_ok(
        "mb_purge",
        ClientInput::ClientPurge {
            key: k1,
            confirm_discard_history: true,
            ts: Timestamp(510),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.iter_orders().count(), 0);

    tape.verify_replay(&[]);
    println!(
        "PASS: 6-step multi-broker alias lineage, VenueOrderId swaps, baseline resets & purge verified ({} tape records replayed).",
        tape.entries.len()
    );
}
