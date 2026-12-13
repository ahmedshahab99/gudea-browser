# c113 — `<canvas>` page blit, end to end

Scenario kind: canvas-page-blit

The `canvas-blit` mode runs the **whole browser pipeline**, not a canvas in
isolation: `gudea_browser::render_html_source(html, viewport_width)` parses the
page, runs its inline scripts against the real `gudea-webapi` runtime, lays the
page out with `gudea-layout`, rasterizes every canvas context recording into the
image cache, and paints the page raster with `gudea-renderer`.

## Row DSL

Rows are `<viewportWidth>|<html>`: the viewport width in CSS pixels, then the
complete HTML page on one line (it may contain `|`, the split is on the first
one only). The page must include its own `<script>`; scripts run before layout,
so a script placed after the `<canvas>` can find it with `getElementById`.

## Digest

For the rendered page the digest reports:

* `viewport=` the requested viewport width;
* `raster=WxH` — the real page raster size;
* `content=WxH` — the laid-out content extent (`content_width`/`content_height`);
* `box=x,y,w,h` — the **laid-out border box of the canvas**, read from the real
  layout tree (the first replaced-image box in preorder; none of these pages
  contains an `<img>`, so this is the canvas itself);
* `colors=` — the full distinct-color histogram of the page raster as
  `<rrggbbaa>/<pixel count>` entries in ascending numeric order (an untouched
  page is opaque white `ffffffff`);
* `at=(x,y):<rrggbbaa>` — the exact raster pixel at three coordinates derived
  from that real box: top-left inset `+1,+1`, the box center, and the
  bottom-right inset `-2,-2`. `oob` means the coordinate falls outside the
  raster (a canvas wider than the viewport is clipped).

The colors are 8-digit `rrggbbaa`. Only the **first** replaced-image box is
probed, so the two-canvas row pins the second canvas through the histogram.

## Script-painted canvases

### Painted canvas pixels reach the page raster

Status: verified — real `render_html_source` end-to-end oracle

Result table:

```
a fully painted canvas fills its laid-out box :: canvas-blit :: 100|<html><body><canvas id="cv" width="20" height="10"></canvas><script>var ctx = document.getElementById('cv').getContext('2d'); ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 20, 10);</script></body></html> :: viewport=100;raster=100x20;content=100x20;box=0,0,20,10;colors=ff0000ff/200,ffffffff/1800;at=(1,1):ff0000ff;at=(10,5):ff0000ff;at=(18,8):ff0000ff
a partial paint leaves the page background visible :: canvas-blit :: 100|<html><body><canvas id="cv" width="20" height="10"></canvas><script>var ctx = document.getElementById('cv').getContext('2d'); ctx.fillStyle = '#0000ff'; ctx.fillRect(0, 0, 10, 10);</script></body></html> :: viewport=100;raster=100x20;content=100x20;box=0,0,20,10;colors=0000ffff/100,ffffffff/1900;at=(1,1):0000ffff;at=(10,5):ffffffff;at=(18,8):ffffffff
clearRect erases the paint back to the page background :: canvas-blit :: 100|<html><body><canvas id="cv" width="20" height="10"></canvas><script>var ctx = document.getElementById('cv').getContext('2d'); ctx.fillStyle = '#00ff00'; ctx.fillRect(0, 0, 20, 10); ctx.clearRect(0, 0, 20, 10);</script></body></html> :: viewport=100;raster=100x20;content=100x20;box=0,0,20,10;colors=ffffffff/2000;at=(1,1):ffffffff;at=(10,5):ffffffff;at=(18,8):ffffffff
two canvases paint independently :: canvas-blit :: 100|<html><body><canvas id="a" width="10" height="10"></canvas><canvas id="b" width="10" height="10"></canvas><script>var ca = document.getElementById('a').getContext('2d'); ca.fillStyle = '#ff0000'; ca.fillRect(0, 0, 10, 10); var cb = document.getElementById('b').getContext('2d'); cb.fillStyle = '#0000ff'; cb.fillRect(0, 0, 10, 10);</script></body></html> :: viewport=100;raster=100x20;content=100x20;box=0,0,10,10;colors=0000ffff/100,ff0000ff/100,ffffffff/1800;at=(1,1):ff0000ff;at=(5,5):ff0000ff;at=(8,8):ff0000ff
```

## Untouched canvases and intrinsic sizing

### A context-less canvas paints nothing and keeps its intrinsic box

A canvas with no 2d context never receives a bitmap, so the renderer paints
nothing there (the page background shows through). It is **not** the broken
`<img>` placeholder, and its laid-out box still uses the intrinsic size the
`width`/`height` attributes imply, defaulting to 300x150.

Status: verified — real `render_html_source` end-to-end oracle

Result table:

```
a bare canvas stays transparent and keeps its box :: canvas-blit :: 100|<html><body><canvas width="20" height="10"></canvas></body></html> :: viewport=100;raster=100x20;content=100x20;box=0,0,20,10;colors=ffffffff/2000;at=(1,1):ffffffff;at=(10,5):ffffffff;at=(18,8):ffffffff
the default intrinsic canvas size is 300x150 and is clipped by the viewport :: canvas-blit :: 100|<html><body><canvas></canvas></body></html> :: viewport=100;raster=100x150;content=300x150;box=0,0,300,150;colors=ffffffff/15000;at=(1,1):ffffffff;at=(150,75):oob;at=(298,148):oob
```
