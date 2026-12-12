# c108 — Pagination geometry

Scenario kind: pagination-geometry

The `pagination-geometry` mode lays out block columns at the page content
width with the real `gudea-layout` engine and slices them with
`gudea_layout::paginate` (zero margins). Inputs are
`pageWxpageH|h,h,...|break,...`: block heights in source order and one break
token per block (`n` none, `ba`/`bp`/`bl`/`br` break-before always/page/left/
right, `aa`/`ap`/`al`/`ar` break-after, `ia` break-inside avoid). The digest
reports `pages=<count>;pages_data=` followed by one
`<number>/<blank>/<box-count>/<band-start>-<band-end>` entry per page, in
page order. Blank pages inserted for left/right parity appear with
`blank=true` and an empty band.

## Page-break fragment placement

### Forced and avoid breaks across a paged flow

Status: verified — real `gudea_layout::paginate` oracle

Result table:

```
natural bands split a tall flow :: pagination-geometry :: 200x100|60,60,60|n,n,n :: pages=2;pages_data=1/false/1/0-100;2/false/1/100-180
box taller than a page repeats per band :: pagination-geometry :: 200x100|250|n :: pages=3;pages_data=1/false/1/0-100;2/false/1/100-200;3/false/1/200-250
break-before always forces an early cut :: pagination-geometry :: 200x100|30,30,30|n,ba,n :: pages=2;pages_data=1/false/1/0-30;2/false/1/30-90
break-after always forces an early cut :: pagination-geometry :: 200x100|30,30,30|aa,n,n :: pages=2;pages_data=1/false/1/0-30;2/false/1/30-90
break-before right inserts a blank page for parity :: pagination-geometry :: 200x100|60,60,40|n,br,n :: pages=3;pages_data=1/false/1/0-60;2/true/0/60-60;3/false/1/60-160
break-before left needs no blank when parity matches :: pagination-geometry :: 200x100|60,60,40|n,bl,n :: pages=2;pages_data=1/false/1/0-60;2/false/1/60-160
break-inside avoid moves the cut before the block :: pagination-geometry :: 200x100|60,60,60|n,ia,n :: pages=3;pages_data=1/false/1/0-60;2/false/1/60-160;3/false/1/160-180
multiple forced breaks produce multiple pages :: pagination-geometry :: 200x100|20,20,20,20|n,ba,ba,n :: pages=3;pages_data=1/false/1/0-20;2/false/1/20-40;3/false/1/40-80
```
