# C61 — HTTPS-first navigation decisions (pure data table)

Scenario kind: https-first

Oracle: the real `gudea_network::https_first` decision functions. Every row in
the result tables is executed against the engine; a wrong expected value is a
hard failure. No network I/O, clock or TLS handshake is involved — `decide` is
pure. `rewrite_to_https` and `is_local_host` are pure too.

Table notation: `name :: mode :: input :: expected`. Fields contain no `::`
(the harness' row separator); note that bracketed IPv6 literals therefore do
not appear in these tables (they are covered by the engine's own unit tests).
A `decision` input is `mode;url;attempt`; the expected digest is
`Action/Reason` using the engine enum names. Modes are `disabled`, `optional`,
`always`; attempts are `initial`, `connect-failed`, `non-connect-failure`.

| Section | Decision property |
|---|---|
| mode-attempt-table | the full 3x3 mode x attempt table for a remote http URL |
| exemptions | explicit https, loopback and non-HTTP schemes |
| pure-helpers | URL rewriting and local-host classification |

### mode-attempt-table
Expected result table:
```text
# name :: mode :: input :: expected
disabled-initial :: https-decision :: disabled;http://example.com/a?b=1#frag;initial :: Http/PolicyDisabled
disabled-connect :: https-decision :: disabled;http://example.com/a;connect-failed :: Http/PolicyDisabled
disabled-nonconnect :: https-decision :: disabled;http://example.com/a;non-connect-failure :: Http/PolicyDisabled
optional-initial :: https-decision :: optional;http://example.com/a;initial :: Https/Upgrade
optional-connect :: https-decision :: optional;http://example.com/a;connect-failed :: Http/ConnectFailureFallback
optional-nonconnect :: https-decision :: optional;http://example.com/a;non-connect-failure :: FailClosed/NoFallback
always-initial :: https-decision :: always;http://example.com/a;initial :: Https/Upgrade
always-connect :: https-decision :: always;http://example.com/a;connect-failed :: FailClosed/NoFallback
always-nonconnect :: https-decision :: always;http://example.com/a;non-connect-failure :: FailClosed/NoFallback
```
Oracle: Disabled never upgrades or falls back. Optional upgrades the first
attempt and falls back to http **only** after a connect failure; a post-connect
failure fails closed. Always upgrades and never falls back.
Status: Design complete — machine verified against gudea-network

### exemptions
Expected result table:
```text
# name :: mode :: input :: expected
explicit-https-never-downgraded :: https-decision :: always;https://example.com/a;connect-failed :: Https/AlreadySecure
explicit-https-optional :: https-decision :: optional;https://example.com/a;non-connect-failure :: Https/AlreadySecure
localhost :: https-decision :: always;http://localhost:8080/a;initial :: Http/LocalhostExempt
localhost-case :: https-decision :: always;http://LOCALHOST:8080/a;initial :: Http/LocalhostExempt
localhost-subdomain :: https-decision :: optional;http://api.localhost/x;initial :: Http/LocalhostExempt
loopback-ip :: https-decision :: always;http://127.0.0.1/x;initial :: Http/LocalhostExempt
loopback-ip-port :: https-decision :: always;http://127.10.0.1:9/x;initial :: Http/LocalhostExempt
userinfo-localhost :: https-decision :: always;http://user:pass@localhost:8080/x;initial :: Http/LocalhostExempt
lookalike-not-exempt :: https-decision :: always;http://localhost.example.com/x;initial :: Https/Upgrade
lookalike-notlocalhost :: https-decision :: always;http://notlocalhost/x;initial :: Https/Upgrade
ftp-scheme :: https-decision :: always;ftp://example.com/a;initial :: Unchanged/UnsupportedScheme
data-scheme :: https-decision :: always;data:text/plain,hi;initial :: Unchanged/UnsupportedScheme
```
Oracle: scheme, explicit https, and loopback exemptions are evaluated **before**
the mode, so they hold in every mode and for every attempt state. Lookalikes
(`localhost.example.com`, `notlocalhost`) are remote hosts and are upgraded.
Status: Design complete — machine verified against gudea-network

### pure-helpers
Expected result table:
```text
# name :: mode :: input :: expected
rewrite-preserves-authority :: https-rewrite :: HTTP://User:pass@Example.COM:8080/a/b?x=1#f :: https://User:pass@Example.COM:8080/a/b?x=1#f
rewrite-plain :: https-rewrite :: http://example.com :: https://example.com
rewrite-https-is-none :: https-rewrite :: https://example.com/a :: none
rewrite-ftp-is-none :: https-rewrite :: ftp://example.com/a :: none
host-uppercase :: local-host :: LOCALHOST :: true
host-subdomain :: local-host :: api.localhost :: true
host-loopback :: local-host :: 127.0.0.1 :: true
host-lookalike :: local-host :: localhost.example.com :: false
host-remote :: local-host :: example.com :: false
```
Oracle: `rewrite_to_https` preserves everything after the scheme byte-for-byte
and returns `None` for non-http schemes. `is_local_host` is ASCII-case
insensitive and recognises `localhost`, `*.localhost` and `127.*` literals;
lookalikes are not loopback.
Status: Design complete — machine verified against gudea-network
