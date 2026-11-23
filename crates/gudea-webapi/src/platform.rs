//! High-value platform Web APIs: `URL`, `URLSearchParams`, `TextEncoder`,
//! `TextDecoder`, `Blob` and `structuredClone`.
//!
//! These are ordinary host globals built from the same `Rc<RefCell<_>>`
//! native-function surface as the DOM bindings. Every wrapper object carries a
//! hidden numeric token ([`PLATFORM_STATE_KEY`]) indexing one of the maps on
//! [`Host`]; no arena ids or Rust pointers ever cross into JavaScript.
//!
//! # Documented divergences (honest limitations)
//!
//! - **No relative-URL base resolution.** `new URL(x)` requires `x` to carry
//!   its own scheme; a missing/invalid scheme throws a `TypeError`. The
//!   two-argument `new URL(rel, base)` form is not implemented.
//! - **URL parsing is a deterministic subset**, not the WHATWG URL algorithm.
//!   Hierarchical schemes (`http`, `https`, `ws`, `wss`, `ftp`, `file`) and
//!   custom schemes (with or without `//authority`) are supported. Host/Port
//!   validation, default-port normalization, userinfo, IPv6 literals, query
//!   and fragment parsing are implemented; IDNA/punycode, path
//!   normalization (`.`/`..`), opaque `data:`/`javascript:` special cases and
//!   percent-encoding of userinfo/host/path are **not**.
//! - **`URLSearchParams` is not iterable directly** (`for...of` needs
//!   `Symbol.iterator`, which the interpreter does not implement). Use
//!   `keys()` / `values()` / `entries()`, which return real arrays that
//!   `for...of` *does* support.
//! - **`encode()` returns a plain `Array` of byte numbers**, not a
//!   `Uint8Array` (typed arrays are Planned in `gudea-javascript`).
//!   `decode()` accepts those arrays, any array-like of numbers, a string
//!   (its UTF-8 bytes), or one of this crate's `Blob` objects.
//! - **`Blob.text()` is synchronous** and returns the string directly. The
//!   browser returns a `Promise`; this engine has no Promise/task engine and
//!   no streams, so `await blob.text()` is not applicable. This is the single
//!   most visible divergence and is intentional.
//! - **`structuredClone` deep-copies engine `Value` data** (`undefined`,
//!   `null`, booleans, numbers, strings, ordinary objects and arrays) with a
//!   visited map keyed by object identity, so cycles and shared references
//!   are preserved. Functions/native functions, accessor properties, RegExp
//!   and the host wrapper objects (DOM nodes, `URL`, `Blob`, ...) throw a
//!   `TypeError`, mirroring the browser's "could not be cloned" behaviour.

use crate::runtime::{
    arg_string, get_prop, hex_value, native, set_accessor, set_data, type_error, HostRef,
    HEX_DIGITS, PLATFORM_STATE_KEY,
};
use gudea_javascript::interp::call_raw;
use gudea_javascript::value::{find_property_raw, ObjectKind, ObjectRef, Property, Value};
use gudea_javascript::JsError;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A mutable query-parameter list, shared by a `URL` and its cached
/// `URLSearchParams` wrapper so either view observes the other's changes.
pub(crate) type ParamsRef = Rc<RefCell<Vec<(String, String)>>>;

/// Parsed components of an absolute URL.
#[derive(Clone)]
pub(crate) struct UrlData {
    pub(crate) scheme: String,
    pub(crate) has_authority: bool,
    pub(crate) username: String,
    pub(crate) password: String,
    pub(crate) hostname: String,
    pub(crate) port: String,
    pub(crate) pathname: String,
    pub(crate) hash: String,
    pub(crate) params: ParamsRef,
}

// ---------------------------------------------------------------------------
// Generic host-object plumbing
// ---------------------------------------------------------------------------

fn platform_token_of_obj(obj: &ObjectRef) -> Result<u64, JsError> {
    match obj.borrow().props.get(PLATFORM_STATE_KEY) {
        Some(Property::Data(Value::Number(n))) => Ok(*n as u64),
        _ => Err(type_error("platform method called on an unexpected object")),
    }
}

fn platform_token_of(value: Option<&Value>) -> Result<u64, JsError> {
    match value {
        Some(Value::Object(o)) => platform_token_of_obj(o),
        _ => Err(type_error("platform method called with a non-object this")),
    }
}

fn url_state(host: &HostRef, token: u64) -> Result<Rc<RefCell<UrlData>>, JsError> {
    host.url_states
        .borrow()
        .get(&token)
        .cloned()
        .ok_or_else(|| type_error("URL state no longer exists"))
}

fn param_state(host: &HostRef, token: u64) -> Result<ParamsRef, JsError> {
    host.param_states
        .borrow()
        .get(&token)
        .cloned()
        .ok_or_else(|| type_error("URLSearchParams state no longer exists"))
}

fn blob_state(host: &HostRef, token: u64) -> Result<Rc<RefCell<Vec<u8>>>, JsError> {
    host.blob_states
        .borrow()
        .get(&token)
        .cloned()
        .ok_or_else(|| type_error("Blob state no longer exists"))
}

fn params_of(host: &HostRef, this: Option<Value>) -> Result<(ParamsRef, Value), JsError> {
    let obj = match this {
        Some(Value::Object(o)) => o,
        _ => {
            return Err(type_error(
                "URLSearchParams method called with a non-object this",
            ))
        }
    };
    let token = platform_token_of_obj(&obj)?;
    Ok((param_state(host, token)?, Value::Object(obj)))
}

// ---------------------------------------------------------------------------
// application/x-www-form-urlencoded helpers
// ---------------------------------------------------------------------------

/// Percent-encode with the URLSearchParams rules: unreserved characters stay,
/// space becomes `+`, everything else is UTF-8 percent-encoded (upper hex).
fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &byte in s.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => {
                out.push('%');
                out.push(HEX_DIGITS[(other >> 4) as usize] as char);
                out.push(HEX_DIGITS[(other & 0x0f) as usize] as char);
            }
        }
    }
    out
}

/// Inverse of [`form_encode`]: `+` → space, `%XX` → byte, then UTF-8 decode
/// lossily (invalid byte sequences become U+FFFD, like the platform).
fn form_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse a query string into an ordered list of (name, value) pairs.
/// Empty segments are skipped, a leading `?` is ignored, a bare name gets an
/// empty value, and `+`/`%XX` are decoded.
fn parse_params(input: &str) -> Vec<(String, String)> {
    let s = input.strip_prefix('?').unwrap_or(input);
    if s.is_empty() {
        return Vec::new();
    }
    s.split('&')
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            let (name, value) = match segment.find('=') {
                Some(i) => (&segment[..i], &segment[i + 1..]),
                None => (segment, ""),
            };
            (form_decode(name), form_decode(value))
        })
        .collect()
}

fn serialize_params(list: &[(String, String)]) -> String {
    let mut parts = Vec::with_capacity(list.len());
    for (name, value) in list {
        parts.push(format!("{}={}", form_encode(name), form_encode(value)));
    }
    parts.join("&")
}

fn search_of(params: &ParamsRef) -> String {
    let list = params.borrow();
    if list.is_empty() {
        String::new()
    } else {
        format!("?{}", serialize_params(&list))
    }
}

/// Build a real JS array (so `for...of` works — see the module docs).
fn make_array(values: Vec<Value>) -> Value {
    let obj = gudea_javascript::value::JsObject::array();
    obj.borrow_mut().elements = values.into_iter().map(Some).collect();
    Value::Object(obj)
}

// ---------------------------------------------------------------------------
// URL parsing
// ---------------------------------------------------------------------------

fn is_special(scheme: &str) -> bool {
    matches!(
        scheme,
        "http:" | "https:" | "ws:" | "wss:" | "ftp:" | "file:"
    )
}

fn default_port(scheme: &str) -> Option<u32> {
    match scheme {
        "http:" | "ws:" => Some(80),
        "https:" | "wss:" => Some(443),
        "ftp:" => Some(21),
        _ => None,
    }
}

fn parse_host_port(hostport: &str, scheme: &str) -> Result<(String, String), String> {
    let (host, port_raw) = if hostport.starts_with('[') {
        let close = hostport
            .find(']')
            .ok_or_else(|| "Invalid URL: unterminated IPv6 host".to_string())?;
        let host = &hostport[..=close];
        let rest = &hostport[close + 1..];
        if rest.is_empty() {
            (host, "")
        } else if let Some(port) = rest.strip_prefix(':') {
            (host, port)
        } else {
            return Err("Invalid URL: unexpected characters after IPv6 host".to_string());
        }
    } else {
        match hostport.rfind(':') {
            Some(i) => (&hostport[..i], &hostport[i + 1..]),
            None => (hostport, ""),
        }
    };

    if host.is_empty() && scheme != "file:" {
        return Err("Invalid URL: empty host".to_string());
    }

    let port = if port_raw.is_empty() {
        String::new()
    } else {
        if !port_raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Invalid URL: invalid port".to_string());
        }
        let n: u32 = port_raw
            .parse()
            .map_err(|_| "Invalid URL: invalid port".to_string())?;
        if n > 65535 {
            return Err("Invalid URL: port out of range".to_string());
        }
        if default_port(scheme) == Some(n) {
            String::new()
        } else {
            port_raw.to_string()
        }
    };

    let hostname = if is_special(scheme) && !host.starts_with('[') {
        host.to_ascii_lowercase()
    } else {
        host.to_string()
    };
    Ok((hostname, port))
}

fn parse_authority(
    authority: &str,
    scheme: &str,
) -> Result<(String, String, String, String), String> {
    let (userinfo, hostport) = match authority.rfind('@') {
        Some(i) => (&authority[..i], &authority[i + 1..]),
        None => ("", authority),
    };
    let (username, password) = match userinfo.find(':') {
        Some(i) => (&userinfo[..i], &userinfo[i + 1..]),
        None => (userinfo, ""),
    };
    let (hostname, port) = parse_host_port(hostport, scheme)?;
    Ok((username.to_string(), password.to_string(), hostname, port))
}

fn parse_url(input: &str) -> Result<UrlData, String> {
    // Strip ASCII tab/newline anywhere, then C0 controls and spaces at the
    // edges (the first two steps of the platform URL parser).
    let cleaned: String = input
        .chars()
        .filter(|c| *c != '\t' && *c != '\n' && *c != '\r')
        .collect();
    let s = cleaned.trim_matches(|c: char| (c as u32) <= 0x20);

    let colon = s
        .find(':')
        .ok_or_else(|| "Invalid URL: missing scheme".to_string())?;
    let scheme_raw = &s[..colon];
    let scheme_bytes = scheme_raw.as_bytes();
    if scheme_bytes.is_empty()
        || !scheme_bytes[0].is_ascii_alphabetic()
        || !scheme_bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return Err("Invalid URL: malformed scheme".to_string());
    }
    let scheme = format!("{}:", scheme_raw.to_ascii_lowercase());
    let special = is_special(&scheme);
    let rest = &s[colon + 1..];

    let (authority, after): (Option<&str>, &str) = if let Some(r) = rest.strip_prefix("//") {
        let end = r
            .find(|c| c == '/' || c == '?' || c == '#')
            .unwrap_or(r.len());
        (Some(&r[..end]), &r[end..])
    } else if special {
        // Special schemes tolerate a missing `//`: `http:example.com` is a
        // valid (if unusual) absolute URL in browsers.
        let end = rest
            .find(|c| c == '/' || c == '?' || c == '#')
            .unwrap_or(rest.len());
        (Some(&rest[..end]), &rest[end..])
    } else {
        (None, rest)
    };

    let (username, password, hostname, port) = match authority {
        Some(a) => parse_authority(a, &scheme)?,
        None => (String::new(), String::new(), String::new(), String::new()),
    };

    let (before_hash, hash) = match after.find('#') {
        Some(i) => (&after[..i], format!("#{}", &after[i + 1..])),
        None => (after, String::new()),
    };
    let (path_raw, query) = match before_hash.find('?') {
        Some(i) => (&before_hash[..i], Some(&before_hash[i + 1..])),
        None => (before_hash, None),
    };
    let pathname = if special {
        if path_raw.is_empty() {
            "/".to_string()
        } else if path_raw.starts_with('/') {
            path_raw.to_string()
        } else {
            format!("/{path_raw}")
        }
    } else {
        path_raw.to_string()
    };

    let params = Rc::new(RefCell::new(parse_params(query.unwrap_or(""))));
    Ok(UrlData {
        scheme,
        has_authority: authority.is_some(),
        username,
        password,
        hostname,
        port,
        pathname,
        hash,
        params,
    })
}

impl UrlData {
    fn host(&self) -> String {
        if self.port.is_empty() {
            self.hostname.clone()
        } else {
            format!("{}:{}", self.hostname, self.port)
        }
    }

    fn href(&self) -> String {
        let mut out = String::new();
        out.push_str(&self.scheme);
        if self.has_authority {
            out.push_str("//");
            if !self.username.is_empty() {
                out.push_str(&self.username);
                if !self.password.is_empty() {
                    out.push(':');
                    out.push_str(&self.password);
                }
                out.push('@');
            }
            out.push_str(&self.hostname);
            if !self.port.is_empty() {
                out.push(':');
                out.push_str(&self.port);
            }
        }
        out.push_str(&self.pathname);
        out.push_str(&search_of(&self.params));
        out.push_str(&self.hash);
        out
    }
}

// ---------------------------------------------------------------------------
// URL
// ---------------------------------------------------------------------------

fn url_getter<F>(host: &HostRef, token: u64, name: &str, f: F) -> Value
where
    F: Fn(&UrlData) -> Value + 'static,
{
    let h = host.clone();
    native(name, move |_, _| {
        let state = url_state(&h, token)?;
        let borrowed = state.borrow();
        let result = f(&borrowed);
        Ok(result)
    })
}

fn url_setter<F>(host: &HostRef, token: u64, name: &str, f: F) -> Value
where
    F: Fn(&mut UrlData, &Value) -> Result<(), JsError> + 'static,
{
    let h = host.clone();
    native(name, move |_, args| {
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        let state = url_state(&h, token)?;
        f(&mut state.borrow_mut(), &value)?;
        Ok(Value::Undefined)
    })
}

fn make_url(host: &HostRef, input: &str) -> Result<Value, JsError> {
    let data = parse_url(input).map_err(type_error)?;
    let token = host.next_platform_token();
    host.url_states
        .borrow_mut()
        .insert(token, Rc::new(RefCell::new(data)));

    let href_get = url_getter(host, token, "get href", |d| Value::str(d.href()));
    let href_host = host.clone();
    let href_set = native("set href", move |_, args| {
        let value = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let parsed = parse_url(&value).map_err(type_error)?;
        let state = url_state(&href_host, token)?;
        *state.borrow_mut() = parsed;
        // A new URL value gets a fresh searchParams wrapper, as in the DOM.
        href_host.search_params_values.borrow_mut().remove(&token);
        Ok(Value::Undefined)
    });
    let protocol_get = url_getter(host, token, "get protocol", |d| {
        Value::str(d.scheme.clone())
    });
    let protocol_set = url_setter(host, token, "set protocol", |d, v| {
        let raw = v.to_js_string()?;
        let name = raw.strip_suffix(':').unwrap_or(&raw);
        let bytes = name.as_bytes();
        if bytes.is_empty()
            || !bytes[0].is_ascii_alphabetic()
            || !bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return Err(type_error("URL.protocol: invalid scheme"));
        }
        d.scheme = format!("{}:", name.to_ascii_lowercase());
        Ok(())
    });
    let host_get = url_getter(host, token, "get host", |d| Value::str(d.host()));
    let host_set = url_setter(host, token, "set host", |d, v| {
        let (hostname, port) =
            parse_host_port(&v.to_js_string()?, &d.scheme).map_err(type_error)?;
        d.hostname = hostname;
        d.port = port;
        Ok(())
    });
    let hostname_get = url_getter(host, token, "get hostname", |d| {
        Value::str(d.hostname.clone())
    });
    let hostname_set = url_setter(host, token, "set hostname", |d, v| {
        let (hostname, _) = parse_host_port(&v.to_js_string()?, &d.scheme).map_err(type_error)?;
        d.hostname = hostname;
        Ok(())
    });
    let port_get = url_getter(host, token, "get port", |d| Value::str(d.port.clone()));
    let port_set = url_setter(host, token, "set port", |d, v| {
        let raw = v.to_js_string()?;
        let port = if raw.is_empty() {
            String::new()
        } else {
            if !raw.bytes().all(|b| b.is_ascii_digit()) {
                return Err(type_error("URL.port: invalid port"));
            }
            let n: u32 = raw
                .parse()
                .map_err(|_| type_error("URL.port: invalid port"))?;
            if n > 65535 {
                return Err(type_error("URL.port: port out of range"));
            }
            if default_port(&d.scheme) == Some(n) {
                String::new()
            } else {
                raw
            }
        };
        d.port = port;
        Ok(())
    });
    let pathname_get = url_getter(host, token, "get pathname", |d| {
        Value::str(d.pathname.clone())
    });
    let pathname_set = url_setter(host, token, "set pathname", |d, v| {
        let mut path = v.to_js_string()?;
        if is_special(&d.scheme) && !path.starts_with('/') {
            path.insert(0, '/');
        }
        d.pathname = path;
        Ok(())
    });
    let search_get = url_getter(host, token, "get search", |d| {
        Value::str(search_of(&d.params))
    });
    let search_set = url_setter(host, token, "set search", |d, v| {
        let raw = v.to_js_string()?;
        let query = raw.strip_prefix('?').unwrap_or(&raw);
        let mut list = d.params.borrow_mut();
        list.clear();
        list.extend(parse_params(query));
        Ok(())
    });
    let hash_get = url_getter(host, token, "get hash", |d| Value::str(d.hash.clone()));
    let hash_set = url_setter(host, token, "set hash", |d, v| {
        let raw = v.to_js_string()?;
        if raw.is_empty() {
            d.hash.clear();
        } else {
            let fragment = raw.strip_prefix('#').unwrap_or(&raw);
            d.hash = format!("#{fragment}");
        }
        Ok(())
    });
    let username_get = url_getter(host, token, "get username", |d| {
        Value::str(d.username.clone())
    });
    let username_set = url_setter(host, token, "set username", |d, v| {
        d.username = v.to_js_string()?;
        Ok(())
    });
    let password_get = url_getter(host, token, "get password", |d| {
        Value::str(d.password.clone())
    });
    let password_set = url_setter(host, token, "set password", |d, v| {
        d.password = v.to_js_string()?;
        Ok(())
    });

    let sp_host = host.clone();
    let search_params_get = native("get searchParams", move |_, _| {
        if let Some(cached) = sp_host.search_params_values.borrow().get(&token) {
            return Ok(cached.clone());
        }
        let params = url_state(&sp_host, token)?.borrow().params.clone();
        let value = make_search_params(&sp_host, params);
        sp_host
            .search_params_values
            .borrow_mut()
            .insert(token, value.clone());
        Ok(value)
    });

    let str_host = host.clone();
    let to_string = native("URL.toString", move |_, _| {
        Ok(Value::str(url_state(&str_host, token)?.borrow().href()))
    });
    let json_host = host.clone();
    let to_json = native("URL.toJSON", move |_, _| {
        Ok(Value::str(url_state(&json_host, token)?.borrow().href()))
    });

    let obj = gudea_javascript::value::JsObject::ordinary(None);
    let value = Value::Object(obj.clone());
    if let Value::Object(o) = &value {
        let mut guard = o.borrow_mut();
        set_data(&mut guard, PLATFORM_STATE_KEY, Value::Number(token as f64));
        set_accessor(&mut guard, "href", Some(href_get), Some(href_set));
        set_accessor(
            &mut guard,
            "protocol",
            Some(protocol_get),
            Some(protocol_set),
        );
        set_accessor(&mut guard, "host", Some(host_get), Some(host_set));
        set_accessor(
            &mut guard,
            "hostname",
            Some(hostname_get),
            Some(hostname_set),
        );
        set_accessor(&mut guard, "port", Some(port_get), Some(port_set));
        set_accessor(
            &mut guard,
            "pathname",
            Some(pathname_get),
            Some(pathname_set),
        );
        set_accessor(&mut guard, "search", Some(search_get), Some(search_set));
        set_accessor(&mut guard, "hash", Some(hash_get), Some(hash_set));
        set_accessor(
            &mut guard,
            "username",
            Some(username_get),
            Some(username_set),
        );
        set_accessor(
            &mut guard,
            "password",
            Some(password_get),
            Some(password_set),
        );
        set_accessor(&mut guard, "searchParams", Some(search_params_get), None);
        set_data(&mut guard, "toString", to_string);
        set_data(&mut guard, "toJSON", to_json);
    }
    Ok(value)
}

// ---------------------------------------------------------------------------
// URLSearchParams
// ---------------------------------------------------------------------------

fn make_search_params(host: &HostRef, list: ParamsRef) -> Value {
    let token = host.next_platform_token();
    host.param_states.borrow_mut().insert(token, list);
    let obj = gudea_javascript::value::JsObject::ordinary(None);
    let value = Value::Object(obj.clone());

    let get_host = host.clone();
    let get = native("URLSearchParams.get", move |this, args| {
        let name = arg_string(args, 0, "URLSearchParams.get")?;
        let (list, _) = params_of(&get_host, this)?;
        let found = list
            .borrow()
            .iter()
            .find(|(key, _)| key == &name)
            .map(|(_, value)| Value::str(value.clone()))
            .unwrap_or(Value::Null);
        Ok(found)
    });
    let get_all_host = host.clone();
    let get_all = native("URLSearchParams.getAll", move |this, args| {
        let name = arg_string(args, 0, "URLSearchParams.getAll")?;
        let (list, _) = params_of(&get_all_host, this)?;
        let values = list
            .borrow()
            .iter()
            .filter(|(key, _)| key == &name)
            .map(|(_, value)| Value::str(value.clone()))
            .collect();
        Ok(make_array(values))
    });
    let has_host = host.clone();
    let has = native("URLSearchParams.has", move |this, args| {
        let name = arg_string(args, 0, "URLSearchParams.has")?;
        let (list, _) = params_of(&has_host, this)?;
        let present = list.borrow().iter().any(|(key, _)| key == &name);
        Ok(Value::Bool(present))
    });
    let set_host = host.clone();
    let set = native("URLSearchParams.set", move |this, args| {
        let name = arg_string(args, 0, "URLSearchParams.set")?;
        let value = arg_string(args, 1, "URLSearchParams.set")?;
        let (list, _) = params_of(&set_host, this)?;
        let mut guard = list.borrow_mut();
        guard.retain(|(key, _)| key != &name);
        guard.push((name, value));
        Ok(Value::Undefined)
    });
    let append_host = host.clone();
    let append = native("URLSearchParams.append", move |this, args| {
        let name = arg_string(args, 0, "URLSearchParams.append")?;
        let value = arg_string(args, 1, "URLSearchParams.append")?;
        let (list, _) = params_of(&append_host, this)?;
        list.borrow_mut().push((name, value));
        Ok(Value::Undefined)
    });
    let delete_host = host.clone();
    let delete = native("URLSearchParams.delete", move |this, args| {
        let name = arg_string(args, 0, "URLSearchParams.delete")?;
        let (list, _) = params_of(&delete_host, this)?;
        list.borrow_mut().retain(|(key, _)| key != &name);
        Ok(Value::Undefined)
    });
    let for_each_host = host.clone();
    let for_each = native("URLSearchParams.forEach", move |this, args| {
        let callback = args
            .first()
            .cloned()
            .ok_or_else(|| type_error("URLSearchParams.forEach requires a callback"))?;
        if !callback.is_callable() {
            return Err(type_error(
                "URLSearchParams.forEach callback must be callable",
            ));
        }
        let this_arg = args.get(1).cloned().unwrap_or(Value::Undefined);
        let (list, parent) = params_of(&for_each_host, this)?;
        // Snapshot so a callback may freely mutate the list mid-iteration.
        let snapshot = list.borrow().clone();
        for (name, value) in snapshot {
            call_raw(
                &callback,
                this_arg.clone(),
                vec![Value::str(value), Value::str(name), parent.clone()],
            )?;
        }
        Ok(Value::Undefined)
    });
    let keys_host = host.clone();
    let keys = native("URLSearchParams.keys", move |this, _| {
        let (list, _) = params_of(&keys_host, this)?;
        let names: Vec<Value> = list
            .borrow()
            .iter()
            .map(|(name, _)| Value::str(name.clone()))
            .collect();
        Ok(make_array(names))
    });
    let values_host = host.clone();
    let values = native("URLSearchParams.values", move |this, _| {
        let (list, _) = params_of(&values_host, this)?;
        let values: Vec<Value> = list
            .borrow()
            .iter()
            .map(|(_, value)| Value::str(value.clone()))
            .collect();
        Ok(make_array(values))
    });
    let entries_host = host.clone();
    let entries = native("URLSearchParams.entries", move |this, _| {
        let (list, _) = params_of(&entries_host, this)?;
        let pairs = list
            .borrow()
            .iter()
            .map(|(name, value)| {
                make_array(vec![Value::str(name.clone()), Value::str(value.clone())])
            })
            .collect();
        Ok(make_array(pairs))
    });
    let to_string_host = host.clone();
    let to_string = native("URLSearchParams.toString", move |this, _| {
        let (list, _) = params_of(&to_string_host, this)?;
        let serialized = serialize_params(&list.borrow());
        Ok(Value::str(serialized))
    });

    if let Value::Object(o) = &value {
        let mut guard = o.borrow_mut();
        set_data(&mut guard, PLATFORM_STATE_KEY, Value::Number(token as f64));
        set_data(&mut guard, "get", get);
        set_data(&mut guard, "getAll", get_all);
        set_data(&mut guard, "has", has);
        set_data(&mut guard, "set", set);
        set_data(&mut guard, "append", append);
        set_data(&mut guard, "delete", delete);
        set_data(&mut guard, "forEach", for_each);
        set_data(&mut guard, "keys", keys);
        set_data(&mut guard, "values", values);
        set_data(&mut guard, "entries", entries);
        set_data(&mut guard, "toString", to_string);
    }
    value
}

fn make_search_params_from_args(host: &HostRef, args: &[Value]) -> Result<Value, JsError> {
    let list: Vec<(String, String)> = match args.first() {
        None | Some(Value::Undefined) | Some(Value::Null) => Vec::new(),
        Some(Value::String(s)) => parse_params(s),
        Some(Value::Object(o)) => {
            let guard = o.borrow();
            if matches!(guard.kind, ObjectKind::Array) {
                let mut pairs = Vec::new();
                for slot in &guard.elements {
                    if let Some(Value::Object(pair)) = slot {
                        let name = match find_property_raw(&Value::Object(pair.clone()), "0") {
                            Some(Property::Data(v)) => v.to_js_string()?,
                            _ => "undefined".to_string(),
                        };
                        let value = match find_property_raw(&Value::Object(pair.clone()), "1") {
                            Some(Property::Data(v)) => v.to_js_string()?,
                            _ => "undefined".to_string(),
                        };
                        pairs.push((name, value));
                    }
                }
                pairs
            } else {
                let mut props = Vec::new();
                for key in &guard.prop_order {
                    if let Some(Property::Data(v)) = guard.props.get(key) {
                        if key == PLATFORM_STATE_KEY {
                            continue;
                        }
                        props.push((key.clone(), v.to_js_string()?));
                    }
                }
                props
            }
        }
        Some(v) => parse_params(&v.to_js_string()?),
    };
    Ok(make_search_params(host, Rc::new(RefCell::new(list))))
}

// ---------------------------------------------------------------------------
// TextEncoder / TextDecoder
// ---------------------------------------------------------------------------

fn is_utf8_label(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "" | "utf-8" | "utf8" | "unicode-1-1-utf-8")
}

fn bytes_like(host: &HostRef, value: Option<&Value>) -> Result<Vec<u8>, JsError> {
    match value {
        None | Some(Value::Undefined) | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(s.as_bytes().to_vec()),
        Some(Value::Object(o)) => {
            // A Blob from this same crate is a natural byte source.
            if let Ok(token) = platform_token_of_obj(o) {
                if let Ok(bytes) = blob_state(host, token) {
                    return Ok(bytes.borrow().clone());
                }
            }
            let guard = o.borrow();
            let is_array = matches!(guard.kind, ObjectKind::Array);
            let len = if is_array {
                guard.elements.len()
            } else {
                match guard.props.get("length") {
                    Some(Property::Data(Value::Number(n))) if n.is_finite() && *n >= 0.0 => {
                        *n as usize
                    }
                    _ => 0,
                }
            };
            let mut out = Vec::with_capacity(len);
            for i in 0..len {
                let item = if is_array {
                    guard
                        .elements
                        .get(i)
                        .cloned()
                        .flatten()
                        .unwrap_or(Value::Undefined)
                } else {
                    match find_property_raw(&Value::Object(o.clone()), &i.to_string()) {
                        Some(Property::Data(v)) => v,
                        _ => Value::Undefined,
                    }
                };
                let n = item.to_number()?;
                // Rust's f64 -> u8 cast saturates: NaN -> 0, >255 -> 255,
                // negative -> 0. Deterministic and documented.
                out.push(if n.is_nan() { 0 } else { n as u8 });
            }
            Ok(out)
        }
        Some(v) => Err(type_error(format!(
            "TextDecoder.decode: expected bytes, got {}",
            v.to_debug_string()
        ))),
    }
}

fn make_text_globals(host: &HostRef) -> (Value, Value) {
    let encode = native("TextEncoder.encode", move |_, args| {
        let text = match args.first() {
            None | Some(Value::Undefined) => String::new(),
            Some(v) => v.to_js_string()?,
        };
        Ok(make_array(
            text.as_bytes()
                .iter()
                .map(|&b| Value::Number(b as f64))
                .collect(),
        ))
    });
    let encoder_ctor = native("TextEncoder", move |_, _| {
        let encoder = gudea_javascript::value::JsObject::ordinary(None);
        {
            let mut guard = encoder.borrow_mut();
            set_data(&mut guard, "encoding", Value::str("utf-8"));
            set_data(&mut guard, "encode", encode.clone());
        }
        Ok(Value::Object(encoder))
    });

    let decode_host = host.clone();
    let decoder_ctor = native("TextDecoder", move |_, args| {
        let label = match args.first() {
            None | Some(Value::Undefined) => "utf-8".to_string(),
            Some(v) => v.to_js_string()?,
        };
        if !is_utf8_label(&label) {
            return Err(type_error(format!(
                "TextDecoder: unsupported encoding: {label}"
            )));
        }
        let init = args.get(1).cloned().unwrap_or(Value::Undefined);
        let fatal = get_prop(&init, "fatal").to_boolean();
        let ignore_bom = get_prop(&init, "ignoreBOM").to_boolean();

        let h = decode_host.clone();
        let decode = native("TextDecoder.decode", move |_, args| {
            let mut bytes = bytes_like(&h, args.first())?;
            if !ignore_bom && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
                bytes.drain(..3);
            }
            let text = if fatal {
                std::str::from_utf8(&bytes)
                    .map_err(|e| type_error(format!("TextDecoder: invalid UTF-8: {e}")))?
                    .to_string()
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            };
            Ok(Value::str(text))
        });

        let obj = gudea_javascript::value::JsObject::ordinary(None);
        {
            let mut guard = obj.borrow_mut();
            set_data(&mut guard, "encoding", Value::str("utf-8"));
            set_data(&mut guard, "fatal", Value::Bool(fatal));
            set_data(&mut guard, "ignoreBOM", Value::Bool(ignore_bom));
            set_data(&mut guard, "decode", decode);
        }
        Ok(Value::Object(obj))
    });

    (encoder_ctor, decoder_ctor)
}

// ---------------------------------------------------------------------------
// Blob
// ---------------------------------------------------------------------------

fn normalize_mime(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn parts_like(value: Option<&Value>) -> Result<Vec<Value>, JsError> {
    match value {
        None | Some(Value::Undefined) | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(vec![Value::str(s.to_string())]),
        Some(Value::Object(o)) => {
            let guard = o.borrow();
            if matches!(guard.kind, ObjectKind::Array) {
                Ok(guard
                    .elements
                    .iter()
                    .map(|slot| slot.clone().unwrap_or(Value::Undefined))
                    .collect())
            } else {
                let len = match guard.props.get("length") {
                    Some(Property::Data(Value::Number(n))) if n.is_finite() && *n >= 0.0 => {
                        *n as usize
                    }
                    _ => 0,
                };
                let mut out = Vec::with_capacity(len);
                for i in 0..len {
                    out.push(
                        match find_property_raw(&Value::Object(o.clone()), &i.to_string()) {
                            Some(Property::Data(v)) => v,
                            _ => Value::Undefined,
                        },
                    );
                }
                Ok(out)
            }
        }
        Some(v) => Ok(vec![v.clone()]),
    }
}

fn make_blob(host: &HostRef, args: &[Value]) -> Result<Value, JsError> {
    let mut bytes: Vec<u8> = Vec::new();
    for part in parts_like(args.first())? {
        match &part {
            Value::Object(o) => {
                if let Ok(token) = platform_token_of_obj(o) {
                    if let Ok(source) = blob_state(host, token) {
                        bytes.extend_from_slice(&source.borrow());
                        continue;
                    }
                }
                bytes.extend_from_slice(part.to_js_string()?.as_bytes());
            }
            _ => bytes.extend_from_slice(part.to_js_string()?.as_bytes()),
        }
    }

    let mime = match args.get(1) {
        Some(options) => {
            let raw = get_prop(options, "type");
            if raw.is_undefined() || raw.is_null() {
                String::new()
            } else {
                normalize_mime(&raw.to_js_string()?)
            }
        }
        None => String::new(),
    };

    let size = bytes.len();
    let token = host.next_platform_token();
    host.blob_states
        .borrow_mut()
        .insert(token, Rc::new(RefCell::new(bytes)));

    let text_host = host.clone();
    let text = native("Blob.text", move |this, _| {
        let token = platform_token_of(this.as_ref())?;
        let bytes = blob_state(&text_host, token)?;
        let text = String::from_utf8_lossy(&bytes.borrow()).into_owned();
        Ok(Value::str(text))
    });

    let obj = gudea_javascript::value::JsObject::ordinary(None);
    let value = Value::Object(obj.clone());
    if let Value::Object(o) = &value {
        let mut guard = o.borrow_mut();
        set_data(&mut guard, PLATFORM_STATE_KEY, Value::Number(token as f64));
        set_data(&mut guard, "size", Value::Number(size as f64));
        set_data(&mut guard, "type", Value::str(mime));
        set_data(&mut guard, "text", text);
    }
    Ok(value)
}

// ---------------------------------------------------------------------------
// structuredClone
// ---------------------------------------------------------------------------

/// Optional interceptor for [`clone_value_with_hook`]. Returning `None` clones
/// the object normally; `Some(value)` substitutes a different value and records
/// it in the visited map (so cycles and shared references keep working).
pub(crate) type CloneHook<'a> = dyn Fn(&ObjectRef) -> Result<Option<Value>, JsError> + 'a;

pub(crate) fn clone_value(
    value: &Value,
    seen: &mut HashMap<usize, Value>,
) -> Result<Value, JsError> {
    clone_value_with_hook(
        value,
        seen,
        &|_: &ObjectRef| -> Result<Option<Value>, JsError> { Ok(None) },
    )
}

/// The structured-clone algorithm used by both `structuredClone` and the
/// messaging/worker boundaries, with an optional per-object hook. The hook is
/// consulted before cloning an object's properties, so a host object can be
/// replaced by a wire marker (or rejected) without its native methods ever
/// being visited.
pub(crate) fn clone_value_with_hook(
    value: &Value,
    seen: &mut HashMap<usize, Value>,
    hook: &CloneHook<'_>,
) -> Result<Value, JsError> {
    let obj = match value {
        Value::Object(o) => o.clone(),
        _ => return Ok(value.clone()),
    };
    if obj.borrow().is_callable() {
        return Err(type_error("structuredClone: functions cannot be cloned"));
    }
    let ptr = Rc::as_ptr(&obj) as usize;
    if let Some(existing) = seen.get(&ptr) {
        return Ok(existing.clone());
    }
    if let Some(replacement) = hook(&obj)? {
        seen.insert(ptr, replacement.clone());
        return Ok(replacement);
    }
    let source = obj.borrow();
    match &source.kind {
        ObjectKind::Array => {
            let cloned = gudea_javascript::value::JsObject::array();
            seen.insert(ptr, Value::Object(cloned.clone()));
            let mut elements = Vec::with_capacity(source.elements.len());
            for slot in &source.elements {
                elements.push(match slot {
                    Some(v) => Some(clone_value_with_hook(v, seen, hook)?),
                    None => None,
                });
            }
            let mut props = HashMap::new();
            for (key, prop) in &source.props {
                props.insert(key.clone(), clone_property_with_hook(prop, seen, hook)?);
            }
            {
                let mut guard = cloned.borrow_mut();
                guard.elements = elements;
                guard.props = props;
                guard.prop_order = source.prop_order.clone();
            }
            Ok(Value::Object(cloned))
        }
        ObjectKind::Ordinary => {
            let cloned = gudea_javascript::value::JsObject::ordinary(None);
            seen.insert(ptr, Value::Object(cloned.clone()));
            let mut elements = Vec::with_capacity(source.elements.len());
            for slot in &source.elements {
                elements.push(match slot {
                    Some(v) => Some(clone_value_with_hook(v, seen, hook)?),
                    None => None,
                });
            }
            let mut props = HashMap::new();
            for (key, prop) in &source.props {
                props.insert(key.clone(), clone_property_with_hook(prop, seen, hook)?);
            }
            {
                let mut guard = cloned.borrow_mut();
                guard.elements = elements;
                guard.props = props;
                guard.prop_order = source.prop_order.clone();
            }
            Ok(Value::Object(cloned))
        }
        ObjectKind::Function(_) | ObjectKind::Native(_) => {
            Err(type_error("structuredClone: functions cannot be cloned"))
        }
        ObjectKind::RegExp(_) => Err(type_error(
            "structuredClone: RegExp cannot be cloned in this build",
        )),
    }
}

fn clone_property_with_hook(
    prop: &Property,
    seen: &mut HashMap<usize, Value>,
    hook: &CloneHook<'_>,
) -> Result<Property, JsError> {
    match prop {
        Property::Data(v) => Ok(Property::Data(clone_value_with_hook(v, seen, hook)?)),
        Property::Accessor { .. } => Err(type_error(
            "structuredClone: accessor properties cannot be cloned",
        )),
    }
}

// ---------------------------------------------------------------------------
// Global installation
// ---------------------------------------------------------------------------

/// (URL, URLSearchParams, TextEncoder, TextDecoder, Blob, structuredClone)
pub(crate) fn platform_globals(host: &HostRef) -> (Value, Value, Value, Value, Value, Value) {
    let url_host = host.clone();
    let url_ctor = native("URL", move |_, args| {
        let input = arg_string(args, 0, "URL")?;
        make_url(&url_host, &input)
    });
    let params_host = host.clone();
    let params_ctor = native("URLSearchParams", move |_, args| {
        make_search_params_from_args(&params_host, args)
    });
    let (text_encoder, text_decoder) = make_text_globals(host);
    let blob_host = host.clone();
    let blob_ctor = native("Blob", move |_, args| make_blob(&blob_host, args));
    let structured_clone = native("structuredClone", move |_, args| {
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        clone_value(&value, &mut HashMap::new())
    });
    (
        url_ctor,
        params_ctor,
        text_encoder,
        text_decoder,
        blob_ctor,
        structured_clone,
    )
}
