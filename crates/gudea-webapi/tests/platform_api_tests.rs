//! End-to-end tests for the high-value platform Web APIs: `URL`,
//! `URLSearchParams`, `TextEncoder` / `TextDecoder`, `Blob` and
//! `structuredClone`. Every assertion runs real JavaScript through the
//! interpreter against the host globals installed by `Runtime`.

use gudea_javascript::JsErrorKind;
use gudea_javascript::Value;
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
        .expect_err("expected a TypeError from the platform API")
}

// ---------------------------------------------------------------------------
// URL
// ---------------------------------------------------------------------------

#[test]
fn url_basic_http_components() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('https://Example.COM:443/a/b?q=1#frag'); \
             [u.protocol, u.host, u.hostname, u.port, u.pathname, u.search, u.hash].join('|')"
        ),
        "\"https:|example.com|example.com||/a/b|?q=1|#frag\""
    );
}

#[test]
fn url_href_round_trips_full_url() {
    let mut rt = Runtime::new();
    let src = "http://user:pass@example.com:8080/a/b?x=1&y=2#top";
    assert_eq!(
        debug(&mut rt, &format!("new URL('{src}').href")),
        format!("\"{src}\"")
    );
}

#[test]
fn url_exposes_username_and_password() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://user:pass@example.com/'); [u.username, u.password].join('|')"
        ),
        "\"user|pass\""
    );
}

#[test]
fn url_without_credentials_has_empty_userinfo() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://example.com/'); [u.username, u.password].join('|')"
        ),
        "\"|\""
    );
}

#[test]
fn url_ipv6_host_and_port() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://[::1]:8080/x'); [u.hostname, u.port, u.href].join('|')"
        ),
        "\"[::1]|8080|http://[::1]:8080/x\""
    );
}

#[test]
fn url_file_scheme() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('file:///etc/hosts'); [u.protocol, u.host, u.pathname, u.href].join('|')"
        ),
        "\"file:||/etc/hosts|file:///etc/hosts\""
    );
}

#[test]
fn url_opaque_scheme_has_no_authority() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('mailto:user@example.com'); [u.protocol, u.host, u.pathname, u.href].join('|')"
        ),
        "\"mailto:||user@example.com|mailto:user@example.com\""
    );
}

#[test]
fn url_rejects_relative_url_without_scheme() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new URL('/relative/path')");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("Invalid URL"));
}

#[test]
fn url_rejects_invalid_port_text() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new URL('http://example.com:abc/')");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("invalid port"));
}

#[test]
fn url_rejects_out_of_range_port() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new URL('http://example.com:99999/')");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("port out of range"));
}

#[test]
fn url_rejects_empty_host_for_special_scheme() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new URL('http:///path')");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("empty host"));
}

#[test]
fn url_rejects_malformed_scheme() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new URL('1http://example.com/')");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("malformed scheme"));
}

#[test]
fn url_rejects_unterminated_ipv6_host() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new URL('http://[::1/x')");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("IPv6"));
}

#[test]
fn url_search_getter_serializes_params() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new URL('http://a/?a=1&b=hello+world').search"),
        "\"?a=1&b=hello+world\""
    );
}

#[test]
fn url_hash_without_query_is_parsed() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://a/p#only'); [u.search, u.hash].join('|')"
        ),
        "\"|#only\""
    );
}

#[test]
fn url_href_setter_replaces_all_components() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://a/'); \
             u.href = 'https://b:8443/x?y=1#z'; \
             [u.protocol, u.hostname, u.port, u.pathname, u.search, u.hash].join('|')"
        ),
        "\"https:|b|8443|/x|?y=1|#z\""
    );
}

#[test]
fn url_search_setter_updates_live_params() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://a/?old=1'); \
             u.search = '?new=2&x=a+b'; \
             [u.search, u.searchParams.get('new'), u.searchParams.has('old')].join('|')"
        ),
        "\"?new=2&x=a+b|2|false\""
    );
}

#[test]
fn url_hash_setter_prepends_hash() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://a/'); u.hash = 'section'; [u.hash, u.href].join('|')"
        ),
        "\"#section|http://a/#section\""
    );
}

#[test]
fn url_port_setter_normalizes_default_port() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('https://a/'); u.port = '443'; [u.port, u.href].join('|')"
        ),
        "\"|https://a/\""
    );
}

#[test]
fn url_protocol_setter_appends_colon() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://a/'); u.protocol = 'https'; u.protocol"
        ),
        "\"https:\""
    );
}

#[test]
fn url_pathname_setter_prepends_slash() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://a/'); u.pathname = 'x/y'; u.pathname"
        ),
        "\"/x/y\""
    );
}

#[test]
fn url_search_params_are_cached_and_linked_to_search() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://a/?x=1'); var p = u.searchParams; \
             p.append('y', '2'); [u.search, p === u.searchParams, u.href].join('|')"
        ),
        "\"?x=1&y=2|true|http://a/?x=1&y=2\""
    );
}

#[test]
fn url_href_setter_replaces_search_params_object() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://a/?x=1'); var p = u.searchParams; \
             u.href = 'http://b/?y=2'; [p === u.searchParams, u.searchParams.get('y')].join('|')"
        ),
        "\"false|2\""
    );
}

#[test]
fn url_to_string_to_json_and_string_concat() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var u = new URL('http://a/x'); [u.toString(), u.toJSON(), '' + u].join('|')"
        ),
        "\"http://a/x|http://a/x|http://a/x\""
    );
}

#[test]
fn url_requires_a_string_argument() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new URL()");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

// ---------------------------------------------------------------------------
// URLSearchParams
// ---------------------------------------------------------------------------

#[test]
fn search_params_construct_from_string() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new URLSearchParams('a=1&b=2').toString()"),
        "\"a=1&b=2\""
    );
}

#[test]
fn search_params_construct_ignores_leading_question_mark() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new URLSearchParams('?a=1').get('a')"),
        "\"1\""
    );
}

#[test]
fn search_params_decodes_plus_and_percent_escapes() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var p = new URLSearchParams('a=hello+world&b=caf%C3%A9'); \
             [p.get('a'), p.get('b')].join('|')"
        ),
        "\"hello world|café\""
    );
}

#[test]
fn search_params_decodes_escaped_plus() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new URLSearchParams('a=%2B').get('a')"),
        "\"+\""
    );
}

#[test]
fn search_params_encoding_round_trip() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var p = new URLSearchParams(); p.append('q', 'a b&c=d'); \
             [p.toString(), p.get('q')].join('|')"
        ),
        "\"q=a+b%26c%3Dd|a b&c=d\""
    );
}

#[test]
fn search_params_duplicate_get_all() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "new URLSearchParams('a=1&a=2&a=3').getAll('a').join(',')"
        ),
        "\"1,2,3\""
    );
}

#[test]
fn search_params_set_replaces_every_occurrence() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var p = new URLSearchParams('a=1&a=2'); p.set('a', '9'); \
             [p.toString(), p.getAll('a').length].join('|')"
        ),
        "\"a=9|1\""
    );
}

#[test]
fn search_params_append_and_delete() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var p = new URLSearchParams('a=1&b=2'); p.append('a', '3'); p.delete('b'); p.toString()"
        ),
        "\"a=1&a=3\""
    );
}

#[test]
fn search_params_has_and_missing_values() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var p = new URLSearchParams('a=1'); \
             [p.has('a'), p.has('z'), p.get('z') === null, p.getAll('z').length].join('|')"
        ),
        "\"true|false|true|0\""
    );
}

#[test]
fn search_params_for_each_with_this_arg_and_parent() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var out = []; var p = new URLSearchParams('a=1&b=2'); var ctx = {tag: 'X'}; \
             p.forEach(function(v, k, parent) { out.push(k + '=' + v + ':' + this.tag + ':' + (parent === p)); }, ctx); \
             out.join(',')"
        ),
        "\"a=1:X:true,b=2:X:true\""
    );
}

#[test]
fn search_params_for_each_requires_callable() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new URLSearchParams('a=1').forEach(7)");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn search_params_keys_values_entries() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var p = new URLSearchParams('a=1&b=2'); \
             [p.keys().join(','), p.values().join(','), \
              p.entries().map(function(e) { return e.join(':'); }).join(',')].join('|')"
        ),
        "\"a,b|1,2|a:1,b:2\""
    );
}

#[test]
fn search_params_entries_supports_for_of_destructuring() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var out = []; var p = new URLSearchParams('a=1&b=2'); \
             for (var kv of p.entries()) { out.push(kv[0] + kv[1]); } out.join(',')"
        ),
        "\"a1,b2\""
    );
}

#[test]
fn search_params_construct_from_object() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new URLSearchParams({a: 1, b: 'two'}).toString()"),
        "\"a=1&b=two\""
    );
}

#[test]
fn search_params_construct_from_pairs() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "new URLSearchParams([['a', '1'], ['b', '2']]).toString()"
        ),
        "\"a=1&b=2\""
    );
}

#[test]
fn search_params_empty_constructor() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var p = new URLSearchParams(); [p.toString(), p.keys().length].join('|')"
        ),
        "\"|0\""
    );
}

#[test]
fn search_params_bare_name_and_empty_value() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var p = new URLSearchParams('a&b='); [p.get('a'), p.get('b'), p.toString()].join('|')"
        ),
        "\"||a=&b=\""
    );
}

#[test]
fn search_params_bad_percent_sequence_is_lossy() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new URLSearchParams('a=%ZZ').get('a')"),
        "\"%ZZ\""
    );
}

#[test]
fn search_params_unicode_round_trip() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var p = new URLSearchParams(); p.append('k', 'héllo ☃'); \
             [p.toString(), p.get('k')].join('|')"
        ),
        "\"k=h%C3%A9llo+%E2%98%83|héllo ☃\""
    );
}

// ---------------------------------------------------------------------------
// TextEncoder / TextDecoder
// ---------------------------------------------------------------------------

#[test]
fn text_encoder_ascii_bytes() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new TextEncoder().encode('ABC').join(',')"),
        "\"65,66,67\""
    );
}

#[test]
fn text_encoder_multibyte_utf8_bytes() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new TextEncoder().encode('é☃').join(',')"),
        "\"195,169,226,152,131\""
    );
}

#[test]
fn text_encoder_encoding_and_default_empty_input() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var e = new TextEncoder(); [e.encoding, e.encode().length].join('|')"
        ),
        "\"utf-8|0\""
    );
}

#[test]
fn text_decoder_round_trips_encoded_text() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var e = new TextEncoder(); var d = new TextDecoder(); d.decode(e.encode('hello ☃'))"
        ),
        "\"hello ☃\""
    );
}

#[test]
fn text_decoder_non_fatal_replaces_invalid_utf8() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new TextDecoder().decode([0x41, 0xFF, 0x42])"),
        "\"A\u{FFFD}B\""
    );
}

#[test]
fn text_decoder_fatal_throws_on_invalid_utf8() {
    let mut rt = Runtime::new();
    let err = type_err(
        &mut rt,
        "new TextDecoder('utf-8', {fatal: true}).decode([0xFF])",
    );
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("invalid UTF-8"));
}

#[test]
fn text_decoder_fatal_accepts_valid_utf8() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "new TextDecoder('utf-8', {fatal: true}).decode([0xC3, 0xA9])"
        ),
        "\"é\""
    );
}

#[test]
fn text_decoder_strips_bom_by_default() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "new TextDecoder().decode([0xEF, 0xBB, 0xBF, 0x41])"
        ),
        "\"A\""
    );
}

#[test]
fn text_decoder_ignore_bom_keeps_marker() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var d = new TextDecoder('utf-8', {ignoreBOM: true}); \
             [d.ignoreBOM, d.decode([0xEF, 0xBB, 0xBF, 0x41]).length].join('|')"
        ),
        "\"true|2\""
    );
}

#[test]
fn text_decoder_rejects_unsupported_label() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "new TextDecoder('iso-8859-1')");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("unsupported encoding"));
}

#[test]
fn text_decoder_default_label_and_flags() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var d = new TextDecoder(); [d.encoding, d.fatal, d.ignoreBOM].join('|')"
        ),
        "\"utf-8|false|false\""
    );
}

#[test]
fn text_decoder_accepts_string_bytes() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new TextDecoder().decode('café')"),
        "\"café\""
    );
}

#[test]
fn text_decoder_accepts_blob() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new TextDecoder().decode(new Blob(['héllo']))"),
        "\"héllo\""
    );
}

// ---------------------------------------------------------------------------
// Blob
// ---------------------------------------------------------------------------

#[test]
fn blob_size_and_normalized_type() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var b = new Blob(['abc', 'de'], {type: 'Text/Plain;charset=UTF-8'}); \
             [b.size, b.type].join('|')"
        ),
        "\"5|text/plain;charset=utf-8\""
    );
}

#[test]
fn blob_text_is_synchronous() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "new Blob(['hello ', 'world']).text()"),
        "\"hello world\""
    );
}

#[test]
fn blob_empty_constructor() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var b = new Blob(); [b.size, b.type, b.text()].join('|')"
        ),
        "\"0||\""
    );
}

#[test]
fn blob_size_counts_utf8_bytes() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var b = new Blob(['é']); [b.size, b.text()].join('|')"
        ),
        "\"2|é\""
    );
}

#[test]
fn blob_can_be_built_from_another_blob() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var a = new Blob(['ab']); var b = new Blob([a, 'c']); [b.size, b.text()].join('|')"
        ),
        "\"3|abc\""
    );
}

// ---------------------------------------------------------------------------
// structuredClone
// ---------------------------------------------------------------------------

#[test]
fn structured_clone_primitives() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "[structuredClone(null) === null, structuredClone(undefined) === undefined, \
             structuredClone(1), structuredClone('x'), structuredClone(true)].join('|')"
        ),
        "\"true|true|1|x|true\""
    );
}

#[test]
fn structured_clone_deep_copies_nested_objects() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var o = {a: 1, b: {c: [1, 2]}}; var c = structuredClone(o); \
             c.b.c[0] = 9; [o.b.c[0], c.b.c[0], c.a].join('|')"
        ),
        "\"1|9|1\""
    );
}

#[test]
fn structured_clone_deep_copies_arrays_with_distinct_identity() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var a = [1, [2, 3]]; var c = structuredClone(a); \
             [c.join(','), c === a, c[1] === a[1]].join('|')"
        ),
        "\"1,2,3|false|false\""
    );
}

#[test]
fn structured_clone_handles_self_cycle() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var o = {n: 1}; o.self = o; var c = structuredClone(o); \
             [c.self === c, c.self !== o, c.n].join('|')"
        ),
        "\"true|true|1\""
    );
}

#[test]
fn structured_clone_handles_mutual_cycle() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var a = {n: 7}; var b = {a: a}; a.b = b; var c = structuredClone(a); \
             [c.b.a === c, c.b !== b, c.b.a.n].join('|')"
        ),
        "\"true|true|7\""
    );
}

#[test]
fn structured_clone_handles_array_self_cycle() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var a = [1]; a.push(a); var c = structuredClone(a); \
             [c.length, c[0], c[1] === c].join('|')"
        ),
        "\"2|1|true\""
    );
}

#[test]
fn structured_clone_preserves_shared_references() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "var shared = {v: 1}; var o = {a: shared, b: shared}; var c = structuredClone(o); \
             [c.a === c.b, c.a !== shared].join('|')"
        ),
        "\"true|true\""
    );
}

#[test]
fn structured_clone_rejects_function() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "structuredClone(function(){})");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("functions cannot be cloned"));
}

#[test]
fn structured_clone_rejects_nested_function() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "structuredClone({a: 1, fn: function(){}})");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn structured_clone_rejects_host_object() {
    let mut rt = Runtime::new();
    let err = type_err(&mut rt, "structuredClone(document)");
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn platform_globals_are_visible_on_window() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(
            &mut rt,
            "[window.URL === URL, window.URLSearchParams === URLSearchParams, \
             window.TextEncoder === TextEncoder, window.TextDecoder === TextDecoder, \
             window.Blob === Blob, window.structuredClone === structuredClone].join('|')"
        ),
        "\"true|true|true|true|true|true\""
    );
}
