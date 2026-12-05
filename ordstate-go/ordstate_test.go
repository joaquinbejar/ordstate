package ordstate

import (
	"errors"
	"testing"
)

func TestABIVersion(t *testing.T) {
	major, minor := ABIVersion()
	if major != 1 || minor != 0 {
		t.Fatalf("expected ABI 1.0, got %d.%d", major, minor)
	}
	if caps := ABICapabilities(); caps != 0 {
		t.Fatalf("expected capabilities 0, got %d", caps)
	}
}

func TestVenueLifecycleReplayAndClose(t *testing.T) {
	cfg := DefaultConfig(16)
	reg, err := NewVenueRegistry(cfg)
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	digest, err := reg.ConfigDigest()
	if err != nil {
		t.Fatalf("ConfigDigest: %v", err)
	}
	var zero [32]byte
	if digest == zero {
		t.Fatalf("expected non-zero config digest")
	}

	var records [][]byte
	record := func() {
		rec, err := reg.LastRecord()
		if err != nil {
			t.Fatalf("LastRecord: %v", err)
		}
		records = append(records, rec)
	}

	out, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "GO-V-1",
		ReportExecID:   "R-0",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("ClientNewOrder: %v", err)
	}
	record()
	key := out.OrderKey

	if _, err := reg.EngineAcceptNew(key, "E-1", "VID-1", 2000); err != nil {
		t.Fatalf("EngineAcceptNew: %v", err)
	}
	record()

	// Two partial fills: (40*100.20 + 60*100.40)/100 = 100.32
	if _, err := reg.EngineFill(key, "F-1", Qty{Mantissa: 40, Scale: 0}, Price{Mantissa: 10020, Scale: 2}, 3000); err != nil {
		t.Fatalf("EngineFill 1: %v", err)
	}
	record()
	if _, err := reg.EngineFill(key, "F-2", Qty{Mantissa: 60, Scale: 0}, Price{Mantissa: 10040, Scale: 2}, 4000); err != nil {
		t.Fatalf("EngineFill 2: %v", err)
	}
	record()

	view, err := reg.GetOrder(key)
	if err != nil {
		t.Fatalf("GetOrder: %v", err)
	}
	if view.OrdStatus != OrdStatusFilled {
		t.Fatalf("expected Filled, got %d", view.OrdStatus)
	}
	if view.CumExecuted.Mantissa != 100 || view.LeavesQty.Mantissa != 0 {
		t.Fatalf("unexpected cum=%d leaves=%d", view.CumExecuted.Mantissa, view.LeavesQty.Mantissa)
	}
	if view.AvgPx == nil || view.AvgPx.Mantissa != 10032 || view.AvgPx.Scale != 2 {
		t.Fatalf("expected avg_px=100.32, got %+v", view.AvgPx)
	}

	// Deterministic replay into a fresh registry
	replay, err := NewVenueRegistry(cfg)
	if err != nil {
		t.Fatalf("NewVenueRegistry (replay): %v", err)
	}
	defer replay.Close()
	for i, rec := range records {
		if _, err := replay.ReplayRecord(rec); err != nil {
			t.Fatalf("ReplayRecord[%d]: %v", i, err)
		}
	}
	rview, err := replay.GetOrder(key)
	if err != nil {
		t.Fatalf("replay GetOrder: %v", err)
	}
	if rview.OrdStatus != OrdStatusFilled || rview.AvgPx == nil || rview.AvgPx.Mantissa != 10032 {
		t.Fatalf("replay mismatch: %+v", rview)
	}

	if _, err := reg.PurgeOrder(key, 5000); err != nil {
		t.Fatalf("PurgeOrder: %v", err)
	}

	// Close idempotency + ErrClosed guard
	if err := reg.Close(); err != nil {
		t.Fatalf("Close 1: %v", err)
	}
	if err := reg.Close(); err != nil {
		t.Fatalf("Close 2: %v", err)
	}
	if _, err := reg.GetOrder(key); !errors.Is(err, ErrClosed) {
		t.Fatalf("expected ErrClosed after Close, got %v", err)
	}
}

func TestClientLifecycleAndReplay(t *testing.T) {
	cfg := DefaultConfig(16)
	cli, err := NewClientRegistry(cfg)
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	var records [][]byte
	record := func() {
		rec, err := cli.LastRecord()
		if err != nil {
			t.Fatalf("LastRecord: %v", err)
		}
		records = append(records, rec)
	}

	out, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "GO-C-1",
		InstrumentID:   "NVDA",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 50, Scale: 0},
		LimitPx:        &Price{Mantissa: 1250, Scale: 2},
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("SendNew: %v", err)
	}
	record()
	key := out.OrderKey

	if _, err := cli.OnAckNew(key, "GO-C-1", "B-100", 2000); err != nil {
		t.Fatalf("OnAckNew: %v", err)
	}
	record()

	if _, err := cli.OnExecution(key, "EX-1", Qty{Mantissa: 20, Scale: 0}, Price{Mantissa: 1240, Scale: 2}, 3000); err != nil {
		t.Fatalf("OnExecution: %v", err)
	}
	record()

	if _, err := cli.SendCancel("GO-C-2", key, 4000); err != nil {
		t.Fatalf("SendCancel: %v", err)
	}
	record()

	if _, err := cli.OnCanceled(key, "GO-C-2", "B-100", 5000); err != nil {
		t.Fatalf("OnCanceled: %v", err)
	}
	record()

	view, err := cli.GetOrder(key)
	if err != nil {
		t.Fatalf("GetOrder: %v", err)
	}
	if view.OrdStatus != OrdStatusCanceled || view.CumExecuted.Mantissa != 20 {
		t.Fatalf("unexpected client view: %+v", view)
	}

	replay, err := NewClientRegistry(cfg)
	if err != nil {
		t.Fatalf("NewClientRegistry (replay): %v", err)
	}
	defer replay.Close()
	for i, rec := range records {
		if _, err := replay.ReplayRecord(rec); err != nil {
			t.Fatalf("ReplayRecord[%d]: %v", i, err)
		}
	}
	rview, err := replay.GetOrder(key)
	if err != nil {
		t.Fatalf("replay GetOrder: %v", err)
	}
	if rview.OrdStatus != OrdStatusCanceled || rview.CumExecuted.Mantissa != 20 {
		t.Fatalf("replay client mismatch: %+v", rview)
	}
}
