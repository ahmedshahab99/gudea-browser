# c104 — HTTP/2 fetch decisions

Scenario kind: h2-fetch

Every row below calls the real `gudea_network::h2` codec / negotiated-settings
/ connection state machine with an injected in-memory `Read + Write` byte pipe.
No socket is opened and no result is mocked.

## Strict frame decode decisions

The `h2-frame` mode decodes a raw wire frame with `decode_frame`, then
re-encodes the decoded `Frame` to prove a lossless round trip. The oracle
covers both accepted frames and typed rejection reasons.

### Frame codec accepts well-formed frames

Status: verified — real `decode_frame` / `Frame::encode` oracle

Result table:

```
DATA with END_STREAM :: h2-frame :: 0000020001000000016869 :: type=DATA;sid=1;len=2;used=11;roundtrip=true
PING on connection :: h2-frame :: 0000080600000000000000000000000000 :: type=PING;sid=0;len=8;used=17;roundtrip=true
empty SETTINGS :: h2-frame :: 000000040000000000 :: type=SETTINGS;sid=0;len=0;used=9;roundtrip=true
```

### Frame codec rejects malformed frames

Status: verified — real typed `H2Error` oracle

Result table:

```
truncated header :: h2-frame :: 0000 :: ERROR:TruncatedFrameHeader { available: 2 }
payload above limit :: h2-frame :: 004001000000000001 :: ERROR:PayloadTooLarge { len: 16385, limit: 16384 }
bad SETTINGS length :: h2-frame :: 000003040000000000000000 :: ERROR:InvalidSettingsLength(3)
zero WINDOW_UPDATE increment :: h2-frame :: 00000408000000000100000000 :: ERROR:ZeroWindowUpdateIncrement
```

## Peer SETTINGS negotiation

The `h2-settings` mode builds real SETTINGS frames and applies them through
`PeerSettings::apply_frame`, reporting the negotiated values (or a typed
error for an out-of-range setting).

### SETTINGS apply in order

Status: verified — real `PeerSettings::apply_frame` oracle

Result table:

```
defaults :: h2-settings :: - :: table=0;streams=-;window=65535;frame=16384;entries=0
three settings :: h2-settings :: initial-window=32768,max-frame=32768,max-streams=10 :: table=0;streams=10;window=32768;frame=32768;entries=3
header table size :: h2-settings :: header-table=4096,enable-push=1 :: table=4096;streams=-;window=65535;frame=16384;entries=2
invalid max frame :: h2-settings :: max-frame=100 :: ERROR:InvalidSettingValue { id: 5, value: 100 }
```

## Connection fetch flow

The `h2-fetch` mode drives `H2Connection::handshake` → `await_settings` →
`send_get` → `receive_response` over a deterministic injected byte pipe and
reports each state transition plus the assembled response.

### GET responses assemble correctly

Status: verified — real `H2Connection` state machine oracle

Result table:

```
200 with body :: h2-fetch :: 200|hello|- :: fresh=Fresh;hs=HandshakeSent;settings=Ready;sid=1;status=200;body=hello;headers=:status=200;final=Ready
404 with header :: h2-fetch :: 404|not found|content-type=text/plain :: fresh=Fresh;hs=HandshakeSent;settings=Ready;sid=1;status=404;body=not found;headers=:status=404,content-type=text/plain;final=Ready
204 empty body :: h2-fetch :: 204|-|x-demo=1 :: fresh=Fresh;hs=HandshakeSent;settings=Ready;sid=1;status=204;body=;headers=:status=204,x-demo=1;final=Ready
```
