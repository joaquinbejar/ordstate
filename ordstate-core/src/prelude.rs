//! Minimal prelude for `ordstate-core`.

#[cfg(feature = "client")]
pub use crate::client::{ClientInput, ClientOutput, ClientRegistry, OrderSnapshot};
pub use crate::error::{
    IdError, MathError, OrdstateError, ReplayError, StorageError, TransitionError, ValidationError,
};
pub use crate::state::order::{OrderView, project_ord_status};
pub use crate::types::config::RegistryConfig;
pub use crate::types::enums::{
    AckState, ClosureSource, ClosureState, CxlRejReason, CxlRejResponseTo, ExecRestatementReason,
    ExecType, LocalRejectReason, OrdRejReason, OrdStatus, OrdType, QueryReason, ReconcileReason,
    ReportedStatus, Side, TimeInForce,
};
pub use crate::types::fixed::{MAX_SCALE, NonZeroQty, Price, Qty, RawNotional};
pub use crate::types::ids::{
    ClOrdId, ExecId, ExtId, InstrumentId, MAX_EXT_ID_LEN, ObsBoundary, OrderKey, OrderRef, SeqNum,
    UserData, VenueOrderId,
};
pub use crate::types::modifiers::{
    EventTerms, ExecInstFlags, FieldUpdate, MAX_TRAIL_BPS, PegRefPrice, PegSpec, PriceSpec,
    ReplaceTerms, TrailOffset, TrailSpec,
};
pub use crate::types::outcomes::{ApplyResult, IgnoreReason, Outcome, UncertainReason};
pub use crate::types::output_buf::{MAX_ARENA_BYTES_PER_CALL, MAX_OUTPUTS_PER_CALL};
pub use crate::types::time::{DeadlineRev, Timestamp};
#[cfg(feature = "venue")]
pub use crate::venue::{RequestKind, VenueInput, VenueOrderSnapshot, VenueOutput, VenueRegistry};
