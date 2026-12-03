//! Exchange Use Case 5: Options Package Combos (Signed Negative/Zero/Positive Prices).
//!
//! Models multi-leg options structures (vertical credit spread, iron condor,
//! zero-cost collar) as single package orders with signed fixed-point net prices,
//! replaces that cross zero (credit -> debit), multi-fill exact `i128` notional,
//! and post-trade bust/correction on negative-price executions.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{VenueTape, cl_id, exec_id, inst_id, nz_qty, px, qty, venue_id};

fn main() {
    println!(
        "=== Exchange Example 5: Options Package Combos (Negative/Zero/Positive Net Prices) ==="
    );
    let mut tape = VenueTape::new(RegistryConfig::for_orders(16, [0x33; 16]));

    // 1. Iron Condor credit spread at -2.40, replaced across zero to +0.10, filled in 2 prints (-1.00 and +0.20 -> avg -0.40).
    let (r1, _) = tape.expect_ok(
        "ic_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("IC-1"),
            report_exec_id: exec_id("R-IC-1"),
            instrument_id: inst_id("SPX-IC-20261218-5500P-5600P-5900C-6000C"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Day,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(10, 0),
            limit_px: Some(px(-2_40, 2)),
            stop_px: None,
            expire_at: Some(Timestamp(50_000)),
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(501),
            ts: Timestamp(100),
        },
        Outcome::Applied,
    );
    let k1 = r1.key.unwrap();
    tape.expect_ok(
        "ic_ack",
        VenueInput::EngineAcceptNew {
            key: k1,
            exec_id: exec_id("A-IC-1"),
            venue_order_id: venue_id("V-IC-1"),
            ts: Timestamp(110),
        },
        Outcome::Applied,
    );

    // Replace net limit price from -2.40 -> +0.10 (crosses zero!).
    tape.expect_ok(
        "ic_rep_req",
        VenueInput::ClientReplaceRequest {
            cl_ord_id: cl_id("IC-2"),
            orig_cl_ord_id: cl_id("IC-1"),
            report_exec_id: exec_id("RR-IC-2"),
            new_qty: qty(10, 0),
            new_limit_px: FieldUpdate::Set(px(10, 2)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Set(Timestamp(50_000)),
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(120),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "ic_rep_acc",
        VenueInput::EngineAcceptReplace {
            key: k1,
            exec_id: exec_id("AR-IC-2"),
            req_cl_ord_id: cl_id("IC-2"),
            new_venue_order_id: None,
            ts: Timestamp(130),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.get_order(k1).unwrap().limit_px, Some(px(10, 2)));

    // Two fills: 5 @ -1.00 and 5 @ +0.20 -> exact avg_px = (-5.00 + 1.00) / 10 = -0.40!
    tape.expect_ok(
        "ic_fill_neg",
        VenueInput::EngineFill {
            key: k1,
            exec_id: exec_id("F-IC-1"),
            last_qty: nz_qty(5, 0),
            last_px: px(-1_00, 2),
            ts: Timestamp(140),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "ic_fill_pos",
        VenueInput::EngineFill {
            key: k1,
            exec_id: exec_id("F-IC-2"),
            last_qty: nz_qty(5, 0),
            last_px: px(20, 2),
            ts: Timestamp(150),
        },
        Outcome::Applied,
    );
    let v1 = tape.reg.get_order(k1).unwrap();
    assert_eq!(v1.ord_status, OrdStatus::Filled);
    assert_eq!(v1.avg_px, Some(px(-40, 2)));

    // Correct negative-price fill (-1.00 -> -0.20) -> new avg_px = (-1.00 + 1.00) / 10 = 0.00!
    tape.expect_ok(
        "ic_correct_to_zero_avg",
        VenueInput::EngineCorrect {
            key: k1,
            exec_id: exec_id("C-IC-1"),
            exec_ref_id: exec_id("F-IC-1"),
            new_qty: nz_qty(5, 0),
            new_px: px(-20, 2),
            reopen: false,
            ts: Timestamp(160),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.get_order(k1).unwrap().avg_px, Some(px(0, 2)));

    // 2. Zero-cost collar submitted and filled at exact 0.00.
    let (r2, _) = tape.expect_ok(
        "collar_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("COLLAR-1"),
            report_exec_id: exec_id("R-COL-1"),
            instrument_id: inst_id("NDX-COLLAR-ZERO"),
            side: Side::Sell,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(4, 0),
            limit_px: Some(px(0, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(502),
            ts: Timestamp(200),
        },
        Outcome::Applied,
    );
    let k2 = r2.key.unwrap();
    tape.expect_ok(
        "collar_ack",
        VenueInput::EngineAcceptNew {
            key: k2,
            exec_id: exec_id("A-COL-1"),
            venue_order_id: venue_id("V-COL-1"),
            ts: Timestamp(210),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "collar_fill",
        VenueInput::EngineFill {
            key: k2,
            exec_id: exec_id("F-COL-1"),
            last_qty: nz_qty(4, 0),
            last_px: px(0, 2),
            ts: Timestamp(220),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.get_order(k2).unwrap().avg_px, Some(px(0, 2)));

    tape.verify_replay(&[k1, k2]);
    println!(
        "PASS: options package combos with signed negative/zero/positive prices verified ({} tape records replayed).",
        tape.entries.len()
    );
}
