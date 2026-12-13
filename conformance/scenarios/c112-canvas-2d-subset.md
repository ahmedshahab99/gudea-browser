# c112 — Canvas 2D subset: recording, raster replay, getImageData, toDataURL

Scenario kind: canvas-2d-subset

Every row below is executed against the real `gudea-webapi` host runtime: the
mode builds the document `html > body > canvas#c`, sizes the canvas backing
store through the reflected `width`/`height` attributes, takes
`getContext('2d')` and issues the operations as **real JavaScript** evaluated by
the engine. The expected value is the engine's own output — the recorded op
list, the replayed RGBA buffer, the `ImageData` it returns, or the PNG data URL
it encodes. Nothing is simulated on the harness side.

## Row DSL

The script modes (`canvas-op`, `canvas-pixel`, `canvas-image-data`,
`canvas-data-url`) consume a small deterministic script:

* `WxH` — first segment: the backing-store size (`300x150` is the element
  default; the oversize row proves the allocator refuses 32767x32767).
* `style=<value>` — `ctx.fillStyle = <value>` (no braces, no quotes: the value
  is the literal serialized-color candidate).
* `fill=<x>,<y>,<w>,<h>` — `ctx.fillRect(...)`; fractional and negative
  arguments are passed through verbatim.
* `clear=<x>,<y>,<w>,<h>` — `ctx.clearRect(...)`.
* `save` / `restore` — `ctx.save()` / `ctx.restore()`.
* `at=<x>,<y>;<x>,<y>` — *pixel mode only, last segment*: raster probe list.
* `get=<x>,<y>,<w>,<h>` — *image-data mode only, last segment*:
  `getImageData` arguments (integers; negatives flip, out-of-bounds is allowed).

`canvas-fill-style` rows instead are just `style|style|...` assignments (no
size prefix) and report `initial=<fillStyle read before any assignment>;after=`
the serialization observed after **each** assignment.

DSL escapes: `\s` is a literal space, `\0` NUL, `\n` newline, `\\` a backslash.
`\s` matters because the corpus row parser trims field ends, so a
whitespace-padded value has to be escaped to survive.

## What each mode asserts, and what it does not

* `canvas-op` reports the canvas size, the op count and one `Op(args)` entry
  per recorded op. A `FillRect` entry carries the paint style captured at fill
  time rendered with its derived `Debug` form — `Color("#ff0000")` for a solid
  serialized color.
  **Honest limit:** this DSL has no transform step, and the digest deliberately
  omits the engine-recorded CTM field. These rows therefore cover the
  identity-CTM recording path only; they are **not** coverage of
  transform-at-paint-time behavior.
* `canvas-pixel` replays the recording to a straight-RGBA buffer and reports
  the exact pixel at each probe (`oob` when the probe is off the backing
  store, `raster=None` when the engine refuses to allocate it). Replay here is
  also under the identity CTM; coverage of the pixel-center coverage rule,
  src-over compositing, `clearRect` erasure and negative-size flipping is
  exactly what the rows below pin.
* `canvas-image-data` reports `dims`/`len` plus every returned channel value,
  and `ERROR:<kind>` for a call that throws (zero width or zero height).
* `canvas-data-url` checks the data-URL MIME prefix, the decoded PNG's byte
  length, its 8 magic bytes, the IHDR dimensions read out of the encoded PNG,
  and the first pixel after decoding that PNG with the real decoder (a full
  encode → decode round-trip through the engine's own stored-format encoder).

## fillStyle serialization

### Assignment serializes, expands short hex and ignores invalid values

Status: verified — real `gudea-webapi` canvas `fillStyle` oracle

Result table:

```
three-digit hex expands to rrggbb :: canvas-fill-style :: #F00 :: initial=#000000;after=#ff0000
four-digit hex expands to rrggbbaa :: canvas-fill-style :: #0f08 :: initial=#000000;after=#00ff0088
six-digit hex lowercases :: canvas-fill-style :: #00FF00 :: initial=#000000;after=#00ff00
surrounding whitespace is trimmed by the parser :: canvas-fill-style :: \s\s#123456\s\s :: initial=#000000;after=#123456
an unparsable assignment is ignored :: canvas-fill-style :: #123456|not-a-color :: initial=#000000;after=#123456,#123456
malformed hex assignments are ignored :: canvas-fill-style :: #123456|#12|#gggggg :: initial=#000000;after=#123456,#123456,#123456
named colors are kept verbatim :: canvas-fill-style :: red :: initial=#000000;after=red
rgb() functional colors are kept verbatim :: canvas-fill-style :: rgb(1, 2, 3) :: initial=#000000;after=rgb(1, 2, 3)
rgba() functional colors are kept verbatim :: canvas-fill-style :: rgba(0, 0, 255, 0.5) :: initial=#000000;after=rgba(0, 0, 255, 0.5)
hsl() is stored verbatim even though replay treats it as transparent :: canvas-fill-style :: hsl(120, 100%, 50%) :: initial=#000000;after=hsl(120, 100%, 50%)
```

## Recorded operations

### Recorded op list captures arguments and the style at call time

`style=` assignments are context state, not ops: they appear only inside the
`FillRect` entry they were in effect for. `save`/`restore` are recorded as ops
(a `restore` on an empty stack is recorded, not rejected).

Status: verified — real `Runtime::canvas_ops_for_test` oracle

Result table:

```
fillRect records args and the style captured at call time :: canvas-op :: 4x3|style=#ff0000|fill=10,20,30,40|style=#00ff00|fill=1.5,2.5,3,4 :: w=4;h=3;ops=2;FillRect(10,20,30,40,Color("#ff0000"));FillRect(1.5,2.5,3,4,Color("#00ff00"))
clearRect records args :: canvas-op :: 4x3|clear=5,6,7,8 :: w=4;h=3;ops=1;ClearRect(5,6,7,8)
zero-size rectangles are still recorded :: canvas-op :: 4x3|fill=0,0,0,0|clear=0,1,2,3 :: w=4;h=3;ops=2;FillRect(0,0,0,0,Color("#000000"));ClearRect(0,1,2,3)
save and restore are recorded as ops :: canvas-op :: 4x3|style=#111111|save|style=#222222|restore :: w=4;h=3;ops=2;Save;Restore
restore on an empty stack is recorded :: canvas-op :: 4x3|restore|style=#aaaaaa :: w=4;h=3;ops=1;Restore
```

## Raster replay

### Replay paints, composites, clears and refuses oversize buffers

The replay buffer is straight RGBA over transparent black. Coverage uses the
pixel-center rule (`0.4..1.6` paints the centers `0.5` and `1.5`), negative
width/height flip the rectangle, and `clearRect` writes transparent black
instead of compositing.

Status: verified — real `Runtime::canvas_rgba_for_test` oracle

Result table:

```
default fillStyle paints an opaque black rect :: canvas-pixel :: 4x3|fill=1,1,2,1|at=1,1;2,1;0,1;1,0;3,1 :: raster=4x3;(1,1)=0,0,0,255;(2,1)=0,0,0,255;(0,1)=0,0,0,0;(1,0)=0,0,0,0;(3,1)=0,0,0,0
a translucent source composites src-over :: canvas-pixel :: 2x1|style=#ff0000|fill=0,0,2,1|style=rgba(0, 0, 255, 0.5)|fill=0,0,1,1|at=0,0;1,0 :: raster=2x1;(0,0)=127,0,128,255;(1,0)=255,0,0,255
named rgb() and short #rgba fill styles reach the raster :: canvas-pixel :: 3x1|style=lime|fill=0,0,1,1|style=rgb(10, 20, 30)|fill=1,0,1,1|style=#0f08|fill=2,0,1,1|at=0,0;1,0;2,0 :: raster=3x1;(0,0)=0,255,0,255;(1,0)=10,20,30,255;(2,0)=0,255,0,136
clearRect erases and a negative width flips :: canvas-pixel :: 4x2|style=red|fill=3,0,-2,1|clear=2,0,1,1|at=1,0;2,0;0,0;3,0 :: raster=4x2;(1,0)=255,0,0,255;(2,0)=0,0,0,0;(0,0)=0,0,0,0;(3,0)=0,0,0,0
a fractional rect uses pixel-center coverage :: canvas-pixel :: 3x1|style=blue|fill=0.4,0,1.2,1|at=0,0;1,0;2,0 :: raster=3x1;(0,0)=0,0,255,255;(1,0)=0,0,255,255;(2,0)=0,0,0,0
hsl() replays as fully transparent :: canvas-pixel :: 1x1|style=hsl(120, 100%, 50%)|fill=0,0,1,1|at=0,0 :: raster=1x1;(0,0)=0,0,0,0
an oversize backing store is refused :: canvas-pixel :: 32767x32767|style=red|fill=0,0,1,1 :: raster=None
```

## getImageData

### getImageData reports dimensions, channels, clipping and throws on zero size

Status: verified — real `CanvasRenderingContext2D.getImageData` oracle

Result table:

```
getImageData reports dims and channels :: canvas-image-data :: 2x1|style=#00ff00|fill=1,0,1,1|get=0,0,2,1 :: dims=2x1;len=8;data=0,0,0,0;0,255,0,255
out-of-bounds reads are transparent :: canvas-image-data :: 2x1|style=blue|fill=0,0,2,1|get=5,5,1,1 :: dims=1x1;len=4;data=0,0,0,0
a negative width flips the source rect :: canvas-image-data :: 2x1|style=blue|fill=0,0,2,1|get=1,0,-2,1 :: dims=2x1;len=8;data=0,0,0,0;0,0,255,255
zero width throws :: canvas-image-data :: 2x1|get=0,0,0,1 :: ERROR:TypeError
zero height throws :: canvas-image-data :: 2x1|get=0,0,1,0 :: ERROR:TypeError
a 2x2 raster round-trips every channel :: canvas-image-data :: 2x2|style=#ff0000|fill=0,0,1,1|style=#0000ff|fill=1,1,1,1|get=0,0,2,2 :: dims=2x2;len=16;data=255,0,0,255;0,0,0,0;0,0,0,0;0,0,255,255
```

## toDataURL

### toDataURL emits a stored-format PNG data URL

The digest pins the MIME prefix, the encoded byte length, the PNG magic bytes,
the IHDR width/height, and the first pixel after decoding the payload back with
the real decoder (so the encoded pixels are checked, not just the header).

Status: verified — real `HTMLCanvasElement.toDataURL` oracle

Result table:

```
toDataURL encodes a one-pixel PNG :: canvas-data-url :: 1x1|style=#ff0000|fill=0,0,1,1 :: prefix=data:image/png;base64;bytes=73;magic=89504e470d0a1a0a;ihdr=1x1;decoded=1x1;px0=255,0,0,255
toDataURL of an unpainted canvas stays transparent :: canvas-data-url :: 2x1 :: prefix=data:image/png;base64;bytes=77;magic=89504e470d0a1a0a;ihdr=2x1;decoded=2x1;px0=0,0,0,0
toDataURL of a two-row canvas keeps the first row :: canvas-data-url :: 3x2|style=#00ff00|fill=0,0,3,1|style=#0000ff|fill=0,1,3,1 :: prefix=data:image/png;base64;bytes=94;magic=89504e470d0a1a0a;ihdr=3x2;decoded=3x2;px0=0,255,0,255
```
