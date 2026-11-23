# c107 — MessagePort scheduling

Scenario kind: message-port

A MessagePort scheduling oracle needs a real `MessageChannel` / `MessagePort`
pair whose queued messages move only on a host-driven pump. The API has just
landed in `gudea-webapi` (WorkerScheduler::pump_messages, port_pending,
port_started), but its observable ordering digest has not been reconciled with
a stable expected value yet. It is not simulated here.

## Port message queue scheduling

### FIFO delivery on started ports

Verification: pending gudea-webapi/src/messaging.rs and WorkerScheduler port APIs are newly landed; a machine-checked FIFO/transfer oracle is not yet reconciled, so no expected value is asserted.

Status: pending — not counted as verified

### Closing and transfer basics

Verification: pending `close()` and transfer-list clone semantics need the same reconciled deterministic oracle before they can be counted as verified.

Status: pending — not counted as verified
