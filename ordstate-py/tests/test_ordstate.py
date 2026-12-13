import pytest

from ordstate import (
    CLEAR,
    ClientRegistry,
    OrderSnapshot,
    Price,
    Qty,
    RegistryConfig,
    VenueOrderSnapshot,
    VenueRegistry,
    __version__,
)


def test_version_and_fixed_point():
    assert __version__ == "1.4.0"

    p1 = Price.from_str("101.25")
    p2 = Price(1012500, 4)
    assert p1 == p2
    assert p1.to_decimal_str() == "101.25"

    q1 = Qty.from_str("50.5")
    q2 = Qty(50500, 3)
    assert q1 == q2
    assert q1.to_decimal_str() == "50.5"

    with pytest.raises(ValueError):
        Price(1, 13)
    with pytest.raises(ValueError):
        Qty.from_str("-1.0")


def test_venue_full_lifecycle_and_replay():
    cfg = RegistryConfig(max_orders=16)
    reg = VenueRegistry(cfg)
    assert reg.is_empty()
    assert len(reg.config_digest()) == 32

    records = []

    res = reg.client_new_order(
        cl_ord_id="V-ORD-1",
        report_exec_id="R-0",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.50"),
        ts=1_000,
    )
    records.append(reg.last_record())
    assert res["outcome"]["kind"] == "applied"
    assert res["outputs"][0]["kind"] == "order_staged"
    key = res["outputs"][0]["order_key"]
    assert reg.resolve_cl_ord_id("V-ORD-1") == key

    res = reg.engine_accept_new(key, "E-1", "VID-1", ts=2_000)
    records.append(reg.last_record())
    assert res["outputs"][0]["kind"] == "emit_exec_report"
    assert res["outputs"][0]["exec_type"] == "new"
    assert reg.resolve_venue_order_id("VID-1") == key

    # Two partial fills -> exact fixed-point VWAP: (40*100.20 + 60*100.40)/100 = 100.32
    reg.engine_fill(key, "F-1", Qty.from_str("40"), Price.from_str("100.20"), ts=3_000)
    records.append(reg.last_record())
    reg.engine_fill(key, "F-2", Qty.from_str("60"), Price.from_str("100.40"), ts=4_000)
    records.append(reg.last_record())

    view = reg.get_order(key)
    assert view.ord_status == "filled"
    assert view.cum_executed == Qty.from_str("100")
    assert view.leaves_qty == Qty.from_str("0")
    assert view.avg_px == Price.from_str("100.32")

    # Deterministic replay into a fresh registry suppresses side effects
    replay_reg = VenueRegistry(cfg)
    for rec in records:
        r = replay_reg.replay_record(rec)
        assert r["outcome"]["kind"] == "applied"
        for out in r["outputs"]:
            assert not out["is_side_effect"]

    rview = replay_reg.get_order(key)
    assert rview.ord_status == "filled"
    assert rview.cum_executed == view.cum_executed
    assert rview.avg_px == view.avg_px

    # Purge terminal order
    reg.purge_order(key, ts=5_000)
    assert len(reg) == 0


def test_venue_replace_and_cancel():
    reg = VenueRegistry(RegistryConfig(max_orders=8))
    res = reg.client_new_order(
        cl_ord_id="O-1",
        report_exec_id="R-0",
        instrument_id="MSFT",
        side="sell",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("10"),
        limit_px=Price.from_str("250.00"),
        ts=100,
    )
    key = res["outputs"][0]["order_key"]
    reg.engine_accept_new(key, "E-1", "VID-10", ts=200)

    reg.client_replace_request(
        cl_ord_id="O-2",
        orig_cl_ord_id="O-1",
        report_exec_id="R-1",
        new_qty=Qty.from_str("15"),
        new_limit_px=Price.from_str("255.00"),
        ts=300,
    )
    reg.engine_accept_replace(key, "E-2", "O-2", ts=400)
    view = reg.get_order(key)
    assert view.order_qty == Qty.from_str("15")
    assert view.limit_px == Price.from_str("255.00")

    reg.client_cancel_request("O-3", "O-2", "R-2", ts=500)
    reg.engine_accept_cancel(key, "E-3", "O-3", ts=600)
    assert reg.get_order(key).ord_status == "canceled"


def test_client_lifecycle_and_replay():
    cfg = RegistryConfig(max_orders=16)
    cli = ClientRegistry(cfg)
    assert cli.is_empty()

    records = []

    res = cli.send_new(
        cl_ord_id="C-1",
        instrument_id="NVDA",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("50"),
        limit_px=Price.from_str("12.50"),
        ts=1_000,
    )
    records.append(cli.last_record())
    key = res["outputs"][0]["order_key"]
    assert cli.get_order(key).ord_status == "pending_new"

    cli.on_ack_new(key, ts=2_000, cl_ord_id="C-1", venue_order_id="B-100")
    records.append(cli.last_record())
    assert cli.get_order(key).ord_status == "new"
    assert cli.resolve_venue_order_id("B-100") == key

    cli.on_execution(
        key,
        exec_id="EX-1",
        last_qty=Qty.from_str("20"),
        last_px=Price.from_str("12.40"),
        ts=3_000,
        reported_cum=Qty.from_str("20"),
        reported_leaves=Qty.from_str("30"),
    )
    records.append(cli.last_record())
    view = cli.get_order(key)
    assert view.ord_status == "partially_filled"
    assert view.cum_executed == Qty.from_str("20")
    assert view.leaves_qty == Qty.from_str("30")
    assert view.avg_px == Price.from_str("12.40")

    cli.send_cancel("C-2", key, ts=4_000)
    records.append(cli.last_record())
    assert cli.get_order(key).ord_status == "pending_cancel"

    cli.on_canceled(key, ts=5_000, cl_ord_id="C-2", venue_order_id="B-100")
    records.append(cli.last_record())
    assert cli.get_order(key).ord_status == "canceled"

    # Replay into fresh client registry
    replay_cli = ClientRegistry(cfg)
    for rec in records:
        r = replay_cli.replay_record(rec)
        assert r["outcome"]["kind"] == "applied"
    assert replay_cli.get_order(key).ord_status == "canceled"
    assert replay_cli.get_order(key).cum_executed == Qty.from_str("20")


def test_issue_42_venue_output_fields_and_reject_reasons():
    reg = VenueRegistry(RegistryConfig(max_orders=16))

    # 1. DAY order without expire_at -> wire reject with ord_rej_reason="invalid_order_params"
    res = reg.client_new_order(
        cl_ord_id="NO-EXP",
        report_exec_id="R-1",
        instrument_id="AAPL",
        side="BUY",
        ord_type="Limit",
        tif="DAY",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.50"),
        ts=1_000,
    )
    out = res["outputs"][0]
    assert out["kind"] == "emit_exec_report"
    assert out["ord_status"] == "rejected"
    assert out["exec_type"] == "rejected"
    assert out["ord_rej_reason"] == "invalid_order_params"
    assert out["restatement_reason"] is None
    assert out["exec_ref_id"] is None
    assert out["orig_cl_ord_id"] is None
    assert out["event_terms"] is None

    # 2. Valid order + duplicate ClOrdID -> ord_rej_reason="duplicate_order"
    res1 = reg.client_new_order(
        cl_ord_id="DUP-1",
        report_exec_id="R-2",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.50"),
        ts=1_000,
    )
    key = res1["outputs"][0]["order_key"]
    dup = reg.client_new_order(
        cl_ord_id="DUP-1",
        report_exec_id="R-3",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.50"),
        ts=2_000,
    )
    assert dup["outputs"][0]["ord_rej_reason"] == "duplicate_order"

    # 3. Accept -> event_terms populated
    acc = reg.engine_accept_new(key, "E-1", "VID-1", ts=3_000)
    rep = acc["outputs"][0]
    assert rep["kind"] == "emit_exec_report"
    assert rep["event_terms"] is not None
    assert rep["event_terms"]["ord_type"] == "limit"
    assert rep["event_terms"]["tif"] == "gtc"
    assert rep["event_terms"]["order_qty"] == Qty.from_str("100")
    assert rep["event_terms"]["limit_px"] == Price.from_str("100.50")

    # 4. Cancel reject -> cxl_rej_reason, response_to, venue_order_id populated
    reg.client_cancel_request("CXL-1", "DUP-1", "R-CXL-1", ts=4_000)
    cxl_rej = reg.engine_reject_cancel(
        key, "CXL-1", reason="too_late_to_cancel", venue_code=42, ts=5_000
    )
    cout = cxl_rej["outputs"][0]
    assert cout["kind"] == "emit_cancel_reject"
    assert cout["cxl_rej_reason"] == "too_late_to_cancel"
    assert cout["response_to"] == "cancel"
    assert cout["venue_order_id"] == "VID-1"
    assert cout["venue_code"] == 42


def test_issue_42_client_structured_anomalies_and_notifications():
    cli = ClientRegistry(RegistryConfig(max_orders=16))
    res = cli.send_new(
        cl_ord_id="C-ANOM",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.00"),
        ts=1_000,
    )
    key = res["outputs"][0]["order_key"]
    cli.on_ack_new(key, ts=2_000, cl_ord_id="C-ANOM", venue_order_id="V-1")

    # Overfill (150 on qty 100) + Gap (reported_cum=500)
    ex = cli.on_execution(
        key,
        exec_id="EX-1",
        last_qty=Qty.from_str("150"),
        last_px=Price.from_str("100.00"),
        ts=3_000,
        reported_cum=Qty.from_str("500"),
    )
    by_kind = {o["kind"]: o for o in ex["outputs"]}
    assert "overfill" in by_kind
    assert by_kind["overfill"]["order_key"] == key
    assert by_kind["overfill"]["cum_qty"] == Qty.from_str("150")
    assert by_kind["overfill"]["order_qty"] == Qty.from_str("100")
    assert "gap" in by_kind
    assert by_kind["gap"]["order_key"] == key
    assert by_kind["gap"]["missing_qty"] == Qty.from_str("350")

    # Late fill after venue-fact close -> late_fill_after_close
    res2 = cli.send_new(
        cl_ord_id="C-LATE",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.00"),
        ts=4_000,
    )
    k2 = res2["outputs"][0]["order_key"]
    cli.on_ack_new(k2, ts=4_100, venue_order_id="V-2")
    closed = cli.on_canceled(k2, ts=4_200, venue_order_id="V-2")
    closed_out = [o for o in closed["outputs"] if o["kind"] == "order_closed"][0]
    assert closed_out["closure"] == "canceled"
    assert closed_out["closure_source"] == "venue_fact"

    late = cli.on_execution(
        k2,
        exec_id="EX-LATE",
        last_qty=Qty.from_str("10"),
        last_px=Price.from_str("100.00"),
        ts=4_300,
    )
    late_by_kind = {o["kind"]: o for o in late["outputs"]}
    assert "late_fill_after_close" in late_by_kind
    assert late_by_kind["late_fill_after_close"]["order_key"] == k2
    assert late_by_kind["late_fill_after_close"]["exec_id"] == "EX-LATE"


def test_issue_43_term_scale_inference_uses_max_scale():
    # StopLimit with limit_px scale=1 ("100.5") and stop_px scale=2 ("100.25")
    reg = VenueRegistry(RegistryConfig(max_orders=16))
    res = reg.client_new_order(
        cl_ord_id="SL-1",
        report_exec_id="R-SL-1",
        instrument_id="AAPL",
        side="buy",
        ord_type="stop_limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.5"),
        stop_px=Price.from_str("100.25"),
        display_qty=Qty.from_str("10.5"),
        ts=1_000,
    )
    assert res["outcome"]["kind"] == "applied"
    assert res["outputs"][0]["kind"] == "order_staged"
    key = res["outputs"][0]["order_key"]
    assert key is not None

    # Same on ClientRegistry.send_new
    cli = ClientRegistry(RegistryConfig(max_orders=16))
    cres = cli.send_new(
        cl_ord_id="C-SL-1",
        instrument_id="AAPL",
        side="buy",
        ord_type="stop_limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.5"),
        stop_px=Price.from_str("100.25"),
        display_qty=Qty.from_str("10.5"),
        ts=1_000,
    )
    assert cres["outcome"]["kind"] == "applied"
    assert cres["outputs"][0]["kind"] == "send_new_order"
    assert cres["outputs"][0]["term_price_scale"] == 2
    assert cres["outputs"][0]["term_qty_scale"] == 1


def test_issue_45_venue_remaining_inputs_and_export_import():
    reg = VenueRegistry(RegistryConfig(max_orders=16))
    res = reg.client_new_order(
        cl_ord_id="V-1",
        report_exec_id="R-0",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtd",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.00"),
        expire_at=10_000,
        ts=1_000,
    )
    key = res["outputs"][0]["order_key"]
    assert reg.iter_orders() == [key]

    reg.engine_accept_new(key, "E-1", "VID-1", ts=2_000)

    # EngineRejectReplace
    reg.client_replace_request(
        cl_ord_id="V-2",
        orig_cl_ord_id="V-1",
        report_exec_id="R-1",
        new_qty=Qty.from_str("120"),
        new_limit_px=Price.from_str("101.00"),
        ts=3_000,
    )
    rej = reg.engine_reject_replace(
        key, "V-2", reason="broker_option", venue_code=7, ts=3_500
    )
    assert rej["outputs"][0]["kind"] == "emit_cancel_reject"
    assert rej["outputs"][0]["response_to"] == "cancel_replace"
    assert rej["outputs"][0]["cxl_rej_reason"] == "broker_option"

    # Fill + EngineCorrect + EngineBust
    reg.engine_fill(key, "F-1", Qty.from_str("40"), Price.from_str("99.50"), ts=4_000)
    corr = reg.engine_correct(
        key, "C-1", "F-1", Qty.from_str("50"), Price.from_str("99.60"), ts=4_500, reopen=False
    )
    assert corr["outputs"][0]["exec_type"] == "trade_correct"
    assert corr["outputs"][0]["exec_ref_id"] == "F-1"
    assert reg.get_order(key).cum_executed == Qty.from_str("50")

    bust = reg.engine_bust(key, "B-1", "F-1", ts=5_000, reopen=False)
    assert bust["outputs"][0]["exec_type"] == "trade_cancel"
    assert bust["outputs"][0]["exec_ref_id"] == "F-1"
    assert reg.get_order(key).cum_executed == Qty.from_str("0")

    # VenueTimer
    view = reg.get_order(key)
    tmr = reg.venue_timer(key, view.deadline_rev, now=10_000)
    assert any(o["kind"] == "expiry_due" for o in tmr["outputs"])

    # export_order + import_order into fresh registry
    snap = reg.export_order(key)
    assert isinstance(snap, VenueOrderSnapshot)
    assert snap.instrument_id == "AAPL"
    assert snap.active_cl_ord_id == "V-1"

    reg2 = VenueRegistry(RegistryConfig(max_orders=16))
    imp = reg2.import_order(snap, ts=11_000)
    assert imp["outcome"]["kind"] == "applied"
    assert any(o["kind"] == "order_imported" for o in imp["outputs"])
    assert len(reg2.iter_orders()) == 1


def test_issue_45_client_remaining_inputs_and_adopt():
    cli = ClientRegistry(RegistryConfig(max_orders=16))

    # 1. SendNew + SendFailed
    r_fail = cli.send_new(
        cl_ord_id="C-FAIL",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("10"),
        limit_px=Price.from_str("100.00"),
        ts=1_000,
    )
    k_fail = r_fail["outputs"][0]["order_key"]
    sf = cli.send_failed("C-FAIL", ts=1_100, reason="transport_disconnected")
    assert sf["outcome"]["kind"] == "applied"
    assert cli.get_order(k_fail).ord_status == "rejected"

    # 2. SendNew + SendAmbiguous + OrderNotFound
    r_amb = cli.send_new(
        cl_ord_id="C-AMB",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("10"),
        limit_px=Price.from_str("100.00"),
        ts=2_000,
    )
    k_amb = r_amb["outputs"][0]["order_key"]
    sa = cli.send_ambiguous("C-AMB", ts=2_100)
    sa_kinds = {o["kind"] for o in sa["outputs"]}
    assert "reconciliation_required" in sa_kinds
    assert "query_order" in sa_kinds

    onf = cli.order_not_found(k_amb, "C-AMB", ts=2_200, after_completed_send=True)
    assert onf["outcome"]["kind"] == "applied"

    # 3. OnCancelReject, OnRestated, OnTradeCorrect, OnTradeCancel, OnExpired, ClientTimer
    r_main = cli.send_new(
        cl_ord_id="C-MAIN",
        instrument_id="MSFT",
        side="buy",
        ord_type="limit",
        tif="gtd",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("200.00"),
        expire_at=20_000,
        ts=3_000,
    )
    k = r_main["outputs"][0]["order_key"]
    cli.on_ack_new(k, ts=3_100, cl_ord_id="C-MAIN", venue_order_id="VM-1")

    cli.send_cancel("C-MAIN-CXL", k, ts=3_200)
    assert cli.get_order(k).ord_status == "pending_cancel"
    cli.on_cancel_reject(
        k, "C-MAIN-CXL", ts=3_300, response_to="cancel", reason="too_late_to_cancel"
    )
    assert cli.get_order(k).ord_status == "new"

    cli.on_restated(
        k,
        ts=3_400,
        restatement_reason="repricing",
        new_limit_px=Price.from_str("201.00"),
    )
    assert cli.get_order(k).limit_px == Price.from_str("201.00")

    cli.on_execution(
        k,
        exec_id="E-1",
        last_qty=Qty.from_str("40"),
        last_px=Price.from_str("201.00"),
        ts=3_500,
    )
    tc = cli.on_trade_correct(
        k,
        exec_id="E-CORR",
        exec_ref_id="E-1",
        new_qty=Qty.from_str("50"),
        new_px=Price.from_str("200.50"),
        ts=3_600,
    )
    assert any(o["kind"] == "execution_corrected" for o in tc["outputs"])
    assert cli.get_order(k).cum_executed == Qty.from_str("50")

    tb = cli.on_trade_cancel(
        k, exec_id="E-BUST", exec_ref_id="E-CORR", ts=3_700
    )
    assert any(o["kind"] == "execution_busted" for o in tb["outputs"])
    assert cli.get_order(k).cum_executed == Qty.from_str("0")

    # ClientTimer overdue -> query_order(expiry_overdue)
    tmr = cli.client_timer(k, cli.get_order(k).deadline_rev, now=20_000)
    q = [o for o in tmr["outputs"] if o["kind"] == "query_order"][0]
    assert q["reason"] == "expiry_overdue"

    # OnOrderSnapshot -> level_adjusted
    snap = OrderSnapshot(
        side="buy",
        ord_type="limit",
        tif="gtd",
        order_qty=Qty.from_str("100"),
        cum_qty=Qty.from_str("25"),
        limit_px=Price.from_str("201.00"),
        expire_at=20_000,
    )
    os_res = cli.on_order_snapshot(k, snap, ts=20_100, authoritative=True, cutover_proven=True)
    la = [o for o in os_res["outputs"] if o["kind"] == "level_adjusted"][0]
    assert la["order_key"] == k
    assert la["delta_qty"] == 25

    # OnExpired
    cli.on_expired(k, ts=20_200)
    assert cli.get_order(k).ord_status == "expired"

    # AdoptOrder + export_order + iter_orders
    adopt_snap = OrderSnapshot(
        side="sell",
        ord_type="limit",
        tif="gtc",
        order_qty=Qty.from_str("80"),
        cum_qty=Qty.from_str("10"),
        limit_px=Price.from_str("300.00"),
    )
    ad = cli.adopt_order(
        instrument_id="NVDA",
        snapshot=adopt_snap,
        ts=21_000,
        cl_ord_id="ADOPT-1",
        venue_order_id="VADOPT-1",
    )
    ad_out = [o for o in ad["outputs"] if o["kind"] == "order_adopted"][0]
    k_ad = ad_out["order_key"]
    assert k_ad in cli.iter_orders()
    exported = cli.export_order(k_ad)
    assert isinstance(exported, OrderSnapshot)
    assert exported.order_qty == Qty.from_str("80")
    assert exported.cum_qty == Qty.from_str("10")


def test_issue_65_required_snapshot_and_cancel_reject_args():
    cli = ClientRegistry(RegistryConfig(max_orders=16))
    r = cli.send_new(
        cl_ord_id="C1",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("10.00"),
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    cli.on_ack_new(k, ts=2, venue_order_id="V1")
    cli.on_execution(k, "X1", Qty.from_str("40"), Price.from_str("10.00"), 3)

    # 1. OrderSnapshot requires cum_qty explicitly
    with pytest.raises(TypeError):
        OrderSnapshot("buy", "limit", "gtc", Qty.from_str("100"), limit_px=Price.from_str("10.00"))

    # 2. on_order_snapshot requires authoritative explicitly
    snap = OrderSnapshot(
        "buy",
        "limit",
        "gtc",
        Qty.from_str("100"),
        Qty.from_str("40"),
        limit_px=Price.from_str("10.00"),
    )
    with pytest.raises(TypeError):
        cli.on_order_snapshot(k, snap, 4, cutover_proven=True)

    ok_snap = cli.on_order_snapshot(k, snap, 4, authoritative=False, cutover_proven=True)
    assert ok_snap["outcome"]["kind"] == "applied"
    assert cli.get_order(k).cum_accounted == Qty.from_str("40")

    # 3. on_cancel_reject requires response_to explicitly
    cli.send_replace("C2", k, Qty.from_str("120"), 5, new_limit_px=Price.from_str("10.50"))
    assert cli.get_order(k).has_pending_replace is True
    with pytest.raises(TypeError):
        cli.on_cancel_reject(k, "C2", 6)

    rej = cli.on_cancel_reject(k, "C2", 6, response_to="cancel_replace")
    assert rej["outcome"]["kind"] == "applied"
    assert cli.get_order(k).has_pending_replace is False


def test_issue_66_send_replace_terms_price_spec_and_stubs():
    import ast
    from pathlib import Path
    import ordstate._ordstate as ext

    # 1. send_replace_request output carries replace_terms and top-level replace fields
    cli = ClientRegistry(RegistryConfig(max_orders=16))
    r = cli.send_new(
        cl_ord_id="C1",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("10.00"),
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    cli.on_ack_new(k, ts=2, venue_order_id="V1")

    rep = cli.send_replace("C2", k, Qty.from_str("100"), 3, new_limit_px=Price.from_str("10.50"))
    out = rep["outputs"][0]
    assert out["kind"] == "send_replace_request"
    assert out["new_limit_px"] == Price.from_str("10.50")
    assert out["new_stop_px"] is None
    assert out["new_expire_at"] is None
    assert out["new_display_qty"] is None
    assert out["new_min_qty"] is None
    assert out["new_price_spec"] is None
    rt = out["replace_terms"]
    assert rt["new_qty"] == Qty.from_str("100")
    assert rt["new_limit_px"] == {"op": "set", "value": Price.from_str("10.50")}
    assert rt["new_stop_px"] == {"op": "keep"}
    assert rt["new_expire_at"] == {"op": "keep"}
    assert rt["new_display_qty"] == {"op": "keep"}
    assert rt["new_min_qty"] == {"op": "keep"}
    assert rt["new_price_spec"] == {"op": "keep"}

    # 2. Pegged and trailing orders via price_spec on ClientRegistry, VenueRegistry, and OrderSnapshot
    peg_spec = {"kind": "peg", "ref_price": "midpoint", "offset": Price.from_str("0.05")}
    c_peg = cli.send_new(
        cl_ord_id="PEG-1",
        instrument_id="AAPL",
        side="buy",
        ord_type="pegged",
        tif="gtc",
        qty=Qty.from_str("50"),
        ts=10,
        limit_px=Price.from_str("101.00"),
        price_spec=peg_spec,
    )
    assert c_peg["outcome"]["kind"] == "applied"
    k_peg = c_peg["outputs"][0]["order_key"]
    assert cli.get_order(k_peg).price_spec == peg_spec
    assert c_peg["outputs"][0]["event_terms"]["price_spec"] == peg_spec

    exp_peg = cli.export_order(k_peg)
    assert exp_peg.price_spec == peg_spec

    adopt_snap = OrderSnapshot(
        "buy",
        "pegged",
        "gtc",
        Qty.from_str("50"),
        Qty.from_str("0"),
        limit_px=Price.from_str("101.00"),
        price_spec=peg_spec,
    )
    ad = cli.adopt_order("AAPL", adopt_snap, ts=11, cl_ord_id="PEG-ADOPT")
    assert ad["outcome"]["kind"] == "applied"
    k_ad = ad["outputs"][0]["order_key"]
    assert cli.get_order(k_ad).price_spec == peg_spec

    ven = VenueRegistry(RegistryConfig(max_orders=16))
    v_peg = ven.client_new_order(
        cl_ord_id="V-PEG-1",
        report_exec_id="R-PEG-1",
        instrument_id="AAPL",
        side="buy",
        ord_type="pegged",
        tif="gtc",
        qty=Qty.from_str("50"),
        ts=10,
        limit_px=Price.from_str("101.00"),
        price_spec=peg_spec,
    )
    assert v_peg["outcome"]["kind"] == "applied"
    assert v_peg["outputs"][0]["kind"] == "order_staged"
    vk_peg = v_peg["outputs"][0]["order_key"]
    assert ven.get_order(vk_peg).price_spec == peg_spec

    trail_spec = {"kind": "trail", "offset_bps": 50}
    v_trail = ven.client_new_order(
        cl_ord_id="V-TR-1",
        report_exec_id="R-TR-1",
        instrument_id="AAPL",
        side="sell",
        ord_type="trailing_stop",
        tif="gtc",
        qty=Qty.from_str("25"),
        ts=12,
        price_spec=trail_spec,
    )
    assert v_trail["outcome"]["kind"] == "applied"
    assert v_trail["outputs"][0]["kind"] == "order_staged"
    vk_trail = v_trail["outputs"][0]["order_key"]
    assert ven.get_order(vk_trail).price_spec == {
        "kind": "trail",
        "offset_px": None,
        "offset_bps": 50,
        "limit_offset": None,
    }

    # 3. _ordstate.pyi declares every public class and method on the native module
    pyi_path = Path(__file__).resolve().parents[1] / "python" / "ordstate" / "_ordstate.pyi"
    tree = ast.parse(pyi_path.read_text(encoding="utf-8"))
    stub_classes = {
        node.name: {
            item.name
            for item in node.body
            if isinstance(item, (ast.FunctionDef, ast.AnnAssign))
            and hasattr(item, "name")
        }
        | {
            item.target.id
            for item in node.body
            if isinstance(item, ast.AnnAssign) and isinstance(item.target, ast.Name)
        }
        for node in tree.body
        if isinstance(node, ast.ClassDef)
    }
    for cls_name in (
        "Price",
        "Qty",
        "RegistryConfig",
        "OrderView",
        "OrderSnapshot",
        "VenueOrderSnapshot",
        "VenueRegistry",
        "ClientRegistry",
    ):
        assert cls_name in stub_classes, f"{cls_name} missing from _ordstate.pyi"
        cls = getattr(ext, cls_name)
        runtime_members = {m for m in dir(cls) if not m.startswith("_")}
        missing = runtime_members - stub_classes[cls_name]
        assert not missing, f"{cls_name} members missing from _ordstate.pyi: {sorted(missing)}"


def test_issue_85_tristate_replace_and_restate_terms():
    Q, P = Qty.from_str, Price.from_str

    # 1. Client iceberg order: reduce qty below previous display_qty by updating display_qty,
    #    then CLEAR display_qty, and also update min_qty and expire_at.
    cli = ClientRegistry(RegistryConfig(max_orders=64))
    r = cli.send_new(
        "I1",
        "AAPL",
        "buy",
        "limit",
        "gtd",
        Q("100"),
        1,
        limit_px=P("10.00"),
        display_qty=Q("50"),
        min_qty=Q("10"),
        expire_at=10_000,
    )
    k = r["outputs"][0]["order_key"]
    cli.on_ack_new(k, 2, venue_order_id="V1")

    rep = cli.send_replace(
        "I2",
        k,
        Q("40"),
        3,
        new_display_qty=Q("20"),
        new_min_qty=CLEAR,
        new_expire_at=20_000,
    )
    assert rep["outcome"]["kind"] == "applied"
    rt = rep["outputs"][0]["replace_terms"]
    assert rt["new_display_qty"] == {"op": "set", "value": Q("20")}
    assert rt["new_min_qty"] == {"op": "clear"}
    assert rt["new_expire_at"] == {"op": "set", "value": 20_000}

    ack_rep = cli.on_replaced(
        k,
        Q("40"),
        4,
        req_cl_ord_id="I2",
        new_display_qty=Q("20"),
        new_min_qty=CLEAR,
        new_expire_at=20_000,
    )
    assert ack_rep["outcome"]["kind"] == "applied"
    assert not any(o["kind"] == "invalid_terms_for_ord_type" for o in ack_rep["outputs"])
    v = cli.get_order(k)
    assert v.order_qty == Q("40")
    assert v.display_qty == Q("20")
    assert v.min_qty is None
    assert v.expire_at == 20_000

    # Unsolicited replace clearing display_qty via CLEAR sentinel
    unsol = cli.on_replaced(k, Q("30"), 5, unsolicited=True, new_display_qty=CLEAR)
    assert unsol["outcome"]["kind"] == "applied"
    assert cli.get_order(k).display_qty is None

    # on_restated updating display_qty, min_qty, and clearing them
    rst = cli.on_restated(
        k,
        6,
        restatement_reason="broker_option",
        new_display_qty=Q("15"),
        new_min_qty=Q("5"),
    )
    assert rst["outcome"]["kind"] == "applied"
    assert cli.get_order(k).display_qty == Q("15")
    assert cli.get_order(k).min_qty == Q("5")

    rst2 = cli.on_restated(
        k,
        7,
        restatement_reason="broker_option",
        new_display_qty=CLEAR,
        new_min_qty=CLEAR,
    )
    assert rst2["outcome"]["kind"] == "applied"
    assert cli.get_order(k).display_qty is None
    assert cli.get_order(k).min_qty is None

    # 2. Pegged order: amend price_spec via send_replace, on_replaced, on_restated, and clear limit_px
    r_peg = cli.send_new(
        "P1",
        "AAPL",
        "buy",
        "pegged",
        "gtc",
        Q("50"),
        10,
        limit_px=P("101.00"),
        price_spec={"kind": "peg", "ref_price": "midpoint", "offset": P("0.05")},
    )
    kp = r_peg["outputs"][0]["order_key"]
    cli.on_ack_new(kp, 11, venue_order_id="VP1")

    new_ps = {"kind": "peg", "ref_price": "primary", "offset": P("0.10")}
    rep_p = cli.send_replace("P2", kp, Q("50"), 12, new_limit_px=CLEAR, new_price_spec=new_ps)
    assert rep_p["outcome"]["kind"] == "applied"
    assert rep_p["outputs"][0]["replace_terms"]["new_limit_px"] == {"op": "clear"}
    assert rep_p["outputs"][0]["replace_terms"]["new_price_spec"] == {"op": "set", "value": new_ps}

    cli.on_replaced(kp, Q("50"), 13, req_cl_ord_id="P2", new_limit_px=CLEAR, new_price_spec=new_ps)
    vp = cli.get_order(kp)
    assert vp.limit_px is None
    assert vp.price_spec == new_ps

    # 3. VenueRegistry.client_replace_request with tri-state terms
    ven = VenueRegistry(RegistryConfig(max_orders=64))
    vr = ven.client_new_order(
        "VI1",
        "VR0",
        "AAPL",
        "buy",
        "limit",
        "gtd",
        Q("100"),
        1,
        limit_px=P("10.00"),
        display_qty=Q("50"),
        min_qty=Q("10"),
        expire_at=10_000,
    )
    vk = vr["outputs"][0]["order_key"]
    ven.engine_accept_new(vk, "VE1", "VV1", 2)

    vrep = ven.client_replace_request(
        "VI2",
        "VI1",
        "VR1",
        Q("40"),
        3,
        new_display_qty=Q("20"),
        new_min_qty=CLEAR,
        new_expire_at=25_000,
    )
    assert vrep["outcome"]["kind"] == "applied"
    ven.engine_accept_replace(vk, "VE2", "VI2", ts=4)
    vv = ven.get_order(vk)
    assert vv.order_qty == Q("40")
    assert vv.display_qty == Q("20")
    assert vv.min_qty is None
    assert vv.expire_at == 25_000

    # Reject bool for new_expire_at
    with pytest.raises(ValueError):
        cli.send_replace("I3", k, Q("30"), 20, new_expire_at=True)

    assert repr(CLEAR) == "CLEAR"


def test_issue_86_empty_ids_price_spec_validation_reopen_and_hash_pickle():
    import copy
    import pickle

    Q, P = Qty.from_str, Price.from_str

    # 1. Empty identifiers rejected with ValueError
    cli = ClientRegistry(RegistryConfig(max_orders=64))
    with pytest.raises(ValueError):
        cli.send_new("", "AAPL", "buy", "limit", "gtc", Q("100"), 1, limit_px=P("10.00"))
    with pytest.raises(ValueError):
        cli.send_new("A", "", "buy", "limit", "gtc", Q("100"), 1, limit_px=P("10.00"))

    k = cli.send_new("A", "AAPL", "buy", "limit", "gtc", Q("100"), 1, limit_px=P("10.00"))[
        "outputs"
    ][0]["order_key"]
    with pytest.raises(ValueError):
        cli.on_ack_new(k, 2, cl_ord_id="")
    with pytest.raises(ValueError):
        cli.on_ack_new(k, 2, venue_order_id="")
    cli.on_ack_new(k, 2, cl_ord_id="A", venue_order_id="V1")
    with pytest.raises(ValueError):
        cli.on_execution(k, "", Q("10"), P("10.00"), 3)
    with pytest.raises(ValueError):
        cli.resolve_cl_ord_id("")
    with pytest.raises(ValueError):
        cli.resolve_venue_order_id("")

    ven = VenueRegistry(RegistryConfig(max_orders=64))
    with pytest.raises(ValueError):
        ven.client_new_order("", "R0", "AAPL", "buy", "limit", "gtc", Q("100"), 1, limit_px=P("10.00"))
    with pytest.raises(ValueError):
        ven.client_new_order("O1", "", "AAPL", "buy", "limit", "gtc", Q("100"), 1, limit_px=P("10.00"))
    with pytest.raises(ValueError):
        ven.client_new_order("O1", "R0", "", "buy", "limit", "gtc", Q("100"), 1, limit_px=P("10.00"))

    # 2. price_spec dict validation: unknown keys, bool offset_bps, unified offset / offset_px
    r_peg_px = cli.send_new(
        "P-PX",
        "AAPL",
        "buy",
        "pegged",
        "gtc",
        Q("1"),
        1,
        price_spec={"kind": "peg", "ref_price": "mid", "offset_px": P("0.05")},
    )
    k_peg_px = r_peg_px["outputs"][0]["order_key"]
    assert cli.get_order(k_peg_px).price_spec == {
        "kind": "peg",
        "ref_price": "midpoint",
        "offset": P("0.05"),
    }

    r_tr_off = cli.send_new(
        "T-OFF",
        "AAPL",
        "sell",
        "trailing_stop",
        "gtc",
        Q("1"),
        1,
        price_spec={"kind": "trail", "offset": P("0.25")},
    )
    k_tr_off = r_tr_off["outputs"][0]["order_key"]
    assert cli.get_order(k_tr_off).price_spec["offset_px"] == P("0.25")

    with pytest.raises(ValueError):
        cli.send_new(
            "P-BAD",
            "AAPL",
            "buy",
            "pegged",
            "gtc",
            Q("1"),
            1,
            price_spec={"kind": "peg", "ref_price": "mid", "bogus": 1},
        )
    with pytest.raises(ValueError):
        cli.send_new(
            "T-BOOL",
            "AAPL",
            "sell",
            "trailing_stop",
            "gtc",
            Q("1"),
            1,
            price_spec={"kind": "trail", "offset_bps": True},
        )
    with pytest.raises(ValueError):
        cli.send_new(
            "T-TYPO",
            "AAPL",
            "sell",
            "trailing_stop",
            "gtc",
            Q("1"),
            1,
            price_spec={"kind": "trail", "offset_bps": 50, "limit_ofset": P("0.1")},
        )
    with pytest.raises(ValueError):
        cli.send_new(
            "P-BOTH",
            "AAPL",
            "buy",
            "pegged",
            "gtc",
            Q("1"),
            1,
            price_spec={"kind": "peg", "ref_price": "mid", "offset": P("0.01"), "offset_px": P("0.02")},
        )

    # 3. engine_bust and engine_correct require reopen keyword
    vk = ven.client_new_order(
        "B-ORD", "BR-0", "AAPL", "buy", "limit", "gtc", Q("100"), 1, limit_px=P("10.00")
    )["outputs"][0]["order_key"]
    ven.engine_accept_new(vk, "BE-1", "BV-1", 2)
    ven.engine_fill(vk, "BF-1", Q("100"), P("10.00"), 3)
    assert ven.get_order(vk).ord_status == "filled"

    with pytest.raises(TypeError):
        ven.engine_bust(vk, "BB-1", "BF-1", 4)
    with pytest.raises(TypeError):
        ven.engine_bust(vk, "BB-1", "BF-1", 4, True)
    with pytest.raises(TypeError):
        ven.engine_correct(vk, "BC-1", "BF-1", Q("80"), P("10.00"), 4)
    with pytest.raises(TypeError):
        ven.engine_correct(vk, "BC-1", "BF-1", Q("80"), P("10.00"), 4, True)

    ven.engine_correct(vk, "BC-1", "BF-1", Q("80"), P("10.00"), 4, reopen=True)
    assert ven.get_order(vk).ord_status == "partially_filled"
    ven.engine_bust(vk, "BB-1", "BF-1", 5, reopen=True)
    assert ven.get_order(vk).ord_status == "new"

    # 4. Price and Qty hashability, pickle, and deepcopy
    assert hash(P("101.25")) == hash(Price(1012500, 4))
    assert hash(Q("50.5")) == hash(Qty(50500, 3))
    assert hash(P("0")) == hash(P("0.00"))
    assert {P("10.0"), P("10.00")} == {P("10")}
    assert {Q("5.0"), Q("5.000")} == {Q("5")}
    assert pickle.loads(pickle.dumps(P("101.25"))) == P("101.25")
    assert pickle.loads(pickle.dumps(Q("50.5"))) == Q("50.5")
    res_copy = copy.deepcopy(r_peg_px)
    assert res_copy["outputs"][0]["qty"] == Q("1")


def test_issue_102_obs_boundary_snapshots_and_client_facts():
    from ordstate import ObsBoundary

    b1 = ObsBoundary(1, 100)
    assert b1.epoch == 1
    assert b1.seq == 100
    assert b1 == ObsBoundary(1, 100)
    assert hash(b1) == hash(ObsBoundary(1, 100))
    assert b1 != ObsBoundary(1, 101)

    cli = ClientRegistry(RegistryConfig(max_orders=16))
    r = cli.send_new(
        cl_ord_id="PY-OBS-1",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="day",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.00"),
        expire_at=10_000,
        ts=100,
    )
    k = r["outputs"][0]["order_key"]

    # Bounded ack via ObsBoundary instance
    ack = cli.on_ack_new(
        k, ts=110, cl_ord_id="PY-OBS-1", venue_order_id="V-PY-1", obs_boundary=ObsBoundary(1, 10)
    )
    assert ack["outcome"]["kind"] == "applied"

    # Authoritative bounded snapshot at (1, 100) establishes cutover & watermark
    snap1 = OrderSnapshot(
        side="buy",
        ord_type="limit",
        tif="day",
        order_qty=Qty.from_str("100"),
        cum_qty=Qty.from_str("10"),
        limit_px=Price.from_str("100.00"),
        expire_at=10_000,
        obs_boundary=ObsBoundary(1, 100),
    )
    assert snap1.obs_boundary == ObsBoundary(1, 100)
    res1 = cli.on_order_snapshot(k, snap1, ts=120, authoritative=True, cutover_proven=True)
    assert res1["outcome"]["kind"] == "applied"

    # Newer bounded snapshot at (1, 101) with cutover_proven=False applies (also accepts tuple)
    snap2 = OrderSnapshot(
        side="buy",
        ord_type="limit",
        tif="day",
        order_qty=Qty.from_str("100"),
        cum_qty=Qty.from_str("25"),
        limit_px=Price.from_str("100.00"),
        expire_at=10_000,
        obs_boundary=(1, 101),
    )
    assert snap2.obs_boundary == ObsBoundary(1, 101)
    res2 = cli.on_order_snapshot(k, snap2, ts=130, authoritative=True, cutover_proven=False)
    assert res2["outcome"]["kind"] == "applied"

    # Stale bounded snapshot at (1, 99) is ignored
    stale = OrderSnapshot(
        side="buy",
        ord_type="limit",
        tif="day",
        order_qty=Qty.from_str("100"),
        cum_qty=Qty.from_str("5"),
        limit_px=Price.from_str("100.00"),
        expire_at=10_000,
        obs_boundary=ObsBoundary(1, 99),
    )
    res_stale = cli.on_order_snapshot(k, stale, ts=140, authoritative=True, cutover_proven=False)
    assert res_stale["outcome"]["kind"] == "ignored"

    # Exported snapshot exposes obs_boundary (1, 101)
    exported = cli.export_order(k)
    assert exported.obs_boundary == ObsBoundary(1, 101)
    assert exported.cum_qty == Qty.from_str("25")

    # Pre-cutover execution at (1, 95) is ignored; post-cutover execution at (1, 102) applies
    ex_stale = cli.on_execution(
        k,
        exec_id="PY-EX-STALE",
        last_qty=Qty.from_str("5"),
        last_px=Price.from_str("100.00"),
        ts=145,
        obs_boundary=ObsBoundary(1, 95),
    )
    assert ex_stale["outcome"]["kind"] == "ignored"

    ex_new = cli.on_execution(
        k,
        exec_id="PY-EX-NEW",
        last_qty=Qty.from_str("10"),
        last_px=Price.from_str("100.00"),
        ts=150,
        obs_boundary=(1, 102),
    )
    assert ex_new["outcome"]["kind"] == "applied"
    assert cli.get_order(k).cum_accounted == Qty.from_str("35")

    # Bounded cancel at (1, 103) closes order
    cxl = cli.on_canceled(
        k, ts=160, cl_ord_id="PY-OBS-1", venue_order_id="V-PY-1", obs_boundary=ObsBoundary(1, 103)
    )
    assert cxl["outcome"]["kind"] == "applied"
    assert cli.get_order(k).ord_status == "canceled"

    # Invalid obs_boundary type raises ValueError
    with pytest.raises(ValueError):
        OrderSnapshot(
            side="buy",
            ord_type="limit",
            tif="day",
            order_qty=Qty.from_str("10"),
            cum_qty=Qty.from_str("0"),
            limit_px=Price.from_str("100.00"),
            obs_boundary="bad",  # type: ignore[arg-type]
        )


def test_issue_119_clear_copy_pickle_and_type_export():
    import copy
    import dataclasses
    import pickle
    import ordstate
    import ordstate._ordstate as ext

    assert hasattr(ordstate, "_ClearType")
    assert hasattr(ext, "_ClearType")
    assert ordstate._ClearType is ext._ClearType
    assert isinstance(ordstate.CLEAR, ordstate._ClearType)

    assert copy.copy(ordstate.CLEAR) is ordstate.CLEAR
    assert copy.deepcopy(ordstate.CLEAR) is ordstate.CLEAR
    copied_dict = copy.deepcopy({"new_limit_px": ordstate.CLEAR})
    assert copied_dict["new_limit_px"] is ordstate.CLEAR

    @dataclasses.dataclass
    class ReplaceArgs:
        new_display_qty: object = ordstate.CLEAR
        new_limit_px: object = None

    d = dataclasses.asdict(ReplaceArgs())
    assert d["new_display_qty"] is ordstate.CLEAR
    assert d["new_limit_px"] is None

    for proto in range(pickle.HIGHEST_PROTOCOL + 1):
        roundtripped = pickle.loads(pickle.dumps(ordstate.CLEAR, protocol=proto))
        assert roundtripped is ordstate.CLEAR


def test_issue_119_price_qty_pickle_all_protocols():
    import pickle

    px = Price.from_str("101.25")
    qty = Qty.from_str("42.500")
    for proto in range(pickle.HIGHEST_PROTOCOL + 1):
        px2 = pickle.loads(pickle.dumps(px, protocol=proto))
        qty2 = pickle.loads(pickle.dumps(qty, protocol=proto))
        assert px2 == px and px2.raw == px.raw and px2.scale == px.scale
        assert qty2 == qty and qty2.raw == qty.raw and qty2.scale == qty.scale


def test_issue_119_send_replace_flat_keys_distinguish_clear_from_keep():
    import ordstate

    cli = ClientRegistry(RegistryConfig(max_orders=16))
    r = cli.send_new(
        cl_ord_id="C119-1",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("10"),
        limit_px=Price.from_str("100.00"),
        display_qty=Qty.from_str("2"),
        min_qty=Qty.from_str("1"),
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    cli.on_ack_new(k, ts=2, venue_order_id="V119-1")

    rep = cli.send_replace(
        "C119-2",
        k,
        Qty.from_str("10"),
        3,
        new_limit_px=Price.from_str("101.00"),
        new_display_qty=ordstate.CLEAR,
        new_min_qty=None,
    )
    out = rep["outputs"][0]
    assert out["kind"] == "send_replace_request"
    assert out["new_limit_px"] == Price.from_str("101.00")
    assert out["new_display_qty"] is ordstate.CLEAR
    assert out["new_min_qty"] is None
    assert out["new_stop_px"] is None
    assert out["new_expire_at"] is None
    assert out["new_price_spec"] is None
    assert out["replace_terms"]["new_display_qty"] == {"op": "clear"}
    assert out["replace_terms"]["new_min_qty"] == {"op": "keep"}


def test_issue_119_scale_error_mentions_explicit_term_scales():
    ven = VenueRegistry(RegistryConfig(max_orders=16))
    r = ven.client_new_order(
        cl_ord_id="V119-S1",
        report_exec_id="R119-0",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("101"),
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    ven.engine_accept_new(k, "E119-1", "VV119-1", ts=2)

    with pytest.raises(ValueError, match="term_price_scale.*term_qty_scale"):
        ven.engine_fill(k, "F119-1", Qty.from_str("40"), Price.from_str("100.50"), ts=3)

    # Explicit term_price_scale / term_qty_scale allows finer decimal fills.
    r2 = ven.client_new_order(
        cl_ord_id="V119-S2",
        report_exec_id="R119-2",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("101"),
        term_price_scale=2,
        term_qty_scale=1,
        ts=4,
    )
    k2 = r2["outputs"][0]["order_key"]
    ven.engine_accept_new(k2, "E119-2", "VV119-2", ts=5)
    fill = ven.engine_fill(k2, "F119-2", Qty.from_str("40.5"), Price.from_str("100.50"), ts=6)
    assert fill["outcome"]["kind"] == "applied"


def test_issue_129_order_view_exposes_term_scales():
    cli = ClientRegistry(RegistryConfig(max_orders=16))
    r = cli.send_new(
        cl_ord_id="C129-S1",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("101.25"),
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    view = cli.get_order(k)
    assert view.term_price_scale == 2
    assert view.term_qty_scale == 0

    r2 = cli.send_new(
        cl_ord_id="C129-S2",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("101"),
        term_price_scale=4,
        term_qty_scale=3,
        ts=2,
    )
    k2 = r2["outputs"][0]["order_key"]
    view2 = cli.get_order(k2)
    assert view2.term_price_scale == 4
    assert view2.term_qty_scale == 3


def test_issue_129_scale_error_hint_context_and_trailing_zeros():
    cli = ClientRegistry(RegistryConfig(max_orders=16))

    # 1. Trailing zeros with explicit term_price_scale / term_qty_scale are normalized.
    r = cli.send_new(
        cl_ord_id="C129-TZ1",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("10.50"),
        limit_px=Price.from_str("101.50"),
        term_price_scale=1,
        term_qty_scale=1,
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    v = cli.get_order(k)
    assert v.term_price_scale == 1
    assert v.term_qty_scale == 1
    assert v.limit_px == Price.from_str("101.5")
    assert v.order_qty == Qty.from_str("10.5")

    # 2. Genuinely finer precision when explicit scale was passed gives accurate guidance
    #    (does NOT tell the caller to "pass explicit term_price_scale / term_qty_scale").
    with pytest.raises(ValueError) as exc_explicit:
        cli.send_new(
            cl_ord_id="C129-TZ2",
            instrument_id="AAPL",
            side="buy",
            ord_type="limit",
            tif="gtc",
            qty=Qty.from_str("10"),
            limit_px=Price.from_str("101.55"),
            term_price_scale=1,
            ts=2,
        )
    msg_explicit = str(exc_explicit.value)
    assert "is finer than immutable order term scale" in msg_explicit
    assert "pass explicit" not in msg_explicit
    assert "increase term_price_scale / term_qty_scale" in msg_explicit

    # 3. Adopted order has no term_price_scale parameter: scale error omits the create-order hint.
    snap = OrderSnapshot(
        side="buy",
        ord_type="limit",
        tif="gtc",
        order_qty=Qty.from_str("100"),
        cum_qty=Qty.from_str("0"),
        limit_px=Price.from_str("101"),
    )
    adopted = cli.adopt_order(
        instrument_id="AAPL",
        snapshot=snap,
        ts=10,
        cl_ord_id="C129-ADOPT",
        venue_order_id="V129-ADOPT",
    )
    k_adopt = cli.resolve_cl_ord_id("C129-ADOPT")
    assert k_adopt is not None
    assert cli.get_order(k_adopt).term_price_scale == 0

    with pytest.raises(ValueError) as exc_adopt:
        cli.send_replace(
            "C129-ADOPT-R1",
            k_adopt,
            Qty.from_str("100"),
            11,
            new_limit_px=Price.from_str("100.5"),
        )
    msg_adopt = str(exc_adopt.value)
    assert "is finer than immutable order term scale" in msg_adopt
    assert "term_price_scale" not in msg_adopt


def test_issue_129_flat_new_price_spec_distinguishes_clear_from_keep():
    cli = ClientRegistry(RegistryConfig(max_orders=16))
    r = cli.send_new(
        cl_ord_id="C129-PS1",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("50"),
        limit_px=Price.from_str("100.00"),
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    cli.on_ack_new(k, 2, cl_ord_id="C129-PS1", venue_order_id="V129-PS1")

    # Keep: flat key is None, structured op is keep.
    rep_keep = cli.send_replace("C129-PS-K", k, Qty.from_str("40"), 3)
    out_keep = rep_keep["outputs"][0]
    assert out_keep["new_price_spec"] is None
    assert out_keep["replace_terms"]["new_price_spec"] == {"op": "keep"}

    cli.on_replaced(k, Qty.from_str("40"), 4, req_cl_ord_id="C129-PS-K")

    # Set(PriceSpec::None) via {"kind": "none"}: flat key is CLEAR (not None!), distinguishing from Keep.
    rep_none = cli.send_replace(
        "C129-PS-N",
        k,
        Qty.from_str("40"),
        5,
        new_price_spec={"kind": "none"},
    )
    out_none = rep_none["outputs"][0]
    assert out_none["new_price_spec"] is CLEAR
    assert out_none["replace_terms"]["new_price_spec"] == {"op": "set", "value": None}

    cli.on_replaced(k, Qty.from_str("40"), 6, req_cl_ord_id="C129-PS-N", new_price_spec=CLEAR)

    # Clear via CLEAR sentinel: flat key is CLEAR, structured op is clear.
    rep_clear = cli.send_replace(
        "C129-PS-C",
        k,
        Qty.from_str("30"),
        7,
        new_price_spec=CLEAR,
    )
    out_clear = rep_clear["outputs"][0]
    assert out_clear["new_price_spec"] is CLEAR
    assert out_clear["replace_terms"]["new_price_spec"] == {"op": "clear"}


def test_issue_169_on_execution_reported_status_and_alias_segment():
    # 1. reported_status="1" triggers #157 guard when reported_leaves == 0 but status is PartiallyFilled.
    cli = ClientRegistry(RegistryConfig(max_orders=16))
    r = cli.send_new(
        cl_ord_id="C169-EX1",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.00"),
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    cli.on_ack_new(k, ts=2, cl_ord_id="C169-EX1", venue_order_id="V169-EX1")

    res = cli.on_execution(
        k,
        exec_id="E169-1",
        last_qty=Qty.from_str("40"),
        last_px=Price.from_str("100.00"),
        ts=3,
        reported_cum=Qty.from_str("40"),
        reported_leaves=Qty.from_str("0"),
        reported_status="1",
    )
    assert res["outcome"]["kind"] == "applied"
    assert any(o["kind"] == "query_order" for o in res["outputs"])

    view = cli.get_order(k)
    assert view.ord_status == "partially_filled"
    assert view.leaves_qty == Qty.from_str("60")
    assert view.needs_reconciliation is True

    # Cannot purge while still open.
    with pytest.raises(ValueError):
        cli.purge_order(k, ts=4)

    # 2. alias_segment allows modelling brokers that reset CumQty on replace.
    r2 = cli.send_new(
        cl_ord_id="C169-EX2",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.00"),
        ts=10,
    )
    k2 = r2["outputs"][0]["order_key"]
    cli.on_ack_new(k2, ts=11, cl_ord_id="C169-EX2", venue_order_id="V169-EX2")
    cli.on_execution(
        k2,
        exec_id="E169-2A",
        last_qty=Qty.from_str("30"),
        last_px=Price.from_str("100.00"),
        ts=12,
        reported_cum=Qty.from_str("30"),
        reported_leaves=Qty.from_str("70"),
        reported_status="1",
        alias_segment="SEG-0",
    )
    cli.send_replace("C169-EX2-R1", k2, Qty.from_str("100"), ts=13)
    cli.on_replaced(
        k2,
        Qty.from_str("100"),
        ts=14,
        req_cl_ord_id="C169-EX2-R1",
        new_venue_order_id="V169-EX2-R1",
        resets_cum_baseline=True,
        cl_ord_id="C169-EX2-R1",
        venue_order_id="V169-EX2",
    )
    res2 = cli.on_execution(
        k2,
        exec_id="E169-2B",
        last_qty=Qty.from_str("20"),
        last_px=Price.from_str("100.50"),
        ts=15,
        reported_cum=Qty.from_str("20"),
        reported_leaves=Qty.from_str("50"),
        reported_status="1",
        alias_segment="V169-EX2-R1",
    )
    assert res2["outcome"]["kind"] == "applied"
    view2 = cli.get_order(k2)
    assert view2.cum_executed == Qty.from_str("50")


def test_issue_169_on_canceled_reported_leaves_avg_px_and_on_replaced_ids():
    cli = ClientRegistry(RegistryConfig(max_orders=16))
    r = cli.send_new(
        cl_ord_id="C169-CXL",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.00"),
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    cli.on_ack_new(k, ts=2, cl_ord_id="C169-CXL", venue_order_id="V169-CXL")

    # on_canceled with reported_cum, reported_leaves, reported_avg_px
    res = cli.on_canceled(
        k,
        ts=3,
        cl_ord_id="C169-CXL",
        venue_order_id="V169-CXL",
        reported_cum=Qty.from_str("40"),
        reported_leaves=Qty.from_str("0"),
        reported_avg_px=Price.from_str("100.25"),
    )
    assert res["outcome"]["kind"] == "applied"
    assert any(o["kind"] == "order_closed" for o in res["outputs"])
    assert any(o["kind"] == "gap" for o in res["outputs"])
    view = cli.get_order(k)
    assert view.cum_reported == Qty.from_str("40")


def test_issue_169_order_snapshot_getters_pickle_copy_and_roundtrip():
    import copy
    import pickle

    from ordstate import ObsBoundary

    obs = ObsBoundary(epoch=2, seq=42)
    for proto in range(pickle.HIGHEST_PROTOCOL + 1):
        assert pickle.loads(pickle.dumps(obs, protocol=proto)) == obs
    assert copy.copy(obs) == obs
    assert copy.deepcopy(obs) == obs

    snap = OrderSnapshot(
        side="buy",
        ord_type="limit",
        tif="gtc",
        order_qty=Qty.from_str("100"),
        cum_qty=Qty.from_str("20"),
        ack="acknowledged",
        closure="open",
        is_triggered=False,
        exec_inst=1,
        limit_px=Price.from_str("101.25"),
        stop_px=None,
        display_qty=Qty.from_str("10"),
        min_qty=Qty.from_str("5"),
        price_spec=None,
        expire_at=None,
        leaves_qty=Qty.from_str("80"),
        avg_px=Price.from_str("101.10"),
        reported_status="1",
        obs_boundary=obs,
    )
    assert snap.display_qty == Qty.from_str("10")
    assert snap.min_qty == Qty.from_str("5")
    assert snap.reported_status == "1"
    assert snap.obs_boundary == obs

    assert copy.copy(snap) == snap
    assert copy.deepcopy(snap) == snap
    for proto in range(pickle.HIGHEST_PROTOCOL + 1):
        rt = pickle.loads(pickle.dumps(snap, protocol=proto))
        assert rt == snap
        assert rt.display_qty == Qty.from_str("10")
        assert rt.min_qty == Qty.from_str("5")
        assert rt.reported_status == "1"
        assert rt.obs_boundary == obs

    # Export -> pickle -> adopt preserves display_qty and min_qty without loss.
    cli1 = ClientRegistry(RegistryConfig(max_orders=16))
    r = cli1.send_new(
        cl_ord_id="C169-SNAP",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("101.25"),
        display_qty=Qty.from_str("10"),
        min_qty=Qty.from_str("5"),
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    cli1.on_ack_new(k, ts=2, cl_ord_id="C169-SNAP", venue_order_id="V169-SNAP")

    exported = cli1.export_order(k)
    assert exported.display_qty == Qty.from_str("10")
    assert exported.min_qty == Qty.from_str("5")

    restored = pickle.loads(pickle.dumps(exported))
    assert restored == exported

    cli2 = ClientRegistry(RegistryConfig(max_orders=16))
    adopted = cli2.adopt_order(
        instrument_id="AAPL",
        snapshot=restored,
        ts=3,
        cl_ord_id="C169-SNAP",
        venue_order_id="V169-SNAP",
    )
    assert adopted["outcome"]["kind"] == "applied"
    k2 = cli2.iter_orders()[0]
    v2 = cli2.get_order(k2)
    assert v2.display_qty == Qty.from_str("10")
    assert v2.min_qty == Qty.from_str("5")


def test_issue_169_venue_order_snapshot_constructor_getters_pickle_copy_and_roundtrip():
    import copy
    import pickle

    from ordstate import VenueOrderSnapshot

    ven1 = VenueRegistry(RegistryConfig(max_orders=16))
    r = ven1.client_new_order(
        cl_ord_id="V169-1",
        report_exec_id="VR169-0",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtd",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("101.25"),
        display_qty=Qty.from_str("10"),
        min_qty=Qty.from_str("5"),
        exec_inst=1,
        expire_at=999_999,
        term_price_scale=2,
        term_qty_scale=0,
        user_data=777,
        ts=10,
    )
    k = r["outputs"][0]["order_key"]
    ven1.engine_accept_new(k, "VR169-1", "VO169-1", ts=20)
    ven1.engine_fill(k, "VR169-2", Qty.from_str("25"), Price.from_str("101.20"), ts=30)
    ven1.client_replace_request(
        cl_ord_id="V169-R1",
        orig_cl_ord_id="V169-1",
        report_exec_id="VR169-3",
        new_qty=Qty.from_str("80"),
        new_limit_px=Price.from_str("102.00"),
        new_display_qty=CLEAR,
        ts=40,
    )

    exported = ven1.export_order(k)
    assert exported.instrument_id == "AAPL"
    assert exported.active_cl_ord_id == "V169-1"
    assert exported.active_venue_order_id == "VO169-1"
    assert exported.display_qty == Qty.from_str("10")
    assert exported.min_qty == Qty.from_str("5")
    assert exported.exec_inst == 1
    assert exported.is_triggered is False
    assert exported.term_price_scale == 2
    assert exported.term_qty_scale == 0
    assert exported.notional == 25 * 10120
    assert exported.deadline_rev == 1
    assert exported.last_restate_rev == 0
    assert exported.user_data == 777
    assert exported.pending_cancel is None
    assert exported.pending_replace is not None
    assert exported.pending_replace["req_cl_ord_id"] == "V169-R1"
    assert exported.pending_replace["new_qty"] == Qty.from_str("80")
    assert exported.pending_replace["new_limit_px"] == Price.from_str("102.00")
    assert exported.pending_replace["new_display_qty"] is CLEAR
    assert exported.pending_replace["new_min_qty"] is None

    # Copy & pickle across all protocols.
    assert copy.copy(exported) == exported
    assert copy.deepcopy(exported) == exported
    for proto in range(pickle.HIGHEST_PROTOCOL + 1):
        rt = pickle.loads(pickle.dumps(exported, protocol=proto))
        assert rt == exported
        assert rt.pending_replace["new_display_qty"] is CLEAR

    # Rebuild manually from getters via constructor.
    rebuilt = VenueOrderSnapshot(
        instrument_id=exported.instrument_id,
        active_cl_ord_id=exported.active_cl_ord_id,
        side=exported.side,
        ord_type=exported.ord_type,
        tif=exported.tif,
        order_qty=exported.order_qty,
        cum_executed=exported.cum_executed,
        term_price_scale=exported.term_price_scale,
        term_qty_scale=exported.term_qty_scale,
        active_venue_order_id=exported.active_venue_order_id,
        ack=exported.ack,
        closure=exported.closure,
        is_triggered=exported.is_triggered,
        exec_inst=exported.exec_inst,
        limit_px=exported.limit_px,
        stop_px=exported.stop_px,
        display_qty=exported.display_qty,
        min_qty=exported.min_qty,
        price_spec=exported.price_spec,
        notional=exported.notional,
        expire_at=exported.expire_at,
        deadline_rev=exported.deadline_rev,
        last_restate_rev=exported.last_restate_rev,
        user_data=exported.user_data,
        pending_cancel=exported.pending_cancel,
        pending_replace=exported.pending_replace,
    )
    assert rebuilt == exported

    # Import into a fresh VenueRegistry and verify identical live state.
    ven2 = VenueRegistry(RegistryConfig(max_orders=16))
    imp = ven2.import_order(pickle.loads(pickle.dumps(exported)), ts=50)
    assert imp["outcome"]["kind"] == "applied"
    k2 = ven2.iter_orders()[0]
    assert ven2.export_order(k2) == exported


def test_pr171_pending_replace_none_price_spec_roundtrip():
    import pickle

    from ordstate import VenueOrderSnapshot

    snap = VenueOrderSnapshot(
        instrument_id="AAPL",
        active_cl_ord_id="V-PR9-1",
        side="buy",
        ord_type="limit",
        tif="gtc",
        order_qty=Qty.from_str("100"),
        cum_executed=Qty.from_str("0"),
        term_price_scale=2,
        term_qty_scale=0,
        active_venue_order_id="VO-PR9-1",
        ack="acknowledged",
        closure="open",
        limit_px=Price.from_str("100.00"),
        pending_replace={
            "req_cl_ord_id": "V-PR9-R1",
            "new_qty": Qty.from_str("80"),
            "new_display_qty": CLEAR,
            "new_price_spec": {"kind": "none"},
        },
    )
    pr = snap.pending_replace
    assert pr is not None
    assert pr["new_price_spec"] == {"kind": "none"}
    assert pr["new_limit_px"] is None
    assert pr["new_display_qty"] is CLEAR

    # Rebuild from getters preserves FieldUpdate::Set(PriceSpec::None) distinctly from Keep.
    rebuilt = VenueOrderSnapshot(
        instrument_id=snap.instrument_id,
        active_cl_ord_id=snap.active_cl_ord_id,
        side=snap.side,
        ord_type=snap.ord_type,
        tif=snap.tif,
        order_qty=snap.order_qty,
        cum_executed=snap.cum_executed,
        term_price_scale=snap.term_price_scale,
        term_qty_scale=snap.term_qty_scale,
        active_venue_order_id=snap.active_venue_order_id,
        ack=snap.ack,
        closure=snap.closure,
        is_triggered=snap.is_triggered,
        exec_inst=snap.exec_inst,
        limit_px=snap.limit_px,
        stop_px=snap.stop_px,
        display_qty=snap.display_qty,
        min_qty=snap.min_qty,
        price_spec=snap.price_spec,
        notional=snap.notional,
        expire_at=snap.expire_at,
        deadline_rev=snap.deadline_rev,
        last_restate_rev=snap.last_restate_rev,
        user_data=snap.user_data,
        pending_cancel=snap.pending_cancel,
        pending_replace=snap.pending_replace,
    )
    assert rebuilt == snap
    assert rebuilt.pending_replace["new_price_spec"] == {"kind": "none"}

    # Pickle round-trip across all protocols preserves equality and {"kind": "none"}.
    for proto in range(pickle.HIGHEST_PROTOCOL + 1):
        rt = pickle.loads(pickle.dumps(snap, protocol=proto))
        assert rt == snap
        assert rt.pending_replace["new_price_spec"] == {"kind": "none"}

    # Also verify via live VenueRegistry replace -> export_order -> pickle round-trip.
    ven = VenueRegistry(RegistryConfig(max_orders=16))
    r = ven.client_new_order(
        cl_ord_id="V-PR9-LIVE",
        report_exec_id="VR-PR9-0",
        instrument_id="AAPL",
        side="buy",
        ord_type="limit",
        tif="gtc",
        qty=Qty.from_str("100"),
        limit_px=Price.from_str("100.00"),
        term_price_scale=2,
        term_qty_scale=0,
        ts=1,
    )
    k = r["outputs"][0]["order_key"]
    ven.engine_accept_new(k, "VR-PR9-1", "VO-PR9-LIVE", ts=2)
    rep = ven.client_replace_request(
        cl_ord_id="V-PR9-LIVE-R1",
        orig_cl_ord_id="V-PR9-LIVE",
        report_exec_id="VR-PR9-2",
        new_qty=Qty.from_str("80"),
        new_price_spec={"kind": "none"},
        ts=3,
    )
    assert rep["outcome"]["kind"] == "applied"
    exported = ven.export_order(k)
    assert exported.pending_replace is not None
    assert exported.pending_replace["new_price_spec"] == {"kind": "none"}
    assert pickle.loads(pickle.dumps(exported)) == exported


def test_pr171_pending_replace_rejects_unknown_keys():
    from ordstate import VenueOrderSnapshot

    with pytest.raises(ValueError, match="unknown key 'new_limit_price' in pending_replace"):
        VenueOrderSnapshot(
            instrument_id="AAPL",
            active_cl_ord_id="V-PR21-1",
            side="buy",
            ord_type="limit",
            tif="gtc",
            order_qty=Qty.from_str("100"),
            cum_executed=Qty.from_str("0"),
            term_price_scale=2,
            term_qty_scale=0,
            limit_px=Price.from_str("100.00"),
            pending_replace={
                "req_cl_ord_id": "V-PR21-R1",
                "new_qty": Qty.from_str("80"),
                "new_limit_price": Price.from_str("101.00"),
            },
        )

    with pytest.raises(ValueError, match="pending_replace keys must be strings"):
        VenueOrderSnapshot(
            instrument_id="AAPL",
            active_cl_ord_id="V-PR21-2",
            side="buy",
            ord_type="limit",
            tif="gtc",
            order_qty=Qty.from_str("100"),
            cum_executed=Qty.from_str("0"),
            term_price_scale=2,
            term_qty_scale=0,
            limit_px=Price.from_str("100.00"),
            pending_replace={
                "req_cl_ord_id": "V-PR21-R2",
                "new_qty": Qty.from_str("80"),
                123: "bad",
            },
        )


def test_pr171_snapshot_eq_not_implemented_for_foreign_types():
    from ordstate import VenueOrderSnapshot

    class AlwaysEq:
        def __eq__(self, other):
            return True

    osnap = OrderSnapshot(
        side="buy",
        ord_type="limit",
        tif="gtc",
        order_qty=Qty.from_str("100"),
        cum_qty=Qty.from_str("0"),
        ack="acknowledged",
        closure="open",
        limit_px=Price.from_str("100.00"),
    )
    vsnap = VenueOrderSnapshot(
        instrument_id="AAPL",
        active_cl_ord_id="V-PR22-1",
        side="buy",
        ord_type="limit",
        tif="gtc",
        order_qty=Qty.from_str("100"),
        cum_executed=Qty.from_str("0"),
        term_price_scale=2,
        term_qty_scale=0,
        limit_px=Price.from_str("100.00"),
    )

    for snap in (osnap, vsnap):
        assert (snap == "other") is False
        assert (snap != "other") is True
        assert snap.__eq__("other") is NotImplemented
        assert snap.__eq__(None) is NotImplemented
        assert snap.__eq__(123) is NotImplemented
        assert (snap == AlwaysEq()) is True

    assert osnap.__eq__(vsnap) is NotImplemented
    assert vsnap.__eq__(osnap) is NotImplemented
    assert (osnap == vsnap) is False


def test_pr171_registry_config_auto_sizes_max_aliases_for_churn():
    assert RegistryConfig(64).max_aliases == 64 * 7
    assert RegistryConfig(64, max_aliases_per_order=8).max_aliases == 64 * 11
    assert RegistryConfig(64, max_aliases=300, max_aliases_per_order=8).max_aliases == 300
    assert RegistryConfig(16_777_216, max_aliases_per_order=4).max_aliases == 67_108_864

    max_orders = 64
    ven = VenueRegistry(RegistryConfig(max_orders, max_aliases_per_order=8))
    keys = []
    active_cl = []
    ts = 1
    for i in range(max_orders):
        cl_id = f"PY-CHURN-{i}-0"
        r = ven.client_new_order(
            cl_ord_id=cl_id,
            report_exec_id=f"PY-R-NEW-{i}",
            instrument_id="AAPL",
            side="buy",
            ord_type="limit",
            tif="gtc",
            qty=Qty.from_str("100"),
            limit_px=Price.from_str("100.00"),
            term_price_scale=2,
            term_qty_scale=0,
            ts=ts,
        )
        assert r["outcome"]["kind"] == "applied"
        ts += 1
        k = r["outputs"][0]["order_key"]
        keys.append(k)
        active_cl.append(cl_id)
        acc = ven.engine_accept_new(k, f"PY-E-ACC-{i}", f"PY-VO-{i}", ts=ts)
        assert acc["outcome"]["kind"] == "applied"
        ts += 1

    # Run 10 full replace cycles across all 64 live orders.
    for cycle in range(1, 11):
        for i in range(max_orders):
            next_cl = f"PY-CHURN-{i}-{cycle}"
            rep = ven.client_replace_request(
                cl_ord_id=next_cl,
                orig_cl_ord_id=active_cl[i],
                report_exec_id=f"PY-R-REP-{i}-{cycle}",
                new_qty=Qty.from_str(str(100 + cycle)),
                ts=ts,
            )
            assert rep["outcome"]["kind"] == "applied"
            ts += 1
            acc = ven.engine_accept_replace(
                keys[i],
                f"PY-E-REP-{i}-{cycle}",
                req_cl_ord_id=next_cl,
                ts=ts,
            )
            assert acc["outcome"]["kind"] == "applied"
            ts += 1
            active_cl[i] = next_cl
