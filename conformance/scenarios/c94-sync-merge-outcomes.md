# C94 — Sync merge outcomes

Scenario kind: sync-merge

Oracle: the real `gudea-sync::reconcile` function over real `ChangeRecord`
values. Last-writer-wins uses the `(timestamp, device_id, id)` precedence tuple;
ExplicitConflict reports divergent slots with the LWW winner for reference.
The result is deterministic and replay-idempotent. Every row calls the real
engine API; a wrong expected value is a hard failure. No network, crypto or
persistence is involved — the transport is not used by this decision table.

Table notation:
* `merge-outcome`: `policy;local;remote` →
  `applied=[...];conflicts=[...]`. `policy` is `lww` or `explicit`.
  Each record is `id,coll,key,value,timestamp,device`; records are separated by
  `~` and `-` means no records.

| Section | Property |
|---|---|
| lww | higher precedence wins; ties break by device then id |
| explicit | divergent slots become conflicts; non-conflicting slots still apply |
| identity | collection+key defines a slot; duplicate ids reduce to best |

### lww
Expected result table:
```text
# name :: mode :: input :: expected
empty :: merge-outcome :: lww;-;- :: applied=[];conflicts=[]
local-only :: merge-outcome :: lww;1,settings,a,1,10,dev-a;- :: applied=[1:settings/a=1@10/dev-a];conflicts=[]
newer-remote :: merge-outcome :: lww;1,settings,k,1,10,dev-a;2,settings,k,2,20,dev-b :: applied=[2:settings/k=2@20/dev-b];conflicts=[]
timestamp-tie :: merge-outcome :: lww;1,settings,k,1,20,dev-a;2,settings,k,2,20,dev-b :: applied=[2:settings/k=2@20/dev-b];conflicts=[]
distinct-slots :: merge-outcome :: lww;1,bookmarks,k,1,1,dev-a;2,history,k,2,1,dev-b :: applied=[1:bookmarks/k=1@1/dev-a,2:history/k=2@1/dev-b];conflicts=[]
```
Oracle: a slot present on one side is applied directly; when both sides hold a
record the higher `(timestamp, device_id, id)` tuple wins and no conflict is
reported.
Status: Design complete — machine verified against gudea-sync

### explicit
Expected result table:
```text
# name :: mode :: input :: expected
divergent :: merge-outcome :: explicit;1,settings,k,1,10,dev-a;2,settings,k,2,20,dev-b :: applied=[];conflicts=[settings/k:1|2|2]
identical :: merge-outcome :: explicit;1,settings,k,7,10,dev-a;1,settings,k,7,10,dev-a :: applied=[1:settings/k=7@10/dev-a];conflicts=[]
mixed :: merge-outcome :: explicit;2,settings,a,2,10,dev-a~3,settings,b,3,30,dev-a;4,settings,c,4,40,dev-b~2,settings,a,9,20,dev-b :: applied=[3:settings/b=3@30/dev-a,4:settings/c=4@40/dev-b];conflicts=[settings/a:2|2|2]
```
Oracle: a slot with differing content on both sides is reported with local,
remote and LWW-winner ids; byte-identical records are applied, not reported as
conflicts; other slots are still applied in `(collection, key)` order.
Status: Design complete — machine verified against gudea-sync
