//! Deterministic simulated tape recorder and replay verifier for `VenueRegistry`
//! and `ClientRegistry`.

use ordstate_core::prelude::*;

/// Non-`#[must_use]` summary of a verified tape step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepInfo {
    /// Resolved internal [`OrderKey`], if any.
    pub key: Option<OrderKey>,
    /// Verified semantic [`Outcome`].
    pub outcome: Outcome,
}

/// Recorded binary tape entry with a human-readable label.
#[derive(Debug, Clone)]
pub struct TapeEntry {
    /// Human-readable step label for diagnostics.
    pub label: String,
    /// Canonical binary input record emitted by `last_input_record()`.
    pub record: Vec<u8>,
    /// Outcome observed during the live run.
    pub outcome: Outcome,
}

/// Helper wrapper around [`VenueRegistry`] that records every applied input into
/// a replayable binary tape and asserts invariants on every step.
pub struct VenueTape {
    /// Underlying venue registry.
    pub reg: VenueRegistry,
    config: RegistryConfig,
    /// Recorded binary tape entries.
    pub entries: Vec<TapeEntry>,
    out_buf: [Option<VenueOutput>; MAX_OUTPUTS_PER_CALL],
}

impl VenueTape {
    /// Creates a new [`VenueTape`] with the given configuration.
    pub fn new(config: RegistryConfig) -> Self {
        let reg = VenueRegistry::try_new(config).expect("valid venue config");
        Self {
            reg,
            config,
            entries: Vec::new(),
            out_buf: [None; MAX_OUTPUTS_PER_CALL],
        }
    }

    /// Applies an input, records its canonical binary record, returns `(ApplyResult, Vec<VenueOutput>)`.
    pub fn step(
        &mut self,
        label: &str,
        input: VenueInput,
    ) -> Result<(ApplyResult, Vec<VenueOutput>), OrdstateError> {
        let res = self.reg.apply(input, &mut self.out_buf)?;
        let outputs: Vec<VenueOutput> = self.out_buf[..res.outputs_written]
            .iter()
            .filter_map(|o| *o)
            .collect();
        let rec = self.reg.last_record().to_vec();
        self.reg
            .check_invariants()
            .unwrap_or_else(|e| panic!("invariant violated after step '{label}': {e}"));
        assert!(
            !rec.is_empty(),
            "venue tape step '{label}' produced empty replay record"
        );
        self.entries.push(TapeEntry {
            label: label.to_owned(),
            record: rec,
            outcome: res.outcome,
        });
        Ok((res, outputs))
    }

    /// Expects `apply` to succeed and return the given `Outcome`.
    pub fn expect_ok(
        &mut self,
        label: &str,
        input: VenueInput,
        expected_outcome: Outcome,
    ) -> (StepInfo, Vec<VenueOutput>) {
        let (res, outputs) = self
            .step(label, input)
            .unwrap_or_else(|e| panic!("venue step '{label}' unexpectedly failed: {e}"));
        assert_eq!(
            res.outcome, expected_outcome,
            "venue step '{label}' outcome mismatch"
        );
        (
            StepInfo {
                key: res.key,
                outcome: res.outcome,
            },
            outputs,
        )
    }

    /// Expects `apply` to return an error (not recorded on the replay tape, since rejected errors do not mutate state).
    pub fn expect_err(&mut self, label: &str, input: VenueInput) -> OrdstateError {
        match self.reg.apply(input, &mut self.out_buf) {
            Ok(res) => panic!(
                "venue step '{label}' expected Err, got Ok({:?})",
                res.outcome
            ),
            Err(e) => e,
        }
    }

    /// Replays the entire recorded binary tape into a brand-new [`VenueRegistry`]
    /// and verifies identical outcomes and identical final [`OrderView`]s for all `keys`.
    pub fn verify_replay(&self, live_keys: &[OrderKey]) {
        let mut replayed = VenueRegistry::try_new(self.config).expect("fresh venue registry");
        assert_eq!(
            self.reg.config_digest(),
            replayed.config_digest(),
            "venue config_digest mismatch"
        );
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        for (idx, entry) in self.entries.iter().enumerate() {
            let res = replayed
                .replay_record(&entry.record, &mut buf)
                .unwrap_or_else(|e| {
                    panic!(
                        "venue replay failed at step #{idx} ('{}'): {e}",
                        entry.label
                    )
                });
            assert_eq!(
                res.outcome, entry.outcome,
                "venue replay outcome mismatch at step #{idx} ('{}')",
                entry.label
            );
        }
        assert_eq!(
            self.reg.iter_orders().count(),
            replayed.iter_orders().count(),
            "venue replay active_order_count mismatch"
        );
        replayed
            .check_invariants()
            .expect("replayed venue invariants violated");
        for &key in live_keys {
            assert_eq!(
                self.reg.get_order(key),
                replayed.get_order(key),
                "venue replay OrderView mismatch for key {key:?}"
            );
        }
    }
}

/// Helper wrapper around [`ClientRegistry`] that records every applied input into
/// a replayable binary tape and asserts invariants on every step.
pub struct ClientTape {
    /// Underlying client registry.
    pub reg: ClientRegistry,
    config: RegistryConfig,
    /// Recorded binary tape entries.
    pub entries: Vec<TapeEntry>,
    out_buf: [Option<ClientOutput>; MAX_OUTPUTS_PER_CALL],
}

impl ClientTape {
    /// Creates a new [`ClientTape`] with the given configuration.
    pub fn new(config: RegistryConfig) -> Self {
        let reg = ClientRegistry::try_new(config).expect("valid client config");
        Self {
            reg,
            config,
            entries: Vec::new(),
            out_buf: [None; MAX_OUTPUTS_PER_CALL],
        }
    }

    /// Applies an input, records its canonical binary record, returns `(ApplyResult, Vec<ClientOutput>)`.
    pub fn step(
        &mut self,
        label: &str,
        input: ClientInput,
    ) -> Result<(ApplyResult, Vec<ClientOutput>), OrdstateError> {
        let res = self.reg.apply(input, &mut self.out_buf)?;
        let outputs: Vec<ClientOutput> = self.out_buf[..res.outputs_written]
            .iter()
            .filter_map(|o| *o)
            .collect();
        let rec = self.reg.last_record().to_vec();
        self.reg
            .check_invariants()
            .unwrap_or_else(|e| panic!("invariant violated after step '{label}': {e}"));
        assert!(
            !rec.is_empty(),
            "client tape step '{label}' produced empty replay record"
        );
        self.entries.push(TapeEntry {
            label: label.to_owned(),
            record: rec,
            outcome: res.outcome,
        });
        Ok((res, outputs))
    }

    /// Expects `apply` to succeed and return the given `Outcome`.
    pub fn expect_ok(
        &mut self,
        label: &str,
        input: ClientInput,
        expected_outcome: Outcome,
    ) -> (StepInfo, Vec<ClientOutput>) {
        let (res, outputs) = self
            .step(label, input)
            .unwrap_or_else(|e| panic!("client step '{label}' unexpectedly failed: {e}"));
        assert_eq!(
            res.outcome, expected_outcome,
            "client step '{label}' outcome mismatch"
        );
        (
            StepInfo {
                key: res.key,
                outcome: res.outcome,
            },
            outputs,
        )
    }

    /// Expects `apply` to return an error.
    pub fn expect_err(&mut self, label: &str, input: ClientInput) -> OrdstateError {
        match self.reg.apply(input, &mut self.out_buf) {
            Ok(res) => panic!(
                "client step '{label}' expected Err, got Ok({:?})",
                res.outcome
            ),
            Err(e) => e,
        }
    }

    /// Replays the entire recorded binary tape into a brand-new [`ClientRegistry`]
    /// and verifies identical outcomes and identical final [`OrderView`]s for all `keys`.
    pub fn verify_replay(&self, live_keys: &[OrderKey]) {
        let mut replayed = ClientRegistry::try_new(self.config).expect("fresh client registry");
        assert_eq!(
            self.reg.config_digest(),
            replayed.config_digest(),
            "client config_digest mismatch"
        );
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        for (idx, entry) in self.entries.iter().enumerate() {
            let res = replayed
                .replay_record(&entry.record, &mut buf)
                .unwrap_or_else(|e| {
                    panic!(
                        "client replay failed at step #{idx} ('{}'): {e}",
                        entry.label
                    )
                });
            assert_eq!(
                res.outcome, entry.outcome,
                "client replay outcome mismatch at step #{idx} ('{}')",
                entry.label
            );
        }
        assert_eq!(
            self.reg.iter_orders().count(),
            replayed.iter_orders().count(),
            "client replay active_order_count mismatch"
        );
        replayed
            .check_invariants()
            .expect("replayed client invariants violated");
        for &key in live_keys {
            assert_eq!(
                self.reg.get_order(key),
                replayed.get_order(key),
                "client replay OrderView mismatch for key {key:?}"
            );
        }
    }
}

/// Convenience constructors for IDs and fixed-point numbers in examples.
pub fn cl_id(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("valid ClOrdId")
}

/// Convenience constructor for [`VenueOrderId`].
pub fn venue_id(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("valid VenueOrderId")
}

/// Convenience constructor for [`ExecId`].
pub fn exec_id(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("valid ExecId")
}

/// Convenience constructor for [`InstrumentId`].
pub fn inst_id(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("valid InstrumentId")
}

/// Convenience constructor for [`Qty`].
pub fn qty(m: i64, scale: u8) -> Qty {
    Qty::try_new(m, scale).expect("valid Qty")
}

/// Convenience constructor for [`NonZeroQty`].
pub fn nz_qty(m: i64, scale: u8) -> NonZeroQty {
    NonZeroQty::try_new(m, scale).expect("valid NonZeroQty")
}

/// Convenience constructor for [`Price`].
pub fn px(m: i64, scale: u8) -> Price {
    Price::try_new(m, scale).expect("valid Price")
}

/// Convenience constructor for [`ObsBoundary`].
pub fn obs(epoch: u64, seq: u64) -> ObsBoundary {
    ObsBoundary::try_new(epoch, seq).expect("valid ObsBoundary")
}
