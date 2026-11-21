# C65 — WebAPI deterministic timers (pump-driven)

Scenario kind: webapi-timer

Oracle: a real `gudea_webapi::Runtime` evaluates the script; timers advance
**only** through `Runtime::pump_timers(now)`, in `(due time, insertion order)`
order. There is no wall clock and no background thread. A script error is a
hard failure.

Table notation: `name :: timer :: script|pump1,pump2,... :: initial,fired,pending,console`
* `initial` — pending timers after the script ran.
* `fired` — total callbacks fired across all pumps.
* `pending` — timers still queued after the final pump.
* `console` — captured console lines joined with `+` (`-` when empty).

| Section | Property |
|---|---|
| firing | due-time ordering and negative delays |
| cancellation | `clearTimeout` removes a pending callback |
| state | no timers and newly scheduled timers |

### firing
Expected result table:
```text
# name :: mode :: input :: expected
single-timer :: timer :: setTimeout(() => console.log('tick'), 10)|10 :: 1,1,0,tick
two-ordered :: timer :: setTimeout(() => console.log('late'), 20);setTimeout(() => console.log('early'), 5)|5,20 :: 2,2,0,early+late
same-due-insertion-order :: timer :: setTimeout(() => console.log('a'), 5);setTimeout(() => console.log('b'), 5)|5 :: 2,2,0,a+b
not-due-yet :: timer :: setTimeout(() => console.log('x'), 100)|50 :: 1,0,1,-
negative-delay :: timer :: setTimeout(() => console.log('now'), -5)|0 :: 1,1,0,now
extra-args :: timer :: setTimeout((a, b) => console.log(a + b), 0, 'a', 'b')|0 :: 1,1,0,ab
```
Oracle: a timer fires only when `now >= due`; equal due times fire in insertion
order; a negative delay is clamped to zero; arguments after the delay are
passed to the callback.
Status: Design complete — machine verified against gudea-webapi

### cancellation
Expected result table:
```text
# name :: mode :: input :: expected
cancelled :: timer :: var id = setTimeout(() => console.log('no'), 5);clearTimeout(id)|10 :: 0,0,0,-
cancel-after-other :: timer :: setTimeout(() => console.log('yes'), 5);var id = setTimeout(() => console.log('no'), 7);clearTimeout(id)|5,10 :: 1,1,0,yes
```
Oracle: `clearTimeout` removes the identified callback from the queue
immediately (so it is absent from `initial` too), and no console line is
produced for it.
Status: Design complete — machine verified against gudea-webapi

### state
Expected result table:
```text
# name :: mode :: input :: expected
no-timers :: timer :: var x = 1|10 :: 0,0,0,-
no-pumps :: timer :: setTimeout(() => console.log('x'), 5)| :: 1,0,1,-
nested-timer :: timer :: setTimeout(() => { console.log('outer'); setTimeout(() => console.log('inner'), 5); }, 0)|0,5 :: 1,2,0,outer+inner
```
Oracle: with no pumps nothing fires; a callback may schedule another timer,
which is picked up by a later pump; the reported `fired` total includes it.
Status: Design complete — machine verified against gudea-webapi
