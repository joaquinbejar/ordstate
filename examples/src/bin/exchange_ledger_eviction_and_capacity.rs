//! Exchange Use Case 6: Ledger Eviction Policy & Alias Horizon Rotation.
//!
//! Compares `allow_venue_ledger_eviction = false` (default: rejects with
//! `LedgerCapacityExceeded` and zero mutation) vs `allow_venue_ledger_eviction = true`
//! (opt-in eviction latching `history_incomplete = true`), and exercises 10
//! sequential replaces over a bounded `max_aliases_per_order = 4` horizon.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{VenueTape, cl_id, exec_id, inst_id, nz_qty, px, qty, venue_id};

fn main() {
    println!("=== Exchange Example 6: Ledger Eviction Policy & Alias Horizon Rotation ===");

    // 1. Default strict venue ledger (allow_venue_ledger_eviction = false, max_execs_per_order = 2).
    let mut strict_cfg = RegistryConfig::for_orders(4, [0x34; 16]);
    strict_cfg.max_ledger_entries = 2;
    strict_cfg.max_execs_per_order = 2;
    strict_cfg.max_seen_reports = 2;
    strict_cfg.allow_venue_ledger_eviction = false;

    let mut strict = VenueTape::new(strict_cfg);
    let (r1, _) = strict.expect_ok(
        "strict_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("STR-1"),
            report_exec_id: exec_id("RS-1"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(10, 0),
            limit_px: Some(px(150_00, 2)),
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
    let k1 = r1.key.unwrap();
    strict.expect_ok(
        "strict_ack",
        VenueInput::EngineAcceptNew {
            key: k1,
            exec_id: exec_id("AS-1"),
            venue_order_id: venue_id("VS-1"),
            ts: Timestamp(11),
        },
        Outcome::Applied,
    );
    for i in 1..=2 {
        strict.expect_ok(
            &format!("strict_fill_{i}"),
            VenueInput::EngineFill {
                key: k1,
                exec_id: exec_id(&format!("FS-{i}")),
                last_qty: nz_qty(2, 0),
                last_px: px(150_00, 2),
                ts: Timestamp(11 + i),
            },
            Outcome::Applied,
        );
    }
    // 3rd fill exceeds max_execs_per_order = 2 -> LedgerCapacityExceeded with zero mutation!
    let err = strict.expect_err(
        "strict_fill_3_rejected",
        VenueInput::EngineFill {
            key: k1,
            exec_id: exec_id("FS-3"),
            last_qty: nz_qty(2, 0),
            last_px: px(150_00, 2),
            ts: Timestamp(14),
        },
    );
    assert!(matches!(
        err,
        OrdstateError::Storage(StorageError::LedgerCapacityExceeded { .. })
    ));
    assert_eq!(strict.reg.get_order(k1).unwrap().cum_executed.mantissa(), 4);

    // 2. Opt-in venue eviction (allow_venue_ledger_eviction = true) + 10-step alias rotation!
    let mut evict_cfg = strict_cfg;
    evict_cfg.allow_venue_ledger_eviction = true;
    let mut evict = VenueTape::new(evict_cfg);
    let (r2, _) = evict.expect_ok(
        "evict_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("EV-0"),
            report_exec_id: exec_id("RE-0"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(100, 0),
            limit_px: Some(px(150_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(2),
            ts: Timestamp(100),
        },
        Outcome::Applied,
    );
    let k2 = r2.key.unwrap();
    evict.expect_ok(
        "evict_ack",
        VenueInput::EngineAcceptNew {
            key: k2,
            exec_id: exec_id("AE-0"),
            venue_order_id: venue_id("VE-0"),
            ts: Timestamp(101),
        },
        Outcome::Applied,
    );

    // 4 fills on a 2-slot ledger -> evicts oldest and latches history_incomplete = true!
    for i in 1..=4 {
        evict.expect_ok(
            &format!("evict_fill_{i}"),
            VenueInput::EngineFill {
                key: k2,
                exec_id: exec_id(&format!("FE-{i}")),
                last_qty: nz_qty(5, 0),
                last_px: px(150_00, 2),
                ts: Timestamp(101 + i),
            },
            Outcome::Applied,
        );
    }
    let v2 = evict.reg.get_order(k2).unwrap();
    assert!(v2.history_incomplete);
    assert_eq!(v2.cum_executed.mantissa(), 20);

    // 10 sequential replaces rotating ClOrdId EV-0 -> EV-1 -> ... -> EV-10 over max_aliases_per_order = 4.
    for step in 1..=10u64 {
        let prev = cl_id(&format!("EV-{}", step - 1));
        let next = cl_id(&format!("EV-{step}"));
        evict.expect_ok(
            &format!("rep_req_{step}"),
            VenueInput::ClientReplaceRequest {
                cl_ord_id: next,
                orig_cl_ord_id: prev,
                report_exec_id: exec_id(&format!("RR-{step}")),
                new_qty: qty(100 + step as i64, 0),
                new_limit_px: FieldUpdate::Set(px(150_00 + step as i64, 2)),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(200 + step * 2),
            },
            Outcome::Applied,
        );
        evict.expect_ok(
            &format!("rep_acc_{step}"),
            VenueInput::EngineAcceptReplace {
                key: k2,
                exec_id: exec_id(&format!("RA-{step}")),
                req_cl_ord_id: next,
                new_venue_order_id: None,
                ts: Timestamp(201 + step * 2),
            },
            Outcome::Applied,
        );
        // Active ClOrdId is always pinned and resolvable!
        assert_eq!(evict.reg.resolve_cl_ord_id(&next), Some(k2));
    }
    // Oldest retired alias EV-0 has been evicted beyond horizon 4, while active EV-10 is pinned!
    assert_eq!(evict.reg.resolve_cl_ord_id(&cl_id("EV-0")), None);
    assert_eq!(evict.reg.resolve_cl_ord_id(&cl_id("EV-10")), Some(k2));

    strict.verify_replay(&[k1]);
    evict.verify_replay(&[k2]);
    println!(
        "PASS: strict vs opt-in ledger eviction & 10-step alias horizon rotation verified ({} + {} tape records replayed).",
        strict.entries.len(),
        evict.entries.len()
    );
}
