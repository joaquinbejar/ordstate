import pytest

from ordstate import (
    ClientRegistry,
    Price,
    Qty,
    RegistryConfig,
    VenueRegistry,
    __version__,
)


def test_version_and_fixed_point():
    assert __version__ == "1.2.0"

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
