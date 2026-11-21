//! `element.remove()`, `element.children` and `element.parentElement`.

use gudea_javascript::Value;
use gudea_webapi::Runtime;

fn fixture() -> Runtime {
    let rt = Runtime::new();
    {
        let mut doc = rt.document_mut();
        let root = doc.root();
        let html = doc.create_element("html");
        doc.append_child(root, html).unwrap();
        let body = doc.create_element("body");
        doc.append_child(html, body).unwrap();
        let main = doc.create_element("div");
        doc.set_attribute(main, "id", "main").unwrap();
        doc.append_child(body, main).unwrap();
        doc.append_text(main, "text").unwrap();
        let note = doc.create_element("p");
        doc.set_attribute(note, "id", "note").unwrap();
        doc.append_child(main, note).unwrap();
        let span = doc.create_element("span");
        doc.set_attribute(span, "id", "s").unwrap();
        doc.append_child(main, span).unwrap();
        let em = doc.create_element("em");
        doc.append_child(main, em).unwrap();
    }
    rt
}

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

#[test]
fn remove_detaches_the_element_from_its_parent() {
    let mut rt = fixture();
    eval(&mut rt, "document.getElementById('note').remove()");
    assert_eq!(debug(&mut rt, "document.getElementById('note')"), "null");
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').children.length"),
        "2"
    );
}

#[test]
fn remove_is_a_no_op_for_a_detached_element() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var d = document.createElement('div'); d.remove(); d.id = 'survivor'; \
         document.body.appendChild(d)",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('survivor').tagName"),
        "\"DIV\""
    );
}

#[test]
fn removed_element_keeps_its_identity_and_can_be_readded() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var n = document.getElementById('note'); n.remove(); \
         console.log('pd=' + n.parentElement); document.body.appendChild(n)",
    );
    assert_eq!(rt.console(), vec!["pd=null".to_string()]);
    assert_eq!(
        debug(&mut rt, "document.getElementById('note') === n"),
        "true"
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('note').parentElement.tagName"
        ),
        "\"BODY\""
    );
}

#[test]
fn children_returns_only_element_children_in_order() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').children.length"),
        "3"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').children[0].id"),
        "\"note\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').children[1].id"),
        "\"s\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').children[2].tagName"
        ),
        "\"EM\""
    );
}

#[test]
fn children_is_empty_for_a_leaf_element() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('note').children.length"),
        "0"
    );
}

#[test]
fn children_supports_for_each_and_item() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').children.forEach(function(c, i){ \
             console.log(i + ':' + c.tagName) \
         })",
    );
    assert_eq!(
        rt.console(),
        vec!["0:P".to_string(), "1:SPAN".to_string(), "2:EM".to_string(),]
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').children.item(1).id"
        ),
        "\"s\""
    );
}

#[test]
fn children_accessors_are_stable_element_objects() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').children[0] === document.getElementById('note')"
        ),
        "true"
    );
    assert_eq!(
        debug(
            &mut rt,
            "var c = document.getElementById('main').children; c === c && c[0] === c[0]"
        ),
        "true"
    );
}

#[test]
fn parent_element_returns_the_containing_element() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('note').parentElement.id"),
        "\"main\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('note').parentElement === document.getElementById('main')"
        ),
        "true"
    );
}

#[test]
fn parent_element_is_null_for_the_document_and_detached_nodes() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.documentElement === undefined"),
        "true"
    );
    // The root <html> element's parent is the document node, not an element.
    eval(
        &mut rt,
        "var html = document.getElementsByTagName('html')[0]",
    );
    assert_eq!(debug(&mut rt, "html.parentElement"), "null");
    assert_eq!(
        debug(&mut rt, "document.createElement('div').parentElement"),
        "null"
    );
}

#[test]
fn parent_element_tracks_append_and_remove() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var n = document.getElementById('note'); \
         console.log(n.parentElement.id); \
         n.remove(); \
         console.log(n.parentElement); \
         document.body.appendChild(n); \
         console.log(n.parentElement.tagName)",
    );
    assert_eq!(
        rt.console(),
        vec!["main".to_string(), "null".to_string(), "BODY".to_string()]
    );
}

#[test]
fn remove_then_query_selector_all_reflects_the_mutation() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('note').remove(); \
         console.log(document.querySelectorAll('p').length)",
    );
    assert_eq!(rt.console(), vec!["0".to_string()]);
}

#[test]
fn children_reflects_later_dom_mutations_on_fresh_access() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var main = document.getElementById('main'); \
         var before = main.children.length; \
         main.appendChild(document.createElement('p')); \
         console.log(before + '->' + main.children.length)",
    );
    assert_eq!(rt.console(), vec!["3->4".to_string()]);
}
