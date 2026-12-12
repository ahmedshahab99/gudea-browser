# c107 — MessagePort scheduling

Scenario kind: message-port

A MessagePort scheduling oracle needs a real `MessageChannel` / `MessagePort`
pair whose queued messages move only on a host-driven pump. The API has landed
in `gudea-webapi` (`WorkerScheduler::pump_messages`, `port_pending`,
`port_started`, `port_closed`, `port_peer`): two linked ports per channel,
FIFO queues that drain only when the embedder pumps and only on ports that
are started and have an `onmessage` handler. All rows below run the script
against a real `WebRuntime` with `WorkerScheduler` bindings and pin the
post-eval port state, the `pump_messages()` delivery counts, and the console
state — where a script needs to observe delivered messages, it logs the
handler-collected array from a *second* eval after the pump (delivered
handlers run during the pump, never during the posting script).

## Port message queue scheduling

### FIFO delivery on started ports

Status: verified — real `MessageChannel`/`MessagePort` + `pump_messages` oracle (`message-port` mode)

Result table:

```
fifo on started port :: message-port :: var ch = new MessageChannel(); var got = []; ch.port2.onmessage = function(e){ got.push(e.data); }; ch.port1.postMessage('a'); ch.port1.postMessage('b'); ch.port1.postMessage('c'); | 1 :: count=2;peer=Some(1);started=false/true;before=0/3;pumps=3;after=0/0;console=-
never-started port stays queued :: message-port :: var ch = new MessageChannel(); var got = []; ch.port1.postMessage('a'); ch.port1.postMessage('b'); | 1 :: count=2;peer=Some(1);started=false/false;before=0/2;pumps=0;after=0/2;console=-
bidirectional fifo per port :: message-port :: var ch = new MessageChannel(); var g1 = [], g2 = []; ch.port1.onmessage = function(e){ g1.push(e.data); }; ch.port2.onmessage = function(e){ g2.push(e.data); }; ch.port1.postMessage(1); ch.port2.postMessage(2); ch.port1.postMessage(3); | 1 :: count=2;peer=Some(1);started=true/true;before=1/2;pumps=3;after=0/0;console=-
```

### Closing and transfer basics

Status: verified — real `close()` / transfer-list oracle (`message-port` mode)

`close()` on a port drops its own queue and stops delivery on it; posting from
the peer of a closed port, or to a closed port itself, throws a `TypeError`.
A port may be transferred only through a named handle (`"port:N"`, from
`port.name`) listed in the second `postMessage` argument: the sender's
wrapper is detached (every method then throws), there are no transferable
`ArrayBuffer`s in this engine, and the receiver gets a fresh live wrapper
that is reference-identical in `event.data` and `event.ports`. The digest
reports port-introspection state, pump counts and the console state; because
an eval error stops the row, the close/transfer error strings are pinned by
the engine-level tests in `crates/gudea-webapi/tests/async_ordering_tests.rs`
rather than by a table row here.

Result table:

```
close clears own queue :: message-port :: var ch = new MessageChannel(); var got = []; ch.port1.postMessage(1); ch.port2.onmessage = function(e){ got.push(e.data); }; ch.port2.close(); | 1 :: count=2;peer=Some(1);started=false/true;before=0/0;pumps=0;after=0/0;console=-
close inside handler stops later messages :: message-port :: var ch = new MessageChannel(); var got = []; ch.port2.onmessage = function(e){ got.push(e.data); if (e.data === 1) { ch.port2.close(); } }; ch.port1.postMessage(1); ch.port1.postMessage(2); | 1 :: count=2;peer=Some(1);started=false/true;before=0/2;pumps=1;after=0/0;console=-
transfer rebuilds a live port :: message-port :: var a = new MessageChannel(); var b = new MessageChannel(); var got = null; a.port2.onmessage = function(e){ got = e; }; a.port1.postMessage({ p: b.port2 }, [b.port2.name]); | 1 :: count=4;peer=Some(1);started=false/true;before=0/1;pumps=1;after=0/0;console=-
```
