//! External zero-allocation verification harness covering ALL 38 inputs
//! (all 18 `VenueInput` variants + all 20 `ClientInput` variants).
//!
//! Lives in `ordstate-ffi` (the only crate permitted to contain `unsafe`) so
//! `ordstate-core` keeps `#![forbid(unsafe_code)]` with zero exceptions while
//! asserting `0` heap allocations on every `apply()` call through its public API.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use ordstate_core::prelude::*;
use ordstate_core::types::fixed::RawNotional;

struct CountingAllocator;

static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static TEST_LOCK: Mutex<()> = Mutex::new(());

// SAFETY: Delegates directly to `std::alloc::System` while incrementing an atomic counter.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Caller upholds `GlobalAlloc::alloc` preconditions.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Caller upholds `GlobalAlloc::dealloc` preconditions.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

fn count_allocs<F: FnOnce()>(f: F) -> usize {
    let before = ALLOC_COUNT.load(Ordering::SeqCst);
    f();
    let after = ALLOC_COUNT.load(Ordering::SeqCst);
    after.saturating_sub(before)
}

fn cid(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("cl")
}
fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("vid")
}
fn eid(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("eid")
}
fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("inst")
}
fn q(n: i64) -> Qty {
    Qty::try_new(n, 0).expect("qty")
}
fn nzq(n: i64) -> NonZeroQty {
    NonZeroQty::try_new(n, 0).expect("nzq")
}
fn px(n: i64) -> Price {
    Price::try_new(n, 2).expect("px")
}
fn ob(seq: u64) -> Option<ObsBoundary> {
    Some(ObsBoundary::try_new(1, seq).expect("ob"))
}

#[test]
fn test_all_38_inputs_zero_allocations() {
    let _guard = TEST_LOCK.lock().expect("lock");

    // Pre-allocate registries outside the measured section.
    let mut venue =
        VenueRegistry::try_new(RegistryConfig::for_orders(16, [0x99; 16])).expect("venue");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];

    // Pre-build IDs (stack-only, but building before ensures we only measure `apply`).
    let mut client =
        ClientRegistry::try_new(RegistryConfig::for_orders(16, [0xAA; 16])).expect("client");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    // ========================================================================
    // 1. ALL 17 VenueInput variants must perform 0 heap allocations.
    // ========================================================================
    let venue_allocs = count_allocs(|| {
        // (1) ClientNewOrder (StopLimit + Day)
        let k1 = venue
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cid("ZV1"),
                    report_exec_id: eid("ZVR1"),
                    instrument_id: inst("AAPL"),
                    side: Side::Buy,
                    ord_type: OrdType::StopLimit,
                    tif: TimeInForce::Day,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: q(100),
                    limit_px: Some(px(15000)),
                    stop_px: Some(px(14900)),
                    expire_at: Some(Timestamp(10_000)),
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(1),
                    ts: Timestamp(1),
                },
                &mut vbuf,
            )
            .expect("1: ClientNewOrder")
            .key
            .expect("k1");

        // (2) EngineAcceptNew
        let _ = venue
            .apply(
                VenueInput::EngineAcceptNew {
                    key: k1,
                    exec_id: eid("ZVE1"),
                    venue_order_id: vid("ZVV1"),
                    ts: Timestamp(2),
                },
                &mut vbuf,
            )
            .expect("2: EngineAcceptNew");

        // (3) EngineTriggerStop
        let _ = venue
            .apply(
                VenueInput::EngineTriggerStop {
                    key: k1,
                    exec_id: None,
                    triggered_stop_px: None,
                    activated_limit_px: None,
                    ts: Timestamp(3),
                },
                &mut vbuf,
            )
            .expect("3: EngineTriggerStop");

        // (4) ClientReplaceRequest
        let _ = venue
            .apply(
                VenueInput::ClientReplaceRequest {
                    cl_ord_id: cid("ZVRPL1"),
                    orig_cl_ord_id: cid("ZV1"),
                    report_exec_id: eid("ZVR2"),
                    new_qty: q(120),
                    new_limit_px: FieldUpdate::Set(px(15100)),
                    new_stop_px: FieldUpdate::Set(px(14900)),
                    new_expire_at: FieldUpdate::Set(Timestamp(20_000)),
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    ts: Timestamp(4),
                },
                &mut vbuf,
            )
            .expect("4: ClientReplaceRequest");

        // (5) EngineRejectReplace
        let _ = venue
            .apply(
                VenueInput::EngineRejectReplace {
                    key: k1,
                    req_cl_ord_id: cid("ZVRPL1"),
                    reason: CxlRejReason::TooLateToCancel,
                    venue_code: 1,
                    ts: Timestamp(5),
                },
                &mut vbuf,
            )
            .expect("5: EngineRejectReplace");

        // (6) EngineAcceptReplace (after staging second replace)
        let _ = venue
            .apply(
                VenueInput::ClientReplaceRequest {
                    cl_ord_id: cid("ZVRPL2"),
                    orig_cl_ord_id: cid("ZV1"),
                    report_exec_id: eid("ZVR3"),
                    new_qty: q(120),
                    new_limit_px: FieldUpdate::Set(px(15100)),
                    new_stop_px: FieldUpdate::Set(px(14900)),
                    new_expire_at: FieldUpdate::Set(Timestamp(20_000)),
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    ts: Timestamp(6),
                },
                &mut vbuf,
            )
            .expect("stage replace 2");
        let _ = venue
            .apply(
                VenueInput::EngineAcceptReplace {
                    key: k1,
                    exec_id: eid("ZVE2"),
                    req_cl_ord_id: cid("ZVRPL2"),
                    new_venue_order_id: Some(vid("ZVV2")),
                    ts: Timestamp(7),
                },
                &mut vbuf,
            )
            .expect("6: EngineAcceptReplace");

        // (7) EngineFill
        let _ = venue
            .apply(
                VenueInput::EngineFill {
                    key: k1,
                    exec_id: eid("ZVF1"),
                    last_qty: nzq(40),
                    last_px: px(15000),
                    ts: Timestamp(8),
                },
                &mut vbuf,
            )
            .expect("7: EngineFill");

        // (8) EngineCorrect
        let _ = venue
            .apply(
                VenueInput::EngineCorrect {
                    key: k1,
                    exec_id: eid("ZVCORR1"),
                    exec_ref_id: eid("ZVF1"),
                    new_qty: nzq(30),
                    new_px: px(15050),
                    reopen: true,
                    ts: Timestamp(9),
                },
                &mut vbuf,
            )
            .expect("8: EngineCorrect");

        // (9) EngineBust
        let _ = venue
            .apply(
                VenueInput::EngineBust {
                    key: k1,
                    exec_id: eid("ZVBUST1"),
                    exec_ref_id: eid("ZVF1"),
                    reopen: true,
                    ts: Timestamp(10),
                },
                &mut vbuf,
            )
            .expect("9: EngineBust");

        // (10) ClientCancelRequest
        let _ = venue
            .apply(
                VenueInput::ClientCancelRequest {
                    cl_ord_id: cid("ZVCXL1"),
                    orig_cl_ord_id: cid("ZVRPL2"),
                    report_exec_id: eid("ZVR4"),
                    ts: Timestamp(11),
                },
                &mut vbuf,
            )
            .expect("10: ClientCancelRequest");

        // (11) EngineRejectCancel
        let _ = venue
            .apply(
                VenueInput::EngineRejectCancel {
                    key: k1,
                    req_cl_ord_id: cid("ZVCXL1"),
                    reason: CxlRejReason::TooLateToCancel,
                    venue_code: 2,
                    ts: Timestamp(12),
                },
                &mut vbuf,
            )
            .expect("11: EngineRejectCancel");

        // (12) VenueTimer
        let _ = venue
            .apply(
                VenueInput::VenueTimer {
                    key: k1,
                    deadline_rev: DeadlineRev::new(2),
                    now: Timestamp(25_000),
                },
                &mut vbuf,
            )
            .expect("12: VenueTimer");

        // (13) EngineExpire
        let _ = venue
            .apply(
                VenueInput::EngineExpire {
                    key: k1,
                    exec_id: eid("ZVEXP1"),
                    expected_deadline_rev: None,
                    ts: Timestamp(13),
                },
                &mut vbuf,
            )
            .expect("13: EngineExpire");

        // (14) VenuePurge
        let _ = venue
            .apply(
                VenueInput::VenuePurge {
                    key: k1,
                    confirm_discard_history: true,
                    ts: Timestamp(14),
                },
                &mut vbuf,
            )
            .expect("14: VenuePurge");

        // (15) EngineRejectNew (2nd order)
        let k2 = venue
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cid("ZV2"),
                    report_exec_id: eid("ZVR5"),
                    instrument_id: inst("AAPL"),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: q(10),
                    limit_px: Some(px(10000)),
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(2),
                    ts: Timestamp(15),
                },
                &mut vbuf,
            )
            .expect("new 2")
            .key
            .expect("k2");
        let _ = venue
            .apply(
                VenueInput::EngineRejectNew {
                    key: k2,
                    exec_id: eid("ZVREJ2"),
                    reason: OrdRejReason::Other,
                    venue_code: 0,
                    ts: Timestamp(16),
                },
                &mut vbuf,
            )
            .expect("15: EngineRejectNew");

        // (16) EngineAcceptCancel (3rd order)
        let k3 = venue
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cid("ZV3"),
                    report_exec_id: eid("ZVR6"),
                    instrument_id: inst("AAPL"),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: q(10),
                    limit_px: Some(px(10000)),
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(3),
                    ts: Timestamp(17),
                },
                &mut vbuf,
            )
            .expect("new 3")
            .key
            .expect("k3");
        let _ = venue
            .apply(
                VenueInput::EngineAcceptCancel {
                    key: k3,
                    exec_id: eid("ZVACXL3"),
                    req_cl_ord_id: None,
                    ts: Timestamp(18),
                },
                &mut vbuf,
            )
            .expect("16: EngineAcceptCancel");

        // (17) VenueImportOrder
        let _ = venue
            .apply(
                VenueInput::VenueImportOrder {
                    snapshot: VenueOrderSnapshot {
                        instrument_id: inst("MSFT"),
                        active_cl_ord_id: cid("ZVIMP"),
                        active_venue_order_id: Some(vid("ZVVIMP")),
                        ack: AckState::Acknowledged,
                        closure: ClosureState::Open,
                        side: Side::Sell,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Gtc,
                        is_triggered: false,
                        term_price_scale: 2,
                        term_qty_scale: 0,
                        order_qty: nzq(50),
                        limit_px: Some(px(20000)),
                        stop_px: None,
                        cum_executed: q(0),
                        notional: RawNotional::ZERO,
                        expire_at: None,
                        deadline_rev: DeadlineRev::new(1),
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        last_restate_rev: 0,
                        user_data: UserData(4),
                        pending_cancel: None,
                        pending_replace: None,
                    },
                    ts: Timestamp(19),
                },
                &mut vbuf,
            )
            .expect("17: VenueImportOrder");

        // (18) EngineRestate (TrailingStop order)
        let k_trail = venue
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cid("ZVTRAIL1"),
                    report_exec_id: eid("ZVR7"),
                    instrument_id: inst("NVDA"),
                    side: Side::Sell,
                    ord_type: OrdType::TrailingStop,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: q(50),
                    limit_px: None,
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::Trail(TrailSpec {
                        offset: TrailOffset::Bps(100),
                        limit_offset: None,
                    }),
                    user_data: UserData(5),
                    ts: Timestamp(20),
                },
                &mut vbuf,
            )
            .expect("new trail")
            .key
            .expect("k_trail");
        let _ = venue
            .apply(
                VenueInput::EngineAcceptNew {
                    key: k_trail,
                    exec_id: eid("ZVTRAIL_ACK"),
                    venue_order_id: vid("ZVV_TRAIL"),
                    ts: Timestamp(21),
                },
                &mut vbuf,
            )
            .expect("ack trail");
        let _ = venue
            .apply(
                VenueInput::EngineRestate {
                    key: k_trail,
                    exec_id: eid("ZVTRAIL_RS1"),
                    reason: ExecRestatementReason::BrokerOption,
                    restate_rev: 1,
                    new_stop_px: px(12000),
                    ts: Timestamp(22),
                },
                &mut vbuf,
            )
            .expect("18: EngineRestate");
    });

    assert_eq!(
        venue_allocs, 0,
        "all 18 VenueInput variants must perform 0 heap allocations"
    );

    // ========================================================================
    // 2. ALL 20 ClientInput variants must perform 0 heap allocations.
    // ========================================================================
    let client_allocs = count_allocs(|| {
        // (1) SendNew
        let k1 = client
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cid("ZC1"),
                    instrument_id: inst("AAPL"),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Day,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: nzq(100),
                    limit_px: Some(px(15000)),
                    stop_px: None,
                    expire_at: Some(Timestamp(10_000)),
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(1),
                    ts: Timestamp(1),
                },
                &mut cbuf,
            )
            .expect("1: SendNew")
            .key
            .expect("k1");

        // (2) OnAckNew
        let _ = client
            .apply(
                ClientInput::OnAckNew {
                    target: OrderRef::Key(k1),
                    cl_ord_id: Some(cid("ZC1")),
                    venue_order_id: Some(vid("ZCV1")),
                    obs_boundary: ob(1),
                    ts: Timestamp(2),
                },
                &mut cbuf,
            )
            .expect("2: OnAckNew");

        // (3) SendReplace
        let _ = client
            .apply(
                ClientInput::SendReplace {
                    req_cl_ord_id: cid("ZCRPL1"),
                    target: OrderRef::Key(k1),
                    new_qty: nzq(120),
                    new_limit_px: FieldUpdate::Set(px(15100)),
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Set(Timestamp(20_000)),
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    ts: Timestamp(3),
                },
                &mut cbuf,
            )
            .expect("3: SendReplace");

        // (4) SendCancel
        let _ = client
            .apply(
                ClientInput::SendCancel {
                    req_cl_ord_id: cid("ZCCXL1"),
                    target: OrderRef::Key(k1),
                    ts: Timestamp(4),
                },
                &mut cbuf,
            )
            .expect("4: SendCancel");

        // (5) OnCancelReject
        let _ = client
            .apply(
                ClientInput::OnCancelReject {
                    target: OrderRef::Key(k1),
                    cl_ord_id: Some(cid("ZC1")),
                    venue_order_id: Some(vid("ZCV1")),
                    obs_boundary: ob(2),
                    req_cl_ord_id: cid("ZCCXL1"),
                    response_to: CxlRejResponseTo::Cancel,
                    reason: CxlRejReason::TooLateToCancel,
                    reported_status: None,
                    venue_code: 0,
                    ts: Timestamp(5),
                },
                &mut cbuf,
            )
            .expect("5: OnCancelReject");

        // (6) OnReplaced
        let _ = client
            .apply(
                ClientInput::OnReplaced {
                    target: OrderRef::Key(k1),
                    cl_ord_id: Some(cid("ZCRPL1")),
                    venue_order_id: Some(vid("ZCV1")),
                    obs_boundary: ob(3),
                    req_cl_ord_id: Some(cid("ZCRPL1")),
                    unsolicited: false,
                    new_venue_order_id: Some(vid("ZCV2")),
                    new_qty: nzq(120),
                    new_limit_px: FieldUpdate::Set(px(15100)),
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Set(Timestamp(20_000)),
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    resets_cum_baseline: false,
                    ts: Timestamp(6),
                },
                &mut cbuf,
            )
            .expect("6: OnReplaced");

        // (7) OnRestated
        let _ = client
            .apply(
                ClientInput::OnRestated {
                    target: OrderRef::Key(k1),
                    cl_ord_id: Some(cid("ZCRPL1")),
                    venue_order_id: Some(vid("ZCV2")),
                    obs_boundary: ob(4),
                    restatement_reason: ExecRestatementReason::BrokerOption,
                    triggered: false,
                    new_qty: Some(nzq(110)),
                    new_limit_px: None,
                    new_stop_px: None,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    reported_status: None,
                    ts: Timestamp(7),
                },
                &mut cbuf,
            )
            .expect("7: OnRestated");

        // (8) OnExecution
        let _ = client
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(k1),
                    cl_ord_id: Some(cid("ZCRPL1")),
                    venue_order_id: Some(vid("ZCV2")),
                    obs_boundary: ob(5),
                    exec_id: eid("ZCE1"),
                    last_qty: nzq(40),
                    last_px: px(15000),
                    reported_cum: Some(q(40)),
                    reported_leaves: Some(q(70)),
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: false,
                    ts: Timestamp(8),
                },
                &mut cbuf,
            )
            .expect("8: OnExecution");

        // (9) OnTradeCorrect
        let _ = client
            .apply(
                ClientInput::OnTradeCorrect {
                    target: OrderRef::Key(k1),
                    cl_ord_id: Some(cid("ZCRPL1")),
                    venue_order_id: Some(vid("ZCV2")),
                    obs_boundary: ob(6),
                    exec_id: eid("ZCECORR"),
                    exec_ref_id: eid("ZCE1"),
                    rev_num: None,
                    new_qty: nzq(30),
                    new_px: px(15050),
                    reported_cum: None,
                    reported_leaves: None,
                    reported_status: None,
                    freshness_proven: false,
                    predecessor_proven: false,
                    ts: Timestamp(9),
                },
                &mut cbuf,
            )
            .expect("9: OnTradeCorrect");

        // (10) OnTradeCancel
        let _ = client
            .apply(
                ClientInput::OnTradeCancel {
                    target: OrderRef::Key(k1),
                    cl_ord_id: Some(cid("ZCRPL1")),
                    venue_order_id: Some(vid("ZCV2")),
                    obs_boundary: ob(7),
                    exec_id: eid("ZCEBUST"),
                    exec_ref_id: eid("ZCE1"),
                    rev_num: None,
                    reported_cum: None,
                    reported_leaves: None,
                    reported_status: None,
                    freshness_proven: false,
                    predecessor_proven: false,
                    ts: Timestamp(10),
                },
                &mut cbuf,
            )
            .expect("10: OnTradeCancel");

        // (11) OnOrderSnapshot
        let _ = client
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(k1),
                    cl_ord_id: Some(cid("ZCRPL1")),
                    venue_order_id: Some(vid("ZCV2")),
                    snapshot: OrderSnapshot {
                        side: Side::Buy,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Day,
                        ack: AckState::Acknowledged,
                        closure: ClosureState::Open,
                        reported_status: None,
                        order_qty: nzq(110),
                        limit_px: Some(px(15100)),
                        stop_px: None,
                        expire_at: Some(Timestamp(20_000)),
                        is_triggered: false,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        cum_qty: q(0),
                        leaves_qty: Some(q(110)),
                        avg_px: None,
                        obs_boundary: ob(8),
                    },
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(11),
                },
                &mut cbuf,
            )
            .expect("11: OnOrderSnapshot");

        // (12) ClientTimer
        let _ = client
            .apply(
                ClientInput::ClientTimer {
                    key: k1,
                    deadline_rev: DeadlineRev::new(2),
                    now: Timestamp(25_000),
                },
                &mut cbuf,
            )
            .expect("12: ClientTimer");

        // (13) OnCanceled
        let _ = client
            .apply(
                ClientInput::OnCanceled {
                    target: OrderRef::Key(k1),
                    cl_ord_id: Some(cid("ZCRPL1")),
                    venue_order_id: Some(vid("ZCV2")),
                    obs_boundary: ob(9),
                    reported_cum: Some(q(0)),
                    reported_leaves: Some(q(0)),
                    reported_avg_px: None,
                    ts: Timestamp(12),
                },
                &mut cbuf,
            )
            .expect("13: OnCanceled");

        // (14) ClientPurge
        let _ = client
            .apply(
                ClientInput::ClientPurge {
                    key: k1,
                    confirm_discard_history: true,
                    ts: Timestamp(13),
                },
                &mut cbuf,
            )
            .expect("14: ClientPurge");

        // (15) SendAmbiguous, (16) SendFailed, (17) OrderNotFound
        let k2 = client
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cid("ZC2"),
                    instrument_id: inst("AAPL"),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: nzq(10),
                    limit_px: Some(px(10000)),
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(2),
                    ts: Timestamp(14),
                },
                &mut cbuf,
            )
            .expect("new 2")
            .key
            .expect("k2");
        let _ = client
            .apply(
                ClientInput::SendAmbiguous {
                    req_cl_ord_id: cid("ZC2"),
                    ts: Timestamp(15),
                },
                &mut cbuf,
            )
            .expect("15: SendAmbiguous");
        let _ = client
            .apply(
                ClientInput::SendFailed {
                    req_cl_ord_id: cid("ZC2"),
                    reason: LocalRejectReason::TransportDisconnected,
                    ts: Timestamp(16),
                },
                &mut cbuf,
            )
            .expect("16: SendFailed");
        let _ = client
            .apply(
                ClientInput::OrderNotFound {
                    target: OrderRef::Key(k2),
                    req_cl_ord_id: cid("ZC2"),
                    after_completed_send: true,
                    obs_boundary: ob(10),
                    ts: Timestamp(17),
                },
                &mut cbuf,
            )
            .expect("17: OrderNotFound");

        // (18) OnRejectNew
        let k3 = client
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cid("ZC3"),
                    instrument_id: inst("AAPL"),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: nzq(10),
                    limit_px: Some(px(10000)),
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(3),
                    ts: Timestamp(18),
                },
                &mut cbuf,
            )
            .expect("new 3")
            .key
            .expect("k3");
        let _ = client
            .apply(
                ClientInput::OnRejectNew {
                    target: OrderRef::Key(k3),
                    cl_ord_id: Some(cid("ZC3")),
                    venue_order_id: None,
                    obs_boundary: ob(11),
                    reason: OrdRejReason::Other,
                    venue_code: 0,
                    ts: Timestamp(19),
                },
                &mut cbuf,
            )
            .expect("18: OnRejectNew");

        // (19) OnExpired
        let k4 = client
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cid("ZC4"),
                    instrument_id: inst("AAPL"),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Day,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: nzq(10),
                    limit_px: Some(px(10000)),
                    stop_px: None,
                    expire_at: Some(Timestamp(10_000)),
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(4),
                    ts: Timestamp(20),
                },
                &mut cbuf,
            )
            .expect("new 4")
            .key
            .expect("k4");
        let _ = client
            .apply(
                ClientInput::OnExpired {
                    target: OrderRef::Key(k4),
                    cl_ord_id: Some(cid("ZC4")),
                    venue_order_id: None,
                    obs_boundary: ob(12),
                    reported_cum: None,
                    ts: Timestamp(21),
                },
                &mut cbuf,
            )
            .expect("19: OnExpired");

        // (20) AdoptOrder
        let _ = client
            .apply(
                ClientInput::AdoptOrder {
                    cl_ord_id: Some(cid("ZCADOPT")),
                    venue_order_id: Some(vid("ZCVADOPT")),
                    instrument_id: inst("MSFT"),
                    snapshot: OrderSnapshot {
                        side: Side::Sell,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Gtc,
                        ack: AckState::Acknowledged,
                        closure: ClosureState::Open,
                        reported_status: None,
                        order_qty: nzq(50),
                        limit_px: Some(px(20000)),
                        stop_px: None,
                        expire_at: None,
                        is_triggered: false,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        cum_qty: q(0),
                        leaves_qty: Some(q(50)),
                        avg_px: None,
                        obs_boundary: ob(13),
                    },
                    user_data: UserData(5),
                    ts: Timestamp(22),
                },
                &mut cbuf,
            )
            .expect("20: AdoptOrder");
    });

    assert_eq!(
        client_allocs, 0,
        "all 20 ClientInput variants must perform 0 heap allocations"
    );
}
