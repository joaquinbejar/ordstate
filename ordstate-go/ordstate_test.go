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

func TestDayAndGtdOrdersWithExpireAt(t *testing.T) {
	cfg := DefaultConfig(16)
	reg, err := NewVenueRegistry(cfg)
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	// GTD with non-zero ExpireAt (without setting HasExpireAt explicitly).
	out, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "GTD-1",
		ReportExecID:   "R-GTD-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		ExpireAt:       5000,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Venue GTD ClientNewOrder failed: %v", err)
	}
	if out.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for GTD order")
	}

	// DAY with non-zero ExpireAt.
	out, err = reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "DAY-1",
		ReportExecID:   "R-DAY-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFDay,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		ExpireAt:       5000,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Venue DAY ClientNewOrder failed: %v", err)
	}
	if out.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for DAY order")
	}

	// GTD with ExpireAt == 0 using HasExpireAt: true.
	out, err = reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "GTD-ZERO",
		ReportExecID:   "R-GTD-ZERO",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 10, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		HasExpireAt:    true,
		ExpireAt:       0,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Venue GTD (ExpireAt=0, HasExpireAt=true) failed: %v", err)
	}
	if out.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for GTD-ZERO order")
	}

	// ClientRegistry SendNew with GTD and DAY.
	cli, err := NewClientRegistry(cfg)
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	cout, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-GTD-1",
		InstrumentID:   "NVDA",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 50, Scale: 0},
		LimitPx:        &Price{Mantissa: 1250, Scale: 2},
		ExpireAt:       5000,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Client GTD SendNew failed: %v", err)
	}
	if cout.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for client GTD order")
	}

	cout, err = cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-DAY-ZERO",
		InstrumentID:   "NVDA",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFDay,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 50, Scale: 0},
		LimitPx:        &Price{Mantissa: 1250, Scale: 2},
		HasExpireAt:    true,
		ExpireAt:       0,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Client DAY (ExpireAt=0, HasExpireAt=true) SendNew failed: %v", err)
	}
	if cout.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for client DAY-ZERO order")
	}
}

func TestVenueWireRejectReturnsErrorAndOutputs(t *testing.T) {
	cfg := DefaultConfig(16)
	reg, err := NewVenueRegistry(cfg)
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	// 1. DAY order without ExpireAt triggers a wire reject (InvalidOrderParams = 7).
	out, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "DAY-NO-EXP",
		ReportExecID:   "R-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFDay,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		TS:             1000,
	})
	if err == nil {
		t.Fatalf("expected wire reject error for DAY without ExpireAt, got nil (out=%+v)", out)
	}
	if !errors.Is(err, ErrOrderRejected) {
		t.Fatalf("expected errors.Is(err, ErrOrderRejected), got %v", err)
	}
	var rejErr *RejectError
	if !errors.As(err, &rejErr) {
		t.Fatalf("expected *RejectError, got %T", err)
	}
	if rejErr.ReasonCode == 0 {
		t.Fatalf("expected non-zero ReasonCode for invalid params, got %+v", rejErr)
	}
	if len(out.Outputs) == 0 || out.Outputs[0].OrdStatus != OrdStatusRejected {
		t.Fatalf("expected decoded EmitExecReport(Rejected) output, got %+v", out.Outputs)
	}

	// 2. Duplicate ClOrdID triggers a wire reject (DuplicateOrder = 6).
	if _, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "DUP-1",
		ReportExecID:   "R-2",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		TS:             1000,
	}); err != nil {
		t.Fatalf("first DUP-1 order failed: %v", err)
	}

	out, err = reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "DUP-1",
		ReportExecID:   "R-3",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		TS:             2000,
	})
	if !errors.Is(err, ErrOrderRejected) {
		t.Fatalf("expected ErrOrderRejected for duplicate ClOrdID, got %v", err)
	}
	if !errors.As(err, &rejErr) || rejErr.ReasonCode != 6 {
		t.Fatalf("expected DuplicateOrder (6), got %+v", rejErr)
	}
	if out.OrderKey != 0 || len(out.Outputs) != 1 || out.Outputs[0].ReasonCode != 6 {
		t.Fatalf("unexpected duplicate reject outcome: %+v", out)
	}
}

func TestPeggedAndTrailingOrdersWithPriceSpec(t *testing.T) {
	vreg, err := NewVenueRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer vreg.Close()

	creg, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer creg.Close()

	pegSpec := PriceSpec{
		Kind:        PriceSpecPeg,
		PegRefPrice: PegRefMidpoint,
		OffsetPx:    &Price{Mantissa: -5, Scale: 2},
	}
	trailAbsSpec := PriceSpec{
		Kind:            PriceSpecTrail,
		TrailOffsetKind: TrailOffsetAbsolute,
		OffsetPx:        &Price{Mantissa: 50, Scale: 2},
	}
	trailLimitBpsSpec := PriceSpec{
		Kind:            PriceSpecTrail,
		TrailOffsetKind: TrailOffsetBps,
		TrailBps:        250,
		LimitOffsetPx:   &Price{Mantissa: -10, Scale: 2},
	}

	// VenueRegistry: Pegged, TrailingStop, TrailingStopLimit.
	for _, tc := range []struct {
		id      string
		rep     string
		ordType OrdType
		limitPx *Price
		spec    PriceSpec
	}{
		{"V-PEG", "VR-1", OrdTypePegged, &Price{Mantissa: 10050, Scale: 2}, pegSpec},
		{"V-TS", "VR-2", OrdTypeTrailingStop, nil, trailAbsSpec},
		{"V-TSL", "VR-3", OrdTypeTrailingStopLimit, nil, trailLimitBpsSpec},
	} {
		out, err := vreg.ClientNewOrder(VenueNewOrder{
			ClOrdID:        tc.id,
			ReportExecID:   tc.rep,
			InstrumentID:   "AAPL",
			Side:           SideBuy,
			OrdType:        tc.ordType,
			TIF:            TIFGtc,
			TermPriceScale: 2,
			TermQtyScale:   0,
			Qty:            Qty{Mantissa: 100, Scale: 0},
			LimitPx:        tc.limitPx,
			PriceSpec:      tc.spec,
			TS:             1000,
		})
		if err != nil {
			t.Fatalf("VenueRegistry %s failed: %v", tc.id, err)
		}
		if out.OrderKey == 0 {
			t.Fatalf("VenueRegistry %s returned OrderKey=0", tc.id)
		}
	}

	// ClientRegistry: Pegged, TrailingStop, TrailingStopLimit.
	for _, tc := range []struct {
		id      string
		ordType OrdType
		limitPx *Price
		spec    PriceSpec
	}{
		{"C-PEG", OrdTypePegged, &Price{Mantissa: 10050, Scale: 2}, pegSpec},
		{"C-TS", OrdTypeTrailingStop, nil, trailAbsSpec},
		{"C-TSL", OrdTypeTrailingStopLimit, nil, trailLimitBpsSpec},
	} {
		out, err := creg.SendNew(ClientNewOrder{
			ClOrdID:        tc.id,
			InstrumentID:   "AAPL",
			Side:           SideBuy,
			OrdType:        tc.ordType,
			TIF:            TIFGtc,
			TermPriceScale: 2,
			TermQtyScale:   0,
			Qty:            Qty{Mantissa: 100, Scale: 0},
			LimitPx:        tc.limitPx,
			PriceSpec:      tc.spec,
			TS:             1000,
		})
		if err != nil {
			t.Fatalf("ClientRegistry %s failed: %v", tc.id, err)
		}
		if out.OrderKey == 0 {
			t.Fatalf("ClientRegistry %s returned OrderKey=0", tc.id)
		}
	}
}
