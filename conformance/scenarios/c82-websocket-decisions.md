# C82 — WebSocket frame and URL decision tables

Scenario kind: websocket

Oracle: the real RFC 6455 subset in `gudea_network::websocket` (`parse_websocket_url`,
`encode_client_frame`/`decode_frame`, `is_valid_close_code`) plus the real
privacy/CSP resource classification APIs. Every row calls a real engine API;
a wrong expected value is a hard failure. No socket is opened and no RNG is read
(the mask is injected by the scenario).

Table notation:
* `ws-url`: `url` → `secure/host/host_header/target` or `ERROR:<variant>`.
* `ws-frame`: `opcode;fin;payload;mask(8 hex)` → wire hex, decoded frame, consumed bytes.
* `ws-close-code`: `code` → `true`/`false`.
* `ws-resource-type`: `keyword` → `Variant/keyword` or `none`.
* `ws-csp`: `policy;url;document` → `allow` or `block/<reason>`.

| Section | Property |
|---|---|
| url | only absolute ws/wss URLs are valid; fragments are rejected |
| frames | masked client frames round-trip through strict decoding |
| close-codes | reserved close codes are rejected |
| policy | WebSocket requests classify as connect resources under CSP |

### url
Expected result table:
```text
# name :: mode :: input :: expected
plain-ws :: ws-url :: ws://example.com/chat :: false/example.com/example.com//chat
secure-port-query :: ws-url :: wss://example.com:8443/chat?q=1 :: true/example.com/example.com:8443//chat?q=1
userinfo :: ws-url :: ws://user:pass@example.com/chat :: false/example.com/example.com//chat
fragment :: ws-url :: ws://example.com/chat#f :: ERROR:InvalidUrl("ws://example.com/chat#f")
http-scheme :: ws-url :: http://example.com/chat :: ERROR:UnsupportedScheme("http")
missing-host :: ws-url :: ws:///chat :: ERROR:InvalidUrl("ws:///chat")
```
Oracle: `parse_websocket_url` accepts only `ws://`/`wss://`, rejects fragments,
rejects `http`/`https` as `UnsupportedScheme`, and delegates host/port/target
validation to the HTTP URL parser. The digest is `secure/host/host_header/target`;
because the origin-form `target` itself starts with `/`, the last two separators
appear as `//chat`.
Status: Design complete — machine verified against gudea-network

### frames
Expected result table:
```text
# name :: mode :: input :: expected
text-zero-mask :: ws-frame :: text;true;hi;00000000 :: wire=8182000000006869;frame=true/text/hi;consumed=8
text-fixed-mask :: ws-frame :: text;true;hi;01020304 :: wire=818201020304696b;frame=true/text/hi;consumed=8
ping :: ws-frame :: ping;true;p;ffffffff :: wire=8981ffffffff8f;frame=true/ping/p;consumed=7
fragment :: ws-frame :: text;false;hi;00000000 :: wire=0182000000006869;frame=false/text/hi;consumed=8
```
Oracle: `encode_client_frame` masks with the injected deterministic key and
`decode_frame` requires the MASK bit to be set on the client side, returning the
unmasked payload plus the exact number of consumed wire bytes.
Status: Design complete — machine verified against gudea-network

### close-codes
Expected result table:
```text
# name :: mode :: input :: expected
normal :: ws-close-code :: 1000 :: true
reserved-1005 :: ws-close-code :: 1005 :: false
reserved-1015 :: ws-close-code :: 1015 :: false
private-range :: ws-close-code :: 3000 :: true
too-small :: ws-close-code :: 999 :: false
out-of-range :: ws-close-code :: 5000 :: false
```
Oracle: `is_valid_close_code` rejects the reserved 1005/1005-style codes and
anything outside the RFC 6455 ranges, accepting normal and private-range codes.
Status: Design complete — machine verified against gudea-network

### policy
Expected result table:
```text
# name :: mode :: input :: expected
keyword-websocket :: ws-resource-type :: websocket :: Websocket/websocket
keyword-xhr :: ws-resource-type :: xhr :: Xhr/xhr
keyword-unknown :: ws-resource-type :: nonsense :: none
connect-none :: ws-csp :: connect-src 'none';wss://chat.example.com/s;https://app.example.com :: block/no-match
connect-self :: ws-csp :: connect-src 'self';wss://app.example.com/s;https://app.example.com :: block/no-match
connect-wildcard :: ws-csp :: connect-src *;ws://any.example/s;https://app.example.com :: allow
default-src-none :: ws-csp :: default-src 'none';wss://chat.example.com/s;https://app.example.com :: block/no-match
```
Oracle: `websocket` is a recognized privacy resource keyword; CSP checks
WebSocket URLs under `connect-src` (falling back to `default-src`), where `'none'`
blocks and `*` allows. `'self'` is scheme-sensitive, so a `wss://` URL does not
match an `https://` document origin — the `connect-self` row records that.
Status: Design complete — machine verified against gudea-privacy and gudea-security
