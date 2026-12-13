//! The host runtime: an arena `Document`, captured console, deterministic
//! timers, an event registry, and a JavaScript interpreter wired together.
//!
//! The canvas 2d support is a **recording subset**: every painting call is
//! recorded as a [`CanvasOp`] (with the style, line width and CTM captured at
//! paint time) instead of rasterizing eagerly, and
//! [`Runtime::canvas_rgba_for_test`] replays the recording into a
//! straight-alpha RGBA buffer. Paths are polylines (`moveTo`/`lineTo`/
//! `closePath`/`rect` + `fill`/`stroke`), there is one even-odd fill rule,
//! transforms are 2×3 affine matrices, and `fillStyle`/`strokeStyle` accept
//! colors or linear gradients. Curves, text, patterns, clipping and
//! compositing modes are not implemented; see the docs on
//! [`make_canvas_context_value`] for the exact member list and the non-goals.

use crate::platform::{ParamsRef, UrlData};
use gudea_css::parse_selectors;
use gudea_dom::{
    DispatchError, Document, Event, EventInit, EventRegistry, ListenerId, ListenerOptions,
    NodeData, NodeId,
};
use gudea_javascript::interp::{call_raw, Interp};
use gudea_javascript::value::{find_property_raw, JsObject, NativeFn, ObjectKind, Property, Value};
use gudea_javascript::{parse_script, JsError, Span};
use gudea_network::fetch::{FetchError, FetchSession};
use gudea_security::Origin;
use gudea_storage::memory::MemoryKv;
use gudea_storage::webstorage::{StorageArea, WebStorage, WebStorageError};
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

/// Hidden data property used to associate an element JS object with its arena
/// id (the token is looked up in [`Host::element_tokens`]).
const NODE_TOKEN_KEY: &str = "\u{0}gudea_node";

/// Hidden data property associating a JS event object (or a per-listener event
/// snapshot) with the shared [`EventState`] it reads and mutates.
const EVENT_STATE_KEY: &str = "\u{0}gudea_event";

/// Hidden data property on a JS canvas 2d-context wrapper carrying the token
/// that indexes [`Host::canvas_context_states`].
const CANVAS_CONTEXT_TOKEN_KEY: &str = "\u{0}gudea_canvas_context";

/// Default canvas backing-store width ([HTMLCanvasElement] default 300).
const CANVAS_DEFAULT_WIDTH: u64 = 300;

/// Default canvas backing-store height ([HTMLCanvasElement] default 150).
const CANVAS_DEFAULT_HEIGHT: u64 = 150;

/// Serialized initial `fillStyle` (`#000000` in the HTML spec).
const CANVAS_DEFAULT_FILL_STYLE: &str = "#000000";

/// Serialized initial `strokeStyle` (`#000000` in the HTML spec).
const CANVAS_DEFAULT_STROKE_STYLE: &str = "#000000";

/// Initial `lineWidth` (the HTML spec's initial value is 1).
const CANVAS_DEFAULT_LINE_WIDTH: f64 = 1.0;

/// Hidden data property on a JS `CanvasGradient` wrapper carrying the token
/// that indexes [`Host::gradient_states`].
const GRADIENT_TOKEN_KEY: &str = "\u{0}gudea_gradient";

/// Hard cap on the integer pixel thickness one stroke may request. A script
/// can set `lineWidth` to any positive finite number; raster replay clamps
/// the resulting perpendicular-offset count so a hostile value cannot turn a
/// single stroke into an unbounded loop (documented limitation: thicker
/// strokes than this are drawn with this thickness).
const MAX_STROKE_THICKNESS: i64 = 1024;

/// Hard cap on DDA samples per stroked device-space segment. Segments longer
/// than this many device pixels are sampled more coarsely than one sample per
/// pixel (documented limitation; coverage is still deterministic).
const MAX_STROKE_STEPS: i64 = 1_048_576;

/// Hidden data property on the platform API objects (`URL`,
/// `URLSearchParams`, `Blob`) carrying the token that indexes their Rust state
/// in the corresponding [`Host`] map.
pub(crate) const PLATFORM_STATE_KEY: &str = "\u{0}gudea_platform";

/// Document URL used when a [`Runtime`] is created without an explicit URL.
/// Its origin (`http://localhost`) is also the fallback for malformed URLs.
pub const DEFAULT_DOCUMENT_URL: &str = "http://localhost/";

/// Per-origin byte quota of the default [`StorageHandle`] (5 MiB).
pub const DEFAULT_STORAGE_QUOTA: u64 = 5 * 1024 * 1024;

/// A JavaScript host runtime bound to one arena [`Document`].
///
/// `Runtime` owns the interpreter and a shared host state. Scripts are run
/// with [`Runtime::eval`]; host state can be inspected from Rust afterwards
/// with [`Runtime::document`], [`Runtime::console`], [`Runtime::pending_timers`]
/// and friends.
pub struct Runtime {
    host: HostRef,
    interp: Interp,
    /// This runtime's **own** `window` object. It is deliberately *not* part
    /// of the shared [`Host`] state: every `Runtime` — including each one
    /// created by [`Runtime::isolated_from`] — gets a fresh `window` object,
    /// and host globals added later via [`Runtime::install_host_value`] are
    /// mirrored onto this runtime's window only. Mutations a script makes
    /// through its own `window` therefore stay in that runtime and never
    /// touch the page's (or a sibling isolated runtime's) window object.
    /// This is data-level isolation only; it is not a security realm (the
    /// document/console/timers/storage behind the globals remain shared).
    window_value: Value,
}

/// Errors surfaced by host operations that cannot be represented as a plain
/// JavaScript error (event dispatch failures are engine-side errors).
#[derive(Debug)]
pub enum WebApiError {
    /// `gudea-dom` rejected the dispatch (unknown target / re-entrant event).
    Dispatch(DispatchError),
    /// A JavaScript listener callback failed.
    JavaScript(JsError),
}

impl fmt::Display for WebApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WebApiError::Dispatch(e) => write!(f, "event dispatch failed: {e}"),
            WebApiError::JavaScript(e) => write!(f, "JavaScript listener failed: {e}"),
        }
    }
}

impl std::error::Error for WebApiError {}

impl From<DispatchError> for WebApiError {
    fn from(e: DispatchError) -> Self {
        WebApiError::Dispatch(e)
    }
}

impl From<JsError> for WebApiError {
    fn from(e: JsError) -> Self {
        WebApiError::JavaScript(e)
    }
}

// ---------------------------------------------------------------------------
// Shared host state
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Timer {
    id: u64,
    due: f64,
    seq: u64,
    callback: Value,
    args: Vec<Value>,
    /// `None` for a one-shot timeout; `Some(period_ms)` for an interval that
    /// is re-armed (at the original due time + period) each time it fires.
    interval: Option<f64>,
}

#[derive(Default)]
struct TimerQueue {
    next_id: u64,
    next_seq: u64,
    timers: Vec<Timer>,
}

/// One pending `requestAnimationFrame` callback. Frames are kept in
/// registration order and are only ever invoked by a host pump (see
/// [`Runtime::pump_animation_frame`] / [`Runtime::pump_timers`]).
#[derive(Clone)]
struct AnimationFrame {
    id: u64,
    callback: Value,
}

#[derive(Default)]
struct AnimationFrameQueue {
    /// Last handed-out id (ids start at 1 and are never reused).
    next_id: u64,
    frames: Vec<AnimationFrame>,
}

/// Hidden data property on a JS `AbortSignal` wrapper carrying the token that
/// indexes [`Host::abort_signal_states`].
const ABORT_SIGNAL_TOKEN_KEY: &str = "\u{0}gudea_abort_signal";

/// Hidden data property on a JS `AbortController` wrapper carrying the token
/// that indexes [`Host::abort_controller_states`].
const ABORT_CONTROLLER_TOKEN_KEY: &str = "\u{0}gudea_abort_controller";

/// Rust-side state behind one `AbortSignal` object.
struct AbortSignalState {
    aborted: Cell<bool>,
    reason: RefCell<Value>,
    listeners: RefCell<Vec<Value>>,
    onabort: RefCell<Option<Value>>,
}

/// Rust-side state behind one `AbortController` object. The signal JS object
/// is created once at construction and returned (reference-identically) by
/// every `controller.signal` read.
struct AbortControllerState {
    signal: Value,
    signal_state: Rc<AbortSignalState>,
}

/// A 2×3 affine transform using the parameter order of
/// `CanvasRenderingContext2D.setTransform(a, b, c, d, e, f)`:
/// `x' = a·x + c·y + e`, `y' = b·x + d·y + f` (the HTML spec treats the
/// point as a column vector, so `c` is the horizontal shear and `b` the
/// vertical one).
///
/// The transform recorded on a paint op is the context's *current
/// transformation matrix* (CTM) at paint time. Path points and `fillRect`/
/// `clearRect` corners are stored in **user space** and mapped through that
/// matrix when the op is replayed — the spec's "the path is in user space and
/// is transformed when it is painted" model. Changing the CTM after building
/// a path but before `fill()`/`stroke()` therefore changes where that path
/// paints, exactly like a browser.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasTransform {
    /// `a`: `x'` scale / rotation term.
    pub a: f64,
    /// `b`: `y'` shear term.
    pub b: f64,
    /// `c`: `x'` shear term.
    pub c: f64,
    /// `d`: `y'` scale / rotation term.
    pub d: f64,
    /// `e`: horizontal translation.
    pub e: f64,
    /// `f`: vertical translation.
    pub f: f64,
}

impl CanvasTransform {
    /// The identity transform.
    pub const fn identity() -> CanvasTransform {
        CanvasTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Whether this is exactly the identity transform. The rasterizer's
    /// axis-aligned fast path (pixel-center rectangle coverage for
    /// `fillRect`/`clearRect`) is used only then.
    pub fn is_identity(self) -> bool {
        self == CanvasTransform::identity()
    }

    /// Map one user-space point into device space.
    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// `self · rhs`: apply `rhs` first, then `self`. Canvas transform methods
    /// post-multiply, which is why `translate(4, 4); scale(2, 2)` maps
    /// `(1, 1)` to `(6, 6)` rather than `(10, 10)`.
    fn post_multiply(self, rhs: CanvasTransform) -> CanvasTransform {
        CanvasTransform {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            e: self.a * rhs.e + self.c * rhs.f + self.e,
            f: self.b * rhs.e + self.d * rhs.f + self.f,
        }
    }

    /// The inverse transform, or `None` when the matrix is singular
    /// (determinant zero, which includes the all-zero `setTransform()` case).
    fn inverse(self) -> Option<CanvasTransform> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        Some(CanvasTransform {
            a: self.d / det,
            b: -self.b / det,
            c: -self.c / det,
            d: self.a / det,
            e: (self.c * self.f - self.d * self.e) / det,
            f: (self.b * self.e - self.a * self.f) / det,
        })
    }

    /// Whether every term is finite. The transform methods ignore non-finite
    /// arguments (per spec), so a recorded transform is always finite.
    fn is_finite(self) -> bool {
        [self.a, self.b, self.c, self.d, self.e, self.f]
            .iter()
            .all(|v| v.is_finite())
    }
}

/// One color stop of a [`CanvasLinearGradient`]: an offset in `0.0..=1.0`
/// along the gradient axis plus the serialized color (the same
/// `parse_canvas_style` form `fillStyle` stores).
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasColorStop {
    /// Position along the gradient axis, in `0.0..=1.0`.
    pub offset: f64,
    /// Serialized sRGB color (see `parse_canvas_style`).
    pub color: String,
}

/// Serialized description of a linear gradient captured into a paint op.
///
/// Endpoints are in **user space** at assignment time; the recorded op's
/// [`CanvasTransform`] maps device pixel centers back into that space, so a
/// gradient scales/rotates with the CTM exactly like the geometry it paints.
/// Stops are stored in insertion order and sorted by offset at replay time
/// (the spec sorts them; equally-offset stops keep insertion order, the
/// later one winning for `t` at that offset).
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasLinearGradient {
    /// Start point x (user space).
    pub x0: f64,
    /// Start point y (user space).
    pub y0: f64,
    /// End point x (user space).
    pub x1: f64,
    /// End point y (user space).
    pub y1: f64,
    /// The gradient's color stops.
    pub stops: Vec<CanvasColorStop>,
}

/// The paint source captured into a fill op: a CSS color string or a linear
/// gradient. `CanvasPattern` and radial gradients are not represented
/// (documented non-goals).
///
/// Both variants have a stable single-line textual form via [`fmt::Display`]
/// (colors render verbatim, gradients as the documented
/// `linear-gradient|…` form, see [`CanvasLinearGradient`]); recorded ops keep
/// the *typed* description, and the string form exists for host diagnostics
/// and conformance oracles. Nothing parses it back.
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasPaintStyle {
    /// A serialized color (see `parse_canvas_style`). The same
    /// `hsl()`/`hsla()`/`var()` divergence as `fillStyle` applies: such a
    /// value is stored but replays as fully transparent.
    Color(String),
    /// A linear gradient.
    LinearGradient(CanvasLinearGradient),
}

impl fmt::Display for CanvasPaintStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CanvasPaintStyle::Color(color) => f.write_str(color),
            CanvasPaintStyle::LinearGradient(gradient) => write!(f, "{gradient}"),
        }
    }
}

/// Stable single-line serialization of a linear gradient:
/// `linear-gradient|{x0}|{y0}|{x1}|{y1}|{offset}:{color}|…`, numbers in
/// shortest round-trip `f64` form and colors verbatim (identical to the
/// `fillStyle` serialization of the stop). Stops appear in insertion order,
/// i.e. exactly the order they were added with `addColorStop`; replay sorts
/// them by offset. This is a documented diagnostic/oracle form only — it is
/// never parsed back.
impl fmt::Display for CanvasLinearGradient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "linear-gradient|{}|{}|{}|{}",
            self.x0, self.y0, self.x1, self.y1
        )?;
        for stop in &self.stops {
            write!(f, "|{}:{}", stop.offset, stop.color)?;
        }
        Ok(())
    }
}

/// One subpath of a path-painting op, in user space (before the op's
/// [`CanvasTransform`] is applied).
///
/// Only polylines exist in this subset: `moveTo` starts a subpath, `lineTo`
/// appends a point, `closePath` marks it closed, and `rect()` contributes a
/// closed four-point subpath. Curves (`bezierCurveTo`, `quadraticCurveTo`,
/// `arc`, …) are not implemented.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasSubpath {
    /// Points in the order they were added, starting at the `moveTo` point.
    pub points: Vec<(f64, f64)>,
    /// Whether `closePath()` (or `rect()`) ended the subpath. Filling always
    /// closes every subpath implicitly; stroking does so only when this is
    /// `true` (the spec's distinction between an open and a closed subpath).
    pub closed: bool,
}

/// One recorded canvas 2d drawing operation.
///
/// This is a **test seam**, not a spec type: the WHATWG Canvas 2D API has no
/// "list of operations" object, and this crate records ops purely so hosts
/// and tests can observe what script code issued. Recorded ops can be
/// replayed into pixels by [`Runtime::canvas_rgba_for_test`]; the page
/// render pipeline does not consume them yet beyond the browser's canvas
/// bitmap feed.
///
/// Only *painting* calls are recorded: `beginPath`/`moveTo`/`lineTo`/
/// `closePath`/`rect` only build the context's current path, and the
/// `fill()`/`stroke()` that paints it records the finished subpaths, so the
/// recording is a faithful paint list independent of when the path was
/// built. Transform methods and style assignments are likewise state, not
/// ops: the transform and paint style are captured into each op at paint
/// time (as the spec's "paint with the current state" model demands).
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasOp {
    /// `ctx.fillRect(x, y, w, h)` with the then-current `fillStyle` and CTM.
    ///
    /// `x`/`y`/`width`/`height` are user-space; `transform` maps them into
    /// device space. Under the identity transform the rasterizer uses the
    /// pixel-center rectangle rule (negative sizes flip the rectangle).
    /// Under any other transform the four transformed corners are filled as
    /// a polygon (so rotation/skew work), and a rectangle whose transformed
    /// corners are non-finite paints nothing.
    FillRect {
        /// Left edge (user space).
        x: f64,
        /// Top edge (user space).
        y: f64,
        /// Width; negative values flip the rectangle.
        width: f64,
        /// Height; negative values flip the rectangle.
        height: f64,
        /// The `fillStyle` in effect at call time.
        fill_style: CanvasPaintStyle,
        /// The CTM in effect at call time.
        transform: CanvasTransform,
    },
    /// `ctx.clearRect(x, y, w, h)` with the CTM in effect at call time.
    /// Clears the covered pixels to transparent black (no compositing).
    ClearRect {
        /// Left edge (user space).
        x: f64,
        /// Top edge (user space).
        y: f64,
        /// Width; negative values flip the rectangle.
        width: f64,
        /// Height; negative values flip the rectangle.
        height: f64,
        /// The CTM in effect at call time.
        transform: CanvasTransform,
    },
    /// `ctx.fill()`: fills the current path with the `fillStyle` and CTM in
    /// effect at call time, using the **even-odd** rule across all subpaths
    /// (every subpath is implicitly closed for filling).
    Fill {
        /// The path's subpaths, in user space.
        subpaths: Vec<CanvasSubpath>,
        /// The `fillStyle` in effect at call time.
        fill_style: CanvasPaintStyle,
        /// The CTM in effect at call time.
        transform: CanvasTransform,
    },
    /// `ctx.stroke()`: strokes every subpath with the `strokeStyle`,
    /// `lineWidth` and CTM in effect at call time.
    Stroke {
        /// The path's subpaths, in user space.
        subpaths: Vec<CanvasSubpath>,
        /// The `strokeStyle` in effect at call time.
        stroke_style: CanvasPaintStyle,
        /// The `lineWidth` in effect at call time (positive and finite when
        /// recorded through the JS binding).
        line_width: f64,
        /// The CTM in effect at call time.
        transform: CanvasTransform,
    },
    /// `ctx.putImageData(imageData, dx, dy)`: writes the recorded RGBA bytes
    /// verbatim (no compositing, no alpha blending, no CTM), clipped to the
    /// canvas bounds.
    PutImageData {
        /// Destination x, after WebIDL `long` conversion.
        dx: i32,
        /// Destination y, after WebIDL `long` conversion.
        dy: i32,
        /// Source width in pixels.
        width: u32,
        /// Source height in pixels.
        height: u32,
        /// Straight-alpha RGBA bytes, `width * height * 4` long.
        data: Vec<u8>,
    },
    /// `ctx.save()` — pushed the current drawing state.
    Save,
    /// `ctx.restore()` — popped the drawing state (a no-op when the stack
    /// was empty, per spec).
    Restore,
}

/// The context's current paint source for `fillStyle` / `strokeStyle`.
///
/// A color is stored already serialized (see [`parse_canvas_style`]); a
/// gradient is stored as a token indexing [`Host::gradient_states`], which
/// keeps the `CanvasGradient` object mutable (`addColorStop` after
/// assignment affects later paints, per spec) while `save()`/`restore()`
/// copies stay cheap.
#[derive(Debug, Clone)]
enum CanvasStyle {
    /// Serialized color string.
    Color(String),
    /// Token of a `CanvasGradient` in [`Host::gradient_states`].
    Gradient(u64),
}

/// The drawing state that `save()` stores and `restore()` reinstates.
///
/// The current path is **not** part of this state (the spec keeps the path
/// separate from the drawing state, so `save()`/`restore()` never restore
/// the path), and neither is the recording itself.
#[derive(Debug, Clone)]
struct CanvasDrawingState {
    fill_style: CanvasStyle,
    stroke_style: CanvasStyle,
    line_width: f64,
    transform: CanvasTransform,
}

impl CanvasDrawingState {
    /// The initial drawing state: `fillStyle`/`strokeStyle` `#000000`,
    /// `lineWidth` 1, identity transform.
    fn initial() -> CanvasDrawingState {
        CanvasDrawingState {
            fill_style: CanvasStyle::Color(CANVAS_DEFAULT_FILL_STYLE.to_string()),
            stroke_style: CanvasStyle::Color(CANVAS_DEFAULT_STROKE_STYLE.to_string()),
            line_width: CANVAS_DEFAULT_LINE_WIDTH,
            transform: CanvasTransform::identity(),
        }
    }
}

/// One path-building command recorded by `moveTo`/`lineTo`/`closePath`
/// (`rect()` expands into these). Flattened into [`CanvasSubpath`]s only at
/// paint time, so the drawing calls themselves stay cheap and the path is
/// never part of the drawing-state stack.
#[derive(Debug, Clone, Copy, PartialEq)]
enum CanvasPathSegment {
    /// `ctx.moveTo(x, y)` — starts a new subpath at `(x, y)`.
    MoveTo { x: f64, y: f64 },
    /// `ctx.lineTo(x, y)` — appends a point (acting as `moveTo` when no
    /// subpath is open, per spec).
    LineTo { x: f64, y: f64 },
    /// `ctx.closePath()` — closes the current subpath back to its start.
    Close,
}

/// Rust-side state behind one `createLinearGradient` object.
#[derive(Debug, Clone)]
struct LinearGradientState {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    stops: Vec<CanvasColorStop>,
}

/// Rust-side state behind one canvas element's 2d context.
///
/// The context JS object is built once (at first `getContext('2d')`) and
/// returned reference-identically by every later call, as the spec requires.
/// `drawing` is the current (savable) drawing state; `stack` holds saved
/// copies for `save()`/`restore()`; `path` is the path currently being
/// built; `ops` is the recording exposed to hosts via
/// [`Runtime::canvas_ops_for_test`] and replayed to pixels by
/// [`Runtime::canvas_rgba_for_test`]. The recording grows unboundedly for
/// the host's lifetime (no consumer drains it — honest non-goal).
struct CanvasContextState {
    /// The canvas element this context belongs to (for `ctx.canvas`,
    /// `getImageData` sizing and `toDataURL`).
    node: NodeId,
    /// Current drawing state (styles, line width, CTM).
    drawing: CanvasDrawingState,
    /// Saved drawing states, innermost last.
    stack: Vec<CanvasDrawingState>,
    /// Path-building commands since the last `beginPath()`.
    path: Vec<CanvasPathSegment>,
    /// The recorded paint ops, in call order.
    ops: Vec<CanvasOp>,
}

/// Mutable state shared by an event object, every per-listener event snapshot
/// and the dispatch that owns them. This is the bridge that lets a JS
/// `preventDefault()` call (replayed after the arena borrow is released)
/// influence the boolean returned by `dispatchEvent`.
#[derive(Clone)]
struct EventStateRef(Rc<RefCell<EventState>>, u64);

struct EventState {
    event_type: String,
    bubbles: bool,
    cancelable: bool,
    detail: Value,
    default_prevented: bool,
}

impl EventStateRef {
    fn new(event_type: String, bubbles: bool, cancelable: bool, detail: Value) -> EventStateRef {
        EventStateRef(
            Rc::new(RefCell::new(EventState {
                event_type,
                bubbles,
                cancelable,
                detail,
                default_prevented: false,
            })),
            0,
        )
    }
}

/// One JS listener invocation, replayed after the DOM borrow is released.
struct PendingInvoke {
    callback: Value,
    this_node: NodeId,
    event: Value,
}

/// A JS `addEventListener` registration, tracked so that
/// `removeEventListener` can find the engine-side [`ListenerId`] again.
struct ListenerRegistration {
    node: NodeId,
    event_type: String,
    callback: Value,
    id: ListenerId,
}

/// Shared Web Storage backend behind `localStorage` and `sessionStorage`.
///
/// Cloning a handle shares the *same* `WebStorage` instance, so `localStorage`
/// writes survive across [`Runtime`] instances that use the same handle. The
/// backing store is [`MemoryKv`]: nothing is written to disk, but the
/// real `WebStorage` origin compartments, quota and `KvStore` write path are
/// used unchanged.
#[derive(Clone)]
pub struct StorageHandle {
    inner: Rc<RefCell<WebStorage<MemoryKv>>>,
}

impl StorageHandle {
    /// A fresh in-memory store with the default per-origin quota.
    pub fn new() -> Self {
        Self::with_quota(DEFAULT_STORAGE_QUOTA)
    }

    /// A fresh in-memory store with an explicit per-origin byte quota.
    ///
    /// `WebStorage::new` with a `MemoryKv` cannot fail; the construction is a
    /// documented infallible case rather than a guessed error path.
    pub fn with_quota(quota: u64) -> Self {
        let store = WebStorage::new(MemoryKv::new(), quota)
            .expect("MemoryKv is in-memory and cannot fail during construction");
        StorageHandle {
            inner: Rc::new(RefCell::new(store)),
        }
    }

    /// Replace the per-compartment quota. Existing data is not evicted.
    pub fn set_quota(&self, quota: u64) {
        self.inner.borrow_mut().set_quota(quota);
    }

    /// Current per-compartment quota in bytes.
    pub fn quota(&self) -> u64 {
        self.inner.borrow().quota()
    }

    pub(crate) fn borrow(&self) -> Ref<'_, WebStorage<MemoryKv>> {
        self.inner.borrow()
    }

    pub(crate) fn borrow_mut(&self) -> RefMut<'_, WebStorage<MemoryKv>> {
        self.inner.borrow_mut()
    }
}

impl Default for StorageHandle {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) struct Host {
    doc: RefCell<Document>,
    console: RefCell<Vec<String>>,
    timers: RefCell<TimerQueue>,
    now_ms: Cell<f64>,
    /// Injected-time origin in the host pump-time domain: the value of
    /// `now_ms` at host creation. `performance.now()` returns
    /// `now_ms - time_origin_ms` and `performance.timeOrigin` reports this
    /// origin. The injected clock has no epoch component, so the
    /// origin is 0.0 — it is never a wall-clock reading.
    time_origin_ms: Cell<f64>,
    /// Pending `requestAnimationFrame` callbacks, in registration order.
    animation_frames: RefCell<AnimationFrameQueue>,
    /// rAF ids cancelled during the current animation pump. Checked before
    /// each callback so a cancel from an earlier callback in the same pump
    /// suppresses a later one (mirrors `cancelled` for timers).
    cancelled_animation_frames: RefCell<HashSet<u64>>,
    /// Ids in the animation batch currently being fired by a pump (empty
    /// outside a pump). `cancelAnimationFrame` consults it because a
    /// snapshotted batch member is no longer in the pending queue.
    inflight_animation_frames: RefCell<HashSet<u64>>,
    /// Hidden token → shared `AbortSignal` state.
    abort_signal_states: RefCell<HashMap<u64, Rc<AbortSignalState>>>,
    /// Hidden token → shared `AbortController` state.
    abort_controller_states: RefCell<HashMap<u64, Rc<AbortControllerState>>>,
    /// Hidden token → shared canvas 2d-context state (see
    /// [`CANVAS_CONTEXT_TOKEN_KEY`]).
    canvas_context_states: RefCell<HashMap<u64, Rc<RefCell<CanvasContextState>>>>,
    /// Canvas node id → hidden context token, plus the one cached context JS
    /// object per canvas, so repeated `getContext('2d')` reads are
    /// reference-identical (as in the DOM).
    canvas_context_tokens: RefCell<HashMap<NodeId, u64>>,
    canvas_context_values: RefCell<HashMap<NodeId, Value>>,
    next_canvas_token: Cell<u64>,
    /// Hidden token → shared `CanvasGradient` state (see
    /// [`GRADIENT_TOKEN_KEY`]). Kept in the host (not in the JS wrapper) so
    /// `addColorStop` after the gradient was assigned to `fillStyle` still
    /// affects later paints, and so `fillStyle` can hand back the identical
    /// object.
    gradient_states: RefCell<HashMap<u64, Rc<RefCell<LinearGradientState>>>>,
    /// Hidden gradient token → the one cached `CanvasGradient` JS object, so
    /// `ctx.fillStyle === myGradient` holds after assignment.
    gradient_values: RefCell<HashMap<u64, Value>>,
    next_gradient_token: Cell<u64>,
    events: RefCell<EventRegistry>,
    /// Document URL; its tuple origin scopes both storage areas.
    document_url: RefCell<String>,
    /// Shared Web Storage backend (same handle across Runtimes = persistence).
    storage: StorageHandle,
    /// Stateful fetch session (cache + cookie jar) used by the sync bindings.
    fetch: RefCell<FetchSession>,
    /// Map from hidden token to arena node id.
    element_tokens: RefCell<HashMap<u64, NodeId>>,
    /// One JS object per arena node, so element identity is stable.
    element_values: RefCell<HashMap<NodeId, Value>>,
    next_token: Cell<u64>,
    /// Buffer used by the currently running event dispatch (if any).
    current_pending: RefCell<Option<Rc<RefCell<Vec<PendingInvoke>>>>>,
    /// Shared cancel/detail state of the currently running event dispatch.
    /// The listener closure reads it so every listener snapshot is linked to
    /// the same `preventDefault` / `detail` state as the dispatched event.
    current_event_state: RefCell<Option<EventStateRef>>,
    /// (node, event type, JS callback) → engine listener id, for
    /// `removeEventListener`.
    listener_ids: RefCell<Vec<ListenerRegistration>>,
    /// Hidden token → shared event state, for JS `Event`/`CustomEvent` objects.
    event_states: RefCell<HashMap<u64, EventStateRef>>,
    next_event_token: Cell<u64>,
    /// Ids cancelled by `clearTimeout`/`clearInterval` during the current
    /// pump. Checked before each callback so a clear from one callback can
    /// suppress a later callback in the same pump.
    cancelled: RefCell<HashSet<u64>>,
    /// Shared state behind the high-value platform APIs (see
    /// [`crate::platform`]). Each JS wrapper object carries a hidden token
    /// ([`PLATFORM_STATE_KEY`]) indexing exactly one of these maps.
    pub(crate) next_platform_token: Cell<u64>,
    pub(crate) url_states: RefCell<HashMap<u64, Rc<RefCell<UrlData>>>>,
    pub(crate) param_states: RefCell<HashMap<u64, ParamsRef>>,
    pub(crate) blob_states: RefCell<HashMap<u64, Rc<RefCell<Vec<u8>>>>>,
    /// One cached `URLSearchParams` JS object per `URL` token, so repeated
    /// `url.searchParams` reads are reference-identical (as in the DOM).
    pub(crate) search_params_values: RefCell<HashMap<u64, Value>>,
    // NOTE: there is intentionally no shared `window` slot here. The
    // `window` object belongs to each individual `Runtime` (see
    // `Runtime::window_value`); a single host-wide slot would be overwritten
    // by every `isolated_from()` call and would mirror later host globals
    // onto whichever runtime was created last.
}

pub(crate) type HostRef = Rc<Host>;

impl Host {
    fn new(
        doc: Document,
        document_url: String,
        storage: StorageHandle,
        fetch: FetchSession,
    ) -> HostRef {
        Rc::new(Host {
            doc: RefCell::new(doc),
            console: RefCell::new(Vec::new()),
            timers: RefCell::new(TimerQueue::default()),
            now_ms: Cell::new(0.0),
            time_origin_ms: Cell::new(0.0),
            animation_frames: RefCell::new(AnimationFrameQueue::default()),
            cancelled_animation_frames: RefCell::new(HashSet::new()),
            inflight_animation_frames: RefCell::new(HashSet::new()),
            abort_signal_states: RefCell::new(HashMap::new()),
            abort_controller_states: RefCell::new(HashMap::new()),
            canvas_context_states: RefCell::new(HashMap::new()),
            canvas_context_tokens: RefCell::new(HashMap::new()),
            canvas_context_values: RefCell::new(HashMap::new()),
            next_canvas_token: Cell::new(1),
            gradient_states: RefCell::new(HashMap::new()),
            gradient_values: RefCell::new(HashMap::new()),
            next_gradient_token: Cell::new(1),
            events: RefCell::new(EventRegistry::new()),
            document_url: RefCell::new(document_url),
            storage,
            fetch: RefCell::new(fetch),
            element_tokens: RefCell::new(HashMap::new()),
            element_values: RefCell::new(HashMap::new()),
            next_token: Cell::new(1),
            current_pending: RefCell::new(None),
            current_event_state: RefCell::new(None),
            listener_ids: RefCell::new(Vec::new()),
            event_states: RefCell::new(HashMap::new()),
            next_event_token: Cell::new(1),
            cancelled: RefCell::new(HashSet::new()),
            next_platform_token: Cell::new(1),
            url_states: RefCell::new(HashMap::new()),
            param_states: RefCell::new(HashMap::new()),
            blob_states: RefCell::new(HashMap::new()),
            search_params_values: RefCell::new(HashMap::new()),
        })
    }

    /// Assign a stable hidden token to a fresh event state so JS can pass it
    /// back to `dispatchEvent` (including per-listener snapshots).
    fn register_event_state(&self, mut state: EventStateRef) -> EventStateRef {
        let token = self.next_event_token.get();
        self.next_event_token.set(token + 1);
        state.1 = token;
        self.event_states.borrow_mut().insert(token, state.clone());
        state
    }

    /// Fresh, process-local token for a platform API wrapper object.
    pub(crate) fn next_platform_token(&self) -> u64 {
        let token = self.next_platform_token.get();
        self.next_platform_token.set(token + 1);
        token
    }

    /// Fresh, process-local token for a canvas 2d-context wrapper object.
    fn next_canvas_token(&self) -> u64 {
        let token = self.next_canvas_token.get();
        self.next_canvas_token.set(token + 1);
        token
    }

    /// Fresh, process-local token for a `CanvasGradient` wrapper object.
    fn next_gradient_token(&self) -> u64 {
        let token = self.next_gradient_token.get();
        self.next_gradient_token.set(token + 1);
        token
    }

    /// The recorded 2d operations for one canvas node, if a context was
    /// ever created for it. Empty when the canvas has no context yet.
    fn canvas_ops_for_node(&self, id: NodeId) -> Vec<CanvasOp> {
        let token = match self.canvas_context_tokens.borrow().get(&id) {
            Some(token) => *token,
            None => return Vec::new(),
        };
        match self.canvas_context_states.borrow().get(&token) {
            Some(state) => state.borrow().ops.clone(),
            None => Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Small helpers for building JS values
// ---------------------------------------------------------------------------

pub(crate) fn type_error(msg: impl Into<String>) -> JsError {
    JsError::type_error(msg, Span::default())
}

fn dom_error(e: gudea_dom::DomError) -> JsError {
    type_error(format!("DOM operation failed: {e}"))
}

pub(crate) fn native(
    name: &str,
    f: impl Fn(Option<Value>, &[Value]) -> Result<Value, JsError> + 'static,
) -> Value {
    Value::Object(JsObject::new(
        None,
        ObjectKind::Native(Rc::new(NativeFn {
            name: name.to_string(),
            func: Rc::new(f),
        })),
    ))
}

pub(crate) fn set_data(obj: &mut JsObject, key: &str, value: Value) {
    if !obj.props.contains_key(key) {
        obj.prop_order.push(key.to_string());
    }
    obj.props.insert(key.to_string(), Property::Data(value));
}

pub(crate) fn set_accessor(
    obj: &mut JsObject,
    key: &str,
    getter: Option<Value>,
    setter: Option<Value>,
) {
    if !obj.props.contains_key(key) {
        obj.prop_order.push(key.to_string());
    }
    obj.props
        .insert(key.to_string(), Property::Accessor { getter, setter });
}

/// Resolve a JS value that stands for a DOM node to its arena id.
///
/// Any object carrying the hidden [`NODE_TOKEN_KEY`] data property (element
/// objects *and* the small helper objects such as `classList`) can be passed
/// to a host method; this keeps host methods uniform and avoids leaking
/// arena ids into JavaScript.
fn node_id_of(value: Option<&Value>, host: &HostRef) -> Result<NodeId, JsError> {
    let obj = match value {
        Some(Value::Object(o)) => o,
        _ => return Err(type_error("host method called with a non-object value")),
    };
    let token = {
        let guard = obj.borrow();
        match guard.props.get(NODE_TOKEN_KEY) {
            Some(Property::Data(Value::Number(n))) => *n,
            _ => return Err(type_error("host method called on a non-node object")),
        }
    };
    let id = host
        .element_tokens
        .borrow()
        .get(&(token as u64))
        .copied()
        .ok_or_else(|| type_error("node no longer exists"))?;
    if !host.doc.borrow().contains(id) {
        return Err(type_error("node no longer exists"));
    }
    Ok(id)
}

fn this_token(this: Option<Value>, host: &HostRef) -> Result<NodeId, JsError> {
    node_id_of(this.as_ref(), host)
}

pub(crate) fn arg_string(args: &[Value], index: usize, name: &str) -> Result<String, JsError> {
    args.get(index)
        .ok_or_else(|| type_error(format!("{name} requires an argument")))?
        .to_js_string()
}

/// Like [`arg_string`] but a missing argument reads as the empty string,
/// matching WebIDL dictionary-member coercion for the style methods
/// (`getPropertyValue()` / `removeProperty()` with no argument read `""`).
fn arg_string_or_empty(args: &[Value], index: usize) -> Result<String, JsError> {
    match args.get(index) {
        None | Some(Value::Undefined) | Some(Value::Null) => Ok(String::new()),
        Some(v) => v.to_js_string(),
    }
}

/// Read a property from a plain JS init object (own properties and prototype
/// chain). Missing properties yield `undefined` rather than an error, which is
/// what the `EventInit` / `CustomEventInit` dictionary defaults need.
pub(crate) fn get_prop(value: &Value, key: &str) -> Value {
    match find_property_raw(value, key) {
        Some(Property::Data(v)) => v,
        Some(Property::Accessor {
            getter: Some(g), ..
        }) => call_raw(&g, value.clone(), vec![]).unwrap_or(Value::Undefined),
        _ => Value::Undefined,
    }
}

/// The tuple origin that scopes both Web Storage areas.
///
/// A malformed document URL falls back to the origin of
/// [`DEFAULT_DOCUMENT_URL`] instead of guessing a different isolation domain.
fn document_origin(host: &HostRef) -> Origin {
    let url = host.document_url.borrow();
    Origin::parse(&url)
        .or_else(|_| Origin::parse(DEFAULT_DOCUMENT_URL))
        .expect("the default document URL is a valid tuple origin")
}

fn storage_error(e: WebStorageError) -> JsError {
    type_error(format!("storage operation failed: {e}"))
}

fn fetch_error(op: &str, e: FetchError) -> JsError {
    type_error(format!("{op}: {e}"))
}

fn find_by_tag(doc: &Document, tag: &str) -> Option<NodeId> {
    doc.walk(doc.root()).find(|&id| {
        doc.tag_name(id)
            .is_some_and(|t| t.eq_ignore_ascii_case(tag))
    })
}

fn replace_text(doc: &mut Document, id: NodeId, text: &str) -> Result<(), JsError> {
    let children: Vec<NodeId> = doc.children(id).to_vec();
    for child in children {
        doc.remove_child(id, child).map_err(dom_error)?;
    }
    if !text.is_empty() {
        doc.append_text(id, text).map_err(dom_error)?;
    }
    Ok(())
}

// --- class attribute helpers (used by element.classList) -------------------

fn class_tokens(doc: &Document, id: NodeId) -> Vec<String> {
    doc.attribute(id, "class")
        .unwrap_or("")
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn class_index(tokens: &[String], name: &str) -> Option<usize> {
    tokens.iter().position(|token| token == name)
}

fn store_class_tokens(doc: &mut Document, id: NodeId, tokens: &[String]) -> Result<(), JsError> {
    if tokens.is_empty() {
        doc.remove_attribute(id, "class").map_err(dom_error)?;
    } else {
        doc.set_attribute(id, "class", &tokens.join(" "))
            .map_err(dom_error)?;
    }
    Ok(())
}

fn validate_class_token(name: &str, method: &str) -> Result<(), JsError> {
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        return Err(type_error(format!(
            "{method}: class tokens must be non-empty and contain no whitespace"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Canvas 2d recording model + raster replay (subset)
// ---------------------------------------------------------------------------

/// CSS named colors as sRGB triples, for canvas rasterization. Mirrors the
/// names accepted by [`is_color_value`]; `transparent` maps to alpha 0 and
/// `currentcolor` is treated as opaque black (there is no `color` property
/// resolution in this slice — documented divergence).
fn named_color_rgba(name: &str) -> Option<[u8; 4]> {
    let rgb = match name {
        "black" => [0, 0, 0],
        "silver" => [192, 192, 192],
        "gray" | "grey" => [128, 128, 128],
        "white" => [255, 255, 255],
        "maroon" => [128, 0, 0],
        "red" => [255, 0, 0],
        "purple" => [128, 0, 128],
        "fuchsia" => [255, 0, 255],
        "green" => [0, 128, 0],
        "lime" => [0, 255, 0],
        "olive" => [128, 128, 0],
        "yellow" => [255, 255, 0],
        "navy" => [0, 0, 128],
        "blue" => [0, 0, 255],
        "teal" => [0, 128, 128],
        "aqua" | "cyan" => [0, 255, 255],
        "orange" => [255, 165, 0],
        "pink" => [255, 192, 203],
        "brown" => [165, 42, 42],
        "magenta" => [255, 0, 255],
        "gold" => [255, 215, 0],
        "violet" => [238, 130, 238],
        "indigo" => [75, 0, 130],
        "coral" => [255, 127, 80],
        "salmon" => [250, 128, 114],
        "khaki" => [240, 230, 140],
        "beige" => [245, 245, 220],
        "ivory" => [255, 255, 240],
        "turquoise" => [64, 224, 208],
        "tan" => [210, 180, 140],
        "skyblue" => [135, 206, 235],
        "steelblue" => [70, 130, 180],
        "darkblue" => [0, 0, 139],
        "darkgreen" => [0, 100, 0],
        "darkred" => [139, 0, 0],
        "lightblue" => [173, 216, 230],
        "lightgreen" => [144, 238, 144],
        "transparent" => return Some([0, 0, 0, 0]),
        "currentcolor" => [0, 0, 0],
        _ => return None,
    };
    Some([rgb[0], rgb[1], rgb[2], 255])
}

/// Parses one serialized canvas `fillStyle` value into straight-alpha RGBA
/// bytes for raster replay. Accepts the forms the setter stores: `#rgb`,
/// `#rgba`, `#rrggbb`, `#rrggbbaa`, named colors, and `rgb()`/`rgba()`
/// (comma syntax, integer or percentage components, alpha as number or
/// percentage). `hsl()`/`hsla()` and `var()` are accepted by the setter
/// (stored verbatim) but are **not** rasterized in this slice — they replay
/// as fully transparent (documented divergence; paints nothing).
fn parse_canvas_color_rgba(serialized: &str) -> Option<[u8; 4]> {
    let s = serialized.trim();
    if let Some(hex) = s.strip_prefix('#') {
        let h = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        return match hex.len() {
            3 | 4 if hex.chars().all(|c| c.is_ascii_hexdigit()) => {
                let d = |c: char| c.to_digit(16).map(|v| (v * 17) as u8);
                let cs: Vec<char> = hex.chars().collect();
                let (r, g, b) = (d(cs[0])?, d(cs[1])?, d(cs[2])?);
                let a = if hex.len() == 4 { d(cs[3])? } else { 255 };
                Some([r, g, b, a])
            }
            6 => Some([h(0)?, h(2)?, h(4)?, 255]),
            8 => Some([h(0)?, h(2)?, h(4)?, h(6)?]),
            _ => None,
        };
    }
    let lower = s.to_ascii_lowercase();
    if let Some(rgb) = named_color_rgba(&lower) {
        return Some(rgb);
    }
    // rgb() / rgba() functional forms (comma-separated legacy syntax).
    let inner = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))
        .and_then(|rest| rest.strip_suffix(')'))?;
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let channel = |p: &str| -> Option<u8> {
        if let Some(pct) = p.strip_suffix('%') {
            let v: f64 = pct.parse().ok()?;
            Some((v.clamp(0.0, 100.0) * 255.0 / 100.0).round() as u8)
        } else {
            let v: f64 = p.parse().ok()?;
            Some(v.round().clamp(0.0, 255.0) as u8)
        }
    };
    let alpha = if parts.len() == 4 {
        let p = parts[3];
        if let Some(pct) = p.strip_suffix('%') {
            let v: f64 = pct.parse().ok()?;
            (v.clamp(0.0, 100.0) / 100.0 * 255.0).round() as u8
        } else {
            let v: f64 = p.parse().ok()?;
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        }
    } else {
        255
    };
    Some([
        channel(parts[0])?,
        channel(parts[1])?,
        channel(parts[2])?,
        alpha,
    ])
}

/// Straight-alpha src-over compositing of `src` over `dst`, in place.
fn canvas_src_over(dst: &mut [u8; 4], src: [u8; 4]) {
    let sa = f32::from(src[3]) / 255.0;
    if sa <= 0.0 {
        return;
    }
    let da = f32::from(dst[3]) / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        *dst = [0, 0, 0, 0];
        return;
    }
    for i in 0..3 {
        let sc = f32::from(src[i]) * sa;
        let dc = f32::from(dst[i]) * da;
        dst[i] = ((sc + dc * (1.0 - sa)) / out_a).round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// Maximum pixels [`rasterize_canvas_ops`] will allocate (64 MiB RGBA).
/// Canvas dimensions themselves are capped at 2^15−1 per spec, whose square
/// would be ~4 GiB — raster replay refuses absurd backing stores instead
/// of allocating them. `putImageData` applies the same cap to its source
/// region.
const MAX_CANVAS_PIXELS: u64 = 16_777_216;

/// Clamp a (possibly fractional, negative or NaN) device pixel index into
/// `0..=max`. Used by the pixel-center coverage helpers so out-of-buffer and
/// non-finite geometry can never index outside the raster.
fn clamp_pixel_index(v: f64, max: u32) -> u32 {
    if v.is_nan() || v <= 0.0 {
        0
    } else if v >= f64::from(max) {
        max
    } else {
        v as u32
    }
}

/// Coordinates of pixels covered by rect `(x, y, w, h)` under the
/// pixel-center rule, clamped to the buffer. Negative widths/heights flip
/// the rect (per spec, `fillRect` with negative dimensions paints the
/// mirrored rectangle). Returns `(x0, y0, x1, y1)` exclusive-end bounds,
/// or `None` when nothing is covered.
///
/// This axis-aligned fast path is used only under the **identity**
/// transform: it clamps infinite extents to the buffer edge, so
/// `fillRect(0, 0, Infinity, 1)` still fills the row. A transformed
/// rectangle takes the polygon path instead (see [`rasterize_canvas_ops`]).
fn canvas_rect_bounds(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    buf_w: u32,
    buf_h: u32,
) -> Option<(u32, u32, u32, u32)> {
    let (x0f, x1f) = if w >= 0.0 { (x, x + w) } else { (x + w, x) };
    let (y0f, y1f) = if h >= 0.0 { (y, y + h) } else { (y + h, y) };
    // Pixel px is covered iff px+0.5 in [x0,x1): px in [ceil(x0-0.5), ceil(x1-0.5))
    let (ax, bx) = (
        clamp_pixel_index((x0f - 0.5).ceil(), buf_w),
        clamp_pixel_index((x1f - 0.5).ceil(), buf_w),
    );
    let (ay, by) = (
        clamp_pixel_index((y0f - 0.5).ceil(), buf_h),
        clamp_pixel_index((y1f - 0.5).ceil(), buf_h),
    );
    if bx <= ax || by <= ay {
        None
    } else {
        Some((ax, ay, bx, by))
    }
}

/// The four corners of rect `(x, y, w, h)` mapped into device space, in
/// winding order. Negative sizes flip the rectangle (the corner order
/// reverses, which the even-odd filler does not care about). Used when a
/// `fillRect`/`clearRect` is recorded under a non-identity transform.
fn canvas_rect_corners(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    transform: CanvasTransform,
) -> Vec<(f64, f64)> {
    let (x0, x1) = if w >= 0.0 { (x, x + w) } else { (x + w, x) };
    let (y0, y1) = if h >= 0.0 { (y, y + h) } else { (y + h, y) };
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
        .iter()
        .map(|&(px, py)| transform.apply(px, py))
        .collect()
}

/// A paint source resolved from a [`CanvasPaintStyle`] and its CTM.
///
/// Gradients are evaluated in **user space**: the op's inverse CTM maps a
/// device pixel center back to user space, that point is projected onto the
/// gradient axis, and the resulting `t` selects or interpolates between
/// stops. A gradient therefore scales and rotates with the CTM exactly like
/// the geometry it paints.
enum CanvasPaint<'a> {
    /// A constant straight-alpha color.
    Solid([u8; 4]),
    /// A linear gradient sampled per pixel.
    Linear {
        /// The recorded gradient description (user space).
        gradient: &'a CanvasLinearGradient,
        /// Offsets and colors parsed from the stops, sorted by offset, with
        /// unparsable (e.g. `hsl()`) colors dropped.
        stops: Vec<(f64, [u8; 4])>,
        /// Device → user transform (`None` when the CTM is singular).
        to_user: Option<CanvasTransform>,
    },
}

impl<'a> CanvasPaint<'a> {
    /// Resolve a recorded paint style. Returns `None` when the style paints
    /// nothing at all (an unparsable color, or a gradient whose every stop
    /// color is unparsable).
    fn resolve(style: &'a CanvasPaintStyle, transform: CanvasTransform) -> Option<CanvasPaint<'a>> {
        match style {
            CanvasPaintStyle::Color(serialized) => {
                Some(CanvasPaint::Solid(parse_canvas_color_rgba(serialized)?))
            }
            CanvasPaintStyle::LinearGradient(gradient) => {
                let mut stops: Vec<(f64, [u8; 4])> = gradient
                    .stops
                    .iter()
                    .filter_map(|stop| {
                        parse_canvas_color_rgba(&stop.color).map(|rgba| (stop.offset, rgba))
                    })
                    .collect();
                if stops.is_empty() {
                    return None;
                }
                // The spec sorts stops by offset; a stable sort keeps
                // insertion order for equal offsets (the later stop wins
                // there, see `sample_gradient`).
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                Some(CanvasPaint::Linear {
                    gradient,
                    stops,
                    to_user: transform.inverse(),
                })
            }
        }
    }

    /// The color this paint contributes at one device pixel center, or
    /// `None` when it contributes nothing (fully transparent).
    fn color_at(&self, device_x: f64, device_y: f64) -> Option<[u8; 4]> {
        match self {
            CanvasPaint::Solid(src) => {
                if src[3] == 0 {
                    None
                } else {
                    Some(*src)
                }
            }
            CanvasPaint::Linear {
                gradient,
                stops,
                to_user,
            } => {
                // A singular CTM collapses the user space to a point; sample
                // the start of the axis (effectively the first stop).
                let (ux, uy) = match to_user {
                    Some(inverse) => inverse.apply(device_x, device_y),
                    None => (gradient.x0, gradient.y0),
                };
                let dx = gradient.x1 - gradient.x0;
                let dy = gradient.y1 - gradient.y0;
                let len_sq = dx * dx + dy * dy;
                let t = if len_sq <= 0.0 {
                    0.0
                } else {
                    ((ux - gradient.x0) * dx + (uy - gradient.y0) * dy) / len_sq
                };
                let color = sample_gradient(stops, t)?;
                if color[3] == 0 {
                    None
                } else {
                    Some(color)
                }
            }
        }
    }
}

/// Component-wise sRGB interpolation between two straight-alpha colors.
/// Channels are rounded half away from zero, which is deterministic
/// (documented simplification: the spec interpolates in premultiplied sRGB).
fn lerp_canvas_color(a: [u8; 4], b: [u8; 4], t: f64) -> [u8; 4] {
    let mix = |from: u8, to: u8| -> u8 {
        (f64::from(from) * (1.0 - t) + f64::from(to) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [
        mix(a[0], b[0]),
        mix(a[1], b[1]),
        mix(a[2], b[2]),
        mix(a[3], b[3]),
    ]
}

/// Sample a sorted stop list at position `t`. A `t` before the first stop
/// uses the first stop's color and a `t` after the last uses the last stop's
/// color (the spec's "extend with the first/last stop" rule). Equal offsets
/// keep insertion order, so the later stop wins for `t` exactly at that
/// offset.
fn sample_gradient(stops: &[(f64, [u8; 4])], t: f64) -> Option<[u8; 4]> {
    let first = *stops.first()?;
    let last = *stops.last()?;
    if t.is_nan() {
        return Some(first.1);
    }
    if t <= first.0 {
        return Some(first.1);
    }
    if t >= last.0 {
        return Some(last.1);
    }
    for window in stops.windows(2) {
        let (offset0, color0) = window[0];
        let (offset1, color1) = window[1];
        if t >= offset0 && t < offset1 {
            let span = offset1 - offset0;
            if span <= 0.0 {
                return Some(color1);
            }
            return Some(lerp_canvas_color(color0, color1, (t - offset0) / span));
        }
    }
    Some(last.1)
}

/// What a covered pixel becomes during raster replay.
#[derive(Clone, Copy)]
enum CanvasRasterTarget<'a> {
    /// Composite the paint source over the existing pixel.
    Paint(&'a CanvasPaint<'a>),
    /// Clear the pixel to transparent black (no compositing).
    Erase,
}

/// The raster buffer plus the coverage target one replay pass writes into.
struct CanvasRaster<'a, 'b> {
    buf: &'a mut [u8],
    width: u32,
    height: u32,
    target: CanvasRasterTarget<'b>,
}

impl CanvasRaster<'_, '_> {
    /// Apply the target to one device pixel. Out-of-bounds pixels are
    /// silently ignored, so callers do not have to pre-clip.
    fn pixel(&mut self, px: i64, py: i64) {
        if px < 0 || py < 0 || px >= i64::from(self.width) || py >= i64::from(self.height) {
            return;
        }
        let stride = self.width as usize;
        let i = (py as usize * stride + px as usize) * 4;
        match self.target {
            CanvasRasterTarget::Erase => self.buf[i..i + 4].fill(0),
            CanvasRasterTarget::Paint(paint) => {
                let Some(src) = paint.color_at(px as f64 + 0.5, py as f64 + 0.5) else {
                    return;
                };
                let mut dst = [
                    self.buf[i],
                    self.buf[i + 1],
                    self.buf[i + 2],
                    self.buf[i + 3],
                ];
                canvas_src_over(&mut dst, src);
                self.buf[i..i + 4].copy_from_slice(&dst);
            }
        }
    }
}

/// Fill the even-odd union of `polygons` (device-space point lists) by the
/// scanline rule:
///
/// 1. Every polygon edge is added to one edge list; horizontal edges are
///    dropped (they never cross a scanline) and edges with non-finite
///    coordinates are dropped too.
/// 2. For each pixel row, the ray `y = row + 0.5` is intersected with every
///    edge using the half-open rule (`y0 <= y < y1`, whichever endpoint is
///    lower) so a vertex shared by two edges is counted exactly once. A
///    non-finite intersection `x` is dropped (documented limitation for
///    coordinates near the f64 limits).
/// 3. The intersection `x` values are sorted and consecutive pairs form
///    covered spans (even-odd: spans 1, 3, 5, … are inside).
/// 4. A pixel is covered when its center `x = column + 0.5` lies in a span's
///    half-open interval, i.e. columns in
///    `[ceil(x0 - 0.5), ceil(x1 - 0.5))`.
///
/// This is the same pixel-center rule `fillRect` uses under the identity
/// transform, so path fills and rect fills agree on edges. Subpaths are
/// implicitly closed for filling, per spec; self-intersecting paths follow
/// the even-odd rule (alternating inside/outside), not the nonzero rule.
fn rasterize_polygons(raster: &mut CanvasRaster<'_, '_>, polygons: &[Vec<(f64, f64)>]) {
    // (x0, y0, x1, y1) per non-horizontal, finite edge.
    let mut edges: Vec<(f64, f64, f64, f64)> = Vec::new();
    for polygon in polygons {
        if polygon.len() < 2 {
            continue;
        }
        for index in 0..polygon.len() {
            let (x0, y0) = polygon[index];
            let (x1, y1) = polygon[(index + 1) % polygon.len()];
            if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
                continue;
            }
            if y0 == y1 {
                continue;
            }
            edges.push((x0, y0, x1, y1));
        }
    }
    if edges.is_empty() {
        return;
    }
    let mut crossings: Vec<f64> = Vec::new();
    for row in 0..raster.height {
        let center_y = f64::from(row) + 0.5;
        crossings.clear();
        for &(x0, y0, x1, y1) in &edges {
            let crosses = if y0 < y1 {
                y0 <= center_y && center_y < y1
            } else {
                y1 <= center_y && center_y < y0
            };
            if crosses {
                let x = x0 + (x1 - x0) * ((center_y - y0) / (y1 - y0));
                // A finite edge can still intersect at a non-finite x when
                // the coordinates are near the f64 limits; dropping the
                // crossing keeps the span list sorted and finite (that edge
                // contributes nothing, the same rule as non-finite edges).
                if x.is_finite() {
                    crossings.push(x);
                }
            }
        }
        if crossings.len() < 2 {
            continue;
        }
        crossings.sort_by(f64::total_cmp);
        let mut index = 0;
        while index + 1 < crossings.len() {
            let (span_start, span_end) = (crossings[index], crossings[index + 1]);
            index += 2;
            // Sorted and finite, so equal bounds are the only degenerate case
            // (a zero-width span covers no pixel center).
            if span_end <= span_start {
                continue;
            }
            let first = clamp_pixel_index((span_start - 0.5).ceil(), raster.width);
            let last = clamp_pixel_index((span_end - 0.5).ceil(), raster.width);
            for column in first..last {
                raster.pixel(i64::from(column), i64::from(row));
            }
        }
    }
}

/// Stroke every subpath with a documented simple DDA rasterizer.
///
/// Model (deterministic, no antialiasing, no joins, caps or mitering):
///
/// 1. Each subpath's points are mapped through the CTM into device space; a
///    subpath with any non-finite device point is skipped entirely.
/// 2. `lineWidth` is rounded to the nearest integer pixel thickness `n`
///    (clamped to `1..=`[`MAX_STROKE_THICKNESS`]). The spec's line width is
///    a *user-space* length, so under a scaling CTM this is device-space
///    thickness rather than the scaled width (documented divergence).
/// 3. Each segment `p → q` is sampled at `ceil(length)` evenly spaced
///    points along its device-space length. `length` is in device pixels,
///    so consecutive samples are at most one pixel apart and a straight
///    approximation cannot skip a pixel column or row.
/// 4. Each sample contributes one pixel per perpendicular offset
///    `k - (n - 1) / 2` for `k in 0..n` (offsets one device pixel apart), by
///    flooring the offset point: the painted pixel is the one *containing*
///    the sample, so a horizontal line at `y = 1` paints row 1.
/// 5. A closed subpath also strokes the segment from its last point back to
///    its first; an open subpath does not. A zero-length segment paints
///    nothing (there are no round caps).
///
/// Consequences stated honestly: a thick diagonal stroke can show small gaps
/// between perpendicular offsets (no antialiasing, no quad filling), and
/// segment ends are square in the sampling sense rather than butt-capped.
fn rasterize_stroke(
    raster: &mut CanvasRaster<'_, '_>,
    subpaths: &[CanvasSubpath],
    line_width: f64,
    transform: CanvasTransform,
) {
    let thickness = if line_width.is_finite() && line_width > 0.0 {
        line_width.round()
    } else {
        1.0
    };
    let thickness = (thickness as i64).clamp(1, MAX_STROKE_THICKNESS);
    for subpath in subpaths {
        if subpath.points.len() < 2 {
            continue;
        }
        let points: Vec<(f64, f64)> = subpath
            .points
            .iter()
            .map(|&(x, y)| transform.apply(x, y))
            .collect();
        if points
            .iter()
            .any(|&(x, y)| !x.is_finite() || !y.is_finite())
        {
            continue;
        }
        let segments = if subpath.closed {
            points.len()
        } else {
            points.len() - 1
        };
        for index in 0..segments {
            let from = points[index];
            let to = points[(index + 1) % points.len()];
            stroke_segment(raster, from, to, thickness);
        }
    }
}

/// Rasterize one device-space segment of a stroke (see [`rasterize_stroke`]
/// for the sampling model).
fn stroke_segment(
    raster: &mut CanvasRaster<'_, '_>,
    from: (f64, f64),
    to: (f64, f64),
    thickness: i64,
) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let length = dx.hypot(dy);
    if !length.is_finite() || length <= 0.0 {
        return;
    }
    // Unit direction and its perpendicular.
    let (ux, uy) = (dx / length, dy / length);
    let (nx, ny) = (-uy, ux);
    let steps = (length.ceil() as i64).clamp(1, MAX_STROKE_STEPS);
    let half = (thickness - 1) as f64 / 2.0;
    for step in 0..=steps {
        let t = step as f64 / steps as f64;
        let sample_x = from.0 + dx * t;
        let sample_y = from.1 + dy * t;
        for k in 0..thickness {
            let offset = k as f64 - half;
            raster.pixel(
                (sample_x + nx * offset).floor() as i64,
                (sample_y + ny * offset).floor() as i64,
            );
        }
    }
}

/// Replays recorded canvas ops onto a fresh transparent straight-RGBA
/// buffer of `width`×`height` pixels, in call order.
///
/// `Save`/`Restore` are no-ops here (the recording captured the effective
/// style, line width and CTM at each paint). Coverage is pixel-center based
/// and deterministic:
///
/// - `fillRect`/`clearRect` under the identity transform use the
///   pixel-center rectangle rule (negative sizes flip; infinite extents
///   clamp to the buffer edge).
/// - `fillRect`/`clearRect` under any other transform fill their four
///   transformed corners as a polygon with the even-odd scanline rule, and
///   paint nothing when a transformed corner is non-finite.
/// - `fill` fills all subpaths together as closed polygons with the
///   even-odd rule (so holes work).
/// - `stroke` uses the DDA model documented on [`rasterize_stroke`].
/// - `putImageData` copies its bytes verbatim, clipped to the buffer.
///
/// Returns `None` when the requested backing store exceeds
/// [`MAX_CANVAS_PIXELS`].
fn rasterize_canvas_ops(ops: &[CanvasOp], width: u32, height: u32) -> Option<Vec<u8>> {
    if u64::from(width) * u64::from(height) > MAX_CANVAS_PIXELS {
        return None;
    }
    let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
    let stride = width as usize;
    for op in ops {
        match op {
            CanvasOp::FillRect {
                x,
                y,
                width: w,
                height: h,
                fill_style,
                transform,
            } => {
                let Some(paint) = CanvasPaint::resolve(fill_style, *transform) else {
                    continue;
                };
                let mut raster = CanvasRaster {
                    buf: &mut buf,
                    width,
                    height,
                    target: CanvasRasterTarget::Paint(&paint),
                };
                if transform.is_identity() {
                    if let Some((x0, y0, x1, y1)) =
                        canvas_rect_bounds(*x, *y, *w, *h, width, height)
                    {
                        for py in y0..y1 {
                            for px in x0..x1 {
                                raster.pixel(i64::from(px), i64::from(py));
                            }
                        }
                    }
                } else {
                    let corners = canvas_rect_corners(*x, *y, *w, *h, *transform);
                    if corners
                        .iter()
                        .all(|&(px, py)| px.is_finite() && py.is_finite())
                    {
                        rasterize_polygons(&mut raster, &[corners]);
                    }
                }
            }
            CanvasOp::ClearRect {
                x,
                y,
                width: w,
                height: h,
                transform,
            } => {
                let mut raster = CanvasRaster {
                    buf: &mut buf,
                    width,
                    height,
                    target: CanvasRasterTarget::Erase,
                };
                if transform.is_identity() {
                    if let Some((x0, y0, x1, y1)) =
                        canvas_rect_bounds(*x, *y, *w, *h, width, height)
                    {
                        for py in y0..y1 {
                            for px in x0..x1 {
                                raster.pixel(i64::from(px), i64::from(py));
                            }
                        }
                    }
                } else {
                    let corners = canvas_rect_corners(*x, *y, *w, *h, *transform);
                    if corners
                        .iter()
                        .all(|&(px, py)| px.is_finite() && py.is_finite())
                    {
                        rasterize_polygons(&mut raster, &[corners]);
                    }
                }
            }
            CanvasOp::Fill {
                subpaths,
                fill_style,
                transform,
            } => {
                let Some(paint) = CanvasPaint::resolve(fill_style, *transform) else {
                    continue;
                };
                let polygons: Vec<Vec<(f64, f64)>> = subpaths
                    .iter()
                    .map(|subpath| {
                        subpath
                            .points
                            .iter()
                            .map(|&(x, y)| transform.apply(x, y))
                            .collect()
                    })
                    .collect();
                let mut raster = CanvasRaster {
                    buf: &mut buf,
                    width,
                    height,
                    target: CanvasRasterTarget::Paint(&paint),
                };
                rasterize_polygons(&mut raster, &polygons);
            }
            CanvasOp::Stroke {
                subpaths,
                stroke_style,
                line_width,
                transform,
            } => {
                let Some(paint) = CanvasPaint::resolve(stroke_style, *transform) else {
                    continue;
                };
                let mut raster = CanvasRaster {
                    buf: &mut buf,
                    width,
                    height,
                    target: CanvasRasterTarget::Paint(&paint),
                };
                rasterize_stroke(&mut raster, subpaths, *line_width, *transform);
            }
            CanvasOp::PutImageData {
                dx,
                dy,
                width: source_width,
                height: source_height,
                data,
            } => {
                let source_stride = *source_width as usize * 4;
                if source_stride == 0 {
                    continue;
                }
                for row in 0..*source_height {
                    for column in 0..*source_width {
                        let px = i64::from(*dx) + i64::from(column);
                        let py = i64::from(*dy) + i64::from(row);
                        if px < 0 || py < 0 || px >= i64::from(width) || py >= i64::from(height) {
                            continue;
                        }
                        let source_index = row as usize * source_stride + column as usize * 4;
                        if source_index + 4 > data.len() {
                            continue;
                        }
                        let destination_index = (py as usize * stride + px as usize) * 4;
                        // putImageData replaces pixels outright: no
                        // compositing, no alpha blending (per spec).
                        buf[destination_index..destination_index + 4]
                            .copy_from_slice(&data[source_index..source_index + 4]);
                    }
                }
            }
            CanvasOp::Save | CanvasOp::Restore => {}
        }
    }
    Some(buf)
}

/// Serialize a `fillStyle` assignment per the HTML spec's "serializing a
/// CSS color" rules for the supported subset: a `#rgb`/`#rrggbb` hex color
/// normalizes to lowercase `#rrggbb` (`#rgb` is expanded), a named color or
/// an `rgb()`/`rgba()` function is stored verbatim (trimmed), and anything
/// else is **ignored** — the setter is a no-op and the previous value is
/// kept, exactly like the spec's "if the new value cannot be parsed as a
/// color, ignore it" rule. CSS-wide keywords (`inherit`, `initial`, …) are
/// not colors and are likewise ignored. The initial value is `#000000`.
///
/// Documented divergences: functional colors are not re-serialized to a
/// canonical form, and `hsl()`/`hsla()`/`var()` values are stored verbatim
/// but replay as transparent (see [`parse_canvas_color_rgba`]).
/// `CanvasGradient` assignment is handled before this function is reached
/// (see `make_canvas_context_value`); a `CanvasPattern` is not representable,
/// so a non-gradient object goes through ToString (`[object Object]`) and is
/// ignored as an unparsable color. Hex with alpha (`#rgba`, `#rrggbbaa`)
/// does expand/serialize canonically.
fn parse_canvas_style(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        if matches!(hex.len(), 3 | 4) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            // `#rgb` expands to `#rrggbb`; `#rgba` to `#rrggbbaa` (the
            // spec's serialization of an sRGB color with alpha).
            let lower = hex.to_ascii_lowercase();
            let mut out = String::with_capacity(9);
            out.push('#');
            for ch in lower.chars() {
                out.push(ch);
                out.push(ch);
            }
            return Some(out);
        }
        if matches!(hex.len(), 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(trimmed.to_ascii_lowercase());
        }
        return None;
    }
    if is_color_value(trimmed) && !is_css_wide_keyword(&trimmed.to_ascii_lowercase()) {
        return Some(trimmed.to_string());
    }
    None
}

/// Read one canvas dimension (`width`/`height`) from its content attribute:
/// the attribute parsed as a non-negative integer, falling back to the
/// spec default (300×150) when it is missing or unparsable. Negative values
/// clamp to 0, matching the WebIDL `unsigned long` conversion the spec
/// applies to the IDL attributes.
fn canvas_dimension(doc: &Document, id: NodeId, attr: &str, default: u64) -> u64 {
    match doc
        .attribute(id, attr)
        .and_then(|v| v.trim().parse::<i64>().ok())
    {
        Some(v) if v > 0 => v as u64,
        Some(_) => 0,
        None => default,
    }
}

/// Serialize a canvas dimension assignment back to its content attribute.
/// This is the spec's reflected-attribute behavior: the IDL setter writes
/// the (WebIDL-converted) value into the `"width"`/`"height"` attribute, so
/// `setAttribute('width', '50')` and `canvas.width = 50` interoperate.
fn store_canvas_dimension(
    doc: &mut Document,
    id: NodeId,
    attr: &str,
    value: u64,
) -> Result<(), JsError> {
    doc.set_attribute(id, attr, &value.to_string())
        .map_err(dom_error)
}

/// WebIDL `unsigned long` conversion for a canvas width/height assignment:
/// ToNumber, then modulo 2^32, then clamp to the canvas maximum (the HTML
/// spec caps both dimensions — 2^15−1 in the spec text — so absurd values
/// cannot ask for an unbounded backing store). `NaN` converts to 0.
fn canvas_dimension_from_js(value: &Value) -> Result<u64, JsError> {
    let n = value.to_number()?;
    if n.is_nan() {
        return Ok(0);
    }
    // JS numbers are f64; fit them into u32 the way WebIDL does (mod 2^32),
    // handling negatives and infinities the way `as u32` wrapping casts do.
    let wrapped = n.rem_euclid(4_294_967_296.0) as u64;
    Ok(wrapped.min(32_767))
}

/// WebIDL `double` conversion for a `fillRect`/`clearRect` argument: the
/// script value's ToNumber, with `NaN` becoming 0 (the `unrestricted
/// double` → finite conversion the Canvas spec applies). Missing arguments
/// read as 0, matching the WebIDL default for omitted arguments.
fn canvas_number_arg(args: &[Value], index: usize) -> Result<f64, JsError> {
    match args.get(index) {
        None => Ok(0.0),
        Some(v) => {
            let n = v.to_number()?;
            Ok(if n.is_nan() { 0.0 } else { n })
        }
    }
}

/// WebIDL `long` conversion for `putImageData`'s `dx`/`dy`: ToNumber, then
/// truncation toward zero and wrapping modulo 2^32 into the signed range
/// (`NaN`/`±Infinity` convert to 0, as WebIDL's `long` conversion requires).
fn canvas_long_arg(args: &[Value], index: usize) -> Result<i32, JsError> {
    let n = match args.get(index) {
        None => return Ok(0),
        Some(v) => v.to_number()?,
    };
    if !n.is_finite() {
        return Ok(0);
    }
    // `rem_euclid` maps any finite value into `0.0..2^32` (including huge
    // magnitudes and negatives), giving the modulo step of the algorithm.
    let wrapped = n.trunc().rem_euclid(4_294_967_296.0);
    Ok(if wrapped >= 2_147_483_648.0 {
        (wrapped - 4_294_967_296.0) as i32
    } else {
        wrapped as i32
    })
}

/// WebIDL `double` conversion that throws on `NaN`/`±Infinity` — the
/// conversion the canvas transform and gradient-create methods use (the
/// spec makes those arguments `double`, which rejects non-finite values,
/// unlike the `unrestricted double` used by `fillRect`).
fn canvas_finite_arg(args: &[Value], index: usize) -> Result<f64, JsError> {
    let value = args.get(index).ok_or_else(|| {
        type_error(format!(
            "CanvasRenderingContext2D method requires argument {}",
            index + 1
        ))
    })?;
    let n = value.to_number()?;
    if !n.is_finite() {
        return Err(type_error(
            "CanvasRenderingContext2D method arguments must be finite numbers",
        ));
    }
    Ok(n)
}

/// ECMA-262 `ToUint8Clamp`: clamp to `0..=255`, rounding half to even.
/// `NaN` converts to 0. Used for `putImageData` source values, which are a
/// plain Array here instead of a `Uint8ClampedArray` (documented
/// divergence), so the conversion is applied explicitly.
fn to_uint8_clamp(n: f64) -> u8 {
    if n.is_nan() || n <= 0.0 {
        return 0;
    }
    if n >= 255.0 {
        return 255;
    }
    let floor = n.floor();
    let fraction = n - floor;
    if fraction < 0.5 {
        floor as u8
    } else if fraction > 0.5 {
        (floor + 1.0) as u8
    } else if (floor as u64).is_multiple_of(2) {
        floor as u8
    } else {
        (floor + 1.0) as u8
    }
}

/// Flatten the context's path-building commands into paintable subpaths.
///
/// `closePath` marks the current subpath closed and, per spec, leaves the
/// current point at that subpath's start; a `lineTo` afterwards therefore
/// begins a new subpath at that start point. A `lineTo` with no subpath open
/// acts like `moveTo` (the spec's rule), and a `closePath` with no subpath
/// open is a no-op.
fn flatten_canvas_path(segments: &[CanvasPathSegment]) -> Vec<CanvasSubpath> {
    let mut subpaths: Vec<CanvasSubpath> = Vec::new();
    // The open subpath's points; `None` when no subpath is being built.
    let mut current: Option<Vec<(f64, f64)>> = None;
    // Start point of the last closed subpath, for a `lineTo` that follows a
    // `closePath`.
    let mut pending_start: Option<(f64, f64)> = None;
    for segment in segments {
        match *segment {
            CanvasPathSegment::MoveTo { x, y } => {
                if let Some(points) = current.take() {
                    subpaths.push(CanvasSubpath {
                        points,
                        closed: false,
                    });
                }
                current = Some(vec![(x, y)]);
                pending_start = None;
            }
            CanvasPathSegment::LineTo { x, y } => match current.as_mut() {
                Some(points) => points.push((x, y)),
                None => {
                    let start = pending_start.take().unwrap_or((x, y));
                    let mut points = vec![start];
                    if start != (x, y) {
                        points.push((x, y));
                    }
                    current = Some(points);
                }
            },
            CanvasPathSegment::Close => {
                if let Some(points) = current.take() {
                    if let Some(&start) = points.first() {
                        subpaths.push(CanvasSubpath {
                            points,
                            closed: true,
                        });
                        pending_start = Some(start);
                    }
                }
            }
        }
    }
    if let Some(points) = current.take() {
        subpaths.push(CanvasSubpath {
            points,
            closed: false,
        });
    }
    subpaths
}

/// Read the gradient token hidden on a `CanvasGradient` wrapper object.
fn gradient_token_of(value: &Value) -> Option<u64> {
    let Value::Object(object) = value else {
        return None;
    };
    let guard = object.borrow();
    match guard.props.get(GRADIENT_TOKEN_KEY) {
        Some(Property::Data(Value::Number(n))) => Some(*n as u64),
        _ => None,
    }
}

/// Resolve a context style for the `fillStyle`/`strokeStyle` getters: colors
/// serialize to a string, gradients hand back the identical object (the
/// spec's union), so `ctx.fillStyle === myGradient` is observable.
fn canvas_style_value(host: &HostRef, style: &CanvasStyle) -> Value {
    match style {
        CanvasStyle::Color(serialized) => Value::str(serialized.clone()),
        CanvasStyle::Gradient(token) => host
            .gradient_values
            .borrow()
            .get(token)
            .cloned()
            .unwrap_or(Value::Undefined),
    }
}

/// Resolve a context style into the serialized paint recorded on an op.
/// Returns `None` only when the gradient state has vanished (it never does
/// for a live context), in which case the paint is not recorded.
fn canvas_paint_style_of(host: &HostRef, style: &CanvasStyle) -> Option<CanvasPaintStyle> {
    match style {
        CanvasStyle::Color(serialized) => Some(CanvasPaintStyle::Color(serialized.clone())),
        CanvasStyle::Gradient(token) => {
            let state = host.gradient_states.borrow().get(token).cloned()?;
            let gradient = state.borrow();
            Some(CanvasPaintStyle::LinearGradient(CanvasLinearGradient {
                x0: gradient.x0,
                y0: gradient.y0,
                x1: gradient.x1,
                y1: gradient.y1,
                stops: gradient.stops.clone(),
            }))
        }
    }
}

/// Read one `ImageData`-like dimension (`width`/`height`) for
/// `putImageData`. The stand-in object is the plain `{width, height, data}`
/// shape `getImageData` returns; values follow the WebIDL `unsigned long`
/// conversion loosely (non-finite, negative and zero read as 0) and are
/// clamped to `u32`. Documented divergence: there is no real `ImageData`
/// interface to brand-check, so any object with those members is accepted.
fn image_data_dimension(image: &Value, key: &str) -> Result<u32, JsError> {
    let n = get_prop(image, key).to_number()?;
    if !n.is_finite() || n <= 0.0 {
        return Ok(0);
    }
    Ok(n.min(f64::from(u32::MAX)) as u32)
}

/// Create one `CanvasGradient` wrapper for a linear gradient, registering its
/// Rust state and caching the JS object so `fillStyle` can return it
/// reference-identically.
fn make_linear_gradient_value(host: &HostRef, x0: f64, y0: f64, x1: f64, y1: f64) -> Value {
    let token = host.next_gradient_token();
    host.gradient_states.borrow_mut().insert(
        token,
        Rc::new(RefCell::new(LinearGradientState {
            x0,
            y0,
            x1,
            y1,
            stops: Vec::new(),
        })),
    );
    let object = JsObject::ordinary(None);
    let add_host = host.clone();
    let add_color_stop = native("CanvasGradient.addColorStop", move |this, args| {
        let this = this.ok_or_else(|| {
            type_error("CanvasGradient.addColorStop called with a non-object this")
        })?;
        let token = gradient_token_of(&this).ok_or_else(|| {
            type_error("CanvasGradient.addColorStop called on an unexpected object")
        })?;
        let state = add_host
            .gradient_states
            .borrow()
            .get(&token)
            .cloned()
            .ok_or_else(|| type_error("CanvasGradient state no longer exists"))?;
        // Both arguments are required by the IDL (`double offset,
        // CSSOMString color`); a short call is a TypeError.
        if args.len() < 2 {
            return Err(type_error(
                "CanvasGradient.addColorStop requires an offset and a color",
            ));
        }
        let offset = args[0].to_number()?;
        // The spec's IDL uses `double` (non-finite throws) and then requires
        // 0 <= offset <= 1 (IndexSizeError); both surface as TypeError here.
        if !offset.is_finite() || !(0.0..=1.0).contains(&offset) {
            return Err(type_error(
                "CanvasGradient.addColorStop: offset must be finite and between 0 and 1",
            ));
        }
        let raw_color = args[1].to_js_string()?;
        // An unparsable color is a SyntaxError in the spec; TypeError here.
        let color = parse_canvas_style(&raw_color)
            .ok_or_else(|| type_error("CanvasGradient.addColorStop: invalid color"))?;
        state
            .borrow_mut()
            .stops
            .push(CanvasColorStop { offset, color });
        Ok(Value::Undefined)
    });
    {
        let mut guard = object.borrow_mut();
        set_data(&mut guard, GRADIENT_TOKEN_KEY, Value::Number(token as f64));
        set_data(&mut guard, "addColorStop", add_color_stop);
    }
    let value = Value::Object(object);
    host.gradient_values
        .borrow_mut()
        .insert(token, value.clone());
    value
}

/// CRC-32 (IEEE, reflected `0xEDB88320`) for PNG chunk checksums — the
/// same table-free bitwise form the renderer's PNG writer uses.
fn png_crc32(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Encodes a straight-RGBA buffer as PNG bytes: signature, IHDR (8-bit
/// RGBA), one IDAT with a stored (uncompressed) zlib stream of scanlines
/// with filter type 0, IEND. Kept local so `gudea-webapi` needs no
/// renderer dependency for `toDataURL` (stored blocks are larger but
/// universally decodable, and encoder determinism aids tests). Zero-area
/// buffers encode as a 0×0 IHDR with an empty IDAT stream (browsers
/// throw for 0×0 `toDataURL` in some engines; here it simply encodes —
/// documented divergence).
fn encode_png_stored_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc_data = Vec::with_capacity(4 + data.len());
        crc_data.extend_from_slice(kind);
        crc_data.extend_from_slice(data);
        out.extend_from_slice(&png_crc32(&crc_data).to_be_bytes());
    }
    let stride = width as usize * 4;
    let mut raw = Vec::with_capacity((stride + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0u8);
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }
    // zlib stream of stored DEFLATE blocks (max 65535 bytes each):
    // header 0x78 0x01, blocks, Adler-32 (big-endian) of the raw data.
    let mut zlib: Vec<u8> = vec![0x78, 0x01];
    if raw.is_empty() {
        zlib.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    } else {
        let mut chunks = raw.chunks(65_535).peekable();
        while let Some(chunk) = chunks.next() {
            let last = chunks.peek().is_none();
            zlib.push(if last { 1 } else { 0 });
            let len = chunk.len() as u16;
            zlib.extend_from_slice(&len.to_le_bytes());
            zlib.extend_from_slice(&(!len).to_le_bytes());
            zlib.extend_from_slice(chunk);
        }
    }
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    write_chunk(&mut out, b"IHDR", &ihdr);
    write_chunk(&mut out, b"IDAT", &zlib);
    write_chunk(&mut out, b"IEND", &[]);
    out
}

/// The current RGBA raster plus dimensions for one canvas node, if it has
/// a 2d context. Shared by `getImageData` and `toDataURL`.
fn canvas_raster(host: &HostRef, id: NodeId) -> Option<(u32, u32, Vec<u8>)> {
    host.canvas_context_tokens.borrow().get(&id)?;
    let (ops, width, height) = {
        let doc = host.doc.borrow();
        (
            host.canvas_ops_for_node(id),
            canvas_dimension(&doc, id, "width", CANVAS_DEFAULT_WIDTH),
            canvas_dimension(&doc, id, "height", CANVAS_DEFAULT_HEIGHT),
        )
    };
    let (w, h) = (width as u32, height as u32);
    let pixels = rasterize_canvas_ops(&ops, w, h)?;
    Some((w, h, pixels))
}

/// Resolve the shared state hidden inside a JS canvas-context object.
/// Non-context objects and primitives are rejected.
fn canvas_context_state_of(
    host: &HostRef,
    this: Option<&Value>,
) -> Result<Rc<RefCell<CanvasContextState>>, JsError> {
    let obj = match this {
        Some(Value::Object(o)) => o,
        _ => {
            return Err(type_error(
                "CanvasRenderingContext2D method called with a non-object this",
            ))
        }
    };
    let token = {
        let guard = obj.borrow();
        match guard.props.get(CANVAS_CONTEXT_TOKEN_KEY) {
            Some(Property::Data(Value::Number(n))) => *n as u64,
            _ => {
                return Err(type_error(
                    "CanvasRenderingContext2D method called on an unexpected object",
                ))
            }
        }
    };
    host.canvas_context_states
        .borrow()
        .get(&token)
        .cloned()
        .ok_or_else(|| type_error("CanvasRenderingContext2D state no longer exists"))
}

/// Build the JS `CanvasRenderingContext2D`-subset wrapper for a state
/// registered under `token`.
///
/// Documented subset:
///
/// - **Styles and state:** `fillStyle` / `strokeStyle` (color strings are
///   serialized per [`parse_canvas_style`] and unparsable assignments are
///   ignored; assigning a `CanvasGradient` stores the gradient itself),
///   `lineWidth` (positive finite values only), `save()`/`restore()` of the
///   drawing state, and the `canvas` back-reference.
/// - **Rectangles:** `fillRect`, `clearRect`.
/// - **Paths (polylines only):** `beginPath`, `moveTo`, `lineTo`,
///   `closePath`, `rect`, `fill`, `stroke`. No curves, no `fillRule`
///   argument (even-odd is the only fill rule), no `Path2D`.
/// - **Transforms:** `translate`, `scale`, `setTransform`,
///   `resetTransform` — a 2×3 affine CTM, captured per paint op.
/// - **Gradients:** `createLinearGradient` with `addColorStop`;
///   `createRadialGradient` returns `null` (documented non-goal).
/// - **Pixels:** `getImageData` (replays the recording; `data` is a plain
///   Array — see the method docs) and `putImageData` (accepts that same
///   plain-object shape and writes bytes verbatim).
///
/// Painting calls **record** into [`CanvasContextState::ops`];
/// [`Runtime::canvas_ops_for_test`] exposes the recording as a test seam and
/// [`Runtime::canvas_rgba_for_test`] replays it to pixels.
///
/// Everything else on the real interface — `toBlob` (needs async tasks),
/// `strokeRect`, `fillText`/`strokeText`/`measureText`, `bezierCurveTo`/
/// `quadraticCurveTo`/`arc`/`ellipse`, `clip`, `drawImage`, `isPointInPath`,
/// `createPattern`, `transform`, `rotate`, `getTransform`/`DOMMatrix`,
/// `globalAlpha`/`globalCompositeOperation`, `filter`, `shadow*`,
/// `imageSmoothing*`, `Path2D`, `OffscreenCanvas` — does not exist here and
/// throws a `TypeError` on use ("… is not a function"), which is falsier
/// than a browser but never silently wrong-painting. `toBlob` is
/// deliberately **not faked**: a synchronous stand-in would misrepresent the
/// spec's asynchronous contract, so the member is absent and calling it
/// throws (the existing behavior for unknown members).
fn make_canvas_context_value(host: &HostRef, token: u64) -> Value {
    let obj = JsObject::ordinary(None);
    {
        let mut guard = obj.borrow_mut();
        set_data(
            &mut guard,
            CANVAS_CONTEXT_TOKEN_KEY,
            Value::Number(token as f64),
        );
    }

    let fill_get_host = host.clone();
    let fill_style_get = native("get CanvasRenderingContext2D.fillStyle", move |this, _| {
        let state = canvas_context_state_of(&fill_get_host, this.as_ref())?;
        let style = state.borrow().drawing.fill_style.clone();
        Ok(canvas_style_value(&fill_get_host, &style))
    });
    let fill_set_host = host.clone();
    let fill_style_set = native(
        "set CanvasRenderingContext2D.fillStyle",
        move |this, args| {
            let state = canvas_context_state_of(&fill_set_host, this.as_ref())?;
            let value = args.first().cloned().unwrap_or(Value::Undefined);
            // The spec's `fillStyle` is a union of DOMString, CanvasGradient
            // and CanvasPattern; a gradient assignment stores the gradient
            // object (patterns are unsupported, documented).
            if let Some(gradient) = gradient_token_of(&value) {
                state.borrow_mut().drawing.fill_style = CanvasStyle::Gradient(gradient);
                return Ok(Value::Undefined);
            }
            let raw = value.to_js_string()?;
            // An unparsable assignment is ignored (previous value kept), per
            // the spec; see `parse_canvas_style`.
            if let Some(serialized) = parse_canvas_style(&raw) {
                state.borrow_mut().drawing.fill_style = CanvasStyle::Color(serialized);
            }
            Ok(Value::Undefined)
        },
    );

    let stroke_get_host = host.clone();
    let stroke_style_get = native(
        "get CanvasRenderingContext2D.strokeStyle",
        move |this, _| {
            let state = canvas_context_state_of(&stroke_get_host, this.as_ref())?;
            let style = state.borrow().drawing.stroke_style.clone();
            Ok(canvas_style_value(&stroke_get_host, &style))
        },
    );
    let stroke_set_host = host.clone();
    let stroke_style_set = native(
        "set CanvasRenderingContext2D.strokeStyle",
        move |this, args| {
            let state = canvas_context_state_of(&stroke_set_host, this.as_ref())?;
            let value = args.first().cloned().unwrap_or(Value::Undefined);
            if let Some(gradient) = gradient_token_of(&value) {
                state.borrow_mut().drawing.stroke_style = CanvasStyle::Gradient(gradient);
                return Ok(Value::Undefined);
            }
            let raw = value.to_js_string()?;
            if let Some(serialized) = parse_canvas_style(&raw) {
                state.borrow_mut().drawing.stroke_style = CanvasStyle::Color(serialized);
            }
            Ok(Value::Undefined)
        },
    );

    let line_width_get_host = host.clone();
    let line_width_get = native("get CanvasRenderingContext2D.lineWidth", move |this, _| {
        let state = canvas_context_state_of(&line_width_get_host, this.as_ref())?;
        let line_width = state.borrow().drawing.line_width;
        Ok(Value::Number(line_width))
    });
    let line_width_set_host = host.clone();
    let line_width_set = native(
        "set CanvasRenderingContext2D.lineWidth",
        move |this, args| {
            let state = canvas_context_state_of(&line_width_set_host, this.as_ref())?;
            let value = args.first().cloned().unwrap_or(Value::Undefined);
            let n = value.to_number()?;
            // The spec ignores zero, negative, NaN and infinite assignments,
            // leaving the previous value in place.
            if n.is_finite() && n > 0.0 {
                state.borrow_mut().drawing.line_width = n;
            }
            Ok(Value::Undefined)
        },
    );

    let fill_rect_host = host.clone();
    let fill_rect = native("CanvasRenderingContext2D.fillRect", move |this, args| {
        let state = canvas_context_state_of(&fill_rect_host, this.as_ref())?;
        let x = canvas_number_arg(args, 0)?;
        let y = canvas_number_arg(args, 1)?;
        let width = canvas_number_arg(args, 2)?;
        let height = canvas_number_arg(args, 3)?;
        let (style, transform) = {
            let guard = state.borrow();
            (guard.drawing.fill_style.clone(), guard.drawing.transform)
        };
        let Some(fill_style) = canvas_paint_style_of(&fill_rect_host, &style) else {
            return Ok(Value::Undefined);
        };
        state.borrow_mut().ops.push(CanvasOp::FillRect {
            x,
            y,
            width,
            height,
            fill_style,
            transform,
        });
        Ok(Value::Undefined)
    });

    let clear_rect_host = host.clone();
    let clear_rect = native("CanvasRenderingContext2D.clearRect", move |this, args| {
        let state = canvas_context_state_of(&clear_rect_host, this.as_ref())?;
        let x = canvas_number_arg(args, 0)?;
        let y = canvas_number_arg(args, 1)?;
        let width = canvas_number_arg(args, 2)?;
        let height = canvas_number_arg(args, 3)?;
        let transform = state.borrow().drawing.transform;
        state.borrow_mut().ops.push(CanvasOp::ClearRect {
            x,
            y,
            width,
            height,
            transform,
        });
        Ok(Value::Undefined)
    });

    let save_host = host.clone();
    let save = native("CanvasRenderingContext2D.save", move |this, _| {
        let state = canvas_context_state_of(&save_host, this.as_ref())?;
        let mut state = state.borrow_mut();
        let saved = state.drawing.clone();
        state.stack.push(saved);
        state.ops.push(CanvasOp::Save);
        Ok(Value::Undefined)
    });

    let restore_host = host.clone();
    let restore = native("CanvasRenderingContext2D.restore", move |this, _| {
        let state = canvas_context_state_of(&restore_host, this.as_ref())?;
        let mut state = state.borrow_mut();
        // Restoring an empty stack is a silent no-op, as in the spec.
        if let Some(saved) = state.stack.pop() {
            state.drawing = saved;
        }
        state.ops.push(CanvasOp::Restore);
        Ok(Value::Undefined)
    });

    // `ctx.canvas`: back-reference to the owning element (reference-stable
    // through the host's element-value cache).
    let canvas_get_host = host.clone();
    let canvas_get = native("get CanvasRenderingContext2D.canvas", move |this, _| {
        let state = canvas_context_state_of(&canvas_get_host, this.as_ref())?;
        let node = state.borrow().node;
        Ok(element_value(&canvas_get_host, node))
    });

    // `getImageData(x, y, w, h)`: reads pixels from the current raster
    // (recorded ops replayed over a transparent buffer). Returns a plain
    // object `{width, height, data}` where `data` is a plain JS Array of
    // byte numbers — the documented stand-in for `ImageData`'s
    // `Uint8ClampedArray` (this engine has no typed arrays). Pixels
    // outside the canvas read as transparent black. Zero width/height
    // throws a TypeError (stand-in for the spec's IndexSizeError);
    // negative dimensions flip the rectangle, per spec.
    let gid_host = host.clone();
    let get_image_data = native(
        "CanvasRenderingContext2D.getImageData",
        move |this, args| {
            let state = canvas_context_state_of(&gid_host, this.as_ref())?;
            let node = state.borrow().node;
            drop(state);
            let sx = canvas_number_arg(args, 0)?;
            let sy = canvas_number_arg(args, 1)?;
            let sw = canvas_number_arg(args, 2)?;
            let sh = canvas_number_arg(args, 3)?;
            if sw == 0.0 || sh == 0.0 {
                return Err(type_error(
                    "CanvasRenderingContext2D.getImageData: width and height must be non-zero",
                ));
            }
            let (x0f, x1f) = if sw >= 0.0 {
                (sx, sx + sw)
            } else {
                (sx + sw, sx)
            };
            let (y0f, y1f) = if sh >= 0.0 {
                (sy, sy + sh)
            } else {
                (sy + sh, sy)
            };
            let out_w = (x1f - x0f).abs().ceil() as u32;
            let out_h = (y1f - y0f).abs().ceil() as u32;
            if u64::from(out_w) * u64::from(out_h) > MAX_CANVAS_PIXELS {
                return Err(type_error(
                    "CanvasRenderingContext2D.getImageData: region too large",
                ));
            }
            let (bw, bh, pixels) = canvas_raster(&gid_host, node).unwrap_or((0, 0, Vec::new()));
            let mut data: Vec<f64> = Vec::with_capacity((out_w as usize) * (out_h as usize) * 4);
            for oy in 0..out_h {
                for ox in 0..out_w {
                    // Sample at the source pixel containing the region point.
                    let src_x = (x0f + f64::from(ox)).floor();
                    let src_y = (y0f + f64::from(oy)).floor();
                    let inside = src_x >= 0.0
                        && src_y >= 0.0
                        && src_x < f64::from(bw)
                        && src_y < f64::from(bh);
                    if inside {
                        let i = ((src_y as usize) * (bw as usize) + (src_x as usize)) * 4;
                        data.push(f64::from(pixels[i]));
                        data.push(f64::from(pixels[i + 1]));
                        data.push(f64::from(pixels[i + 2]));
                        data.push(f64::from(pixels[i + 3]));
                    } else {
                        data.extend_from_slice(&[0.0, 0.0, 0.0, 0.0]);
                    }
                }
            }
            let obj = JsObject::ordinary(None);
            let value = Value::Object(obj.clone());
            let data_obj = JsObject::array();
            data_obj.borrow_mut().elements =
                data.into_iter().map(|n| Some(Value::Number(n))).collect();
            let data_value = Value::Object(data_obj);
            {
                let mut guard = obj.borrow_mut();
                set_data(&mut guard, "width", Value::Number(f64::from(out_w)));
                set_data(&mut guard, "height", Value::Number(f64::from(out_h)));
                set_data(&mut guard, "data", data_value);
            }
            Ok(value)
        },
    );

    // --- path building -----------------------------------------------------
    // These only touch the context's current path; they record nothing. The
    // path is painted by `fill()`/`stroke()`, which snapshot it into an op.
    let begin_path_host = host.clone();
    let begin_path = native("CanvasRenderingContext2D.beginPath", move |this, _| {
        let state = canvas_context_state_of(&begin_path_host, this.as_ref())?;
        state.borrow_mut().path.clear();
        Ok(Value::Undefined)
    });

    let move_to_host = host.clone();
    let move_to = native("CanvasRenderingContext2D.moveTo", move |this, args| {
        let state = canvas_context_state_of(&move_to_host, this.as_ref())?;
        let x = canvas_number_arg(args, 0)?;
        let y = canvas_number_arg(args, 1)?;
        state
            .borrow_mut()
            .path
            .push(CanvasPathSegment::MoveTo { x, y });
        Ok(Value::Undefined)
    });

    let line_to_host = host.clone();
    let line_to = native("CanvasRenderingContext2D.lineTo", move |this, args| {
        let state = canvas_context_state_of(&line_to_host, this.as_ref())?;
        let x = canvas_number_arg(args, 0)?;
        let y = canvas_number_arg(args, 1)?;
        state
            .borrow_mut()
            .path
            .push(CanvasPathSegment::LineTo { x, y });
        Ok(Value::Undefined)
    });

    let close_path_host = host.clone();
    let close_path = native("CanvasRenderingContext2D.closePath", move |this, _| {
        let state = canvas_context_state_of(&close_path_host, this.as_ref())?;
        state.borrow_mut().path.push(CanvasPathSegment::Close);
        Ok(Value::Undefined)
    });

    // `rect(x, y, w, h)` adds a **new closed subpath** (per spec), so it does
    // not connect to whatever subpath was open.
    let rect_host = host.clone();
    let rect = native("CanvasRenderingContext2D.rect", move |this, args| {
        let state = canvas_context_state_of(&rect_host, this.as_ref())?;
        let x = canvas_number_arg(args, 0)?;
        let y = canvas_number_arg(args, 1)?;
        let width = canvas_number_arg(args, 2)?;
        let height = canvas_number_arg(args, 3)?;
        let mut state = state.borrow_mut();
        state.path.push(CanvasPathSegment::MoveTo { x, y });
        state
            .path
            .push(CanvasPathSegment::LineTo { x: x + width, y });
        state.path.push(CanvasPathSegment::LineTo {
            x: x + width,
            y: y + height,
        });
        state
            .path
            .push(CanvasPathSegment::LineTo { x, y: y + height });
        state.path.push(CanvasPathSegment::Close);
        Ok(Value::Undefined)
    });

    // `fill()`/`stroke()` paint the current path with the CTM in effect **at
    // paint time** (path points stay in user space), so the recorded op
    // stores the raw subpaths plus that CTM.
    let fill_host = host.clone();
    let fill = native("CanvasRenderingContext2D.fill", move |this, _| {
        let state = canvas_context_state_of(&fill_host, this.as_ref())?;
        let (subpaths, style, transform) = {
            let guard = state.borrow();
            (
                flatten_canvas_path(&guard.path),
                guard.drawing.fill_style.clone(),
                guard.drawing.transform,
            )
        };
        if let Some(fill_style) = canvas_paint_style_of(&fill_host, &style) {
            state.borrow_mut().ops.push(CanvasOp::Fill {
                subpaths,
                fill_style,
                transform,
            });
        }
        Ok(Value::Undefined)
    });

    let stroke_host = host.clone();
    let stroke = native("CanvasRenderingContext2D.stroke", move |this, _| {
        let state = canvas_context_state_of(&stroke_host, this.as_ref())?;
        let (subpaths, style, line_width, transform) = {
            let guard = state.borrow();
            (
                flatten_canvas_path(&guard.path),
                guard.drawing.stroke_style.clone(),
                guard.drawing.line_width,
                guard.drawing.transform,
            )
        };
        if let Some(stroke_style) = canvas_paint_style_of(&stroke_host, &style) {
            state.borrow_mut().ops.push(CanvasOp::Stroke {
                subpaths,
                stroke_style,
                line_width,
                transform,
            });
        }
        Ok(Value::Undefined)
    });

    // --- transforms --------------------------------------------------------
    // The transform methods post-multiply the CTM (the spec's
    // `current transform matrix` update) and ignore non-finite arguments.
    let translate_host = host.clone();
    let translate = native("CanvasRenderingContext2D.translate", move |this, args| {
        let state = canvas_context_state_of(&translate_host, this.as_ref())?;
        let x = canvas_number_arg(args, 0)?;
        let y = canvas_number_arg(args, 1)?;
        if !(x.is_finite() && y.is_finite()) {
            return Ok(Value::Undefined);
        }
        let mut state = state.borrow_mut();
        state.drawing.transform = state.drawing.transform.post_multiply(CanvasTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: x,
            f: y,
        });
        Ok(Value::Undefined)
    });

    let scale_host = host.clone();
    let scale = native("CanvasRenderingContext2D.scale", move |this, args| {
        let state = canvas_context_state_of(&scale_host, this.as_ref())?;
        let sx = canvas_number_arg(args, 0)?;
        let sy = canvas_number_arg(args, 1)?;
        if !(sx.is_finite() && sy.is_finite()) {
            return Ok(Value::Undefined);
        }
        let mut state = state.borrow_mut();
        state.drawing.transform = state.drawing.transform.post_multiply(CanvasTransform {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        });
        Ok(Value::Undefined)
    });

    // `setTransform(a, b, c, d, e, f)` replaces the CTM outright. Omitted
    // arguments read as 0 (this crate's uniform treatment of missing canvas
    // numbers), so `setTransform()` produces the degenerate zero matrix and
    // `resetTransform()` is the way back to the identity.
    let set_transform_host = host.clone();
    let set_transform = native(
        "CanvasRenderingContext2D.setTransform",
        move |this, args| {
            let state = canvas_context_state_of(&set_transform_host, this.as_ref())?;
            let transform = CanvasTransform {
                a: canvas_number_arg(args, 0)?,
                b: canvas_number_arg(args, 1)?,
                c: canvas_number_arg(args, 2)?,
                d: canvas_number_arg(args, 3)?,
                e: canvas_number_arg(args, 4)?,
                f: canvas_number_arg(args, 5)?,
            };
            if transform.is_finite() {
                state.borrow_mut().drawing.transform = transform;
            }
            Ok(Value::Undefined)
        },
    );

    let reset_transform_host = host.clone();
    let reset_transform = native("CanvasRenderingContext2D.resetTransform", move |this, _| {
        let state = canvas_context_state_of(&reset_transform_host, this.as_ref())?;
        state.borrow_mut().drawing.transform = CanvasTransform::identity();
        Ok(Value::Undefined)
    });

    // --- gradients ---------------------------------------------------------
    // `createLinearGradient` throws on non-finite coordinates (the IDL
    // arguments are `double`), per spec. `createRadialGradient` is a
    // documented non-goal and returns `null` rather than a wrong gradient;
    // assigning `null` to a style is ignored as an unparsable color.
    let create_linear_gradient_host = host.clone();
    let create_linear_gradient = native(
        "CanvasRenderingContext2D.createLinearGradient",
        move |this, args| {
            canvas_context_state_of(&create_linear_gradient_host, this.as_ref())?;
            let x0 = canvas_finite_arg(args, 0)?;
            let y0 = canvas_finite_arg(args, 1)?;
            let x1 = canvas_finite_arg(args, 2)?;
            let y1 = canvas_finite_arg(args, 3)?;
            Ok(make_linear_gradient_value(
                &create_linear_gradient_host,
                x0,
                y0,
                x1,
                y1,
            ))
        },
    );

    let create_radial_gradient_host = host.clone();
    let create_radial_gradient = native(
        "CanvasRenderingContext2D.createRadialGradient",
        move |this, _args| {
            canvas_context_state_of(&create_radial_gradient_host, this.as_ref())?;
            Ok(Value::Null)
        },
    );

    // --- pixels ------------------------------------------------------------
    // `putImageData(imageData, dx, dy)` writes the source bytes verbatim (no
    // compositing, no CTM), clipped to the canvas. It accepts the same plain
    // `{width, height, data}` shape `getImageData` returns; `data` is a
    // plain Array of numbers converted with ToUint8Clamp.
    let put_image_data_host = host.clone();
    let put_image_data = native(
        "CanvasRenderingContext2D.putImageData",
        move |this, args| {
            let state = canvas_context_state_of(&put_image_data_host, this.as_ref())?;
            let image =
                match args.first() {
                    Some(Value::Object(object)) => Value::Object(object.clone()),
                    _ => return Err(type_error(
                        "CanvasRenderingContext2D.putImageData requires an ImageData-like object",
                    )),
                };
            let dx = canvas_long_arg(args, 1)?;
            let dy = canvas_long_arg(args, 2)?;
            let width = image_data_dimension(&image, "width")?;
            let height = image_data_dimension(&image, "height")?;
            // A zero-area image writes nothing (the spec allows 0×0
            // `ImageData`; there is nothing to write).
            if width == 0 || height == 0 {
                return Ok(Value::Undefined);
            }
            if u64::from(width) * u64::from(height) > MAX_CANVAS_PIXELS {
                return Err(type_error(
                    "CanvasRenderingContext2D.putImageData: region too large",
                ));
            }
            let data = get_prop(&image, "data");
            if !matches!(data, Value::Object(_)) {
                return Err(type_error(
                    "CanvasRenderingContext2D.putImageData: data must be an array of bytes",
                ));
            }
            let count = width as usize * height as usize * 4;
            let mut bytes = Vec::with_capacity(count);
            for index in 0..count {
                let value = get_prop(&data, &index.to_string());
                bytes.push(to_uint8_clamp(value.to_number()?));
            }
            state.borrow_mut().ops.push(CanvasOp::PutImageData {
                dx,
                dy,
                width,
                height,
                data: bytes,
            });
            Ok(Value::Undefined)
        },
    );

    {
        let mut guard = obj.borrow_mut();
        set_accessor(
            &mut guard,
            "fillStyle",
            Some(fill_style_get),
            Some(fill_style_set),
        );
        set_accessor(
            &mut guard,
            "strokeStyle",
            Some(stroke_style_get),
            Some(stroke_style_set),
        );
        set_accessor(
            &mut guard,
            "lineWidth",
            Some(line_width_get),
            Some(line_width_set),
        );
        set_accessor(&mut guard, "canvas", Some(canvas_get), None);
        set_data(&mut guard, "fillRect", fill_rect);
        set_data(&mut guard, "clearRect", clear_rect);
        set_data(&mut guard, "beginPath", begin_path);
        set_data(&mut guard, "moveTo", move_to);
        set_data(&mut guard, "lineTo", line_to);
        set_data(&mut guard, "closePath", close_path);
        set_data(&mut guard, "rect", rect);
        set_data(&mut guard, "fill", fill);
        set_data(&mut guard, "stroke", stroke);
        set_data(&mut guard, "translate", translate);
        set_data(&mut guard, "scale", scale);
        set_data(&mut guard, "setTransform", set_transform);
        set_data(&mut guard, "resetTransform", reset_transform);
        set_data(&mut guard, "createLinearGradient", create_linear_gradient);
        set_data(&mut guard, "createRadialGradient", create_radial_gradient);
        set_data(&mut guard, "save", save);
        set_data(&mut guard, "restore", restore);
        set_data(&mut guard, "getImageData", get_image_data);
        set_data(&mut guard, "putImageData", put_image_data);
    }
    Value::Object(obj)
}

/// Return the one stable 2d context for a canvas element, creating its
/// state and JS wrapper on first use. Repeated calls return the identical
/// JS object (reference equality), as `getContext('2d')` requires.
fn canvas_context_value(host: &HostRef, id: NodeId) -> Value {
    if let Some(value) = host.canvas_context_values.borrow().get(&id) {
        return value.clone();
    }
    let token = host.next_canvas_token();
    let state = Rc::new(RefCell::new(CanvasContextState {
        node: id,
        drawing: CanvasDrawingState::initial(),
        stack: Vec::new(),
        path: Vec::new(),
        ops: Vec::new(),
    }));
    host.canvas_context_states.borrow_mut().insert(token, state);
    host.canvas_context_tokens.borrow_mut().insert(id, token);
    let value = make_canvas_context_value(host, token);
    host.canvas_context_values
        .borrow_mut()
        .insert(id, value.clone());
    value
}

// --- inline style helpers (used by element.style) --------------------------

/// One parsed declaration of an inline `style` attribute.
///
/// The attribute text in the arena document is the single source of truth:
/// every `element.style` operation re-parses it, so declarations written via
/// `setAttribute('style', …)` — or present in the source HTML — are visible
/// through the style object exactly like declarations written through it.
/// This parser is local to `gudea-webapi`: `gudea-css` exposes no
/// declaration-list entry point, and no new dependency is wanted for this
/// documented subset.
#[derive(Debug, Clone, PartialEq)]
struct StyleDeclaration {
    /// Normalized kebab-case property name (custom properties keep case).
    name: String,
    /// Declaration value, whitespace-trimmed, `!important` stripped.
    value: String,
    important: bool,
}

/// The camelCase accessors exposed on the style object, mirroring the
/// `classList` helper-object pattern (`element.classList` is a data property
/// installed once per element).
const STYLE_CAMEL_PROPERTIES: [(&str, &str); 11] = [
    ("color", "color"),
    ("backgroundColor", "background-color"),
    ("display", "display"),
    ("width", "width"),
    ("height", "height"),
    ("marginTop", "margin-top"),
    ("paddingLeft", "padding-left"),
    ("fontSize", "font-size"),
    ("visibility", "visibility"),
    ("opacity", "opacity"),
    ("top", "top"),
];

const NAMED_COLORS: &[&str] = &[
    "black",
    "silver",
    "gray",
    "grey",
    "white",
    "maroon",
    "red",
    "purple",
    "fuchsia",
    "green",
    "lime",
    "olive",
    "yellow",
    "navy",
    "blue",
    "teal",
    "aqua",
    "orange",
    "pink",
    "brown",
    "cyan",
    "magenta",
    "gold",
    "violet",
    "indigo",
    "coral",
    "salmon",
    "khaki",
    "beige",
    "ivory",
    "turquoise",
    "tan",
    "skyblue",
    "steelblue",
    "darkblue",
    "darkgreen",
    "darkred",
    "lightblue",
    "lightgreen",
    "transparent",
    "currentcolor",
];

const LENGTH_UNITS: &[&str] = &[
    "px", "em", "rem", "%", "vw", "vh", "vmin", "vmax", "svw", "svh", "lvw", "lvh", "dvw", "dvh",
    "pt", "pc", "cm", "mm", "in", "q", "ch", "ex", "cap", "ic", "lh", "rlh",
];

/// `backgroundColor` → `background-color`; a leading capital loses its dash
/// (`Color` → `color`). A dash is inserted before an uppercase letter when
/// the previous character is lowercase/digit, or when the next character is
/// lowercase (so `URLValue` → `url-value`, and an all-caps run like `COLOR`
/// stays one word instead of exploding into `c-o-l-o-r`).
fn camel_to_kebab(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() && i > 0 {
            let prev = chars[i - 1];
            let next_is_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
            if prev.is_ascii_lowercase() || prev.is_ascii_digit() || next_is_lower {
                out.push('-');
            }
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

/// Whether `name` is PascalCase-shaped: one or more words of a single
/// uppercase letter followed by at least two lowercase letters
/// (`BackgroundColor`, `FontSize`, `Color`). Used to tell real camelCase
/// names apart from arbitrarily-cased spellings (`CoLoR`), which CSS
/// treats as plain case-insensitive names (`color`).
fn is_pascal_case(name: &str) -> bool {
    let chars: Vec<char> = name.chars().collect();
    let mut i = 0;
    let mut words = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_uppercase() {
            return false;
        }
        let mut lowers = 0;
        let mut j = i + 1;
        while j < chars.len() && chars[j].is_ascii_lowercase() {
            lowers += 1;
            j += 1;
        }
        if lowers < 2 {
            return false;
        }
        words += 1;
        i = j;
    }
    words > 0
}

fn is_valid_property_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    let start = usize::from(bytes.first() == Some(&b'-'));
    if start >= bytes.len() {
        return false;
    }
    let first = bytes[start];
    if !first.is_ascii_alphabetic() && first != b'_' {
        return false;
    }
    name[start..]
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_valid_custom_property_name(rest: &str) -> bool {
    !rest.is_empty()
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Normalize a JS-supplied property name to the kebab-case form used in the
/// attribute. Kebab names are lower-cased; a name without a hyphen is also
/// accepted in camelCase (`fontSize` → `font-size`) because scripts commonly
/// mix the two forms. Custom properties (`--name`) keep their case, as in
/// CSS. Returns `None` for names that are not CSS identifiers.
fn normalize_property_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("--") {
        return is_valid_custom_property_name(rest).then(|| trimmed.to_string());
    }
    let kebab = if trimmed.contains('-') {
        trimmed.to_ascii_lowercase()
    } else if trimmed
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase())
    {
        // True camelCase (`fontSize`, `backgroundColor`).
        camel_to_kebab(trimmed)
    } else if is_pascal_case(trimmed) {
        // PascalCase (`BackgroundColor`, `FontSize`).
        camel_to_kebab(trimmed)
    } else {
        // All-caps (`COLOR`) and arbitrarily-cased (`CoLoR`) spellings are
        // plain case-insensitive CSS names, not word boundaries.
        trimmed.to_ascii_lowercase()
    };
    is_valid_property_ident(&kebab).then_some(kebab)
}

/// Split a declaration list on top-level `;` (semicolons inside parentheses,
/// brackets or quotes do not separate declarations). Comments are dropped
/// (replaced by one space so neighbouring tokens cannot glue together).
fn split_declaration_chunks(css_text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut chars = css_text.chars().peekable();
    let mut depth: i32 = 0;
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            current.push(c);
            if c == '\\' {
                if let Some(escaped) = chars.next() {
                    current.push(escaped);
                }
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                current.push(c);
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                current.push(' ');
                while let Some(cc) = chars.next() {
                    if cc == '*' && chars.peek() == Some(&'/') {
                        chars.next();
                        break;
                    }
                }
            }
            '(' | '[' => {
                depth += 1;
                current.push(c);
            }
            ')' | ']' => {
                if depth > 0 {
                    depth -= 1;
                }
                current.push(c);
            }
            ';' if depth == 0 => chunks.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Split a trailing `!important` (whitespace allowed around the `!`) off a
/// value, returning the remaining trimmed value and the flag.
///
/// The `!important` suffix must be its own token: a value merely *ending* in
/// the word `important` (`color: important`) is not an importance marker.
fn split_important(value: &str) -> (String, bool) {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with("important") {
        let cut = trimmed.len() - "important".len();
        if cut > 0 && trimmed[..cut].trim_end().ends_with('!') {
            let stripped = trimmed[..cut].trim_end().strip_suffix('!').unwrap_or("");
            return (stripped.trim_end().to_string(), true);
        }
    }
    (trimmed.to_string(), false)
}

fn parse_single_declaration(chunk: &str) -> Option<StyleDeclaration> {
    let colon = chunk.find(':')?;
    let name = normalize_property_name(&chunk[..colon])?;
    let (value, important) = split_important(&chunk[colon + 1..]);
    if !value_is_valid(&name, &value) {
        return None;
    }
    Some(StyleDeclaration {
        name,
        value,
        important,
    })
}

/// Parse an inline style text following CSS error recovery: declarations
/// with an invalid name or value are dropped and the valid ones kept.
/// Within one list a later declaration of the same property replaces the
/// earlier one in place, as in a real declaration block.
fn parse_style_declarations(css_text: &str) -> Vec<StyleDeclaration> {
    let mut out: Vec<StyleDeclaration> = Vec::new();
    for chunk in split_declaration_chunks(css_text) {
        if let Some(decl) = parse_single_declaration(&chunk) {
            match out.iter().position(|d| d.name == decl.name) {
                Some(index) => out[index] = decl,
                None => out.push(decl),
            }
        }
    }
    out
}

fn serialize_style_declarations(decls: &[StyleDeclaration]) -> String {
    let mut out = String::new();
    for decl in decls {
        out.push_str(&decl.name);
        out.push_str(": ");
        out.push_str(&decl.value);
        if decl.important {
            out.push_str(" !important");
        }
        out.push(';');
        out.push(' ');
    }
    // Drop the trailing separator space: `color: red; width: 10px;`.
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn style_declarations(doc: &Document, id: NodeId) -> Vec<StyleDeclaration> {
    match doc.attribute(id, "style") {
        Some(text) => parse_style_declarations(text),
        None => Vec::new(),
    }
}

fn store_style_declarations(
    doc: &mut Document,
    id: NodeId,
    decls: &[StyleDeclaration],
) -> Result<(), JsError> {
    if decls.is_empty() {
        doc.remove_attribute(id, "style").map_err(dom_error)?;
    } else {
        doc.set_attribute(id, "style", &serialize_style_declarations(decls))
            .map_err(dom_error)?;
    }
    Ok(())
}

/// Set, replace or (for an empty value) remove one declaration. Invalid
/// values are ignored and leave the attribute untouched, and an existing
/// `!important` declaration is not displaced by a normal one — both mirror
/// browser behaviour.
fn set_style_property(
    doc: &mut Document,
    id: NodeId,
    name: &str,
    raw_value: &str,
    important: bool,
) -> Result<(), JsError> {
    let (value, value_important) = split_important(raw_value);
    let important = important || value_important;
    let mut decls = style_declarations(doc, id);
    if value.is_empty() {
        if let Some(index) = decls.iter().position(|d| d.name == name) {
            decls.remove(index);
        }
        return store_style_declarations(doc, id, &decls);
    }
    if !value_is_valid(name, &value) {
        // Drop the invalid value but still normalize the attribute through
        // the declaration round-trip (this matches how browsers serialize
        // `cssText` after any `setProperty` call, valid or not).
        return store_style_declarations(doc, id, &decls);
    }
    match decls.iter().position(|d| d.name == name) {
        Some(index) => {
            if !(decls[index].important && !important) {
                decls[index] = StyleDeclaration {
                    name: name.to_string(),
                    value,
                    important,
                };
            }
        }
        None => decls.push(StyleDeclaration {
            name: name.to_string(),
            value,
            important,
        }),
    }
    store_style_declarations(doc, id, &decls)
}

fn is_css_wide_keyword(lower: &str) -> bool {
    matches!(
        lower,
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    )
}

fn is_function_value(lower: &str, prefixes: &[&str]) -> bool {
    lower.ends_with(')') && prefixes.iter().any(|p| lower.starts_with(p))
}

fn is_keyword_value(value: &str, keywords: &[&str]) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    is_css_wide_keyword(&lower) || keywords.contains(&lower.as_str())
}

fn is_color_value(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    if is_css_wide_keyword(&lower) || NAMED_COLORS.contains(&lower.as_str()) {
        return true;
    }
    if let Some(hex) = lower.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    is_function_value(&lower, &["rgb(", "rgba(", "hsl(", "hsla(", "var("])
}

fn split_number_unit(value: &str) -> (&str, &str) {
    let mut end = 0;
    for (index, ch) in value.char_indices() {
        if ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+') {
            end = index + ch.len_utf8();
        } else {
            break;
        }
    }
    (&value[..end], &value[end..])
}

fn is_length_value(value: &str, allow_negative: bool, allow_auto: bool, keywords: &[&str]) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    if is_css_wide_keyword(&lower)
        || (allow_auto && lower == "auto")
        || keywords.contains(&lower.as_str())
    {
        return true;
    }
    if is_function_value(&lower, &["var(", "calc(", "min(", "max(", "clamp("]) {
        return true;
    }
    let (number, unit) = split_number_unit(&lower);
    let Ok(n) = number.parse::<f64>() else {
        return false;
    };
    if !n.is_finite() {
        return false;
    }
    if unit.is_empty() {
        return n == 0.0;
    }
    if n < 0.0 && !allow_negative {
        return false;
    }
    LENGTH_UNITS.contains(&unit)
}

fn is_opacity_value(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    if is_css_wide_keyword(&lower) {
        return true;
    }
    if is_function_value(&lower, &["var(", "calc(", "min(", "max(", "clamp("]) {
        return true;
    }
    if let Some(percent) = lower.strip_suffix('%') {
        return percent.trim().parse::<f64>().is_ok_and(|n| n.is_finite());
    }
    // Out-of-range numbers are accepted here and clamped by consumers,
    // as browsers clamp `opacity` at used-value time.
    lower
        .parse::<f64>()
        .is_ok_and(|n| n.is_finite() && lower_has_css_number_shape(&lower))
}

/// Whether `s` has CSS `<number>` shape: `lower.parse::<f64>()` alone is
/// not enough because Rust also accepts `inf`/`nan` spellings, exponent
/// literals (`1e3` — which CSS reads as `1` followed by unit `e3`, an
/// invalid unit), and digit separators (`1_000`).
fn lower_has_css_number_shape(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    if bytes.first().is_some_and(|b| matches!(b, b'+' | b'-')) {
        i += 1;
    }
    let mut digits = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    digits > 0 && i == bytes.len()
}

fn value_is_balanced(value: &str) -> bool {
    let mut depth: i32 = 0;
    let mut quote: Option<char> = None;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '[' => depth += 1,
            ')' | ']' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0 && quote.is_none()
}

/// Property-specific value validation for the documented subset. Properties
/// not listed here accept any balanced, brace-free value (this crate does
/// not validate the full CSS grammar); listed properties reject values
/// outside their keyword/length/color/opacities shapes so an invalid write
/// is dropped instead of corrupting the attribute.
fn value_is_valid(name: &str, value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    if name.starts_with("--") {
        return true;
    }
    if value.contains('{') || value.contains('}') || !value_is_balanced(value) {
        return false;
    }
    match name {
        "color"
        | "background-color"
        | "border-color"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color"
        | "outline-color"
        | "text-decoration-color" => is_color_value(value),
        "display" => is_keyword_value(
            value,
            &[
                "none",
                "block",
                "inline",
                "inline-block",
                "flex",
                "inline-flex",
                "grid",
                "inline-grid",
                "table",
                "inline-table",
                "table-row",
                "table-cell",
                "table-column",
                "list-item",
                "contents",
                "flow-root",
                "run-in",
            ],
        ),
        "visibility" => is_keyword_value(value, &["visible", "hidden", "collapse"]),
        "position" => is_keyword_value(
            value,
            &["static", "relative", "absolute", "fixed", "sticky"],
        ),
        "float" => is_keyword_value(
            value,
            &["left", "right", "none", "inline-start", "inline-end"],
        ),
        "clear" => is_keyword_value(value, &["left", "right", "both", "none"]),
        "opacity" => is_opacity_value(value),
        "font-size" => is_length_value(
            value,
            false,
            false,
            &[
                "xx-small",
                "x-small",
                "small",
                "medium",
                "large",
                "x-large",
                "xx-large",
                "xxx-large",
                "smaller",
                "larger",
            ],
        ),
        "width" | "height" | "min-width" | "min-height" => is_length_value(
            value,
            false,
            true,
            &["min-content", "max-content", "fit-content"],
        ),
        "max-width" | "max-height" => is_length_value(
            value,
            false,
            true,
            &["min-content", "max-content", "fit-content", "none"],
        ),
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            is_length_value(value, true, true, &[])
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            is_length_value(value, false, false, &[])
        }
        "top" | "right" | "bottom" | "left" => is_length_value(value, true, true, &[]),
        "border-width"
        | "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width" => is_length_value(value, false, false, &["thin", "medium", "thick"]),
        "gap" | "row-gap" | "column-gap" => is_length_value(value, false, false, &["normal"]),
        _ => true,
    }
}

// --- innerHTML helpers ------------------------------------------------------

/// Serializes only the children of `id` (the DOM `innerHTML` getter).
///
/// `gudea-dom` serializes RAWTEXT descendants verbatim only when it knows the
/// parent tag, so text directly inside a RAWTEXT parent is emitted without
/// escaping here.
fn serialize_children(doc: &Document, id: NodeId) -> String {
    // A template's children live in its contents fragment, so innerHTML must
    // serialize the fragment's children instead of the element's (empty) own.
    let container = doc.template_contents_of(id).unwrap_or(id);
    let raw_parent = doc
        .tag_name(id)
        .is_some_and(|tag| is_raw_text_tag(&tag.to_ascii_lowercase()));
    let mut out = String::new();
    for &child in doc.children(container) {
        if raw_parent {
            if let Some(NodeData::Text(text)) = doc.data(child) {
                out.push_str(text);
                continue;
            }
        }
        out.push_str(&doc.serialize(child));
    }
    out
}

fn is_raw_text_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext"
    )
}

/// The marker attribute on the wrapper element used by the `innerHTML`
/// setter. It is removed during adoption (only the wrapper's children are
/// adopted), so it never appears in the host document.
const FRAGMENT_WRAPPER_ATTR: &str = "data-gudea-fragment";

/// Deep-copies one node (and its subtree) from the wrapper document into the
/// host document under `parent`. Arena ids are document-local, so this maps
/// every wrapper node to a freshly allocated host node; JS element identity
/// is therefore always the host document's node.
fn adopt_node(
    dst: &mut Document,
    src: &Document,
    src_id: NodeId,
    parent: NodeId,
) -> Result<(), JsError> {
    let new_id = match src.data(src_id) {
        Some(NodeData::Element {
            tag_name,
            attributes,
            ..
        }) => {
            let id = dst.create_element(tag_name);
            for attr in attributes {
                dst.set_attribute(id, &attr.name, &attr.value)
                    .map_err(dom_error)?;
            }
            id
        }
        Some(NodeData::Text(text)) => dst.create_text(text),
        Some(NodeData::Comment(text)) => dst.create_comment(text),
        Some(NodeData::Doctype {
            name,
            public_id,
            system_id,
        }) => dst.create_doctype(name, public_id, system_id),
        // A template contents fragment is adopted through its template
        // element (below), not as a standalone node.
        Some(NodeData::DocumentFragment) => {
            for &child in src.children(src_id) {
                adopt_node(dst, src, child, parent)?;
            }
            return Ok(());
        }
        // The document node itself has no place inside an element.
        Some(NodeData::Document) | None => return Ok(()),
    };
    dst.append_child(parent, new_id).map_err(dom_error)?;
    // A template's children live in its contents fragment; adopt them into
    // the copied template's contents so innerHTML keeps template content.
    if src.tag_name(src_id) == Some("template") {
        if let Some(src_contents) = src.template_contents_of(src_id) {
            if let Some(dst_contents) = dst.template_contents(new_id) {
                for &child in src.children(src_contents) {
                    adopt_node(dst, src, child, dst_contents)?;
                }
            }
        }
    }
    let children: Vec<NodeId> = src.children(src_id).to_vec();
    for child in children {
        adopt_node(dst, src, child, new_id)?;
    }
    Ok(())
}

/// Parses `html` as a wrapper fragment document and adopts its children into
/// `target`, replacing the target's current children.
fn parse_fragment(host: &HostRef, target: NodeId, html: &str) -> Result<(), JsError> {
    let wrapper = format!("<div {FRAGMENT_WRAPPER_ATTR}=\"1\">{html}</div>");
    let parsed = gudea_html::parse(&wrapper);
    let src = &parsed.document;
    let wrapper_id = src
        .walk(src.root())
        .find(|&id| src.attribute(id, FRAGMENT_WRAPPER_ATTR) == Some("1"))
        .ok_or_else(|| type_error("innerHTML: could not locate the fragment wrapper"))?;

    let mut dst = host.doc.borrow_mut();
    let existing: Vec<NodeId> = dst.children(target).to_vec();
    for child in existing {
        dst.remove_child(target, child).map_err(dom_error)?;
    }
    for &child in src.children(wrapper_id) {
        adopt_node(&mut dst, src, child, target)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// NodeList-like query results
// ---------------------------------------------------------------------------

/// Build one immutable, snapshot NodeList from matched arena ids.
///
/// The result is an ordinary JS object (not an `Array`, so `Array.isArray`
/// stays false) that exposes DOM's array-like surface: a numeric `length`,
/// canonical-index elements in the engine's index slot, `item(i)` and
/// `forEach(callback, thisArg)`. The elements are the interned element values
/// from [`element_value`], so `list[0] === document.getElementById(...)` and
/// repeated reads of `list[0]` are reference-identical. Each query call builds
/// a fresh NodeList object; a stored list keeps the identity and the snapshot
/// it was created with.
fn make_node_list(host: &HostRef, ids: Vec<NodeId>) -> Value {
    let obj = JsObject::ordinary(None);
    let index_values: Vec<Value> = ids.iter().map(|&id| element_value(host, id)).collect();
    let length = index_values.len();

    let for_each = native("NodeList.forEach", move |this, args| {
        let list = match this {
            Some(Value::Object(o)) => o.clone(),
            _ => return Err(type_error("NodeList.forEach called with a non-object this")),
        };
        let callback = args
            .first()
            .cloned()
            .ok_or_else(|| type_error("NodeList.forEach requires a callback"))?;
        if !callback.is_callable() {
            return Err(type_error("NodeList.forEach callback must be callable"));
        }
        let this_arg = args.get(1).cloned().unwrap_or(Value::Undefined);
        let len = list.borrow().elements.len();
        for i in 0..len {
            let item = list.borrow().elements.get(i).cloned().flatten();
            if let Some(item) = item {
                call_raw(
                    &callback,
                    this_arg.clone(),
                    vec![item, Value::Number(i as f64), Value::Object(list.clone())],
                )?;
            }
        }
        Ok(Value::Undefined)
    });

    let item = native("NodeList.item", move |this, args| {
        let list = match this {
            Some(Value::Object(o)) => o.clone(),
            _ => return Err(type_error("NodeList.item called with a non-object this")),
        };
        let index = match args.first() {
            Some(v) => v.to_number()?,
            None => return Ok(Value::Null),
        };
        if index.is_nan() || index < 0.0 || index.fract() != 0.0 {
            return Ok(Value::Null);
        }
        let found = list
            .borrow()
            .elements
            .get(index as usize)
            .cloned()
            .flatten()
            .unwrap_or(Value::Null);
        Ok(found)
    });

    {
        let mut guard = obj.borrow_mut();
        guard.elements = index_values.into_iter().map(Some).collect();
        set_data(&mut guard, "length", Value::Number(length as f64));
        set_data(&mut guard, "forEach", for_each);
        set_data(&mut guard, "item", item);
    }
    Value::Object(obj)
}

/// All element nodes matching a class-token query, in tree order. Multiple
/// whitespace-separated tokens must all be present (DOM `getElementsByClassName`).
fn by_class_names(doc: &Document, names: &str) -> Vec<NodeId> {
    let tokens: Vec<&str> = names.split_whitespace().collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    doc.walk(doc.root())
        .filter(|&id| tokens.iter().all(|token| doc.has_class(id, token)))
        .collect()
}

/// All element nodes with a given tag name, in tree order.
fn by_tag_name(doc: &Document, tag: &str) -> Vec<NodeId> {
    doc.walk(doc.root())
        .filter(|&id| {
            doc.tag_name(id)
                .is_some_and(|t| tag == "*" || t.eq_ignore_ascii_case(tag))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Element JS objects
// ---------------------------------------------------------------------------

fn element_value(host: &HostRef, id: NodeId) -> Value {
    if let Some(value) = host.element_values.borrow().get(&id) {
        return value.clone();
    }
    let obj = JsObject::ordinary(None);
    let token = {
        let token = host.next_token.get();
        host.next_token.set(token + 1);
        host.element_tokens.borrow_mut().insert(token, id);
        token
    };
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, NODE_TOKEN_KEY, Value::Number(token as f64));
    }
    install_element_members(&Value::Object(obj.clone()), host);
    let value = Value::Object(obj);
    host.element_values.borrow_mut().insert(id, value.clone());
    value
}

/// Builds the small `classList` helper object for one element. It carries the
/// same hidden node token as the element, so all four methods can use
/// [`this_token`] to find the right arena node.
fn make_class_list_value(host: &HostRef, token: f64) -> Value {
    let obj = JsObject::ordinary(None);
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, NODE_TOKEN_KEY, Value::Number(token));
    }

    let contains_host = host.clone();
    let contains = native("classList.contains", move |this, args| {
        let id = this_token(this, &contains_host)?;
        let name = arg_string(args, 0, "classList.contains")?;
        Ok(Value::Bool(contains_host.doc.borrow().has_class(id, &name)))
    });

    let add_host = host.clone();
    let add = native("classList.add", move |this, args| {
        let id = this_token(this, &add_host)?;
        let mut tokens = class_tokens(&add_host.doc.borrow(), id);
        for arg in args {
            let name = arg.to_js_string()?;
            validate_class_token(&name, "classList.add")?;
            if class_index(&tokens, &name).is_none() {
                tokens.push(name);
            }
        }
        store_class_tokens(&mut add_host.doc.borrow_mut(), id, &tokens)?;
        Ok(Value::Undefined)
    });

    let remove_host = host.clone();
    let remove = native("classList.remove", move |this, args| {
        let id = this_token(this, &remove_host)?;
        let mut tokens = class_tokens(&remove_host.doc.borrow(), id);
        for arg in args {
            let name = arg.to_js_string()?;
            validate_class_token(&name, "classList.remove")?;
            if let Some(index) = class_index(&tokens, &name) {
                tokens.remove(index);
            }
        }
        store_class_tokens(&mut remove_host.doc.borrow_mut(), id, &tokens)?;
        Ok(Value::Undefined)
    });

    let toggle_host = host.clone();
    let toggle = native("classList.toggle", move |this, args| {
        let id = this_token(this, &toggle_host)?;
        let name = arg_string(args, 0, "classList.toggle")?;
        validate_class_token(&name, "classList.toggle")?;
        let mut tokens = class_tokens(&toggle_host.doc.borrow(), id);
        let present = class_index(&tokens, &name);
        let force = args.get(1).map(|v| v.to_boolean());
        let should_add = force.unwrap_or_else(|| present.is_none());
        match (should_add, present) {
            (true, None) => tokens.push(name),
            (false, Some(index)) => {
                tokens.remove(index);
            }
            _ => {}
        }
        store_class_tokens(&mut toggle_host.doc.borrow_mut(), id, &tokens)?;
        Ok(Value::Bool(should_add))
    });

    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "contains", contains);
        set_data(&mut guard, "add", add);
        set_data(&mut guard, "remove", remove);
        set_data(&mut guard, "toggle", toggle);
    }
    Value::Object(obj)
}

/// Builds the `CSSStyleDeclaration`-subset object exposed as `element.style`.
/// It carries the same hidden node token as the element (like `classList`),
/// so every method and accessor resolves the arena node through
/// [`this_token`] and reflects reads/writes against the element's inline
/// `style` attribute.
///
/// Documented subset: `getPropertyValue` / `setProperty` / `removeProperty`
/// (kebab-case names; camelCase names are normalized too, as browsers
/// accept them on the generic methods), `cssText` (get/set), and direct
/// camelCase accessors for the properties in [`STYLE_CAMEL_PROPERTIES`].
/// There is no `length`/`item()`/`getPropertyPriority`, no shorthand
/// expansion, and value validation is limited to the shapes documented on
/// [`value_is_valid`].
fn make_style_value(host: &HostRef, token: f64) -> Value {
    let obj = JsObject::ordinary(None);
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, NODE_TOKEN_KEY, Value::Number(token));
    }

    let get_host = host.clone();
    let get_property_value = native("style.getPropertyValue", move |this, args| {
        let id = this_token(this, &get_host)?;
        let name = arg_string_or_empty(args, 0)?;
        let Some(name) = normalize_property_name(&name) else {
            return Ok(Value::str(""));
        };
        let doc = get_host.doc.borrow();
        Ok(Value::str(
            style_declarations(&doc, id)
                .iter()
                .find(|d| d.name == name)
                .map(|d| d.value.clone())
                .unwrap_or_default(),
        ))
    });

    let set_host = host.clone();
    let set_property = native("style.setProperty", move |this, args| {
        let id = this_token(this, &set_host)?;
        let raw_name = arg_string(args, 0, "style.setProperty")?;
        let Some(name) = normalize_property_name(&raw_name) else {
            // Invalid name: drop the write but still normalize the
            // attribute through the declaration round-trip, like the
            // invalid-value path in `set_style_property`.
            let mut doc = set_host.doc.borrow_mut();
            let decls = style_declarations(&doc, id);
            store_style_declarations(&mut doc, id, &decls)?;
            return Ok(Value::Undefined);
        };
        // `setProperty(name, undefined, …)` stringifies the value per
        // WebIDL ("undefined"); only an omitted or `null` value reads as
        // the empty (removing) value.
        let value = match args.get(1) {
            None | Some(Value::Null) => String::new(),
            Some(Value::Undefined) => "undefined".to_string(),
            Some(v) => v.to_js_string()?,
        };
        let important = args
            .get(2)
            .map(|v| v.to_js_string())
            .transpose()?
            .is_some_and(|p| p.trim().eq_ignore_ascii_case("important"));
        let mut doc = set_host.doc.borrow_mut();
        set_style_property(&mut doc, id, &name, &value, important)?;
        Ok(Value::Undefined)
    });

    let remove_host = host.clone();
    let remove_property = native("style.removeProperty", move |this, args| {
        let id = this_token(this, &remove_host)?;
        let raw_name = arg_string_or_empty(args, 0)?;
        let Some(name) = normalize_property_name(&raw_name) else {
            return Ok(Value::str(""));
        };
        let mut doc = remove_host.doc.borrow_mut();
        let mut decls = style_declarations(&doc, id);
        let old = match decls.iter().position(|d| d.name == name) {
            Some(index) => decls.remove(index).value,
            None => String::new(),
        };
        store_style_declarations(&mut doc, id, &decls)?;
        Ok(Value::str(old))
    });

    let css_get_host = host.clone();
    let css_text_get = native("get style.cssText", move |this, _| {
        let id = this_token(this, &css_get_host)?;
        let doc = css_get_host.doc.borrow();
        Ok(Value::str(serialize_style_declarations(
            &style_declarations(&doc, id),
        )))
    });
    let css_set_host = host.clone();
    let css_text_set = native("set style.cssText", move |this, args| {
        let id = this_token(this, &css_set_host)?;
        let text = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let decls = parse_style_declarations(&text);
        let mut doc = css_set_host.doc.borrow_mut();
        store_style_declarations(&mut doc, id, &decls)?;
        Ok(Value::Undefined)
    });

    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "getPropertyValue", get_property_value);
        set_data(&mut guard, "setProperty", set_property);
        set_data(&mut guard, "removeProperty", remove_property);
        set_accessor(
            &mut guard,
            "cssText",
            Some(css_text_get),
            Some(css_text_set),
        );
        for &(camel, kebab) in &STYLE_CAMEL_PROPERTIES {
            let get_host = host.clone();
            let kb_get = kebab.to_string();
            let getter = native(&format!("get style.{camel}"), move |this, _| {
                let id = this_token(this, &get_host)?;
                let doc = get_host.doc.borrow();
                Ok(Value::str(
                    style_declarations(&doc, id)
                        .iter()
                        .find(|d| d.name == kb_get)
                        .map(|d| d.value.clone())
                        .unwrap_or_default(),
                ))
            });
            let set_host = host.clone();
            let kb_set = kebab.to_string();
            let setter = native(&format!("set style.{camel}"), move |this, args| {
                let id = this_token(this, &set_host)?;
                let value = args
                    .first()
                    .map(|v| v.to_js_string())
                    .transpose()?
                    .unwrap_or_default();
                let mut doc = set_host.doc.borrow_mut();
                // A camelCase accessor assignment cannot set the priority
                // (CSSOM §"set a CSS property": property setters parse the
                // value with null priority), so a trailing `!important` in
                // the assigned value keeps the declaration non-important.
                let (value, _) = split_important(&value);
                set_style_property(&mut doc, id, &kb_set, &value, false)?;
                Ok(Value::Undefined)
            });
            set_accessor(&mut guard, camel, Some(getter), Some(setter));
        }
    }
    Value::Object(obj)
}

fn install_element_members(value: &Value, host: &HostRef) {
    let getter_host = host.clone();
    let text_get = native("get textContent", move |this, _| {
        let id = this_token(this, &getter_host)?;
        let doc = getter_host.doc.borrow();
        Ok(Value::str(doc.text_content(id)))
    });
    let setter_host = host.clone();
    let text_set = native("set textContent", move |this, args| {
        let id = this_token(this, &setter_host)?;
        let text = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let mut doc = setter_host.doc.borrow_mut();
        replace_text(&mut doc, id, &text)?;
        Ok(Value::Undefined)
    });
    let getter_host = host.clone();
    let id_get = native("get id", move |this, _| {
        let id = this_token(this, &getter_host)?;
        let doc = getter_host.doc.borrow();
        Ok(Value::str(doc.attribute(id, "id").unwrap_or("")))
    });
    let setter_host = host.clone();
    let id_set = native("set id", move |this, args| {
        let id = this_token(this, &setter_host)?;
        let value = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let mut doc = setter_host.doc.borrow_mut();
        doc.set_attribute(id, "id", &value).map_err(dom_error)?;
        Ok(Value::Undefined)
    });
    let getter_host = host.clone();
    let class_get = native("get className", move |this, _| {
        let id = this_token(this, &getter_host)?;
        let doc = getter_host.doc.borrow();
        Ok(Value::str(doc.attribute(id, "class").unwrap_or("")))
    });
    let setter_host = host.clone();
    let class_set = native("set className", move |this, args| {
        let id = this_token(this, &setter_host)?;
        let value = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let mut doc = setter_host.doc.borrow_mut();
        doc.set_attribute(id, "class", &value).map_err(dom_error)?;
        Ok(Value::Undefined)
    });
    let tag_host = host.clone();
    let tag_get = native("get tagName", move |this, _| {
        let id = this_token(this, &tag_host)?;
        let doc = tag_host.doc.borrow();
        let tag = doc
            .tag_name(id)
            .ok_or_else(|| type_error("tagName read from a non-element node"))?;
        // HTML DOM returns upper-case tag names; the arena stores them lower-case.
        Ok(Value::str(tag.to_ascii_uppercase()))
    });
    let get_attr_host = host.clone();
    let get_attr = native("getAttribute", move |this, args| {
        let id = this_token(this, &get_attr_host)?;
        let name = arg_string(args, 0, "getAttribute")?;
        let doc = get_attr_host.doc.borrow();
        Ok(match doc.attribute(id, &name) {
            Some(v) => Value::str(v),
            None => Value::Null,
        })
    });
    let set_attr_host = host.clone();
    let set_attr = native("setAttribute", move |this, args| {
        let id = this_token(this, &set_attr_host)?;
        let name = arg_string(args, 0, "setAttribute")?;
        let value = arg_string(args, 1, "setAttribute")?;
        let mut doc = set_attr_host.doc.borrow_mut();
        doc.set_attribute(id, &name, &value).map_err(dom_error)?;
        Ok(Value::Undefined)
    });
    let add_listener_host = host.clone();
    let add_listener = native("addEventListener", move |this, args| {
        let id = this_token(this, &add_listener_host)?;
        let event_type = arg_string(args, 0, "addEventListener")?;
        let callback = args
            .get(1)
            .ok_or_else(|| type_error("addEventListener requires a callback"))?
            .clone();
        if !callback.is_callable() {
            return Err(type_error("addEventListener callback must be callable"));
        }
        let host_for_closure = add_listener_host.clone();
        let cb_for_closure = callback.clone();
        let listener_id = add_listener_host.events.borrow_mut().add_listener(
            id,
            &event_type,
            ListenerOptions::new(),
            move |ctx| {
                let active = host_for_closure.current_event_state.borrow().clone();
                let state = match active {
                    Some(state) => state,
                    None => host_for_closure.register_event_state(EventStateRef::new(
                        ctx.event().event_type().to_string(),
                        ctx.event().bubbles(),
                        ctx.event().cancelable(),
                        Value::Null,
                    )),
                };
                let event_value = make_event_value(&host_for_closure, ctx.event(), &state);
                if let Some(buffer) = host_for_closure.current_pending.borrow().as_ref() {
                    buffer.borrow_mut().push(PendingInvoke {
                        callback: cb_for_closure.clone(),
                        this_node: ctx.event().current_target().unwrap_or(id),
                        event: event_value,
                    });
                }
            },
        );
        add_listener_host
            .listener_ids
            .borrow_mut()
            .push(ListenerRegistration {
                node: id,
                event_type: event_type.clone(),
                callback: callback.clone(),
                id: listener_id,
            });
        Ok(Value::Undefined)
    });

    let remove_listener_host = host.clone();
    let remove_listener = native("removeEventListener", move |this, args| {
        let id = this_token(this, &remove_listener_host)?;
        let event_type = arg_string(args, 0, "removeEventListener")?;
        let callback = args
            .get(1)
            .ok_or_else(|| type_error("removeEventListener requires a callback"))?;
        let mut registrations = remove_listener_host.listener_ids.borrow_mut();
        let found = registrations.iter().enumerate().find(|(_, reg)| {
            reg.node == id && reg.event_type == event_type && reg.callback.strict_equals(callback)
        });
        if let Some((index, listener_id)) = found.map(|(i, reg)| (i, reg.id)) {
            remove_listener_host
                .events
                .borrow_mut()
                .remove_listener(listener_id);
            registrations.remove(index);
        }
        Ok(Value::Undefined)
    });

    let inner_get_host = host.clone();
    let inner_get = native("get innerHTML", move |this, _| {
        let id = this_token(this, &inner_get_host)?;
        Ok(Value::str(serialize_children(
            &inner_get_host.doc.borrow(),
            id,
        )))
    });
    let inner_set_host = host.clone();
    let inner_set = native("set innerHTML", move |this, args| {
        let id = this_token(this, &inner_set_host)?;
        let html = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        parse_fragment(&inner_set_host, id, &html)?;
        Ok(Value::Undefined)
    });

    let append_host = host.clone();
    let append_child = native("appendChild", move |this, args| {
        let parent = this_token(this, &append_host)?;
        let child = node_id_of(args.first(), &append_host)?;
        append_host
            .doc
            .borrow_mut()
            .append_child(parent, child)
            .map_err(dom_error)?;
        Ok(element_value(&append_host, child))
    });
    let remove_child_host = host.clone();
    let remove_child = native("removeChild", move |this, args| {
        let parent = this_token(this, &remove_child_host)?;
        let child = node_id_of(args.first(), &remove_child_host)?;
        remove_child_host
            .doc
            .borrow_mut()
            .remove_child(parent, child)
            .map_err(dom_error)?;
        Ok(element_value(&remove_child_host, child))
    });
    let insert_host = host.clone();
    let insert_before = native("insertBefore", move |this, args| {
        let parent = this_token(this, &insert_host)?;
        let child = node_id_of(args.first(), &insert_host)?;
        let reference = match args.get(1) {
            None | Some(Value::Null) | Some(Value::Undefined) => None,
            Some(value) => Some(node_id_of(Some(value), &insert_host)?),
        };
        insert_host
            .doc
            .borrow_mut()
            .insert_before(parent, child, reference)
            .map_err(dom_error)?;
        Ok(element_value(&insert_host, child))
    });

    let remove_host = host.clone();
    let remove_self = native("remove", move |this, _| {
        let id = this_token(this, &remove_host)?;
        let parent = { remove_host.doc.borrow().parent(id) };
        if let Some(parent) = parent {
            remove_host
                .doc
                .borrow_mut()
                .remove_child(parent, id)
                .map_err(dom_error)?;
        }
        Ok(Value::Undefined)
    });

    let children_host = host.clone();
    let children_get = native("get children", move |this, _| {
        let id = this_token(this, &children_host)?;
        let ids: Vec<NodeId> = {
            let doc = children_host.doc.borrow();
            doc.children(id)
                .iter()
                .copied()
                .filter(|&child| doc.tag_name(child).is_some())
                .collect()
        };
        Ok(make_node_list(&children_host, ids))
    });

    let parent_host = host.clone();
    let parent_element_get = native("get parentElement", move |this, _| {
        let id = this_token(this, &parent_host)?;
        let doc = parent_host.doc.borrow();
        Ok(match doc.parent(id) {
            Some(parent) if doc.tag_name(parent).is_some() => element_value(&parent_host, parent),
            _ => Value::Null,
        })
    });

    let dispatch_host = host.clone();
    let dispatch_event = native("dispatchEvent", move |this, args| {
        let target = this_token(this, &dispatch_host)?;
        let event_value = args
            .first()
            .ok_or_else(|| type_error("dispatchEvent requires an event object"))?;
        let state = event_state_of(Some(event_value), &dispatch_host)?;
        let (event_type, bubbles) = {
            let s = state.0.borrow();
            (s.event_type.clone(), s.bubbles)
        };
        dispatch_impl(&dispatch_host, target, &event_type, bubbles, &state)
            .map_err(|e| type_error(e.to_string()))?;
        let prevented = state.0.borrow().default_prevented;
        Ok(Value::Bool(!prevented))
    });

    // Canvas members: installed on *every* element (like the generic
    // members above) so behaviour is uniform, but guarded at call time:
    // `width`/`height` reads on a non-canvas element return the spec
    // defaults (the properties simply do not exist there in a browser —
    // a documented divergence), writes are ignored, and `getContext`
    // returns `null` unless the element is a `<canvas>` asking for
    // `'2d'` (any other mode — `'webgl'`, missing, … — is `null`, as the
    // spec requires for unsupported modes).
    let width_get_host = host.clone();
    let width_get = native("get width", move |this, _| {
        let id = this_token(this, &width_get_host)?;
        let doc = width_get_host.doc.borrow();
        Ok(Value::Number(
            canvas_dimension(&doc, id, "width", CANVAS_DEFAULT_WIDTH) as f64,
        ))
    });
    let width_set_host = host.clone();
    let width_set = native("set width", move |this, args| {
        let id = this_token(this, &width_set_host)?;
        let is_canvas = width_set_host.doc.borrow().tag_name(id) == Some("canvas");
        if !is_canvas {
            return Ok(Value::Undefined);
        }
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        let dimension = canvas_dimension_from_js(&value)?;
        let mut doc = width_set_host.doc.borrow_mut();
        store_canvas_dimension(&mut doc, id, "width", dimension)?;
        Ok(Value::Undefined)
    });
    let height_get_host = host.clone();
    let height_get = native("get height", move |this, _| {
        let id = this_token(this, &height_get_host)?;
        let doc = height_get_host.doc.borrow();
        Ok(Value::Number(
            canvas_dimension(&doc, id, "height", CANVAS_DEFAULT_HEIGHT) as f64,
        ))
    });
    let height_set_host = host.clone();
    let height_set = native("set height", move |this, args| {
        let id = this_token(this, &height_set_host)?;
        let is_canvas = height_set_host.doc.borrow().tag_name(id) == Some("canvas");
        if !is_canvas {
            return Ok(Value::Undefined);
        }
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        let dimension = canvas_dimension_from_js(&value)?;
        let mut doc = height_set_host.doc.borrow_mut();
        store_canvas_dimension(&mut doc, id, "height", dimension)?;
        Ok(Value::Undefined)
    });
    // `canvas.toDataURL(type?)`: PNG data URL of the current raster.
    // Only `image/png` is encodable in this slice; any other/missing type
    // falls back to PNG exactly as the spec prescribes for unsupported
    // types (documented divergence: jpeg/webp are not encoders we ship).
    // A canvas with no 2d context encodes as fully transparent.
    let to_data_url_host = host.clone();
    let to_data_url = native("toDataURL", move |this, _args| {
        let id = this_token(this, &to_data_url_host)?;
        let is_canvas = to_data_url_host.doc.borrow().tag_name(id) == Some("canvas");
        if !is_canvas {
            return Err(type_error("toDataURL is only available on canvas elements"));
        }
        let (w, h, pixels) = canvas_raster(&to_data_url_host, id).unwrap_or_else(|| {
            let (w, h) = {
                let doc = to_data_url_host.doc.borrow();
                (
                    canvas_dimension(&doc, id, "width", CANVAS_DEFAULT_WIDTH) as u32,
                    canvas_dimension(&doc, id, "height", CANVAS_DEFAULT_HEIGHT) as u32,
                )
            };
            let len = (w as usize).saturating_mul(h as usize) * 4;
            (w, h, vec![0u8; len.min(MAX_CANVAS_PIXELS as usize * 4)])
        });
        let png = encode_png_stored_rgba(w, h, &pixels);
        let b64 = gudea_network::websocket::base64_encode(&png);
        Ok(Value::str(format!("data:image/png;base64,{b64}")))
    });
    let get_context_host = host.clone();
    let get_context = native("getContext", move |this, args| {
        let id = this_token(this, &get_context_host)?;
        let is_canvas = get_context_host.doc.borrow().tag_name(id) == Some("canvas");
        if !is_canvas {
            return Ok(Value::Null);
        }
        let mode = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        if mode != "2d" {
            return Ok(Value::Null);
        }
        Ok(canvas_context_value(&get_context_host, id))
    });

    if let Value::Object(o) = value {
        let mut guard = o.borrow_mut();
        let token = match guard.props.get(NODE_TOKEN_KEY) {
            Some(Property::Data(Value::Number(n))) => *n,
            _ => 0.0,
        };
        set_accessor(&mut guard, "textContent", Some(text_get), Some(text_set));
        set_accessor(&mut guard, "id", Some(id_get), Some(id_set));
        set_accessor(&mut guard, "className", Some(class_get), Some(class_set));
        set_accessor(&mut guard, "tagName", Some(tag_get), None);
        set_accessor(&mut guard, "innerHTML", Some(inner_get), Some(inner_set));
        set_data(&mut guard, "getAttribute", get_attr);
        set_data(&mut guard, "setAttribute", set_attr);
        set_data(&mut guard, "addEventListener", add_listener);
        set_data(&mut guard, "removeEventListener", remove_listener);
        set_data(&mut guard, "appendChild", append_child);
        set_data(&mut guard, "removeChild", remove_child);
        set_data(&mut guard, "insertBefore", insert_before);
        set_data(&mut guard, "remove", remove_self);
        set_accessor(&mut guard, "children", Some(children_get), None);
        set_accessor(&mut guard, "parentElement", Some(parent_element_get), None);
        set_data(&mut guard, "dispatchEvent", dispatch_event);
        set_data(&mut guard, "classList", make_class_list_value(host, token));
        set_data(&mut guard, "style", make_style_value(host, token));
        set_accessor(&mut guard, "width", Some(width_get), Some(width_set));
        set_accessor(&mut guard, "height", Some(height_get), Some(height_set));
        set_data(&mut guard, "getContext", get_context);
        set_data(&mut guard, "toDataURL", to_data_url);
    }
}

/// Resolve the shared state hidden inside a JS event object or listener
/// snapshot. Non-event objects and primitives are rejected.
fn event_state_of(value: Option<&Value>, host: &HostRef) -> Result<EventStateRef, JsError> {
    let obj = match value {
        Some(Value::Object(o)) => o,
        _ => return Err(type_error("dispatchEvent requires an Event object")),
    };
    let token = {
        let guard = obj.borrow();
        match guard.props.get(EVENT_STATE_KEY) {
            Some(Property::Data(Value::Number(n))) => *n,
            _ => return Err(type_error("dispatchEvent requires an Event object")),
        }
    };
    host.event_states
        .borrow()
        .get(&(token as u64))
        .cloned()
        .ok_or_else(|| type_error("event no longer exists"))
}

/// Install the cancel/detail surface shared by an event object and all of its
/// per-listener snapshots. `preventDefault` mutates the shared state; the
/// `defaultPrevented` and `detail` accessors read it at access time.
fn install_event_members(value: &Value, state: &EventStateRef) {
    let state_for_prevent = state.clone();
    let prevent_default = native("Event.preventDefault", move |_, _| {
        let mut s = state_for_prevent.0.borrow_mut();
        if s.cancelable {
            s.default_prevented = true;
        }
        Ok(Value::Undefined)
    });
    // Documented best-effort no-ops: listener replay happens after the arena
    // dispatch has already selected every listener, so propagation flags set
    // from JavaScript cannot change the run.
    let stop_propagation = native("Event.stopPropagation", move |_, _| Ok(Value::Undefined));
    let stop_immediate = native("Event.stopImmediatePropagation", move |_, _| {
        Ok(Value::Undefined)
    });

    let state_for_prevented = state.clone();
    let prevented_get = native("get defaultPrevented", move |_, _| {
        Ok(Value::Bool(
            state_for_prevented.0.borrow().default_prevented,
        ))
    });
    let state_for_detail = state.clone();
    let detail_get = native("get detail", move |_, _| {
        Ok(state_for_detail.0.borrow().detail.clone())
    });
    let state_for_cancelable = state.clone();
    let cancelable_get = native("get cancelable", move |_, _| {
        Ok(Value::Bool(state_for_cancelable.0.borrow().cancelable))
    });

    if let Value::Object(o) = value {
        let emitted_type;
        let bubbles;
        {
            let s = state.0.borrow();
            emitted_type = Value::str(s.event_type.clone());
            bubbles = Value::Bool(s.bubbles);
        }
        let mut guard = o.borrow_mut();
        set_data(&mut guard, "type", emitted_type);
        set_data(&mut guard, "bubbles", bubbles);
        set_accessor(&mut guard, "cancelable", Some(cancelable_get), None);
        set_accessor(&mut guard, "defaultPrevented", Some(prevented_get), None);
        set_accessor(&mut guard, "detail", Some(detail_get), None);
        set_data(&mut guard, "preventDefault", prevent_default);
        set_data(&mut guard, "stopPropagation", stop_propagation);
        set_data(&mut guard, "stopImmediatePropagation", stop_immediate);
    }
}

/// Build a JS `Event` / `CustomEvent` object from a dictionary. `detail` is
/// `null` for plain Events and the supplied JS value for CustomEvents.
fn make_event_object(host: &HostRef, event_type: String, init: &Value, detail: Value) -> Value {
    let bubbles = get_prop(init, "bubbles").to_boolean();
    let cancelable = get_prop(init, "cancelable").to_boolean();
    let state =
        host.register_event_state(EventStateRef::new(event_type, bubbles, cancelable, detail));
    let token = state.1;
    let obj = JsObject::ordinary(None);
    let value = Value::Object(obj.clone());
    install_event_members(&value, &state);
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, EVENT_STATE_KEY, Value::Number(token as f64));
    }
    value
}

/// Build the per-listener event snapshot for a dispatch. `type`,
/// `target`, `currentTarget` and `phase` are captured from the engine event;
/// `cancelable`, `defaultPrevented`, `detail` and `preventDefault` are backed
/// by the dispatch's shared [`EventState`].
fn make_event_value(host: &HostRef, event: &Event, state: &EventStateRef) -> Value {
    let obj = JsObject::ordinary(None);
    let target = event
        .target()
        .map(|id| element_value(host, id))
        .unwrap_or(Value::Null);
    let current_target = event
        .current_target()
        .map(|id| element_value(host, id))
        .unwrap_or(Value::Null);
    let phase = Value::str(match event.phase() {
        gudea_dom::EventPhase::None => "none",
        gudea_dom::EventPhase::Capturing => "capturing",
        gudea_dom::EventPhase::AtTarget => "at-target",
        gudea_dom::EventPhase::Bubbling => "bubbling",
    });
    let value = Value::Object(obj);
    // Install shared cancel/detail state first; the snapshot then overwrites
    // the per-invocation fields (type/target/currentTarget/bubbles/phase).
    install_event_members(&value, state);
    if let Value::Object(o) = &value {
        let mut guard = o.borrow_mut();
        set_data(&mut guard, "type", Value::str(event.event_type()));
        set_data(&mut guard, "target", target);
        set_data(&mut guard, "currentTarget", current_target);
        set_data(&mut guard, "bubbles", Value::Bool(event.bubbles()));
        set_data(&mut guard, "phase", phase);
        set_data(&mut guard, EVENT_STATE_KEY, Value::Number(state.1 as f64));
    }
    value
}

// ---------------------------------------------------------------------------
// network / URI / Web Storage host bindings
// ---------------------------------------------------------------------------

pub(crate) const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

pub(crate) fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Deterministic, synchronous text fetch. There is no Promise engine here, so
/// the body itself is returned rather than a response object.
fn make_fetch_globals(host: &HostRef) -> (Value, Value) {
    let text_host = host.clone();
    let fetch_text = native("fetchText", move |_, args| {
        let url = arg_string(args, 0, "fetchText")?;
        let response = text_host
            .fetch
            .borrow_mut()
            .fetch(&url)
            .map_err(|e| fetch_error("fetchText", e))?;
        Ok(Value::str(
            String::from_utf8_lossy(&response.body).into_owned(),
        ))
    });
    let status_host = host.clone();
    let fetch_status = native("fetchStatus", move |_, args| {
        let url = arg_string(args, 0, "fetchStatus")?;
        let response = status_host
            .fetch
            .borrow_mut()
            .fetch(&url)
            .map_err(|e| fetch_error("fetchStatus", e))?;
        Ok(Value::Number(response.status as f64))
    });
    (fetch_text, fetch_status)
}

/// First-party percent-encoding helpers (no dependency on a JSON/URI library).
fn make_uri_globals() -> (Value, Value) {
    let encode = native("encodeURIComponent", move |_, args| {
        let input = arg_string(args, 0, "encodeURIComponent")?;
        let mut out = String::with_capacity(input.len());
        for &byte in input.as_bytes() {
            match byte {
                b'A'..=b'Z'
                | b'a'..=b'z'
                | b'0'..=b'9'
                | b'-'
                | b'_'
                | b'.'
                | b'!'
                | b'~'
                | b'*'
                | b'\''
                | b'('
                | b')' => out.push(byte as char),
                other => {
                    out.push('%');
                    out.push(HEX_DIGITS[(other >> 4) as usize] as char);
                    out.push(HEX_DIGITS[(other & 0x0f) as usize] as char);
                }
            }
        }
        Ok(Value::str(out))
    });

    let decode = native("decodeURIComponent", move |_, args| {
        let input = arg_string(args, 0, "decodeURIComponent")?;
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                let hi = bytes
                    .get(i + 1)
                    .copied()
                    .and_then(hex_value)
                    .ok_or_else(|| type_error("decodeURIComponent: URI malformed"))?;
                let lo = bytes
                    .get(i + 2)
                    .copied()
                    .and_then(hex_value)
                    .ok_or_else(|| type_error("decodeURIComponent: URI malformed"))?;
                out.push((hi << 4) | lo);
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        let text =
            String::from_utf8(out).map_err(|_| type_error("decodeURIComponent: URI malformed"))?;
        Ok(Value::str(text))
    });
    (encode, decode)
}

/// Build one `Storage` object (`localStorage` or `sessionStorage`).
///
/// Every method re-derives the origin from the Runtime's document URL, so a
/// script sees exactly one origin-scoped compartment per area.
fn make_storage_value(host: &HostRef, area: StorageArea) -> Value {
    let obj = JsObject::ordinary(None);

    let get_host = host.clone();
    let get_item = native("Storage.getItem", move |_, args| {
        let key = arg_string(args, 0, "Storage.getItem")?;
        let origin = document_origin(&get_host);
        Ok(match get_host.storage.borrow().get(&origin, area, &key) {
            Some(value) => Value::str(value.to_string()),
            None => Value::Null,
        })
    });

    let set_host = host.clone();
    let set_item = native("Storage.setItem", move |_, args| {
        let key = arg_string(args, 0, "Storage.setItem")?;
        let value = arg_string(args, 1, "Storage.setItem")?;
        let origin = document_origin(&set_host);
        set_host
            .storage
            .borrow_mut()
            .set(&origin, area, &key, &value)
            .map_err(storage_error)?;
        Ok(Value::Undefined)
    });

    let remove_host = host.clone();
    let remove_item = native("Storage.removeItem", move |_, args| {
        let key = arg_string(args, 0, "Storage.removeItem")?;
        let origin = document_origin(&remove_host);
        remove_host
            .storage
            .borrow_mut()
            .remove(&origin, area, &key)
            .map_err(storage_error)?;
        Ok(Value::Undefined)
    });

    let clear_host = host.clone();
    let clear = native("Storage.clear", move |_, _| {
        let origin = document_origin(&clear_host);
        clear_host
            .storage
            .borrow_mut()
            .clear(&origin, area)
            .map_err(storage_error)?;
        Ok(Value::Undefined)
    });

    let key_host = host.clone();
    let key = native("Storage.key", move |_, args| {
        let index = match args.first() {
            None | Some(Value::Undefined) => 0.0,
            Some(value) => value.to_number()?,
        };
        if index.is_nan() || index < 0.0 || index.fract() != 0.0 || index > usize::MAX as f64 {
            return Ok(Value::Null);
        }
        let origin = document_origin(&key_host);
        Ok(
            match key_host.storage.borrow().key(&origin, area, index as usize) {
                Some(found) => Value::str(found.to_string()),
                None => Value::Null,
            },
        )
    });

    let length_host = host.clone();
    let length = native("get length", move |_, _| {
        let origin = document_origin(&length_host);
        Ok(Value::Number(
            length_host.storage.borrow().length(&origin, area) as f64,
        ))
    });

    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "getItem", get_item);
        set_data(&mut guard, "setItem", set_item);
        set_data(&mut guard, "removeItem", remove_item);
        set_data(&mut guard, "clear", clear);
        set_data(&mut guard, "key", key);
        set_accessor(&mut guard, "length", Some(length), None);
    }
    Value::Object(obj)
}

// ---------------------------------------------------------------------------
// performance / requestAnimationFrame / AbortController host bindings
// ---------------------------------------------------------------------------
//
// All time here comes from the injected host clock (`Host::now_ms`), which
// only moves when the embedder pumps (`pump_timers` / `pump_animation_frame`).
// No wall-clock reading exists anywhere in this
// slice: `performance.now()` is the injected now relative to the injected
// origin recorded at host creation, and animation callbacks receive that
// same value as their timestamp.

/// Build the `performance` object. `now()` is the injected clock relative to
/// the injected origin; `timeOrigin` is that origin value itself (0.0 in the
/// pump-time domain — the injected clock has no epoch, so this is not a
/// wall-clock milliseconds-since-epoch reading).
fn make_performance_value(host: &HostRef) -> Value {
    let now_host = host.clone();
    let now = native("performance.now", move |_, _| {
        Ok(Value::Number(
            now_host.now_ms.get() - now_host.time_origin_ms.get(),
        ))
    });
    let obj = JsObject::ordinary(None);
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "now", now);
        set_data(
            &mut guard,
            "timeOrigin",
            Value::Number(host.time_origin_ms.get()),
        );
    }
    Value::Object(obj)
}

/// Remove a pending animation frame by id. Unknown/already-fired ids are a
/// no-op. Cancelling an id that exists only in the currently-running pump's
/// snapshot (already taken out of the pending queue) records it in
/// `cancelled_animation_frames` so the pump skips it.
fn cancel_animation_frame(host: &HostRef, id: u64) {
    let existed = {
        let mut queue = host.animation_frames.borrow_mut();
        let existed = queue.frames.iter().any(|frame| frame.id == id);
        queue.frames.retain(|frame| frame.id != id);
        existed
    };
    let inflight = host.inflight_animation_frames.borrow().contains(&id);
    if existed || inflight {
        host.cancelled_animation_frames.borrow_mut().insert(id);
    }
}

/// `requestAnimationFrame` / `cancelAnimationFrame` globals. Registration
/// only queues the callback; it runs exclusively from a host pump.
fn make_animation_globals(host: &HostRef) -> (Value, Value) {
    let raf_host = host.clone();
    let request_animation_frame = native("requestAnimationFrame", move |_, args| {
        let callback = args
            .first()
            .ok_or_else(|| type_error("requestAnimationFrame requires a callback"))?;
        if !callback.is_callable() {
            return Err(type_error(
                "requestAnimationFrame callback must be callable",
            ));
        }
        let mut queue = raf_host.animation_frames.borrow_mut();
        queue.next_id += 1;
        let id = queue.next_id;
        queue.frames.push(AnimationFrame {
            id,
            callback: callback.clone(),
        });
        Ok(Value::Number(id as f64))
    });
    let cancel_host = host.clone();
    let cancel_animation_frame_value = native("cancelAnimationFrame", move |_, args| {
        if let Some(id_value) = args.first() {
            cancel_animation_frame(&cancel_host, id_value.to_number()? as u64);
        }
        Ok(Value::Undefined)
    });
    (request_animation_frame, cancel_animation_frame_value)
}

fn abort_signal_state_of(
    host: &HostRef,
    this: Option<&Value>,
) -> Result<Rc<AbortSignalState>, JsError> {
    let obj = match this {
        Some(Value::Object(o)) => o,
        _ => {
            return Err(type_error(
                "AbortSignal method called with a non-object this",
            ))
        }
    };
    let token = {
        let guard = obj.borrow();
        match guard.props.get(ABORT_SIGNAL_TOKEN_KEY) {
            Some(Property::Data(Value::Number(n))) => *n as u64,
            _ => {
                return Err(type_error(
                    "AbortSignal method called on an unexpected object",
                ))
            }
        }
    };
    host.abort_signal_states
        .borrow()
        .get(&token)
        .cloned()
        .ok_or_else(|| type_error("AbortSignal state no longer exists"))
}

fn abort_controller_state_of(
    host: &HostRef,
    this: Option<&Value>,
) -> Result<Rc<AbortControllerState>, JsError> {
    let obj = match this {
        Some(Value::Object(o)) => o,
        _ => {
            return Err(type_error(
                "AbortController method called with a non-object this",
            ))
        }
    };
    let token = {
        let guard = obj.borrow();
        match guard.props.get(ABORT_CONTROLLER_TOKEN_KEY) {
            Some(Property::Data(Value::Number(n))) => *n as u64,
            _ => {
                return Err(type_error(
                    "AbortController method called on an unexpected object",
                ))
            }
        }
    };
    host.abort_controller_states
        .borrow()
        .get(&token)
        .cloned()
        .ok_or_else(|| type_error("AbortController state no longer exists"))
}

/// Default abort reason when `abort()` is called without one: a plain error
/// object named `AbortError`. This crate has no `DOMException`, so the
/// default reason follows the crate's plain-object error style (own `name` /
/// `message` data properties); an explicitly supplied reason is stored and
/// thrown verbatim instead.
fn default_abort_reason() -> Value {
    let obj = JsObject::ordinary(None);
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "name", Value::str("AbortError"));
        set_data(
            &mut guard,
            "message",
            Value::str("The user aborted a request."),
        );
    }
    Value::Object(obj)
}

/// Build the JS `AbortSignal` wrapper for a state registered under `token`.
/// Only the `abort` listener type is retained; other event types passed to
/// `addEventListener`/`removeEventListener` are ignored (documented subset).
fn make_abort_signal_value(host: &HostRef, token: u64) -> Value {
    let aborted_host = host.clone();
    let aborted_get = native("get AbortSignal.aborted", move |this, _| {
        let state = abort_signal_state_of(&aborted_host, this.as_ref())?;
        Ok(Value::Bool(state.aborted.get()))
    });
    let reason_host = host.clone();
    let reason_get = native("get AbortSignal.reason", move |this, _| {
        let state = abort_signal_state_of(&reason_host, this.as_ref())?;
        if !state.aborted.get() {
            return Err(type_error(
                "AbortSignal.reason: signal has not been aborted",
            ));
        }
        let reason = state.reason.borrow().clone();
        Ok(reason)
    });
    let onabort_get_host = host.clone();
    let onabort_get = native("get AbortSignal.onabort", move |this, _| {
        let state = abort_signal_state_of(&onabort_get_host, this.as_ref())?;
        let handler = state.onabort.borrow().clone().unwrap_or(Value::Null);
        Ok(handler)
    });
    let onabort_set_host = host.clone();
    let onabort_set = native("set AbortSignal.onabort", move |this, args| {
        let state = abort_signal_state_of(&onabort_set_host, this.as_ref())?;
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        if value.is_null() || value.is_undefined() {
            *state.onabort.borrow_mut() = None;
        } else if value.is_callable() {
            *state.onabort.borrow_mut() = Some(value);
        } else {
            return Err(type_error("AbortSignal.onabort must be callable or null"));
        }
        Ok(Value::Undefined)
    });
    let throw_host = host.clone();
    let throw_if_aborted = native("AbortSignal.throwIfAborted", move |this, _| {
        let state = abort_signal_state_of(&throw_host, this.as_ref())?;
        if state.aborted.get() {
            return Err(JsError::thrown(
                state.reason.borrow().clone(),
                Span::default(),
            ));
        }
        Ok(Value::Undefined)
    });
    let add_host = host.clone();
    let add_listener = native("AbortSignal.addEventListener", move |this, args| {
        let state = abort_signal_state_of(&add_host, this.as_ref())?;
        let event_type = arg_string(args, 0, "AbortSignal.addEventListener")?;
        let callback = args
            .get(1)
            .ok_or_else(|| type_error("AbortSignal.addEventListener requires a callback"))?
            .clone();
        if !callback.is_callable() {
            return Err(type_error(
                "AbortSignal.addEventListener callback must be callable",
            ));
        }
        if event_type == "abort" {
            let mut listeners = state.listeners.borrow_mut();
            // EventTarget de-duplicates an identical (type, callback) pair.
            if !listeners.iter().any(|c| c.strict_equals(&callback)) {
                listeners.push(callback);
            }
        }
        Ok(Value::Undefined)
    });
    let remove_host = host.clone();
    let remove_listener = native("AbortSignal.removeEventListener", move |this, args| {
        let state = abort_signal_state_of(&remove_host, this.as_ref())?;
        let event_type = arg_string(args, 0, "AbortSignal.removeEventListener")?;
        let callback = args
            .get(1)
            .ok_or_else(|| type_error("AbortSignal.removeEventListener requires a callback"))?;
        if event_type == "abort" {
            state
                .listeners
                .borrow_mut()
                .retain(|c| !c.strict_equals(callback));
        }
        Ok(Value::Undefined)
    });

    let obj = JsObject::ordinary(None);
    {
        let mut guard = obj.borrow_mut();
        set_data(
            &mut guard,
            ABORT_SIGNAL_TOKEN_KEY,
            Value::Number(token as f64),
        );
        set_accessor(&mut guard, "aborted", Some(aborted_get), None);
        set_accessor(&mut guard, "reason", Some(reason_get), None);
        set_accessor(&mut guard, "onabort", Some(onabort_get), Some(onabort_set));
        set_data(&mut guard, "throwIfAborted", throw_if_aborted);
        set_data(&mut guard, "addEventListener", add_listener);
        set_data(&mut guard, "removeEventListener", remove_listener);
    }
    Value::Object(obj)
}

/// Install the `AbortController` members on the fresh `this` object a `new`
/// call created (so its prototype is the constructor's `prototype`), for a
/// state registered under `token`. `abort()` dispatches synchronously (see
/// [`make_abort_globals`]).
fn make_abort_controller_value(host: &HostRef, token: u64, value: &Value) {
    let signal_host = host.clone();
    let signal_get = native("get AbortController.signal", move |this, _| {
        let state = abort_controller_state_of(&signal_host, this.as_ref())?;
        Ok(state.signal.clone())
    });
    let abort_host = host.clone();
    let abort = native("AbortController.abort", move |this, args| {
        let state = abort_controller_state_of(&abort_host, this.as_ref())?;
        let signal_state = &state.signal_state;
        // Idempotent: a repeat `abort()` changes nothing and fires nothing.
        if signal_state.aborted.get() {
            return Ok(Value::Undefined);
        }
        let reason = match args.first() {
            Some(value) if !value.is_undefined() => value.clone(),
            _ => default_abort_reason(),
        };
        signal_state.aborted.set(true);
        *signal_state.reason.borrow_mut() = reason;
        // Snapshot before invoking: a listener may add/remove listeners or
        // call `abort()` again re-entrantly without borrowing across calls.
        let listeners = signal_state.listeners.borrow().clone();
        let onabort = signal_state.onabort.borrow().clone();
        let event = make_event_object(
            &abort_host,
            "abort".to_string(),
            &Value::Undefined,
            Value::Null,
        );
        if let Value::Object(o) = &event {
            set_data(&mut o.borrow_mut(), "target", state.signal.clone());
        }
        for callback in listeners {
            // Listener exceptions are reported-and-swallowed, as in the DOM:
            // they neither stop the remaining listeners nor propagate out of
            // `abort()`. (Documented divergence from `dispatchEvent` replay,
            // which propagates.)
            let _ = call_raw(&callback, state.signal.clone(), vec![event.clone()]);
        }
        if let Some(callback) = onabort {
            let _ = call_raw(&callback, state.signal.clone(), vec![event]);
        }
        Ok(Value::Undefined)
    });

    if let Value::Object(o) = value {
        let mut guard = o.borrow_mut();
        set_data(
            &mut guard,
            ABORT_CONTROLLER_TOKEN_KEY,
            Value::Number(token as f64),
        );
        set_accessor(&mut guard, "signal", Some(signal_get), None);
        set_data(&mut guard, "abort", abort);
    }
}

/// `AbortController` / `AbortSignal` constructors.
///
/// `AbortController` requires `new`. The engine's `NativeFn` signature
/// receives no `new.target`, so the constructor recognises the fresh `this`
/// that `construct()` creates for a `new` call — an object with no controller
/// token whose prototype is this constructor's `prototype` object (installed
/// below) — and rejects every other call with a `TypeError`. A hand-forged
/// `this` carrying that prototype could pass; closing that hole needs
/// `new.target` in the native signature (a `gudea-javascript` follow-up).
/// Subclassing via `extends` is likewise not recognised.
///
/// `AbortSignal` cannot be constructed directly (as in the browser); signals
/// come from `new AbortController().signal`. `AbortSignal.timeout()` is not
/// provided: it would need a wall clock, which this runtime never reads.
fn make_abort_globals(host: &HostRef) -> (Value, Value) {
    let proto = JsObject::ordinary(None);
    let expected_proto = proto.clone();
    let ctor_host = host.clone();
    let abort_controller = native("AbortController", move |this, _| {
        let is_new_call = match &this {
            Some(Value::Object(o)) => {
                let guard = o.borrow();
                !guard.props.contains_key(ABORT_CONTROLLER_TOKEN_KEY)
                    && guard
                        .proto
                        .as_ref()
                        .is_some_and(|p| Rc::ptr_eq(p, &expected_proto))
            }
            _ => false,
        };
        if !is_new_call {
            return Err(type_error("AbortController constructor requires 'new'"));
        }
        // Populate the fresh `this` from the `new` call rather than minting a
        // different object; its prototype is already this constructor's.
        let controller_value = this.clone().unwrap_or(Value::Undefined);
        let signal_token = ctor_host.next_platform_token();
        let signal_state = Rc::new(AbortSignalState {
            aborted: Cell::new(false),
            reason: RefCell::new(Value::Undefined),
            listeners: RefCell::new(Vec::new()),
            onabort: RefCell::new(None),
        });
        ctor_host
            .abort_signal_states
            .borrow_mut()
            .insert(signal_token, signal_state.clone());
        let signal_value = make_abort_signal_value(&ctor_host, signal_token);
        let controller_token = ctor_host.next_platform_token();
        ctor_host.abort_controller_states.borrow_mut().insert(
            controller_token,
            Rc::new(AbortControllerState {
                signal: signal_value,
                signal_state,
            }),
        );
        make_abort_controller_value(&ctor_host, controller_token, &controller_value);
        Ok(controller_value)
    });
    if let Value::Object(o) = &abort_controller {
        set_data(&mut o.borrow_mut(), "prototype", Value::Object(proto));
    }
    let abort_signal = native("AbortSignal", move |_, _| {
        Err(type_error("Illegal constructor: use new AbortController()"))
    });
    (abort_controller, abort_signal)
}

// ---------------------------------------------------------------------------
// document / console / timer / window globals
// ---------------------------------------------------------------------------

/// (document, console, setTimeout, clearTimeout, setInterval, clearInterval,
///  Event, CustomEvent, dispatchEvent, window, fetchText, fetchStatus,
///  encodeURIComponent, decodeURIComponent, localStorage, sessionStorage,
///  URL, URLSearchParams, TextEncoder, TextDecoder, Blob, structuredClone,
///  performance, requestAnimationFrame, cancelAnimationFrame, AbortController,
///  AbortSignal)
type HostGlobals = (
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
);

fn document_value(host: &HostRef) -> HostGlobals {
    let obj = JsObject::ordinary(None);

    let create_host = host.clone();
    let create_element = native("createElement", move |_, args| {
        let tag = arg_string(args, 0, "createElement")?;
        if tag.is_empty() {
            return Err(type_error("createElement requires a non-empty tag name"));
        }
        // HTML documents lowercase tag names at creation time; the arena
        // stores names verbatim, so do it here.
        let tag = tag.to_ascii_lowercase();
        let id = create_host.doc.borrow_mut().create_element(&tag);
        Ok(element_value(&create_host, id))
    });

    let get_by_id_host = host.clone();
    let get_by_id = native("getElementById", move |_, args| {
        let id_text = arg_string(args, 0, "getElementById")?;
        let doc = get_by_id_host.doc.borrow();
        let found = doc
            .walk(doc.root())
            .find(|&id| doc.attribute(id, "id") == Some(id_text.as_str()));
        Ok(match found {
            Some(id) => element_value(&get_by_id_host, id),
            None => Value::Null,
        })
    });

    let query_host = host.clone();
    let query = native("querySelector", move |_, args| {
        let selector = arg_string(args, 0, "querySelector")?;
        let list = parse_selectors(&selector)
            .map_err(|_| type_error(format!("invalid selector: {selector}")))?;
        let doc = query_host.doc.borrow();
        let found = doc
            .walk(doc.root())
            .find(|&id| gudea_engine::matching::matches_selector_list(&doc, id, &list));
        Ok(match found {
            Some(id) => element_value(&query_host, id),
            None => Value::Null,
        })
    });

    let query_all_host = host.clone();
    let query_all = native("querySelectorAll", move |_, args| {
        let selector = arg_string(args, 0, "querySelectorAll")?;
        let list = parse_selectors(&selector)
            .map_err(|_| type_error(format!("invalid selector: {selector}")))?;
        let ids: Vec<NodeId> = {
            let doc = query_all_host.doc.borrow();
            doc.walk(doc.root())
                .filter(|&id| gudea_engine::matching::matches_selector_list(&doc, id, &list))
                .collect()
        };
        Ok(make_node_list(&query_all_host, ids))
    });

    let by_class_host = host.clone();
    let get_by_class = native("getElementsByClassName", move |_, args| {
        let names = arg_string(args, 0, "getElementsByClassName")?;
        let ids: Vec<NodeId> = {
            let doc = by_class_host.doc.borrow();
            by_class_names(&doc, &names)
        };
        Ok(make_node_list(&by_class_host, ids))
    });

    let by_tag_host = host.clone();
    let get_by_tag = native("getElementsByTagName", move |_, args| {
        let tag = arg_string(args, 0, "getElementsByTagName")?;
        let ids: Vec<NodeId> = {
            let doc = by_tag_host.doc.borrow();
            by_tag_name(&doc, &tag)
        };
        Ok(make_node_list(&by_tag_host, ids))
    });

    let body_host = host.clone();
    let body_get = native("get body", move |_, _| {
        let doc = body_host.doc.borrow();
        Ok(match find_by_tag(&doc, "body") {
            Some(id) => element_value(&body_host, id),
            None => Value::Null,
        })
    });

    let title_get_host = host.clone();
    let title_get = native("get title", move |_, _| {
        let doc = title_get_host.doc.borrow();
        Ok(match find_by_tag(&doc, "title") {
            Some(id) => Value::str(doc.text_content(id)),
            None => Value::str(""),
        })
    });
    let title_set_host = host.clone();
    let title_set = native("set title", move |_, args| {
        let title = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let mut doc = title_set_host.doc.borrow_mut();
        let existing = find_by_tag(&doc, "title");
        let id = match existing {
            Some(id) => id,
            None => {
                let title_node = doc.create_element("title");
                let parent = find_by_tag(&doc, "head").unwrap_or_else(|| doc.root());
                doc.append_child(parent, title_node).map_err(dom_error)?;
                title_node
            }
        };
        replace_text(&mut doc, id, &title)?;
        Ok(Value::Undefined)
    });

    let console_log_host = host.clone();
    let log = native("log", move |_, args| {
        let line = args
            .iter()
            .map(|v| {
                v.to_js_string()
                    .unwrap_or_else(|_| "<unprintable>".to_string())
            })
            .collect::<Vec<String>>()
            .join(" ");
        console_log_host.console.borrow_mut().push(line);
        Ok(Value::Undefined)
    });
    let console = JsObject::ordinary(None);
    {
        let mut guard = console.borrow_mut();
        for name in ["log", "info", "warn", "error"] {
            set_data(&mut guard, name, log.clone());
        }
    }

    let set_timeout_host = host.clone();
    let set_timeout = native("setTimeout", move |_, args| {
        let callback = args
            .first()
            .ok_or_else(|| type_error("setTimeout requires a callback"))?;
        if !callback.is_callable() {
            return Err(type_error("setTimeout callback must be callable"));
        }
        let delay = match args.get(1) {
            Some(v) => v.to_number()?,
            None => 0.0,
        };
        let delay = if delay.is_nan() || delay < 0.0 {
            0.0
        } else {
            delay
        };
        let extra = if args.len() > 2 {
            args[2..].to_vec()
        } else {
            Vec::new()
        };
        let mut queue = set_timeout_host.timers.borrow_mut();
        let id = queue.next_id;
        queue.next_id += 1;
        let seq = queue.next_seq;
        queue.next_seq += 1;
        queue.timers.push(Timer {
            id,
            due: set_timeout_host.now_ms.get() + delay,
            seq,
            callback: callback.clone(),
            args: extra,
            interval: None,
        });
        Ok(Value::Number(id as f64))
    });

    // Both clear functions share one id space and the same cancellation path,
    // as in the browser (`clearTimeout` and `clearInterval` are interchangeable).
    fn clear_timer(host: &HostRef, id: u64) {
        let mut queue = host.timers.borrow_mut();
        let existed = queue.timers.iter().any(|t| t.id == id);
        queue.timers.retain(|t| t.id != id);
        drop(queue);
        if existed {
            host.cancelled.borrow_mut().insert(id);
        }
    }

    let clear_timeout_host = host.clone();
    let clear_timeout = native("clearTimeout", move |_, args| {
        if let Some(id_value) = args.first() {
            clear_timer(&clear_timeout_host, id_value.to_number()? as u64);
        }
        Ok(Value::Undefined)
    });

    let set_interval_host = host.clone();
    let set_interval = native("setInterval", move |_, args| {
        let callback = args
            .first()
            .ok_or_else(|| type_error("setInterval requires a callback"))?;
        if !callback.is_callable() {
            return Err(type_error("setInterval callback must be callable"));
        }
        let period = match args.get(1) {
            Some(v) => v.to_number()?,
            None => 0.0,
        };
        let period = if period.is_nan() || period < 0.0 {
            0.0
        } else {
            period
        };
        let extra = if args.len() > 2 {
            args[2..].to_vec()
        } else {
            Vec::new()
        };
        let mut queue = set_interval_host.timers.borrow_mut();
        let id = queue.next_id;
        queue.next_id += 1;
        let seq = queue.next_seq;
        queue.next_seq += 1;
        queue.timers.push(Timer {
            id,
            due: set_interval_host.now_ms.get() + period,
            seq,
            callback: callback.clone(),
            args: extra,
            interval: Some(period),
        });
        Ok(Value::Number(id as f64))
    });
    let clear_interval_host = host.clone();
    let clear_interval = native("clearInterval", move |_, args| {
        if let Some(id_value) = args.first() {
            clear_timer(&clear_interval_host, id_value.to_number()? as u64);
        }
        Ok(Value::Undefined)
    });

    let event_host = host.clone();
    let event_ctor = native("Event", move |_, args| {
        let event_type = arg_string(args, 0, "Event")?;
        let init = args.get(1).cloned().unwrap_or(Value::Undefined);
        Ok(make_event_object(
            &event_host,
            event_type,
            &init,
            Value::Null,
        ))
    });

    let custom_event_host = host.clone();
    let custom_event_ctor = native("CustomEvent", move |_, args| {
        let event_type = arg_string(args, 0, "CustomEvent")?;
        let init = args.get(1).cloned().unwrap_or(Value::Undefined);
        // DOM default: a missing `detail` dictionary member is `null`, while
        // an explicit `detail: undefined` remains `undefined`.
        let detail = match find_property_raw(&init, "detail") {
            Some(Property::Data(v)) => v,
            Some(Property::Accessor {
                getter: Some(g), ..
            }) => call_raw(&g, init.clone(), vec![]).unwrap_or(Value::Null),
            _ => Value::Null,
        };
        Ok(make_event_object(
            &custom_event_host,
            event_type,
            &init,
            detail,
        ))
    });

    let dispatch_host = host.clone();
    let dispatch = native("dispatchEvent", move |_, args| {
        let target = this_token(args.first().cloned(), &dispatch_host)?;
        // Standard-ish form: `dispatchEvent(target, eventObject)` returns the
        // `!defaultPrevented` boolean. The legacy string form is kept for
        // backwards compatibility and also returns a boolean now.
        if let Some(candidate) = args.get(1) {
            if let Value::Object(_) = candidate {
                let state = event_state_of(Some(candidate), &dispatch_host)?;
                let (event_type, bubbles) = {
                    let s = state.0.borrow();
                    (s.event_type.clone(), s.bubbles)
                };
                dispatch_impl(&dispatch_host, target, &event_type, bubbles, &state)
                    .map_err(|e| type_error(e.to_string()))?;
                let prevented = state.0.borrow().default_prevented;
                return Ok(Value::Bool(!prevented));
            }
        }
        let event_type = arg_string(args, 1, "dispatchEvent")?;
        let bubbles = args.get(2).map(|v| v.to_boolean()).unwrap_or(false);
        let state = EventStateRef::new(event_type.clone(), bubbles, true, Value::Null);
        dispatch_impl(&dispatch_host, target, &event_type, bubbles, &state)
            .map_err(|e| type_error(e.to_string()))?;
        let prevented = state.0.borrow().default_prevented;
        Ok(Value::Bool(!prevented))
    });

    let (fetch_text, fetch_status) = make_fetch_globals(host);
    let (encode_uri_component, decode_uri_component) = make_uri_globals();
    let local_storage = make_storage_value(host, StorageArea::Local);
    let session_storage = make_storage_value(host, StorageArea::Session);
    let (url_ctor, params_ctor, text_encoder_ctor, text_decoder_ctor, blob_ctor, structured_clone) =
        crate::platform::platform_globals(host);
    let performance = make_performance_value(host);
    let (request_animation_frame, cancel_animation_frame) = make_animation_globals(host);
    let (abort_controller_ctor, abort_signal_ctor) = make_abort_globals(host);

    let window = JsObject::ordinary(None);
    {
        let mut guard = window.borrow_mut();
        // `window` aliases the host globals installed in the interpreter.
        set_data(&mut guard, "document", Value::Object(obj.clone()));
        set_data(&mut guard, "console", Value::Object(console.clone()));
        set_data(&mut guard, "setTimeout", set_timeout.clone());
        set_data(&mut guard, "clearTimeout", clear_timeout.clone());
        set_data(&mut guard, "setInterval", set_interval.clone());
        set_data(&mut guard, "clearInterval", clear_interval.clone());
        set_data(&mut guard, "Event", event_ctor.clone());
        set_data(&mut guard, "CustomEvent", custom_event_ctor.clone());
        set_data(&mut guard, "dispatchEvent", dispatch.clone());
        set_data(&mut guard, "fetchText", fetch_text.clone());
        set_data(&mut guard, "fetchStatus", fetch_status.clone());
        set_data(
            &mut guard,
            "encodeURIComponent",
            encode_uri_component.clone(),
        );
        set_data(
            &mut guard,
            "decodeURIComponent",
            decode_uri_component.clone(),
        );
        set_data(&mut guard, "localStorage", local_storage.clone());
        set_data(&mut guard, "sessionStorage", session_storage.clone());
        set_data(&mut guard, "URL", url_ctor.clone());
        set_data(&mut guard, "URLSearchParams", params_ctor.clone());
        set_data(&mut guard, "TextEncoder", text_encoder_ctor.clone());
        set_data(&mut guard, "TextDecoder", text_decoder_ctor.clone());
        set_data(&mut guard, "Blob", blob_ctor.clone());
        set_data(&mut guard, "structuredClone", structured_clone.clone());
        set_data(&mut guard, "performance", performance.clone());
        set_data(
            &mut guard,
            "requestAnimationFrame",
            request_animation_frame.clone(),
        );
        set_data(
            &mut guard,
            "cancelAnimationFrame",
            cancel_animation_frame.clone(),
        );
        set_data(&mut guard, "AbortController", abort_controller_ctor.clone());
        set_data(&mut guard, "AbortSignal", abort_signal_ctor.clone());
        set_data(&mut guard, "window", Value::Object(window.clone()));
    }
    // The fresh `window` object is returned to the caller (see the tuple
    // below) and stored on that one `Runtime`; it is intentionally not
    // written into shared host state, so creating an isolated runtime can
    // never clobber the page runtime's window.

    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "createElement", create_element);
        set_data(&mut guard, "getElementById", get_by_id);
        set_data(&mut guard, "querySelector", query);
        set_data(&mut guard, "querySelectorAll", query_all);
        set_data(&mut guard, "getElementsByClassName", get_by_class);
        set_data(&mut guard, "getElementsByTagName", get_by_tag);
        set_accessor(&mut guard, "body", Some(body_get), None);
        set_accessor(&mut guard, "title", Some(title_get), Some(title_set));
    }

    (
        Value::Object(obj),
        Value::Object(console),
        set_timeout,
        clear_timeout,
        set_interval,
        clear_interval,
        event_ctor,
        custom_event_ctor,
        dispatch,
        Value::Object(window),
        fetch_text,
        fetch_status,
        encode_uri_component,
        decode_uri_component,
        local_storage,
        session_storage,
        url_ctor,
        params_ctor,
        text_encoder_ctor,
        text_decoder_ctor,
        blob_ctor,
        structured_clone,
        performance,
        request_animation_frame,
        cancel_animation_frame,
        abort_controller_ctor,
        abort_signal_ctor,
    )
}

fn dispatch_impl(
    host: &HostRef,
    target: NodeId,
    event_type: &str,
    bubbles: bool,
    state: &EventStateRef,
) -> Result<usize, WebApiError> {
    let state = if state.1 == 0 {
        host.register_event_state(state.clone())
    } else {
        state.clone()
    };
    let pending: Rc<RefCell<Vec<PendingInvoke>>> = Rc::new(RefCell::new(Vec::new()));
    *host.current_pending.borrow_mut() = Some(pending.clone());
    *host.current_event_state.borrow_mut() = Some(state.clone());

    let dispatch_result = {
        let doc = host.doc.borrow();
        let mut events = host.events.borrow_mut();
        let cancelable = state.0.borrow().cancelable;
        let mut event = Event::new(
            event_type,
            EventInit {
                bubbles,
                cancelable,
            },
        );
        events.dispatch(&doc, &mut event, target)
    };

    *host.current_pending.borrow_mut() = None;
    *host.current_event_state.borrow_mut() = None;
    dispatch_result?;

    // Replay JS callbacks only after the arena borrow has been released, so a
    // listener can freely mutate the DOM, log, or schedule timers.
    let calls = std::mem::take(&mut *pending.borrow_mut());
    let count = calls.len();
    for call in calls {
        let this_value = host
            .element_values
            .borrow()
            .get(&call.this_node)
            .cloned()
            .unwrap_or(Value::Undefined);
        call_raw(&call.callback, this_value, vec![call.event])?;
    }
    Ok(count)
}

// ---------------------------------------------------------------------------
// Public Runtime API
// ---------------------------------------------------------------------------

impl Runtime {
    /// A runtime over a fresh, empty document, default origin
    /// (`http://localhost/`), private in-memory storage and a default fetch
    /// session.
    pub fn new() -> Self {
        Self::from_parts(
            Document::new(),
            DEFAULT_DOCUMENT_URL,
            StorageHandle::new(),
            FetchSession::new(),
        )
    }

    /// A runtime over an existing arena document, with default origin and
    /// storage.
    ///
    /// The document is moved into shared host state; use [`Runtime::document`]
    /// and [`Runtime::document_mut`] to access it afterwards.
    pub fn from_document(doc: Document) -> Self {
        Self::from_parts(
            doc,
            DEFAULT_DOCUMENT_URL,
            StorageHandle::new(),
            FetchSession::new(),
        )
    }

    /// Use a shared Web Storage backend. Two Runtimes with the same handle
    /// share `localStorage` data (and the same in-memory `sessionStorage`
    /// compartments), while origins still isolate each other.
    pub fn with_storage(storage: StorageHandle) -> Self {
        Self::from_parts(
            Document::new(),
            DEFAULT_DOCUMENT_URL,
            storage,
            FetchSession::new(),
        )
    }

    /// Use a preconfigured [`FetchSession`] (for example one with an injected
    /// deterministic transport, cache policy or clock).
    pub fn with_fetch_session(session: FetchSession) -> Self {
        Self::from_parts(
            Document::new(),
            DEFAULT_DOCUMENT_URL,
            StorageHandle::new(),
            session,
        )
    }

    /// Use a deterministic fetch transport instead of real TCP/TLS. No socket
    /// is opened; the transport sees the fully built request.
    pub fn with_fetch_transport<F>(transport: F) -> Self
    where
        F: FnMut(
                &gudea_network::fetch::ParsedUrl,
                &gudea_network::http::Request,
            ) -> Result<gudea_network::http::Response, FetchError>
            + 'static,
    {
        Self::with_fetch_session(FetchSession::new().with_transport(transport))
    }

    fn from_parts(
        doc: Document,
        document_url: &str,
        storage: StorageHandle,
        fetch: FetchSession,
    ) -> Self {
        Self::from_host(Host::new(doc, document_url.to_string(), storage, fetch))
    }

    /// A separate JavaScript global environment over the **same** host state.
    ///
    /// The document, console, timers, event registry, storage and fetch session
    /// are shared through `Rc<Host>`; only the interpreter's globals and call
    /// stack are fresh. Each runtime also owns its **own** `window` object
    /// (see `Runtime::window_value`): creating an isolated runtime never
    /// replaces the page runtime's window, script mutations through an
    /// isolated `window` stay in that runtime, and
    /// [`Runtime::install_host_value`] mirrors a host global onto the window
    /// of the runtime it was installed on — and only that runtime. This is a
    /// distinct global environment, **not** a security realm, isolated world
    /// in the spec sense, or sandbox: the shared host state behind the
    /// globals remains fully visible to both sides.
    pub fn isolated_from(&self) -> Self {
        Self::from_host(self.host.clone())
    }

    fn from_host(host: HostRef) -> Self {
        let (
            document,
            console,
            set_timeout,
            clear_timeout,
            set_interval,
            clear_interval,
            event_ctor,
            custom_event_ctor,
            dispatch,
            window,
            fetch_text,
            fetch_status,
            encode_uri_component,
            decode_uri_component,
            local_storage,
            session_storage,
            url_ctor,
            params_ctor,
            text_encoder_ctor,
            text_decoder_ctor,
            blob_ctor,
            structured_clone,
            performance,
            request_animation_frame,
            cancel_animation_frame,
            abort_controller_ctor,
            abort_signal_ctor,
        ) = document_value(&host);
        // This runtime's own freshly built `window` object. Kept on the
        // `Runtime` itself (not in shared host state) so isolated runtimes
        // cannot clobber each other's — or the page's — window.
        let window_value = window.clone();
        let hosts = vec![
            ("document".to_string(), document),
            ("console".to_string(), console),
            ("setTimeout".to_string(), set_timeout),
            ("clearTimeout".to_string(), clear_timeout),
            ("setInterval".to_string(), set_interval),
            ("clearInterval".to_string(), clear_interval),
            ("Event".to_string(), event_ctor),
            ("CustomEvent".to_string(), custom_event_ctor),
            ("dispatchEvent".to_string(), dispatch),
            ("window".to_string(), window),
            ("fetchText".to_string(), fetch_text),
            ("fetchStatus".to_string(), fetch_status),
            ("encodeURIComponent".to_string(), encode_uri_component),
            ("decodeURIComponent".to_string(), decode_uri_component),
            ("localStorage".to_string(), local_storage),
            ("sessionStorage".to_string(), session_storage),
            ("URL".to_string(), url_ctor),
            ("URLSearchParams".to_string(), params_ctor),
            ("TextEncoder".to_string(), text_encoder_ctor),
            ("TextDecoder".to_string(), text_decoder_ctor),
            ("Blob".to_string(), blob_ctor),
            ("structuredClone".to_string(), structured_clone),
            ("performance".to_string(), performance),
            ("requestAnimationFrame".to_string(), request_animation_frame),
            ("cancelAnimationFrame".to_string(), cancel_animation_frame),
            ("AbortController".to_string(), abort_controller_ctor),
            ("AbortSignal".to_string(), abort_signal_ctor),
        ];
        let interp = Interp::new_with_hosts("", hosts);
        Runtime {
            host,
            interp,
            window_value,
        }
    }

    /// Document URL whose tuple origin scopes `localStorage` and
    /// `sessionStorage`. Defaults to [`DEFAULT_DOCUMENT_URL`].
    pub fn document_url(&self) -> String {
        self.host.document_url.borrow().clone()
    }

    /// Change the document URL (and therefore the storage origin) at any time.
    /// Malformed URLs fall back to the default origin.
    pub fn set_document_url(&self, url: impl Into<String>) {
        *self.host.document_url.borrow_mut() = url.into();
    }

    /// The Web Storage backend used by this Runtime's storage globals.
    pub fn storage(&self) -> StorageHandle {
        self.host.storage.clone()
    }

    /// Replace the fetch session (cache, cookie jar, transport, clock).
    pub fn set_fetch_session(&self, session: FetchSession) {
        *self.host.fetch.borrow_mut() = session;
    }

    /// Immutable access to the underlying arena document.
    pub fn document(&self) -> Ref<'_, Document> {
        self.host.doc.borrow()
    }

    /// Mutable access to the underlying arena document (for building test
    /// fixtures or for engine-side consumers).
    pub fn document_mut(&self) -> RefMut<'_, Document> {
        self.host.doc.borrow_mut()
    }

    /// Serialize the whole document subtree as HTML.
    pub fn serialized_document(&self) -> String {
        let doc = self.host.doc.borrow();
        doc.serialize(doc.root())
    }

    /// Install (or replace) one host binding after construction, mirroring it
    /// onto **this runtime's own** `window` (and no other runtime's window).
    /// Used by embedding modules such as the deterministic Web Worker model
    /// to inject their constructors/scheduler into a Runtime.
    pub(crate) fn install_host_value(&mut self, name: &str, value: Value) {
        self.interp.install_host(name, value.clone());
        if let Value::Object(o) = self.window_value.clone() {
            set_data(&mut o.borrow_mut(), name, value);
        }
    }

    /// Read a global binding from this runtime's environment. Returns `None`
    /// for an unbound name or a binding in the temporal dead zone. This is how
    /// the worker model observes the `onmessage = fn` assignment made by a
    /// worker script.
    pub(crate) fn global_binding(&self, name: &str) -> Option<Value> {
        gudea_javascript::env::Env::try_get(&self.interp.global_env(), name)
            .ok()
            .flatten()
    }

    /// Parse and evaluate a classic script in this runtime's interpreter.
    /// Globals declared by earlier evaluations persist.
    pub fn eval(&mut self, source: &str) -> Result<Value, JsError> {
        let program = parse_script(source).map_err(|e| JsError::from_syntax(&e, source))?;
        self.interp.run_program(&program).map_err(|e| e.at(source))
    }

    /// Lines written by `console.log` / `info` / `warn` / `error`, in order.
    pub fn console(&self) -> Vec<String> {
        self.host.console.borrow().clone()
    }

    /// Remove and return all captured console lines.
    pub fn take_console(&self) -> Vec<String> {
        std::mem::take(&mut *self.host.console.borrow_mut())
    }

    /// The time used as the base for newly scheduled timers.
    pub fn now_ms(&self) -> f64 {
        self.host.now_ms.get()
    }

    /// Number of timers still pending (cancelled and fired timers are gone).
    pub fn pending_timers(&self) -> usize {
        self.host.timers.borrow().timers.len()
    }

    /// Number of `requestAnimationFrame` callbacks still pending (cancelled
    /// and fired callbacks are gone).
    pub fn pending_animation_frames(&self) -> usize {
        self.host.animation_frames.borrow().frames.len()
    }

    /// Advance the injected clock to `now_ms` and fire one animation frame:
    /// every callback pending at the start of the call, in registration
    /// order, each receiving `now_ms - time_origin` (the same value
    /// `performance.now()` reports at that moment) as its
    /// `DOMHighResTimeStamp` argument. Timers are **not** fired by this pump.
    ///
    /// A callback registered *during* a callback waits for the next pump
    /// (the pending queue is taken as a snapshot first); cancelling a later
    /// callback in the same batch from an earlier one suppresses it. Callback
    /// errors are swallowed (as for timers) and the callback still counts as
    /// fired. Returns how many animation callbacks fired.
    ///
    /// This is the only way animation callbacks make progress: nothing is
    /// driven by a background thread or wall clock.
    pub fn pump_animation_frame(&mut self, now_ms: impl Into<f64>) -> usize {
        let now_ms = now_ms.into();
        self.host.now_ms.set(now_ms);
        self.fire_animation_frame()
    }

    /// Fire the currently pending animation batch (snapshot semantics; see
    /// [`Runtime::pump_animation_frame`]). The injected clock must already
    /// have been set by the caller.
    fn fire_animation_frame(&mut self) -> usize {
        let frames = std::mem::take(&mut self.host.animation_frames.borrow_mut().frames);
        *self.host.inflight_animation_frames.borrow_mut() =
            frames.iter().map(|frame| frame.id).collect();
        let timestamp = self.host.now_ms.get() - self.host.time_origin_ms.get();
        let mut count = 0;
        for frame in frames {
            // A cancel from an earlier callback in this batch suppresses any
            // later callback that was already snapshotted above.
            if self
                .host
                .cancelled_animation_frames
                .borrow()
                .contains(&frame.id)
            {
                continue;
            }
            // A callback error must not abort the remaining callbacks (same
            // policy as timer callbacks in `pump_timers`).
            let _ = call_raw(
                &frame.callback,
                self.window_value.clone(),
                vec![Value::Number(timestamp)],
            );
            count += 1;
        }
        self.host.cancelled_animation_frames.borrow_mut().clear();
        self.host.inflight_animation_frames.borrow_mut().clear();
        count
    }

    /// Fire every non-cancelled timer whose due time is `<= now_ms`, in
    /// (due time, insertion order) order, then fire one animation-frame batch
    /// (see [`Runtime::pump_animation_frame`]), and return how many callbacks
    /// fired in total (timers + animation callbacks).
    ///
    /// The animation batch is snapshotted after the timers run, so a
    /// `requestAnimationFrame` registered by a timer callback in this pump
    /// fires in this same pump, while one registered by an animation
    /// callback waits for the next pump.
    ///
    /// This is the **only** way timers (and, via this pump, animation frames)
    /// make progress: nothing is driven by a background thread or wall clock.
    pub fn pump_timers(&mut self, now_ms: impl Into<f64>) -> usize {
        let now_ms = now_ms.into();
        self.host.now_ms.set(now_ms);
        let due: Vec<Timer> = {
            let mut queue = self.host.timers.borrow_mut();
            let mut due: Vec<Timer> = queue
                .timers
                .iter()
                .filter(|t| t.due <= now_ms)
                .cloned()
                .collect();
            due.sort_by(|a, b| {
                a.due
                    .partial_cmp(&b.due)
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| a.seq.cmp(&b.seq))
            });
            let fired: Vec<u64> = due.iter().map(|t| t.id).collect();
            queue.timers.retain(|t| !fired.contains(&t.id));
            // Re-arm intervals *before* invoking callbacks. This gives the
            // re-armed firing a fresh sequence number (so it is ordered
            // against timeouts scheduled during callbacks) and means
            // `clearInterval(id)` from a callback cancels the next firing by
            // removing the re-armed entry with the same id.
            let mut rearmed = Vec::new();
            for timer in &due {
                if let Some(period) = timer.interval {
                    let seq = queue.next_seq;
                    queue.next_seq += 1;
                    rearmed.push(Timer {
                        id: timer.id,
                        due: timer.due + period,
                        seq,
                        callback: timer.callback.clone(),
                        args: timer.args.clone(),
                        interval: timer.interval,
                    });
                }
            }
            queue.timers.extend(rearmed);
            due
        };
        let mut count = 0;
        for timer in due {
            // A clear from an earlier callback in this pump suppresses any
            // later firing of the same id that was already snapshotted above.
            if self.host.cancelled.borrow().contains(&timer.id) {
                continue;
            }
            // A callback error must not abort the remaining timers; callbacks
            // are plain JS functions whose errors are observable via eval.
            let _ = call_raw(&timer.callback, Value::Undefined, timer.args);
            count += 1;
        }
        self.host.cancelled.borrow_mut().clear();
        count + self.fire_animation_frame()
    }

    /// Dispatch a DOM event at `target` over the arena tree, then invoke every
    /// JS listener that `gudea-dom` selected. Returns the number of JS
    /// callbacks invoked.
    pub fn dispatch_event(
        &self,
        target: NodeId,
        event_type: &str,
        bubbles: bool,
    ) -> Result<usize, WebApiError> {
        let state = EventStateRef::new(event_type.to_string(), bubbles, true, Value::Null);
        dispatch_impl(&self.host, target, event_type, bubbles, &state)
    }

    /// Number of registered DOM listeners (all nodes, all event types).
    pub fn listener_count(&self) -> usize {
        self.host.events.borrow().listener_count()
    }

    /// The canvas 2d operations recorded for one node so far, in call
    /// order.
    ///
    /// **Test seam, not a spec API.** The WHATWG Canvas 2D API has no
    /// operation-list concept; this returns the recording this crate
    /// keeps instead of rasterizing eagerly (see [`CanvasOp`]). Returns an
    /// empty vec for a node that is not a canvas or whose context was
    /// never created with `getContext('2d')`. The recording is shared
    /// across isolated runtimes over the same host (like the document),
    /// and grows unboundedly for the lifetime of the host.
    ///
    /// Only *painting* calls are recorded (`fillRect`, `clearRect`, `fill`,
    /// `stroke`, `putImageData`, `save`, `restore`); path-building and
    /// transform calls are state, captured into the ops they affect.
    pub fn canvas_ops_for_test(&self, id: NodeId) -> Vec<CanvasOp> {
        self.host.canvas_ops_for_node(id)
    }

    /// Rasterizes the recorded 2d operations for one canvas node into a
    /// straight-alpha RGBA8 buffer sized by the element's current
    /// `width`/`height` (spec defaults 300×150).
    ///
    /// **Test/host seam, not a spec API.** Returns `None` when the node is
    /// not a canvas element, when no 2d context was ever created for it, or
    /// when the backing store would exceed the rasterizer's documented
    /// pixel cap.
    ///
    /// Painting replays the recorded ops in call order, with coverage and
    /// sampling rules documented on `rasterize_canvas_ops` (the exact
    /// per-call algorithm lives on the helpers it calls):
    ///
    /// - `fillRect` composites src-over with the fill style and CTM captured
    ///   at call time; `clearRect` erases to transparent (destination-out
    ///   within the shape); negative dimensions flip the rectangle.
    /// - `fill`/`stroke` paint the path snapshotted at paint time, with the
    ///   CTM captured then (paths are user space, transformed at paint
    ///   time). Fills use the even-odd scanline rule; strokes use a
    ///   deterministic one-sample-per-device-pixel DDA with integer
    ///   `lineWidth` thickness.
    /// - Linear gradients project device pixel centers back into user space
    ///   and interpolate stops in straight sRGB; `putImageData` copies bytes
    ///   verbatim (no compositing).
    ///
    /// Documented divergences: `hsl()`/`hsla()`/`var()` colors (fill,
    /// stroke or gradient stop) paint nothing; there is no antialiasing, no
    /// line joins/caps/dashes, no `globalAlpha`, no `clip`, and the stroke
    /// width is applied in device space rather than scaled by the CTM.
    pub fn canvas_rgba_for_test(&self, id: NodeId) -> Option<(u32, u32, Vec<u8>)> {
        let (ops, width, height) = {
            let doc = self.host.doc.borrow();
            if !doc
                .tag_name(id)
                .is_some_and(|t| t.eq_ignore_ascii_case("canvas"))
            {
                return None;
            }
            let width = canvas_dimension(&doc, id, "width", 300);
            let height = canvas_dimension(&doc, id, "height", 150);
            let ops = self.host.canvas_ops_for_node(id);
            (ops, width, height)
        };
        // A canvas whose context was never created has no recording at all;
        // distinguish that from a context with zero ops (all-transparent).
        self.host.canvas_context_tokens.borrow().get(&id)?;
        let (w, h) = (width as u32, height as u32);
        let pixels = rasterize_canvas_ops(&ops, w, h)?;
        Some((w, h, pixels))
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn debug(rt: &mut Runtime, expression: &str) -> String {
        rt.eval(expression)
            .unwrap_or_else(|e| panic!("eval failed: {e}"))
            .to_debug_string()
    }

    /// Each runtime owns its own `window` object: creating an isolated
    /// runtime must not clobber the page's window, and mutations through one
    /// runtime's `window` must not be visible through another's.
    #[test]
    fn isolated_runtimes_have_independent_windows() {
        let mut page = Runtime::new();
        page.eval("window.marker = 'page'; var pageOnly = 1;")
            .unwrap();

        let mut iso_a = page.isolated_from();
        let mut iso_b = page.isolated_from();

        // Neither isolated runtime inherits the page window's mutations,
        // and they do not share globals with each other either.
        assert_eq!(debug(&mut iso_a, "typeof window.marker"), "\"undefined\"");
        assert_eq!(debug(&mut iso_b, "typeof window.marker"), "\"undefined\"");
        assert_eq!(debug(&mut iso_a, "typeof pageOnly"), "\"undefined\"");

        iso_a.eval("window.marker = 'a'; var onlyA = 2;").unwrap();
        assert_eq!(debug(&mut iso_b, "typeof window.marker"), "\"undefined\"");
        assert_eq!(debug(&mut iso_b, "typeof onlyA"), "\"undefined\"");
        assert_eq!(debug(&mut page, "window.marker"), "\"page\"");
        assert_eq!(debug(&mut page, "typeof onlyA"), "\"undefined\"");
    }

    /// `install_host_value` mirrors onto the installing runtime's own window
    /// only. Regression test for the former shared host-wide window slot,
    /// which was overwritten by every `isolated_from()` call — installing a
    /// global on the page after creating an isolated runtime used to mirror
    /// it onto the isolated runtime's window instead of the page's.
    #[test]
    fn install_host_value_mirrors_only_onto_the_installing_runtimes_window() {
        let mut page = Runtime::new();
        let mut iso = page.isolated_from();

        page.install_host_value("PageProbe", Value::Number(7.0));
        assert_eq!(debug(&mut page, "typeof PageProbe"), "\"number\"");
        assert_eq!(debug(&mut page, "typeof window.PageProbe"), "\"number\"");
        assert_eq!(debug(&mut iso, "typeof PageProbe"), "\"undefined\"");
        assert_eq!(debug(&mut iso, "typeof window.PageProbe"), "\"undefined\"");

        iso.install_host_value("IsoProbe", Value::Number(9.0));
        assert_eq!(debug(&mut iso, "typeof IsoProbe"), "\"number\"");
        assert_eq!(debug(&mut iso, "typeof window.IsoProbe"), "\"number\"");
        assert_eq!(debug(&mut page, "typeof IsoProbe"), "\"undefined\"");
        assert_eq!(debug(&mut page, "typeof window.IsoProbe"), "\"undefined\"");
    }
}
