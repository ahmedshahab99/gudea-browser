//! Public host-binding surface: real host globals driven by native Rust
//! closures. Every assertion runs actual source through the interpreter.

use gudea_javascript::interp::Interp;
use gudea_javascript::value::{JsObject, NativeFn, ObjectKind, Property, Value};
use gudea_javascript::{
    eval_program, eval_with_host, parse_script, JsError, JsErrorKind, SyntaxErrorKind,
};
use std::cell::RefCell;
use std::rc::Rc;

fn host_fn(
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

fn data(obj: &Value, key: &str, value: Value) {
    if let Value::Object(o) = obj {
        let mut guard = o.borrow_mut();
        if !guard.props.contains_key(key) {
            guard.prop_order.push(key.to_string());
        }
        guard.props.insert(key.to_string(), Property::Data(value));
    }
}

fn num(v: Value) -> f64 {
    match v {
        Value::Number(n) => n,
        other => panic!("expected number, got {}", other.to_debug_string()),
    }
}

#[test]
fn install_host_exposes_primitive_to_script() {
    let mut interp = Interp::new("");
    interp.install_host("answer", Value::Number(42.0));
    let program = parse_script("answer + 1").unwrap();
    assert_eq!(num(interp.run_program(&program).unwrap()), 43.0);
}

#[test]
fn new_with_hosts_installs_multiple_bindings() {
    let hosts: Vec<(String, Value)> = vec![
        ("a".to_string(), Value::Number(2.0)),
        ("b".to_string(), Value::Number(3.0)),
    ];
    let mut interp = Interp::new_with_hosts("", hosts);
    let program = parse_script("a * b + 1").unwrap();
    assert_eq!(num(interp.run_program(&program).unwrap()), 7.0);
}

#[test]
fn eval_with_host_calls_native_function() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let sink = calls.clone();
    let log = host_fn("hostLog", move |_, args| {
        let text = args
            .first()
            .map(|v| v.to_js_string().unwrap_or_default())
            .unwrap_or_default();
        sink.borrow_mut().push(text);
        Ok(Value::Undefined)
    });
    let hosts = vec![("hostLog".to_string(), log)];
    let result = eval_with_host("hostLog('hello'); hostLog(7); 1 + 1", hosts).unwrap();
    assert_eq!(num(result), 2.0);
    assert_eq!(*calls.borrow(), vec!["hello".to_string(), "7".to_string()]);
}

#[test]
fn native_function_receives_this_from_method_call() {
    let seen = Rc::new(RefCell::new(String::new()));
    let sink = seen.clone();
    let f = host_fn("who", move |this, _| {
        let tag = match this {
            Some(Value::Object(o)) => o
                .borrow()
                .props
                .get("tag")
                .and_then(|p| match p {
                    Property::Data(v) => Some(v.to_debug_string()),
                    _ => None,
                })
                .unwrap_or_default(),
            _ => "none".to_string(),
        };
        *sink.borrow_mut() = tag;
        Ok(Value::Bool(true))
    });
    let obj = JsObject::ordinary(None);
    data(&Value::Object(obj.clone()), "tag", Value::str("widget"));
    data(&Value::Object(obj.clone()), "who", f);
    let hosts = vec![("obj".to_string(), Value::Object(obj))];
    assert!(eval_with_host("obj.who()", hosts).unwrap().to_boolean());
    assert_eq!(*seen.borrow(), "\"widget\"");
}

#[test]
fn host_object_with_accessor_is_usable_from_script() {
    let cell = Rc::new(RefCell::new(10.0));
    let getter = {
        let cell = cell.clone();
        host_fn("get", move |_, _| Ok(Value::Number(*cell.borrow())))
    };
    let setter = {
        let cell = cell.clone();
        host_fn("set", move |_, args| {
            *cell.borrow_mut() = args
                .first()
                .map(|v| v.to_number().unwrap_or(0.0))
                .unwrap_or(0.0);
            Ok(Value::Undefined)
        })
    };
    let obj = JsObject::ordinary(None);
    {
        let mut guard = obj.borrow_mut();
        guard.prop_order.push("counter".to_string());
        guard.props.insert(
            "counter".to_string(),
            Property::Accessor {
                getter: Some(getter),
                setter: Some(setter),
            },
        );
    }
    let hosts = vec![("host".to_string(), Value::Object(obj))];
    let result = eval_with_host("host.counter = host.counter + 5; host.counter", hosts).unwrap();
    assert_eq!(num(result), 15.0);
    assert_eq!(*cell.borrow(), 15.0);
}

#[test]
fn host_error_surfaces_as_runtime_error() {
    let boom = host_fn("boom", |_, _| {
        Err(gudea_javascript::JsError::type_error(
            "host rejected the call",
            gudea_javascript::Span::default(),
        ))
    });
    let hosts = vec![("boom".to_string(), boom)];
    let err = eval_with_host("boom()", hosts).expect_err("host error must propagate");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("host rejected"));
}

#[test]
fn hosts_do_not_break_existing_builtins() {
    let hosts = vec![("x".to_string(), Value::Number(4.0))];
    let src = "x + [1,2,3].map(v => v * 2).reduce((a,b) => a+b, 0) + Math.max(1, 9)";
    assert_eq!(num(eval_with_host(src, hosts).unwrap()), 25.0);
    // Plain eval still works unchanged.
    assert_eq!(num(eval_program("[1,2,3].join('-').length").unwrap()), 5.0);
}

#[test]
fn install_host_is_visible_to_functions_defined_later() {
    let mut interp = Interp::new("");
    let program = parse_script("function readHost() { return hostValue; } readHost()").unwrap();
    interp.install_host("hostValue", Value::str("late"));
    let result = interp.run_program(&program).unwrap();
    assert_eq!(result.to_debug_string(), "\"late\"");
}

#[test]
fn install_host_overwrites_previous_binding() {
    let mut interp = Interp::new("");
    interp.install_host("v", Value::Number(1.0));
    interp.install_host("v", Value::Number(9.0));
    let program = parse_script("v").unwrap();
    assert_eq!(num(interp.run_program(&program).unwrap()), 9.0);
}

#[test]
fn eval_with_host_reports_syntax_errors_normally() {
    let hosts = vec![("x".to_string(), Value::Number(1.0))];
    let err = eval_with_host("let = ;", hosts).expect_err("parse must fail");
    assert!(matches!(err.kind, JsErrorKind::SyntaxError));
    // Sanity check that the core parser still classifies this as a parse error.
    let se = parse_script("let = ;").expect_err("parse must fail");
    assert_eq!(se.kind, SyntaxErrorKind::UnexpectedToken);
}

#[test]
fn host_globals_are_available_inside_user_functions() {
    let add = host_fn("nativeAdd", |_, args| {
        let a = args
            .first()
            .map(|v| v.to_number().unwrap_or(0.0))
            .unwrap_or(0.0);
        let b = args
            .get(1)
            .map(|v| v.to_number().unwrap_or(0.0))
            .unwrap_or(0.0);
        Ok(Value::Number(a + b))
    });
    let hosts = vec![("nativeAdd".to_string(), add)];
    let src = "function twice(x) { return nativeAdd(x, x); } twice(6) + nativeAdd(1, 2)";
    assert_eq!(num(eval_with_host(src, hosts).unwrap()), 15.0);
}
