//! Simulated Market Tape 2: High-Volume Multi-Symbol Churn & Slab Generation Reuse.
//!
//! Streams 240 orders across 8 instruments through a compact 32-slot `VenueRegistry`
//! (forcing 8+ full slab slot reuse generations), mixing Limit, Market, Stop, and
//! StopLimit orders, replaces, partial fills, busts, expirations, cancels, and purges.
//! Every single step verifies `check_invariants()`, and the full binary tape (~1,200+
//! records) is replayed into a fresh registry to prove bit-for-bit determinism.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{VenueTape, cl_id, exec_id, inst_id, nz_qty, px, qty, venue_id};

fn main() {
    println!("=== Simulated Market Tape 2: High-Volume Churn (240 Orders / 32-Slot Slab) ===");
    let cfg = RegistryConfig::for_orders(32, [0x51; 16]);
    let mut tape = VenueTape::new(cfg);

    let symbols = [
        "AAPL", "MSFT", "NVDA", "TSLA", "SPY", "QQQ", "BTC-USD", "ES-FUT",
    ];
    let mut ts = 1_000u64;
    let mut seen_generations = 0u32;
    let mut active_wave: Vec<OrderKey> = Vec::new();

    // 8 waves × 30 orders = 240 orders on a 32-slot slab!
    for wave in 0..8u32 {
        active_wave.clear();
        for i in 0..30u32 {
            let id = wave * 30 + i;
            let sym = symbols[(id as usize) % symbols.len()];
            let side = if id % 2 == 0 { Side::Buy } else { Side::Sell };
            let ot = match id % 4 {
                0 => OrdType::Limit,
                1 => OrdType::Market,
                2 => OrdType::Stop,
                _ => OrdType::StopLimit,
            };
            let tif = match id % 5 {
                0 => TimeInForce::Day,
                1 => TimeInForce::Gtc,
                2 => TimeInForce::Gtd,
                3 => TimeInForce::Ioc,
                _ => TimeInForce::Fok,
            };
            let lpx =
                matches!(ot, OrdType::Limit | OrdType::StopLimit).then(|| px(100_00 + i as i64, 2));
            let spx =
                matches!(ot, OrdType::Stop | OrdType::StopLimit).then(|| px(99_50 + i as i64, 2));
            let exp = tif.requires_expire_at().then(|| Timestamp(ts + 50_000));

            ts += 5;
            let (r, _) = tape.expect_ok(
                &format!("w{wave}_o{i}_new"),
                VenueInput::ClientNewOrder {
                    cl_ord_id: cl_id(&format!("HV-{id}")),
                    report_exec_id: exec_id(&format!("HVR-{id}")),
                    instrument_id: inst_id(sym),
                    side,
                    ord_type: ot,
                    tif,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: qty(20, 0),
                    limit_px: lpx,
                    stop_px: spx,
                    expire_at: exp,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(u64::from(id)),
                    ts: Timestamp(ts),
                },
                Outcome::Applied,
            );
            let key = r.key.unwrap();
            if key.generation() > 1 {
                seen_generations += 1;
            }

            ts += 5;
            tape.expect_ok(
                &format!("w{wave}_o{i}_ack"),
                VenueInput::EngineAcceptNew {
                    key,
                    exec_id: exec_id(&format!("HVA-{id}")),
                    venue_order_id: venue_id(&format!("HVV-{id}")),
                    ts: Timestamp(ts),
                },
                Outcome::Applied,
            );

            if matches!(ot, OrdType::Stop | OrdType::StopLimit) {
                ts += 5;
                tape.expect_ok(
                    &format!("w{wave}_o{i}_trig"),
                    VenueInput::EngineTriggerStop {
                        key,
                        exec_id: None,
                        triggered_stop_px: None,
                        activated_limit_px: None,
                        ts: Timestamp(ts),
                    },
                    Outcome::Applied,
                );
            }

            // Route each order through a different terminal lifecycle!
            match id % 4 {
                0 => {
                    // Replace -> 2 partial fills -> Filled
                    ts += 5;
                    tape.expect_ok(
                        &format!("w{wave}_o{i}_rep_req"),
                        VenueInput::ClientReplaceRequest {
                            cl_ord_id: cl_id(&format!("HV-{id}-R")),
                            orig_cl_ord_id: cl_id(&format!("HV-{id}")),
                            report_exec_id: exec_id(&format!("HVRR-{id}")),
                            new_qty: qty(20, 0),
                            new_limit_px: FieldUpdate::from_option(
                                lpx.map(|p| px(p.mantissa() + 10, 2)),
                            ),
                            new_stop_px: FieldUpdate::from_option(spx),
                            new_expire_at: FieldUpdate::from_option(exp),
                            new_display_qty: FieldUpdate::Keep,
                            new_min_qty: FieldUpdate::Keep,
                            new_price_spec: FieldUpdate::Keep,
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                    ts += 5;
                    tape.expect_ok(
                        &format!("w{wave}_o{i}_rep_acc"),
                        VenueInput::EngineAcceptReplace {
                            key,
                            exec_id: exec_id(&format!("HVRA-{id}")),
                            req_cl_ord_id: cl_id(&format!("HV-{id}-R")),
                            new_venue_order_id: None,
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                    ts += 5;
                    tape.expect_ok(
                        &format!("w{wave}_o{i}_f1"),
                        VenueInput::EngineFill {
                            key,
                            exec_id: exec_id(&format!("HVF1-{id}")),
                            last_qty: nz_qty(8, 0),
                            last_px: px(100_00, 2),
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                    ts += 5;
                    tape.expect_ok(
                        &format!("w{wave}_o{i}_f2"),
                        VenueInput::EngineFill {
                            key,
                            exec_id: exec_id(&format!("HVF2-{id}")),
                            last_qty: nz_qty(12, 0),
                            last_px: px(100_10, 2),
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                }
                1 => {
                    // Full fill -> Bust (reopen = false -> Canceled)
                    ts += 5;
                    tape.expect_ok(
                        &format!("w{wave}_o{i}_full"),
                        VenueInput::EngineFill {
                            key,
                            exec_id: exec_id(&format!("HVFF-{id}")),
                            last_qty: nz_qty(20, 0),
                            last_px: px(100_25, 2),
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                    ts += 5;
                    tape.expect_ok(
                        &format!("w{wave}_o{i}_bust"),
                        VenueInput::EngineBust {
                            key,
                            exec_id: exec_id(&format!("HVB-{id}")),
                            exec_ref_id: exec_id(&format!("HVFF-{id}")),
                            reopen: false,
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                }
                2 => {
                    // Unsolicited cancel
                    ts += 5;
                    tape.expect_ok(
                        &format!("w{wave}_o{i}_cxl"),
                        VenueInput::EngineAcceptCancel {
                            key,
                            exec_id: exec_id(&format!("HVC-{id}")),
                            req_cl_ord_id: None,
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                }
                _ => {
                    // EngineExpire
                    ts += 5;
                    tape.expect_ok(
                        &format!("w{wave}_o{i}_exp"),
                        VenueInput::EngineExpire {
                            key,
                            exec_id: exec_id(&format!("HVE-{id}")),
                            expected_deadline_rev: None,
                            ts: Timestamp(ts),
                        },
                        Outcome::Applied,
                    );
                }
            }
            active_wave.push(key);
        }

        // Purge the entire wave except the very last wave (so we can compare live views after replay!).
        if wave < 7 {
            for (idx, &k) in active_wave.iter().enumerate() {
                ts += 1;
                tape.expect_ok(
                    &format!("w{wave}_purge_{idx}"),
                    VenueInput::VenuePurge {
                        key: k,
                        confirm_discard_history: true,
                        ts: Timestamp(ts),
                    },
                    Outcome::Applied,
                );
            }
            assert_eq!(tape.reg.iter_orders().count(), 0);
        }
    }

    assert!(
        seen_generations >= 200,
        "expected >= 200 reused slab generations, saw {seen_generations}"
    );
    assert_eq!(tape.reg.iter_orders().count(), 30);

    tape.verify_replay(&active_wave);
    println!(
        "PASS: 240 orders churned across 32 slots ({} reused generations, {} binary tape records replayed identically).",
        seen_generations,
        tape.entries.len()
    );
}
