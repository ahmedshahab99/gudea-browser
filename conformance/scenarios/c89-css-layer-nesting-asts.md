# C89 — CSS @layer and nesting ASTs

Scenario kind: css-layer

Oracle: the real `gudea-css` `@layer` prelude parser (`parse_layer_prelude_from_str`),
`Stylesheet::layer_order` and the selector AST with its `&` nesting selector and
`specificity_with_parent`. Cascade priority is deliberately not applied — these
are structured AST decisions. A wrong expected value is a hard failure.

Table notation:
* `layer-prelude`: `prelude;statement|block` → the structured prelude or a typed
  parse error with byte offset.
* `layer-order`: `css` → layer names in first-appearance source order.
* `nesting`: `child|parent` → whether the child AST contains `&`, plus the
  specificity computed with the parent substituted for `&`.

| Section | Property |
|---|---|
| prelude | statement vs block, anonymous blocks, malformed preludes |
| order | first appearance wins; repeated names do not move a layer |
| nesting | `&` is an AST node and inherits parent specificity |

### layer-prelude
Expected result table:
```text
# name :: mode :: input :: expected
statement-list :: layer-prelude :: a, b, c;statement :: Statement[a, b, c]
statement-whitespace :: layer-prelude ::   reset  ,  theme ;statement :: Statement[reset, theme]
named-block :: layer-prelude :: theme;block :: Block(theme)
anonymous-block :: layer-prelude :: ;block :: Block(anonymous)
empty-statement :: layer-prelude :: ;statement :: ERROR@0:expected at least one layer name in @layer statement
trailing-comma :: layer-prelude :: a,;statement :: ERROR@2:expected a layer name after ','
two-names-block :: layer-prelude :: a b;block :: ERROR@2:expected an identifier in @layer prelude
leading-digit :: layer-prelude :: 1a;statement :: ERROR@0:expected an identifier in @layer prelude
```
Oracle: a statement requires at least one identifier; a block accepts zero or
one; anything else is rejected with the token's absolute byte offset.
Status: Design complete — machine verified against gudea-css

### layer-order
Expected result table:
```text
# name :: mode :: input :: expected
mixed-forms :: layer-order :: @layer a, b; @layer c { } @layer theme { } :: a,b,c,theme
four-layers :: layer-order :: @layer reset; @layer base { } @layer components { } @layer utilities { } :: reset,base,components,utilities
anonymous-omitted :: layer-order :: @layer { } a { color: red } :: none
no-layers :: layer-order :: a { color: red } :: none
repeats :: layer-order :: @layer a, b; @layer b, c; :: a,b,c
```
Oracle: `layer_order` walks the AST in source order and records each name once;
anonymous layers have no name and are omitted.
Status: Design complete — machine verified against gudea-css

### nesting
Expected result table:
```text
# name :: mode :: input :: expected
nested-hover :: nesting :: &:hover|.card :: nesting=yes;specificity=0,2,0
nested-descendant :: nesting :: & .child|#app :: nesting=yes;specificity=1,1,0
plain :: nesting :: .plain|div :: nesting=no;specificity=0,1,0
bare-amp :: nesting :: &|#a.b :: nesting=yes;specificity=1,1,0
```
Oracle: `&` is a real `SimpleSelector::Nesting` node; `specificity_with_parent`
substitutes the enclosing rule's specificity, so `&:hover` under `.card` is
`(0,2,0)` (`.card` + `:hover`).
Status: Design complete — machine verified against gudea-css
