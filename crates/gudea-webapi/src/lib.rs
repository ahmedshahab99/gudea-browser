//! # gudea-webapi
//!
//! JavaScript ↔ DOM host bindings for the GUDEA browser. This crate makes a
//! [`gudea_javascript`] interpreter operate on a real [`gudea_dom::Document`]:
//! scripts can find elements, read and mutate text/attributes, write to a
//! captured console, schedule deterministic timers and register DOM event
//! listeners.
//!
//! Everything is built from the public host-binding surface of
//! `gudea-javascript` (`Interp::new_with_hosts` / `eval_with_host`) using
//! ordinary `Rc<RefCell<_>>`-backed native functions. The crate is std-only
//! and `#![forbid(unsafe_code)]`.
//!
//! ## What is implemented (and tested)
//!
//! - `document.getElementById`, `document.querySelector` (via
//!   [`gudea_css::parse_selectors`] + [`gudea_engine::matching`]), `document.body`,
//!   `document.title` (get/set).
//! - Element objects: `textContent` (get/set), `getAttribute`, `setAttribute`,
//!   `id`, `className`, `tagName`, `innerHTML` (get/set), `style`
//!   (CSSStyleDeclaration subset reflecting the inline `style` attribute),
//!   `appendChild`/`removeChild`/`insertBefore`, `classList`
//!   (`add`/`remove`/`toggle`/`contains`), `addEventListener` and
//!   `removeEventListener`.
//! - `document.createElement(tag)`: creates a detached element (tag names are
//!   ASCII-lowercased, as in HTML documents).
//! - `innerHTML` parsing reuses `gudea_html::parse` on a wrapper document and
//!   deep-adopts the wrapper's children into the host document. This is a
//!   documented subset (see the non-goals below), not the HTML fragment
//!   parsing algorithm.
//! - `console.log` (and `info`/`warn`/`error` aliases) captured into a
//!   Rust-retrievable `Vec<String>`.
//! - Deterministic `setTimeout`/`clearTimeout` **and**
//!   `setInterval`/`clearInterval`: callbacks fire **only** when
//!   [`Runtime::pump_timers`] is called with an explicit time value. Intervals
//!   are re-armed at `due + period` with a fresh sequence number, so they are
//!   ordered against timeouts by (due time, insertion order); `clearInterval`
//!   from a callback cancels the already-re-armed next firing by id.
//! - Deterministic `performance.now()` / `performance.timeOrigin` and
//!   `requestAnimationFrame` / `cancelAnimationFrame`, plus
//!   `AbortController` / `AbortSignal`, all driven by the same injected
//!   host clock as the timers (never a wall clock). `performance.now()` is
//!   the injected now relative to the injected origin recorded at host
//!   creation; `timeOrigin` reports that origin value (0.0 in the pump-time
//!   domain — the injected clock has no epoch, so it is not a
//!   milliseconds-since-epoch reading). Animation callbacks fire only from a
//!   host pump: [`Runtime::pump_timers`] fires due timers first and then one
//!   animation batch, [`Runtime::pump_animation_frame`] fires only the
//!   animation batch. Each callback receives the injected pump time as its
//!   timestamp, callbacks registered during a callback wait for the next
//!   pump, cancel-before/in-batch suppresses, and callback errors are
//!   swallowed (as for timers).
//! - `AbortController` signals: `signal.aborted`, `signal.reason` (reading
//!   it before abort throws a `TypeError`, as this crate has no
//!   `DOMException`; the no-argument default reason is an `AbortError`-named
//!   plain error object), `signal.throwIfAborted()` (throws the stored
//!   reason), and `addEventListener('abort', cb)` / `removeEventListener` /
//!   `onabort`. `abort(reason?)` dispatches **synchronously** (this runtime
//!   has no microtask pump of its own), once only, with listener exceptions
//!   swallowed as the DOM reports them; duplicate registration of the same
//!   callback is de-duplicated and only the `abort` type is retained.
//! - `window` exposing the installed host globals; `dispatchEvent` bridging
//!   to [`gudea_dom::EventRegistry`] (capture/bubble ordering, `once`).
//! - `Event` / `CustomEvent` global constructors. `CustomEvent.detail` holds
//!   any JS value. `element.dispatchEvent(event)` (and the legacy global
//!   `dispatchEvent(target, event)`) return `true`, or `false` if
//!   `preventDefault()` was called on a cancelable event. Listener event
//!   objects and the original object share the cancel/detail state.
//! - `document.querySelectorAll`, `getElementsByClassName` and
//!   `getElementsByTagName` return snapshot NodeList-like objects with
//!   `length`, indexed access, `item(i)` and `forEach(cb, thisArg)`.
//! - `element.remove()`, `element.children` (element children only) and
//!   `element.parentElement`.
//! - Deterministic synchronous network bindings: `fetchText(url)`,
//!   `fetchStatus(url)` over [`gudea_network::fetch::FetchSession`], plus
//!   first-party `encodeURIComponent`/`decodeURIComponent`.
//! - `localStorage` / `sessionStorage` bound to
//!   [`gudea_storage::webstorage::WebStorage`], scoped to the Runtime's
//!   document URL origin; quota failures surface as JS `TypeError`s.
//! - Canvas 2D recording subset: `document.createElement('canvas')`
//!   elements expose reflected `width`/`height` (default 300×150),
//!   `getContext('2d')` returning one stable context object per element
//!   (any other mode returns `null`, as the spec requires), and on that
//!   context: `fillStyle`/`strokeStyle` (colors or linear gradients, initial
//!   `#000000`), `lineWidth` (initial 1), `fillRect`/`clearRect`, polylines
//!   (`beginPath`/`moveTo`/`lineTo`/`closePath`/`rect` plus `fill`/`stroke`;
//!   even-odd fill, no curves), a 2×3 affine CTM
//!   (`translate`/`scale`/`setTransform`/`resetTransform`),
//!   `createLinearGradient` + `addColorStop`, `save()`/`restore()` of the
//!   drawing state, `getImageData`/`putImageData`, and
//!   `canvas.toDataURL()`. Painting calls are recorded as [`CanvasOp`]s
//!   with the style, line width and CTM captured at paint time, and replayed
//!   to a straight-RGBA buffer via [`Runtime::canvas_rgba_for_test`] — see
//!   also [`Runtime::canvas_ops_for_test`]. `gudea-browser` feeds the
//!   resulting bitmaps into rendered pages.
//! - High-value platform globals: `URL` (absolute URLs; `href`, `protocol`,
//!   `host`, `hostname`, `port`, `pathname`, `search`, `hash`, `username`,
//!   `password` getters and setters, plus a live `searchParams` view),
//!   `URLSearchParams` (`get`/`getAll`/`set`/`append`/`delete`/`has`/
//!   `forEach`, and `keys`/`values`/`entries` returning real arrays), UTF-8
//!   `TextEncoder` / `TextDecoder` (with `fatal` and `ignoreBOM`), a `Blob`
//!   data model and `structuredClone` (deep copy with cycle support). See
//!   [`platform`] in the source for the exact divergences.
//! - **Deterministic Web Workers data model** ([`workers`]): a `Worker`
//!   constructor injected into a [`Runtime`] by a [`WorkerScheduler`],
//!   `postMessage` structured-cloning across the boundary, FIFO pumping via
//!   [`WorkerScheduler::pump_worker`], worker-side `postMessage`/`self`/
//!   `onmessage`/`close`/separate `console`, owner-side `terminate()` and a
//!   `terminated` data flag, registered script specifiers, and bounded queues
//!   and script steps.
//! - **Deterministic `MessageChannel` / `MessagePort` messaging** ([`messaging`]):
//!   two linked ports per channel with `postMessage(value, transfer?)`,
//!   `onmessage`, `start()` and `close()`; messages queue until `start()` or an
//!   `onmessage` handler is set and drain only when the embedder pumps
//!   ([`WorkerScheduler::pump_messages`], also called by `pump_worker`).
//!   Transferables are named handles such as `"port:0"` in a `TransferList`,
//!   applied by the same structured-clone Value model with a host-object
//!   registry. A transferred port is detached on the sending side and rebuilt
//!   as a fresh live wrapper in `event.data` / `event.ports`. The same
//!   mechanism is used by `Worker.postMessage(value, transfer)` in both
//!   directions.
//!
//! ## Non-goals (honest limitations)
//!
//! - No Promise/async `fetch`, no response-header API, no `XMLHttpRequest`, no
//!   `fetchJson` (no first-party JSON parser), no cookies visible to scripts,
//!   no `IndexedDB`, no CSS cascade or layout. The only HTML parser invocation
//!   is the `innerHTML` setter's wrapper-document subset (below).
//! - `innerHTML` uses a **documented subset**: the source is wrapped in
//!   `<div data-gudea-fragment="1">…</div>` and parsed with
//!   `gudea_html::parse`; the wrapper's children are then deep-adopted into
//!   the host document. There is no HTML fragment parsing algorithm, no
//!   context-aware `<table>`/`<tr>` foster parenting, no `<template>` content
//!   handling and no inert-document script flag. Content containing an
//!   unescaped `</div>` closes the wrapper early.
//! - No full DOM binding coverage: `style` is the documented
//!   CSSStyleDeclaration subset above, and there is still no
//!   `createTextNode`, `attributes`, `children` as a live collection, or
//!   mutation observers. The query
//!   results are NodeList-*like* snapshots, not live `HTMLCollection`s;
//!   `Array.isArray` is false and there is no `Symbol.iterator`, although
//!   `for (var i = 0; i < list.length; i++)` and `list.forEach` work.
//!   Listener `capture`/`once` options are not exposed to JavaScript
//!   (`removeEventListener` matches on node, type and callback identity only).
//! - `window` mirrors the host globals installed at construction; top-level
//!   `var`/`function` declarations from a script are not retroactively added
//!   to it (the engine's globals live in an environment, not an object).
//! - **Event replay semantics (precise).** `gudea-dom` selects listeners and
//!   finishes the arena dispatch before JS callbacks are replayed. Each
//!   listener therefore receives its *own* event snapshot with correct
//!   `type`, `target`, `currentTarget`, `bubbles` and `phase` (`e === original`
//!   is false); `cancelable`, `defaultPrevented`, `detail` and
//!   `preventDefault()` are backed by one shared state. **What works:**
//!   `preventDefault()` from a listener (or on the original object) makes
//!   `dispatchEvent` return `false` and makes `defaultPrevented` observable
//!   on both the snapshot and the original; `CustomEvent.detail` reaches
//!   every listener. **What does not:** a JS `stopPropagation()` /
//!   `stopImmediatePropagation()` is a no-op for propagation (all listeners
//!   already selected still run), `preventDefault()` does not cancel any
//!   engine-side default action, and there is no `eventPhase` numeric enum or
//!   `timeStamp`. `defaultPrevented` persists across dispatches of the same
//!   event object, matching the DOM.
//! - Reference cycles between host objects and listener closures are not
//!   collected (the engine's GC milestone is Planned).
//! - **Web Workers:** no OS threads, no real concurrency, no event loop, no
//!   wall-clock or automatic scheduling — workers only run when the embedder
//!   calls `pump_worker`. There are no module workers (`type: "module"`), no
//!   `importScripts` and no `ErrorEvent`. Transfers move ownership of this
//!   crate's own `MessagePort` host objects only: there are no transferable
//!   `ArrayBuffer`s or typed arrays, no `SharedArrayBuffer`/shared memory and
//!   no cross-realm serialization. Transferred port wrappers leak (there is no
//!   `MessagePort` GC). The worker script is re-evaluated in a
//!   fresh Runtime on each pump, so top-level JS state does not persist; the
//!   "script step" bound is a *static* AST-statement count (plus one step per
//!   message) and cannot preempt a tight loop inside a single handler because
//!   the interpreter exposes no mid-execution interruption API. Worker code
//!   runs in a fresh webapi `Runtime`, so the ordinary host globals exist there
//!   too; only the worker globals listed in [`workers`] are worker-specific.
//! - **Platform APIs:** no relative-URL base resolution, no WHATWG path/IDNA
//!   normalization, no `Uint8Array`/typed arrays (`encode()` returns a plain
//!   Array), no streams, no `File`/`FileReader`, no Promises/async. In
//!   particular `Blob.text()` is **synchronous** and returns the string
//!   directly instead of a Promise — an intentional divergence because this
//!   engine has no Promise or task engine. `structuredClone` copies engine
//!   value data (objects/arrays/primitives) and throws on functions,
//!   accessors, RegExp and host wrapper objects.
//! - **Canvas 2D:** recording + host-side raster replay + page blit (the
//!   browser pipeline paints canvas bitmaps created by scripts). Paths are
//!   polylines only (no `bezierCurveTo`/`quadraticCurveTo`/`arc`), there is
//!   one even-odd fill rule, no text, patterns, images, `clip`,
//!   `globalAlpha`/compositing modes, shadow/filter, radial gradients or
//!   `OffscreenCanvas`, and **no antialiasing**: strokes are a documented
//!   deterministic DDA whose `lineWidth` is applied in device space rather
//!   than scaled by the CTM. `toBlob` is deliberately absent (it would need
//!   async tasks, so calling it throws rather than faking a synchronous
//!   result); `hsl()`/`hsla()`/`var()` styles replay as transparent.
//!   `toDataURL` encodes PNG only (other types fall back to PNG, per spec)
//!   via a first-party stored-format encoder; `getImageData` returns a plain
//!   Array and `putImageData` accepts that same plain-object shape (no typed
//!   arrays). `width`/`height` and `getContext` exist on every element
//!   (guarded: non-canvas reads return the defaults / `null`, writes are
//!   ignored) instead of only on `HTMLCanvasElement`. Recorded ops
//!   accumulate for the host's lifetime (no consumer drains them).
//! - **Animation / abort:** there is no vsync, compositor or frame clock —
//!   `requestAnimationFrame` callbacks run only when the embedder pumps, in
//!   registration order, with the injected pump time as the timestamp.
//!   There is no `performance` timeline (entries, marks, measures, observers),
//!   no monotonic clamp (pumping backwards moves `performance.now()`
//!   backwards, exactly like timer due-time comparisons), and no
//!   `AbortSignal.timeout()` (it would need a wall clock). Listener
//!   `capture`/`once` options on signals are ignored, `AbortSignal` cannot
//!   be constructed directly, and `new AbortController()` is recognised by
//!   the prototype of the fresh `this` a `new` call creates (the native
//!   signature receives no `new.target`); subclassing `AbortController` is
//!   therefore not recognised.

#![forbid(unsafe_code)]

pub mod messaging;
mod platform;
mod runtime;
pub mod workers;

pub use runtime::{
    CanvasColorStop, CanvasLinearGradient, CanvasOp, CanvasPaintStyle, CanvasSubpath,
    CanvasTransform, Runtime, StorageHandle, WebApiError, DEFAULT_DOCUMENT_URL,
    DEFAULT_STORAGE_QUOTA,
};
pub use workers::{
    PumpResult, WorkerError, WorkerLimits, WorkerScheduler, DEFAULT_MAX_QUEUE, DEFAULT_MAX_STEPS,
};
