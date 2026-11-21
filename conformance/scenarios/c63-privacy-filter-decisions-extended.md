# C63 — Privacy Shield: extended request decision table

Scenario kind: privacy

Oracle: the real `gudea-privacy` matcher, using the same `decision` mode as C60.
Each row is `name :: decision :: rules;url;type;page :: expected`, where rules
are joined by ` + `. The harness compiles the list with `RuleSet::from_text`,
builds `Request::from_url`, and compares the exact decision digest
`Action/Reason/matched-rule-id` (`none` when no rule fired). Every row is a hard
check. Only the documented filter-rule subset is claimed.

| Section | Decision property |
|---|---|
| precedence | exact ordering of important, exception, plain block and no-match |
| typed-options | positive and negated resource-type options |
| party-options | first-party vs third-party requests |

### precedence
Expected result table:
```text
# name :: mode :: input :: expected
exception-beats-block :: decision :: /ads/ + @@||ok.example.com/ads/;http://ok.example.com/ads/1.js;script;ok.example.com :: Allow/AllowedByException/1
exception-does-not-leak :: decision :: /ads/ + @@||ok.example.com/ads/;http://x.test/ads/1.js;script;x.test :: Block/Blocked/0
important-beats-exception :: decision :: @@/ads/ + /ads/$important;http://x.test/ads/1.js;script;x.test :: Block/BlockedImportant/1
lowest-id-in-class :: decision :: /a/ + /a/;http://x.test/a/b;script;x.test :: Block/Blocked/0
second-id-when-first-inapplicable :: decision :: /zzz/ + /a/;http://x.test/a/b;script;x.test :: Block/Blocked/1
no-rules :: decision :: ;http://x.test/a;script;x.test :: Allow/AllowedNoMatch/none
```
Oracle: precedence is `$important` block → `@@` exception → plain block → no
match. Within a class the lowest matching rule id wins. An exception applies
only to URLs it actually matches. An empty rule list allows everything.
Status: Design complete — machine verified against gudea-privacy

### typed-options
Expected result table:
```text
# name :: mode :: input :: expected
script-blocked :: decision :: /tracker/$script,~image;http://x.test/tracker/1;script;x.test :: Block/Blocked/0
image-excluded :: decision :: /tracker/$script,~image;http://x.test/tracker/1;image;x.test :: Allow/AllowedNoMatch/none
stylesheet-excluded :: decision :: /tracker/$script,~image;http://x.test/tracker/1;stylesheet;x.test :: Allow/AllowedNoMatch/none
image-only-hit :: decision :: /pixel/$image;http://x.test/pixel/1;image;x.test :: Block/Blocked/0
image-only-script-miss :: decision :: /pixel/$image;http://x.test/pixel/1;script;x.test :: Allow/AllowedNoMatch/none
```
Oracle: a positive type option restricts a rule to that resource type and a
`~type` option excludes it; a request of any other type is not matched.
Status: Design complete — machine verified against gudea-privacy

### party-options
Expected result table:
```text
# name :: mode :: input :: expected
third-party-blocked :: decision :: /pixel/$third-party;http://t.test/pixel/1;image;x.test :: Block/Blocked/0
first-party-allowed :: decision :: /pixel/$third-party;http://x.test/pixel/1;image;x.test :: Allow/AllowedNoMatch/none
domain-anchor-subdomain :: decision :: ||example.com^;http://sub.example.com/x.js;script;example.com :: Block/Blocked/0
domain-anchor-lookalike :: decision :: ||example.com^;http://example.company/x.js;script;example.com :: Allow/AllowedNoMatch/none
```
Oracle: `$third-party` uses the documented last-two-label registrable-domain
approximation; `t.test` vs `x.test` is third-party, `x.test` vs `x.test` is
first-party. `||host^` matches the host and its subdomains at a label boundary,
never a lookalike such as `example.company`.
Status: Design complete — machine verified against gudea-privacy
