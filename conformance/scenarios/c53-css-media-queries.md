# C53 — CSS: `@media (min-width: …)` queries

Scenario kind: css

Oracle: for the documented subset, a `@media` at-rule's prelude and nested rule list are parsed and serialized by `gudea-css` with an exact parse → serialize → parse → serialize fixed point. The `shape` rows inspect the AST directly: `@media[prelude]{n}` where `n` is the number of nested rules. `min-width` conditions are evaluated by `gudea-engine::media::matches_media_query_list` against a caller-supplied `Viewport`.

| Scenario | Engine API | Verified |
|---|---|---|
| media-at-rule-serialization | `parse_stylesheet` + `to_css` + fixed point | yes |
| media-ast-shape-table | at-rule AST shape | yes |
| min-width-condition-table | `parse_media_query_list_from_str` + `matches_media_query_list` | yes |

### media-at-rule-serialization
Input (CSS):
```css
@media (min-width: 600px) { .card { display: flex } }
```
Expected serialization (the fixed point):
```css
@media (min-width: 600px) { .card { display: flex } }
```
Expected result table:
```text
# name :: mode :: input :: expected
min-width-only :: serialization :: @media (min-width: 600px) { a { color: red } } :: @media (min-width: 600px) { a { color: red } }
min-width-and-media :: serialization :: @media screen and (min-width: 600px) { a { color: red } } :: @media screen and (min-width: 600px) { a { color: red } }
empty-media-block :: serialization :: @media (min-width: 0px) { } :: @media (min-width: 0px) { }
```
Oracle: `to_css()` output must equal the stated string; re-parsing it must give zero errors and the identical string. No media condition is evaluated — the block is stored as a nested rule list.
Status: Design complete — machine verified against gudea-css

### media-ast-shape-table
Expected result table (name :: mode :: CSS input :: expected AST shape):
```text
one-nested-rule :: shape :: @media (min-width: 600px) { a { color: red } } :: @media[(min-width: 600px)]{1}
two-nested-rules :: shape :: @media (min-width: 600px) { a { color: red } b { margin: 0 } } :: @media[(min-width: 600px)]{2}
nested-custom-property :: shape :: @media (min-width: 800px) { :root { --cols: 3 } } :: @media[(min-width: 800px)]{1}
two-breakpoints :: shape :: @media (min-width: 400px) { a { color: red } } @media (min-width: 900px) { b { color: blue } } :: @media[(min-width: 400px)]{1} @media[(min-width: 900px)]{1}
```
Oracle: the shape string is `@media[<verbatim prelude>]{<nested rule count>}` per top-level at-rule. This verifies that each breakpoint becomes its own nested rule list and that the prelude is preserved, without claiming evaluation.
Status: Design complete — machine verified against gudea-css

### min-width-condition-table
Expected result table (name :: mode :: `query=...;width=...;height=...;dpr=...` :: expected match):
```text
# name :: mode :: input :: expected applies
narrow :: eval-media :: query=(min-width: 600px);width=599;height=800;dpr=1 :: false
exact :: eval-media :: query=(min-width: 600px);width=600;height=800;dpr=1 :: true
wide :: eval-media :: query=(min-width: 600px);width=1000;height=800;dpr=1 :: true
screen-and-width :: eval-media :: query=screen and (min-width: 600px);width=600;height=800;dpr=1 :: true
print-and-width :: eval-media :: query=print and (min-width: 600px);width=600;height=800;dpr=1 :: false
```
Oracle: the query prelude is parsed by `gudea_css::media::parse_media_query_list_from_str` and evaluated by `gudea_engine::media::matches_media_query_list`. `(min-width: W)` is true iff viewport width ≥ W (inclusive at the boundary); `screen` and `all` match, `print` does not.
Status: Design complete — machine verified against gudea-css + gudea-engine
