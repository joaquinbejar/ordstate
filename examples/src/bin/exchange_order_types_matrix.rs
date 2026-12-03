//! Exchange Use Case 1: Full Supported Order-Type & TIF Matrix + Package Combos.
//!
//! Exercises all 4 `OrdType` × 5 `TimeInForce` × 2 `Side` = 40 combinations on
//! `VenueRegistry`, plus package combos with negative/zero net prices, structural
//! validation rejections, stop-trigger guards, FOK partial-closure guards, and
//! deterministic binary tape replay.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{VenueTape, cl_id, exec_id, inst_id, nz_qty, px, qty, venue_id};

fn main() {
    run_exchange_order_types_matrix();
}

/// Runs the full Exchange Order-Types Matrix scenario.
pub fn run_exchange_order_types_matrix() {
    println!("=== Exchange Example 1: Supported Order Types & TIF Matrix ===");
    let cfg = RegistryConfig::for_orders(128, [0xA1; 16]);
    let mut tape = VenueTape::new(cfg);
    let mut ts = 1_000u64;
    let mut live_keys = Vec::new();

    let ord_types = [
        OrdType::Market,
        OrdType::Limit,
        OrdType::Stop,
        OrdType::StopLimit,
    ];
    let tifs = [
        TimeInForce::Day,
        TimeInForce::Gtc,
        TimeInForce::Gtd,
        TimeInForce::Ioc,
        TimeInForce::Fok,
    ];
    let sides = [Side::Buy, Side::Sell];

    // 1. Admit, accept, trigger (if Stop/StopLimit), and fill all 40 valid combinations.
    let mut combo_count = 0u32;
    for &ot in &ord_types {
        for &tif in &tifs {
            for &side in &sides {
                combo_count += 1;
                ts += 10;
                let cl = cl_id(&format!("M-{combo_count:02}"));
                let re = exec_id(&format!("R-{combo_count:02}"));
                let vid = venue_id(&format!("V-{combo_count:02}"));

                let limit_px = match ot {
                    OrdType::Limit | OrdType::StopLimit | OrdType::Pegged => Some(px(100_00, 2)),
                    OrdType::Market
                    | OrdType::Stop
                    | OrdType::TrailingStop
                    | OrdType::TrailingStopLimit => None,
                };
                let stop_px = match ot {
                    OrdType::Stop | OrdType::StopLimit => Some(px(99_50, 2)),
                    OrdType::Market
                    | OrdType::Limit
                    | OrdType::TrailingStop
                    | OrdType::TrailingStopLimit
                    | OrdType::Pegged => None,
                };
                let expire_at = if tif.requires_expire_at() {
                    Some(Timestamp(ts + 100_000))
                } else {
                    None
                };

                let (res, _) = tape.expect_ok(
                    &format!("new_{combo_count}"),
                    VenueInput::ClientNewOrder {
                        cl_ord_id: cl,
                        report_exec_id: re,
                        instrument_id: inst_id("AAPL"),
                        side,
                        ord_type: ot,
                        tif,
                        term_price_scale: 2,
                        term_qty_scale: 0,
                        qty: qty(10, 0),
                        limit_px,
                        stop_px,
                        expire_at,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        user_data: UserData(u64::from(combo_count)),
                        ts: Timestamp(ts),
                    },
                    Outcome::Applied,
                );
                let key = res.key.expect("order key allocated");
                assert_eq!(
                    tape.reg.get_order(key).unwrap().ord_status,
                    OrdStatus::PendingNew
                );

                ts += 10;
                tape.expect_ok(
                    &format!("ack_{combo_count}"),
                    VenueInput::EngineAcceptNew {
                        key,
                        exec_id: exec_id(&format!("A-{combo_count:02}")),
                        venue_order_id: vid,
                        ts: Timestamp(ts),
                    },
                    Outcome::Applied,
                );
                assert_eq!(tape.reg.get_order(key).unwrap().ord_status, OrdStatus::New);

                // For Stop/StopLimit, filling before trigger must fail with StopNotTriggered.
                if matches!(ot, OrdType::Stop | OrdType::StopLimit) {
                    let err = tape.expect_err(
                        &format!("untriggered_fill_{combo_count}"),
                        VenueInput::EngineFill {
                            key,
                            exec_id: exec_id(&format!("BADF-{combo_count:02}")),
                            last_qty: nz_qty(5, 0),
                            last_px: px(100_00, 2),
                            ts: Timestamp(ts + 1),
                        },
                    );
                    assert!(
                        matches!(
                            err,
                            OrdstateError::Transition(TransitionError::StopNotTriggered)
                        ),
                        "expected StopNotTriggered, got {err:?}"
                    );

                    // Trigger the stop.
                    ts += 10;
                    tape.expect_ok(
                        &format!("trigger_{combo_count}"),
                        VenueInput::EngineTriggerStop {
                            key,
                            exec_id: None,
                            triggered_stop_px: None,
                            activated_limit_px: None,
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                    assert!(tape.reg.get_order(key).unwrap().is_triggered);

                    // Replacing stop_px after trigger must emit CancelReject (not mutate).
                    ts += 10;
                    let (_, rej_outs) = tape.expect_ok(
                        &format!("post_trigger_stop_replace_{combo_count}"),
                        VenueInput::ClientReplaceRequest {
                            cl_ord_id: cl_id(&format!("MR-{combo_count:02}")),
                            orig_cl_ord_id: cl,
                            report_exec_id: exec_id(&format!("MRR-{combo_count:02}")),
                            new_qty: qty(10, 0),
                            new_limit_px: FieldUpdate::from_option(limit_px),
                            new_stop_px: FieldUpdate::Set(px(98_00, 2)),
                            new_expire_at: FieldUpdate::from_option(expire_at),
                            new_display_qty: FieldUpdate::Keep,
                            new_min_qty: FieldUpdate::Keep,
                            new_price_spec: FieldUpdate::Keep,
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                    assert!(
                        rej_outs
                            .iter()
                            .any(|o| matches!(o, VenueOutput::EmitCancelReject { .. })),
                        "post-trigger stop_px change must emit CancelReject"
                    );
                }

                // Partial fill (4), check FOK partial-closure guard, then complete fill (6).
                ts += 10;
                tape.expect_ok(
                    &format!("fill1_{combo_count}"),
                    VenueInput::EngineFill {
                        key,
                        exec_id: exec_id(&format!("F1-{combo_count:02}")),
                        last_qty: nz_qty(4, 0),
                        last_px: px(100_00, 2),
                        ts: Timestamp(ts),
                    },
                    Outcome::Applied,
                );
                assert_eq!(
                    tape.reg.get_order(key).unwrap().ord_status,
                    OrdStatus::PartiallyFilled
                );

                if tif == TimeInForce::Fok {
                    let err_cxl = tape.expect_err(
                        &format!("fok_partial_cancel_{combo_count}"),
                        VenueInput::EngineAcceptCancel {
                            key,
                            exec_id: exec_id(&format!("BAD-FC-{combo_count:02}")),
                            req_cl_ord_id: None,
                            ts: Timestamp(ts + 1),
                        },
                    );
                    assert!(matches!(
                        err_cxl,
                        OrdstateError::Transition(TransitionError::FokPartialClosure)
                    ));

                    let err_exp = tape.expect_err(
                        &format!("fok_partial_expire_{combo_count}"),
                        VenueInput::EngineExpire {
                            key,
                            exec_id: exec_id(&format!("BAD-FE-{combo_count:02}")),
                            expected_deadline_rev: None,
                            ts: Timestamp(ts + 2),
                        },
                    );
                    assert!(matches!(
                        err_exp,
                        OrdstateError::Transition(TransitionError::FokPartialClosure)
                    ));
                }

                // Overfill check: attempting to fill 7 when leaves == 6 must return Overfill.
                let err_over = tape.expect_err(
                    &format!("overfill_{combo_count}"),
                    VenueInput::EngineFill {
                        key,
                        exec_id: exec_id(&format!("BADO-{combo_count:02}")),
                        last_qty: nz_qty(7, 0),
                        last_px: px(100_00, 2),
                        ts: Timestamp(ts + 3),
                    },
                );
                assert!(matches!(
                    err_over,
                    OrdstateError::Transition(TransitionError::Overfill)
                ));

                // Remaining fill (6) -> Filled.
                ts += 10;
                tape.expect_ok(
                    &format!("fill2_{combo_count}"),
                    VenueInput::EngineFill {
                        key,
                        exec_id: exec_id(&format!("F2-{combo_count:02}")),
                        last_qty: nz_qty(6, 0),
                        last_px: px(100_50, 2),
                        ts: Timestamp(ts),
                    },
                    Outcome::Applied,
                );
                let view = tape.reg.get_order(key).unwrap();
                assert_eq!(view.ord_status, OrdStatus::Filled);
                assert_eq!(view.cum_executed.mantissa(), 10);
                assert_eq!(view.leaves_qty.mantissa(), 0);
                live_keys.push(key);
            }
        }
    }
    assert_eq!(combo_count, 40);

    // 2. Package combo orders (negative net credit price & zero net price).
    for (idx, (sym, net_px)) in [
        ("SPX-IRON-CONDOR-NEG", px(-1_25, 2)),
        ("SPX-VERT-ZERO", px(0, 2)),
    ]
    .into_iter()
    .enumerate()
    {
        ts += 10;
        let (res, _) = tape.expect_ok(
            &format!("combo_new_{idx}"),
            VenueInput::ClientNewOrder {
                cl_ord_id: cl_id(&format!("COMBO-{idx}")),
                report_exec_id: exec_id(&format!("CR-{idx}")),
                instrument_id: inst_id(sym),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(5, 0),
                limit_px: Some(net_px),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(900 + idx as u64),
                ts: Timestamp(ts),
            },
            Outcome::Applied,
        );
        let key = res.key.expect("combo key");
        ts += 10;
        tape.expect_ok(
            &format!("combo_ack_{idx}"),
            VenueInput::EngineAcceptNew {
                key,
                exec_id: exec_id(&format!("CA-{idx}")),
                venue_order_id: venue_id(&format!("CV-{idx}")),
                ts: Timestamp(ts),
            },
            Outcome::Applied,
        );
        ts += 10;
        tape.expect_ok(
            &format!("combo_fill_{idx}"),
            VenueInput::EngineFill {
                key,
                exec_id: exec_id(&format!("CF-{idx}")),
                last_qty: nz_qty(5, 0),
                last_px: net_px,
                ts: Timestamp(ts),
            },
            Outcome::Applied,
        );
        let view = tape.reg.get_order(key).unwrap();
        assert_eq!(view.ord_status, OrdStatus::Filled);
        assert_eq!(view.avg_px, Some(net_px));
        live_keys.push(key);
    }

    // 3. Structural validation rejections on ClientNewOrder (must emit Rejected report, allocate no slot).
    let before_count = tape.reg.iter_orders().count();
    let bad_orders = [
        (
            "market_with_limit_px",
            OrdType::Market,
            TimeInForce::Ioc,
            Some(px(10_00, 2)),
            None,
            None,
        ),
        (
            "limit_without_limit_px",
            OrdType::Limit,
            TimeInForce::Gtc,
            None,
            None,
            None,
        ),
        (
            "stop_without_stop_px",
            OrdType::Stop,
            TimeInForce::Gtc,
            None,
            None,
            None,
        ),
        (
            "day_without_expire_at",
            OrdType::Limit,
            TimeInForce::Day,
            Some(px(10_00, 2)),
            None,
            None,
        ),
    ];
    for (idx, (label, ot, tif, lpx, spx, exp)) in bad_orders.into_iter().enumerate() {
        ts += 10;
        let (res, outs) = tape.expect_ok(
            label,
            VenueInput::ClientNewOrder {
                cl_ord_id: cl_id(&format!("BAD-{idx}")),
                report_exec_id: exec_id(&format!("BADR-{idx}")),
                instrument_id: inst_id("AAPL"),
                side: Side::Buy,
                ord_type: ot,
                tif,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10, 0),
                limit_px: lpx,
                stop_px: spx,
                expire_at: exp,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(ts),
            },
            Outcome::Applied,
        );
        assert!(res.key.is_none(), "invalid order must not allocate a key");
        assert!(outs.iter().any(|o| matches!(
            o,
            VenueOutput::EmitExecReport {
                exec_type: ExecType::Rejected,
                ..
            }
        )));
    }
    assert_eq!(tape.reg.iter_orders().count(), before_count);

    // 4. Verify full deterministic binary tape replay!
    tape.verify_replay(&live_keys);
    println!(
        "PASS: {} combinations + 2 package combos + 4 negative validations verified ({} tape records replayed).",
        combo_count,
        tape.entries.len()
    );
}
