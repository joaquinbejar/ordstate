//! Edge-Case & Bug-Hunter Suite: Fixed-Point Scales, Half-Even Rounding,
//! NumericOverflow Rollback, Capacity Exhaustion, Stale OrderKeys & ExecId Scope.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{
    ClientTape, VenueTape, cl_id, exec_id, inst_id, nz_qty, obs, px, qty, venue_id,
};

fn main() {
    run_edge_cases_and_invariants();
}

/// Runs the edge-case & invariant-probing bug-hunter suite.
pub fn run_edge_cases_and_invariants() {
    println!("=== Edge-Case & Invariant Bug-Hunter Suite ===");

    // 1. Symmetric half-even rounding on avg_px():
    //    Fill 1: 1 @ 100.00, Fill 2: 1 @ 100.01 -> exact mean 100.005 -> rounds to EVEN 100.00!
    //    Fill 3: 1 @ 100.01, Fill 4: 1 @ 100.02 -> exact mean 100.015 -> rounds to EVEN 100.02!
    let mut v_math = VenueTape::new(RegistryConfig::for_orders(8, [0xD1; 16]));
    let make_and_ack = |t: &mut VenueTape, tag: &str, q: i64| -> OrderKey {
        let (r, _) = t.expect_ok(
            &format!("{tag}_new"),
            VenueInput::ClientNewOrder {
                cl_ord_id: cl_id(tag),
                report_exec_id: exec_id(&format!("R-{tag}")),
                instrument_id: inst_id("ROUND"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(q, 0),
                limit_px: Some(px(101_00, 2)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            Outcome::Applied,
        );
        let k = r.key.unwrap();
        t.expect_ok(
            &format!("{tag}_ack"),
            VenueInput::EngineAcceptNew {
                key: k,
                exec_id: exec_id(&format!("A-{tag}")),
                venue_order_id: venue_id(&format!("V-{tag}")),
                ts: Timestamp(2),
            },
            Outcome::Applied,
        );
        k
    };

    let k_even_down = make_and_ack(&mut v_math, "HE-DOWN", 2);
    v_math.expect_ok(
        "he_down_1",
        VenueInput::EngineFill {
            key: k_even_down,
            exec_id: exec_id("HED-1"),
            last_qty: nz_qty(1, 0),
            last_px: px(100_00, 2),
            ts: Timestamp(3),
        },
        Outcome::Applied,
    );
    v_math.expect_ok(
        "he_down_2",
        VenueInput::EngineFill {
            key: k_even_down,
            exec_id: exec_id("HED-2"),
            last_qty: nz_qty(1, 0),
            last_px: px(100_01, 2),
            ts: Timestamp(4),
        },
        Outcome::Applied,
    );
    assert_eq!(
        v_math.reg.get_order(k_even_down).unwrap().avg_px,
        Some(px(100_00, 2)),
        "100.005 must half-even round to 100.00"
    );

    let k_even_up = make_and_ack(&mut v_math, "HE-UP", 2);
    v_math.expect_ok(
        "he_up_1",
        VenueInput::EngineFill {
            key: k_even_up,
            exec_id: exec_id("HEU-1"),
            last_qty: nz_qty(1, 0),
            last_px: px(100_01, 2),
            ts: Timestamp(5),
        },
        Outcome::Applied,
    );
    v_math.expect_ok(
        "he_up_2",
        VenueInput::EngineFill {
            key: k_even_up,
            exec_id: exec_id("HEU-2"),
            last_qty: nz_qty(1, 0),
            last_px: px(100_02, 2),
            ts: Timestamp(6),
        },
        Outcome::Applied,
    );
    assert_eq!(
        v_math.reg.get_order(k_even_up).unwrap().avg_px,
        Some(px(100_02, 2)),
        "100.015 must half-even round to 100.02"
    );

    // 2. Duplicate ExecId on Venue -> Error::DuplicateExecId (zero mutation).
    let err_dup = v_math.expect_err(
        "venue_dup_exec_id",
        VenueInput::EngineFill {
            key: k_even_up,
            exec_id: exec_id("HEU-2"),
            last_qty: nz_qty(1, 0),
            last_px: px(100_02, 2),
            ts: Timestamp(7),
        },
    );
    assert!(matches!(
        err_dup,
        OrdstateError::Storage(StorageError::DuplicateExecId)
    ));

    // 3. Capacity exhaustion (max_orders = 1): second order returns CapacityExceeded without corrupting first,
    //    then purging first frees slot with incremented generation (old key rejected with StaleOrderKey!).
    let mut v_cap = VenueTape::new(RegistryConfig::for_orders(1, [0xD2; 16]));
    let k_first = make_and_ack(&mut v_cap, "CAP-1", 1);
    let err_cap = v_cap.expect_err(
        "capacity_exceeded",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("CAP-2"),
            report_exec_id: exec_id("RCAP-2"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(1, 0),
            limit_px: Some(px(10_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(0),
            ts: Timestamp(10),
        },
    );
    assert!(matches!(
        err_cap,
        OrdstateError::Storage(StorageError::CapacityExceeded { .. })
    ));
    assert_eq!(v_cap.reg.iter_orders().count(), 1);

    // Fill & purge k_first -> slot freed, old k_first is now stale!
    v_cap.expect_ok(
        "cap_fill_1",
        VenueInput::EngineFill {
            key: k_first,
            exec_id: exec_id("FCAP-1"),
            last_qty: nz_qty(1, 0),
            last_px: px(10_00, 2),
            ts: Timestamp(11),
        },
        Outcome::Applied,
    );
    v_cap.expect_ok(
        "cap_purge_1",
        VenueInput::VenuePurge {
            key: k_first,
            confirm_discard_history: true,
            ts: Timestamp(12),
        },
        Outcome::Applied,
    );
    let err_stale = v_cap.expect_err(
        "stale_key_after_purge",
        VenueInput::EngineAcceptCancel {
            key: k_first,
            exec_id: exec_id("STALE-CXL"),
            req_cl_ord_id: None,
            ts: Timestamp(13),
        },
    );
    assert!(matches!(
        err_stale,
        OrdstateError::Storage(StorageError::StaleOrderKey)
    ));
    // Reusing the freed slot succeeds with a brand-new generation!
    let k_reused = make_and_ack(&mut v_cap, "CAP-REUSED", 1);
    assert_ne!(
        k_first, k_reused,
        "reused slot must bump OrderKey generation"
    );

    // 4. Client scale widening (broker reports finer scale 4 on order submitted at scale 2)
    //    vs command ScaleMismatch (local replace cannot use finer scale than immutable term scale).
    let mut c_scale = ClientTape::new(RegistryConfig::for_orders(8, [0xD3; 16]));
    let (rs, _) = c_scale.expect_ok(
        "scale_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("SC-1"),
            instrument_id: inst_id("FX-EURUSD"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(100, 0),
            limit_px: Some(px(1_10, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(0),
            ts: Timestamp(100),
        },
        Outcome::Applied,
    );
    let ks = rs.key.unwrap();
    c_scale.expect_ok(
        "scale_ack",
        ClientInput::OnAckNew {
            target: OrderRef::Key(ks),
            cl_ord_id: Some(cl_id("SC-1")),
            venue_order_id: Some(venue_id("VSC-1")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(101),
        },
        Outcome::Applied,
    );

    // Local SendReplace with finer price scale 4 > immutable term_price_scale 2 -> ScaleMismatch!
    let err_scale = c_scale.expect_err(
        "command_finer_scale_rejected",
        ClientInput::SendReplace {
            req_cl_ord_id: cl_id("SC-2"),
            target: OrderRef::Key(ks),
            new_qty: nz_qty(100, 0),
            new_limit_px: FieldUpdate::Set(px(1_1025, 4)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Keep,
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(102),
        },
    );
    assert!(matches!(
        err_scale,
        OrdstateError::Math(MathError::ScaleMismatch { .. })
    ));

    // Broker OnExecution with finer price scale 4 -> lossless accounting scale widening succeeds!
    c_scale.expect_ok(
        "broker_fact_widens_acct_scale",
        ClientInput::OnExecution {
            target: OrderRef::Key(ks),
            cl_ord_id: Some(cl_id("SC-1")),
            venue_order_id: Some(venue_id("VSC-1")),
            obs_boundary: Some(obs(1, 2)),
            exec_id: exec_id("ESC-1"),
            last_qty: nz_qty(50, 0),
            last_px: px(1_1025, 4),
            reported_cum: Some(qty(50, 0)),
            reported_leaves: Some(qty(50, 0)),
            reported_avg_px: Some(px(1_1025, 4)),
            reported_status: Some(ReportedStatus::new(b'1')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(103),
        },
        Outcome::Applied,
    );
    let vs = c_scale.reg.get_order(ks).unwrap();
    assert_eq!(vs.term_price_scale, 2);
    assert_eq!(vs.acct_price_scale, 4);
    assert_eq!(vs.avg_px, Some(px(1_1025, 4)));

    // Broker fact causing i64 cum_executed addition overflow (50 + i64::MAX) ->
    // preserves old state, flags needs_reconciliation + NumericOverflow!
    let (_, ovf_outs) = c_scale.expect_ok(
        "broker_fact_numeric_overflow_guarded",
        ClientInput::OnExecution {
            target: OrderRef::Key(ks),
            cl_ord_id: Some(cl_id("SC-1")),
            venue_order_id: Some(venue_id("VSC-1")),
            obs_boundary: Some(obs(1, 3)),
            exec_id: exec_id("ESC-OVF"),
            last_qty: nz_qty(i64::MAX, 0),
            last_px: px(1_1025, 4),
            reported_cum: None,
            reported_leaves: None,
            reported_avg_px: None,
            reported_status: None,
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(104),
        },
        Outcome::Applied,
    );
    assert!(
        ovf_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::NumericOverflow { .. }))
    );
    let vs_ovf = c_scale.reg.get_order(ks).unwrap();
    assert!(vs_ovf.needs_reconciliation);
    assert_eq!(
        vs_ovf.cum_executed.mantissa(),
        50,
        "overflow must preserve prior cum_executed"
    );

    // Replay all tapes!
    v_math.verify_replay(&[k_even_down, k_even_up]);
    v_cap.verify_replay(&[k_reused]);
    c_scale.verify_replay(&[ks]);
    println!(
        "PASS: all edge cases, half-even rounding, capacity, stale keys, scale widening & overflow guards verified."
    );
}
