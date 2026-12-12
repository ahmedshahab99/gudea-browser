//! Deterministic `performance.now()`, `requestAnimationFrame` /
//! `cancelAnimationFrame`, and `AbortController` / `AbortSignal` tests.
//! Nothing here uses a wall clock: every time value comes from an explicit
//! `pump_timers` / `pump_animation_frame` call (the injected host clock).

use gudea_javascript::{JsErrorKind, Value};
use gudea_webapi::Runtime;

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src)
        .unwrap_or_else(|e| panic!("eval failed for {src:?}: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

fn type_err(rt: &mut Runtime, src: &str) -> gudea_javascript::JsError {
    rt.eval(src)
        .expect_err("expected a TypeError from the host binding")
}

// ---------------------------------------------------------------------------
// performance.now() / timeOrigin
// ---------------------------------------------------------------------------

#[test]
fn performance_is_a_global_and_mirrored_on_window() {
    let mut rt = Runtime::new();
    assert_eq!(debug(&mut rt, "typeof performance"), "\"object\"");
    assert_eq!(debug(&mut rt, "typeof performance.now"), "\"function\"");
    assert_eq!(debug(&mut rt, "window.performance === performance"), "true");
}

#[test]
fn performance_now_starts_at_the_injected_origin() {
    let mut rt = Runtime::new();
    assert_eq!(debug(&mut rt, "performance.now() === 0"), "true");
    assert_eq!(debug(&mut rt, "performance.timeOrigin === 0"), "true");
    assert_eq!(
        debug(&mut rt, "typeof performance.timeOrigin"),
        "\"number\""
    );
}

#[test]
fn performance_now_advances_only_when_the_injected_clock_is_pumped() {
    let mut rt = Runtime::new();
    eval(&mut rt, "var before = performance.now()");
    // Evaluating scripts (and doing other work) does not move the clock.
    eval(&mut rt, "console.log('noise')");
    assert_eq!(debug(&mut rt, "performance.now() === before"), "true");
    assert_eq!(rt.pump_timers(42.5), 0);
    assert_eq!(debug(&mut rt, "performance.now() === 42.5"), "true");
    assert_eq!(
        debug(&mut rt, "performance.now() - before === 42.5"),
        "true"
    );
    // A dedicated animation pump moves the same injected clock.
    assert_eq!(rt.pump_animation_frame(100), 0);
    assert_eq!(debug(&mut rt, "performance.now() === 100"), "true");
}

#[test]
fn timer_callbacks_observe_the_injected_now() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setTimeout(function(){ console.log('at=' + performance.now()) }, 50)",
    );
    assert_eq!(rt.pump_timers(50), 1);
    assert_eq!(rt.console(), vec!["at=50".to_string()]);
}

// ---------------------------------------------------------------------------
// requestAnimationFrame / cancelAnimationFrame
// ---------------------------------------------------------------------------

#[test]
fn request_animation_frame_returns_a_numeric_handle() {
    let mut rt = Runtime::new();
    let id = eval(&mut rt, "requestAnimationFrame(function(){})");
    assert!(matches!(id, Value::Number(_)), "got {id:?}");
    assert_eq!(rt.pending_animation_frames(), 1);
    // Not a timer: it does not surface in the timer count.
    assert_eq!(rt.pending_timers(), 0);
}

#[test]
fn animation_callback_does_not_fire_before_a_pump() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "requestAnimationFrame(function(ts){ console.log('frame ts=' + ts) })",
    );
    assert!(rt.console().is_empty());
    assert_eq!(rt.pump_animation_frame(16), 1);
    assert_eq!(rt.console(), vec!["frame ts=16".to_string()]);
    assert_eq!(rt.pending_animation_frames(), 0);
    // A fired callback never fires again.
    assert_eq!(rt.pump_animation_frame(32), 0);
    assert_eq!(rt.console(), vec!["frame ts=16".to_string()]);
}

#[test]
fn animation_timestamp_is_the_injected_pump_time() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "requestAnimationFrame(function(ts){ \
             console.log(ts === performance.now()); \
             console.log('ts=' + ts) \
         })",
    );
    assert_eq!(rt.pump_animation_frame(24.5), 1);
    assert_eq!(
        rt.console(),
        vec!["true".to_string(), "ts=24.5".to_string()]
    );
}

#[test]
fn multiple_animation_callbacks_fire_in_registration_order_in_one_frame() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "requestAnimationFrame(function(){ console.log('a') }); \
         requestAnimationFrame(function(){ console.log('b') }); \
         requestAnimationFrame(function(){ console.log('c') })",
    );
    assert_eq!(rt.pending_animation_frames(), 3);
    assert_eq!(rt.pump_animation_frame(16), 3);
    assert_eq!(
        rt.console(),
        vec!["a".to_string(), "b".to_string(), "c".to_string()]
    );
}

#[test]
fn pump_timers_also_fires_the_animation_batch() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "requestAnimationFrame(function(ts){ console.log('frame ' + ts) })",
    );
    // No timers pending; the return counts the animation callback.
    assert_eq!(rt.pump_timers(16), 1);
    assert_eq!(rt.console(), vec!["frame 16".to_string()]);
    assert_eq!(rt.pending_animation_frames(), 0);
}

#[test]
fn animation_registered_during_an_animation_callback_waits_for_the_next_pump() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "requestAnimationFrame(function(){ \
             console.log('outer'); \
             requestAnimationFrame(function(){ console.log('inner') }) \
         })",
    );
    assert_eq!(rt.pump_animation_frame(16), 1);
    assert_eq!(rt.console(), vec!["outer".to_string()]);
    assert_eq!(rt.pending_animation_frames(), 1);
    assert_eq!(rt.pump_animation_frame(32), 1);
    assert_eq!(rt.console(), vec!["outer".to_string(), "inner".to_string()]);
}

#[test]
fn cancel_animation_frame_before_the_pump_prevents_the_callback() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var id = requestAnimationFrame(function(){ console.log('no') }); \
         cancelAnimationFrame(id)",
    );
    assert_eq!(rt.pending_animation_frames(), 0);
    assert_eq!(rt.pump_animation_frame(16), 0);
    assert_eq!(rt.pump_timers(16), 0);
    assert!(rt.console().is_empty());
}

#[test]
fn cancel_animation_frame_unknown_or_missing_id_is_a_no_op() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "cancelAnimationFrame(9999); cancelAnimationFrame(); \
                  cancelAnimationFrame('nope' === 'nope' ? 12345 : 0)",
    );
    assert_eq!(rt.pending_animation_frames(), 0);
    assert_eq!(rt.pump_animation_frame(16), 0);
}

#[test]
fn cancel_from_an_earlier_callback_suppresses_a_later_one_in_the_same_frame() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var second = 0; \
         requestAnimationFrame(function(){ \
             console.log('first'); cancelAnimationFrame(second) \
         }); \
         second = requestAnimationFrame(function(){ console.log('second') })",
    );
    assert_eq!(rt.pump_animation_frame(16), 1);
    assert_eq!(rt.console(), vec!["first".to_string()]);
    assert_eq!(rt.pending_animation_frames(), 0);
}

#[test]
fn animation_callback_this_is_the_window() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "requestAnimationFrame(function(){ console.log(this === window) })",
    );
    assert_eq!(rt.pump_animation_frame(16), 1);
    assert_eq!(rt.console(), vec!["true".to_string()]);
}

#[test]
fn request_animation_frame_requires_a_callable_callback() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "requestAnimationFrame(42)");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    let err = type_err(&mut rt, "requestAnimationFrame()");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert_eq!(rt.pending_animation_frames(), 0);
}

#[test]
fn animation_globals_are_mirrored_on_window() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "window.requestAnimationFrame === requestAnimationFrame"
        ),
        "true"
    );
    assert_eq!(
        debug(
            &mut rt,
            "window.cancelAnimationFrame === cancelAnimationFrame"
        ),
        "true"
    );
}

// ---------------------------------------------------------------------------
// AbortController / AbortSignal
// ---------------------------------------------------------------------------

#[test]
fn abort_globals_are_installed_and_mirrored_on_window() {
    let mut rt = Runtime::new();
    assert_eq!(debug(&mut rt, "typeof AbortController"), "\"function\"");
    assert_eq!(debug(&mut rt, "typeof AbortSignal"), "\"function\"");
    assert_eq!(
        debug(&mut rt, "window.AbortController === AbortController"),
        "true"
    );
    assert_eq!(debug(&mut rt, "window.AbortSignal === AbortSignal"), "true");
}

#[test]
fn signal_starts_unaborted_and_is_stable() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var c = new AbortController(); \
             [c.signal.aborted, c.signal === c.signal].join('|')"
        ),
        "\"false|true\""
    );
}

#[test]
fn abort_sets_aborted_and_fires_listeners_synchronously_once() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); var s = c.signal; \
         s.addEventListener('abort', function(e){ \
             console.log('listener type=' + e.type); \
             console.log('listener target-is-signal=' + (e.target === s)); \
             console.log('listener aborted=' + s.aborted) \
         }); \
         console.log('before=' + s.aborted); \
         c.abort(); \
         console.log('after=' + s.aborted)",
    );
    // Synchronous dispatch: the listener ran between `before=` and `after=`
    // in the same script turn, with no pump of any kind in between.
    assert_eq!(
        rt.console(),
        vec![
            "before=false".to_string(),
            "listener type=abort".to_string(),
            "listener target-is-signal=true".to_string(),
            "listener aborted=true".to_string(),
            "after=true".to_string(),
        ]
    );
}

#[test]
fn abort_is_idempotent_and_keeps_the_first_reason() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); var hits = 0; \
         c.signal.addEventListener('abort', function(){ hits += 1 }); \
         c.abort('first'); c.abort('second'); c.abort(); \
         console.log('hits=' + hits); \
         console.log('reason=' + c.signal.reason); \
         console.log('aborted=' + c.signal.aborted)",
    );
    assert_eq!(
        rt.console(),
        vec![
            "hits=1".to_string(),
            "reason=first".to_string(),
            "aborted=true".to_string(),
        ]
    );
}

#[test]
fn abort_with_a_custom_reason_exposes_it_verbatim() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); var why = { code: 7 }; c.abort(why)",
    );
    assert_eq!(debug(&mut rt, "c.signal.reason === why"), "true");
    assert_eq!(debug(&mut rt, "c.signal.reason.code"), "7");
}

#[test]
fn abort_without_a_reason_exposes_an_abort_error_reason() {
    let mut rt = Runtime::new();
    eval(&mut rt, "var c = new AbortController(); c.abort()");
    assert_eq!(debug(&mut rt, "c.signal.reason.name"), "\"AbortError\"");
    assert_eq!(
        debug(&mut rt, "typeof c.signal.reason.message"),
        "\"string\""
    );
}

#[test]
fn reason_before_abort_throws_a_type_error() {
    let mut rt = Runtime::new();
    eval(&mut rt, "var c = new AbortController()");
    let err = type_err(&mut rt, "c.signal.reason");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn throw_if_aborted_is_a_no_op_before_abort() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var c = new AbortController(); \
             c.signal.throwIfAborted(); c.signal.throwIfAborted() === undefined"
        ),
        "true"
    );
}

#[test]
fn throw_if_aborted_throws_the_custom_reason_after_abort() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); var why = { code: 9 }; c.abort(why); \
         try { c.signal.throwIfAborted(); console.log('not-thrown') } \
         catch (e) { \
             console.log('same=' + (e === why)); \
             console.log('code=' + e.code) \
         }",
    );
    assert_eq!(
        rt.console(),
        vec!["same=true".to_string(), "code=9".to_string()]
    );
}

#[test]
fn throw_if_aborted_throws_the_default_abort_error_after_abort() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); c.abort(); \
         try { c.signal.throwIfAborted(); console.log('not-thrown') } \
         catch (e) { console.log('name=' + e.name) }",
    );
    assert_eq!(rt.console(), vec!["name=AbortError".to_string()]);
}

#[test]
fn remove_event_listener_prevents_the_callback() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); \
         var gone = function(){ console.log('gone') }; \
         var kept = function(){ console.log('kept') }; \
         c.signal.addEventListener('abort', gone); \
         c.signal.addEventListener('abort', kept); \
         c.signal.removeEventListener('abort', gone); \
         c.abort()",
    );
    assert_eq!(rt.console(), vec!["kept".to_string()]);
}

#[test]
fn registering_the_same_listener_twice_fires_it_once() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); \
         var cb = function(){ console.log('hit') }; \
         c.signal.addEventListener('abort', cb); \
         c.signal.addEventListener('abort', cb); \
         c.abort()",
    );
    assert_eq!(rt.console(), vec!["hit".to_string()]);
}

#[test]
fn non_abort_listeners_are_not_fired_and_late_listeners_never_fire() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); \
         c.signal.addEventListener('click', function(){ console.log('click') }); \
         c.abort(); \
         c.signal.addEventListener('abort', function(){ console.log('late') }); \
         console.log('done')",
    );
    assert_eq!(rt.console(), vec!["done".to_string()]);
}

#[test]
fn onabort_handler_fires_after_registered_listeners() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); \
         c.signal.onabort = function(){ console.log('onabort') }; \
         c.signal.addEventListener('abort', function(){ console.log('listener') }); \
         console.log('before=' + (c.signal.onabort !== null)); \
         c.abort(); \
         c.signal.onabort = null; \
         console.log('after=' + c.signal.onabort)",
    );
    assert_eq!(
        rt.console(),
        vec![
            "before=true".to_string(),
            "listener".to_string(),
            "onabort".to_string(),
            "after=null".to_string(),
        ]
    );
}

#[test]
fn a_throwing_abort_listener_does_not_stop_the_remaining_listeners() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var c = new AbortController(); \
         c.signal.addEventListener('abort', function(){ throw 'boom' }); \
         c.signal.addEventListener('abort', function(){ console.log('second') }); \
         c.abort(); \
         console.log('after-abort')",
    );
    assert_eq!(
        rt.console(),
        vec!["second".to_string(), "after-abort".to_string()]
    );
}

#[test]
fn controllers_are_independent() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var a = new AbortController(); var b = new AbortController(); \
         a.abort(); \
         console.log([a.signal.aborted, b.signal.aborted].join('|'))",
    );
    assert_eq!(rt.console(), vec!["true|false".to_string()]);
}

#[test]
fn abort_controller_requires_new() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "AbortController()");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    let err = type_err(&mut rt, "window.AbortController()");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn abort_signal_cannot_be_constructed_directly() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new AbortSignal()");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("Illegal constructor"), "{err}");
}

#[test]
fn abort_listener_registration_requires_a_callable_callback() {
    let mut rt = Runtime::new();
    eval(&mut rt, "var s = new AbortController().signal");
    let err = type_err(&mut rt, "s.addEventListener('abort', 42)");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    let err = type_err(&mut rt, "s.addEventListener('abort')");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn signal_methods_reject_a_wrong_this() {
    let mut rt = Runtime::new();
    eval(&mut rt, "var s = new AbortController().signal");
    let err = type_err(&mut rt, "s.throwIfAborted.call({})");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}
