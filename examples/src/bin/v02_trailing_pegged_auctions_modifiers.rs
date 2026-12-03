//! Example 17: v0.2.0 order types, auction TIFs, execution modifiers, `EngineRestate`,
//! and deferred tri-state replace resolution with full simulated tape replay.

use ordstate_core::prelude::*;
use ordstate_examples::tape::{VenueTape, cl_id, exec_id, inst_id, nz_qty, px, qty, venue_id};

fn main() {
    let mut tape = VenueTape::new(RegistryConfig::for_orders(16, [0x20; 16]));

    // 1. Auction TIFs: AtTheOpen (OPG) & AtTheClose (CLO) with optional effective expire_at.
    let (r_opg, _) = tape.expect_ok(
        "auction_opg_limit",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("OPG-1"),
            report_exec_id: exec_id("R-OPG"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::AtTheOpen,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(100, 0),
            limit_px: Some(px(15_000, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(1),
            ts: Timestamp(10),
        },
        Outcome::Applied,
    );
    let k_opg = r_opg.key.expect("opg key");
    let _ = tape.expect_ok(
        "opg_accept",
        VenueInput::EngineAcceptNew {
            key: k_opg,
            exec_id: exec_id("A-OPG"),
            venue_order_id: venue_id("V-OPG"),
            ts: Timestamp(11),
        },
        Outcome::Applied,
    );

    // 2. Pegged order with POST_ONLY + iceberg display_qty + min_qty + midpoint offset.
    let (r_peg, _) = tape.expect_ok(
        "pegged_midpoint_post_only_iceberg",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("PEG-1"),
            report_exec_id: exec_id("R-PEG"),
            instrument_id: inst_id("MSFT"),
            side: Side::Buy,
            ord_type: OrdType::Pegged,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(500, 0),
            limit_px: Some(px(41_000, 2)), // cap price
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
            display_qty: Some(qty(50, 0)),
            min_qty: Some(qty(10, 0)),
            price_spec: PriceSpec::Peg(PegSpec {
                ref_price: PegRefPrice::Midpoint,
                offset: Some(px(-5, 2)),
            }),
            user_data: UserData(2),
            ts: Timestamp(20),
        },
        Outcome::Applied,
    );
    let k_peg = r_peg.key.expect("peg key");
    let _ = tape.expect_ok(
        "peg_accept",
        VenueInput::EngineAcceptNew {
            key: k_peg,
            exec_id: exec_id("A-PEG"),
            venue_order_id: venue_id("V-PEG"),
            ts: Timestamp(21),
        },
        Outcome::Applied,
    );

    // Clear display_qty, min_qty, and cap limit_px via tri-state FieldUpdate::Clear.
    let _ = tape.expect_ok(
        "peg_replace_clear_modifiers",
        VenueInput::ClientReplaceRequest {
            cl_ord_id: cl_id("PEG-2"),
            orig_cl_ord_id: cl_id("PEG-1"),
            report_exec_id: exec_id("RR-PEG2"),
            new_qty: qty(500, 0),
            new_limit_px: FieldUpdate::Clear, // remove cap
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Keep,
            new_display_qty: FieldUpdate::Clear,
            new_min_qty: FieldUpdate::Clear,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(22),
        },
        Outcome::Applied,
    );
    let _ = tape.expect_ok(
        "peg_accept_replace",
        VenueInput::EngineAcceptReplace {
            key: k_peg,
            exec_id: exec_id("AR-PEG2"),
            req_cl_ord_id: cl_id("PEG-2"),
            new_venue_order_id: None,
            ts: Timestamp(23),
        },
        Outcome::Applied,
    );
    let v_peg = tape.reg.get_order(k_peg).expect("peg view");
    assert_eq!(v_peg.limit_px, None);
    assert_eq!(v_peg.display_qty, None);
    assert_eq!(v_peg.min_qty, None);

    // 3. TrailingStopLimit with EngineRestate (A -> B -> A stale rejection) + Trigger + Fill.
    let (r_tsl, _) = tape.expect_ok(
        "trailing_stop_limit_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("TSL-1"),
            report_exec_id: exec_id("R-TSL"),
            instrument_id: inst_id("NVDA"),
            side: Side::Sell,
            ord_type: OrdType::TrailingStopLimit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(100, 0),
            limit_px: None,
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::Trail(TrailSpec {
                offset: TrailOffset::Bps(150),
                limit_offset: Some(px(-25, 2)),
            }),
            user_data: UserData(3),
            ts: Timestamp(30),
        },
        Outcome::Applied,
    );
    let k_tsl = r_tsl.key.expect("tsl key");
    let _ = tape.expect_ok(
        "tsl_accept",
        VenueInput::EngineAcceptNew {
            key: k_tsl,
            exec_id: exec_id("A-TSL"),
            venue_order_id: venue_id("V-TSL"),
            ts: Timestamp(31),
        },
        Outcome::Applied,
    );
    let _ = tape.expect_ok(
        "tsl_restate_rev1",
        VenueInput::EngineRestate {
            key: k_tsl,
            exec_id: exec_id("RS-1"),
            reason: ExecRestatementReason::BrokerOption,
            restate_rev: 1,
            new_stop_px: px(12_000, 2),
            ts: Timestamp(32),
        },
        Outcome::Applied,
    );
    let _ = tape.expect_ok(
        "tsl_restate_rev2",
        VenueInput::EngineRestate {
            key: k_tsl,
            exec_id: exec_id("RS-2"),
            reason: ExecRestatementReason::BrokerOption,
            restate_rev: 2,
            new_stop_px: px(12_500, 2),
            ts: Timestamp(33),
        },
        Outcome::Applied,
    );
    // Out-of-order retry of rev=1 must be Ignored(Stale) without regressing stop_px!
    let _ = tape.expect_ok(
        "tsl_restate_rev1_stale",
        VenueInput::EngineRestate {
            key: k_tsl,
            exec_id: exec_id("RS-1"),
            reason: ExecRestatementReason::BrokerOption,
            restate_rev: 1,
            new_stop_px: px(12_000, 2),
            ts: Timestamp(34),
        },
        Outcome::Ignored(IgnoreReason::Stale),
    );
    assert_eq!(
        tape.reg.get_order(k_tsl).expect("tsl").stop_px,
        Some(px(12_500, 2))
    );

    // Trigger with activated_limit_px and fill completely.
    let _ = tape.expect_ok(
        "tsl_trigger",
        VenueInput::EngineTriggerStop {
            key: k_tsl,
            exec_id: Some(exec_id("TRIG-TSL")),
            triggered_stop_px: Some(px(12_500, 2)),
            activated_limit_px: Some(px(12_475, 2)),
            ts: Timestamp(35),
        },
        Outcome::Applied,
    );
    let _ = tape.expect_ok(
        "tsl_fill",
        VenueInput::EngineFill {
            key: k_tsl,
            exec_id: exec_id("F-TSL"),
            last_qty: nz_qty(100, 0),
            last_px: px(12_480, 2),
            ts: Timestamp(36),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k_tsl).expect("tsl").ord_status,
        OrdStatus::Filled
    );

    tape.verify_replay(&[k_opg, k_peg, k_tsl]);
    println!("v02_trailing_pegged_auctions_modifiers OK (replay verified)");
}
