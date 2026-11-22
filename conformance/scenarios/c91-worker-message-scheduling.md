# C91 — Worker message scheduling

Scenario kind: worker

Oracle: `gudea-webapi`'s `WorkerScheduler`. A worker makes progress **only**
when the host explicitly calls `pump_worker`. Messages are structured-cloned into
bounded inbound/outbound queues; each pump runs the queued `onmessage` handlers
FIFO and delivers replies to the owner. Every row calls real engine APIs; a
wrong expected value is a hard failure. No thread or network is used.

Table notation:
* `worker-flow`: `worker_src|owner_src|posts|pumps` →
  `count=...;steps=...;in=<before>>after;out=<before>;pumps=<id/msgs/replies/steps/terminated>;owner=...;worker=...;inEnd=...;outEnd=...`.
* `worker-limit`: `max_queue;posts` → per-post `ok|full` and the resulting queue length.

The worker script used by every row logs `w:<event>` and replies `r:<event>`;
the owner script sets `onmessage` to log `o:<event>`. Structured cloning turns
the posted strings into objects at the JS boundary, which is why the captured
log shows `[object Object]`.

| Section | Property |
|---|---|
| queues | posts are queued, not executed, until a pump |
| pumping | one pump drains inbound and delivers all replies |
| bounds | the bounded queue rejects overflow rather than dropping data silently |

### queues
Expected result table:
```text
# name :: mode :: input :: expected
no-pump :: worker-flow :: onmessage = function(e) { console.log('w:' + e); postMessage('r:' + e); };|var w = new Worker('worker.js'); w.onmessage = function(e) { console.log('o:' + e); };|a,b|0 :: count=1;steps=1;in=0>2;out=0;pumps=-;owner=-;worker=-;inEnd=2;outEnd=0
one-pump :: worker-flow :: onmessage = function(e) { console.log('w:' + e); postMessage('r:' + e); };|var w = new Worker('worker.js'); w.onmessage = function(e) { console.log('o:' + e); };|a,b|1 :: count=1;steps=1;in=0>2;out=0;pumps=1/2/2/1/false;owner=o:[object Object]+o:[object Object];worker=w:[object Object]+w:[object Object];inEnd=0;outEnd=0
two-pumps :: worker-flow :: onmessage = function(e) { console.log('w:' + e); postMessage('r:' + e); };|var w = new Worker('worker.js'); w.onmessage = function(e) { console.log('o:' + e); };|a,b|2 :: count=1;steps=1;in=0>2;out=0;pumps=1/2/2/1/false;1/0/0/1/false;owner=o:[object Object]+o:[object Object];worker=w:[object Object]+w:[object Object];inEnd=0;outEnd=0
```
Oracle: the first pump runs both handlers and delivers both replies; a second
pump finds the queues empty. The static step count is worker-script data.
Status: Design complete — machine verified against gudea-webapi

### bounds
Expected result table:
```text
# name :: mode :: input :: expected
limit-two :: worker-limit :: 2;a,b,c :: results=ok;ok;full;inbound=2
limit-one :: worker-limit :: 1;a,b,c :: results=ok;full;full;inbound=1
limit-three :: worker-limit :: 3;a :: results=ok;inbound=1
```
Oracle: `enqueue` checks the bound before appending, so an overflowing post is
reported as `full` and the queue never exceeds its limit.
Status: Design complete — machine verified against gudea-webapi
