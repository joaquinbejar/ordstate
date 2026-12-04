/* Full 65-symbol C11 coverage test for `ordstate-ffi`. */
#include <assert.h>
#include <stdint.h>
#include <string.h>

#include "ordstate.h"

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
    cfg.max_orders = 16;
    cfg.max_aliases = 64;
    cfg.max_aliases_per_order = 8;
    cfg.max_ledger_entries = 64;
    cfg.max_execs_per_order = 16;
    cfg.max_seen_reports = 64;
    cfg.hash_seed[0] = 0x5A;
    return cfg;
}

static ordstate_diag_t make_diag(void) {
    ordstate_diag_t d;
    memset(&d, 0, sizeof(d));
    d.struct_size = (uint32_t)sizeof(d);
    return d;
}

static ordstate_outcome_t make_outcome(void) {
    ordstate_outcome_t o;
    memset(&o, 0, sizeof(o));
    o.struct_size = (uint32_t)sizeof(o);
    return o;
}

static ordstate_order_ref_t ref_key(uint64_t key) {
    ordstate_order_ref_t r;
    memset(&r, 0, sizeof(r));
    r.struct_size = (uint32_t)sizeof(r);
    r.kind = 0; /* KEY */
    r.order_key = key;
    return r;
}

static ordstate_obs_boundary_t ob(uint64_t epoch, uint64_t seq) {
    ordstate_obs_boundary_t b;
    memset(&b, 0, sizeof(b));
    b.is_some = 1;
    b.epoch = epoch;
    b.seq = seq;
    return b;
}

#define OUT_ARGS out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL, sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag

static void test_common_symbols(void) {
    assert(ordstate_abi_version_major() == 1u);
    assert(ordstate_abi_version_minor() == 0u);
    assert(ordstate_abi_capabilities() == 0u);
}

static void test_all_venue_symbols(void) {
    ordstate_config_t cfg = make_config();
    ordstate_diag_t diag = make_diag();
    ordstate_outcome_t outcome = make_outcome();
    ordstate_output_t out_buf[ORDSTATE_MAX_OUTPUTS_PER_CALL];
    uint8_t arena[ORDSTATE_MAX_ARENA_BYTES_PER_CALL];
    uintptr_t arena_used = 0;

    ordstate_venue_t *v = NULL;
    ordstate_venue_t *v_replay = NULL;
    assert(ordstate_venue_create(&cfg, &v, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_venue_create(&cfg, &v_replay, &diag) == ORDSTATE_STATUS_OK);

    uint8_t digest[32];
    assert(ordstate_venue_config_digest(v, &digest, &diag) == ORDSTATE_STATUS_OK);

    /* 1. ClientNewOrder (StopLimit + Day) */
    ordstate_venue_client_new_t cnew;
    memset(&cnew, 0, sizeof(cnew));
    cnew.struct_size = (uint32_t)sizeof(cnew);
    cnew.cl_ord_id = cbytes("VC1");
    cnew.report_exec_id = cbytes("VR1");
    cnew.instrument_id = cbytes("AAPL");
    cnew.side = 0;
    cnew.ord_type = 3; /* StopLimit */
    cnew.tif = 0;      /* Day */
    cnew.term_price_scale = 2;
    cnew.term_qty_scale = 0;
    cnew.qty.mantissa = 100;
    cnew.limit_px.mantissa = 10000;
    cnew.limit_px.scale = 2;
    cnew.limit_px.is_some = 1;
    cnew.stop_px.mantissa = 9900;
    cnew.stop_px.scale = 2;
    cnew.stop_px.is_some = 1;
    cnew.has_expire_at = 1;
    cnew.expire_at = 5000;
    cnew.ts = 100;
    assert(ordstate_venue_on_client_new(v, &cnew, OUT_ARGS) == ORDSTATE_STATUS_OK);
    uint64_t k1 = outcome.order_key;

    /* Replay last record into v_replay */
    uint8_t rec_buf[ORDSTATE_MAX_RECORD_BYTES];
    uintptr_t rec_len = 0;
    assert(ordstate_venue_last_record(v, rec_buf, sizeof(rec_buf), &rec_len, &diag) == ORDSTATE_STATUS_OK);
    assert(rec_len > 0);
    assert(ordstate_venue_replay_record(v_replay, rec_buf, rec_len, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 2. EngineAcceptNew */
    ordstate_venue_accept_new_t anew;
    memset(&anew, 0, sizeof(anew));
    anew.struct_size = (uint32_t)sizeof(anew);
    anew.key = k1;
    anew.exec_id = cbytes("VE_ACK");
    anew.venue_order_id = cbytes("VV1");
    anew.ts = 200;
    assert(ordstate_venue_on_engine_accept_new(v, &anew, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* Queries: get_order, get_cl_ord_id, get_venue_order_id, get_instrument_id, iter_orders, export_order */
    ordstate_order_view_t view;
    memset(&view, 0, sizeof(view));
    view.struct_size = (uint32_t)sizeof(view);
    assert(ordstate_venue_get_order(v, k1, &view, &diag) == ORDSTATE_STATUS_OK);

    uint8_t id_buf[64];
    uintptr_t id_len = 0;
    assert(ordstate_venue_get_cl_ord_id(v, k1, id_buf, sizeof(id_buf), &id_len, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_venue_get_venue_order_id(v, k1, id_buf, sizeof(id_buf), &id_len, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_venue_get_instrument_id(v, k1, id_buf, sizeof(id_buf), &id_len, &diag) == ORDSTATE_STATUS_OK);

    uint32_t vcursor = 0;
    uint64_t keys[8];
    uintptr_t nkeys = 0;
    assert(ordstate_venue_iter_orders(v, &vcursor, keys, 8, &nkeys, &diag) == ORDSTATE_STATUS_OK);
    assert(nkeys == 1 && keys[0] == k1);

    ordstate_venue_snapshot_out_t snap_out;
    memset(&snap_out, 0, sizeof(snap_out));
    snap_out.struct_size = (uint32_t)sizeof(snap_out);
    assert(ordstate_venue_export_order(v, k1, &snap_out, arena, 1024, &arena_used, &diag) == ORDSTATE_STATUS_OK);

    /* 3. EngineTriggerStop */
    ordstate_venue_trigger_stop_t trig;
    memset(&trig, 0, sizeof(trig));
    trig.struct_size = (uint32_t)sizeof(trig);
    trig.key = k1;
    trig.ts = 250;
    assert(ordstate_venue_on_engine_trigger_stop(v, &trig, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 4. ClientReplaceRequest + EngineRejectReplace */
    ordstate_venue_client_replace_t crpl;
    memset(&crpl, 0, sizeof(crpl));
    crpl.struct_size = (uint32_t)sizeof(crpl);
    crpl.cl_ord_id = cbytes("VC_RPL1");
    crpl.orig_cl_ord_id = cbytes("VC1");
    crpl.report_exec_id = cbytes("VR_RPL1");
    crpl.new_qty.mantissa = 120;
    crpl.new_limit_px.mantissa = 10100;
    crpl.new_limit_px.scale = 2;
    crpl.new_limit_px.mode = ORDSTATE_FIELD_UPDATE_SET;
    crpl.new_stop_px.mode = ORDSTATE_FIELD_UPDATE_KEEP;
    crpl.new_expire_at.value = 6000;
    crpl.new_expire_at.mode = ORDSTATE_FIELD_UPDATE_SET;
    crpl.ts = 300;
    assert(ordstate_venue_on_client_replace(v, &crpl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_venue_reject_replace_t rrpl;
    memset(&rrpl, 0, sizeof(rrpl));
    rrpl.struct_size = (uint32_t)sizeof(rrpl);
    rrpl.key = k1;
    rrpl.req_cl_ord_id = cbytes("VC_RPL1");
    rrpl.reason = 0;
    rrpl.ts = 310;
    assert(ordstate_venue_on_engine_reject_replace(v, &rrpl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 5. ClientReplaceRequest + EngineAcceptReplace */
    crpl.cl_ord_id = cbytes("VC_RPL2");
    crpl.report_exec_id = cbytes("VR_RPL2");
    crpl.ts = 320;
    assert(ordstate_venue_on_client_replace(v, &crpl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_venue_accept_replace_t arpl;
    memset(&arpl, 0, sizeof(arpl));
    arpl.struct_size = (uint32_t)sizeof(arpl);
    arpl.key = k1;
    arpl.exec_id = cbytes("VE_RPL2");
    arpl.req_cl_ord_id = cbytes("VC_RPL2");
    arpl.new_venue_order_id = cbytes("VV2");
    arpl.ts = 330;
    assert(ordstate_venue_on_engine_accept_replace(v, &arpl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 6. EngineFill + EngineCorrect + EngineBust */
    ordstate_venue_fill_t fill;
    memset(&fill, 0, sizeof(fill));
    fill.struct_size = (uint32_t)sizeof(fill);
    fill.key = k1;
    fill.exec_id = cbytes("VE_F1");
    fill.last_qty.mantissa = 40;
    fill.last_px.mantissa = 10000;
    fill.last_px.scale = 2;
    fill.ts = 400;
    assert(ordstate_venue_on_engine_fill(v, &fill, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_venue_correct_t corr;
    memset(&corr, 0, sizeof(corr));
    corr.struct_size = (uint32_t)sizeof(corr);
    corr.key = k1;
    corr.exec_id = cbytes("VE_CORR1");
    corr.exec_ref_id = cbytes("VE_F1");
    corr.new_qty.mantissa = 30;
    corr.new_px.mantissa = 10050;
    corr.new_px.scale = 2;
    corr.reopen = 1;
    corr.ts = 410;
    assert(ordstate_venue_on_engine_correct(v, &corr, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_venue_bust_t bust;
    memset(&bust, 0, sizeof(bust));
    bust.struct_size = (uint32_t)sizeof(bust);
    bust.key = k1;
    bust.exec_id = cbytes("VE_BUST1");
    bust.exec_ref_id = cbytes("VE_F1");
    bust.reopen = 1;
    bust.ts = 420;
    assert(ordstate_venue_on_engine_bust(v, &bust, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 7. ClientCancelRequest + EngineRejectCancel */
    ordstate_venue_client_cancel_t ccxl;
    memset(&ccxl, 0, sizeof(ccxl));
    ccxl.struct_size = (uint32_t)sizeof(ccxl);
    ccxl.cl_ord_id = cbytes("VC_CXL1");
    ccxl.orig_cl_ord_id = cbytes("VC_RPL2");
    ccxl.report_exec_id = cbytes("VR_CXL1");
    ccxl.ts = 500;
    assert(ordstate_venue_on_client_cancel(v, &ccxl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_venue_reject_cancel_t rcxl;
    memset(&rcxl, 0, sizeof(rcxl));
    rcxl.struct_size = (uint32_t)sizeof(rcxl);
    rcxl.key = k1;
    rcxl.req_cl_ord_id = cbytes("VC_CXL1");
    rcxl.reason = 0;
    rcxl.ts = 510;
    assert(ordstate_venue_on_engine_reject_cancel(v, &rcxl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 8. VenueTimer + EngineExpire + VenuePurge */
    ordstate_venue_timer_t vtim;
    memset(&vtim, 0, sizeof(vtim));
    vtim.struct_size = (uint32_t)sizeof(vtim);
    vtim.key = k1;
    vtim.deadline_rev = 2;
    vtim.now = 7000;
    assert(ordstate_venue_on_timer(v, &vtim, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_venue_expire_t vexp;
    memset(&vexp, 0, sizeof(vexp));
    vexp.struct_size = (uint32_t)sizeof(vexp);
    vexp.key = k1;
    vexp.exec_id = cbytes("VE_EXP1");
    vexp.has_expected_deadline_rev = 0;
    vexp.ts = 7001;
    assert(ordstate_venue_on_engine_expire(v, &vexp, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_purge_t purge;
    memset(&purge, 0, sizeof(purge));
    purge.struct_size = (uint32_t)sizeof(purge);
    purge.key = k1;
    purge.confirm_discard_history = 1;
    purge.ts = 7002;
    assert(ordstate_venue_purge(v, &purge, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 9. EngineRejectNew on a 2nd order + EngineAcceptCancel on a 3rd + VenueImportOrder */
    cnew.cl_ord_id = cbytes("VC2");
    cnew.report_exec_id = cbytes("VR2");
    cnew.ord_type = 1;
    cnew.stop_px.is_some = 0;
    cnew.ts = 8000;
    assert(ordstate_venue_on_client_new(v, &cnew, OUT_ARGS) == ORDSTATE_STATUS_OK);
    uint64_t k2 = outcome.order_key;

    ordstate_venue_reject_new_t rnew;
    memset(&rnew, 0, sizeof(rnew));
    rnew.struct_size = (uint32_t)sizeof(rnew);
    rnew.key = k2;
    rnew.exec_id = cbytes("VE_REJ2");
    rnew.reason = 0;
    rnew.ts = 8001;
    assert(ordstate_venue_on_engine_reject_new(v, &rnew, OUT_ARGS) == ORDSTATE_STATUS_OK);

    cnew.cl_ord_id = cbytes("VC3");
    cnew.report_exec_id = cbytes("VR3");
    cnew.ts = 8010;
    assert(ordstate_venue_on_client_new(v, &cnew, OUT_ARGS) == ORDSTATE_STATUS_OK);
    uint64_t k3 = outcome.order_key;

    ordstate_venue_accept_cancel_t acxl;
    memset(&acxl, 0, sizeof(acxl));
    acxl.struct_size = (uint32_t)sizeof(acxl);
    acxl.key = k3;
    acxl.exec_id = cbytes("VE_CXL3");
    acxl.ts = 8011;
    assert(ordstate_venue_on_engine_accept_cancel(v, &acxl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_venue_import_t vimp;
    memset(&vimp, 0, sizeof(vimp));
    vimp.struct_size = (uint32_t)sizeof(vimp);
    vimp.snapshot.struct_size = (uint32_t)sizeof(vimp.snapshot);
    vimp.snapshot.instrument_id = cbytes("MSFT");
    vimp.snapshot.cl_ord_id = cbytes("VC_IMP");
    vimp.snapshot.venue_order_id = cbytes("VV_IMP");
    vimp.snapshot.ack = 1;
    vimp.snapshot.closure = 0;
    vimp.snapshot.side = 0;
    vimp.snapshot.ord_type = 1;
    vimp.snapshot.tif = 1;
    vimp.snapshot.term_price_scale = 2;
    vimp.snapshot.term_qty_scale = 0;
    vimp.snapshot.order_qty.mantissa = 50;
    vimp.snapshot.limit_px.mantissa = 20000;
    vimp.snapshot.limit_px.scale = 2;
    vimp.snapshot.limit_px.is_some = 1;
    vimp.ts = 8020;
    assert(ordstate_venue_import_order(v, &vimp, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 12. EngineRestate (65th symbol) on TrailingStop */
    ordstate_venue_client_new_t tnew;
    memset(&tnew, 0, sizeof(tnew));
    tnew.struct_size = (uint32_t)sizeof(tnew);
    tnew.cl_ord_id = cbytes("VC_TR1");
    tnew.report_exec_id = cbytes("VR_TR1");
    tnew.instrument_id = cbytes("NVDA");
    tnew.side = 1;
    tnew.ord_type = 4; /* TrailingStop */
    tnew.tif = 1;      /* Gtc */
    tnew.term_price_scale = 2;
    tnew.term_qty_scale = 0;
    tnew.qty.mantissa = 25;
    tnew.price_spec.kind = ORDSTATE_PRICE_SPEC_TRAIL;
    tnew.price_spec.trail_offset_kind = ORDSTATE_TRAIL_OFFSET_BPS;
    tnew.price_spec.trail_bps = 100;
    tnew.ts = 950;
    assert(ordstate_venue_on_client_new(v, &tnew, OUT_ARGS) == ORDSTATE_STATUS_OK);
    uint64_t k_tr = outcome.order_key;

    anew.key = k_tr;
    anew.exec_id = cbytes("VE_TR_ACK");
    anew.venue_order_id = cbytes("VV_TR1");
    anew.ts = 960;
    assert(ordstate_venue_on_engine_accept_new(v, &anew, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_venue_restate_t vrst;
    memset(&vrst, 0, sizeof(vrst));
    vrst.struct_size = (uint32_t)sizeof(vrst);
    vrst.key = k_tr;
    vrst.exec_id = cbytes("VE_TR_RS1");
    vrst.reason = 4; /* BrokerOption */
    vrst.restate_rev = 1;
    vrst.new_stop_px.mantissa = 12000;
    vrst.new_stop_px.scale = 2;
    vrst.ts = 970;
    assert(ordstate_venue_on_engine_restate(v, &vrst, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_venue_free(v);
    ordstate_venue_free(v_replay);
}

static void test_all_client_symbols(void) {
    ordstate_config_t cfg = make_config();
    ordstate_diag_t diag = make_diag();
    ordstate_outcome_t outcome = make_outcome();
    ordstate_output_t out_buf[ORDSTATE_MAX_OUTPUTS_PER_CALL];
    uint8_t arena[ORDSTATE_MAX_ARENA_BYTES_PER_CALL];

    ordstate_client_t *c = NULL;
    ordstate_client_t *c_replay = NULL;
    assert(ordstate_client_create(&cfg, &c, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_client_create(&cfg, &c_replay, &diag) == ORDSTATE_STATUS_OK);

    uint8_t digest[32];
    assert(ordstate_client_config_digest(c, &digest, &diag) == ORDSTATE_STATUS_OK);

    /* 1. SendNew */
    ordstate_client_send_new_t snew;
    memset(&snew, 0, sizeof(snew));
    snew.struct_size = (uint32_t)sizeof(snew);
    snew.cl_ord_id = cbytes("CC1");
    snew.instrument_id = cbytes("AAPL");
    snew.side = 0;
    snew.ord_type = 1;
    snew.tif = 0; /* Day */
    snew.term_price_scale = 2;
    snew.term_qty_scale = 0;
    snew.qty.mantissa = 100;
    snew.limit_px.mantissa = 10000;
    snew.limit_px.scale = 2;
    snew.limit_px.is_some = 1;
    snew.has_expire_at = 1;
    snew.expire_at = 5000;
    snew.ts = 100;
    assert(ordstate_client_send_new(c, &snew, OUT_ARGS) == ORDSTATE_STATUS_OK);
    uint64_t k1 = outcome.order_key;

    /* Replay last record into c_replay */
    uint8_t rec_buf[ORDSTATE_MAX_RECORD_BYTES];
    uintptr_t rec_len = 0;
    assert(ordstate_client_last_record(c, rec_buf, sizeof(rec_buf), &rec_len, &diag) == ORDSTATE_STATUS_OK);
    assert(rec_len > 0);
    assert(ordstate_client_replay_record(c_replay, rec_buf, rec_len, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 2. OnAckNew */
    ordstate_client_ack_new_t ack;
    memset(&ack, 0, sizeof(ack));
    ack.struct_size = (uint32_t)sizeof(ack);
    ack.target = ref_key(k1);
    ack.cl_ord_id = cbytes("CC1");
    ack.venue_order_id = cbytes("CV1");
    ack.obs_boundary = ob(1, 1);
    ack.ts = 120;
    assert(ordstate_client_on_ack_new(c, &ack, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 3. SendReplace + SendCancel + query all getters */
    ordstate_client_send_replace_t srpl;
    memset(&srpl, 0, sizeof(srpl));
    srpl.struct_size = (uint32_t)sizeof(srpl);
    srpl.req_cl_ord_id = cbytes("CC_RPL1");
    srpl.target = ref_key(k1);
    srpl.new_qty.mantissa = 120;
    srpl.new_limit_px.mantissa = 10100;
    srpl.new_limit_px.scale = 2;
    srpl.new_limit_px.mode = ORDSTATE_FIELD_UPDATE_SET;
    srpl.new_expire_at.value = 6000;
    srpl.new_expire_at.mode = ORDSTATE_FIELD_UPDATE_SET;
    srpl.ts = 130;
    assert(ordstate_client_send_replace(c, &srpl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_send_cancel_t scxl;
    memset(&scxl, 0, sizeof(scxl));
    scxl.struct_size = (uint32_t)sizeof(scxl);
    scxl.req_cl_ord_id = cbytes("CC_CXL1");
    scxl.target = ref_key(k1);
    scxl.ts = 140;
    assert(ordstate_client_send_cancel(c, &scxl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_order_view_t view;
    memset(&view, 0, sizeof(view));
    view.struct_size = (uint32_t)sizeof(view);
    assert(ordstate_client_get_order(c, k1, &view, &diag) == ORDSTATE_STATUS_OK);

    uint8_t id_buf[64];
    uintptr_t id_len = 0;
    assert(ordstate_client_get_cl_ord_id(c, k1, id_buf, sizeof(id_buf), &id_len, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_client_get_venue_order_id(c, k1, id_buf, sizeof(id_buf), &id_len, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_client_get_instrument_id(c, k1, id_buf, sizeof(id_buf), &id_len, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_client_get_pending_cancel_id(c, k1, id_buf, sizeof(id_buf), &id_len, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_client_get_pending_replace_id(c, k1, id_buf, sizeof(id_buf), &id_len, &diag) == ORDSTATE_STATUS_OK);

    ordstate_order_snapshot_t csnap_out;
    memset(&csnap_out, 0, sizeof(csnap_out));
    csnap_out.struct_size = (uint32_t)sizeof(csnap_out);
    assert(ordstate_client_export_order(c, k1, &csnap_out, &diag) == ORDSTATE_STATUS_OK);

    uint32_t ccursor = 0;
    uint64_t keys[8];
    uintptr_t nkeys = 0;
    assert(ordstate_client_iter_orders(c, &ccursor, keys, 8, &nkeys, &diag) == ORDSTATE_STATUS_OK);
    assert(nkeys == 1 && keys[0] == k1);

    /* 4. OnCancelReject + OnReplaced + OnRestated */
    ordstate_client_cancel_reject_t crej;
    memset(&crej, 0, sizeof(crej));
    crej.struct_size = (uint32_t)sizeof(crej);
    crej.target = ref_key(k1);
    crej.obs_boundary = ob(1, 2);
    crej.req_cl_ord_id = cbytes("CC_CXL1");
    crej.response_to = 0;
    crej.reason = 0;
    crej.ts = 150;
    assert(ordstate_client_on_cancel_reject(c, &crej, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_replaced_t rpl;
    memset(&rpl, 0, sizeof(rpl));
    rpl.struct_size = (uint32_t)sizeof(rpl);
    rpl.target = ref_key(k1);
    rpl.cl_ord_id = cbytes("CC_RPL1");
    rpl.obs_boundary = ob(1, 3);
    rpl.req_cl_ord_id = cbytes("CC_RPL1");
    rpl.new_venue_order_id = cbytes("CV2");
    rpl.new_qty.mantissa = 120;
    rpl.new_limit_px.mantissa = 10100;
    rpl.new_limit_px.scale = 2;
    rpl.new_limit_px.mode = ORDSTATE_FIELD_UPDATE_SET;
    rpl.new_expire_at.value = 6000;
    rpl.new_expire_at.mode = ORDSTATE_FIELD_UPDATE_SET;
    rpl.ts = 160;
    assert(ordstate_client_on_replaced(c, &rpl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_restated_t rest;
    memset(&rest, 0, sizeof(rest));
    rest.struct_size = (uint32_t)sizeof(rest);
    rest.target = ref_key(k1);
    rest.obs_boundary = ob(1, 4);
    rest.restatement_reason = 0;
    rest.new_qty.mantissa = 110;
    rest.new_qty.is_some = 1;
    rest.ts = 170;
    assert(ordstate_client_on_restated(c, &rest, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 5. OnExecution + OnTradeCorrect + OnTradeCancel */
    ordstate_client_exec_t exec;
    memset(&exec, 0, sizeof(exec));
    exec.struct_size = (uint32_t)sizeof(exec);
    exec.target = ref_key(k1);
    exec.obs_boundary = ob(1, 5);
    exec.exec_id = cbytes("CE1");
    exec.last_qty.mantissa = 40;
    exec.last_px.mantissa = 10000;
    exec.last_px.scale = 2;
    exec.ts = 180;
    assert(ordstate_client_on_execution(c, &exec, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_trade_correct_t tcorr;
    memset(&tcorr, 0, sizeof(tcorr));
    tcorr.struct_size = (uint32_t)sizeof(tcorr);
    tcorr.target = ref_key(k1);
    tcorr.obs_boundary = ob(1, 6);
    tcorr.exec_id = cbytes("CE_CORR");
    tcorr.exec_ref_id = cbytes("CE1");
    tcorr.new_qty.mantissa = 30;
    tcorr.new_px.mantissa = 10050;
    tcorr.new_px.scale = 2;
    tcorr.ts = 190;
    assert(ordstate_client_on_trade_correct(c, &tcorr, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_trade_cancel_t tcxl;
    memset(&tcxl, 0, sizeof(tcxl));
    tcxl.struct_size = (uint32_t)sizeof(tcxl);
    tcxl.target = ref_key(k1);
    tcxl.obs_boundary = ob(1, 7);
    tcxl.exec_id = cbytes("CE_BUST");
    tcxl.exec_ref_id = cbytes("CE1");
    tcxl.ts = 200;
    assert(ordstate_client_on_trade_cancel(c, &tcxl, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 6. OnOrderSnapshot + ClientTimer + OnCanceled + ClientPurge */
    ordstate_client_snapshot_t csnap;
    memset(&csnap, 0, sizeof(csnap));
    csnap.struct_size = (uint32_t)sizeof(csnap);
    csnap.target = ref_key(k1);
    csnap.snapshot.struct_size = (uint32_t)sizeof(csnap.snapshot);
    csnap.snapshot.side = 0;
    csnap.snapshot.ord_type = 1;
    csnap.snapshot.tif = 0;
    csnap.snapshot.ack = 1;
    csnap.snapshot.closure = 0;
    csnap.snapshot.order_qty.mantissa = 110;
    csnap.snapshot.limit_px.mantissa = 10100;
    csnap.snapshot.limit_px.scale = 2;
    csnap.snapshot.limit_px.is_some = 1;
    csnap.snapshot.has_expire_at = 1;
    csnap.snapshot.expire_at = 6000;
    csnap.snapshot.obs_boundary = ob(1, 8);
    csnap.authoritative = 1;
    csnap.cutover_proven = 1;
    csnap.ts = 210;
    assert(ordstate_client_on_order_snapshot(c, &csnap, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_timer_t ctim;
    memset(&ctim, 0, sizeof(ctim));
    ctim.struct_size = (uint32_t)sizeof(ctim);
    ctim.key = k1;
    ctim.deadline_rev = 2;
    ctim.now = 7000;
    assert(ordstate_client_on_timer(c, &ctim, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_canceled_t ccanceled;
    memset(&ccanceled, 0, sizeof(ccanceled));
    ccanceled.struct_size = (uint32_t)sizeof(ccanceled);
    ccanceled.target = ref_key(k1);
    ccanceled.obs_boundary = ob(1, 9);
    ccanceled.ts = 220;
    assert(ordstate_client_on_canceled(c, &ccanceled, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_purge_t purge;
    memset(&purge, 0, sizeof(purge));
    purge.struct_size = (uint32_t)sizeof(purge);
    purge.key = k1;
    purge.confirm_discard_history = 1;
    purge.ts = 230;
    assert(ordstate_client_purge(c, &purge, OUT_ARGS) == ORDSTATE_STATUS_OK);

    /* 7. SendAmbiguous, SendFailed, OrderNotFound, OnRejectNew, OnExpired, AdoptOrder */
    snew.cl_ord_id = cbytes("CC2");
    snew.ts = 300;
    assert(ordstate_client_send_new(c, &snew, OUT_ARGS) == ORDSTATE_STATUS_OK);
    uint64_t k2 = outcome.order_key;

    ordstate_client_send_ambiguous_t samb;
    memset(&samb, 0, sizeof(samb));
    samb.struct_size = (uint32_t)sizeof(samb);
    samb.req_cl_ord_id = cbytes("CC2");
    samb.ts = 300;
    assert(ordstate_client_on_send_ambiguous(c, &samb, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_send_failed_t sfail;
    memset(&sfail, 0, sizeof(sfail));
    sfail.struct_size = (uint32_t)sizeof(sfail);
    sfail.req_cl_ord_id = cbytes("CC2");
    sfail.reason = 0;
    sfail.ts = 301;
    assert(ordstate_client_on_send_failed(c, &sfail, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_not_found_t nf;
    memset(&nf, 0, sizeof(nf));
    nf.struct_size = (uint32_t)sizeof(nf);
    nf.target = ref_key(k2);
    nf.req_cl_ord_id = cbytes("CC2");
    nf.after_completed_send = 1;
    nf.obs_boundary = ob(1, 10);
    nf.ts = 302;
    assert(ordstate_client_on_order_not_found(c, &nf, OUT_ARGS) == ORDSTATE_STATUS_OK);

    snew.cl_ord_id = cbytes("CC3");
    snew.ts = 310;
    assert(ordstate_client_send_new(c, &snew, OUT_ARGS) == ORDSTATE_STATUS_OK);
    uint64_t k3 = outcome.order_key;

    ordstate_client_reject_new_t rnew;
    memset(&rnew, 0, sizeof(rnew));
    rnew.struct_size = (uint32_t)sizeof(rnew);
    rnew.target = ref_key(k3);
    rnew.obs_boundary = ob(1, 11);
    rnew.reason = 0;
    rnew.ts = 311;
    assert(ordstate_client_on_reject_new(c, &rnew, OUT_ARGS) == ORDSTATE_STATUS_OK);

    snew.cl_ord_id = cbytes("CC4");
    snew.ts = 320;
    assert(ordstate_client_send_new(c, &snew, OUT_ARGS) == ORDSTATE_STATUS_OK);
    uint64_t k4 = outcome.order_key;

    ordstate_client_expired_t cexp;
    memset(&cexp, 0, sizeof(cexp));
    cexp.struct_size = (uint32_t)sizeof(cexp);
    cexp.target = ref_key(k4);
    cexp.obs_boundary = ob(1, 12);
    cexp.ts = 321;
    assert(ordstate_client_on_expired(c, &cexp, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_adopt_t adopt;
    memset(&adopt, 0, sizeof(adopt));
    adopt.struct_size = (uint32_t)sizeof(adopt);
    adopt.cl_ord_id = cbytes("CC_ADOPT");
    adopt.venue_order_id = cbytes("CV_ADOPT");
    adopt.instrument_id = cbytes("MSFT");
    adopt.snapshot.struct_size = (uint32_t)sizeof(adopt.snapshot);
    adopt.snapshot.side = 0;
    adopt.snapshot.ord_type = 1;
    adopt.snapshot.tif = 1;
    adopt.snapshot.ack = 1;
    adopt.snapshot.closure = 0;
    adopt.snapshot.order_qty.mantissa = 50;
    adopt.snapshot.limit_px.mantissa = 20000;
    adopt.snapshot.limit_px.scale = 2;
    adopt.snapshot.limit_px.is_some = 1;
    adopt.ts = 330;
    assert(ordstate_client_adopt_order(c, &adopt, OUT_ARGS) == ORDSTATE_STATUS_OK);

    ordstate_client_free(c);
    ordstate_client_free(c_replay);
}

int main(void) {
    test_common_symbols();
    test_all_venue_symbols();
    test_all_client_symbols();
    return 0;
}
