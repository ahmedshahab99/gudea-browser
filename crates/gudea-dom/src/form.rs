//! HTML form data model: controls, form-data serialization and validation data.
//!
//! # Scope (honest statement)
//!
//! This module models the **data** of HTML forms. It does not submit anything,
//! does not perform network I/O, does not bind to JavaScript, and does not
//! implement file uploads. Form association is the documented subset
//! "nearest ancestor `form` element": the `form="id"` attribute override is
//! not modelled. Values come from parsed attributes and descendant text, with
//! no user editing state (the `checked` flag is the parsed `checked`
//! attribute, not a live property that can be toggled).
//!
//! All queries recompute from the arena on every call, so they are always
//! consistent with the current tree.

use crate::element::{normalize_newlines, Element};
use crate::node::NodeData;
use crate::{Document, NodeId};
use std::cmp::Ordering;

// ---------------------------------------------------------------------------
// Control kinds
// ---------------------------------------------------------------------------

/// The state of an `input` element's `type` attribute.
///
/// Unknown or missing values map to [`InputType::Text`], as the HTML standard
/// requires ("the missing value default and invalid value default are the Text
/// state").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputType {
    Hidden,
    Text,
    Search,
    Tel,
    Url,
    Email,
    Password,
    Date,
    Month,
    Week,
    Time,
    DatetimeLocal,
    Number,
    Range,
    Color,
    Checkbox,
    Radio,
    File,
    Submit,
    Image,
    Reset,
    Button,
}

impl InputType {
    /// Parses an input type attribute value (ASCII case-insensitive).
    pub fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("hidden") {
            InputType::Hidden
        } else if value.eq_ignore_ascii_case("search") {
            InputType::Search
        } else if value.eq_ignore_ascii_case("tel") {
            InputType::Tel
        } else if value.eq_ignore_ascii_case("url") {
            InputType::Url
        } else if value.eq_ignore_ascii_case("email") {
            InputType::Email
        } else if value.eq_ignore_ascii_case("password") {
            InputType::Password
        } else if value.eq_ignore_ascii_case("date") {
            InputType::Date
        } else if value.eq_ignore_ascii_case("month") {
            InputType::Month
        } else if value.eq_ignore_ascii_case("week") {
            InputType::Week
        } else if value.eq_ignore_ascii_case("time") {
            InputType::Time
        } else if value.eq_ignore_ascii_case("datetime-local") {
            InputType::DatetimeLocal
        } else if value.eq_ignore_ascii_case("number") {
            InputType::Number
        } else if value.eq_ignore_ascii_case("range") {
            InputType::Range
        } else if value.eq_ignore_ascii_case("color") {
            InputType::Color
        } else if value.eq_ignore_ascii_case("checkbox") {
            InputType::Checkbox
        } else if value.eq_ignore_ascii_case("radio") {
            InputType::Radio
        } else if value.eq_ignore_ascii_case("file") {
            InputType::File
        } else if value.eq_ignore_ascii_case("submit") {
            InputType::Submit
        } else if value.eq_ignore_ascii_case("image") {
            InputType::Image
        } else if value.eq_ignore_ascii_case("reset") {
            InputType::Reset
        } else if value.eq_ignore_ascii_case("button") {
            InputType::Button
        } else {
            InputType::Text
        }
    }
}

/// The state of a `button` element's `type` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ButtonType {
    Submit,
    Reset,
    Button,
}

impl ButtonType {
    /// Parses a button type attribute value. Missing, empty and invalid values
    /// default to `Submit`.
    pub fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("reset") {
            ButtonType::Reset
        } else if value.eq_ignore_ascii_case("button") {
            ButtonType::Button
        } else {
            ButtonType::Submit
        }
    }
}

/// The kind of a form-associated control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormControlKind {
    Input(InputType),
    Textarea,
    Select,
    Button(ButtonType),
}

impl FormControlKind {
    /// Returns `true` when this control acts as a submit button.
    pub fn is_submit_button(self) -> bool {
        matches!(
            self,
            FormControlKind::Input(InputType::Submit | InputType::Image)
                | FormControlKind::Button(ButtonType::Submit)
        )
    }
}

/// A parsed form control with the data needed for serialization and validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormControl {
    pub kind: FormControlKind,
    pub name: String,
    pub value: String,
    pub checked: bool,
    pub disabled: bool,
    pub multiple: bool,
}

/// One `option` inside a `select` or `datalist`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionState {
    pub id: NodeId,
    /// Value attribute, or the collapsed descendant text when absent.
    pub value: String,
    /// Label attribute, or the collapsed descendant text when absent.
    pub label: String,
    /// Effective selectedness (including the single-select default).
    pub selected: bool,
    /// Whether the `selected` attribute was present in the source.
    pub explicitly_selected: bool,
    /// Own `disabled` attribute or a disabled ancestor `optgroup`.
    pub disabled: bool,
}

// ---------------------------------------------------------------------------
// Document queries
// ---------------------------------------------------------------------------

impl Document {
    /// Returns all `form` elements in document order.
    pub fn forms(&self) -> Vec<NodeId> {
        self.walk(self.root)
            .filter(|&id| is_named(self, id, "form"))
            .collect()
    }

    /// Returns all form controls associated with `form_id` in document order.
    ///
    /// Association is by nearest ancestor `form` element. Returns an empty
    /// vector when `form_id` is not itself a connected `form` element.
    pub fn form_controls(&self, form_id: NodeId) -> Vec<NodeId> {
        if !is_named(self, form_id, "form") || !self.is_connected(form_id) {
            return Vec::new();
        }
        self.walk(self.root)
            .filter(|&id| form_owner(self, id) == Some(form_id) && control_kind(self, id).is_some())
            .collect()
    }

    /// Returns the parsed control data for `id`, if it is a form control.
    pub fn form_control(&self, id: NodeId) -> Option<FormControl> {
        form_control_from_doc(self, id)
    }

    /// Returns the effective options of a `select`, in tree order.
    ///
    /// Returns an empty vector when `id` is not a connected `select` element.
    /// Options inside a nested `select` or `datalist` are ignored.
    pub fn select_options(&self, id: NodeId) -> Vec<OptionState> {
        if !is_named(self, id, "select") || !self.is_connected(id) {
            return Vec::new();
        }
        let multiple = self.attribute(id, "multiple").is_some();
        let mut options = Vec::new();
        collect_options(self, id, id, &mut options);
        let any_explicit = options.iter().any(|o| o.explicitly_selected);
        let default_first = !multiple && !any_explicit;
        let mut default_taken = false;
        for option in &mut options {
            if !option.explicitly_selected && default_first && !option.disabled && !default_taken {
                option.selected = true;
                default_taken = true;
            }
        }
        options
    }

    fn is_connected(&self, id: NodeId) -> bool {
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            if current == self.root {
                return true;
            }
            cursor = self.parent(current);
        }
        false
    }
}

fn is_named(doc: &Document, id: NodeId, name: &str) -> bool {
    doc.tag_name(id)
        .map_or(false, |t| t.eq_ignore_ascii_case(name))
}

/// Nearest ancestor `form` element. A `form` itself has no owner.
fn form_owner(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cursor = doc.parent(id);
    while let Some(current) = cursor {
        if is_named(doc, current, "form") {
            return Some(current);
        }
        cursor = doc.parent(current);
    }
    None
}

fn disabled(doc: &Document, id: NodeId) -> bool {
    if doc.attribute(id, "disabled").is_some() {
        return true;
    }
    let mut ancestor = doc.parent(id);
    while let Some(fieldset) = ancestor {
        if is_named(doc, fieldset, "fieldset") && doc.attribute(fieldset, "disabled").is_some() {
            let first_legend = doc
                .children(fieldset)
                .iter()
                .copied()
                .find(|&child| is_named(doc, child, "legend"));
            let in_legend = first_legend.map_or(false, |legend| {
                let mut cursor = Some(id);
                while let Some(node) = cursor {
                    if node == legend {
                        return true;
                    }
                    if node == fieldset {
                        return false;
                    }
                    cursor = doc.parent(node);
                }
                false
            });
            if !in_legend {
                return true;
            }
        }
        ancestor = doc.parent(fieldset);
    }
    false
}

fn collapsed_text(doc: &Document, id: NodeId) -> String {
    let normalized = normalize_newlines(&doc.text_content(id));
    let mut out = String::with_capacity(normalized.len());
    let mut pending_space = false;
    for c in normalized.chars() {
        if c.is_ascii_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(c);
        }
    }
    out
}

fn build_option(doc: &Document, root: NodeId, id: NodeId) -> OptionState {
    let explicitly_selected = doc.attribute(id, "selected").is_some();
    let own_disabled = doc.attribute(id, "disabled").is_some();
    let text = collapsed_text(doc, id);
    let value = doc
        .attribute(id, "value")
        .map(str::to_string)
        .unwrap_or_else(|| text.clone());
    let label = doc
        .attribute(id, "label")
        .map(str::to_string)
        .unwrap_or(text);
    let ancestor_disabled = {
        let mut cursor = doc.parent(id);
        let mut found = false;
        while let Some(node) = cursor {
            if node == root {
                break;
            }
            if is_named(doc, node, "optgroup") && doc.attribute(node, "disabled").is_some() {
                found = true;
                break;
            }
            cursor = doc.parent(node);
        }
        found
    };
    OptionState {
        id,
        value,
        label,
        selected: explicitly_selected,
        explicitly_selected,
        disabled: own_disabled || ancestor_disabled,
    }
}

/// Builds the data of a single `option` element without applying the
/// single-select default (used by [`crate::Element::as_option`]).
pub(crate) fn option_state(doc: &Document, id: NodeId) -> OptionState {
    let mut root = id;
    let mut cursor = doc.parent(id);
    while let Some(node) = cursor {
        if is_named(doc, node, "select") || is_named(doc, node, "datalist") {
            root = node;
            break;
        }
        cursor = doc.parent(node);
    }
    build_option(doc, root, id)
}

fn collect_options(doc: &Document, root: NodeId, parent: NodeId, out: &mut Vec<OptionState>) {
    for &child in doc.children(parent) {
        if !matches!(doc.data(child), Some(NodeData::Element { .. })) {
            continue;
        }
        if is_named(doc, child, "option") {
            out.push(build_option(doc, root, child));
        } else if is_named(doc, child, "select") || is_named(doc, child, "datalist") {
            continue;
        } else {
            collect_options(doc, root, child, out);
        }
    }
}

fn control_kind(doc: &Document, id: NodeId) -> Option<FormControlKind> {
    let tag = doc.tag_name(id)?;
    if tag.eq_ignore_ascii_case("input") {
        let raw = doc.attribute(id, "type").unwrap_or("");
        Some(FormControlKind::Input(InputType::parse(raw)))
    } else if tag.eq_ignore_ascii_case("textarea") {
        Some(FormControlKind::Textarea)
    } else if tag.eq_ignore_ascii_case("select") {
        Some(FormControlKind::Select)
    } else if tag.eq_ignore_ascii_case("button") {
        let raw = doc.attribute(id, "type").unwrap_or("");
        Some(FormControlKind::Button(ButtonType::parse(raw)))
    } else {
        None
    }
}

fn form_control_from_doc(doc: &Document, id: NodeId) -> Option<FormControl> {
    let view = Element::new(doc, id)?;
    form_control_from_view(view)
}

pub(crate) fn form_control_from_view(el: Element<'_>) -> Option<FormControl> {
    let doc = el.document();
    let id = el.id();
    let kind = control_kind(doc, id)?;
    let name = el.attribute("name").unwrap_or("").to_string();
    let multiple = el.has_attribute("multiple");
    let value = match kind {
        FormControlKind::Input(input_type) => {
            let explicit = el.attribute("value");
            match input_type {
                InputType::Checkbox | InputType::Radio => explicit.unwrap_or("on").to_string(),
                _ => explicit.unwrap_or("").to_string(),
            }
        }
        FormControlKind::Textarea => el.normalized_text_content(),
        FormControlKind::Select => doc
            .select_options(id)
            .into_iter()
            .find(|option| option.selected)
            .map_or_else(String::new, |option| option.value),
        FormControlKind::Button(_) => el.attribute("value").unwrap_or("").to_string(),
    };
    let checked = matches!(
        kind,
        FormControlKind::Input(InputType::Checkbox | InputType::Radio)
    ) && el.has_attribute("checked");
    Some(FormControl {
        kind,
        name,
        value,
        checked,
        disabled: disabled(doc, id),
        multiple,
    })
}

// ---------------------------------------------------------------------------
// FormData
// ---------------------------------------------------------------------------

/// An ordered list of name/value pairs produced from a form.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormData {
    entries: Vec<(String, String)>,
}

impl FormData {
    /// Builds the entry list of `form_id` with **no submitter**.
    ///
    /// Submit buttons are only included when a specific submitter is known;
    /// use [`FormData::from_form_with_submitter`] for that case.
    pub fn from_form(doc: &Document, form_id: NodeId) -> Self {
        Self::from_form_with_submitter(doc, form_id, None)
    }

    /// Builds the entry list, appending `submitter`'s name/value when it is a
    /// non-disabled submit button associated with `form_id`.
    pub fn from_form_with_submitter(
        doc: &Document,
        form_id: NodeId,
        submitter: Option<NodeId>,
    ) -> Self {
        let mut entries = Vec::new();
        for id in doc.form_controls(form_id) {
            let Some(control) = doc.form_control(id) else {
                continue;
            };
            if control.disabled || control.name.is_empty() {
                continue;
            }
            match control.kind {
                FormControlKind::Input(InputType::Checkbox | InputType::Radio) => {
                    if control.checked {
                        entries.push((control.name.clone(), control.value));
                    }
                }
                FormControlKind::Input(
                    InputType::Submit
                    | InputType::Image
                    | InputType::Reset
                    | InputType::Button
                    | InputType::File,
                ) => {}
                FormControlKind::Input(_) | FormControlKind::Textarea => {
                    entries.push((control.name.clone(), control.value));
                }
                FormControlKind::Select => {
                    for option in doc.select_options(id) {
                        if option.selected && !option.disabled {
                            entries.push((control.name.clone(), option.value));
                            if !control.multiple {
                                break;
                            }
                        }
                    }
                }
                FormControlKind::Button(_) => {}
            }
        }

        if let Some(submitter) = submitter {
            if form_owner(doc, submitter) == Some(form_id) {
                if let Some(control) = doc.form_control(submitter) {
                    if control.kind.is_submit_button()
                        && !control.disabled
                        && !control.name.is_empty()
                    {
                        entries.push((control.name, control.value));
                    }
                }
            }
        }

        FormData { entries }
    }

    /// All entries in document order.
    pub fn iter(&self) -> impl Iterator<Item = &(String, String)> {
        self.entries.iter()
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// First value for `name`, if any.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// Every value for `name`, in document order.
    pub fn get_all(&self, name: &str) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Constraint validation data
// ---------------------------------------------------------------------------

/// Parsed constraint attributes. No UI strings are produced anywhere.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValidityConstraints {
    pub required: bool,
    pub pattern: Option<String>,
    pub min: Option<String>,
    pub max: Option<String>,
    pub maxlength: Option<u64>,
}

impl ValidityConstraints {
    /// Reads constraint attributes from an element.
    pub fn from_element(el: Element<'_>) -> Self {
        ValidityConstraints {
            required: el.has_attribute("required"),
            pattern: el.attribute("pattern").map(str::to_string),
            min: el.attribute("min").map(str::to_string),
            max: el.attribute("max").map(str::to_string),
            maxlength: el
                .attribute("maxlength")
                .and_then(|value| value.trim().parse::<u64>().ok()),
        }
    }

    /// Returns every violated constraint in a fixed order:
    /// `Missing`, `PatternMismatch`, `RangeUnderflow`, `RangeOverflow`,
    /// `TooLong`.
    ///
    /// The empty value never triggers `PatternMismatch` or range checks (it
    /// only triggers `Missing` when `required` is set), matching the standard.
    pub fn validate(&self, value: &str) -> Vec<ValidationViolation> {
        let mut violations = Vec::new();
        if self.required && value.is_empty() {
            violations.push(ValidationViolation::Missing);
        }
        if !value.is_empty() {
            if let Some(pattern) = &self.pattern {
                if !crate::pattern::pattern_matches(pattern, value) {
                    violations.push(ValidationViolation::PatternMismatch {
                        pattern: pattern.clone(),
                    });
                }
            }
            if let Some(min) = &self.min {
                if compare_values(value, min) == Ordering::Less {
                    violations.push(ValidationViolation::RangeUnderflow { min: min.clone() });
                }
            }
            if let Some(max) = &self.max {
                if compare_values(value, max) == Ordering::Greater {
                    violations.push(ValidationViolation::RangeOverflow { max: max.clone() });
                }
            }
        }
        if let Some(maxlength) = self.maxlength {
            let actual = value.chars().count() as u64;
            if actual > maxlength {
                violations.push(ValidationViolation::TooLong { maxlength, actual });
            }
        }
        violations
    }
}

/// A typed data-level validation failure. Deliberately message-free.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationViolation {
    /// A `required` control has an empty value.
    Missing,
    /// A non-empty value does not match the `pattern` subset.
    PatternMismatch { pattern: String },
    /// Numeric or lexicographic value is below `min`.
    RangeUnderflow { min: String },
    /// Numeric or lexicographic value is above `max`.
    RangeOverflow { max: String },
    /// Character count exceeds `maxlength`.
    TooLong { maxlength: u64, actual: u64 },
}

/// Compares a value with a `min`/`max` bound.
///
/// If both sides parse as `f64` the comparison is numeric (NaN compares
/// equal); otherwise it is Unicode scalar/byte order. This rule is fixed and
/// deterministic; it is a documented subset, not the spec's type-aware
/// conversion for every input type.
fn compare_values(value: &str, bound: &str) -> Ordering {
    match (value.trim().parse::<f64>(), bound.trim().parse::<f64>()) {
        (Ok(a), Ok(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
        _ => value.cmp(bound),
    }
}
