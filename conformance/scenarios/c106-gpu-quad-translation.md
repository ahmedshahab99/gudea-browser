# c106 — GPU quad translation

Scenario kind: gpu-quad

The `quad-translate` mode builds a real `gudea_renderer::DisplayList` from the
scenario commands and lowers it with `translate_to_quads`. Every emitted quad's
kind, device rect, straight colour, combined alpha and scissor are reported.
The oracle therefore distinguishes a solid draw from a group-marker, gradient,
shadow or textured quad — no command is silently assumed to have lowered.

## Solid and stateful translation

### Fills, layers, clips and transforms

Status: verified — real `translate_to_quads` oracle

Result table:

```
single fill :: quad-translate :: 100x100|fill=10,20,30,40,255,0,0,255 :: count=1;quads=Solid/10/20/30/40/255,0,0,255/1/none
layer opacity :: quad-translate :: 100x100|layer=0.5;fill=10,20,30,40,255,0,0,255;unlayer :: count=3;quads=GroupBegin/0/0/100/100/0,0,0,0/0.5/none;Solid/10/20/30/40/255,0,0,255/1/none;GroupEnd/0/0/100/100/0,0,0,0/0.5/none
nested layer opacity stays per-draw :: quad-translate :: 100x100|layer=0.5;layer=0.4;fill=10,20,30,40,255,0,0,255;unlayer;unlayer :: count=5;quads=GroupBegin/0/0/100/100/0,0,0,0/0.5/none;GroupBegin/0/0/100/100/0,0,0,0/0.4/none;Solid/10/20/30/40/255,0,0,255/1/none;GroupEnd/0/0/100/100/0,0,0,0/0.4/none;GroupEnd/0/0/100/100/0,0,0,0/0.5/none
clip becomes scissor :: quad-translate :: 100x100|clip=5,5,50,50;fill=10,20,30,40,0,255,0,255;unclip :: count=1;quads=Solid/10/20/30/40/0,255,0,255/1/5,5, 50,50
transform maps rect :: quad-translate :: 100x100|transform=100,50;fill=10,20,30,40,0,0,255,255;untransform :: count=1;quads=Solid/110/70/30/40/0,0,255,255/1/none
```

### Border split and degenerate geometry

Status: verified — real `translate_to_quads` oracle

Result table:

```
border splits into four quads :: quad-translate :: 100x100|border=10,20,40,30,255,0,0,255,5,5,5,5 :: count=4;quads=Solid/10/20/40/5/255,0,0,255/1/none;Solid/10/45/40/5/255,0,0,255/1/none;Solid/10/25/5/20/255,0,0,255/1/none;Solid/45/25/5/20/255,0,0,255/1/none
zero width fill skipped :: quad-translate :: 100x100|fill=10,20,0,40,255,0,0,255 :: count=0;quads=
clip outside surface skips all :: quad-translate :: 100x100|clip=200,200,50,50;fill=10,10,20,20,255,0,0,255;unclip :: count=0;quads=
```

### Gradient, shadow and text lowering

Status: verified — real `translate_to_quads` oracle

Result table:

```
gradient shadow text and fill :: quad-translate :: 100x100|text=1,2;gradient=10,20,30,40;shadow=10,20,30,40,5,5;fill=1,1,10,10,255,255,255,255 :: count=3;quads=Gradient/10/20/30/40/255,255,255,255/1/none;Shadow/14/24/32/42/0,0,0,255/1/none;Solid/1/1/10/10/255,255,255,255/1/none
```
