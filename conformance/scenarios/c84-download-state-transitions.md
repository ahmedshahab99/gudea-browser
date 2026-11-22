# C84 — Download state transitions

Scenario kind: download

Oracle: the real in-memory download store in `gudea_storage::downloads`.
`Downloads::private()` performs no filesystem writes, so every row is
deterministic. Each row starts one download and applies the listed operations;
a wrong expected value is a hard failure.

Table notation:
* `download-transition`: `total;op,op,…` → results joined with `;`.
  Ops: `progress(n)`, `total(n)`, `complete`, `cancel`, `fail`, `state`, `count`.
  `state` renders `state=<State>/<received>/<total>`.

| Section | Property |
|---|---|
| legal | InProgress → Complete/Cancelled/Failed is accepted |
| terminal | no further transition is legal from a terminal state |
| progress | byte totals are bounded and observable |

### legal
Expected result table:
```text
# name :: mode :: input :: expected
complete :: download-transition :: 100;state,complete,state :: state=InProgress/0/100;complete=ok;state=Complete/0/100
cancel :: download-transition :: 100;cancel,state :: cancel=ok;state=Cancelled/0/100
fail :: download-transition :: 100;fail,state :: fail=ok;state=Failed/0/100
count :: download-transition :: 0;state,count :: state=InProgress/0/0;count=1
```
Oracle: `start` creates an `InProgress` record; each terminal transition is
accepted exactly once and `count` reports the number of records.
Status: Design complete — machine verified against gudea-storage

### terminal
Expected result table:
```text
# name :: mode :: input :: expected
complete-twice :: download-transition :: 100;complete,complete,state :: complete=ok;complete=err/invalid-input;state=Complete/0/100
cancel-then-progress :: download-transition :: 100;cancel,progress(1),state :: cancel=ok;progress=err/invalid-input;state=Cancelled/0/100
fail-then-total :: download-transition :: 100;fail,total(50),state :: fail=ok;total=err/invalid-input;state=Failed/0/100
```
Oracle: `complete`/`cancel`/`fail`, `progress` and `set_total` are legal only in
`InProgress`; a terminal record rejects every mutation with `InvalidInput`.
Status: Design complete — machine verified against gudea-storage

### progress
Expected result table:
```text
# name :: mode :: input :: expected
progress-ok :: download-transition :: 100;progress(40),state :: progress=ok;state=InProgress/40/100
over-total :: download-transition :: 100;progress(101),state :: progress=err/invalid-input;state=InProgress/0/100
set-total :: download-transition :: 0;total(50),progress(50),complete,state :: total=ok;progress=ok;complete=ok;state=Complete/50/50
```
Oracle: progress cannot exceed a known total; `set_total` is allowed while the
record is in progress and the final state keeps the last observed byte counts.
Status: Design complete — machine verified against gudea-storage
