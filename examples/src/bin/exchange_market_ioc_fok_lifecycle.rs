//! Exchange Use Case 3: Market, IOC & FOK Aggressive Execution Lifecycles.
//!
//! Covers `Market` (`Ioc`/`Fok`/`Day`), `Limit` `Ioc` partial fill + immediate
//! remainder cancel, `Fok` multi-print full fill vs refusal of partial cancel/expire,
//! and zero-fill IOC/FOK cancellation.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{VenueTape, cl_id, exec_id, inst_id, nz_qty, px, qty, venue_id};

fn main() {
    println!("=== Exchange Example 3: Market, IOC & FOK Aggressive Lifecycles ===");
    let mut tape = VenueTape::new(RegistryConfig::for_orders(16, [0x31; 16]));
    let mut live = Vec::new();

    // 1. Limit IOC: partial fill (30/100) then immediate unsolicited cancel of remainder (70).
    let (r1, _) = tape.expect_ok(
        "ioc_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("IOC-1"),
            report_exec_id: exec_id("R-IOC-1"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Ioc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(100, 0),
            limit_px: Some(px(190_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(1),
            ts: Timestamp(100),
        },
        Outcome::Applied,
    );
    let k_ioc = r1.key.unwrap();
    tape.expect_ok(
        "ioc_ack",
        VenueInput::EngineAcceptNew {
            key: k_ioc,
            exec_id: exec_id("A-IOC-1"),
            venue_order_id: venue_id("V-IOC-1"),
            ts: Timestamp(101),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "ioc_part_fill",
        VenueInput::EngineFill {
            key: k_ioc,
            exec_id: exec_id("F-IOC-1"),
            last_qty: nz_qty(30, 0),
            last_px: px(189_90, 2),
            ts: Timestamp(102),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "ioc_cancel_remainder",
        VenueInput::EngineAcceptCancel {
            key: k_ioc,
            exec_id: exec_id("C-IOC-1"),
            req_cl_ord_id: None,
            ts: Timestamp(103),
        },
        Outcome::Applied,
    );
    let v_ioc = tape.reg.get_order(k_ioc).unwrap();
    assert_eq!(v_ioc.ord_status, OrdStatus::Canceled);
    assert_eq!(v_ioc.cum_executed.mantissa(), 30);
    assert_eq!(v_ioc.leaves_qty.mantissa(), 0);
    live.push(k_ioc);

    // 2. Market FOK: zero-fill immediate cancel IS allowed!
    let (r2, _) = tape.expect_ok(
        "fok_zero_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("FOK-ZERO"),
            report_exec_id: exec_id("R-FOK-Z"),
            instrument_id: inst_id("AAPL"),
            side: Side::Sell,
            ord_type: OrdType::Market,
            tif: TimeInForce::Fok,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(50, 0),
            limit_px: None,
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(2),
            ts: Timestamp(200),
        },
        Outcome::Applied,
    );
    let k_fok_z = r2.key.unwrap();
    tape.expect_ok(
        "fok_zero_ack",
        VenueInput::EngineAcceptNew {
            key: k_fok_z,
            exec_id: exec_id("A-FOK-Z"),
            venue_order_id: venue_id("V-FOK-Z"),
            ts: Timestamp(201),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "fok_zero_cancel_ok",
        VenueInput::EngineAcceptCancel {
            key: k_fok_z,
            exec_id: exec_id("C-FOK-Z"),
            req_cl_ord_id: None,
            ts: Timestamp(202),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k_fok_z).unwrap().ord_status,
        OrdStatus::Canceled
    );
    live.push(k_fok_z);

    // 3. Limit FOK: multi-print match (3 counterparties: 20 + 30 + 50 = 100).
    //    Partial closure refused mid-match, full multi-print fill succeeds!
    let (r3, _) = tape.expect_ok(
        "fok_multi_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("FOK-MULTI"),
            report_exec_id: exec_id("R-FOK-M"),
            instrument_id: inst_id("MSFT"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Fok,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(100, 0),
            limit_px: Some(px(410_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(3),
            ts: Timestamp(300),
        },
        Outcome::Applied,
    );
    let k_fok_m = r3.key.unwrap();
    tape.expect_ok(
        "fok_multi_ack",
        VenueInput::EngineAcceptNew {
            key: k_fok_m,
            exec_id: exec_id("A-FOK-M"),
            venue_order_id: venue_id("V-FOK-M"),
            ts: Timestamp(301),
        },
        Outcome::Applied,
    );
    for (i, (q, p)) in [(20, 409_80), (30, 409_90), (50, 410_00)]
        .into_iter()
        .enumerate()
    {
        tape.expect_ok(
            &format!("fok_print_{i}"),
            VenueInput::EngineFill {
                key: k_fok_m,
                exec_id: exec_id(&format!("F-FOK-M-{i}")),
                last_qty: nz_qty(q, 0),
                last_px: px(p, 2),
                ts: Timestamp(302 + i as u64),
            },
            Outcome::Applied,
        );
        if i < 2 {
            let err = tape.expect_err(
                &format!("fok_refuse_partial_close_{i}"),
                VenueInput::EngineAcceptCancel {
                    key: k_fok_m,
                    exec_id: exec_id(&format!("BAD-C-{i}")),
                    req_cl_ord_id: None,
                    ts: Timestamp(310 + i as u64),
                },
            );
            assert!(matches!(
                err,
                OrdstateError::Transition(TransitionError::FokPartialClosure)
            ));
        }
    }
    let v_fok = tape.reg.get_order(k_fok_m).unwrap();
    assert_eq!(v_fok.ord_status, OrdStatus::Filled);
    assert_eq!(v_fok.cum_executed.mantissa(), 100);
    live.push(k_fok_m);

    tape.verify_replay(&live);
    println!(
        "PASS: Market, IOC & FOK lifecycles verified ({} tape records replayed).",
        tape.entries.len()
    );
}
