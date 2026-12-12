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

## async/await task ordering (verified)

Real `async function` continuations in `gudea-javascript` run their
synchronous prefix at call time, suspend at `await`, and resume as FIFO
microtasks pumped by an explicit host `drain_microtasks()`. There is **no
event-loop task queue**: no macrotask source orders continuations against
timers or message ports — the host pumps each source separately, in whatever
order the host chooses. The probe pairs below pin exactly that host-driven
separation: a continuation queued behind a promise reaction in the same
microtask checkpoint only runs when that checkpoint is drained.

### await continuation vs. task source

Status: verified — real `async` function + `drain_microtasks` oracle (`async-order` mode)

Result table:

```
sync prefix runs at call :: async-order :: async function f(){ console.log('a1'); await 1; console.log('a2'); } f(); console.log('sync'); :: before=a1+sync;drained=2;after=a1+sync+a2
two async fns interleave fifo :: async-order :: async function f(n){ console.log('s'+n); await n; console.log('c'+n); } f(1); f(2); console.log('sync'); :: before=s1+s2+sync;drained=4;after=s1+s2+sync+c1+c2
promise reactions precede await resume :: async-order :: Promise.resolve().then(function(){ console.log('p1'); }); async function f(){ await 0; console.log('a1'); } f(); Promise.resolve().then(function(){ console.log('p2'); }); console.log('sync'); :: before=sync;drained=4;after=sync+p1+p2+a1
awaited value and return value flow through :: async-order :: async function f(){ console.log('pre'); let x = await 21; console.log('got'+x); return x*2; } f().then(function(v){ console.log('ret'+v); }); console.log('sync'); :: before=pre+sync;drained=3;after=pre+sync+got21+ret42
nested await chain resumes inner first :: async-order :: async function inner(){ console.log('in-pre'); await 1; console.log('in-post'); return 10; } async function outer(){ console.log('out-pre'); let v = await inner(); console.log('out-post'+v); } outer(); console.log('sync'); :: before=out-pre+in-pre+sync;drained=4;after=out-pre+in-pre+sync+in-post+out-post10
rejected await throws at the await point :: async-order :: async function f(){ console.log('pre'); try { await Promise.reject('bad'); } catch(e) { console.log('caught:'+e); } console.log('post'); } f(); console.log('sync'); :: before=pre+sync;drained=2;after=pre+sync+caught:bad+post
```

### Timers versus promise jobs

Status: verified — real `Runtime::pump_timers` + `drain_microtasks` oracle (`timer-microtask` mode)

The timer task source (`gudea-webapi` `setTimeout`/`pump_timers`) and the
promise job source (`drain_microtasks`) are pumped **independently** by the
host: neither implies the other. A timer callback that schedules a promise
job does not run that job inside the timer pump, and a timer that is not due
at the injected pump time does not fire while microtasks drain. The rows
below run one script under a real `WebRuntime` and apply the listed host ops
in order (`d` = one `drain_microtasks()` checkpoint, `t<ms>` =
`pump_timers(<ms>)`), recording the console state after each op:

Result table:

```
drain then pump :: timer-microtask :: console.log('sync'); Promise.resolve().then(function(){ console.log('job'); }); setTimeout(function(){ console.log('timer'); }, 10); | d,t10 :: drained1=1;op1=sync+job;fired2=1;op2=sync+job+timer;pending=0/0
pump before due keeps both queued :: timer-microtask :: console.log('sync'); Promise.resolve().then(function(){ console.log('job'); }); setTimeout(function(){ console.log('timer'); }, 10); | t5,d,t10 :: fired1=0;op1=sync;drained2=1;op2=sync+job;fired3=1;op3=sync+job+timer;pending=0/0
timer callback job waits for drain :: timer-microtask :: console.log('sync'); setTimeout(function(){ console.log('timer'); Promise.resolve().then(function(){ console.log('job'); }); }, 0); | t0,d :: fired1=1;op1=sync+timer;drained2=1;op2=sync+timer+job;pending=0/0
```
