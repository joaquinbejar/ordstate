package ordstate

import (
	"fmt"
	"testing"
)

func BenchmarkVenueLifecycle4Apply(b *testing.B) {
	cfg := DefaultConfig(1024)
	reg, err := NewVenueRegistry(cfg)
	if err != nil {
		b.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	px := Price{Mantissa: 15000, Scale: 2}
	qty := Qty{Mantissa: 100, Scale: 0}

	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		id := fmt.Sprintf("GO-V-%d", i+1)
		out, err := reg.ClientNewOrder(VenueNewOrder{
			ClOrdID:        id,
			ReportExecID:   id,
			InstrumentID:   "AAPL",
			Side:           SideBuy,
			OrdType:        OrdTypeLimit,
			TIF:            TIFGtc,
			TermPriceScale: 2,
			TermQtyScale:   0,
			Qty:            qty,
			LimitPx:        &px,
			TS:             uint64(i + 1),
		})
		if err != nil {
			b.Fatalf("ClientNewOrder: %v", err)
		}
		if _, err := reg.EngineAcceptNew(out.OrderKey, id, id, uint64(i+1)); err != nil {
			b.Fatalf("EngineAcceptNew: %v", err)
		}
		if _, err := reg.EngineFill(out.OrderKey, id, qty, px, uint64(i+1)); err != nil {
			b.Fatalf("EngineFill: %v", err)
		}
		if _, err := reg.PurgeOrder(out.OrderKey, uint64(i+1)); err != nil {
			b.Fatalf("PurgeOrder: %v", err)
		}
	}
}

func BenchmarkClientLifecycle4Apply(b *testing.B) {
	cfg := DefaultConfig(1024)
	cli, err := NewClientRegistry(cfg)
	if err != nil {
		b.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	px := Price{Mantissa: 35000, Scale: 2}
	qty := Qty{Mantissa: 100, Scale: 0}

	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		id := fmt.Sprintf("GO-C-%d", i+1)
		out, err := cli.SendNew(ClientNewOrder{
			ClOrdID:        id,
			InstrumentID:   "MSFT",
			Side:           SideBuy,
			OrdType:        OrdTypeLimit,
			TIF:            TIFGtc,
			TermPriceScale: 2,
			TermQtyScale:   0,
			Qty:            qty,
			LimitPx:        &px,
			TS:             uint64(i + 1),
		})
		if err != nil {
			b.Fatalf("SendNew: %v", err)
		}
		if _, err := cli.OnAckNew(out.OrderKey, id, id, uint64(i+1)); err != nil {
			b.Fatalf("OnAckNew: %v", err)
		}
		if _, err := cli.OnExecution(out.OrderKey, id, qty, px, uint64(i+1)); err != nil {
			b.Fatalf("OnExecution: %v", err)
		}
		if _, err := cli.PurgeOrder(out.OrderKey, uint64(i+1)); err != nil {
			b.Fatalf("PurgeOrder: %v", err)
		}
	}
}
