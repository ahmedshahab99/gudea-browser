# C67 — Float layout geometry

Scenario kind: float

**Verification: machine.** Each row builds a document with real computed
styles (`float: left|right|none`), runs `gudea_layout::layout_document`, and
compares the border box of every item with the expected rectangles below.
The verifier lives in `crates/gudea-tests/tests/support/table.rs`.

| Section | Status |
|---|---|
| float-basic | machine-verified against gudea-layout |

### float-basic
Verification: machine
Oracle: a left-floated item is placed at the inline start of its containing
block and the following content flows beside it; a right-floated item is
placed at the inline end. Rectangles are `x,y,width,height` in CSS px of each
item's border box, measured from the real layout result.
Status: Verified

Expected result table:
```text
# name :: mode :: input :: expected
float-left :: float-geometry :: 200x100|40x30,40x30|float=left :: 0,0,40,30;40,0,40,30
float-right :: float-geometry :: 200x100|40x30,40x30|float=right :: 160,0,40,30;0,0,40,30
```
