//! Form visualization and submission *data* for the CLI render pipeline.
//!
//! # Scope (honest statement)
//!
//! This module does two independent, deterministic things over a `gudea_dom`
//! document:
//!
//! 1. **Visual overlay** ([`inject_form_overlay`]) — finds every parsed form
//!    control (`input`, `textarea`, `select`, `button`) through the existing
//!    `gudea_dom` form model and injects *engine-supported* markup (a styled
//!    `<div class="gudea-form-box …">` with text) immediately after the
//!    original control. A companion `<style>` element carries a small,
//!    fixed CSS sheet that hides the original controls and paints each
//!    overlay as a visible box with its label and value. The injected nodes
//!    live only in the in-memory document used for that one render; the HTML
//!    source string is never rewritten. The injection order is document
//!    order, so the result is byte-for-byte reproducible.
//!
//! 2. **Submission data** ([`collect_form_submissions`]) — derives
//!    [`FormSubmission`] values from [`gudea_dom::FormData`], applying
//!    `application/x-www-form-urlencoded` encoding as *data*. There is no
//!    network I/O, no interactive editing, no file upload and no JavaScript
//!    involved. Malformed or unsupported markup is skipped, never panicked.
//!
//! Status: *Implemented and tested* (this crate) over `gudea-dom`'s
//! *Implemented and tested* form model.

use gudea_dom::{ButtonType, Document, FormControlKind, FormData, InputType, NodeId};

// ---------------------------------------------------------------------------
// Submission data
// ---------------------------------------------------------------------------

/// One form submission as data. No request is ever performed.
///
/// * `url` — the form's `action` attribute, or `""` when absent. For a GET
///   submission the encoded query string is appended (`?`/`&` as needed).
///   Resolving relative actions against a document base URL is a non-goal:
///   this engine has no document URL and performs no navigation.
/// * `method` — `"get"` or `"post"` (ASCII lowercase). The HTML default and
///   every unrecognized value map to `"get"`.
/// * `fields` — ordered name/value pairs from [`FormData`], already filtered
///   by the DOM rules (disabled/unnamed/unchecked controls excluded).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormSubmission {
    pub url: String,
    pub method: String,
    pub fields: Vec<(String, String)>,
}

impl FormSubmission {
    /// The `application/x-www-form-urlencoded` serialization of
    /// [`FormSubmission::fields`]. This is the POST body and, identically,
    /// the GET query string (without the leading `?`).
    pub fn body(&self) -> String {
        encode_fields(&self.fields)
    }

    /// Alias of [`FormSubmission::body`] with GET-oriented wording.
    pub fn query_string(&self) -> String {
        self.body()
    }

    /// Serializes this submission as one JSON object line (no trailing
    /// newline). The writer is first-party and escapes every JSON control
    /// character; no crate is used.
    pub fn to_json_line(&self) -> String {
        let mut out = String::from("{\"url\":");
        out.push_str(&json_quote(&self.url));
        out.push_str(",\"method\":");
        out.push_str(&json_quote(&self.method));
        out.push_str(",\"fields\":[");
        for (i, (name, value)) in self.fields.iter().enumerate() {
            if i != 0 {
                out.push(',');
            }
            out.push('[');
            out.push_str(&json_quote(name));
            out.push(',');
            out.push_str(&json_quote(value));
            out.push(']');
        }
        out.push_str("]}");
        out
    }

    /// `true` when this is a POST submission (`method == "post"`).
    pub fn is_post(&self) -> bool {
        self.method == "post"
    }

    /// `true` when this is a GET submission (`method == "get"`).
    pub fn is_get(&self) -> bool {
        self.method == "get"
    }
}

/// Percent-encodes one `application/x-www-form-urlencoded` component.
///
/// Unreserved bytes (`A-Z a-z 0-9 * - . _`) pass through, ASCII space becomes
/// `+`, and every other UTF-8 byte becomes `%XX` with uppercase hex.
pub fn form_urlencode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 0x0f) as usize] as char);
            }
        }
    }
    out
}

/// Encodes ordered fields as `name=value&name=value` (both sides encoded).
pub fn encode_fields(fields: &[(String, String)]) -> String {
    let mut out = String::new();
    for (i, (name, value)) in fields.iter().enumerate() {
        if i != 0 {
            out.push('&');
        }
        out.push_str(&form_urlencode(name));
        out.push('=');
        out.push_str(&form_urlencode(value));
    }
    out
}

/// Appends `query` to `base` with the correct `?`/`&` separator. An empty
/// query leaves `base` unchanged.
pub fn append_query(base: &str, query: &str) -> String {
    if query.is_empty() {
        return base.to_string();
    }
    if base.is_empty() {
        return format!("?{query}");
    }
    if base.ends_with('?') || base.ends_with('&') {
        format!("{base}{query}")
    } else if base.contains('?') {
        format!("{base}&{query}")
    } else {
        format!("{base}?{query}")
    }
}

/// Quotes a string as a JSON string literal (without surrounding whitespace).
///
/// Handles `"`, `\`, backspace, form feed, newline, carriage return, tab and
/// every other C0 control character. Non-ASCII text is emitted verbatim as
/// UTF-8, which is valid JSON.
pub fn json_quote(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for c in input.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let byte = c as u8;
                out.push_str("\\u00");
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 0x0f) as usize] as char);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Normalizes a form `method` attribute: missing/empty/unknown → `"get"`.
fn normalize_method(raw: Option<&str>) -> String {
    match raw {
        Some(value) if value.eq_ignore_ascii_case("post") => "post".to_string(),
        _ => "get".to_string(),
    }
}

/// The first non-disabled, named submit button in `form`, if any. This is the
/// "default button" used as the submitter so its name/value is included by
/// [`FormData::from_form_with_submitter`].
fn default_submitter(doc: &Document, form: NodeId) -> Option<NodeId> {
    doc.form_controls(form).into_iter().find(|&id| {
        doc.form_control(id).is_some_and(|control| {
            control.kind.is_submit_button() && !control.disabled && !control.name.is_empty()
        })
    })
}

/// Derives all form submissions from `doc` in form/document order.
///
/// For each form the DOM form model supplies the successful controls (via
/// [`FormData`]); the first eligible submit button is appended as the
/// submitter. GET submissions carry the encoded query in [`FormSubmission::url`]
/// while POST submissions keep the bare `action` and expose the bytes through
/// [`FormSubmission::body`]. No network request is made.
pub fn collect_form_submissions(doc: &Document) -> Vec<FormSubmission> {
    let mut out = Vec::new();
    for form in doc.forms() {
        let method = normalize_method(doc.attribute(form, "method"));
        let action = doc.attribute(form, "action").unwrap_or("").to_string();
        let data = FormData::from_form_with_submitter(doc, form, default_submitter(doc, form));
        let fields: Vec<(String, String)> = data
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let url = if method == "get" {
            append_query(&action, &encode_fields(&fields))
        } else {
            action
        };
        out.push(FormSubmission {
            url,
            method,
            fields,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Visual overlay
// ---------------------------------------------------------------------------

/// A deterministic, data-only description of the markup generated for one
/// form control during rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormControlMarkup {
    /// Short stable kind name (`"text"`, `"password"`, `"checkbox"`,
    /// `"radio"`, `"submit"`, `"textarea"`, `"select"`).
    pub kind: &'static str,
    /// The CSS class put on the generated `<div>` (after `gudea-form-box`).
    pub class: String,
    /// The control's `name` attribute (empty when absent).
    pub label: String,
    /// The control's raw parsed value, kept as data (password text is masked
    /// only in [`FormControlMarkup::text`], never here).
    pub value: String,
    /// The exact visible text painted inside the generated box.
    pub text: String,
}

/// Builds the visual markup for `id` when it is a supported form control.
///
/// Returns `None` for non-controls and for deliberately unsupported controls
/// (`hidden`, `file`, `image`, `reset`, `button`-typed buttons). Returning
/// `None` is the documented "skip, never panic" behavior for broken or
/// unsupported markup.
pub fn form_control_markup(doc: &Document, id: NodeId) -> Option<FormControlMarkup> {
    let control = doc.form_control(id)?;
    let label = control.name.clone();
    let value = control.value.clone();
    let (kind, class, text) = match control.kind {
        FormControlKind::Input(InputType::Hidden)
        | FormControlKind::Input(InputType::File)
        | FormControlKind::Input(InputType::Image)
        | FormControlKind::Input(InputType::Reset)
        | FormControlKind::Input(InputType::Button)
        | FormControlKind::Button(ButtonType::Reset)
        | FormControlKind::Button(ButtonType::Button) => return None,
        FormControlKind::Input(InputType::Checkbox) => {
            let mark = if control.checked { "x" } else { " " };
            let text = format!("[{mark}] {}", described(&label, "checkbox", &value));
            ("checkbox", "gudea-form-checkbox", text)
        }
        FormControlKind::Input(InputType::Radio) => {
            let mark = if control.checked { "o" } else { " " };
            let text = format!("({mark}) {}", described(&label, "radio", &value));
            ("radio", "gudea-form-radio", text)
        }
        FormControlKind::Input(InputType::Submit) | FormControlKind::Button(ButtonType::Submit) => {
            let caption = if label.is_empty() {
                if value.is_empty() {
                    "Submit".to_string()
                } else {
                    value.clone()
                }
            } else if value.is_empty() {
                label.clone()
            } else {
                format!("{label}: {value}")
            };
            ("submit", "gudea-form-submit", format!("[ {caption} ]"))
        }
        FormControlKind::Input(InputType::Password) => {
            let masked = "*".repeat(value.chars().count());
            (
                "password",
                "gudea-form-password",
                text_field(&label, "password", &masked),
            )
        }
        FormControlKind::Input(_) => (
            "text",
            "gudea-form-text",
            text_field(&label, "text", &value),
        ),
        FormControlKind::Textarea => {
            let flat = value.replace(['\r', '\n'], " / ");
            (
                "textarea",
                "gudea-form-textarea",
                text_field(&label, "textarea", &flat),
            )
        }
        FormControlKind::Select => (
            "select",
            "gudea-form-select",
            text_field(&label, "select", &value),
        ),
    };
    Some(FormControlMarkup {
        kind,
        class: class.to_string(),
        label,
        value,
        text,
    })
}

fn described(label: &str, fallback: &str, value: &str) -> String {
    if label.is_empty() {
        if value.is_empty() {
            fallback.to_string()
        } else {
            value.to_string()
        }
    } else if value.is_empty() {
        label.to_string()
    } else {
        format!("{label}: {value}")
    }
}

fn text_field(label: &str, fallback: &str, value: &str) -> String {
    if label.is_empty() {
        if value.is_empty() {
            format!("{fallback}: (empty)")
        } else {
            value.to_string()
        }
    } else if value.is_empty() {
        format!("{label}: (empty)")
    } else {
        format!("{label}: {value}")
    }
}

/// The fixed stylesheet injected with the form overlay. It is deterministic,
/// contains no `url()` or external references, and uses only properties the
/// engine's CSS/cascade/layout/render stages already support.
pub const FORM_OVERLAY_CSS: &str = concat!(
    "input, textarea, select, button { display: none !important; }",
    ".gudea-form-box { display: inline-block; border: 2px solid #33587d; ",
    "background-color: #eef4ff; padding: 3px 6px; margin: 2px; color: #12283d; }",
    ".gudea-form-submit { background-color: #d7e6f6; border-color: #22456b; }",
    ".gudea-form-checkbox, .gudea-form-radio { background-color: #f5f9ff; }",
    ".gudea-form-password { background-color: #f7f1ff; border-color: #5b3d7d; }",
);

/// Injects the visual form overlay into `doc` and returns the number of
/// controls visualized. Calling it twice is idempotent: each overlaid control
/// carries a `data-gudea-form-overlaid` marker, the generated boxes are
/// `<div>`s (not controls), and the stylesheet carries its own marker.
///
/// The document is mutated in place for this render only. The original HTML
/// source string, and any separate document passed to
/// [`collect_form_submissions`], are unchanged.
pub fn inject_form_overlay(doc: &mut Document) -> usize {
    // Immutable plan pass: collect (control, class, text) in document order.
    // This avoids borrowing `doc` mutably while reading control data.
    let mut plans: Vec<(NodeId, String, String)> = Vec::new();
    for id in doc.walk(doc.root()) {
        if doc.attribute(id, "data-gudea-form-overlaid").is_some() {
            continue;
        }
        if let Some(markup) = form_control_markup(doc, id) {
            plans.push((id, markup.class, markup.text));
        }
    }
    if plans.is_empty() {
        return 0;
    }

    let count = plans.len();
    for (control, class, text) in plans {
        let Some(parent) = doc.parent(control) else {
            continue;
        };
        let reference = doc
            .children(parent)
            .iter()
            .position(|&child| child == control)
            .and_then(|pos| doc.children(parent).get(pos + 1).copied());
        let built = (|| -> Result<NodeId, gudea_dom::DomError> {
            let id = doc.create_element("div");
            doc.set_attribute(id, "class", &format!("gudea-form-box {class}"))?;
            doc.append_text(id, &text)?;
            doc.insert_before(parent, id, reference)?;
            doc.set_attribute(control, "data-gudea-form-overlaid", "1")?;
            Ok(id)
        })();
        // Insertion can fail only for an exotic/detached parent; skip it.
        let _ = built;
    }

    if !doc
        .walk(doc.root())
        .any(|id| doc.attribute(id, "data-gudea-form-overlay") == Some("1"))
    {
        let style = doc.create_element("style");
        let _ = doc.set_attribute(style, "data-gudea-form-overlay", "1");
        let sheet = doc.create_text(FORM_OVERLAY_CSS);
        let _ = doc.append_child(style, sheet);
        let host = doc
            .walk(doc.root())
            .find(|&id| {
                doc.tag_name(id)
                    .is_some_and(|tag| tag.eq_ignore_ascii_case("head"))
            })
            .or_else(|| {
                doc.walk(doc.root()).find(|&id| {
                    doc.tag_name(id)
                        .is_some_and(|tag| tag.eq_ignore_ascii_case("html"))
                })
            })
            .unwrap_or_else(|| doc.root());
        let _ = doc.append_child(host, style);
    }

    count
}
