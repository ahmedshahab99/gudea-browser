# B10 — JavaScript Engine: Promises, Job Queue, Async/Await

Blueprint for promise semantics and the microtask/job queue in
`gudea-javascript`, plus async function and async generator execution.
Spec anchors: ECMA-262 (Promise objects and abstract operations
`NewPromiseCapability`, `PerformPromiseThen`, `PromiseResolveThenableJob`;
AsyncFunctionStart / Await semantics), WHATWG HTML *event loop* section
(microtask queue, `HostEnqueuePromiseJob`, `HostPromiseRejectionTracker`
integration). Related: [b04-js-bytecode.md](b04-js-bytecode.md),
[b05-js-interpreter.md](b05-js-interpreter.md),
[b08-js-classes.md](b08-js-classes.md), [architecture.md](../architecture.md).

## 1. Purpose and scope

Specify the promise state machine, reaction records, the promise job queue,
thenable adoption, and the resumption of async functions/async generators via
`await`. In scope: everything between "a promise settles" and "reactions run
in spec order at the next microtask checkpoint", plus unhandled-rejection
tracking hooks. Out of scope: timers, fetch/XHR and other APIs that *produce*
promises (owned by `gudea-webapi`), the event loop itself (WHATWG HTML,
implemented by `gudea-webapi`/`gudea-engine`), parsing/compilation of
`async` syntax (B01–B04), and the garbage collector.

## 2. Current status

**Planned.** Verified against the workspace: `crates/` contains no
`gudea-javascript` crate and a grep for `Promise|job_queue|microtask|await`
across `crates/` returns zero matches. No conformance counts exist; test262
is "not yet measured" per [status.md](../status.md). This blueprint is a
design artifact only.

## 3. Proposed crate/module layout

All promise/job code lives inside `gudea-javascript` (engine layer, std-only,
no workspace dependencies — architecture §1.3 rule 5):

```text
crates/gudea-javascript/src/
  promise/
    mod.rs        PromiseState, PromiseReactionRecord, capability creation
    resolve.rs    promise resolve/reject functions, thenable adoption
    job.rs        Job enum, JobQueue (FIFO), reaction + thenable jobs
  vm/
    async_fn.rs   async-function state machine over SuspendedFrame (B05)
    async_gen.rs  async generator queue, AsyncGeneratorYield
  host.rs         HostHooks: enqueue_job, promise-rejection tracker (B05)
  api.rs          microtask checkpoint entry: drain_jobs()
  intrinsics/     %Promise%, %PromisePrototype% (then/catch/finally/all/…)
```

## 4. Core data structures

```rust
pub enum PromiseState {
    Pending  { fulfill: Vec<PromiseReactionRecord>,
               reject:  Vec<PromiseReactionRecord> },
    Fulfilled(Value),
    Rejected(Value),
}

pub struct PromiseReactionRecord {
    pub capability: Option<PromiseCapability>, // None for bare then callbacks
    pub kind: ReactionKind,                    // Fulfill | Reject
    pub handler: Option<JobCallback>,          // user function or None = identity
}

pub struct PromiseCapability {
    pub promise: GcRef<JsObject>,
    pub resolve: GcRef<JsObject>,
    pub reject:  GcRef<JsObject>,
}

pub enum Job {
    Reaction(PromiseReactionRecord, Completion), // arg is the settled value
    ResolveThenable { promise: GcRef<JsObject>, thenable: Value },
}

pub struct JobQueue { q: VecDeque<Job> }
```

Each promise resolve/reject function carries an `already_resolved: bool`
slot (ECMA-262 `[[AlreadyResolved]]`); a promise's state is monotonic
(pending → settled, exactly once). Async functions reuse B05's
`SuspendedFrame`; `await v` desugars to `PerformPromiseThen` on
`PromiseResolve(v)` with resolve/reject resume jobs, and the async function
itself owns a `PromiseCapability` resolved with its completion.

## 5. Key algorithms

| Algorithm | Approach | Complexity |
| --- | --- | --- |
| `NewPromiseCapability` | allocate promise + two closure-backed resolve/reject functions sharing the `already_resolved` cell | O(1) |
| `PerformPromiseThen` | if pending, append two reaction records; if settled, enqueue one reaction job per handler | O(1) amortized |
| Settlement | set state, drain the reaction vectors into jobs via `HostHooks::enqueue_job` | O(r) reactions enqueued |
| Thenable adoption | resolve function detects object-with-`then`; enqueues `ResolveThenable` job which calls `then` with guarded resolve/reject (cycle-safe via `already_resolved`) | O(1) job per hop; chain of n thenables = O(n) jobs |
| Reaction job | run handler (or identity/thrower), resolve derived capability with result; exceptions reject it | O(handler cost) |
| Microtask checkpoint (`drain_jobs`) | pop FIFO until empty; jobs enqueued during the drain run in the same checkpoint (WHATWG HTML microtask rules) | O(jobs) |
| `await` resumption | two-step: `PromiseResolve` then `PerformPromiseThen` with resume jobs; resume re-enters the suspended frame at the saved pc (B05 §5) | O(frame size) resume |
| Async generator | per-generator FIFO of pending `next/return/throw` requests; `AsyncGeneratorYield` settles the head request's promise and resumes the next | O(1) per request |

All ordering (FIFO job order, `await` vs. `.then` relative timing,
unhandled-rejection reporting) is normative and pinned by test262; no timing
constants are hard-coded.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `gudea-webapi` | calls this crate | construct/resolve/reject promises; `then`/`catch`/`finally` and combinators (`all`, `race`, `allSettled`, `any`); `drain_jobs()` once per event-loop turn (microtask checkpoint) |
| `gudea-webapi` | implements for this crate | `HostHooks`: `enqueue_job(Job)` into the WHATWG HTML microtask queue; `HostPromiseRejectionTracker` (reject-with-no-handler → `unhandledrejection`, handler-later-added → `rejectionhandled` events) |
| `gudea-javascript::vm` | same crate | `SuspendedFrame` capture/resume (B05), completions, exception objects |
| `gudea-engine` | orchestrates | drives event-loop turns: run script → `drain_jobs()` → render step; navigation interrupts pending jobs |
| `gudea-network` / timers | indirect | async results settle promise capabilities inside `gudea-webapi` bindings |

## 7. Testing strategy

- **Unit tests:** state transitions (settle-once, double-resolve no-op,
  resolve-with-self rejection per spec), reaction FIFO order, thenable
  adoption incl. self-resolution cycles, `finally` pass-through semantics,
  combinator ordering and fast-reject of `Promise.any`/`race`.
- **Property tests:** random reaction/thenable graphs — invariants: every
  reaction runs exactly once, `drain_jobs` always terminates empty, settled
  state is monotonic, derived capability settles iff its handler completed.
- **Spec conformance:** test262 (ECMA-262 official suite) sections covering
  Promise, async functions, async generators and `for await…of`; raw
  pass/fail counts only, never a percentage (status.md).
- **Host-integration tests:** microtask-vs-timer ordering and
  `unhandledrejection`/`rejectionhandled` sequencing against WHATWG HTML
  event-loop rules using a mock `HostHooks`; WPT (web-platform-tests) event
  ordering cases once `gudea-webapi` exists.

## 8. Risks and open questions

1. **Queue vs. event loop ownership:** ECMA-262 delegates job scheduling to
   the host (`HostEnqueuePromiseJob`); keeping `JobQueue` engine-side but
   drained at HTML-driven checkpoints is a division the first host integration
   must validate.
2. **Unhandled-rejection tracking** needs weak-ish bookkeeping of
   rejected-promise→handler state without leaking; the GC design (B04/B05 §8
   open item) is a prerequisite.
3. **Deep thenable chains and await chains** must not consume call stack
   (adoption is job-based, but user `then` handlers re-enter the VM);
   stack-depth limits are unmeasured.
4. **`await` ordering nuances** (await vs. bare `.then` microtask ticks) are
   a frequent engine divergence point; test262 results, not intuition, decide.
5. **Async generators + `for await…of`** add request-queue state machines and
   return/throw paths; deferrable past v0 without breaking the API surface.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| P1 | `PromiseState`, capability creation, resolve/reject functions, settle-once | Planned |
| P2 | `PerformPromiseThen`, reaction jobs, thenable adoption, `then`/`catch`/`finally` | Planned |
| P3 | `drain_jobs()` microtask checkpoint + `HostHooks` wiring (mock host) | Planned |
| P4 | `await`/async-function resumption over B05 `SuspendedFrame` | Planned |
| P5 | `HostPromiseRejectionTracker` + combinators (`all`/`race`/`allSettled`/`any`) | Planned |
| P6 | Async generators, `for await…of`; test262 harness publishing raw counts | Planned |

P1–P3 depend on B05 milestones I1–I3; P4 on B05 I4.

---

Status: Planned
