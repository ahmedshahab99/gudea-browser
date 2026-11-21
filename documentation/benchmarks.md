# Benchmark harness (`gudea-bench`)

**Status: Implemented and tested.** The harness lives in the `benchmarks/`
workspace member and is built as `gudea-bench`. It is the only source of
performance numbers in this repository.

## Honesty rules

1. Every duration printed is obtained from `std::time::Instant` around a real
   call into an engine crate **during the current run**.
2. The repository cites **no** benchmark numbers. Nothing is cached,
   interpolated, or carried over from a previous run.
3. Work-unit counts (nodes, declarations, boxes, pixels, result characters)
   are returned by the measured call itself; they are never guessed.
4. Memory/RSS measurement is **not available std-only** and is explicitly
   reported as *not measured*. No estimate is printed in its place.
5. Generated inputs are deterministic functions of `--profile`; the harness
   reports the **actual byte length** of each input it fed to the engine.

## Running

```console
cargo bench -p gudea-benchmarks -- --iterations 10
cargo run -p gudea-benchmarks --bin gudea-bench -- --profile medium --iterations 10
cargo run -p gudea-benchmarks --bin gudea-bench -- --stage layout --json
```

Options:

| Flag | Meaning |
| --- | --- |
| `-p, --profile small\|medium\|large` | Generated input size (default `small`) |
| `-s, --stage ID` | Measure only one stage |
| `-n, --iterations N` | Measured iterations per stage, 1..=1000 (default 5) |
| `-f, --input FILE` | Use `FILE` as the HTML-parse input instead of generated HTML |
| `--width N` | Layout/render viewport width in CSS px (default 1280) |
| `--json` | Emit a machine-readable report |
| `-h, --help` | Print usage and the stage list |

## Stages

| ID | What is timed | Reported work unit |
| --- | --- | --- |
| `html-parse` | `gudea_html::parse` (tokenize + tree build) | nodes in the parsed tree |
| `css-parse` | `gudea_css::parse_stylesheet` | declarations parsed |
| `style-compute` | selector match + cascade + compute per element | computed styles |
| `layout` | box-tree build + block/inline layout | layout boxes |
| `render` | display-list build + software raster | rasterized pixels |
| `js-fib` | `gudea_javascript::eval_program(gen_js_fib)` | result characters |
| `js-loop` | counted arithmetic loop in JS | result characters |
| `js-concat` | string concatenation loop in JS | result characters |
| `style-media-vars` | media-query evaluation + `var()` style computation | computed styles |
| `layout-flex` | flexbox container layout | layout boxes |
| `layout-float` | float placement + `clear` | layout boxes |
| `layout-grid` | grid container layout | layout boxes |
| `js-builtins` | Array/String builtin evaluation | result characters |
| `webapi` | JS-driven DOM evaluation and mutation | DOM nodes |
| `http-cache` | RFC 9111 lookup with injected time | cache lookups |
| `privacy` | Privacy Shield rule matching | blocked requests |

Pipeline stages prepare their input (HTML parse, CSS parse, style map) in an
**untimed** setup pass, so each stage measures only what its row claims.
Each stage owns its own prepared pipeline to avoid cross-stage interference.

## Interpreting results

Use the **median** as the primary figure; `min`/`max` show variance from the
OS scheduler. Numbers from different machines, builds (`debug` vs `release`),
or profiles are not comparable. Text metrics use `gudea-layout`'s documented
fixed-width placeholder measurer, so `layout`/`render` figures describe the
current reference pipeline, not a production font stack.

Comparison with other browsers is **not yet measured**: no cross-browser
harness or methodology exists in this repository, and none is claimed here.
