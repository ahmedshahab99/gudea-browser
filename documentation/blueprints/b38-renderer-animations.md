# B38 — Renderer: Animation and Transition Pipeline

CSS transitions/animations and `requestAnimationFrame` scheduling; builds on
the display-list contract (b32) and compositor (b35); obeys
[architecture.md](../architecture.md) §1.3 dependency rules.

## 1. Purpose and scope

Time-varying property values and per-frame updates so animated content reaches
the compositor without a cascade+layout per tick. In scope: transition
triggering/interruption, `@keyframes` iteration/fill modes,
easing/interpolation, the animation clock and per-frame tick (WHATWG HTML
"update the rendering" / "run the animation frame callbacks"), the rAF queue.
Out: Web Animations API bindings (`gudea-webapi`), cascade, layout,
scroll-driven animations. Specs: CSS Transitions L1, CSS Animations L1, CSS
Easing Functions L1, CSS Values and Units, CSS Color 4, CSS Transforms L1,
WHATWG HTML.

## 2. Current status

Planned — verified in the workspace. `gudea-css` keeps `@keyframes` bodies as
raw at-rule text (`AtRuleBlock::Raw`), no typed keyframe model;
`gudea-css/src/stylesheet.rs`, `gudea-engine/src/lib.rs`, and
`gudea-renderer` all mark animations **Planned**; `ComputedStyle` has no
animation fields. §3–9 are design only.

## 3. Proposed crate/module layout

Value model engine-side (pure data + math, std only); tick driver
renderer-side (it feeds the compositor frame loop, b35).

| Path | Contents | Depends on |
| --- | --- | --- |
| `gudea-engine/src/animation/` (mod, easing, keyframes, transitions) | `AnimatableValue`+`Interpolate`, easing solvers, keyframe model, `TransitionSpec` diffing | std only; CSS at-rule input |
| `gudea-renderer/src/anim/` | `AnimationClock`, tick, rAF queue | engine animation, b35 |

Engine stays above `gudea-dom`/`gudea-css`, below the renderer; nothing
depends upward on `gudea-webapi`/`gudea-renderer`.

## 4. Core data structures (sketch)

Core types: `Seconds(f64)` monotonic media time; `AnimatableValue` —
`Number(f64)`, `Length(f64, Unit)` (px-resolved), `Color([f32; 4])`
(premultiplied, CSS Color 4), `Transform(Vec<TransformOp>)` (Transforms L1),
`Discrete(u32)` (step at t ≥ 0.5) — behind an `Interpolate` trait
(`interpolate(&self, &Self, t: f64) -> Self`); `Keyframe { offset, values:
Vec<(PropertyId, AnimatableValue)>, easing }`; `RunningAnimation { id, kind
(Transition | Keyframes), start_time, iteration, fill, state }`;
`AnimationClock { now, raf_queue }`; `TransitionSpec { property, duration,
delay, easing }` drives triggering. A `PropertyId -> AnimatableValue`
override map feeds style resolution; layers (b35) see only sampled
`transform`/`opacity`, never CSS types.

## 5. Key algorithms

- Easing: cubic-bezier via Newton–Raphson on `x(t)` with bisection fallback;
  `steps(n, pos)` O(1).
- Interpolation: per-type `Interpolate`; premultiplied color; transforms
  pairwise or matrix decomposition (Transforms L1 fallback); discrete at 0.5;
  O(p) per sample.
- Transitions: diff before/after values on recalc; start where
  `transition-property` matches and duration > 0; interruption restarts from
  the current value (Transitions L1 §interrupted). O(p)/element.
- Keyframes: normalize offsets, binary-search the active segment O(log k),
  apply segment easing; iteration/direction/fill per Animations L1.
- Tick (WHATWG "update the rendering"): advance clock → run rAF callbacks →
  sample → build overrides → relayout only for layout-affecting properties,
  else re-composite; dirty regions to b35. O(a log k + p) plus one
  layout/composite pass; transform/opacity cost O(changed layers). Finished
  transitions self-remove; `fill: none` drops the override, `forwards`
  retains it (swap-remove, O(1) amortized).

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| called by | `gudea-engine` style glue | before/after values for transition diffing |
| called by | compositor (b35) | `tick(now) -> overrides + dirty regions` |
| called by | `gudea-webapi` | rAF registration |
| calls | `gudea-engine::style`, `gudea-layout`, `gudea-javascript` | sampled overrides; layout invalidation; rAF callbacks |

## 7. Testing strategy

- Unit/property: easing monotonicity/endpoints (`cubic-bezier(0,0,1,1)` ≡
  linear), `lerp(a,b,0)==a`/`lerp(a,b,1)==b`, keyframe offset normalization,
  transition restart; random control points ⇒ continuous f with f(0)=0,
  f(1)=1; tick determinism (same `now` ⇒ same overrides).
- Conformance + integration: mirror the W3C css-transitions and css-animations
  suites where licensing permits (interrupted-transition start values,
  `fill-mode: backwards` pre-delay, `animation-direction: alternate` parity);
  golden-frame PNG hashes at fixed timestamps; rAF ordering with a fake clock.

## 8. Risks and open questions

- `transition-behavior: allow-discrete` post-dates Transitions L1; freeze the
  target spec revision before M3.
- Compositor-thread sampling (b35) vs main-thread ticks: v1 is main-thread
  only (architecture.md §5); keep the override map movable.
- `@keyframes` typed parsing belongs in `gudea-css`'s AST; re-parsing
  `AtRuleBlock::Raw` is a stopgap. Numeric drift: use absolute formulas
  (`duration × iteration_index`); interpolate only px-resolved values.

## 9. Milestones to a first working version

| # | Deliverable | Depends on |
| --- | --- | --- |
| M1 | values, easing, interpolation + tests | — |
| M2 | typed `@keyframes` parsing + sampling | M1 |
| M3 | transition diffing/triggering | M1 |
| M4 | clock, tick, override map wired to style/layout glue | M2, M3, b35 |
| M5 | rAF queue via `gudea-webapi` + `gudea-javascript` | M4 |
| M6 | transform/opacity fast path, golden frames | M4, b35 |

First working version = M1–M4: transform/opacity transitions rendering at
sampled timestamps.

Status: Planned
