# C52 — CSS: custom properties and `var()` fallbacks

Scenario kind: css

Oracle: the real `gudea-css` API — `parse_stylesheet(source)` must report **no** parse errors, `Stylesheet::to_css()` must equal the stated serialization byte-for-byte, and re-parsing that serialization must be an exact fixed point. Declaration rows are checked against the parsed AST: `name|raw-value|custom-or-standard|important`. Custom-property values (including `var()` with a fallback) are preserved verbatim in this milestone; *substitution* of the fallback is checked through `gudea-engine::StyleEngine::compute` on a real DOM with the stylesheet registered.

| Scenario | Engine API | Verified |
|---|---|---|
| custom-property-verbatim-serialization | `parse_stylesheet` + `to_css` + fixed point | yes |
| custom-property-declaration-table | declaration AST digest | yes |
| var-fallback-resolution | `StyleEngine::compute` computed values | yes |

### custom-property-verbatim-serialization
Input (CSS):
```css
:root { --brand: #336699; --space: 1rem; }
.card { color: var(--brand, red); margin: var(--space, 4px); }
```
Expected serialization (the fixed point):
```css
:root { --brand: #336699; --space: 1rem }
.card { color: var(--brand, red); margin: var(--space, 4px) }
```
Expected result table (each row is an independent fixed-point check):
```text
# name :: mode :: input :: expected
root-custom-properties :: serialization :: :root { --brand: #336699; --space: 1rem; } :: :root { --brand: #336699; --space: 1rem }
var-in-declarations :: serialization :: .card { color: var(--brand, red); margin: var(--space, 4px); } :: .card { color: var(--brand, red); margin: var(--space, 4px) }
```
Oracle: `to_css()` output is compared byte-for-byte for the Input block and for every `serialization` row; the second parse must produce no errors and the same serialization.
Status: Design complete — machine verified against gudea-css

### custom-property-declaration-table
Expected result table (name :: mode :: CSS input :: expected declaration digest):
```text
custom-vs-standard :: declarations :: a { --x: var(--y, 2px); color: var(--x, red) !important } :: --x|var(--y, 2px)|custom|normal;color|var(--x, red)|std|important
var-fallback-verbatim :: declarations :: a { padding: var(--gap, 4px 8px); --gap: 2px } :: padding|var(--gap, 4px 8px)|std|normal;--gap|2px|custom|normal
custom-in-media :: declarations :: @media (min-width: 600px) { a { --tone: teal; color: var(--tone, black) } } :: --tone|teal|custom|normal;color|var(--tone, black)|std|normal
```
Oracle: the digest is `name|value_raw|custom-or-std|important` for every declaration in source order, including declarations nested inside `@media`. A custom property is identified by a `--` prefix; its raw value must survive unchanged.
Status: Design complete — machine verified against gudea-css

### var-fallback-resolution
Expected result table (name :: mode :: `css=<stylesheet>|prop=<property>` :: expected computed value):
```text
# name :: mode :: input :: expected computed value
declared-custom :: computed-style :: css=div { --w: 42px; width: var(--w) }|prop=width :: 42px
order-independent :: computed-style :: css=div { width: var(--w); --w: 17px }|prop=width :: 17px
fallback-when-missing :: computed-style :: css=div { width: var(--missing, 15px) }|prop=width :: 15px
undefined-drops :: computed-style :: css=div { width: var(--missing) }|prop=width :: auto
previous-value-falls-through :: computed-style :: css=div { width: 7px; width: var(--missing) }|prop=width :: 7px
nested-and-fallback :: computed-style :: css=div { --a: 10px; --b: var(--a); width: var(--b); height: var(--none, var(--a)) }|prop=height :: 10px
```
Oracle: the harness builds `<html><body><div id="x">`, registers the stylesheet with `StyleEngine`, and compares the exact computed `width`/`height` (`SizeValue` rendered as `Npx`, `N%` or `auto`). A declared custom property substitutes; a missing one uses the `var()` fallback; a missing one with no fallback drops the declaration so the initial/previous value applies; nested references resolve.
Status: Design complete — machine verified against gudea-engine
