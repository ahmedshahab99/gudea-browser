# C87 — Animation easing and interpolation

Scenario kind: animation

Oracle: the real timing math in `gudea-engine` — `TimingFunction::ease`,
`TransitionSpec::progress_at`, `interpolate`, the injected `AnimationClock`
and `TransitionDriver`. Every row calls a real public engine API; a wrong
expected value is a hard failure. No wall clock, compositor or frame renderer
is involved — all time is injected by the scenario.

Table notation:
* `easing`: `timing;t` → eased progress in `0..=1`.
* `progress`: `duration;timing;delay;elapsed` → `TransitionSpec::progress_at`.
* `interpolate`: `field;from;to;progress` → one field of a real interpolated
  `ComputedStyle`. Discrete fields (`display`) take the target at every progress.
* `animatable`: property name → `is_animatable_property`.
* `clock`: `now_ms;earlier_ms` → elapsed seconds from an injected clock.
* `driver`: `from_px;to_px;times` → real `TransitionDriver` samples plus the
  captured start timestamp (a 1 s linear width transition).

| Section | Property |
|---|---|
| easing | cubic-bezier endpoints, direction, clamping and rejection of steps() |
| progress | delay, duration, easing and negative-delay / zero-duration edges |
| interpolation | continuous fields blend; discrete fields switch |
| driver | start captured on first sample; deterministic, clamped samples |

### easing
Expected result table:
```text
# name :: mode :: input :: expected
linear-mid :: easing :: linear;0.5 :: 0.5
ease-mid :: easing :: ease;0.5 :: 0.8024034
ease-in-mid :: easing :: ease-in;0.5 :: 0.31535673
ease-out-mid :: easing :: ease-out;0.5 :: 0.6846431
ease-in-out-mid :: easing :: ease-in-out;0.5 :: 0.5
ease-start :: easing :: ease;0 :: 0
ease-end :: easing :: ease;1 :: 1
before-start :: easing :: ease-in;-3 :: 0
after-end :: easing :: ease-out;4 :: 1
```
Oracle: the five CSS keyword curves are standard cubic-beziers solved by
deterministic bisection; `steps()` is not modeled and is rejected.
Status: Design complete — machine verified against gudea-engine

### progress
Expected result table:
```text
# name :: mode :: input :: expected
before-delay :: progress :: 2;linear;1;0 :: 0
at-delay :: progress :: 2;linear;1;1 :: 0
mid-transition :: progress :: 2;linear;1;2 :: 0.5
at-end :: progress :: 2;linear;1;3 :: 1
ease-in-mid :: progress :: 1;ease-in;0;0.5 :: 0.31535673
ease-out-mid :: progress :: 1;ease-out;0;0.5 :: 0.6846431
ease-in-out-mid :: progress :: 1;ease-in-out;0;0.5 :: 0.5
negative-delay :: progress :: 2;linear;-1;0 :: 0.5
zero-duration :: progress :: 0;ease;0;0.0001 :: 1
```
Oracle: `elapsed <= delay` yields 0; a non-positive duration jumps to 1 just
after the delay; otherwise the eased normalized time is returned.
Status: Design complete — machine verified against gudea-engine

### interpolation
Expected result table:
```text
# name :: mode :: input :: expected
width-start :: interpolate :: width;10;30;0 :: 10px
width-mid :: interpolate :: width;10;30;0.5 :: 20px
width-end :: interpolate :: width;10;30;1 :: 30px
opacity-mid :: interpolate :: opacity;0.2;0.8;0.5 :: 0.5
color-mid :: interpolate :: color;200,0,0,100;255,255,255,255;0.5 :: 228,128,128,178
weight-mid :: interpolate :: font-weight;400;700;0.5 :: 550
margin-quarter :: interpolate :: margin-left;0;40;0.25 :: 10px
display-discrete :: interpolate :: display;block;none;0.5 :: none
```
Oracle: colors blend per channel with rounding; lengths of the same unit
blend; integer weights round; `display` is discrete and takes the target.
Status: Design complete — machine verified against gudea-engine

### classification-and-clock
Expected result table:
```text
# name :: mode :: input :: expected
opacity-animatable :: animatable :: opacity :: true
all-animatable :: animatable :: all :: true
width-animatable :: animatable :: width :: true
display-discrete :: animatable :: display :: false
transform-unknown :: animatable :: transform :: false
border-color-animatable :: animatable :: border-top-color :: true
elapsed-positive :: clock :: 2000;1000 :: 1
elapsed-negative :: clock :: 1000;2000 :: 0
elapsed-zero :: clock :: 0;0 :: 0
elapsed-fraction :: clock :: 2000;-1 :: 2.001
```
Oracle: property classification comes from the interpolation module; the clock
has no implicit `now()` — negative differences map deterministically to 0.
Status: Design complete — machine verified against gudea-engine

### driver
Expected result table:
```text
# name :: mode :: input :: expected
driver-start-mid-end :: driver :: 100;300;0,500,1000 :: active=1;start=Some(0.0);samples=100px;200px;300px
driver-shifted-start :: driver :: 0;100;10000,10250,11000 :: active=1;start=Some(10000.0);samples=0px;25px;100px
driver-clamped :: driver :: 100;300;0,250,750,1000,5000 :: active=1;start=Some(0.0);samples=100px;150px;250px;300px;300px
```
Oracle: the driver captures its start time on the first sample, so identical
inputs at shifted wall times produce identical interpolation, and progress is
clamped at the end of the transition.
Status: Design complete — machine verified against gudea-engine
