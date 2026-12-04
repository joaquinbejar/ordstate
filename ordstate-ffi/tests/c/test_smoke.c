#include <assert.h>
#include <stdalign.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#include "ordstate.h"

/* Compile-time ABI layout canaries (LP64 and LLP64). */
_Static_assert(sizeof(void *) == 8, "ordstate C ABI requires 64-bit pointers");
_Static_assert(sizeof(ordstate_output_t) == 128, "ordstate_output_t must be exactly 128 bytes");
_Static_assert(alignof(ordstate_output_t) == 8, "ordstate_output_t must be 8-byte aligned");
_Static_assert(offsetof(ordstate_output_t, struct_size) == 0, "struct_size @ 0");
_Static_assert(offsetof(ordstate_output_t, kind) == 4, "kind @ 4");
_Static_assert(offsetof(ordstate_output_t, sub_kind) == 5, "sub_kind @ 5");
_Static_assert(offsetof(ordstate_output_t, ord_status) == 6, "ord_status @ 6");
_Static_assert(offsetof(ordstate_output_t, exec_type) == 7, "exec_type @ 7");
_Static_assert(offsetof(ordstate_output_t, order_key) == 8, "order_key @ 8");
_Static_assert(offsetof(ordstate_output_t, venue_code) == 16, "venue_code @ 16");
_Static_assert(offsetof(ordstate_output_t, reason_code) == 20, "reason_code @ 20");
_Static_assert(offsetof(ordstate_output_t, flags) == 21, "flags @ 21");
_Static_assert(offsetof(ordstate_output_t, payload) == 24, "payload @ 24");

static ordstate_bytes_t cbytes(const char *s) {
    ordstate_bytes_t b;
    b.ptr = (const uint8_t *)s;
    b.len = s ? strlen(s) : 0u;
    return b;
}

static ordstate_config_t make_config(void) {
    ordstate_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.struct_size = (uint32_t)sizeof(cfg);
    cfg.max_orders = 8;
    cfg.max_aliases = 32;
    cfg.max_aliases_per_order = 4;
    cfg.max_ledger_entries = 32;
    cfg.max_execs_per_order = 8;
    cfg.max_seen_reports = 32;
    cfg.hash_seed[0] = 0x42;
    return cfg;
}

static void test_venue_e2e_and_export_replay(void) {
    ordstate_config_t cfg = make_config();
    ordstate_venue_t *venue = NULL;
    ordstate_diag_t diag;
    memset(&diag, 0, sizeof(diag));
    diag.struct_size = (uint32_t)sizeof(diag);

    assert(ordstate_venue_create(&cfg, &venue, &diag) == ORDSTATE_STATUS_OK);
    assert(venue != NULL);

    uint8_t digest[32];
    assert(ordstate_venue_config_digest(venue, &digest, &diag) == ORDSTATE_STATUS_OK);

    ordstate_output_t out_buf[ORDSTATE_MAX_OUTPUTS_PER_CALL];
    uint8_t arena[ORDSTATE_MAX_ARENA_BYTES_PER_CALL];
    ordstate_outcome_t outcome;
    memset(&outcome, 0, sizeof(outcome));
    outcome.struct_size = (uint32_t)sizeof(outcome);

    /* 1. ClientNewOrder with buffer starvation probe -> BUFFER_TOO_SMALL + zero mutation. */
    ordstate_venue_client_new_t req_new;
    memset(&req_new, 0, sizeof(req_new));
    req_new.struct_size = (uint32_t)sizeof(req_new);
    req_new.cl_ord_id = cbytes("C-NEW-1");
    req_new.report_exec_id = cbytes("R-NEW-1");
    req_new.instrument_id = cbytes("AAPL");
    req_new.side = 0; /* Buy */
    req_new.ord_type = 1; /* Limit */
    req_new.tif = 1; /* Gtc */
    req_new.term_price_scale = 2;
    req_new.term_qty_scale = 0;
    req_new.qty.mantissa = 100;
    req_new.qty.scale = 0;
    req_new.limit_px.mantissa = 15000;
    req_new.limit_px.scale = 2;
    req_new.limit_px.is_some = 1;
    req_new.user_data = 99;
    req_new.ts = 1000;

    assert(ordstate_venue_on_client_new(
               venue, &req_new, NULL, 0, sizeof(ordstate_output_t), NULL, 0, &outcome, &diag) ==
           ORDSTATE_STATUS_BUFFER_TOO_SMALL);
    assert(outcome.outputs_required == 1);

    /* Retry with full buffers succeeds. */
    assert(ordstate_venue_on_client_new(
               venue, &req_new, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(outcome.kind == 0);
    assert(outcome.outputs_written == 1);
    uint64_t key = outcome.order_key;
    assert(key != 0);

    uint8_t rec_new[ORDSTATE_MAX_RECORD_BYTES];
    size_t rec_new_len = 0;
    assert(ordstate_venue_last_record(venue, rec_new, sizeof(rec_new), &rec_new_len, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(rec_new_len > 6);

    /* 2. EngineAcceptNew */
    ordstate_venue_accept_new_t req_ack;
    memset(&req_ack, 0, sizeof(req_ack));
    req_ack.struct_size = (uint32_t)sizeof(req_ack);
    req_ack.key = key;
    req_ack.exec_id = cbytes("E-ACK-1");
    req_ack.venue_order_id = cbytes("V-1");
    req_ack.ts = 2000;
    assert(ordstate_venue_on_engine_accept_new(
               venue, &req_ack, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    uint8_t rec_ack[ORDSTATE_MAX_RECORD_BYTES];
    size_t rec_ack_len = 0;
    assert(ordstate_venue_last_record(venue, rec_ack, sizeof(rec_ack), &rec_ack_len, &diag) ==
           ORDSTATE_STATUS_OK);

    /* 3. EngineFill (partial 40) */
    ordstate_venue_fill_t req_fill;
    memset(&req_fill, 0, sizeof(req_fill));
    req_fill.struct_size = (uint32_t)sizeof(req_fill);
    req_fill.key = key;
    req_fill.exec_id = cbytes("E-FILL-1");
    req_fill.last_qty.mantissa = 40;
    req_fill.last_qty.scale = 0;
    req_fill.last_px.mantissa = 15000;
    req_fill.last_px.scale = 2;
    req_fill.ts = 3000;
    assert(ordstate_venue_on_engine_fill(
               venue, &req_fill, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);

    ordstate_order_view_t view;
    memset(&view, 0, sizeof(view));
    view.struct_size = (uint32_t)sizeof(view);
    assert(ordstate_venue_get_order(venue, key, &view, &diag) == ORDSTATE_STATUS_OK);
    assert(view.ord_status == 2); /* PartiallyFilled */
    assert(view.cum_executed.mantissa == 40);
    assert(view.leaves_qty.mantissa == 60);

    /* 4. Export to caller-owned arena, free old handle, verify arena survives! */
    ordstate_venue_snapshot_out_t exported;
    memset(&exported, 0, sizeof(exported));
    exported.struct_size = (uint32_t)sizeof(exported);
    uint8_t exp_arena[256];
    size_t exp_len = 0;
    assert(ordstate_venue_export_order(
               venue, key, &exported, exp_arena, sizeof(exp_arena), &exp_len, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(exp_len > 0);
    ordstate_venue_free(venue);

    assert(exported.cl_ord_id.len == 7);
    assert(memcmp(exp_arena + exported.cl_ord_id.offset, "C-NEW-1", 7) == 0);

    /* 5. Replay into fresh handle suppresses side effects. */
    ordstate_venue_t *replayed = NULL;
    assert(ordstate_venue_create(&cfg, &replayed, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_venue_replay_record(
               replayed, rec_new, rec_new_len, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(ordstate_venue_replay_record(
               replayed, rec_ack, rec_ack_len, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(outcome.outputs_written == 0); /* EmitExecReport suppressed on replay */
    ordstate_venue_free(replayed);
}

static void test_client_e2e(void) {
    ordstate_config_t cfg = make_config();
    ordstate_client_t *client = NULL;
    ordstate_diag_t diag;
    memset(&diag, 0, sizeof(diag));
    diag.struct_size = (uint32_t)sizeof(diag);

    assert(ordstate_client_create(&cfg, &client, &diag) == ORDSTATE_STATUS_OK);
    assert(client != NULL);

    ordstate_output_t out_buf[ORDSTATE_MAX_OUTPUTS_PER_CALL];
    uint8_t arena[ORDSTATE_MAX_ARENA_BYTES_PER_CALL];
    ordstate_outcome_t outcome;
    memset(&outcome, 0, sizeof(outcome));
    outcome.struct_size = (uint32_t)sizeof(outcome);

    ordstate_client_send_new_t snew;
    memset(&snew, 0, sizeof(snew));
    snew.struct_size = (uint32_t)sizeof(snew);
    snew.cl_ord_id = cbytes("CL-1");
    snew.instrument_id = cbytes("MSFT");
    snew.side = 1; /* Sell */
    snew.ord_type = 1; /* Limit */
    snew.tif = 1; /* Gtc */
    snew.term_price_scale = 2;
    snew.term_qty_scale = 0;
    snew.qty.mantissa = 50;
    snew.qty.scale = 0;
    snew.limit_px.mantissa = 40000;
    snew.limit_px.scale = 2;
    snew.limit_px.is_some = 1;
    snew.ts = 100;

    assert(ordstate_client_send_new(
               client, &snew, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    uint64_t key = outcome.order_key;
    assert(key != 0);

    /* Iter orders */
    uint32_t cursor = 0;
    uint64_t keys[4];
    size_t written = 0;
    assert(ordstate_client_iter_orders(client, &cursor, keys, 4, &written, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(written == 1);
    assert(keys[0] == key);

    /* Export snapshot */
    ordstate_order_snapshot_t snap;
    memset(&snap, 0, sizeof(snap));
    snap.struct_size = (uint32_t)sizeof(snap);
    assert(ordstate_client_export_order(client, key, &snap, &diag) == ORDSTATE_STATUS_OK);
    assert(snap.order_qty.mantissa == 50);

    ordstate_client_free(client);
}

static void test_v02_trailing_stop_limit_c11_e2e_and_client_loopback(void) {
    ordstate_config_t cfg = make_config();
    ordstate_diag_t diag;
    memset(&diag, 0, sizeof(diag));
    diag.struct_size = (uint32_t)sizeof(diag);

    ordstate_venue_t *venue = NULL;
    ordstate_client_t *client = NULL;
    assert(ordstate_venue_create(&cfg, &venue, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_client_create(&cfg, &client, &diag) == ORDSTATE_STATUS_OK);

    ordstate_output_t out_buf[ORDSTATE_MAX_OUTPUTS_PER_CALL];
    uint8_t arena[ORDSTATE_MAX_ARENA_BYTES_PER_CALL];
    ordstate_outcome_t outcome;
    memset(&outcome, 0, sizeof(outcome));
    outcome.struct_size = (uint32_t)sizeof(outcome);

    /* 1. Client SendNew (TrailingStopLimit, Absolute 2.00, limit_offset 0.50) */
    ordstate_client_send_new_t cnew;
    memset(&cnew, 0, sizeof(cnew));
    cnew.struct_size = (uint32_t)sizeof(cnew);
    cnew.cl_ord_id = cbytes("TSL-C1");
    cnew.instrument_id = cbytes("NVDA");
    cnew.side = 1;     /* Sell */
    cnew.ord_type = 5; /* TrailingStopLimit */
    cnew.tif = 1;      /* Gtc */
    cnew.term_price_scale = 2;
    cnew.term_qty_scale = 0;
    cnew.qty.mantissa = 100;
    cnew.price_spec.kind = ORDSTATE_PRICE_SPEC_TRAIL;
    cnew.price_spec.trail_offset_kind = ORDSTATE_TRAIL_OFFSET_ABSOLUTE;
    cnew.price_spec.offset_px.mantissa = 200;
    cnew.price_spec.offset_px.scale = 2;
    cnew.price_spec.offset_px.is_some = 1;
    cnew.price_spec.limit_offset_px.mantissa = 50;
    cnew.price_spec.limit_offset_px.scale = 2;
    cnew.price_spec.limit_offset_px.is_some = 1;
    cnew.ts = 100;

    assert(ordstate_client_send_new(
               client, &cnew, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    uint64_t ck = outcome.order_key;
    assert(ck != 0 && outcome.outputs_written == 1);

    /* Decode ordstate_event_terms_t from SendNewOrder payload[56..64] via memcpy (no UB). */
    ordstate_span_t terms_span;
    memcpy(&terms_span, out_buf[0].payload + 56, sizeof(terms_span));
    assert(terms_span.len == sizeof(ordstate_event_terms_t));
    ordstate_event_terms_t c_terms;
    memcpy(&c_terms, arena + terms_span.offset, sizeof(c_terms));
    assert(c_terms.ord_type == 5);
    assert(c_terms.price_spec.kind == ORDSTATE_PRICE_SPEC_TRAIL);
    assert(c_terms.price_spec.offset_px.mantissa == 200);

    /* 2. Venue ClientNewOrder + EngineAcceptNew */
    ordstate_venue_client_new_t vnew;
    memset(&vnew, 0, sizeof(vnew));
    vnew.struct_size = (uint32_t)sizeof(vnew);
    vnew.cl_ord_id = cbytes("TSL-C1");
    vnew.report_exec_id = cbytes("R-1");
    vnew.instrument_id = cbytes("NVDA");
    vnew.side = 1;
    vnew.ord_type = 5;
    vnew.tif = 1;
    vnew.term_price_scale = 2;
    vnew.term_qty_scale = 0;
    vnew.qty.mantissa = 100;
    vnew.price_spec = c_terms.price_spec;
    vnew.ts = 100;
    assert(ordstate_venue_on_client_new(
               venue, &vnew, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    uint64_t vk = outcome.order_key;

    ordstate_venue_accept_new_t vack;
    memset(&vack, 0, sizeof(vack));
    vack.struct_size = (uint32_t)sizeof(vack);
    vack.key = vk;
    vack.exec_id = cbytes("EA-1");
    vack.venue_order_id = cbytes("V-TSL-1");
    vack.ts = 200;
    assert(ordstate_venue_on_engine_accept_new(
               venue, &vack, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);

    ordstate_client_ack_new_t cack;
    memset(&cack, 0, sizeof(cack));
    cack.struct_size = (uint32_t)sizeof(cack);
    cack.target.struct_size = (uint32_t)sizeof(cack.target);
    cack.target.kind = 0;
    cack.target.order_key = ck;
    cack.cl_ord_id = cbytes("TSL-C1");
    cack.venue_order_id = cbytes("V-TSL-1");
    cack.obs_boundary.is_some = 1;
    cack.obs_boundary.epoch = 1;
    cack.obs_boundary.seq = 1;
    cack.ts = 200;
    assert(ordstate_client_on_ack_new(
               client, &cack, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);

    /* 3. Client SendReplace (qty=150, Keep stop_px) -> decode ordstate_replace_terms_t via memcpy */
    ordstate_client_send_replace_t crpl;
    memset(&crpl, 0, sizeof(crpl));
    crpl.struct_size = (uint32_t)sizeof(crpl);
    crpl.req_cl_ord_id = cbytes("TSL-C2");
    crpl.target = cack.target;
    crpl.new_qty.mantissa = 150;
    crpl.ts = 250;
    assert(ordstate_client_send_replace(
               client, &crpl, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    ordstate_span_t rpl_span;
    memcpy(&rpl_span, out_buf[0].payload + 64, sizeof(rpl_span));
    assert(rpl_span.len == sizeof(ordstate_replace_terms_t));
    ordstate_replace_terms_t rpl_terms;
    memcpy(&rpl_terms, arena + rpl_span.offset, sizeof(rpl_terms));
    assert(rpl_terms.new_qty.mantissa == 150);
    assert(rpl_terms.new_stop_px.mode == ORDSTATE_FIELD_UPDATE_KEEP);

    /* 4. Venue EngineRestate A(rev=1, 100.00) -> B(rev=2, 105.00) -> A(rev=1, 100.00) [Stale!] */
    ordstate_venue_restate_t rs;
    memset(&rs, 0, sizeof(rs));
    rs.struct_size = (uint32_t)sizeof(rs);
    rs.key = vk;
    rs.exec_id = cbytes("RS-1");
    rs.reason = 4; /* BrokerOption */
    rs.restate_rev = 1;
    rs.new_stop_px.mantissa = 10000;
    rs.new_stop_px.scale = 2;
    rs.ts = 300;
    assert(ordstate_venue_on_engine_restate(
               venue, &rs, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(outcome.kind == 0);

    rs.exec_id = cbytes("RS-2");
    rs.restate_rev = 2;
    rs.new_stop_px.mantissa = 10500;
    rs.ts = 310;
    assert(ordstate_venue_on_engine_restate(
               venue, &rs, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(outcome.kind == 0);

    /* Retry A (rev=1) -> Ignored(Stale) */
    rs.exec_id = cbytes("RS-1");
    rs.restate_rev = 1;
    rs.new_stop_px.mantissa = 10000;
    rs.ts = 320;
    assert(ordstate_venue_on_engine_restate(
               venue, &rs, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(outcome.kind == 1); /* Ignored */

    /* 5. Venue EngineTriggerStop -> emits StopTriggered + EmitExecReport(Restated, TriggerActivated) */
    ordstate_venue_trigger_stop_t trig;
    memset(&trig, 0, sizeof(trig));
    trig.struct_size = (uint32_t)sizeof(trig);
    trig.key = vk;
    trig.exec_id = cbytes("TRIG-1");
    trig.triggered_stop_px.mantissa = 10500;
    trig.triggered_stop_px.scale = 2;
    trig.triggered_stop_px.is_some = 1;
    trig.activated_limit_px.mantissa = 10450;
    trig.activated_limit_px.scale = 2;
    trig.activated_limit_px.is_some = 1;
    trig.ts = 400;
    assert(ordstate_venue_on_engine_trigger_stop(
               venue, &trig, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(outcome.outputs_written == 2);

    /* Decode ordstate_event_terms_t from EmitExecReport payload[88..96] via memcpy. */
    ordstate_event_terms_t trig_terms;
    memset(&trig_terms, 0, sizeof(trig_terms));
    int found_trig_report = 0;
    for (uint32_t i = 0; i < outcome.outputs_written; ++i) {
        if (out_buf[i].kind == 0 && out_buf[i].sub_kind == 0) {
            assert(out_buf[i].payload[84] == 7); /* ExecRestatementReason::TriggerActivated */
            assert(out_buf[i].payload[85] == 1);
            ordstate_span_t sp;
            memcpy(&sp, out_buf[i].payload + 88, sizeof(sp));
            assert(sp.len == sizeof(ordstate_event_terms_t));
            memcpy(&trig_terms, arena + sp.offset, sizeof(trig_terms));
            found_trig_report = 1;
        }
    }
    assert(found_trig_report == 1);
    assert(trig_terms.is_triggered == 1);
    assert(trig_terms.limit_px.is_some == 1 && trig_terms.limit_px.mantissa == 10450);

    /* 6. Client loopback: OnRestated(triggered=1) -> client matches venue BEFORE any fill! */
    ordstate_client_restated_t crest;
    memset(&crest, 0, sizeof(crest));
    crest.struct_size = (uint32_t)sizeof(crest);
    crest.target = cack.target;
    crest.obs_boundary.is_some = 1;
    crest.obs_boundary.epoch = 1;
    crest.obs_boundary.seq = 2;
    crest.restatement_reason = 7; /* TriggerActivated */
    crest.triggered = 1;
    crest.new_limit_px = trig_terms.limit_px;
    crest.new_stop_px = trig_terms.stop_px;
    crest.ts = 400;
    assert(ordstate_client_on_restated(
               client, &crest, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);

    ordstate_order_view_t vv, cv;
    memset(&vv, 0, sizeof(vv));
    memset(&cv, 0, sizeof(cv));
    vv.struct_size = (uint32_t)sizeof(vv);
    cv.struct_size = (uint32_t)sizeof(cv);
    assert(ordstate_venue_get_order(venue, vk, &vv, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_client_get_order(client, ck, &cv, &diag) == ORDSTATE_STATUS_OK);
    assert(vv.is_triggered == 1 && cv.is_triggered == 1);
    assert(vv.limit_px.mantissa == 10450 && cv.limit_px.mantissa == 10450);
    assert(vv.stop_px.mantissa == 10500 && cv.stop_px.mantissa == 10500);
    assert(vv.last_restate_rev == 2);

    ordstate_venue_free(venue);
    ordstate_client_free(client);
}

int main(void) {
    assert(ordstate_abi_version_major() == 1u);
    assert(ordstate_abi_version_minor() == 0u);
    assert(ordstate_abi_capabilities() == 0u);
    test_venue_e2e_and_export_replay();
    test_client_e2e();
    test_v02_trailing_stop_limit_c11_e2e_and_client_loopback();
    return 0;
}
