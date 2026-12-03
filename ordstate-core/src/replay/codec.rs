//! Hand-written zero-allocation canonical binary codec for input-log replay.
//!
//! Every encoded record fits within [`MAX_RECORD_BYTES`] (`1024` bytes) and
//! begins with a 6-byte header:
//! - `[0..4]`: `REPLAY_SCHEMA_VERSION` (`u32` little-endian)
//! - `[4]`: perspective tag (`0` = Venue, `1` = Client)
//! - `[5]`: input variant tag (`u8`)

#[cfg(any(feature = "venue", feature = "client"))]
use crate::error::ReplayError;
#[cfg(any(feature = "venue", feature = "client"))]
use crate::types::enums::{
    AckState, ClosureState, CxlRejReason, ExecRestatementReason, OrdRejReason, OrdType, Side,
    TimeInForce,
};
#[cfg(feature = "client")]
use crate::types::enums::{CxlRejResponseTo, LocalRejectReason, ReportedStatus};
#[cfg(any(feature = "venue", feature = "client"))]
use crate::types::fixed::{NonZeroQty, Price, Qty, RawPrice, RawQty};
#[cfg(any(feature = "venue", feature = "client"))]
use crate::types::ids::{ClOrdId, ExecId, ExtId, InstrumentId, OrderKey, UserData, VenueOrderId};
#[cfg(feature = "client")]
use crate::types::ids::{ObsBoundary, OrderRef};
#[cfg(any(feature = "venue", feature = "client"))]
use crate::types::modifiers::{
    ExecInstFlags, FieldUpdate, PegRefPrice, PegSpec, PriceSpec, TrailOffset, TrailSpec,
};
#[cfg(any(feature = "venue", feature = "client"))]
use crate::types::time::{DeadlineRev, Timestamp};

/// Replay wire schema version (`2` for v0.2.1; rejects v0/v1 logs from 0.1.0/0.2.0).
pub const REPLAY_SCHEMA_VERSION: u32 = 2;

/// Maximum byte length of any canonical input-log replay record.
pub const MAX_RECORD_BYTES: usize = 1024;

/// Perspective tag for venue records.
pub const PERSPECTIVE_VENUE: u8 = 0;
/// Perspective tag for client records.
pub const PERSPECTIVE_CLIENT: u8 = 1;

#[cfg(any(feature = "venue", feature = "client"))]
struct Writer<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

#[cfg(any(feature = "venue", feature = "client"))]
#[allow(dead_code)]
impl<'a> Writer<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn write_u8(&mut self, v: u8) -> Result<(), ReplayError> {
        let Some(dst) = self.buf.get_mut(self.pos) else {
            return Err(ReplayError::InvalidReplayRecord {
                reason: "record exceeds max bytes",
            });
        };
        *dst = v;
        self.pos += 1;
        Ok(())
    }

    fn write_bool(&mut self, v: bool) -> Result<(), ReplayError> {
        self.write_u8(u8::from(v))
    }

    fn write_i32(&mut self, v: i32) -> Result<(), ReplayError> {
        self.write_slice(&v.to_le_bytes())
    }

    fn write_u32(&mut self, v: u32) -> Result<(), ReplayError> {
        self.write_slice(&v.to_le_bytes())
    }

    fn write_i64(&mut self, v: i64) -> Result<(), ReplayError> {
        self.write_slice(&v.to_le_bytes())
    }

    fn write_u64(&mut self, v: u64) -> Result<(), ReplayError> {
        self.write_slice(&v.to_le_bytes())
    }

    fn write_slice(&mut self, s: &[u8]) -> Result<(), ReplayError> {
        let end = self.pos + s.len();
        let Some(dst) = self.buf.get_mut(self.pos..end) else {
            return Err(ReplayError::InvalidReplayRecord {
                reason: "record exceeds max bytes",
            });
        };
        dst.copy_from_slice(s);
        self.pos = end;
        Ok(())
    }

    fn write_ext_id(&mut self, id: &ExtId) -> Result<(), ReplayError> {
        #[allow(clippy::cast_possible_truncation)]
        self.write_u8(id.len() as u8)?;
        self.write_slice(id.as_bytes())
    }

    fn write_opt_ext_id(&mut self, id: Option<&ExtId>) -> Result<(), ReplayError> {
        match id {
            Some(v) => {
                self.write_u8(1)?;
                self.write_ext_id(v)
            }
            None => self.write_u8(0),
        }
    }

    fn write_price(&mut self, p: Price) -> Result<(), ReplayError> {
        self.write_i64(p.mantissa())?;
        self.write_u8(p.scale())
    }

    fn write_opt_price(&mut self, p: Option<Price>) -> Result<(), ReplayError> {
        match p {
            Some(v) => {
                self.write_u8(1)?;
                self.write_price(v)
            }
            None => self.write_u8(0),
        }
    }

    fn write_qty(&mut self, q: Qty) -> Result<(), ReplayError> {
        self.write_i64(q.mantissa())?;
        self.write_u8(q.scale())
    }

    fn write_opt_qty(&mut self, q: Option<Qty>) -> Result<(), ReplayError> {
        match q {
            Some(v) => {
                self.write_u8(1)?;
                self.write_qty(v)
            }
            None => self.write_u8(0),
        }
    }

    fn write_opt_nz_qty(&mut self, q: Option<NonZeroQty>) -> Result<(), ReplayError> {
        self.write_opt_qty(q.map(NonZeroQty::as_qty))
    }

    fn write_price_spec(&mut self, spec: PriceSpec) -> Result<(), ReplayError> {
        match spec {
            PriceSpec::None => self.write_u8(0),
            PriceSpec::Trail(t) => {
                self.write_u8(1)?;
                match t.offset {
                    TrailOffset::Absolute(p) => {
                        self.write_u8(0)?;
                        self.write_price(p)?;
                    }
                    TrailOffset::Bps(bps) => {
                        self.write_u8(1)?;
                        self.write_u32(bps)?;
                    }
                }
                self.write_opt_price(t.limit_offset)
            }
            PriceSpec::Peg(p) => {
                self.write_u8(2)?;
                self.write_u8(p.ref_price as u8)?;
                self.write_opt_price(p.offset)
            }
        }
    }

    fn write_opt_price_spec(&mut self, spec: Option<PriceSpec>) -> Result<(), ReplayError> {
        match spec {
            Some(s) => {
                self.write_u8(1)?;
                self.write_price_spec(s)
            }
            None => self.write_u8(0),
        }
    }

    fn write_field_update_price(&mut self, u: FieldUpdate<Price>) -> Result<(), ReplayError> {
        match u {
            FieldUpdate::Keep => self.write_u8(0),
            FieldUpdate::Set(p) => {
                self.write_u8(1)?;
                self.write_price(p)
            }
            FieldUpdate::Clear => self.write_u8(2),
        }
    }

    fn write_field_update_raw_price(
        &mut self,
        u: FieldUpdate<RawPrice>,
    ) -> Result<(), ReplayError> {
        match u {
            FieldUpdate::Keep => self.write_u8(0),
            FieldUpdate::Set(p) => {
                self.write_u8(1)?;
                self.write_i64(p.get())
            }
            FieldUpdate::Clear => self.write_u8(2),
        }
    }

    fn write_field_update_qty(&mut self, u: FieldUpdate<Qty>) -> Result<(), ReplayError> {
        match u {
            FieldUpdate::Keep => self.write_u8(0),
            FieldUpdate::Set(q) => {
                self.write_u8(1)?;
                self.write_qty(q)
            }
            FieldUpdate::Clear => self.write_u8(2),
        }
    }

    fn write_field_update_nz_qty(&mut self, u: FieldUpdate<NonZeroQty>) -> Result<(), ReplayError> {
        match u {
            FieldUpdate::Keep => self.write_u8(0),
            FieldUpdate::Set(q) => {
                self.write_u8(1)?;
                self.write_qty(q.as_qty())
            }
            FieldUpdate::Clear => self.write_u8(2),
        }
    }

    fn write_field_update_raw_qty(&mut self, u: FieldUpdate<RawQty>) -> Result<(), ReplayError> {
        match u {
            FieldUpdate::Keep => self.write_u8(0),
            FieldUpdate::Set(q) => {
                self.write_u8(1)?;
                self.write_i64(q.get())
            }
            FieldUpdate::Clear => self.write_u8(2),
        }
    }

    fn write_field_update_ts(&mut self, u: FieldUpdate<Timestamp>) -> Result<(), ReplayError> {
        match u {
            FieldUpdate::Keep => self.write_u8(0),
            FieldUpdate::Set(t) => {
                self.write_u8(1)?;
                self.write_u64(t.as_nanos())
            }
            FieldUpdate::Clear => self.write_u8(2),
        }
    }

    fn write_field_update_price_spec(
        &mut self,
        u: FieldUpdate<PriceSpec>,
    ) -> Result<(), ReplayError> {
        match u {
            FieldUpdate::Keep => self.write_u8(0),
            FieldUpdate::Set(s) => {
                self.write_u8(1)?;
                self.write_price_spec(s)
            }
            FieldUpdate::Clear => self.write_u8(2),
        }
    }

    fn write_opt_ts(&mut self, ts: Option<Timestamp>) -> Result<(), ReplayError> {
        match ts {
            Some(v) => {
                self.write_u8(1)?;
                self.write_u64(v.as_nanos())
            }
            None => self.write_u8(0),
        }
    }

    fn write_opt_u64(&mut self, v: Option<u64>) -> Result<(), ReplayError> {
        match v {
            Some(x) => {
                self.write_u8(1)?;
                self.write_u64(x)
            }
            None => self.write_u8(0),
        }
    }

    #[cfg(feature = "client")]
    fn write_opt_obs(&mut self, obs: Option<ObsBoundary>) -> Result<(), ReplayError> {
        match obs {
            Some(b) => {
                self.write_u8(1)?;
                self.write_u64(b.epoch())?;
                self.write_u64(b.seq().get())
            }
            None => self.write_u8(0),
        }
    }

    #[cfg(feature = "client")]
    fn write_order_ref(&mut self, r: OrderRef) -> Result<(), ReplayError> {
        match r {
            OrderRef::Key(k) => {
                self.write_u8(0)?;
                self.write_u64(k.to_raw())
            }
            OrderRef::ClOrdId(cl) => {
                self.write_u8(1)?;
                self.write_ext_id(cl.as_ext_id())
            }
            OrderRef::VenueOrderId(v) => {
                self.write_u8(2)?;
                self.write_ext_id(v.as_ext_id())
            }
        }
    }

    #[cfg(feature = "client")]
    fn write_opt_reported_status(&mut self, rs: Option<ReportedStatus>) -> Result<(), ReplayError> {
        match rs {
            Some(s) => {
                self.write_u8(1)?;
                self.write_u8(s.fix_byte())
            }
            None => self.write_u8(0),
        }
    }
}

#[cfg(any(feature = "venue", feature = "client"))]
struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

#[cfg(any(feature = "venue", feature = "client"))]
#[allow(dead_code)]
impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn ensure_eof(&self) -> Result<(), ReplayError> {
        if self.pos != self.buf.len() {
            return Err(ReplayError::InvalidReplayRecord {
                reason: "trailing bytes in replay record",
            });
        }
        Ok(())
    }

    fn read_u8(&mut self) -> Result<u8, ReplayError> {
        let Some(&b) = self.buf.get(self.pos) else {
            return Err(ReplayError::InvalidReplayRecord {
                reason: "unexpected eof",
            });
        };
        self.pos += 1;
        Ok(b)
    }

    fn read_bool(&mut self) -> Result<bool, ReplayError> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid bool byte",
            }),
        }
    }

    fn read_i32(&mut self) -> Result<i32, ReplayError> {
        let s = self.read_slice(4)?;
        let mut b = [0u8; 4];
        b.copy_from_slice(s);
        Ok(i32::from_le_bytes(b))
    }

    fn read_u32(&mut self) -> Result<u32, ReplayError> {
        let s = self.read_slice(4)?;
        let mut b = [0u8; 4];
        b.copy_from_slice(s);
        Ok(u32::from_le_bytes(b))
    }

    fn read_i64(&mut self) -> Result<i64, ReplayError> {
        let s = self.read_slice(8)?;
        let mut b = [0u8; 8];
        b.copy_from_slice(s);
        Ok(i64::from_le_bytes(b))
    }

    fn read_u64(&mut self) -> Result<u64, ReplayError> {
        let s = self.read_slice(8)?;
        let mut b = [0u8; 8];
        b.copy_from_slice(s);
        Ok(u64::from_le_bytes(b))
    }

    fn read_slice(&mut self, len: usize) -> Result<&'a [u8], ReplayError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(ReplayError::InvalidReplayRecord {
                reason: "length overflow",
            })?;
        let Some(s) = self.buf.get(self.pos..end) else {
            return Err(ReplayError::InvalidReplayRecord {
                reason: "unexpected eof",
            });
        };
        self.pos = end;
        Ok(s)
    }

    fn read_ext_id(&mut self) -> Result<ExtId, ReplayError> {
        let len = usize::from(self.read_u8()?);
        let bytes = self.read_slice(len)?;
        ExtId::try_from_bytes(bytes).map_err(|_| ReplayError::InvalidReplayRecord {
            reason: "ext_id too long",
        })
    }

    fn read_opt_ext_id(&mut self) -> Result<Option<ExtId>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => self.read_ext_id().map(Some),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid option tag",
            }),
        }
    }

    fn read_key(&mut self) -> Result<OrderKey, ReplayError> {
        OrderKey::from_raw(self.read_u64()?).map_err(|_| ReplayError::InvalidReplayRecord {
            reason: "invalid order key",
        })
    }

    fn read_price(&mut self) -> Result<Price, ReplayError> {
        let m = self.read_i64()?;
        let s = self.read_u8()?;
        Price::try_new(m, s).map_err(|_| ReplayError::InvalidReplayRecord {
            reason: "invalid price",
        })
    }

    fn read_opt_price(&mut self) -> Result<Option<Price>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => self.read_price().map(Some),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid opt price tag",
            }),
        }
    }

    fn read_qty(&mut self) -> Result<Qty, ReplayError> {
        let m = self.read_i64()?;
        let s = self.read_u8()?;
        Qty::try_new(m, s).map_err(|_| ReplayError::InvalidReplayRecord {
            reason: "invalid qty",
        })
    }

    fn read_nz_qty(&mut self) -> Result<NonZeroQty, ReplayError> {
        let m = self.read_i64()?;
        let s = self.read_u8()?;
        NonZeroQty::try_new(m, s).map_err(|_| ReplayError::InvalidReplayRecord {
            reason: "invalid non-zero qty",
        })
    }

    fn read_opt_qty(&mut self) -> Result<Option<Qty>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => self.read_qty().map(Some),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid opt qty tag",
            }),
        }
    }

    fn read_opt_nz_qty(&mut self) -> Result<Option<NonZeroQty>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => self.read_nz_qty().map(Some),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid opt nz qty tag",
            }),
        }
    }

    fn read_price_spec(&mut self) -> Result<PriceSpec, ReplayError> {
        match self.read_u8()? {
            0 => Ok(PriceSpec::None),
            1 => {
                let offset = match self.read_u8()? {
                    0 => TrailOffset::Absolute(self.read_price()?),
                    1 => TrailOffset::Bps(self.read_u32()?),
                    _ => {
                        return Err(ReplayError::InvalidReplayRecord {
                            reason: "invalid trail offset tag",
                        });
                    }
                };
                let limit_offset = self.read_opt_price()?;
                Ok(PriceSpec::Trail(TrailSpec {
                    offset,
                    limit_offset,
                }))
            }
            2 => {
                let ref_price = PegRefPrice::from_u8(self.read_u8()?).ok_or(
                    ReplayError::InvalidReplayRecord {
                        reason: "invalid peg ref price",
                    },
                )?;
                let offset = self.read_opt_price()?;
                Ok(PriceSpec::Peg(PegSpec { ref_price, offset }))
            }
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid price_spec tag",
            }),
        }
    }

    fn read_opt_price_spec(&mut self) -> Result<Option<PriceSpec>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => self.read_price_spec().map(Some),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid opt price_spec tag",
            }),
        }
    }

    fn read_field_update_price(&mut self) -> Result<FieldUpdate<Price>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(FieldUpdate::Keep),
            1 => Ok(FieldUpdate::Set(self.read_price()?)),
            2 => Ok(FieldUpdate::Clear),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid field_update price tag",
            }),
        }
    }

    fn read_field_update_raw_price(&mut self) -> Result<FieldUpdate<RawPrice>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(FieldUpdate::Keep),
            1 => Ok(FieldUpdate::Set(RawPrice(self.read_i64()?))),
            2 => Ok(FieldUpdate::Clear),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid field_update raw_price tag",
            }),
        }
    }

    fn read_field_update_qty(&mut self) -> Result<FieldUpdate<Qty>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(FieldUpdate::Keep),
            1 => Ok(FieldUpdate::Set(self.read_qty()?)),
            2 => Ok(FieldUpdate::Clear),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid field_update qty tag",
            }),
        }
    }

    fn read_field_update_nz_qty(&mut self) -> Result<FieldUpdate<NonZeroQty>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(FieldUpdate::Keep),
            1 => Ok(FieldUpdate::Set(self.read_nz_qty()?)),
            2 => Ok(FieldUpdate::Clear),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid field_update nz_qty tag",
            }),
        }
    }

    fn read_field_update_raw_qty(&mut self) -> Result<FieldUpdate<RawQty>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(FieldUpdate::Keep),
            1 => Ok(FieldUpdate::Set(RawQty(self.read_i64()?))),
            2 => Ok(FieldUpdate::Clear),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid field_update raw_qty tag",
            }),
        }
    }

    fn read_field_update_ts(&mut self) -> Result<FieldUpdate<Timestamp>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(FieldUpdate::Keep),
            1 => Ok(FieldUpdate::Set(Timestamp(self.read_u64()?))),
            2 => Ok(FieldUpdate::Clear),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid field_update ts tag",
            }),
        }
    }

    fn read_field_update_price_spec(&mut self) -> Result<FieldUpdate<PriceSpec>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(FieldUpdate::Keep),
            1 => Ok(FieldUpdate::Set(self.read_price_spec()?)),
            2 => Ok(FieldUpdate::Clear),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid field_update price_spec tag",
            }),
        }
    }

    fn read_opt_ts(&mut self) -> Result<Option<Timestamp>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(Timestamp(self.read_u64()?))),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid opt ts tag",
            }),
        }
    }

    fn read_opt_u64(&mut self) -> Result<Option<u64>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.read_u64()?)),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid opt u64 tag",
            }),
        }
    }

    #[cfg(feature = "client")]
    fn read_opt_obs(&mut self) -> Result<Option<ObsBoundary>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => {
                let epoch = self.read_u64()?;
                let seq = self.read_u64()?;
                ObsBoundary::try_new(epoch, seq).map(Some).map_err(|_| {
                    ReplayError::InvalidReplayRecord {
                        reason: "invalid obs_boundary",
                    }
                })
            }
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid opt obs tag",
            }),
        }
    }

    #[cfg(feature = "client")]
    fn read_order_ref(&mut self) -> Result<OrderRef, ReplayError> {
        match self.read_u8()? {
            0 => Ok(OrderRef::Key(self.read_key()?)),
            1 => Ok(OrderRef::ClOrdId(ClOrdId::from_ext_id(self.read_ext_id()?))),
            2 => Ok(OrderRef::VenueOrderId(VenueOrderId::from_ext_id(
                self.read_ext_id()?,
            ))),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid order_ref tag",
            }),
        }
    }

    #[cfg(feature = "client")]
    fn read_opt_reported_status(&mut self) -> Result<Option<ReportedStatus>, ReplayError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(ReportedStatus::new(self.read_u8()?))),
            _ => Err(ReplayError::InvalidReplayRecord {
                reason: "invalid opt reported_status tag",
            }),
        }
    }
}

/// Encodes a [`crate::venue::VenueInput`] into `out` (`<= 1024B`), returning byte length.
///
/// # Errors
/// Returns [`ReplayError::InvalidReplayRecord`] if the record would exceed `out.len()`.
#[cfg(feature = "venue")]
pub fn encode_venue_input(
    input: &crate::venue::VenueInput,
    out: &mut [u8; MAX_RECORD_BYTES],
) -> Result<usize, ReplayError> {
    use crate::venue::VenueInput;

    let mut w = Writer::new(out);
    w.write_u32(REPLAY_SCHEMA_VERSION)?;
    w.write_u8(PERSPECTIVE_VENUE)?;

    match *input {
        VenueInput::ClientNewOrder {
            cl_ord_id,
            report_exec_id,
            instrument_id,
            side,
            ord_type,
            tif,
            term_price_scale,
            term_qty_scale,
            qty,
            limit_px,
            stop_px,
            expire_at,
            exec_inst,
            display_qty,
            min_qty,
            price_spec,
            user_data,
            ts,
        } => {
            w.write_u8(0)?;
            w.write_ext_id(cl_ord_id.as_ext_id())?;
            w.write_ext_id(report_exec_id.as_ext_id())?;
            w.write_ext_id(instrument_id.as_ext_id())?;
            w.write_u8(side as u8)?;
            w.write_u8(ord_type as u8)?;
            w.write_u8(tif as u8)?;
            w.write_u8(term_price_scale)?;
            w.write_u8(term_qty_scale)?;
            w.write_qty(qty)?;
            w.write_opt_price(limit_px)?;
            w.write_opt_price(stop_px)?;
            w.write_opt_ts(expire_at)?;
            w.write_u32(exec_inst.bits())?;
            w.write_opt_qty(display_qty)?;
            w.write_opt_qty(min_qty)?;
            w.write_price_spec(price_spec)?;
            w.write_u64(user_data.get())?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::ClientCancelRequest {
            cl_ord_id,
            orig_cl_ord_id,
            report_exec_id,
            ts,
        } => {
            w.write_u8(1)?;
            w.write_ext_id(cl_ord_id.as_ext_id())?;
            w.write_ext_id(orig_cl_ord_id.as_ext_id())?;
            w.write_ext_id(report_exec_id.as_ext_id())?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::ClientReplaceRequest {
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
            ts,
        } => {
            w.write_u8(2)?;
            w.write_ext_id(cl_ord_id.as_ext_id())?;
            w.write_ext_id(orig_cl_ord_id.as_ext_id())?;
            w.write_ext_id(report_exec_id.as_ext_id())?;
            w.write_qty(new_qty)?;
            w.write_field_update_price(new_limit_px)?;
            w.write_field_update_price(new_stop_px)?;
            w.write_field_update_ts(new_expire_at)?;
            w.write_field_update_qty(new_display_qty)?;
            w.write_field_update_qty(new_min_qty)?;
            w.write_field_update_price_spec(new_price_spec)?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineAcceptNew {
            key,
            exec_id,
            venue_order_id,
            ts,
        } => {
            w.write_u8(3)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_ext_id(venue_order_id.as_ext_id())?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineRejectNew {
            key,
            exec_id,
            reason,
            venue_code,
            ts,
        } => {
            w.write_u8(4)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_u8(reason as u8)?;
            w.write_i32(venue_code)?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineAcceptCancel {
            key,
            exec_id,
            req_cl_ord_id,
            ts,
        } => {
            w.write_u8(5)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_opt_ext_id(req_cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineRejectCancel {
            key,
            req_cl_ord_id,
            reason,
            venue_code,
            ts,
        } => {
            w.write_u8(6)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(req_cl_ord_id.as_ext_id())?;
            w.write_u8(reason as u8)?;
            w.write_i32(venue_code)?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineAcceptReplace {
            key,
            exec_id,
            req_cl_ord_id,
            new_venue_order_id,
            ts,
        } => {
            w.write_u8(7)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_ext_id(req_cl_ord_id.as_ext_id())?;
            w.write_opt_ext_id(new_venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineRejectReplace {
            key,
            req_cl_ord_id,
            reason,
            venue_code,
            ts,
        } => {
            w.write_u8(8)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(req_cl_ord_id.as_ext_id())?;
            w.write_u8(reason as u8)?;
            w.write_i32(venue_code)?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineFill {
            key,
            exec_id,
            last_qty,
            last_px,
            ts,
        } => {
            w.write_u8(9)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_qty(last_qty.as_qty())?;
            w.write_price(last_px)?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineBust {
            key,
            exec_id,
            exec_ref_id,
            reopen,
            ts,
        } => {
            w.write_u8(10)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_ext_id(exec_ref_id.as_ext_id())?;
            w.write_bool(reopen)?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineCorrect {
            key,
            exec_id,
            exec_ref_id,
            new_qty,
            new_px,
            reopen,
            ts,
        } => {
            w.write_u8(11)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_ext_id(exec_ref_id.as_ext_id())?;
            w.write_qty(new_qty.as_qty())?;
            w.write_price(new_px)?;
            w.write_bool(reopen)?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineTriggerStop {
            key,
            exec_id,
            triggered_stop_px,
            activated_limit_px,
            ts,
        } => {
            w.write_u8(12)?;
            w.write_u64(key.to_raw())?;
            w.write_opt_ext_id(exec_id.as_ref().map(ExecId::as_ext_id))?;
            w.write_opt_price(triggered_stop_px)?;
            w.write_opt_price(activated_limit_px)?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineExpire {
            key,
            exec_id,
            expected_deadline_rev,
            ts,
        } => {
            w.write_u8(13)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_opt_u64(expected_deadline_rev.map(DeadlineRev::get))?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::VenueTimer {
            key,
            deadline_rev,
            now,
        } => {
            w.write_u8(14)?;
            w.write_u64(key.to_raw())?;
            w.write_u64(deadline_rev.get())?;
            w.write_u64(now.as_nanos())?;
        }
        VenueInput::VenueImportOrder { snapshot, ts } => {
            w.write_u8(15)?;
            w.write_ext_id(snapshot.instrument_id.as_ext_id())?;
            w.write_ext_id(snapshot.active_cl_ord_id.as_ext_id())?;
            w.write_opt_ext_id(
                snapshot
                    .active_venue_order_id
                    .as_ref()
                    .map(VenueOrderId::as_ext_id),
            )?;
            w.write_u8(snapshot.ack as u8)?;
            w.write_u8(snapshot.closure as u8)?;
            w.write_u8(snapshot.side as u8)?;
            w.write_u8(snapshot.ord_type as u8)?;
            w.write_u8(snapshot.tif as u8)?;
            w.write_bool(snapshot.is_triggered)?;
            w.write_u8(snapshot.term_price_scale)?;
            w.write_u8(snapshot.term_qty_scale)?;
            w.write_qty(snapshot.order_qty.as_qty())?;
            w.write_opt_price(snapshot.limit_px)?;
            w.write_opt_price(snapshot.stop_px)?;
            w.write_qty(snapshot.cum_executed)?;
            let (lo, hi) = snapshot.notional.to_lo_hi();
            w.write_u64(lo)?;
            w.write_i64(hi)?;
            w.write_opt_ts(snapshot.expire_at)?;
            w.write_u64(snapshot.deadline_rev.get())?;
            w.write_u32(snapshot.exec_inst.bits())?;
            w.write_opt_nz_qty(snapshot.display_qty)?;
            w.write_opt_nz_qty(snapshot.min_qty)?;
            w.write_price_spec(snapshot.price_spec)?;
            w.write_u64(snapshot.last_restate_rev)?;
            w.write_u64(snapshot.user_data.get())?;
            w.write_opt_ext_id(
                snapshot
                    .pending_cancel
                    .as_ref()
                    .map(|p| p.req_cl_ord_id.as_ext_id()),
            )?;
            match snapshot.pending_replace {
                Some(pr) => {
                    w.write_u8(1)?;
                    w.write_ext_id(pr.req_cl_ord_id.as_ext_id())?;
                    w.write_i64(pr.new_qty.get())?;
                    w.write_field_update_raw_price(pr.new_limit_px)?;
                    w.write_field_update_raw_price(pr.new_stop_px)?;
                    w.write_field_update_ts(pr.new_expire_at)?;
                    w.write_field_update_raw_qty(pr.new_display_qty)?;
                    w.write_field_update_raw_qty(pr.new_min_qty)?;
                    w.write_field_update_price_spec(pr.new_price_spec)?;
                }
                None => w.write_u8(0)?,
            }
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::VenuePurge {
            key,
            confirm_discard_history,
            ts,
        } => {
            w.write_u8(16)?;
            w.write_u64(key.to_raw())?;
            w.write_bool(confirm_discard_history)?;
            w.write_u64(ts.as_nanos())?;
        }
        VenueInput::EngineRestate {
            key,
            exec_id,
            reason,
            restate_rev,
            new_stop_px,
            ts,
        } => {
            w.write_u8(17)?;
            w.write_u64(key.to_raw())?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_u8(reason as u8)?;
            w.write_u64(restate_rev)?;
            w.write_price(new_stop_px)?;
            w.write_u64(ts.as_nanos())?;
        }
    }

    Ok(w.pos)
}

/// Decodes a canonical venue replay record into a [`crate::venue::VenueInput`].
///
/// # Errors
/// Returns [`ReplayError::InvalidReplayRecord`] on malformed, truncated, or wrong-version bytes.
#[cfg(feature = "venue")]
pub fn decode_venue_input(bytes: &[u8]) -> Result<crate::venue::VenueInput, ReplayError> {
    use crate::state::order::{PendingCancel, PendingReplace};
    use crate::types::fixed::{RawNotional, RawQty};
    use crate::venue::{VenueInput, VenueOrderSnapshot};

    let mut r = Reader::new(bytes);
    let version = r.read_u32()?;
    if version != REPLAY_SCHEMA_VERSION {
        return Err(ReplayError::UnsupportedSchemaVersion {
            found: version,
            expected: REPLAY_SCHEMA_VERSION,
        });
    }
    if r.read_u8()? != PERSPECTIVE_VENUE {
        return Err(ReplayError::InvalidReplayRecord {
            reason: "expected venue perspective record",
        });
    }

    let tag = r.read_u8()?;
    let input = match tag {
        0 => VenueInput::ClientNewOrder {
            cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            report_exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            instrument_id: InstrumentId::from_ext_id(r.read_ext_id()?),
            side: Side::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                reason: "invalid side",
            })?,
            ord_type: OrdType::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                reason: "invalid ord_type",
            })?,
            tif: TimeInForce::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                reason: "invalid tif",
            })?,
            term_price_scale: r.read_u8()?,
            term_qty_scale: r.read_u8()?,
            qty: r.read_qty()?,
            limit_px: r.read_opt_price()?,
            stop_px: r.read_opt_price()?,
            expire_at: r.read_opt_ts()?,
            exec_inst: ExecInstFlags::from_bits(r.read_u32()?),
            display_qty: r.read_opt_qty()?,
            min_qty: r.read_opt_qty()?,
            price_spec: r.read_price_spec()?,
            user_data: UserData(r.read_u64()?),
            ts: Timestamp(r.read_u64()?),
        },
        1 => VenueInput::ClientCancelRequest {
            cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            orig_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            report_exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            ts: Timestamp(r.read_u64()?),
        },
        2 => VenueInput::ClientReplaceRequest {
            cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            orig_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            report_exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            new_qty: r.read_qty()?,
            new_limit_px: r.read_field_update_price()?,
            new_stop_px: r.read_field_update_price()?,
            new_expire_at: r.read_field_update_ts()?,
            new_display_qty: r.read_field_update_qty()?,
            new_min_qty: r.read_field_update_qty()?,
            new_price_spec: r.read_field_update_price_spec()?,
            ts: Timestamp(r.read_u64()?),
        },
        3 => VenueInput::EngineAcceptNew {
            key: r.read_key()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            venue_order_id: VenueOrderId::from_ext_id(r.read_ext_id()?),
            ts: Timestamp(r.read_u64()?),
        },
        4 => VenueInput::EngineRejectNew {
            key: r.read_key()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            reason: OrdRejReason::from_u8(r.read_u8()?).ok_or(
                ReplayError::InvalidReplayRecord {
                    reason: "invalid ord_rej_reason",
                },
            )?,
            venue_code: r.read_i32()?,
            ts: Timestamp(r.read_u64()?),
        },
        5 => VenueInput::EngineAcceptCancel {
            key: r.read_key()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            req_cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            ts: Timestamp(r.read_u64()?),
        },
        6 => VenueInput::EngineRejectCancel {
            key: r.read_key()?,
            req_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            reason: CxlRejReason::from_u8(r.read_u8()?).ok_or(
                ReplayError::InvalidReplayRecord {
                    reason: "invalid cxl_rej_reason",
                },
            )?,
            venue_code: r.read_i32()?,
            ts: Timestamp(r.read_u64()?),
        },
        7 => VenueInput::EngineAcceptReplace {
            key: r.read_key()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            req_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            new_venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            ts: Timestamp(r.read_u64()?),
        },
        8 => VenueInput::EngineRejectReplace {
            key: r.read_key()?,
            req_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            reason: CxlRejReason::from_u8(r.read_u8()?).ok_or(
                ReplayError::InvalidReplayRecord {
                    reason: "invalid cxl_rej_reason",
                },
            )?,
            venue_code: r.read_i32()?,
            ts: Timestamp(r.read_u64()?),
        },
        9 => VenueInput::EngineFill {
            key: r.read_key()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            last_qty: r.read_nz_qty()?,
            last_px: r.read_price()?,
            ts: Timestamp(r.read_u64()?),
        },
        10 => VenueInput::EngineBust {
            key: r.read_key()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            exec_ref_id: ExecId::from_ext_id(r.read_ext_id()?),
            reopen: r.read_bool()?,
            ts: Timestamp(r.read_u64()?),
        },
        11 => VenueInput::EngineCorrect {
            key: r.read_key()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            exec_ref_id: ExecId::from_ext_id(r.read_ext_id()?),
            new_qty: r.read_nz_qty()?,
            new_px: r.read_price()?,
            reopen: r.read_bool()?,
            ts: Timestamp(r.read_u64()?),
        },
        12 => VenueInput::EngineTriggerStop {
            key: r.read_key()?,
            exec_id: r.read_opt_ext_id()?.map(ExecId::from_ext_id),
            triggered_stop_px: r.read_opt_price()?,
            activated_limit_px: r.read_opt_price()?,
            ts: Timestamp(r.read_u64()?),
        },
        13 => VenueInput::EngineExpire {
            key: r.read_key()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            expected_deadline_rev: r.read_opt_u64()?.map(DeadlineRev::new),
            ts: Timestamp(r.read_u64()?),
        },
        14 => VenueInput::VenueTimer {
            key: r.read_key()?,
            deadline_rev: DeadlineRev::new(r.read_u64()?),
            now: Timestamp(r.read_u64()?),
        },
        15 => {
            let instrument_id = InstrumentId::from_ext_id(r.read_ext_id()?);
            let active_cl_ord_id = ClOrdId::from_ext_id(r.read_ext_id()?);
            let active_venue_order_id = r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id);
            let ack = AckState::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                reason: "invalid ack",
            })?;
            let closure =
                ClosureState::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                    reason: "invalid closure",
                })?;
            let side = Side::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                reason: "invalid side",
            })?;
            let ord_type =
                OrdType::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                    reason: "invalid ord_type",
                })?;
            let tif =
                TimeInForce::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                    reason: "invalid tif",
                })?;
            let is_triggered = r.read_bool()?;
            let term_price_scale = r.read_u8()?;
            let term_qty_scale = r.read_u8()?;
            let order_qty = r.read_nz_qty()?;
            let limit_px = r.read_opt_price()?;
            let stop_px = r.read_opt_price()?;
            let cum_executed = r.read_qty()?;
            let lo = r.read_u64()?;
            let hi = r.read_i64()?;
            let notional = RawNotional::from_lo_hi(lo, hi);
            let expire_at = r.read_opt_ts()?;
            let deadline_rev = DeadlineRev::new(r.read_u64()?);
            let exec_inst = ExecInstFlags::from_bits(r.read_u32()?);
            let display_qty = r.read_opt_nz_qty()?;
            let min_qty = r.read_opt_nz_qty()?;
            let price_spec = r.read_price_spec()?;
            let last_restate_rev = r.read_u64()?;
            let user_data = UserData(r.read_u64()?);
            let pending_cancel = r.read_opt_ext_id()?.map(|id| PendingCancel {
                req_cl_ord_id: ClOrdId::from_ext_id(id),
            });
            let pending_replace = match r.read_u8()? {
                0 => None,
                1 => {
                    let req_cl_ord_id = ClOrdId::from_ext_id(r.read_ext_id()?);
                    let new_qty = RawQty(r.read_i64()?);
                    let new_limit_px = r.read_field_update_raw_price()?;
                    let new_stop_px = r.read_field_update_raw_price()?;
                    let new_expire_at = r.read_field_update_ts()?;
                    let new_display_qty = r.read_field_update_raw_qty()?;
                    let new_min_qty = r.read_field_update_raw_qty()?;
                    let new_price_spec = r.read_field_update_price_spec()?;
                    Some(PendingReplace {
                        req_cl_ord_id,
                        new_qty,
                        new_limit_px,
                        new_stop_px,
                        new_expire_at,
                        new_display_qty,
                        new_min_qty,
                        new_price_spec,
                    })
                }
                _ => {
                    return Err(ReplayError::InvalidReplayRecord {
                        reason: "invalid pending_replace tag",
                    });
                }
            };
            let ts = Timestamp(r.read_u64()?);
            VenueInput::VenueImportOrder {
                snapshot: VenueOrderSnapshot {
                    instrument_id,
                    active_cl_ord_id,
                    active_venue_order_id,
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
                    notional,
                    expire_at,
                    deadline_rev,
                    exec_inst,
                    display_qty,
                    min_qty,
                    price_spec,
                    last_restate_rev,
                    user_data,
                    pending_cancel,
                    pending_replace,
                },
                ts,
            }
        }
        16 => VenueInput::VenuePurge {
            key: r.read_key()?,
            confirm_discard_history: r.read_bool()?,
            ts: Timestamp(r.read_u64()?),
        },
        17 => VenueInput::EngineRestate {
            key: r.read_key()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            reason: ExecRestatementReason::from_u8(r.read_u8()?).ok_or(
                ReplayError::InvalidReplayRecord {
                    reason: "invalid restatement_reason",
                },
            )?,
            restate_rev: r.read_u64()?,
            new_stop_px: r.read_price()?,
            ts: Timestamp(r.read_u64()?),
        },
        _ => {
            return Err(ReplayError::InvalidReplayRecord {
                reason: "unknown venue input tag",
            });
        }
    };

    r.ensure_eof()?;
    Ok(input)
}

#[cfg(feature = "client")]
fn write_order_snapshot(
    w: &mut Writer<'_>,
    s: &crate::client::OrderSnapshot,
) -> Result<(), ReplayError> {
    w.write_u8(s.side as u8)?;
    w.write_u8(s.ord_type as u8)?;
    w.write_u8(s.tif as u8)?;
    w.write_u8(s.ack as u8)?;
    w.write_u8(s.closure as u8)?;
    w.write_opt_reported_status(s.reported_status)?;
    w.write_qty(s.order_qty.as_qty())?;
    w.write_opt_price(s.limit_px)?;
    w.write_opt_price(s.stop_px)?;
    w.write_opt_ts(s.expire_at)?;
    w.write_bool(s.is_triggered)?;
    w.write_u32(s.exec_inst.bits())?;
    w.write_opt_nz_qty(s.display_qty)?;
    w.write_opt_nz_qty(s.min_qty)?;
    w.write_price_spec(s.price_spec)?;
    w.write_qty(s.cum_qty)?;
    w.write_opt_qty(s.leaves_qty)?;
    w.write_opt_price(s.avg_px)?;
    w.write_opt_obs(s.obs_boundary)
}

#[cfg(feature = "client")]
fn read_order_snapshot(r: &mut Reader<'_>) -> Result<crate::client::OrderSnapshot, ReplayError> {
    Ok(crate::client::OrderSnapshot {
        side: Side::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
            reason: "invalid side",
        })?,
        ord_type: OrdType::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
            reason: "invalid ord_type",
        })?,
        tif: TimeInForce::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
            reason: "invalid tif",
        })?,
        ack: AckState::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
            reason: "invalid ack",
        })?,
        closure: ClosureState::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
            reason: "invalid closure",
        })?,
        reported_status: r.read_opt_reported_status()?,
        order_qty: r.read_nz_qty()?,
        limit_px: r.read_opt_price()?,
        stop_px: r.read_opt_price()?,
        expire_at: r.read_opt_ts()?,
        is_triggered: r.read_bool()?,
        exec_inst: ExecInstFlags::from_bits(r.read_u32()?),
        display_qty: r.read_opt_nz_qty()?,
        min_qty: r.read_opt_nz_qty()?,
        price_spec: r.read_price_spec()?,
        cum_qty: r.read_qty()?,
        leaves_qty: r.read_opt_qty()?,
        avg_px: r.read_opt_price()?,
        obs_boundary: r.read_opt_obs()?,
    })
}

/// Encodes a [`crate::client::ClientInput`] into `out` (`<= 1024B`), returning byte length.
///
/// # Errors
/// Returns [`ReplayError::InvalidReplayRecord`] if the record would exceed `out.len()`.
#[cfg(feature = "client")]
pub fn encode_client_input(
    input: &crate::client::ClientInput,
    out: &mut [u8; MAX_RECORD_BYTES],
) -> Result<usize, ReplayError> {
    use crate::client::ClientInput;

    let mut w = Writer::new(out);
    w.write_u32(REPLAY_SCHEMA_VERSION)?;
    w.write_u8(PERSPECTIVE_CLIENT)?;

    match *input {
        ClientInput::SendNew {
            cl_ord_id,
            instrument_id,
            side,
            ord_type,
            tif,
            term_price_scale,
            term_qty_scale,
            qty,
            limit_px,
            stop_px,
            expire_at,
            exec_inst,
            display_qty,
            min_qty,
            price_spec,
            user_data,
            ts,
        } => {
            w.write_u8(0)?;
            w.write_ext_id(cl_ord_id.as_ext_id())?;
            w.write_ext_id(instrument_id.as_ext_id())?;
            w.write_u8(side as u8)?;
            w.write_u8(ord_type as u8)?;
            w.write_u8(tif as u8)?;
            w.write_u8(term_price_scale)?;
            w.write_u8(term_qty_scale)?;
            w.write_qty(qty.as_qty())?;
            w.write_opt_price(limit_px)?;
            w.write_opt_price(stop_px)?;
            w.write_opt_ts(expire_at)?;
            w.write_u32(exec_inst.bits())?;
            w.write_opt_nz_qty(display_qty)?;
            w.write_opt_nz_qty(min_qty)?;
            w.write_price_spec(price_spec)?;
            w.write_u64(user_data.get())?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::SendCancel {
            req_cl_ord_id,
            target,
            ts,
        } => {
            w.write_u8(1)?;
            w.write_ext_id(req_cl_ord_id.as_ext_id())?;
            w.write_order_ref(target)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::SendReplace {
            req_cl_ord_id,
            target,
            new_qty,
            new_limit_px,
            new_stop_px,
            new_expire_at,
            new_display_qty,
            new_min_qty,
            new_price_spec,
            ts,
        } => {
            w.write_u8(2)?;
            w.write_ext_id(req_cl_ord_id.as_ext_id())?;
            w.write_order_ref(target)?;
            w.write_qty(new_qty.as_qty())?;
            w.write_field_update_price(new_limit_px)?;
            w.write_field_update_price(new_stop_px)?;
            w.write_field_update_ts(new_expire_at)?;
            w.write_field_update_nz_qty(new_display_qty)?;
            w.write_field_update_nz_qty(new_min_qty)?;
            w.write_field_update_price_spec(new_price_spec)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::SendFailed {
            req_cl_ord_id,
            reason,
            ts,
        } => {
            w.write_u8(3)?;
            w.write_ext_id(req_cl_ord_id.as_ext_id())?;
            w.write_u8(reason as u8)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::SendAmbiguous { req_cl_ord_id, ts } => {
            w.write_u8(4)?;
            w.write_ext_id(req_cl_ord_id.as_ext_id())?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OrderNotFound {
            target,
            req_cl_ord_id,
            after_completed_send,
            obs_boundary,
            ts,
        } => {
            w.write_u8(5)?;
            w.write_order_ref(target)?;
            w.write_ext_id(req_cl_ord_id.as_ext_id())?;
            w.write_bool(after_completed_send)?;
            w.write_opt_obs(obs_boundary)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnAckNew {
            target,
            cl_ord_id,
            venue_order_id,
            obs_boundary,
            ts,
        } => {
            w.write_u8(6)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnRejectNew {
            target,
            cl_ord_id,
            venue_order_id,
            obs_boundary,
            reason,
            venue_code,
            ts,
        } => {
            w.write_u8(7)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_u8(reason as u8)?;
            w.write_i32(venue_code)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnExecution {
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
            reported_status,
            alias_segment,
            freshness_proven,
            ts,
        } => {
            w.write_u8(8)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_qty(last_qty.as_qty())?;
            w.write_price(last_px)?;
            w.write_opt_qty(reported_cum)?;
            w.write_opt_qty(reported_leaves)?;
            w.write_opt_price(reported_avg_px)?;
            w.write_opt_reported_status(reported_status)?;
            w.write_opt_ext_id(alias_segment.as_ref())?;
            w.write_bool(freshness_proven)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnCanceled {
            target,
            cl_ord_id,
            venue_order_id,
            obs_boundary,
            reported_cum,
            reported_leaves,
            reported_avg_px,
            ts,
        } => {
            w.write_u8(9)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_opt_qty(reported_cum)?;
            w.write_opt_qty(reported_leaves)?;
            w.write_opt_price(reported_avg_px)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnReplaced {
            target,
            cl_ord_id,
            venue_order_id,
            obs_boundary,
            req_cl_ord_id,
            unsolicited,
            new_venue_order_id,
            new_qty,
            new_limit_px,
            new_stop_px,
            new_expire_at,
            new_display_qty,
            new_min_qty,
            new_price_spec,
            resets_cum_baseline,
            ts,
        } => {
            w.write_u8(10)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_opt_ext_id(req_cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_bool(unsolicited)?;
            w.write_opt_ext_id(new_venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_qty(new_qty.as_qty())?;
            w.write_field_update_price(new_limit_px)?;
            w.write_field_update_price(new_stop_px)?;
            w.write_field_update_ts(new_expire_at)?;
            w.write_field_update_nz_qty(new_display_qty)?;
            w.write_field_update_nz_qty(new_min_qty)?;
            w.write_field_update_price_spec(new_price_spec)?;
            w.write_bool(resets_cum_baseline)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnExpired {
            target,
            cl_ord_id,
            venue_order_id,
            obs_boundary,
            reported_cum,
            ts,
        } => {
            w.write_u8(11)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_opt_qty(reported_cum)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnCancelReject {
            target,
            cl_ord_id,
            venue_order_id,
            obs_boundary,
            req_cl_ord_id,
            response_to,
            reason,
            reported_status,
            venue_code,
            ts,
        } => {
            w.write_u8(12)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_ext_id(req_cl_ord_id.as_ext_id())?;
            w.write_u8(response_to as u8)?;
            w.write_u8(reason as u8)?;
            w.write_opt_reported_status(reported_status)?;
            w.write_i32(venue_code)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnRestated {
            target,
            cl_ord_id,
            venue_order_id,
            obs_boundary,
            restatement_reason,
            triggered,
            new_qty,
            new_limit_px,
            new_stop_px,
            new_display_qty,
            new_min_qty,
            new_price_spec,
            reported_status,
            ts,
        } => {
            w.write_u8(13)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_u8(restatement_reason as u8)?;
            w.write_bool(triggered)?;
            w.write_opt_qty(new_qty.map(NonZeroQty::as_qty))?;
            w.write_opt_price(new_limit_px)?;
            w.write_opt_price(new_stop_px)?;
            w.write_field_update_nz_qty(new_display_qty)?;
            w.write_field_update_nz_qty(new_min_qty)?;
            w.write_field_update_price_spec(new_price_spec)?;
            w.write_opt_reported_status(reported_status)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnTradeCancel {
            target,
            cl_ord_id,
            venue_order_id,
            obs_boundary,
            exec_id,
            exec_ref_id,
            rev_num,
            reported_cum,
            reported_leaves,
            reported_status,
            freshness_proven,
            predecessor_proven,
            ts,
        } => {
            w.write_u8(14)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_ext_id(exec_ref_id.as_ext_id())?;
            w.write_opt_u64(rev_num)?;
            w.write_opt_qty(reported_cum)?;
            w.write_opt_qty(reported_leaves)?;
            w.write_opt_reported_status(reported_status)?;
            w.write_bool(freshness_proven)?;
            w.write_bool(predecessor_proven)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnTradeCorrect {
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
            reported_status,
            freshness_proven,
            predecessor_proven,
            ts,
        } => {
            w.write_u8(15)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_opt_obs(obs_boundary)?;
            w.write_ext_id(exec_id.as_ext_id())?;
            w.write_ext_id(exec_ref_id.as_ext_id())?;
            w.write_opt_u64(rev_num)?;
            w.write_qty(new_qty.as_qty())?;
            w.write_price(new_px)?;
            w.write_opt_qty(reported_cum)?;
            w.write_opt_qty(reported_leaves)?;
            w.write_opt_reported_status(reported_status)?;
            w.write_bool(freshness_proven)?;
            w.write_bool(predecessor_proven)?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::OnOrderSnapshot {
            target,
            cl_ord_id,
            venue_order_id,
            snapshot,
            authoritative,
            cutover_proven,
            resolved_cancel_req_id,
            resolved_replace_req_id,
            ts,
        } => {
            w.write_u8(16)?;
            w.write_order_ref(target)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            write_order_snapshot(&mut w, &snapshot)?;
            w.write_bool(authoritative)?;
            w.write_bool(cutover_proven)?;
            w.write_opt_ext_id(resolved_cancel_req_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(resolved_replace_req_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::AdoptOrder {
            cl_ord_id,
            venue_order_id,
            instrument_id,
            snapshot,
            user_data,
            ts,
        } => {
            w.write_u8(17)?;
            w.write_opt_ext_id(cl_ord_id.as_ref().map(ClOrdId::as_ext_id))?;
            w.write_opt_ext_id(venue_order_id.as_ref().map(VenueOrderId::as_ext_id))?;
            w.write_ext_id(instrument_id.as_ext_id())?;
            write_order_snapshot(&mut w, &snapshot)?;
            w.write_u64(user_data.get())?;
            w.write_u64(ts.as_nanos())?;
        }
        ClientInput::ClientTimer {
            key,
            deadline_rev,
            now,
        } => {
            w.write_u8(18)?;
            w.write_u64(key.to_raw())?;
            w.write_u64(deadline_rev.get())?;
            w.write_u64(now.as_nanos())?;
        }
        ClientInput::ClientPurge {
            key,
            confirm_discard_history,
            ts,
        } => {
            w.write_u8(19)?;
            w.write_u64(key.to_raw())?;
            w.write_bool(confirm_discard_history)?;
            w.write_u64(ts.as_nanos())?;
        }
    }

    Ok(w.pos)
}

/// Decodes a canonical client replay record into a [`crate::client::ClientInput`].
///
/// # Errors
/// Returns [`ReplayError::InvalidReplayRecord`] on malformed, truncated, or wrong-version bytes.
#[cfg(feature = "client")]
pub fn decode_client_input(bytes: &[u8]) -> Result<crate::client::ClientInput, ReplayError> {
    use crate::client::ClientInput;

    let mut r = Reader::new(bytes);
    let version = r.read_u32()?;
    if version != REPLAY_SCHEMA_VERSION {
        return Err(ReplayError::UnsupportedSchemaVersion {
            found: version,
            expected: REPLAY_SCHEMA_VERSION,
        });
    }
    if r.read_u8()? != PERSPECTIVE_CLIENT {
        return Err(ReplayError::InvalidReplayRecord {
            reason: "expected client perspective record",
        });
    }

    let tag = r.read_u8()?;
    let input = match tag {
        0 => ClientInput::SendNew {
            cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            instrument_id: InstrumentId::from_ext_id(r.read_ext_id()?),
            side: Side::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                reason: "invalid side",
            })?,
            ord_type: OrdType::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                reason: "invalid ord_type",
            })?,
            tif: TimeInForce::from_u8(r.read_u8()?).ok_or(ReplayError::InvalidReplayRecord {
                reason: "invalid tif",
            })?,
            term_price_scale: r.read_u8()?,
            term_qty_scale: r.read_u8()?,
            qty: r.read_nz_qty()?,
            limit_px: r.read_opt_price()?,
            stop_px: r.read_opt_price()?,
            expire_at: r.read_opt_ts()?,
            exec_inst: ExecInstFlags::from_bits(r.read_u32()?),
            display_qty: r.read_opt_nz_qty()?,
            min_qty: r.read_opt_nz_qty()?,
            price_spec: r.read_price_spec()?,
            user_data: UserData(r.read_u64()?),
            ts: Timestamp(r.read_u64()?),
        },
        1 => ClientInput::SendCancel {
            req_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            target: r.read_order_ref()?,
            ts: Timestamp(r.read_u64()?),
        },
        2 => ClientInput::SendReplace {
            req_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            target: r.read_order_ref()?,
            new_qty: r.read_nz_qty()?,
            new_limit_px: r.read_field_update_price()?,
            new_stop_px: r.read_field_update_price()?,
            new_expire_at: r.read_field_update_ts()?,
            new_display_qty: r.read_field_update_nz_qty()?,
            new_min_qty: r.read_field_update_nz_qty()?,
            new_price_spec: r.read_field_update_price_spec()?,
            ts: Timestamp(r.read_u64()?),
        },
        3 => ClientInput::SendFailed {
            req_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            reason: LocalRejectReason::from_u8(r.read_u8()?).ok_or(
                ReplayError::InvalidReplayRecord {
                    reason: "invalid local_reject_reason",
                },
            )?,
            ts: Timestamp(r.read_u64()?),
        },
        4 => ClientInput::SendAmbiguous {
            req_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            ts: Timestamp(r.read_u64()?),
        },
        5 => ClientInput::OrderNotFound {
            target: r.read_order_ref()?,
            req_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            after_completed_send: r.read_bool()?,
            obs_boundary: r.read_opt_obs()?,
            ts: Timestamp(r.read_u64()?),
        },
        6 => ClientInput::OnAckNew {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            ts: Timestamp(r.read_u64()?),
        },
        7 => ClientInput::OnRejectNew {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            reason: OrdRejReason::from_u8(r.read_u8()?).ok_or(
                ReplayError::InvalidReplayRecord {
                    reason: "invalid ord_rej_reason",
                },
            )?,
            venue_code: r.read_i32()?,
            ts: Timestamp(r.read_u64()?),
        },
        8 => ClientInput::OnExecution {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            last_qty: r.read_nz_qty()?,
            last_px: r.read_price()?,
            reported_cum: r.read_opt_qty()?,
            reported_leaves: r.read_opt_qty()?,
            reported_avg_px: r.read_opt_price()?,
            reported_status: r.read_opt_reported_status()?,
            alias_segment: r.read_opt_ext_id()?,
            freshness_proven: r.read_bool()?,
            ts: Timestamp(r.read_u64()?),
        },
        9 => ClientInput::OnCanceled {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            reported_cum: r.read_opt_qty()?,
            reported_leaves: r.read_opt_qty()?,
            reported_avg_px: r.read_opt_price()?,
            ts: Timestamp(r.read_u64()?),
        },
        10 => ClientInput::OnReplaced {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            req_cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            unsolicited: r.read_bool()?,
            new_venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            new_qty: r.read_nz_qty()?,
            new_limit_px: r.read_field_update_price()?,
            new_stop_px: r.read_field_update_price()?,
            new_expire_at: r.read_field_update_ts()?,
            new_display_qty: r.read_field_update_nz_qty()?,
            new_min_qty: r.read_field_update_nz_qty()?,
            new_price_spec: r.read_field_update_price_spec()?,
            resets_cum_baseline: r.read_bool()?,
            ts: Timestamp(r.read_u64()?),
        },
        11 => ClientInput::OnExpired {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            reported_cum: r.read_opt_qty()?,
            ts: Timestamp(r.read_u64()?),
        },
        12 => ClientInput::OnCancelReject {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            req_cl_ord_id: ClOrdId::from_ext_id(r.read_ext_id()?),
            response_to: CxlRejResponseTo::from_u8(r.read_u8()?).ok_or(
                ReplayError::InvalidReplayRecord {
                    reason: "invalid response_to",
                },
            )?,
            reason: CxlRejReason::from_u8(r.read_u8()?).ok_or(
                ReplayError::InvalidReplayRecord {
                    reason: "invalid cxl_rej_reason",
                },
            )?,
            reported_status: r.read_opt_reported_status()?,
            venue_code: r.read_i32()?,
            ts: Timestamp(r.read_u64()?),
        },
        13 => ClientInput::OnRestated {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            restatement_reason: ExecRestatementReason::from_u8(r.read_u8()?).ok_or(
                ReplayError::InvalidReplayRecord {
                    reason: "invalid restatement_reason",
                },
            )?,
            triggered: r.read_bool()?,
            new_qty: r.read_opt_nz_qty()?,
            new_limit_px: r.read_opt_price()?,
            new_stop_px: r.read_opt_price()?,
            new_display_qty: r.read_field_update_nz_qty()?,
            new_min_qty: r.read_field_update_nz_qty()?,
            new_price_spec: r.read_field_update_price_spec()?,
            reported_status: r.read_opt_reported_status()?,
            ts: Timestamp(r.read_u64()?),
        },
        14 => ClientInput::OnTradeCancel {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            exec_ref_id: ExecId::from_ext_id(r.read_ext_id()?),
            rev_num: r.read_opt_u64()?,
            reported_cum: r.read_opt_qty()?,
            reported_leaves: r.read_opt_qty()?,
            reported_status: r.read_opt_reported_status()?,
            freshness_proven: r.read_bool()?,
            predecessor_proven: r.read_bool()?,
            ts: Timestamp(r.read_u64()?),
        },
        15 => ClientInput::OnTradeCorrect {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            obs_boundary: r.read_opt_obs()?,
            exec_id: ExecId::from_ext_id(r.read_ext_id()?),
            exec_ref_id: ExecId::from_ext_id(r.read_ext_id()?),
            rev_num: r.read_opt_u64()?,
            new_qty: r.read_nz_qty()?,
            new_px: r.read_price()?,
            reported_cum: r.read_opt_qty()?,
            reported_leaves: r.read_opt_qty()?,
            reported_status: r.read_opt_reported_status()?,
            freshness_proven: r.read_bool()?,
            predecessor_proven: r.read_bool()?,
            ts: Timestamp(r.read_u64()?),
        },
        16 => ClientInput::OnOrderSnapshot {
            target: r.read_order_ref()?,
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            snapshot: read_order_snapshot(&mut r)?,
            authoritative: r.read_bool()?,
            cutover_proven: r.read_bool()?,
            resolved_cancel_req_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            resolved_replace_req_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            ts: Timestamp(r.read_u64()?),
        },
        17 => ClientInput::AdoptOrder {
            cl_ord_id: r.read_opt_ext_id()?.map(ClOrdId::from_ext_id),
            venue_order_id: r.read_opt_ext_id()?.map(VenueOrderId::from_ext_id),
            instrument_id: InstrumentId::from_ext_id(r.read_ext_id()?),
            snapshot: read_order_snapshot(&mut r)?,
            user_data: UserData(r.read_u64()?),
            ts: Timestamp(r.read_u64()?),
        },
        18 => ClientInput::ClientTimer {
            key: r.read_key()?,
            deadline_rev: DeadlineRev::new(r.read_u64()?),
            now: Timestamp(r.read_u64()?),
        },
        19 => ClientInput::ClientPurge {
            key: r.read_key()?,
            confirm_discard_history: r.read_bool()?,
            ts: Timestamp(r.read_u64()?),
        },
        _ => {
            return Err(ReplayError::InvalidReplayRecord {
                reason: "unknown client input tag",
            });
        }
    };

    r.ensure_eof()?;
    Ok(input)
}
