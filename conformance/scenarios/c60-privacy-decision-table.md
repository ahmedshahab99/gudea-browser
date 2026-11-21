# C60 — Privacy Shield: request decision table

Scenario kind: privacy

Oracle: the real `gudea-privacy` matcher. Each `decision` row is
`name :: decision :: rules;url;type;page :: expected`, where rules are separated
by ` + ` and the four input fields by `;`. The harness compiles the rule list
with `RuleSet::from_text`, builds a `Request::from_url` with the stated resource
type and page host, and compares the exact decision digest
`Action/Reason/matched-rule-id` (`none` when no rule fired). Every row is a hard
check. Only the documented filter-rule subset is used; no EasyList compatibility
is claimed.

| Scenario | Precedence / matching rule |
|---|---|
| plain-substring | literal pattern anywhere in the URL |
| domain-anchor | subdomain matching, no lookalike matches |
| exception-and-important | `@@` beats plain blocks; `$important` beats `@@` |
| typed-and-party-options | `$script,~image`, `$third-party` |

### plain-substring-and-domain-anchor
Expected result table:
```text
# name :: mode :: input :: expected decision
substring-hit :: decision :: /banner/;https://x.test/a/banner/1.js;script;x.test :: Block/Blocked/0
domain-root :: decision :: ||example.com^;http://example.com/x.js;script;example.com :: Block/Blocked/0
domain-subdomain :: decision :: ||example.com^;http://sub.example.com/x.js;script;example.com :: Block/Blocked/0
domain-lookalike :: decision :: ||example.com^;http://example.company/x.js;script;example.com :: Allow/AllowedNoMatch/none
no-match :: decision :: ||ads.test^;http://x.test/app.js;script;x.test :: Allow/AllowedNoMatch/none
```
Oracle: a plain rule matches a URL substring; `||host^` matches the host itself and any subdomain at a label boundary, never a lookalike such as `example.company`; a request with no matching rule is allowed with `AllowedNoMatch` and no matched id.
Status: Design complete — machine verified against gudea-privacy

### precedence
Expected result table:
```text
# name :: mode :: input :: expected decision
exception-beats-block :: decision :: /ads/ + @@||ok.example.com/ads/;http://ok.example.com/ads/1.js;script;ok.example.com :: Allow/AllowedByException/1
plain-block-with-exception-present :: decision :: /ads/ + @@||ok.example.com/ads/;http://x.test/ads/1.js;script;x.test :: Block/Blocked/0
important-beats-exception :: decision :: @@/ads/ + /ads/$important;http://x.test/ads/1.js;script;x.test :: Block/BlockedImportant/1
```
Oracle: precedence is `$important` block → `@@` exception → plain block → no match. The lowest matching rule id wins within a class, and the chosen rule's source text is reported by the engine (id checked here).
Status: Design complete — machine verified against gudea-privacy

### typed-and-party-options
Expected result table:
```text
# name :: mode :: input :: expected decision
type-script-blocked :: decision :: /tracker/$script,~image;http://x.test/tracker/1;script;x.test :: Block/Blocked/0
type-image-excluded :: decision :: /tracker/$script,~image;http://x.test/tracker/1;image;x.test :: Allow/AllowedNoMatch/none
third-party-blocked :: decision :: /pixel/$third-party;http://t.test/pixel/1;image;x.test :: Block/Blocked/0
first-party-allowed :: decision :: /pixel/$third-party;http://x.test/pixel/1;image;x.test :: Allow/AllowedNoMatch/none
```
Oracle: positive type options restrict matches to those types and `~type` excludes them; `$third-party` uses the documented last-two-label registrable-domain approximation, so `t.test` vs `x.test` is third-party while `x.test` vs `x.test` is first-party.
Status: Design complete — machine verified against gudea-privacy
