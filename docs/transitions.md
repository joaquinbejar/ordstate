# `ordstate` State Transition Tables

This file is generated directly by `ordstate-core/tests/transition_tables.rs` and checked for zero diff in CI (`make transitions-check`).
Every cell executes the real `VenueRegistry::apply` or `ClientRegistry::apply`, verifies `check_invariants()`, verifies `OrdStatus` projection totality, and verifies the bounded output budget (`<= 8` outputs, `<= 1024` arena bytes).

## Venue Transitions (17 states x 18 inputs = 306 transitions)

| Pre-State | Input | Result | Post-State | Outputs |
|---|---|---|---|---|
| `Unack/Open/Unfilled/NoPend` | `ClientNewOrder` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | OrderStaged |
| `Unack/Open/Unfilled/NoPend` | `ClientCancelRequest` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | RequestStaged |
| `Unack/Open/Unfilled/NoPend` | `ClientReplaceRequest` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | EmitCancelReject |
| `Unack/Open/Unfilled/NoPend` | `EngineAcceptNew` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | EmitExecReport, ScheduleTimer |
| `Unack/Open/Unfilled/NoPend` | `EngineRejectNew` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | EmitExecReport |
| `Unack/Open/Unfilled/NoPend` | `EngineAcceptCancel` | `Applied` | `Unack/Canceled/Unfilled/NoPend` (`Canceled`) | EmitExecReport |
| `Unack/Open/Unfilled/NoPend` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Unack/Open/Unfilled/NoPend` | `EngineAcceptReplace` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Open/Unfilled/NoPend` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Unack/Open/Unfilled/NoPend` | `EngineFill` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Open/Unfilled/NoPend` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Unack/Open/Unfilled/NoPend` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Unack/Open/Unfilled/NoPend` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Open/Unfilled/NoPend` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Open/Unfilled/NoPend` | `EngineExpire` | `Applied` | `Unack/Expired/Unfilled/NoPend` (`Expired`) | EmitExecReport |
| `Unack/Open/Unfilled/NoPend` | `VenueTimer` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | ExpiryDue |
| `Unack/Open/Unfilled/NoPend` | `VenueImportOrder` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | OrderImported |
| `Unack/Open/Unfilled/NoPend` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `ClientNewOrder` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | OrderStaged |
| `Unack/Open/Unfilled/PendCxl` | `ClientCancelRequest` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | EmitCancelReject |
| `Unack/Open/Unfilled/PendCxl` | `ClientReplaceRequest` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | EmitCancelReject |
| `Unack/Open/Unfilled/PendCxl` | `EngineAcceptNew` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | EmitExecReport, ScheduleTimer |
| `Unack/Open/Unfilled/PendCxl` | `EngineRejectNew` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | EmitCancelReject, EmitExecReport |
| `Unack/Open/Unfilled/PendCxl` | `EngineAcceptCancel` | `Applied` | `Unack/Canceled/Unfilled/NoPend` (`Canceled`) | EmitExecReport |
| `Unack/Open/Unfilled/PendCxl` | `EngineRejectCancel` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | EmitCancelReject |
| `Unack/Open/Unfilled/PendCxl` | `EngineAcceptReplace` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `EngineFill` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `EngineExpire` | `Applied` | `Unack/Expired/Unfilled/NoPend` (`Expired`) | EmitCancelReject, EmitExecReport |
| `Unack/Open/Unfilled/PendCxl` | `VenueTimer` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | ExpiryDue |
| `Unack/Open/Unfilled/PendCxl` | `VenueImportOrder` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | OrderImported |
| `Unack/Open/Unfilled/PendCxl` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `ClientNewOrder` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | OrderStaged |
| `Unack/Rejected/Unfilled/NoPend` | `ClientCancelRequest` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | EmitCancelReject |
| `Unack/Rejected/Unfilled/NoPend` | `ClientReplaceRequest` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | EmitCancelReject |
| `Unack/Rejected/Unfilled/NoPend` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineAcceptCancel` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineAcceptReplace` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineFill` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `EngineExpire` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `VenueTimer` | `Ignored(AlreadyTerminal)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected/Unfilled/NoPend` | `VenueImportOrder` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | OrderImported |
| `Unack/Rejected/Unfilled/NoPend` | `VenuePurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Open/Unfilled/NoPend` | `ClientNewOrder` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | OrderStaged |
| `Ack/Open/Unfilled/NoPend` | `ClientCancelRequest` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | RequestStaged |
| `Ack/Open/Unfilled/NoPend` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | RequestStaged |
| `Ack/Open/Unfilled/NoPend` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/NoPend` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/NoPend` | `EngineAcceptCancel` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/NoPend` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Unfilled/NoPend` | `EngineAcceptReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Unfilled/NoPend` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Unfilled/NoPend` | `EngineFill` | `Err(Transition::StopNotTriggered)` | - | - |
| `Ack/Open/Unfilled/NoPend` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/NoPend` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/NoPend` | `EngineTriggerStop` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | StopTriggered |
| `Ack/Open/Unfilled/NoPend` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/NoPend` | `EngineExpire` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/NoPend` | `VenueTimer` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | ExpiryDue |
| `Ack/Open/Unfilled/NoPend` | `VenueImportOrder` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | OrderImported |
| `Ack/Open/Unfilled/NoPend` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `ClientNewOrder` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | OrderStaged |
| `Ack/Open/Unfilled/PendCxl` | `ClientCancelRequest` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Unfilled/PendCxl` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Unfilled/PendCxl` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `EngineAcceptCancel` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/PendCxl` | `EngineRejectCancel` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | EmitCancelReject |
| `Ack/Open/Unfilled/PendCxl` | `EngineAcceptReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `EngineFill` | `Err(Transition::StopNotTriggered)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `EngineTriggerStop` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | StopTriggered |
| `Ack/Open/Unfilled/PendCxl` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `EngineExpire` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/PendCxl` | `VenueTimer` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | ExpiryDue |
| `Ack/Open/Unfilled/PendCxl` | `VenueImportOrder` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | OrderImported |
| `Ack/Open/Unfilled/PendCxl` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `ClientNewOrder` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | OrderStaged |
| `Ack/Open/Unfilled/PendRpl` | `ClientCancelRequest` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | RequestStaged |
| `Ack/Open/Unfilled/PendRpl` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | EmitCancelReject |
| `Ack/Open/Unfilled/PendRpl` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `EngineAcceptCancel` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/PendRpl` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `EngineAcceptReplace` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | CancelTimer, ScheduleTimer, EmitExecReport |
| `Ack/Open/Unfilled/PendRpl` | `EngineRejectReplace` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | EmitCancelReject |
| `Ack/Open/Unfilled/PendRpl` | `EngineFill` | `Err(Transition::StopNotTriggered)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `EngineTriggerStop` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | StopTriggered |
| `Ack/Open/Unfilled/PendRpl` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `EngineExpire` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/PendRpl` | `VenueTimer` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | ExpiryDue |
| `Ack/Open/Unfilled/PendRpl` | `VenueImportOrder` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | OrderImported |
| `Ack/Open/Unfilled/PendRpl` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `ClientNewOrder` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | OrderStaged |
| `Ack/Open/Unfilled/PendBoth` | `ClientCancelRequest` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Unfilled/PendBoth` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Unfilled/PendBoth` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `EngineAcceptCancel` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/PendBoth` | `EngineRejectCancel` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | EmitCancelReject |
| `Ack/Open/Unfilled/PendBoth` | `EngineAcceptReplace` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | CancelTimer, ScheduleTimer, EmitExecReport |
| `Ack/Open/Unfilled/PendBoth` | `EngineRejectReplace` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Unfilled/PendBoth` | `EngineFill` | `Err(Transition::StopNotTriggered)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `EngineTriggerStop` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | StopTriggered |
| `Ack/Open/Unfilled/PendBoth` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `EngineExpire` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | EmitCancelReject, EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/PendBoth` | `VenueTimer` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | ExpiryDue |
| `Ack/Open/Unfilled/PendBoth` | `VenueImportOrder` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | OrderImported |
| `Ack/Open/Unfilled/PendBoth` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Partial/NoPend` | `ClientNewOrder` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | OrderStaged |
| `Ack/Open/Partial/NoPend` | `ClientCancelRequest` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | RequestStaged |
| `Ack/Open/Partial/NoPend` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | EmitCancelReject |
| `Ack/Open/Partial/NoPend` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/NoPend` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/NoPend` | `EngineAcceptCancel` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | CancelTimer, EmitExecReport |
| `Ack/Open/Partial/NoPend` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Partial/NoPend` | `EngineAcceptReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Partial/NoPend` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Partial/NoPend` | `EngineFill` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | EmitExecReport |
| `Ack/Open/Partial/NoPend` | `EngineBust` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | EmitExecReport |
| `Ack/Open/Partial/NoPend` | `EngineCorrect` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | EmitExecReport |
| `Ack/Open/Partial/NoPend` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/NoPend` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/NoPend` | `EngineExpire` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | CancelTimer, EmitExecReport |
| `Ack/Open/Partial/NoPend` | `VenueTimer` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ExpiryDue |
| `Ack/Open/Partial/NoPend` | `VenueImportOrder` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | OrderImported |
| `Ack/Open/Partial/NoPend` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Partial/PendCxl` | `ClientNewOrder` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | OrderStaged |
| `Ack/Open/Partial/PendCxl` | `ClientCancelRequest` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Partial/PendCxl` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Partial/PendCxl` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendCxl` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendCxl` | `EngineAcceptCancel` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | CancelTimer, EmitExecReport |
| `Ack/Open/Partial/PendCxl` | `EngineRejectCancel` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | EmitCancelReject |
| `Ack/Open/Partial/PendCxl` | `EngineAcceptReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Partial/PendCxl` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Partial/PendCxl` | `EngineFill` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | EmitExecReport |
| `Ack/Open/Partial/PendCxl` | `EngineBust` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | EmitExecReport |
| `Ack/Open/Partial/PendCxl` | `EngineCorrect` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | EmitExecReport |
| `Ack/Open/Partial/PendCxl` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendCxl` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendCxl` | `EngineExpire` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Partial/PendCxl` | `VenueTimer` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | ExpiryDue |
| `Ack/Open/Partial/PendCxl` | `VenueImportOrder` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | OrderImported |
| `Ack/Open/Partial/PendCxl` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Partial/PendRpl` | `ClientNewOrder` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | OrderStaged |
| `Ack/Open/Partial/PendRpl` | `ClientCancelRequest` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | RequestStaged |
| `Ack/Open/Partial/PendRpl` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | EmitCancelReject |
| `Ack/Open/Partial/PendRpl` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendRpl` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendRpl` | `EngineAcceptCancel` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Partial/PendRpl` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Partial/PendRpl` | `EngineAcceptReplace` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | CancelTimer, ScheduleTimer, EmitExecReport |
| `Ack/Open/Partial/PendRpl` | `EngineRejectReplace` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | EmitCancelReject |
| `Ack/Open/Partial/PendRpl` | `EngineFill` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | EmitExecReport |
| `Ack/Open/Partial/PendRpl` | `EngineBust` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | EmitExecReport |
| `Ack/Open/Partial/PendRpl` | `EngineCorrect` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | EmitExecReport |
| `Ack/Open/Partial/PendRpl` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendRpl` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendRpl` | `EngineExpire` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Partial/PendRpl` | `VenueTimer` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | ExpiryDue |
| `Ack/Open/Partial/PendRpl` | `VenueImportOrder` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | OrderImported |
| `Ack/Open/Partial/PendRpl` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Partial/PendBoth` | `ClientNewOrder` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | OrderStaged |
| `Ack/Open/Partial/PendBoth` | `ClientCancelRequest` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Partial/PendBoth` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Partial/PendBoth` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendBoth` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendBoth` | `EngineAcceptCancel` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Partial/PendBoth` | `EngineRejectCancel` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | EmitCancelReject |
| `Ack/Open/Partial/PendBoth` | `EngineAcceptReplace` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | CancelTimer, ScheduleTimer, EmitExecReport |
| `Ack/Open/Partial/PendBoth` | `EngineRejectReplace` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | EmitCancelReject |
| `Ack/Open/Partial/PendBoth` | `EngineFill` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | EmitExecReport |
| `Ack/Open/Partial/PendBoth` | `EngineBust` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | EmitExecReport |
| `Ack/Open/Partial/PendBoth` | `EngineCorrect` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | EmitExecReport |
| `Ack/Open/Partial/PendBoth` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendBoth` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Partial/PendBoth` | `EngineExpire` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | EmitCancelReject, EmitCancelReject, CancelTimer, EmitExecReport |
| `Ack/Open/Partial/PendBoth` | `VenueTimer` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | ExpiryDue |
| `Ack/Open/Partial/PendBoth` | `VenueImportOrder` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | OrderImported |
| `Ack/Open/Partial/PendBoth` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Filled/NoPend` | `ClientNewOrder` | `Applied` | `Ack/Open/Filled/NoPend` (`Filled`) | OrderStaged |
| `Ack/Open/Filled/NoPend` | `ClientCancelRequest` | `Applied` | `Ack/Open/Filled/NoPend` (`Filled`) | EmitCancelReject |
| `Ack/Open/Filled/NoPend` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Filled/NoPend` (`Filled`) | EmitCancelReject |
| `Ack/Open/Filled/NoPend` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Filled/NoPend` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Filled/NoPend` | `EngineAcceptCancel` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Filled/NoPend` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Filled/NoPend` | `EngineAcceptReplace` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Filled/NoPend` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Filled/NoPend` | `EngineFill` | `Err(Transition::Overfill)` | - | - |
| `Ack/Open/Filled/NoPend` | `EngineBust` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | ScheduleTimer, EmitExecReport |
| `Ack/Open/Filled/NoPend` | `EngineCorrect` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ScheduleTimer, EmitExecReport |
| `Ack/Open/Filled/NoPend` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Filled/NoPend` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Filled/NoPend` | `EngineExpire` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Filled/NoPend` | `VenueTimer` | `Ignored(AlreadyTerminal)` | `Ack/Open/Filled/NoPend` (`Filled`) | - |
| `Ack/Open/Filled/NoPend` | `VenueImportOrder` | `Applied` | `Ack/Open/Filled/NoPend` (`Filled`) | OrderImported |
| `Ack/Open/Filled/NoPend` | `VenuePurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Canceled/Unfilled/NoPend` | `ClientNewOrder` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | OrderStaged |
| `Ack/Canceled/Unfilled/NoPend` | `ClientCancelRequest` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | EmitCancelReject |
| `Ack/Canceled/Unfilled/NoPend` | `ClientReplaceRequest` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | EmitCancelReject |
| `Ack/Canceled/Unfilled/NoPend` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineAcceptCancel` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineAcceptReplace` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineFill` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `EngineExpire` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `VenueTimer` | `Ignored(AlreadyTerminal)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Unfilled/NoPend` | `VenueImportOrder` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | OrderImported |
| `Ack/Canceled/Unfilled/NoPend` | `VenuePurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Canceled/Partial/NoPend` | `ClientNewOrder` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | OrderStaged |
| `Ack/Canceled/Partial/NoPend` | `ClientCancelRequest` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | EmitCancelReject |
| `Ack/Canceled/Partial/NoPend` | `ClientReplaceRequest` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | EmitCancelReject |
| `Ack/Canceled/Partial/NoPend` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `EngineAcceptCancel` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `EngineAcceptReplace` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `EngineFill` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `EngineBust` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | EmitExecReport |
| `Ack/Canceled/Partial/NoPend` | `EngineCorrect` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | EmitExecReport |
| `Ack/Canceled/Partial/NoPend` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `EngineExpire` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `VenueTimer` | `Ignored(AlreadyTerminal)` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Partial/NoPend` | `VenueImportOrder` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | OrderImported |
| `Ack/Canceled/Partial/NoPend` | `VenuePurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Expired/Unfilled/NoPend` | `ClientNewOrder` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | OrderStaged |
| `Ack/Expired/Unfilled/NoPend` | `ClientCancelRequest` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | EmitCancelReject |
| `Ack/Expired/Unfilled/NoPend` | `ClientReplaceRequest` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | EmitCancelReject |
| `Ack/Expired/Unfilled/NoPend` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineAcceptCancel` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineAcceptReplace` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineFill` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `EngineExpire` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `VenueTimer` | `Ignored(AlreadyTerminal)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | - |
| `Ack/Expired/Unfilled/NoPend` | `VenueImportOrder` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | OrderImported |
| `Ack/Expired/Unfilled/NoPend` | `VenuePurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Expired/Partial/NoPend` | `ClientNewOrder` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | OrderStaged |
| `Ack/Expired/Partial/NoPend` | `ClientCancelRequest` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | EmitCancelReject |
| `Ack/Expired/Partial/NoPend` | `ClientReplaceRequest` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | EmitCancelReject |
| `Ack/Expired/Partial/NoPend` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Partial/NoPend` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Partial/NoPend` | `EngineAcceptCancel` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Partial/NoPend` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Expired/Partial/NoPend` | `EngineAcceptReplace` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Partial/NoPend` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Expired/Partial/NoPend` | `EngineFill` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Partial/NoPend` | `EngineBust` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | EmitExecReport |
| `Ack/Expired/Partial/NoPend` | `EngineCorrect` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | EmitExecReport |
| `Ack/Expired/Partial/NoPend` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Partial/NoPend` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Partial/NoPend` | `EngineExpire` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Expired/Partial/NoPend` | `VenueTimer` | `Ignored(AlreadyTerminal)` | `Ack/Expired/Partial/NoPend` (`Expired`) | - |
| `Ack/Expired/Partial/NoPend` | `VenueImportOrder` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | OrderImported |
| `Ack/Expired/Partial/NoPend` | `VenuePurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Open/Unfilled/NoPend/Triggered` | `ClientNewOrder` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | OrderStaged |
| `Ack/Open/Unfilled/NoPend/Triggered` | `ClientCancelRequest` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | RequestStaged |
| `Ack/Open/Unfilled/NoPend/Triggered` | `ClientReplaceRequest` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | EmitCancelReject |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineAcceptNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineRejectNew` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineAcceptCancel` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineRejectCancel` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineAcceptReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineRejectReplace` | `Err(Transition::StaleRequestId)` | - | - |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineFill` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | EmitExecReport |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineBust` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineCorrect` | `Err(Transition::UnknownExecRef)` | - | - |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineRestate` | `Err(Transition::InvalidTransition)` | - | - |
| `Ack/Open/Unfilled/NoPend/Triggered` | `EngineExpire` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | CancelTimer, EmitExecReport |
| `Ack/Open/Unfilled/NoPend/Triggered` | `VenueTimer` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | ExpiryDue |
| `Ack/Open/Unfilled/NoPend/Triggered` | `VenueImportOrder` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | OrderImported |
| `Ack/Open/Unfilled/NoPend/Triggered` | `VenuePurge` | `Err(Transition::OrderNotTerminal)` | - | - |

## Venue TrailingStopLimit Transitions (3 states x 5 inputs = 15 transitions)

| Pre-State | Input | Result | Post-State | Outputs |
|---|---|---|---|---|
| `TSL/Unack/Open/Untriggered` | `EngineRestate(rev=1,stale)` | `Err(Transition::InvalidTransition)` | - | - |
| `TSL/Unack/Open/Untriggered` | `EngineRestate(rev=2,fresh)` | `Err(Transition::InvalidTransition)` | - | - |
| `TSL/Unack/Open/Untriggered` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `TSL/Unack/Open/Untriggered` | `EngineFill` | `Err(Transition::InvalidTransition)` | - | - |
| `TSL/Unack/Open/Untriggered` | `EngineAcceptCancel` | `Applied` | `trig=0,rev=0` (`Canceled`) | EmitExecReport |
| `TSL/Ack/Open/Untriggered(rev=1)` | `EngineRestate(rev=1,stale)` | `Ignored(Stale)` | `trig=0,rev=1` (`New`) | - |
| `TSL/Ack/Open/Untriggered(rev=1)` | `EngineRestate(rev=2,fresh)` | `Applied` | `trig=0,rev=2` (`New`) | EmitExecReport |
| `TSL/Ack/Open/Untriggered(rev=1)` | `EngineTriggerStop` | `Applied` | `trig=1,rev=1` (`New`) | StopTriggered, EmitExecReport |
| `TSL/Ack/Open/Untriggered(rev=1)` | `EngineFill` | `Err(Transition::StopNotTriggered)` | - | - |
| `TSL/Ack/Open/Untriggered(rev=1)` | `EngineAcceptCancel` | `Applied` | `trig=0,rev=1` (`Canceled`) | EmitExecReport |
| `TSL/Ack/Open/Triggered(rev=1)` | `EngineRestate(rev=1,stale)` | `Ignored(Stale)` | `trig=1,rev=1` (`New`) | - |
| `TSL/Ack/Open/Triggered(rev=1)` | `EngineRestate(rev=2,fresh)` | `Err(Transition::InvalidTransition)` | - | - |
| `TSL/Ack/Open/Triggered(rev=1)` | `EngineTriggerStop` | `Err(Transition::InvalidTransition)` | - | - |
| `TSL/Ack/Open/Triggered(rev=1)` | `EngineFill` | `Applied` | `trig=1,rev=1` (`PartFilled`) | EmitExecReport |
| `TSL/Ack/Open/Triggered(rev=1)` | `EngineAcceptCancel` | `Applied` | `trig=1,rev=1` (`Canceled`) | EmitExecReport |

## Client Transitions (19 states x 20 inputs = 380 transitions)

| Pre-State | Input | Result | Post-State | Outputs |
|---|---|---|---|---|
| `Unack/Open/Unfilled/NoPend` | `SendNew` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | SendNewOrder |
| `Unack/Open/Unfilled/NoPend` | `SendCancel` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | SendCancelRequest |
| `Unack/Open/Unfilled/NoPend` | `SendReplace` | `Err(Transition::InvalidTransition)` | - | - |
| `Unack/Open/Unfilled/NoPend` | `SendFailed` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | CancelTimer, OrderClosed |
| `Unack/Open/Unfilled/NoPend` | `SendAmbiguous` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | ReconciliationRequired, QueryOrder |
| `Unack/Open/Unfilled/NoPend` | `OrderNotFound` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | CancelTimer, OrderClosed |
| `Unack/Open/Unfilled/NoPend` | `OnAckNew` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | OrderAcked |
| `Unack/Open/Unfilled/NoPend` | `OnRejectNew` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | CancelTimer, OrderClosed |
| `Unack/Open/Unfilled/NoPend` | `OnExecution` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ExecutionApplied |
| `Unack/Open/Unfilled/NoPend` | `OnCanceled` | `Applied` | `Unack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Unack/Open/Unfilled/NoPend` | `OnReplaced` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Unack/Open/Unfilled/NoPend` | `OnExpired` | `Applied` | `Unack/Expired/Unfilled/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Unack/Open/Unfilled/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | - |
| `Unack/Open/Unfilled/NoPend` | `OnRestated` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | TermsConverged |
| `Unack/Open/Unfilled/NoPend` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | ReconciliationRequired, QueryOrder |
| `Unack/Open/Unfilled/NoPend` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | ReconciliationRequired, QueryOrder |
| `Unack/Open/Unfilled/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Unack/Open/Unfilled/NoPend` | `AdoptOrder` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | OrderAdopted |
| `Unack/Open/Unfilled/NoPend` | `ClientTimer` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | QueryOrder |
| `Unack/Open/Unfilled/NoPend` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `SendNew` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | SendNewOrder |
| `Unack/Open/Unfilled/PendCxl` | `SendCancel` | `Err(Transition::AlreadyPending)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `SendReplace` | `Err(Transition::AlreadyPending)` | - | - |
| `Unack/Open/Unfilled/PendCxl` | `SendFailed` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | - |
| `Unack/Open/Unfilled/PendCxl` | `SendAmbiguous` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Unack/Open/Unfilled/PendCxl` | `OrderNotFound` | `Applied` | `Unack/Rejected/Unfilled/PendCxl` (`Rejected`) | CancelTimer, OrderClosed |
| `Unack/Open/Unfilled/PendCxl` | `OnAckNew` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | OrderAcked |
| `Unack/Open/Unfilled/PendCxl` | `OnRejectNew` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | CancelTimer, OrderClosed |
| `Unack/Open/Unfilled/PendCxl` | `OnExecution` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | ExecutionApplied |
| `Unack/Open/Unfilled/PendCxl` | `OnCanceled` | `Applied` | `Unack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Unack/Open/Unfilled/PendCxl` | `OnReplaced` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Unack/Open/Unfilled/PendCxl` | `OnExpired` | `Applied` | `Unack/Expired/Unfilled/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Unack/Open/Unfilled/PendCxl` | `OnCancelReject` | `Applied` | `Unack/Open/Unfilled/NoPend` (`PendingNew`) | - |
| `Unack/Open/Unfilled/PendCxl` | `OnRestated` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | TermsConverged |
| `Unack/Open/Unfilled/PendCxl` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Unack/Open/Unfilled/PendCxl` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Unack/Open/Unfilled/PendCxl` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | - |
| `Unack/Open/Unfilled/PendCxl` | `AdoptOrder` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | OrderAdopted |
| `Unack/Open/Unfilled/PendCxl` | `ClientTimer` | `Applied` | `Unack/Open/Unfilled/PendCxl` (`PendCxl`) | QueryOrder |
| `Unack/Open/Unfilled/PendCxl` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `SendNew` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | SendNewOrder |
| `Unack/Rejected/Unfilled/NoPend` | `SendCancel` | `Err(Transition::OrderClosed)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `SendReplace` | `Err(Transition::OrderClosed)` | - | - |
| `Unack/Rejected/Unfilled/NoPend` | `SendFailed` | `Ignored(Stale)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected/Unfilled/NoPend` | `SendAmbiguous` | `Ignored(Stale)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected/Unfilled/NoPend` | `OrderNotFound` | `Ignored(AlreadyTerminal)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected/Unfilled/NoPend` | `OnAckNew` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected/Unfilled/NoPend` | `OnRejectNew` | `Ignored(Duplicate)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected/Unfilled/NoPend` | `OnExecution` | `Applied` | `Ack/Rejected/Partial/NoPend` (`Rejected`) | ExecutionApplied, LateFillAfterClose |
| `Unack/Rejected/Unfilled/NoPend` | `OnCanceled` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired |
| `Unack/Rejected/Unfilled/NoPend` | `OnReplaced` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired |
| `Unack/Rejected/Unfilled/NoPend` | `OnExpired` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired |
| `Unack/Rejected/Unfilled/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected/Unfilled/NoPend` | `OnRestated` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired |
| `Unack/Rejected/Unfilled/NoPend` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, QueryOrder |
| `Unack/Rejected/Unfilled/NoPend` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, QueryOrder |
| `Unack/Rejected/Unfilled/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | ReconciliationRequired, ScheduleTimer |
| `Unack/Rejected/Unfilled/NoPend` | `AdoptOrder` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | OrderAdopted |
| `Unack/Rejected/Unfilled/NoPend` | `ClientTimer` | `Ignored(AlreadyTerminal)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected/Unfilled/NoPend` | `ClientPurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Open/Unfilled/NoPend` | `SendNew` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | SendNewOrder |
| `Ack/Open/Unfilled/NoPend` | `SendCancel` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | SendCancelRequest |
| `Ack/Open/Unfilled/NoPend` | `SendReplace` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | SendReplaceRequest |
| `Ack/Open/Unfilled/NoPend` | `SendFailed` | `Ignored(Stale)` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend` | `SendAmbiguous` | `Ignored(Stale)` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Unfilled/NoPend` (`New`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/NoPend` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend` | `OnRejectNew` | `Applied` | `Ack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/NoPend` | `OnExecution` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ExecutionApplied |
| `Ack/Open/Unfilled/NoPend` | `OnCanceled` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/NoPend` | `OnReplaced` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Unfilled/NoPend` | `OnExpired` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend` | `OnRestated` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | TermsConverged |
| `Ack/Open/Unfilled/NoPend` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/NoPend` (`New`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/NoPend` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/NoPend` (`New`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend` | `AdoptOrder` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | OrderAdopted |
| `Ack/Open/Unfilled/NoPend` | `ClientTimer` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | QueryOrder |
| `Ack/Open/Unfilled/NoPend` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `SendNew` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | SendNewOrder |
| `Ack/Open/Unfilled/PendCxl` | `SendCancel` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `SendReplace` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Unfilled/PendCxl` | `SendFailed` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/PendCxl` | `SendAmbiguous` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendCxl` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendCxl` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | - |
| `Ack/Open/Unfilled/PendCxl` | `OnRejectNew` | `Applied` | `Ack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/PendCxl` | `OnExecution` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | ExecutionApplied |
| `Ack/Open/Unfilled/PendCxl` | `OnCanceled` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/PendCxl` | `OnReplaced` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Unfilled/PendCxl` | `OnExpired` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/PendCxl` | `OnCancelReject` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/PendCxl` | `OnRestated` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | TermsConverged |
| `Ack/Open/Unfilled/PendCxl` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendCxl` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendCxl` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | - |
| `Ack/Open/Unfilled/PendCxl` | `AdoptOrder` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | OrderAdopted |
| `Ack/Open/Unfilled/PendCxl` | `ClientTimer` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | QueryOrder |
| `Ack/Open/Unfilled/PendCxl` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `SendNew` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | SendNewOrder |
| `Ack/Open/Unfilled/PendRpl` | `SendCancel` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | SendCancelRequest |
| `Ack/Open/Unfilled/PendRpl` | `SendReplace` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Unfilled/PendRpl` | `SendFailed` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/PendRpl` | `SendAmbiguous` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendRpl` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendRpl` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | - |
| `Ack/Open/Unfilled/PendRpl` | `OnRejectNew` | `Applied` | `Ack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/PendRpl` | `OnExecution` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | ExecutionApplied |
| `Ack/Open/Unfilled/PendRpl` | `OnCanceled` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/PendRpl` | `OnReplaced` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Unfilled/PendRpl` | `OnExpired` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/PendRpl` | `OnCancelReject` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/PendRpl` | `OnRestated` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | TermsConverged |
| `Ack/Open/Unfilled/PendRpl` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendRpl` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendRpl` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | - |
| `Ack/Open/Unfilled/PendRpl` | `AdoptOrder` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | OrderAdopted |
| `Ack/Open/Unfilled/PendRpl` | `ClientTimer` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | QueryOrder |
| `Ack/Open/Unfilled/PendRpl` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `SendNew` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | SendNewOrder |
| `Ack/Open/Unfilled/PendBoth` | `SendCancel` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `SendReplace` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Unfilled/PendBoth` | `SendFailed` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | - |
| `Ack/Open/Unfilled/PendBoth` | `SendAmbiguous` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendBoth` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendBoth` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | - |
| `Ack/Open/Unfilled/PendBoth` | `OnRejectNew` | `Applied` | `Ack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/PendBoth` | `OnExecution` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | ExecutionApplied |
| `Ack/Open/Unfilled/PendBoth` | `OnCanceled` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/PendBoth` | `OnReplaced` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Unfilled/PendBoth` | `OnExpired` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/PendBoth` | `OnCancelReject` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | - |
| `Ack/Open/Unfilled/PendBoth` | `OnRestated` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | TermsConverged |
| `Ack/Open/Unfilled/PendBoth` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendBoth` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/PendBoth` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | - |
| `Ack/Open/Unfilled/PendBoth` | `AdoptOrder` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | OrderAdopted |
| `Ack/Open/Unfilled/PendBoth` | `ClientTimer` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | QueryOrder |
| `Ack/Open/Unfilled/PendBoth` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Partial/NoPend` | `SendNew` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | SendNewOrder |
| `Ack/Open/Partial/NoPend` | `SendCancel` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | SendCancelRequest |
| `Ack/Open/Partial/NoPend` | `SendReplace` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | SendReplaceRequest |
| `Ack/Open/Partial/NoPend` | `SendFailed` | `Ignored(Stale)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend` | `SendAmbiguous` | `Ignored(Stale)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/NoPend` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend` | `OnRejectNew` | `Applied` | `Ack/Rejected/Partial/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Partial/NoPend` | `OnExecution` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ExecutionApplied |
| `Ack/Open/Partial/NoPend` | `OnCanceled` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/NoPend` | `OnReplaced` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Partial/NoPend` | `OnExpired` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend` | `OnRestated` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | TermsConverged |
| `Ack/Open/Partial/NoPend` | `OnTradeCancel` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | ExecutionBusted |
| `Ack/Open/Partial/NoPend` | `OnTradeCorrect` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ExecutionCorrected |
| `Ack/Open/Partial/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend` | `AdoptOrder` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | OrderAdopted |
| `Ack/Open/Partial/NoPend` | `ClientTimer` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | QueryOrder |
| `Ack/Open/Partial/NoPend` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Partial/PendCxl` | `SendNew` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | SendNewOrder |
| `Ack/Open/Partial/PendCxl` | `SendCancel` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Partial/PendCxl` | `SendReplace` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Partial/PendCxl` | `SendFailed` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/PendCxl` | `SendAmbiguous` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/PendCxl` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/PendCxl` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | - |
| `Ack/Open/Partial/PendCxl` | `OnRejectNew` | `Applied` | `Ack/Rejected/Partial/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Partial/PendCxl` | `OnExecution` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | ExecutionApplied |
| `Ack/Open/Partial/PendCxl` | `OnCanceled` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/PendCxl` | `OnReplaced` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Partial/PendCxl` | `OnExpired` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/PendCxl` | `OnCancelReject` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/PendCxl` | `OnRestated` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | TermsConverged |
| `Ack/Open/Partial/PendCxl` | `OnTradeCancel` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | ExecutionBusted |
| `Ack/Open/Partial/PendCxl` | `OnTradeCorrect` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | ExecutionCorrected |
| `Ack/Open/Partial/PendCxl` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | - |
| `Ack/Open/Partial/PendCxl` | `AdoptOrder` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | OrderAdopted |
| `Ack/Open/Partial/PendCxl` | `ClientTimer` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | QueryOrder |
| `Ack/Open/Partial/PendCxl` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Partial/PendRpl` | `SendNew` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | SendNewOrder |
| `Ack/Open/Partial/PendRpl` | `SendCancel` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | SendCancelRequest |
| `Ack/Open/Partial/PendRpl` | `SendReplace` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Partial/PendRpl` | `SendFailed` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/PendRpl` | `SendAmbiguous` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/PendRpl` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/PendRpl` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | - |
| `Ack/Open/Partial/PendRpl` | `OnRejectNew` | `Applied` | `Ack/Rejected/Partial/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Partial/PendRpl` | `OnExecution` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | ExecutionApplied |
| `Ack/Open/Partial/PendRpl` | `OnCanceled` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/PendRpl` | `OnReplaced` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Partial/PendRpl` | `OnExpired` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/PendRpl` | `OnCancelReject` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/PendRpl` | `OnRestated` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | TermsConverged |
| `Ack/Open/Partial/PendRpl` | `OnTradeCancel` | `Applied` | `Ack/Open/Unfilled/PendRpl` (`PendRpl`) | ExecutionBusted |
| `Ack/Open/Partial/PendRpl` | `OnTradeCorrect` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | ExecutionCorrected |
| `Ack/Open/Partial/PendRpl` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | - |
| `Ack/Open/Partial/PendRpl` | `AdoptOrder` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | OrderAdopted |
| `Ack/Open/Partial/PendRpl` | `ClientTimer` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | QueryOrder |
| `Ack/Open/Partial/PendRpl` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Partial/PendBoth` | `SendNew` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | SendNewOrder |
| `Ack/Open/Partial/PendBoth` | `SendCancel` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Partial/PendBoth` | `SendReplace` | `Err(Transition::AlreadyPending)` | - | - |
| `Ack/Open/Partial/PendBoth` | `SendFailed` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | - |
| `Ack/Open/Partial/PendBoth` | `SendAmbiguous` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/PendBoth` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/PendBoth` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | - |
| `Ack/Open/Partial/PendBoth` | `OnRejectNew` | `Applied` | `Ack/Rejected/Partial/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Partial/PendBoth` | `OnExecution` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | ExecutionApplied |
| `Ack/Open/Partial/PendBoth` | `OnCanceled` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/PendBoth` | `OnReplaced` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Partial/PendBoth` | `OnExpired` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/PendBoth` | `OnCancelReject` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | - |
| `Ack/Open/Partial/PendBoth` | `OnRestated` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | TermsConverged |
| `Ack/Open/Partial/PendBoth` | `OnTradeCancel` | `Applied` | `Ack/Open/Unfilled/PendBoth` (`PendCxl`) | ExecutionBusted |
| `Ack/Open/Partial/PendBoth` | `OnTradeCorrect` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | ExecutionCorrected |
| `Ack/Open/Partial/PendBoth` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | - |
| `Ack/Open/Partial/PendBoth` | `AdoptOrder` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | OrderAdopted |
| `Ack/Open/Partial/PendBoth` | `ClientTimer` | `Applied` | `Ack/Open/Partial/PendBoth` (`PendCxl`) | QueryOrder |
| `Ack/Open/Partial/PendBoth` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Filled/NoPend` | `SendNew` | `Applied` | `Ack/Open/Filled/NoPend` (`Filled`) | SendNewOrder |
| `Ack/Open/Filled/NoPend` | `SendCancel` | `Err(Transition::AlreadyFilled)` | - | - |
| `Ack/Open/Filled/NoPend` | `SendReplace` | `Err(Transition::AlreadyFilled)` | - | - |
| `Ack/Open/Filled/NoPend` | `SendFailed` | `Ignored(Stale)` | `Ack/Open/Filled/NoPend` (`Filled`) | - |
| `Ack/Open/Filled/NoPend` | `SendAmbiguous` | `Ignored(Stale)` | `Ack/Open/Filled/NoPend` (`Filled`) | - |
| `Ack/Open/Filled/NoPend` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Filled/NoPend` (`Filled`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Filled/NoPend` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Filled/NoPend` (`Filled`) | - |
| `Ack/Open/Filled/NoPend` | `OnRejectNew` | `Applied` | `Ack/Rejected/Filled/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Filled/NoPend` | `OnExecution` | `Applied` | `Ack/Open/Filled/NoPend` (`Filled`) | ExecutionApplied, Overfill |
| `Ack/Open/Filled/NoPend` | `OnCanceled` | `Applied` | `Ack/Canceled/Filled/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Filled/NoPend` | `OnReplaced` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Filled/NoPend` | `OnExpired` | `Applied` | `Ack/Expired/Filled/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Filled/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Ack/Open/Filled/NoPend` (`Filled`) | - |
| `Ack/Open/Filled/NoPend` | `OnRestated` | `Applied` | `Ack/Open/Filled/NoPend` (`Filled`) | TermsConverged |
| `Ack/Open/Filled/NoPend` | `OnTradeCancel` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | ExecutionBusted |
| `Ack/Open/Filled/NoPend` | `OnTradeCorrect` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ExecutionCorrected |
| `Ack/Open/Filled/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Filled/NoPend` (`Filled`) | - |
| `Ack/Open/Filled/NoPend` | `AdoptOrder` | `Applied` | `Ack/Open/Filled/NoPend` (`Filled`) | OrderAdopted |
| `Ack/Open/Filled/NoPend` | `ClientTimer` | `Ignored(AlreadyTerminal)` | `Ack/Open/Filled/NoPend` (`Filled`) | - |
| `Ack/Open/Filled/NoPend` | `ClientPurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Canceled/Unfilled/NoPend` | `SendNew` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | SendNewOrder |
| `Ack/Canceled/Unfilled/NoPend` | `SendCancel` | `Err(Transition::OrderClosed)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `SendReplace` | `Err(Transition::OrderClosed)` | - | - |
| `Ack/Canceled/Unfilled/NoPend` | `SendFailed` | `Ignored(Stale)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Unfilled/NoPend` | `SendAmbiguous` | `Ignored(Stale)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Unfilled/NoPend` | `OrderNotFound` | `Ignored(AlreadyTerminal)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Unfilled/NoPend` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Unfilled/NoPend` | `OnRejectNew` | `Applied` | `Ack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, OrderClosed |
| `Ack/Canceled/Unfilled/NoPend` | `OnExecution` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | ExecutionApplied, LateFillAfterClose |
| `Ack/Canceled/Unfilled/NoPend` | `OnCanceled` | `Ignored(Duplicate)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Unfilled/NoPend` | `OnReplaced` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | ReconciliationRequired |
| `Ack/Canceled/Unfilled/NoPend` | `OnExpired` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | ReconciliationRequired |
| `Ack/Canceled/Unfilled/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Unfilled/NoPend` | `OnRestated` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | ReconciliationRequired |
| `Ack/Canceled/Unfilled/NoPend` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | ReconciliationRequired, QueryOrder |
| `Ack/Canceled/Unfilled/NoPend` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | ReconciliationRequired, QueryOrder |
| `Ack/Canceled/Unfilled/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | ReconciliationRequired, ScheduleTimer |
| `Ack/Canceled/Unfilled/NoPend` | `AdoptOrder` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | OrderAdopted |
| `Ack/Canceled/Unfilled/NoPend` | `ClientTimer` | `Ignored(AlreadyTerminal)` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Unfilled/NoPend` | `ClientPurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Canceled/Partial/NoPend` | `SendNew` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | SendNewOrder |
| `Ack/Canceled/Partial/NoPend` | `SendCancel` | `Err(Transition::OrderClosed)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `SendReplace` | `Err(Transition::OrderClosed)` | - | - |
| `Ack/Canceled/Partial/NoPend` | `SendFailed` | `Ignored(Stale)` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Partial/NoPend` | `SendAmbiguous` | `Ignored(Stale)` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Partial/NoPend` | `OrderNotFound` | `Ignored(AlreadyTerminal)` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Partial/NoPend` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Partial/NoPend` | `OnRejectNew` | `Applied` | `Ack/Rejected/Partial/NoPend` (`Rejected`) | ReconciliationRequired, OrderClosed |
| `Ack/Canceled/Partial/NoPend` | `OnExecution` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | ExecutionApplied, LateFillAfterClose |
| `Ack/Canceled/Partial/NoPend` | `OnCanceled` | `Ignored(Duplicate)` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Partial/NoPend` | `OnReplaced` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | ReconciliationRequired |
| `Ack/Canceled/Partial/NoPend` | `OnExpired` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | ReconciliationRequired |
| `Ack/Canceled/Partial/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Partial/NoPend` | `OnRestated` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | ReconciliationRequired |
| `Ack/Canceled/Partial/NoPend` | `OnTradeCancel` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | ExecutionBusted |
| `Ack/Canceled/Partial/NoPend` | `OnTradeCorrect` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | ExecutionCorrected |
| `Ack/Canceled/Partial/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ReconciliationRequired, ScheduleTimer |
| `Ack/Canceled/Partial/NoPend` | `AdoptOrder` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | OrderAdopted |
| `Ack/Canceled/Partial/NoPend` | `ClientTimer` | `Ignored(AlreadyTerminal)` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | - |
| `Ack/Canceled/Partial/NoPend` | `ClientPurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Expired/Unfilled/NoPend` | `SendNew` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | SendNewOrder |
| `Ack/Expired/Unfilled/NoPend` | `SendCancel` | `Err(Transition::OrderClosed)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `SendReplace` | `Err(Transition::OrderClosed)` | - | - |
| `Ack/Expired/Unfilled/NoPend` | `SendFailed` | `Ignored(Stale)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | - |
| `Ack/Expired/Unfilled/NoPend` | `SendAmbiguous` | `Ignored(Stale)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | - |
| `Ack/Expired/Unfilled/NoPend` | `OrderNotFound` | `Ignored(AlreadyTerminal)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | - |
| `Ack/Expired/Unfilled/NoPend` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | - |
| `Ack/Expired/Unfilled/NoPend` | `OnRejectNew` | `Applied` | `Ack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, OrderClosed |
| `Ack/Expired/Unfilled/NoPend` | `OnExecution` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | ExecutionApplied, LateFillAfterClose |
| `Ack/Expired/Unfilled/NoPend` | `OnCanceled` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | ReconciliationRequired |
| `Ack/Expired/Unfilled/NoPend` | `OnReplaced` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | ReconciliationRequired |
| `Ack/Expired/Unfilled/NoPend` | `OnExpired` | `Ignored(Duplicate)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | - |
| `Ack/Expired/Unfilled/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | - |
| `Ack/Expired/Unfilled/NoPend` | `OnRestated` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | ReconciliationRequired |
| `Ack/Expired/Unfilled/NoPend` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | ReconciliationRequired, QueryOrder |
| `Ack/Expired/Unfilled/NoPend` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | ReconciliationRequired, QueryOrder |
| `Ack/Expired/Unfilled/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | ReconciliationRequired, ScheduleTimer |
| `Ack/Expired/Unfilled/NoPend` | `AdoptOrder` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | OrderAdopted |
| `Ack/Expired/Unfilled/NoPend` | `ClientTimer` | `Ignored(AlreadyTerminal)` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | - |
| `Ack/Expired/Unfilled/NoPend` | `ClientPurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Expired/Partial/NoPend` | `SendNew` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | SendNewOrder |
| `Ack/Expired/Partial/NoPend` | `SendCancel` | `Err(Transition::OrderClosed)` | - | - |
| `Ack/Expired/Partial/NoPend` | `SendReplace` | `Err(Transition::OrderClosed)` | - | - |
| `Ack/Expired/Partial/NoPend` | `SendFailed` | `Ignored(Stale)` | `Ack/Expired/Partial/NoPend` (`Expired`) | - |
| `Ack/Expired/Partial/NoPend` | `SendAmbiguous` | `Ignored(Stale)` | `Ack/Expired/Partial/NoPend` (`Expired`) | - |
| `Ack/Expired/Partial/NoPend` | `OrderNotFound` | `Ignored(AlreadyTerminal)` | `Ack/Expired/Partial/NoPend` (`Expired`) | - |
| `Ack/Expired/Partial/NoPend` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Expired/Partial/NoPend` (`Expired`) | - |
| `Ack/Expired/Partial/NoPend` | `OnRejectNew` | `Applied` | `Ack/Rejected/Partial/NoPend` (`Rejected`) | ReconciliationRequired, OrderClosed |
| `Ack/Expired/Partial/NoPend` | `OnExecution` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | ExecutionApplied, LateFillAfterClose |
| `Ack/Expired/Partial/NoPend` | `OnCanceled` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | ReconciliationRequired |
| `Ack/Expired/Partial/NoPend` | `OnReplaced` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | ReconciliationRequired |
| `Ack/Expired/Partial/NoPend` | `OnExpired` | `Ignored(Duplicate)` | `Ack/Expired/Partial/NoPend` (`Expired`) | - |
| `Ack/Expired/Partial/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Ack/Expired/Partial/NoPend` (`Expired`) | - |
| `Ack/Expired/Partial/NoPend` | `OnRestated` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | ReconciliationRequired |
| `Ack/Expired/Partial/NoPend` | `OnTradeCancel` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | ExecutionBusted |
| `Ack/Expired/Partial/NoPend` | `OnTradeCorrect` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | ExecutionCorrected |
| `Ack/Expired/Partial/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ReconciliationRequired, ScheduleTimer |
| `Ack/Expired/Partial/NoPend` | `AdoptOrder` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | OrderAdopted |
| `Ack/Expired/Partial/NoPend` | `ClientTimer` | `Ignored(AlreadyTerminal)` | `Ack/Expired/Partial/NoPend` (`Expired`) | - |
| `Ack/Expired/Partial/NoPend` | `ClientPurge` | `Applied` | `Purged` | OrderPurged |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `SendNew` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | SendNewOrder |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `SendCancel` | `Err(Transition::OrderClosed)` | - | - |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `SendReplace` | `Err(Transition::OrderClosed)` | - | - |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `SendFailed` | `Ignored(Stale)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `SendAmbiguous` | `Ignored(Stale)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OrderNotFound` | `Ignored(AlreadyTerminal)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnAckNew` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | LocalClosureReversed, ScheduleTimer, OrderAcked |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnRejectNew` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | OrderClosed |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnExecution` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | LocalClosureReversed, ScheduleTimer, ExecutionApplied |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnCanceled` | `Applied` | `Unack/Canceled/Unfilled/NoPend` (`Canceled`) | OrderClosed |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnReplaced` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | LocalClosureReversed, ScheduleTimer, TermsConverged |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnExpired` | `Applied` | `Unack/Expired/Unfilled/NoPend` (`Expired`) | OrderClosed |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnCancelReject` | `Ignored(Stale)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnRestated` | `Applied` | `Ack/Rejected/Unfilled/NoPend` (`Rejected`) | TermsConverged |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, QueryOrder |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, QueryOrder |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | LocalClosureReversed, ScheduleTimer |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `AdoptOrder` | `Applied` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | OrderAdopted |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `ClientTimer` | `Ignored(AlreadyTerminal)` | `Unack/Rejected/Unfilled/NoPend` (`Rejected`) | - |
| `Unack/Rejected(Local)/Unfilled/NoPend` | `ClientPurge` | `Applied` | `Purged` | OrderPurged |
| `Ack/Open/Partial/NoPend/HistIncomp` | `SendNew` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | SendNewOrder |
| `Ack/Open/Partial/NoPend/HistIncomp` | `SendCancel` | `Applied` | `Ack/Open/Partial/PendCxl` (`PendCxl`) | SendCancelRequest |
| `Ack/Open/Partial/NoPend/HistIncomp` | `SendReplace` | `Applied` | `Ack/Open/Partial/PendRpl` (`PendRpl`) | SendReplaceRequest |
| `Ack/Open/Partial/NoPend/HistIncomp` | `SendFailed` | `Ignored(Stale)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend/HistIncomp` | `SendAmbiguous` | `Ignored(Stale)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnRejectNew` | `Applied` | `Ack/Rejected/Partial/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnExecution` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ExecutionApplied |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnCanceled` | `Applied` | `Ack/Canceled/Partial/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnReplaced` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnExpired` | `Applied` | `Ack/Expired/Partial/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnCancelReject` | `Ignored(Stale)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnRestated` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | TermsConverged |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnTradeCancel` | `Uncertain(UntrustedCorrectionBase)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnTradeCorrect` | `Uncertain(UntrustedCorrectionBase)` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Partial/NoPend/HistIncomp` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | - |
| `Ack/Open/Partial/NoPend/HistIncomp` | `AdoptOrder` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | OrderAdopted |
| `Ack/Open/Partial/NoPend/HistIncomp` | `ClientTimer` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | QueryOrder |
| `Ack/Open/Partial/NoPend/HistIncomp` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `SendNew` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | SendNewOrder |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `SendCancel` | `Applied` | `Ack/Open/Unfilled/PendCxl` (`PendCxl`) | SendCancelRequest |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `SendReplace` | `Err(Transition::ReconciliationPending)` | - | - |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `SendFailed` | `Ignored(Stale)` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `SendAmbiguous` | `Ignored(Stale)` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OrderNotFound` | `Uncertain(AmbiguousOrderNotFound)` | `Ack/Open/Unfilled/NoPend` (`New`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnAckNew` | `Ignored(Duplicate)` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnRejectNew` | `Applied` | `Ack/Rejected/Unfilled/NoPend` (`Rejected`) | ReconciliationRequired, CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnExecution` | `Applied` | `Ack/Open/Partial/NoPend` (`PartFilled`) | ExecutionApplied |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnCanceled` | `Applied` | `Ack/Canceled/Unfilled/NoPend` (`Canceled`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnReplaced` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | CancelTimer, ScheduleTimer, TermsConverged |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnExpired` | `Applied` | `Ack/Expired/Unfilled/NoPend` (`Expired`) | CancelTimer, OrderClosed |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnCancelReject` | `Ignored(Stale)` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnRestated` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | TermsConverged |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnTradeCancel` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/NoPend` (`New`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnTradeCorrect` | `Uncertain(UnknownExecRef)` | `Ack/Open/Unfilled/NoPend` (`New`) | ReconciliationRequired, QueryOrder |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `OnOrderSnapshot` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | - |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `AdoptOrder` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | OrderAdopted |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `ClientTimer` | `Applied` | `Ack/Open/Unfilled/NoPend` (`New`) | QueryOrder |
| `Ack/Open/Unfilled/NoPend/NeedsRec` | `ClientPurge` | `Err(Transition::OrderNotTerminal)` | - | - |
