//! Zero-dependency byte cursor for deterministic fuzz input decoding.

#![allow(dead_code)]

use ordstate_core::prelude::*;

pub struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    pub fn u8(&mut self) -> u8 {
        if self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
            b
        } else {
            0
        }
    }

    pub fn bool(&mut self) -> bool {
        self.u8() & 1 == 1
    }

    pub fn u64(&mut self) -> u64 {
        let mut arr = [0u8; 8];
        for b in &mut arr {
            *b = self.u8();
        }
        u64::from_le_bytes(arr)
    }

    pub fn i64(&mut self) -> i64 {
        self.u64() as i64
    }

    pub fn bytes(&mut self, max_len: usize) -> &'a [u8] {
        let raw = self.u8();
        let rem = self.data.len().saturating_sub(self.pos);
        let len = (usize::from(raw) % (max_len + 1)).min(rem);
        let start = self.pos;
        self.pos += len;
        &self.data[start..start + len]
    }

    pub fn ascii_id(&mut self, prefix: u8) -> [u8; 8] {
        let idx = self.u8() % 16;
        [
            prefix,
            b'-',
            b'A' + (idx % 16),
            b'0' + (idx % 10),
            0,
            0,
            0,
            0,
        ]
    }

    pub fn cl_id(&mut self) -> ClOrdId {
        let raw = self.ascii_id(b'C');
        ClOrdId::try_new(&raw[..4]).expect("valid cl")
    }

    pub fn ven_id(&mut self) -> VenueOrderId {
        let raw = self.ascii_id(b'V');
        VenueOrderId::try_new(&raw[..4]).expect("valid vid")
    }

    pub fn exec_id(&mut self) -> ExecId {
        let raw = self.ascii_id(b'E');
        ExecId::try_new(&raw[..4]).expect("valid eid")
    }

    pub fn inst_id(&mut self) -> InstrumentId {
        InstrumentId::try_new(b"AAPL").expect("valid inst")
    }

    pub fn qty(&mut self) -> Qty {
        let m = i64::from(self.u8() % 20);
        Qty::try_new(m, 0).expect("qty")
    }

    pub fn nz_qty(&mut self) -> NonZeroQty {
        let m = i64::from((self.u8() % 20) + 1);
        NonZeroQty::try_new(m, 0).expect("nzq")
    }

    pub fn price(&mut self) -> Price {
        let m = i64::from(self.u8()) * 100 - 500;
        Price::try_new(m, 2).expect("px")
    }

    pub fn ob(&mut self) -> Option<ObsBoundary> {
        if self.bool() {
            let epoch = u64::from(self.u8() % 3);
            let seq = u64::from((self.u8() % 32) + 1);
            ObsBoundary::try_new(epoch, seq).ok()
        } else {
            None
        }
    }

    pub fn ord_type(&mut self) -> OrdType {
        match self.u8() % 7 {
            0 => OrdType::Market,
            1 => OrdType::Limit,
            2 => OrdType::Stop,
            3 => OrdType::StopLimit,
            4 => OrdType::TrailingStop,
            5 => OrdType::TrailingStopLimit,
            _ => OrdType::Pegged,
        }
    }

    pub fn tif(&mut self) -> TimeInForce {
        match self.u8() % 7 {
            0 => TimeInForce::Day,
            1 => TimeInForce::Gtc,
            2 => TimeInForce::Gtd,
            3 => TimeInForce::Ioc,
            4 => TimeInForce::Fok,
            5 => TimeInForce::AtTheOpen,
            _ => TimeInForce::AtTheClose,
        }
    }

    pub fn exec_inst(&mut self) -> ExecInstFlags {
        match self.u8() % 5 {
            0 => ExecInstFlags::NONE,
            1 => ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
            2 => ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
            3 => ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY | ExecInstFlags::ALL_OR_NONE),
            _ => ExecInstFlags::from_bits(1 << 20),
        }
    }

    pub fn price_spec(&mut self) -> PriceSpec {
        match self.u8() % 4 {
            0 => PriceSpec::None,
            1 => PriceSpec::Trail(TrailSpec {
                offset: TrailOffset::Bps(u32::from(self.u8()) * 40),
                limit_offset: self.bool().then(|| self.price()),
            }),
            2 => PriceSpec::Trail(TrailSpec {
                offset: TrailOffset::Absolute(self.price()),
                limit_offset: self.bool().then(|| self.price()),
            }),
            _ => PriceSpec::Peg(PegSpec {
                ref_price: PegRefPrice::from_u8(self.u8() % 4).unwrap_or(PegRefPrice::Midpoint),
                offset: self.bool().then(|| self.price()),
            }),
        }
    }

    pub fn field_update<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> FieldUpdate<T> {
        match self.u8() % 3 {
            0 => FieldUpdate::Keep,
            1 => FieldUpdate::Set(f(self)),
            _ => FieldUpdate::Clear,
        }
    }

    pub fn restatement_reason(&mut self) -> ExecRestatementReason {
        match self.u8() % 8 {
            0 => ExecRestatementReason::GtCorporateAction,
            1 => ExecRestatementReason::GtRenewal,
            2 => ExecRestatementReason::VerbalChange,
            3 => ExecRestatementReason::Repricing,
            4 => ExecRestatementReason::BrokerOption,
            5 => ExecRestatementReason::PartialDecline,
            6 => ExecRestatementReason::TriggerActivated,
            _ => ExecRestatementReason::Other,
        }
    }
}
