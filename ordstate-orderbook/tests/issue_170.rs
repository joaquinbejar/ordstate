//! Regression tests for GitHub issue #170 in `ordstate-orderbook`.

use std::time::Instant;

use ordstate_contingent::{
    ChildOrderSpec, ContingentEvent, GroupStatus, LegRole, OcoCancelPolicy, TriggerPolicy,
};
use ordstate_core::prelude::{
    ClOrdId, CxlRejReason, ExecInstFlags, InstrumentId, NonZeroQty, OrdStatus, OrdType, Price,
    PriceSpec, RegistryConfig, Side, TimeInForce, Timestamp, UserData,
};
use ordstate_orderbook::{BridgeError, OrderBookVenue};

fn make_child_limit(
    cl: &str,
    sym: &str,
    side: Side,
    qty: i64,
    price: i64,
    tif: TimeInForce,
    display_qty: Option<i64>,
) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(cl.as_bytes()).expect("cl"),
        instrument_id: InstrumentId::try_new(sym.as_bytes()).expect("sym"),
        side,
        ord_type: OrdType::Limit,
        tif,
        term_price_scale: 0,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(qty, 0).expect("qty"),
        limit_px: Some(Price::try_new(price, 0).expect("px")),
        stop_px: None,
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: display_qty.map(|d| NonZeroQty::try_new(d, 0).expect("disp")),
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    }
}

fn make_child_stop(
    cl: &str,
    sym: &str,
    side: Side,
    qty: i64,
    stop_px: i64,
    tif: TimeInForce,
) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(cl.as_bytes()).expect("cl"),
        instrument_id: InstrumentId::try_new(sym.as_bytes()).expect("sym"),
        side,
        ord_type: OrdType::Stop,
        tif,
        term_price_scale: 0,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(qty, 0).expect("qty"),
        limit_px: None,
        stop_px: Some(Price::try_new(stop_px, 0).expect("stop_px")),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    }
}

#[allow(clippy::too_many_arguments)]
fn make_child_stop_limit(
    cl: &str,
    sym: &str,
    side: Side,
    qty: i64,
    stop_px: i64,
    limit_px: i64,
    tif: TimeInForce,
    display_qty: Option<i64>,
) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(cl.as_bytes()).expect("cl"),
        instrument_id: InstrumentId::try_new(sym.as_bytes()).expect("sym"),
        side,
        ord_type: OrdType::StopLimit,
        tif,
        term_price_scale: 0,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(qty, 0).expect("qty"),
        limit_px: Some(Price::try_new(limit_px, 0).expect("limit_px")),
        stop_px: Some(Price::try_new(stop_px, 0).expect("stop_px")),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: display_qty.map(|d| NonZeroQty::try_new(d, 0).expect("disp")),
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    }
}

#[test]
fn issue_170_item1_rejects_invalid_display_tif_and_duplicate_group_cl_ord_ids() {
    let mut v = OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(64, [0x11; 16]))
        .expect("venue");
    let e = v
        .submit_limit("E1", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("entry");
    let valid_sl = make_child_stop("SL1", "AAPL", Side::Sell, 10, 90, TimeInForce::Gtc);
    let valid_tp = make_child_limit("TP1", "AAPL", Side::Sell, 10, 110, TimeInForce::Gtc, None);

    // 1a. Limit IOC with display_qty rejected in bracket and OTO.
    let bad_tp_ioc = make_child_limit(
        "TP-IOC",
        "AAPL",
        Side::Sell,
        10,
        110,
        TimeInForce::Ioc,
        Some(3),
    );
    assert!(matches!(
        v.register_bracket(
            e.order_key,
            bad_tp_ioc,
            valid_sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        ),
        Err(BridgeError::Unsupported(_))
    ));
    assert!(matches!(
        v.register_oto(e.order_key, bad_tp_ioc, TriggerPolicy::OnFullFill),
        Err(BridgeError::Unsupported(_))
    ));

    // 1b. Limit FOK with display_qty rejected in bracket and OTO.
    let bad_tp_fok = make_child_limit(
        "TP-FOK",
        "AAPL",
        Side::Sell,
        10,
        110,
        TimeInForce::Fok,
        Some(3),
    );
    assert!(matches!(
        v.register_bracket(
            e.order_key,
            bad_tp_fok,
            valid_sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        ),
        Err(BridgeError::Unsupported(_))
    ));
    assert!(matches!(
        v.register_oto(e.order_key, bad_tp_fok, TriggerPolicy::OnFullFill),
        Err(BridgeError::Unsupported(_))
    ));

    // 1c. StopLimit IOC / FOK with display_qty rejected in bracket and OTO.
    for tif in [TimeInForce::Ioc, TimeInForce::Fok] {
        let bad_sl = make_child_stop_limit("SL-BAD", "AAPL", Side::Sell, 10, 90, 89, tif, Some(3));
        assert!(matches!(
            v.register_bracket(
                e.order_key,
                valid_tp,
                bad_sl,
                TriggerPolicy::OnFirstFill,
                OcoCancelPolicy::OnFirstFill,
            ),
            Err(BridgeError::Unsupported(_))
        ));
        assert!(matches!(
            v.register_oto(e.order_key, bad_sl, TriggerPolicy::OnFirstFill),
            Err(BridgeError::Unsupported(_))
        ));
    }

    // 1d. Duplicate ClOrdId between TP and SL rejected.
    let dup_sl = make_child_stop("TP1", "AAPL", Side::Sell, 10, 90, TimeInForce::Gtc);
    assert!(matches!(
        v.register_bracket(
            e.order_key,
            valid_tp,
            dup_sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        ),
        Err(BridgeError::Unsupported(_))
    ));

    // 1e. Duplicate ClOrdId between entry and TP/SL/OTO child rejected.
    let tp_reusing_entry =
        make_child_limit("E1", "AAPL", Side::Sell, 10, 110, TimeInForce::Gtc, None);
    let sl_reusing_entry = make_child_stop("E1", "AAPL", Side::Sell, 10, 90, TimeInForce::Gtc);
    assert!(matches!(
        v.register_bracket(
            e.order_key,
            tp_reusing_entry,
            valid_sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        ),
        Err(BridgeError::Unsupported(_))
    ));
    assert!(matches!(
        v.register_bracket(
            e.order_key,
            valid_tp,
            sl_reusing_entry,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        ),
        Err(BridgeError::Unsupported(_))
    ));
    assert!(matches!(
        v.register_oto(e.order_key, sl_reusing_entry, TriggerPolicy::OnFullFill),
        Err(BridgeError::Unsupported(_))
    ));

    // 1f. Valid GTC iceberg TP + Stop SL still succeeds and arms both legs cleanly on fill.
    let valid_iceberg_tp = make_child_limit(
        "TP-ICE",
        "AAPL",
        Side::Sell,
        10,
        110,
        TimeInForce::Gtc,
        Some(3),
    );
    let g = v
        .register_bracket(
            e.order_key,
            valid_iceberg_tp,
            valid_sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("valid bracket");
    v.submit_limit(
        "FILL-E1",
        Side::Sell,
        10,
        100,
        TimeInForce::Gtc,
        Timestamp(2),
    )
    .expect("fill entry");
    assert_eq!(
        v.contingent().get_group(g).expect("g").status,
        GroupStatus::Active
    );
    assert_eq!(v.pending_stop_count(), 1);
}

#[test]
fn issue_170_item2_deferred_stops_not_rechecked_or_spammed_on_subsequent_prints() {
    let mut cfg = RegistryConfig::for_orders(4096, [0x22; 16]);
    cfg.max_execs_per_order = 2;
    cfg.max_ledger_entries = 16_384;
    cfg.max_seen_reports = 16_384;

    let mut v = OrderBookVenue::try_new("X", 0, 0, cfg).expect("venue");

    // Arm K = 500 OTO sell stops qty 3 @ 60 (each requires 3 fills against 1-lot bids > max_execs 2).
    const K: usize = 500;
    for i in 0..K {
        let e = v
            .submit_limit(
                &format!("E{i}"),
                Side::Buy,
                1,
                100,
                TimeInForce::Gtc,
                Timestamp(1),
            )
            .expect("entry");
        let sl = make_child_stop(&format!("SL{i}"), "X", Side::Sell, 3, 60, TimeInForce::Gtc);
        v.register_oto(e.order_key, sl, TriggerPolicy::OnFullFill)
            .expect("oto");
        v.submit_limit(
            &format!("F{i}"),
            Side::Sell,
            1,
            100,
            TimeInForce::Ioc,
            Timestamp(2),
        )
        .expect("fill entry");
    }
    assert_eq!(v.pending_stop_count(), K);

    // Rest 20 1-lot bids at 50.
    let mut bid_keys = Vec::new();
    for i in 0..20 {
        let b = v
            .submit_limit(
                &format!("B{i}"),
                Side::Buy,
                1,
                50,
                TimeInForce::Gtc,
                Timestamp(3),
            )
            .expect("bid");
        bid_keys.push(b.order_key);
    }

    // First 1-lot IOC sell at 50 crosses all K stops and defers them ONCE.
    let first = v
        .submit_limit("P0", Side::Sell, 1, 50, TimeInForce::Ioc, Timestamp(4))
        .expect("first print");
    let first_deferred = first
        .contingent_events
        .iter()
        .filter(|ev| matches!(ev, ContingentEvent::StopTriggerDeferred { .. }))
        .count();
    assert_eq!(first_deferred, K);
    assert_eq!(v.pending_stop_count(), K);

    // Subsequent 1-lot IOC sells at 50 must NOT re-emit StopTriggerDeferred and must be O(1).
    let start = Instant::now();
    for i in 1..=10 {
        let out = v
            .submit_limit(
                &format!("P{i}"),
                Side::Sell,
                1,
                50,
                TimeInForce::Ioc,
                Timestamp(4 + i as u64),
            )
            .expect("subsequent print");
        assert_eq!(out.trade_count, 1);
        let deferred_count = out
            .contingent_events
            .iter()
            .filter(|ev| matches!(ev, ContingentEvent::StopTriggerDeferred { .. }))
            .count();
        assert_eq!(
            deferred_count, 0,
            "deferred stops must not re-emit StopTriggerDeferred on subsequent trade prints"
        );
    }
    let elapsed_per_op = start.elapsed() / 10;
    // Generous bound for debug builds: O(1) per op is well under 5ms even in unoptimized debug mode.
    assert!(
        elapsed_per_op.as_millis() < 10,
        "per-print time with {K} deferred stops was {elapsed_per_op:?}, expected O(1)"
    );
    assert_eq!(v.pending_stop_count(), K);

    // Now cancel remaining bids at 50 so opposing book side changes, then post a single large
    // 10-lot bid at 51 that can fill a 3-lot stop in 1 fill (<= max_execs 2).
    for &bk in &bid_keys[11..] {
        v.cancel_order(bk, &format!("CXL-{}", bk.slot_index()), Timestamp(20))
            .expect("cancel bid");
    }
    v.submit_limit(
        "BIG-BID",
        Side::Buy,
        10,
        51,
        TimeInForce::Gtc,
        Timestamp(21),
    )
    .expect("big bid");

    // A trade at 51 now re-evaluates deferred sell stops (since bid side changed) and activates
    // them (without re-spamming StopTriggerDeferred for any that still remain deferred, though
    // here all 500 can activate once the big bid is consumed because the book empties).
    let trigger = v
        .submit_limit(
            "P-UNBLOCK",
            Side::Sell,
            1,
            51,
            TimeInForce::Ioc,
            Timestamp(22),
        )
        .expect("unblock print");
    assert_eq!(trigger.trade_count, 1);
    assert_eq!(v.pending_stop_count(), 0);
}

#[test]
fn issue_170_item2_purge_frees_ledger_pool_and_unblocks_deferred_stop() {
    let mut cfg = RegistryConfig::for_orders(64, [0x23; 16]);
    cfg.max_execs_per_order = 16;
    cfg.max_ledger_entries = 2; // exactly enough for entry fill (2 entries: taker + maker)
    cfg.max_seen_reports = 64;

    let mut v = OrderBookVenue::try_new("X", 0, 0, cfg).expect("venue");
    let e = v
        .submit_limit("E", Side::Buy, 5, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("entry");
    let sl = make_child_stop_limit("SL", "X", Side::Sell, 5, 90, 85, TimeInForce::Gtc, None);
    let g = v
        .register_oto(e.order_key, sl, TriggerPolicy::OnFullFill)
        .expect("oto");
    let fill_e = v
        .submit_limit("FE", Side::Sell, 5, 100, TimeInForce::Ioc, Timestamp(2))
        .expect("fill entry");
    assert_eq!(v.pending_stop_count(), 1);
    // Ledger pool is now full (2/2 used by E and FE).

    // Evaluate stops at 88: StopLimit resting requires free ledger pool -> deferred!
    let (ev1, _) = v.evaluate_stops(88, Timestamp(3)).expect("eval 1");
    assert!(ev1.iter().any(|ev| matches!(
        ev,
        ContingentEvent::StopTriggerDeferred { group_id, .. } if *group_id == g
    )));
    assert_eq!(v.pending_stop_count(), 1);

    // Purge FE to free 1 ledger entry (total_ledger_used drops from 2 to 1 < 2).
    v.purge_terminal_order(fill_e.order_key, true, Timestamp(4))
        .expect("purge FE");

    // Next trade at 88 (no fills needed on stop since limit 85 rests) or evaluate_stops triggers it.
    let (ev2, _) = v.evaluate_stops(88, Timestamp(5)).expect("eval 2");
    assert!(
        !ev2.iter()
            .any(|ev| matches!(ev, ContingentEvent::StopTriggerDeferred { .. }))
    );
    assert_eq!(v.pending_stop_count(), 0);
}

#[test]
fn issue_170_item3_stop_trigger_priority_is_price_then_arm_seq_not_order_key() {
    // Case A: Same stop price 90; stop A armed FIRST in a reused slab slot (higher generation),
    // stop B armed SECOND in a fresh slot. A must fill at 95 and B at 80.
    {
        let mut v = OrderBookVenue::try_new("X", 0, 0, RegistryConfig::for_orders(64, [0x31; 16]))
            .expect("venue");

        // Churn slot 0 so the next allocation into slot 0 has generation > 1 (reused slot).
        let dummy = v
            .submit_limit("DUM", Side::Buy, 1, 10, TimeInForce::Ioc, Timestamp(1))
            .expect("dummy");
        v.purge_terminal_order(dummy.order_key, true, Timestamp(2))
            .expect("purge dummy");

        // Arm OTO A first (its entry/stop will reuse the purged slot with higher generation).
        let ea = v
            .submit_limit("EA", Side::Buy, 1, 100, TimeInForce::Gtc, Timestamp(3))
            .expect("ea");
        let ga = v
            .register_oto(
                ea.order_key,
                make_child_stop("SLA", "X", Side::Sell, 1, 90, TimeInForce::Gtc),
                TriggerPolicy::OnFullFill,
            )
            .expect("ga");
        let fa = v
            .submit_limit("FA", Side::Sell, 1, 100, TimeInForce::Ioc, Timestamp(4))
            .expect("fa");
        v.purge_terminal_order(fa.order_key, true, Timestamp(5))
            .expect("purge fa");

        // Arm OTO B second (fresh slot).
        let eb = v
            .submit_limit("EB", Side::Buy, 1, 100, TimeInForce::Gtc, Timestamp(6))
            .expect("eb");
        let gb = v
            .register_oto(
                eb.order_key,
                make_child_stop("SLB", "X", Side::Sell, 1, 90, TimeInForce::Gtc),
                TriggerPolicy::OnFullFill,
            )
            .expect("gb");
        v.submit_limit("FB", Side::Sell, 1, 100, TimeInForce::Ioc, Timestamp(7))
            .expect("fb");

        let key_a = v.contingent().get_group(ga).unwrap().legs[1]
            .order_key
            .unwrap();
        let key_b = v.contingent().get_group(gb).unwrap().legs[1]
            .order_key
            .unwrap();

        // Rest 1-lot bids at 95 and 80.
        v.submit_limit("BID95", Side::Buy, 1, 95, TimeInForce::Gtc, Timestamp(8))
            .expect("bid 95");
        v.submit_limit("BID80", Side::Buy, 1, 80, TimeInForce::Gtc, Timestamp(9))
            .expect("bid 80");

        v.evaluate_stops(85, Timestamp(10)).expect("eval stops");

        assert_eq!(v.view(key_a).unwrap().avg_px.unwrap().mantissa(), 95);
        assert_eq!(v.view(key_b).unwrap().avg_px.unwrap().mantissa(), 80);
    }

    // Case B: Sell stop A at 95 (reused slot, armed SECOND) vs Sell stop B at 90 (fresh slot, armed FIRST).
    // Stop-price priority means higher sell stop (95) MUST trigger before lower sell stop (90)!
    {
        let mut v = OrderBookVenue::try_new("X", 0, 0, RegistryConfig::for_orders(64, [0x32; 16]))
            .expect("venue");

        // Arm B first at stop 90 (fresh slot).
        let eb = v
            .submit_limit("EB", Side::Buy, 1, 100, TimeInForce::Gtc, Timestamp(1))
            .expect("eb");
        let gb = v
            .register_oto(
                eb.order_key,
                make_child_stop("SLB", "X", Side::Sell, 1, 90, TimeInForce::Gtc),
                TriggerPolicy::OnFullFill,
            )
            .expect("gb");
        let fb = v
            .submit_limit("FB", Side::Sell, 1, 100, TimeInForce::Ioc, Timestamp(2))
            .expect("fb");
        // Purge FB so SLA reuses FB's slot (higher generation OrderKey than SLB).
        v.purge_terminal_order(fb.order_key, true, Timestamp(3))
            .expect("purge fb");

        // Arm A second at stop 95 (reused slot).
        let ea = v
            .submit_limit("EA", Side::Buy, 1, 100, TimeInForce::Gtc, Timestamp(4))
            .expect("ea");
        let ga = v
            .register_oto(
                ea.order_key,
                make_child_stop("SLA", "X", Side::Sell, 1, 95, TimeInForce::Gtc),
                TriggerPolicy::OnFullFill,
            )
            .expect("ga");
        v.submit_limit("FA", Side::Sell, 1, 100, TimeInForce::Ioc, Timestamp(5))
            .expect("fa");

        let key_a = v.contingent().get_group(ga).unwrap().legs[1]
            .order_key
            .unwrap();
        let key_b = v.contingent().get_group(gb).unwrap().legs[1]
            .order_key
            .unwrap();
        assert!(
            key_a > key_b,
            "sanity: key_a should sort after key_b by OrderKey"
        );

        v.submit_limit("BID95", Side::Buy, 1, 95, TimeInForce::Gtc, Timestamp(6))
            .expect("bid 95");
        v.submit_limit("BID80", Side::Buy, 1, 80, TimeInForce::Gtc, Timestamp(7))
            .expect("bid 80");

        v.evaluate_stops(85, Timestamp(8)).expect("eval stops");

        assert_eq!(v.view(key_a).unwrap().avg_px.unwrap().mantissa(), 95);
        assert_eq!(v.view(key_b).unwrap().avg_px.unwrap().mantissa(), 80);
    }

    // Case C: Buy stops — lower stop price (105) triggers before higher stop price (110).
    {
        let mut v = OrderBookVenue::try_new("X", 0, 0, RegistryConfig::for_orders(64, [0x33; 16]))
            .expect("venue");

        let eb = v
            .submit_limit("EB", Side::Sell, 1, 100, TimeInForce::Gtc, Timestamp(1))
            .expect("eb");
        let gb = v
            .register_oto(
                eb.order_key,
                make_child_stop("SLB", "X", Side::Buy, 1, 110, TimeInForce::Gtc),
                TriggerPolicy::OnFullFill,
            )
            .expect("gb");
        let fb = v
            .submit_limit("FB", Side::Buy, 1, 100, TimeInForce::Ioc, Timestamp(2))
            .expect("fb");
        v.purge_terminal_order(fb.order_key, true, Timestamp(3))
            .expect("purge fb");

        let ea = v
            .submit_limit("EA", Side::Sell, 1, 100, TimeInForce::Gtc, Timestamp(4))
            .expect("ea");
        let ga = v
            .register_oto(
                ea.order_key,
                make_child_stop("SLA", "X", Side::Buy, 1, 105, TimeInForce::Gtc),
                TriggerPolicy::OnFullFill,
            )
            .expect("ga");
        v.submit_limit("FA", Side::Buy, 1, 100, TimeInForce::Ioc, Timestamp(5))
            .expect("fa");

        let key_a = v.contingent().get_group(ga).unwrap().legs[1]
            .order_key
            .unwrap();
        let key_b = v.contingent().get_group(gb).unwrap().legs[1]
            .order_key
            .unwrap();

        v.submit_limit("ASK105", Side::Sell, 1, 105, TimeInForce::Gtc, Timestamp(6))
            .expect("ask 105");
        v.submit_limit("ASK120", Side::Sell, 1, 120, TimeInForce::Gtc, Timestamp(7))
            .expect("ask 120");

        v.evaluate_stops(115, Timestamp(8)).expect("eval stops");

        assert_eq!(v.view(key_a).unwrap().avg_px.unwrap().mantissa(), 105);
        assert_eq!(v.view(key_b).unwrap().avg_px.unwrap().mantissa(), 120);
    }
}

#[test]
fn issue_170_item4_cancel_rejected_fok_contingent_child_returns_too_late_to_cancel() {
    let mut v = OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(64, [0x44; 16]))
        .expect("venue");

    let e = v
        .submit_limit("E", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("entry");
    let tp_fok = make_child_limit(
        "TP-FOK",
        "AAPL",
        Side::Sell,
        10,
        110,
        TimeInForce::Fok,
        None,
    );
    let sl = make_child_stop("SL", "AAPL", Side::Sell, 10, 90, TimeInForce::Gtc);
    let g = v
        .register_bracket(
            e.order_key,
            tp_fok,
            sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket");

    // Fill entry with no bids at 110 -> TP-FOK is rejected by the book, unmapped from key_to_book,
    // and remains in the registry with OrdStatus::Rejected.
    let s = v
        .submit_limit("S", Side::Sell, 10, 100, TimeInForce::Gtc, Timestamp(2))
        .expect("fill");
    assert_eq!(s.trade_count, 1);

    let tp_key = v
        .contingent()
        .get_group(g)
        .expect("group")
        .legs
        .iter()
        .find(|l| l.role == LegRole::TakeProfit)
        .and_then(|l| l.order_key)
        .expect("tp_key");
    assert_eq!(
        v.view(tp_key).expect("tp view").ord_status,
        OrdStatus::Rejected
    );
    assert_eq!(v.book_id(tp_key), None);

    // Canceling the rejected FOK child must return CancelRejected(TooLateToCancel),
    // matching any other terminal order (e.g., filled S).
    assert!(matches!(
        v.cancel_order(tp_key, "CXL-TP", Timestamp(3)),
        Err(BridgeError::CancelRejected(CxlRejReason::TooLateToCancel))
    ));
    assert!(matches!(
        v.cancel_order(s.order_key, "CXL-S", Timestamp(4)),
        Err(BridgeError::CancelRejected(CxlRejReason::TooLateToCancel))
    ));
}
