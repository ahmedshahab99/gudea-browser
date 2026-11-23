# c103 — Async / microtask ordering

Scenario kind: async-microtask

This file separates the part of the event-loop model with a reconciled machine
oracle (the host-driven FIFO microtask queue in `gudea-javascript`) from the
part whose observable ordering has not been reconciled (`await` continuations
and a macrotask source). Only the reconciled part carries asserted rows; the
other sections are explicitly pending and are never counted as verified.

## Host-driven microtask queue (verified)

The `microtask-queue` mode seeds the real `gudea_javascript` microtask queue,
records `pending_microtask_count()`, drains with `drain_microtasks()`, and
reports the observed job order. A job marked `a>b` enqueues `b` while it runs,
which must join the *back* of the same FIFO checkpoint.

### FIFO order with nested enqueues

Status: verified — real `queue_microtask` / `drain_microtasks` oracle

Result table:

```
seed three :: microtask-queue :: a,b,c :: before=3;order=a,b,c;drained=3;after=0
nested job appends to back :: microtask-queue :: a,b>c,d :: before=3;order=a,b,d,c;drained=4;after=0
chain of nested jobs :: microtask-queue :: a>b>c :: before=1;order=a,b,c;drained=3;after=0
two parents each enqueue :: microtask-queue :: a>x,b>y :: before=2;order=a,b,x,y;drained=4;after=0
job enqueues a child with the same name :: microtask-queue :: a>a :: before=1;order=a,a;drained=2;after=0
empty queue :: microtask-queue :: - :: before=0;order=;drained=0;after=0
```

## async/await task ordering (not reconciled)

### await continuation vs. task source

Verification: pending async/await resumption has just landed in gudea-javascript and its observable ordering oracle has not been reconciled yet. Do not count an unreconciled expected value as verified. It is not simulated here.

Status: pending — not counted as verified

### Timers versus promise jobs

Verification: pending there is no event-loop task queue in the engine; gudea-webapi timers are pumped explicitly via `Runtime::pump_timers` and promise jobs via `drain_microtasks`, with no real task source that orders one against the other.

Status: pending — not counted as verified
