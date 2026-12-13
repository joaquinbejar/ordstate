//! Comprehensive C ABI layout canaries (all 60 concrete structs + all 37 output payload encodings).
//!
//! Run with `ORDSTATE_UPDATE_CANARIES=1` to regenerate `ordstate-ffi/tests/c/test_layout_canaries.c`.

use core::mem::{align_of, offset_of, size_of};
use std::fmt::Write as _;
#[cfg(not(miri))]
use std::path::PathBuf;

use ordstate::*;
use ordstate_core::prelude::*;

macro_rules! struct_fields {
    ($t:ty, [$($f:ident),* $(,)?]) => {
        (
            stringify!($t),
            size_of::<$t>(),
            align_of::<$t>(),
            vec![$((stringify!($f), offset_of!($t, $f))),*],
        )
    };
}

type StructLayout = (&'static str, usize, usize, Vec<(&'static str, usize)>);

fn all_abi_structs() -> Vec<StructLayout> {
    vec![
        struct_fields!(
            ordstate_price_spec_t,
            [
                kind,
                trail_offset_kind,
                peg_ref_price,
                trail_bps,
                offset_px,
                limit_offset_px
            ]
        ),
        struct_fields!(ordstate_field_update_price_t, [mantissa, scale, mode]),
        struct_fields!(ordstate_field_update_qty_t, [mantissa, scale, mode]),
        struct_fields!(ordstate_field_update_u64_t, [value, mode]),
        struct_fields!(ordstate_field_update_price_spec_t, [mode, value]),
        struct_fields!(
            ordstate_event_terms_t,
            [
                struct_size,
                ord_type,
                tif,
                is_triggered,
                has_expire_at,
                exec_inst,
                order_qty,
                limit_px,
                stop_px,
                display_qty,
                min_qty,
                price_spec,
                expire_at
            ]
        ),
        struct_fields!(
            ordstate_replace_terms_t,
            [
                struct_size,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                new_display_qty,
                new_min_qty,
                new_price_spec
            ]
        ),
        struct_fields!(
            ordstate_config_t,
            [
                struct_size,
                max_orders,
                max_aliases,
                max_aliases_per_order,
                max_ledger_entries,
                max_execs_per_order,
                max_seen_reports,
                allow_venue_ledger_eviction,
                emit_pending_cancel_report,
                hash_seed
            ]
        ),
        struct_fields!(ordstate_diag_t, [struct_size, code, msg_len, msg]),
        struct_fields!(ordstate_qty_t, [mantissa, scale]),
        struct_fields!(ordstate_opt_price_t, [mantissa, scale, is_some]),
        struct_fields!(
            ordstate_order_view_t,
            [
                struct_size,
                order_key,
                ord_status,
                ack,
                closure,
                closure_source,
                side,
                ord_type,
                tif,
                is_triggered,
                needs_reconciliation,
                history_incomplete,
                has_pending_cancel,
                has_pending_replace,
                term_price_scale,
                term_qty_scale,
                accepted_price_scale,
                accepted_qty_scale,
                acct_price_scale,
                acct_qty_scale,
                has_expire_at,
                order_qty,
                limit_px,
                stop_px,
                cum_executed,
                cum_accounted,
                cum_reported,
                leaves_qty,
                avg_px,
                expire_at,
                deadline_rev,
                ledger_remaining_share,
                seen_reports_remaining,
                user_data,
                exec_inst,
                display_qty,
                min_qty,
                price_spec,
                last_restate_rev
            ]
        ),
        struct_fields!(ordstate_obs_boundary_t, [epoch, seq, is_some]),
        struct_fields!(ordstate_opt_qty_t, [mantissa, scale, is_some]),
        struct_fields!(
            ordstate_order_snapshot_t,
            [
                struct_size,
                obs_boundary,
                side,
                ord_type,
                tif,
                ack,
                closure,
                reported_status,
                has_reported_status,
                has_expire_at,
                order_qty,
                limit_px,
                stop_px,
                expire_at,
                cum_qty,
                leaves_qty,
                avg_px,
                is_triggered,
                exec_inst,
                display_qty,
                min_qty,
                price_spec
            ]
        ),
        struct_fields!(
            ordstate_output_t,
            [
                struct_size,
                kind,
                sub_kind,
                ord_status,
                exec_type,
                order_key,
                venue_code,
                reason_code,
                flags,
                payload
            ]
        ),
        struct_fields!(
            ordstate_outcome_t,
            [
                struct_size,
                kind,
                reason,
                order_key,
                outputs_written,
                outputs_required,
                arena_written,
                arena_required
            ]
        ),
        struct_fields!(ordstate_bytes_t, [ptr, len]),
        struct_fields!(
            ordstate_client_send_new_t,
            [
                struct_size,
                cl_ord_id,
                instrument_id,
                side,
                ord_type,
                tif,
                term_price_scale,
                term_qty_scale,
                has_expire_at,
                qty,
                limit_px,
                stop_px,
                expire_at,
                exec_inst,
                display_qty,
                min_qty,
                price_spec,
                user_data,
                ts
            ]
        ),
        struct_fields!(ordstate_order_ref_t, [struct_size, kind, order_key, ext_id]),
        struct_fields!(
            ordstate_client_send_cancel_t,
            [struct_size, req_cl_ord_id, target, ts]
        ),
        struct_fields!(
            ordstate_client_send_replace_t,
            [
                struct_size,
                req_cl_ord_id,
                target,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_send_failed_t,
            [struct_size, req_cl_ord_id, reason, ts]
        ),
        struct_fields!(
            ordstate_client_send_ambiguous_t,
            [struct_size, req_cl_ord_id, ts]
        ),
        struct_fields!(
            ordstate_client_not_found_t,
            [
                struct_size,
                target,
                req_cl_ord_id,
                after_completed_send,
                obs_boundary,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_ack_new_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_reject_new_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                reason,
                venue_code,
                ts
            ]
        ),
        struct_fields!(ordstate_price_t, [mantissa, scale]),
        struct_fields!(
            ordstate_client_exec_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                exec_id,
                last_qty,
                last_px,
                reported_cum,
                reported_leaves,
                reported_avg_px,
                alias_segment,
                reported_status,
                has_reported_status,
                freshness_proven,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_canceled_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                reported_cum,
                reported_leaves,
                reported_avg_px,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_replaced_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                req_cl_ord_id,
                new_venue_order_id,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                unsolicited,
                resets_cum_baseline,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_expired_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                reported_cum,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_cancel_reject_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                req_cl_ord_id,
                response_to,
                reason,
                reported_status,
                has_reported_status,
                venue_code,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_restated_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                restatement_reason,
                triggered,
                reported_status,
                has_reported_status,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_trade_cancel_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                exec_id,
                exec_ref_id,
                rev_num,
                reported_cum,
                reported_leaves,
                has_rev_num,
                reported_status,
                has_reported_status,
                freshness_proven,
                predecessor_proven,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_trade_correct_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                obs_boundary,
                exec_id,
                exec_ref_id,
                rev_num,
                new_qty,
                new_px,
                reported_cum,
                reported_leaves,
                has_rev_num,
                reported_status,
                has_reported_status,
                freshness_proven,
                predecessor_proven,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_snapshot_t,
            [
                struct_size,
                target,
                cl_ord_id,
                venue_order_id,
                snapshot,
                resolved_cancel_req_id,
                resolved_replace_req_id,
                authoritative,
                cutover_proven,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_adopt_t,
            [
                struct_size,
                cl_ord_id,
                venue_order_id,
                instrument_id,
                snapshot,
                user_data,
                ts
            ]
        ),
        struct_fields!(
            ordstate_client_timer_t,
            [struct_size, key, deadline_rev, now]
        ),
        struct_fields!(
            ordstate_purge_t,
            [struct_size, key, confirm_discard_history, ts]
        ),
        struct_fields!(ordstate_span_t, [offset, len]),
        struct_fields!(
            ordstate_venue_snapshot_out_t,
            [
                struct_size,
                cl_ord_id,
                venue_order_id,
                instrument_id,
                ack,
                closure,
                side,
                ord_type,
                tif,
                is_triggered,
                term_price_scale,
                term_qty_scale,
                order_qty,
                limit_px,
                stop_px,
                cum_executed,
                notional_lo,
                notional_hi,
                expire_at,
                has_expire_at,
                has_pending_replace_expire_at,
                deadline_rev,
                user_data,
                pending_cancel_id,
                pending_replace_id,
                pending_replace_qty,
                pending_replace_limit_px,
                pending_replace_stop_px,
                pending_replace_expire_at,
                pending_replace_display_qty,
                pending_replace_min_qty,
                pending_replace_price_spec,
                exec_inst,
                display_qty,
                min_qty,
                price_spec,
                last_restate_rev
            ]
        ),
        struct_fields!(
            ordstate_venue_client_new_t,
            [
                struct_size,
                cl_ord_id,
                report_exec_id,
                instrument_id,
                side,
                ord_type,
                tif,
                term_price_scale,
                term_qty_scale,
                has_expire_at,
                qty,
                limit_px,
                stop_px,
                expire_at,
                exec_inst,
                display_qty,
                min_qty,
                price_spec,
                user_data,
                ts
            ]
        ),
        struct_fields!(
            ordstate_venue_client_cancel_t,
            [struct_size, cl_ord_id, orig_cl_ord_id, report_exec_id, ts]
        ),
        struct_fields!(
            ordstate_venue_client_replace_t,
            [
                struct_size,
                cl_ord_id,
                orig_cl_ord_id,
                report_exec_id,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                new_display_qty,
                new_min_qty,
                new_price_spec,
                ts
            ]
        ),
        struct_fields!(
            ordstate_venue_accept_new_t,
            [struct_size, key, exec_id, venue_order_id, ts]
        ),
        struct_fields!(
            ordstate_venue_reject_new_t,
            [struct_size, key, exec_id, reason, venue_code, ts]
        ),
        struct_fields!(
            ordstate_venue_accept_cancel_t,
            [struct_size, key, exec_id, req_cl_ord_id, ts]
        ),
        struct_fields!(
            ordstate_venue_reject_cancel_t,
            [struct_size, key, req_cl_ord_id, reason, venue_code, ts]
        ),
        struct_fields!(
            ordstate_venue_accept_replace_t,
            [
                struct_size,
                key,
                exec_id,
                req_cl_ord_id,
                new_venue_order_id,
                ts
            ]
        ),
        struct_fields!(
            ordstate_venue_reject_replace_t,
            [struct_size, key, req_cl_ord_id, reason, venue_code, ts]
        ),
        struct_fields!(
            ordstate_venue_fill_t,
            [struct_size, key, exec_id, last_qty, last_px, ts]
        ),
        struct_fields!(
            ordstate_venue_bust_t,
            [struct_size, key, exec_id, exec_ref_id, reopen, ts]
        ),
        struct_fields!(
            ordstate_venue_correct_t,
            [
                struct_size,
                key,
                exec_id,
                exec_ref_id,
                new_qty,
                new_px,
                reopen,
                ts
            ]
        ),
        struct_fields!(
            ordstate_venue_trigger_stop_t,
            [
                struct_size,
                key,
                exec_id,
                triggered_stop_px,
                activated_limit_px,
                ts
            ]
        ),
        struct_fields!(
            ordstate_venue_restate_t,
            [
                struct_size,
                key,
                exec_id,
                reason,
                restate_rev,
                new_stop_px,
                ts
            ]
        ),
        struct_fields!(
            ordstate_venue_expire_t,
            [
                struct_size,
                key,
                exec_id,
                expected_deadline_rev,
                has_expected_deadline_rev,
                ts
            ]
        ),
        struct_fields!(
            ordstate_venue_timer_t,
            [struct_size, key, deadline_rev, now]
        ),
        struct_fields!(
            ordstate_venue_snapshot_t,
            [
                struct_size,
                cl_ord_id,
                venue_order_id,
                instrument_id,
                ack,
                closure,
                side,
                ord_type,
                tif,
                is_triggered,
                term_price_scale,
                term_qty_scale,
                order_qty,
                limit_px,
                stop_px,
                cum_executed,
                notional_lo,
                notional_hi,
                expire_at,
                has_expire_at,
                has_pending_replace_expire_at,
                deadline_rev,
                user_data,
                pending_cancel_id,
                pending_replace_id,
                pending_replace_qty,
                pending_replace_limit_px,
                pending_replace_stop_px,
                pending_replace_expire_at,
                pending_replace_display_qty,
                pending_replace_min_qty,
                pending_replace_price_spec,
                exec_inst,
                display_qty,
                min_qty,
                price_spec,
                last_restate_rev
            ]
        ),
        struct_fields!(ordstate_venue_import_t, [struct_size, snapshot, ts]),
    ]
}

#[test]
fn test_all_60_abi_structs_and_c_canaries() {
    let structs = all_abi_structs();
    assert_eq!(structs.len(), 60, "must cover all 60 concrete ABI structs");
    let total_fields: usize = structs.iter().map(|(_, _, _, f)| f.len()).sum();
    assert!(
        total_fields >= 500,
        "unexpected field count: {total_fields}"
    );

    // Verify 64-bit target and key fixed layout guarantees on Rust side.
    assert_eq!(size_of::<usize>(), 8);
    assert_eq!(size_of::<ordstate_output_t>(), 128);
    assert_eq!(align_of::<ordstate_output_t>(), 8);
    assert_eq!(offset_of!(ordstate_output_t, payload), 24);
    assert_eq!(size_of::<ordstate_price_spec_t>(), 40);
    assert_eq!(size_of::<ordstate_event_terms_t>(), 144);
    assert_eq!(size_of::<ordstate_replace_terms_t>(), 152);

    let mut c = String::new();
    writeln!(
        c,
        "/* Auto-generated C11 ABI layout canaries for all 60 concrete structs ({total_fields} fields). */"
    )
    .unwrap();
    writeln!(
        c,
        "/* Verified against Rust layout by `ordstate-ffi/tests/abi_layout.rs`. */"
    )
    .unwrap();
    writeln!(c, "#include <stdalign.h>").unwrap();
    writeln!(c, "#include <stddef.h>").unwrap();
    writeln!(c, "#include <stdint.h>").unwrap();
    writeln!(c, "#include \"ordstate.h\"").unwrap();
    writeln!(c).unwrap();
    writeln!(
        c,
        "_Static_assert(sizeof(void *) == 8, \"64-bit target required\");"
    )
    .unwrap();
    writeln!(
        c,
        "_Static_assert(sizeof(size_t) == 8, \"64-bit size_t required\");"
    )
    .unwrap();
    writeln!(c).unwrap();

    for (name, sz, al, fields) in &structs {
        writeln!(
            c,
            "_Static_assert(sizeof({name}) == {sz}, \"sizeof({name}) == {sz}\");"
        )
        .unwrap();
        writeln!(
            c,
            "_Static_assert(_Alignof({name}) == {al}, \"alignof({name}) == {al}\");"
        )
        .unwrap();
        for (fname, off) in fields {
            writeln!(
                c,
                "_Static_assert(offsetof({name}, {fname}) == {off}, \"offsetof({name}, {fname}) == {off}\");"
            )
            .unwrap();
        }
    }

    writeln!(c).unwrap();
    writeln!(c, "int main(void) {{ return 0; }}").unwrap();

    #[cfg(not(miri))]
    if std::env::var("ORDSTATE_UPDATE_CANARIES").as_deref() == Ok("1") {
        let canary_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("c")
            .join("test_layout_canaries.c");
        std::fs::write(&canary_path, &c).expect("write test_layout_canaries.c");
        return;
    }

    let existing = include_str!("c/test_layout_canaries.c").replace("\r\n", "\n");
    assert_eq!(
        existing, c,
        "test_layout_canaries.c is out of date with Rust ABI struct layouts"
    );
}

#[test]
fn test_all_37_output_payload_encodings_and_worst_case_arena_bound() {
    let key = OrderKey::from_raw(0x0001_0000_0000_0007).expect("key");
    let cl = ClOrdId::try_new(b"CL1").expect("cl");
    let cl2 = ClOrdId::try_new(b"CL0").expect("cl2");
    let vid = VenueOrderId::try_new(b"V1").expect("vid");
    let eid = ExecId::try_new(b"E1").expect("eid");
    let eid2 = ExecId::try_new(b"E0").expect("eid2");
    let inst = InstrumentId::try_new(b"AAPL").expect("inst");
    let qty = Qty::try_new(10, 0).expect("qty");
    let nz_qty = NonZeroQty::try_new(10, 0).expect("nz_qty");
    let px = Price::try_new(10_000, 2).expect("px");
    let ts = Timestamp(123_456);
    let drev = DeadlineRev::new(3);
    let sample_terms = EventTerms {
        ord_type: OrdType::Limit,
        tif: TimeInForce::Day,
        is_triggered: false,
        exec_inst: ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
        order_qty: qty,
        limit_px: Some(px),
        stop_px: None,
        display_qty: Some(qty),
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: Some(ts),
    };
    let sample_replace_terms = ReplaceTerms {
        new_qty: nz_qty,
        new_limit_px: FieldUpdate::Set(px),
        new_stop_px: FieldUpdate::Keep,
        new_expire_at: FieldUpdate::Set(ts),
        new_display_qty: FieldUpdate::Clear,
        new_min_qty: FieldUpdate::Keep,
        new_price_spec: FieldUpdate::Keep,
    };

    let venue_outputs: Vec<(VenueOutput, u8)> = vec![
        (
            VenueOutput::EmitExecReport {
                order_key: Some(key),
                ord_status: OrdStatus::PartiallyFilled,
                exec_type: ExecType::Trade,
                venue_code: 42,
                ord_rej_reason: Some(OrdRejReason::Other),
                restatement_reason: Some(ExecRestatementReason::TriggerActivated),
                last_qty: qty,
                last_px: px,
                cum_qty: qty,
                leaves_qty: Qty::ZERO,
                avg_px: Some(px),
                exec_id: eid,
                exec_ref_id: Some(eid2),
                cl_ord_id: cl,
                orig_cl_ord_id: Some(cl2),
                venue_order_id: Some(vid),
                event_terms: Some(sample_terms),
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            VenueOutput::EmitCancelReject {
                order_key: Some(key),
                ord_status: OrdStatus::New,
                venue_code: 7,
                cl_ord_id: cl,
                orig_cl_ord_id: cl2,
                venue_order_id: Some(vid),
                response_to: CxlRejResponseTo::Cancel,
                cxl_rej_reason: CxlRejReason::TooLateToCancel,
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            VenueOutput::ScheduleTimer {
                order_key: key,
                deadline_rev: drev,
                expire_at: ts,
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            VenueOutput::CancelTimer {
                order_key: key,
                deadline_rev: drev,
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            VenueOutput::OrderStaged { order_key: key },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            VenueOutput::RequestStaged {
                order_key: key,
                req_cl_ord_id: cl,
                req_kind: RequestKind::Replace,
            },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            VenueOutput::StopTriggered { order_key: key },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            VenueOutput::ExpiryDue {
                order_key: key,
                deadline_rev: drev,
            },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            VenueOutput::OrderImported { order_key: key },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            VenueOutput::OrderPurged { order_key: key },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
    ];
    assert_eq!(venue_outputs.len(), 10);

    for (out, expected_kind) in venue_outputs {
        let mut arena = [0u8; 1024];
        let mut writer = ArenaWriter::new(&mut arena);
        let encoded = encode_venue_output(&out, &mut writer).expect("encode venue");
        assert_eq!(encoded.struct_size, 128);
        assert_eq!(encoded.kind, expected_kind);
        assert_eq!(encoded.order_key, key.to_raw());
        assert_eq!(writer.written(), out.arena_bytes());
    }

    let client_outputs: Vec<(ClientOutput, u8)> = vec![
        (
            ClientOutput::SendNewOrder {
                order_key: key,
                cl_ord_id: cl,
                instrument_id: inst,
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty,
                limit_px: Some(px),
                stop_px: None,
                expire_at: Some(ts),
                event_terms: sample_terms,
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            ClientOutput::SendCancelRequest {
                order_key: key,
                req_cl_ord_id: cl,
                orig_cl_ord_id: cl2,
                venue_order_id: Some(vid),
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            ClientOutput::SendReplaceRequest {
                order_key: key,
                req_cl_ord_id: cl,
                orig_cl_ord_id: cl2,
                venue_order_id: Some(vid),
                term_price_scale: 2,
                term_qty_scale: 0,
                new_qty: qty,
                replace_terms: sample_replace_terms,
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            ClientOutput::ScheduleTimer {
                order_key: key,
                deadline_rev: drev,
                expire_at: ts,
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            ClientOutput::CancelTimer {
                order_key: key,
                deadline_rev: drev,
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            ClientOutput::QueryOrder {
                order_key: key,
                reason: QueryReason::AmbiguousDelivery,
            },
            ORDSTATE_OUTPUT_KIND_EFFECT,
        ),
        (
            ClientOutput::OrderAcked {
                order_key: key,
                venue_order_id: Some(vid),
            },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::ExecutionApplied {
                order_key: key,
                exec_id: eid,
                qty,
                px,
            },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::ExecutionBusted {
                order_key: key,
                exec_id: eid,
                exec_ref_id: eid2,
            },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::ExecutionCorrected {
                order_key: key,
                exec_id: eid,
                exec_ref_id: eid2,
                new_qty: qty,
                new_px: px,
            },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::LevelAdjusted {
                order_key: key,
                delta_qty: -5,
                qty_scale: 0,
                reported_avg_px: Some(px),
            },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::TermsConverged {
                order_key: key,
                order_qty: qty,
                limit_px: Some(px),
                stop_px: None,
                expire_at: Some(ts),
            },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::LocalClosureReversed { order_key: key },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::OrderClosed {
                order_key: key,
                closure: ClosureState::Canceled,
                closure_source: ClosureSource::VenueFact,
            },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::OrderAdopted { order_key: key },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::OrderPurged { order_key: key },
            ORDSTATE_OUTPUT_KIND_NOTIFICATION,
        ),
        (
            ClientOutput::Overfill {
                order_key: key,
                cum_qty: qty,
                order_qty: qty,
            },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::Gap {
                order_key: key,
                missing_qty: qty,
            },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::UnsupportedStatus {
                order_key: key,
                fix_byte: b'6',
            },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::NumericOverflow { order_key: key },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::PostAckReject,
            },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::LateFillAfterClose {
                order_key: key,
                exec_id: eid,
            },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::AliasCapacityExceeded { order_key: key },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::AliasCollision {
                order_key: key,
                colliding_order_key: key,
                colliding_id: ExtId::try_from_bytes(b"CL1").expect("ext"),
            },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::UnknownExecInst {
                order_key: key,
                raw_bits: 1 << 31,
            },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::AllOrNonePartialClosure {
                order_key: key,
                cum_qty: qty,
                order_qty: qty,
            },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
        (
            ClientOutput::InvalidTermsForOrdType { order_key: key },
            ORDSTATE_OUTPUT_KIND_ANOMALY,
        ),
    ];
    assert_eq!(client_outputs.len(), 27);

    for (out, expected_kind) in client_outputs {
        let mut arena = [0u8; 1024];
        let mut writer = ArenaWriter::new(&mut arena);
        let encoded = encode_client_output(&out, &mut writer).expect("encode client");
        assert_eq!(encoded.struct_size, 128);
        assert_eq!(encoded.kind, expected_kind);
        assert_eq!(encoded.order_key, key.to_raw());
        assert_eq!(writer.written(), out.arena_bytes());
    }

    // Worst-case arena bound proof:
    // 1) Theoretical maximum single-call encoding: 1x EmitExecReport (5x64B IDs + 144B EventTerms = 464B)
    //    + 2x EmitCancelReject (2 x 3x64B IDs = 384B) = 848B <= 1024B.
    let max_bytes = [b'X'; 64];
    let worst_report = VenueOutput::EmitExecReport {
        order_key: Some(key),
        ord_status: OrdStatus::PartiallyFilled,
        exec_type: ExecType::TradeCorrect,
        venue_code: 0,
        ord_rej_reason: None,
        restatement_reason: None,
        last_qty: qty,
        last_px: px,
        cum_qty: qty,
        leaves_qty: Qty::ZERO,
        avg_px: Some(px),
        exec_id: ExecId::try_new(&max_bytes).expect("max"),
        exec_ref_id: Some(ExecId::try_new(&max_bytes).expect("max")),
        cl_ord_id: ClOrdId::try_new(&max_bytes).expect("max"),
        orig_cl_ord_id: Some(ClOrdId::try_new(&max_bytes).expect("max")),
        venue_order_id: Some(VenueOrderId::try_new(&max_bytes).expect("max")),
        event_terms: Some(sample_terms),
    };
    let worst_cxl_rej = VenueOutput::EmitCancelReject {
        order_key: Some(key),
        ord_status: OrdStatus::Expired,
        venue_code: 0,
        cl_ord_id: ClOrdId::try_new(&max_bytes).expect("max"),
        orig_cl_ord_id: ClOrdId::try_new(&max_bytes).expect("max"),
        venue_order_id: Some(VenueOrderId::try_new(&max_bytes).expect("max")),
        response_to: CxlRejResponseTo::Cancel,
        cxl_rej_reason: CxlRejReason::TooLateToCancel,
    };
    let mut arena = [0u8; MAX_ARENA_BYTES_PER_CALL];
    let mut writer = ArenaWriter::new(&mut arena);
    let _ = encode_venue_output(&worst_report, &mut writer).expect("worst-case report");
    let _ = encode_venue_output(&worst_cxl_rej, &mut writer).expect("worst-case cxl rej 1");
    let _ = encode_venue_output(&worst_cxl_rej, &mut writer).expect("worst-case cxl rej 2");
    assert_eq!(writer.written(), 464 + 192 + 192);
    assert_eq!(writer.written(), 848);
    assert!(writer.written() <= MAX_ARENA_BYTES_PER_CALL);

    // 2) Live FFI call with max 64B IDs + simultaneous PendingCancel + PendingReplace + EngineExpire:
    //    EmitExecReport(Expired) [336B] + 2x EmitCancelReject [384B] + CancelTimer [0B] = 720B.
    //    Prove atomic BUFFER_TOO_SMALL at 719B leaves order untouched, and retry at 720B succeeds!
    unsafe {
        let cfg = ordstate_config_t {
            struct_size: size_of::<ordstate_config_t>() as u32,
            max_orders: 8,
            max_aliases: 32,
            max_aliases_per_order: 8,
            max_ledger_entries: 32,
            max_execs_per_order: 8,
            max_seen_reports: 32,
            allow_venue_ledger_eviction: 0,
            emit_pending_cancel_report: 0,
            _reserved: [0; 6],
            hash_seed: [0x55; 16],
        };
        let mut h: *mut ordstate_venue_t = core::ptr::null_mut();
        assert_eq!(
            ordstate_venue_create(&cfg, &mut h, core::ptr::null_mut()),
            ORDSTATE_STATUS_OK
        );
        let mut out_buf = [ordstate_output_t::zeroed(); MAX_OUTPUTS_PER_CALL];
        let mut full_arena = [0u8; MAX_ARENA_BYTES_PER_CALL];
        let mut outcome = ordstate_outcome_t {
            struct_size: size_of::<ordstate_outcome_t>() as u32,
            ..ordstate_outcome_t::default()
        };

        let cl_init = [b'A'; 64];
        let cl_rpl = [b'B'; 64];
        let cl_cxl = [b'C'; 64];
        let vid_max = [b'V'; 64];
        let inst_max = [b'I'; 64];
        let ex_new = [b'1'; 64];
        let ex_ack = [b'2'; 64];
        let ex_rpl = [b'3'; 64];
        let ex_cxl = [b'4'; 64];
        let ex_exp = [b'5'; 64];

        let b64 = |arr: &[u8; 64]| ordstate_bytes_t {
            ptr: arr.as_ptr(),
            len: 64,
        };

        let cnew = ordstate_venue_client_new_t {
            struct_size: size_of::<ordstate_venue_client_new_t>() as u32,
            _pad0: 0,
            cl_ord_id: b64(&cl_init),
            report_exec_id: b64(&ex_new),
            instrument_id: b64(&inst_max),
            side: 0,
            ord_type: 1, // Limit
            tif: 0,      // Day
            term_price_scale: 2,
            term_qty_scale: 0,
            has_expire_at: 1,
            _pad1: [0; 2],
            qty: ordstate_qty_t {
                mantissa: 100,
                scale: 0,
                _pad: [0; 7],
            },
            limit_px: ordstate_opt_price_t {
                mantissa: 10_000,
                scale: 2,
                is_some: 1,
                _pad: [0; 6],
            },
            stop_px: ordstate_opt_price_t::default(),
            expire_at: 5_000,
            exec_inst: 0,
            _pad2: 0,
            display_qty: ordstate_opt_qty_t::default(),
            min_qty: ordstate_opt_qty_t::default(),
            price_spec: ordstate_price_spec_t::default(),
            user_data: 0,
            ts: 1,
        };
        assert_eq!(
            ordstate_venue_on_client_new(
                h,
                &cnew,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                full_arena.as_mut_ptr(),
                full_arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );
        let ok = outcome.order_key;

        let ack = ordstate_venue_accept_new_t {
            struct_size: size_of::<ordstate_venue_accept_new_t>() as u32,
            _pad0: 0,
            key: ok,
            exec_id: b64(&ex_ack),
            venue_order_id: b64(&vid_max),
            ts: 2,
        };
        assert_eq!(
            ordstate_venue_on_engine_accept_new(
                h,
                &ack,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                full_arena.as_mut_ptr(),
                full_arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );

        let crpl = ordstate_venue_client_replace_t {
            struct_size: size_of::<ordstate_venue_client_replace_t>() as u32,
            _pad0: 0,
            cl_ord_id: b64(&cl_rpl),
            orig_cl_ord_id: b64(&cl_init),
            report_exec_id: b64(&ex_rpl),
            new_qty: ordstate_qty_t {
                mantissa: 120,
                scale: 0,
                _pad: [0; 7],
            },
            new_limit_px: ordstate_field_update_price_t::default(),
            new_stop_px: ordstate_field_update_price_t::default(),
            new_expire_at: ordstate_field_update_u64_t::default(),
            new_display_qty: ordstate_field_update_qty_t::default(),
            new_min_qty: ordstate_field_update_qty_t::default(),
            new_price_spec: ordstate_field_update_price_spec_t::default(),
            ts: 3,
        };
        assert_eq!(
            ordstate_venue_on_client_replace(
                h,
                &crpl,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                full_arena.as_mut_ptr(),
                full_arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );

        let ccxl = ordstate_venue_client_cancel_t {
            struct_size: size_of::<ordstate_venue_client_cancel_t>() as u32,
            _pad0: 0,
            cl_ord_id: b64(&cl_cxl),
            orig_cl_ord_id: b64(&cl_init),
            report_exec_id: b64(&ex_cxl),
            ts: 4,
        };
        assert_eq!(
            ordstate_venue_on_client_cancel(
                h,
                &ccxl,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                full_arena.as_mut_ptr(),
                full_arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );

        let exp = ordstate_venue_expire_t {
            struct_size: size_of::<ordstate_venue_expire_t>() as u32,
            _pad0: 0,
            key: ok,
            exec_id: b64(&ex_exp),
            expected_deadline_rev: 0,
            has_expected_deadline_rev: 0,
            _pad1: [0; 7],
            ts: 5_000,
        };

        // Call with 719B arena (1 byte short!) -> BUFFER_TOO_SMALL, state MUST remain intact!
        let mut short_arena = [0u8; 719];
        assert_eq!(
            ordstate_venue_on_engine_expire(
                h,
                &exp,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                short_arena.as_mut_ptr(),
                short_arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_BUFFER_TOO_SMALL
        );
        assert_eq!(outcome.outputs_required, 4);
        assert_eq!(outcome.arena_required, 720);

        let mut view = ordstate_order_view_t {
            struct_size: size_of::<ordstate_order_view_t>() as u32,
            ..ordstate_order_view_t::default()
        };
        assert_eq!(
            ordstate_venue_get_order(h, ok, &mut view, core::ptr::null_mut()),
            ORDSTATE_STATUS_OK
        );
        assert_eq!(view.closure, 0); // Still Open!
        assert_eq!(view.has_pending_cancel, 1);
        assert_eq!(view.has_pending_replace, 1);

        // Retry with exact 720B arena -> OK, writes 4 outputs (2x EmitCancelReject + CancelTimer + EmitExecReport).
        let mut exact_arena = [0u8; 720];
        assert_eq!(
            ordstate_venue_on_engine_expire(
                h,
                &exp,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                exact_arena.as_mut_ptr(),
                exact_arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );
        assert_eq!(outcome.outputs_written, 4);
        assert_eq!(outcome.arena_written, 720);

        assert_eq!(
            ordstate_venue_get_order(h, ok, &mut view, core::ptr::null_mut()),
            ORDSTATE_STATUS_OK
        );
        assert_eq!(view.closure, 3); // Expired
        assert_eq!(view.has_pending_cancel, 0);
        assert_eq!(view.has_pending_replace, 0);

        ordstate_venue_free(h);
    }
}
