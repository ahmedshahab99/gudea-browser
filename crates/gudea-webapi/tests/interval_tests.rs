//! Deterministic `setInterval` / `clearInterval` tests. Nothing here uses a
//! wall clock: every firing is driven by an explicit `pump_timers` call.

use gudea_javascript::{JsErrorKind, Value};
use gudea_webapi::Runtime;

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

#[test]
fn set_interval_returns_a_numeric_handle_and_keeps_it_pending() {
    let mut rt = Runtime::new();
    let id = eval(&mut rt, "setInterval(function(){}, 10)");
    assert!(matches!(id, Value::Number(_)));
    assert_eq!(rt.pending_timers(), 1);
}

#[test]
fn interval_does_not_fire_before_its_due_time() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setInterval(function(){ console.log('tick') }, 10)",
    );
    assert_eq!(rt.pump_timers(9), 0);
    assert!(rt.console().is_empty());
    assert_eq!(rt.pending_timers(), 1);
}

#[test]
fn interval_fires_on_every_due_pump() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setInterval(function(){ console.log('tick') }, 10)",
    );
    assert_eq!(rt.pump_timers(10), 1);
    assert_eq!(rt.pump_timers(20), 1);
    assert_eq!(rt.pump_timers(30), 1);
    assert_eq!(
        rt.console(),
        vec!["tick".to_string(), "tick".to_string(), "tick".to_string()]
    );
    // The interval stays pending after each firing.
    assert_eq!(rt.pending_timers(), 1);
}

#[test]
fn a_single_far_future_pump_fires_an_interval_only_once() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setInterval(function(){ console.log('tick') }, 10)",
    );
    // No catch-up storm: one firing, then re-armed relative to its own due.
    assert_eq!(rt.pump_timers(1000), 1);
    assert_eq!(rt.console(), vec!["tick".to_string()]);
    assert_eq!(rt.pending_timers(), 1);
}

#[test]
fn clear_interval_cancels_all_future_firings() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var id = setInterval(function(){ console.log('tick') }, 10); clearInterval(id)",
    );
    assert_eq!(rt.pending_timers(), 0);
    assert_eq!(rt.pump_timers(1000), 0);
    assert!(rt.console().is_empty());
}

#[test]
fn interval_can_clear_itself_from_its_callback() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var id = setInterval(function(){ console.log('once'); clearInterval(id) }, 10)",
    );
    assert_eq!(rt.pump_timers(10), 1);
    assert_eq!(rt.pump_timers(20), 0);
    assert_eq!(rt.pump_timers(1000), 0);
    assert_eq!(rt.console(), vec!["once".to_string()]);
    assert_eq!(rt.pending_timers(), 0);
}

#[test]
fn clearing_one_interval_does_not_affect_another() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var a = setInterval(function(){ console.log('a') }, 10); \
         setInterval(function(){ console.log('b') }, 10); clearInterval(a)",
    );
    assert_eq!(rt.pump_timers(10), 1);
    assert_eq!(rt.console(), vec!["b".to_string()]);
    assert_eq!(rt.pending_timers(), 1);
}

#[test]
fn intervals_and_timeouts_are_ordered_by_due_then_insertion() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setInterval(function(){ console.log('interval') }, 10); \
         setTimeout(function(){ console.log('timeout') }, 10)",
    );
    assert_eq!(rt.pump_timers(10), 2);
    assert_eq!(
        rt.console(),
        vec!["interval".to_string(), "timeout".to_string()]
    );
}

#[test]
fn rearmed_interval_is_ordered_against_newly_scheduled_timeouts() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setInterval(function(){ console.log('interval') }, 10); \
         setTimeout(function(){
             console.log('timeout');
             setTimeout(function(){ console.log('later-timeout') }, 10)
         }, 10)",
    );
    // Due 10: interval (seq 0) then timeout (seq 1).
    assert_eq!(rt.pump_timers(10), 2);
    // Due 20: the re-armed interval was sequenced before `later-timeout`.
    assert_eq!(rt.pump_timers(20), 2);
    assert_eq!(
        rt.console(),
        vec![
            "interval".to_string(),
            "timeout".to_string(),
            "interval".to_string(),
            "later-timeout".to_string(),
        ]
    );
}

#[test]
fn interval_arguments_are_forwarded_on_every_firing() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setInterval(function(a, b){ console.log(a + b) }, 5, 'x', 'y')",
    );
    assert_eq!(rt.pump_timers(5), 1);
    assert_eq!(rt.pump_timers(10), 1);
    assert_eq!(rt.console(), vec!["xy".to_string(), "xy".to_string()]);
}

#[test]
fn timeout_can_cancel_a_later_interval_in_the_same_pump() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var id = setInterval(function(){ console.log('interval') }, 10); \
         setTimeout(function(){ console.log('canceller'); clearInterval(id) }, 5)",
    );
    // Due 5: canceller. Due 10: interval is still snapshotted but its id was
    // cancelled, so it must not run.
    assert_eq!(rt.pump_timers(10), 1);
    assert_eq!(rt.console(), vec!["canceller".to_string()]);
    assert_eq!(rt.pending_timers(), 0);
}

#[test]
fn clear_timeout_and_clear_interval_share_one_id_space() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var id = setTimeout(function(){ console.log('timeout') }, 10); clearInterval(id)",
    );
    assert_eq!(rt.pending_timers(), 0);
    assert_eq!(rt.pump_timers(10), 0);
    assert!(rt.console().is_empty());
}

#[test]
fn set_interval_requires_a_callable_callback() {
    let mut rt = Runtime::new();
    let err = rt.eval("setInterval(42, 10)").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    let err = rt.eval("setInterval()").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert_eq!(rt.pending_timers(), 0);
}

#[test]
fn negative_and_nan_periods_are_clamped_to_zero() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setInterval(function(){ console.log('n') }, -5); \
         setInterval(function(){ console.log('z') }, NaN)",
    );
    assert_eq!(rt.pump_timers(0), 2);
    assert_eq!(rt.console(), vec!["n".to_string(), "z".to_string()]);
    assert_eq!(rt.pending_timers(), 2);
}

#[test]
fn interval_callback_can_mutate_the_dom() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setInterval(function(){ document.title = 'tick' }, 5)",
    );
    assert_eq!(rt.pump_timers(5), 1);
    assert_eq!(rt.pump_timers(10), 1);
    assert_eq!(debug(&mut rt, "document.title"), "\"tick\"");
}
