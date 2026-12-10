//! CSS custom properties (`--name: value`), `var()` substitution,
//! `@property` registration, and the `env()` subset.
//!
//! `gudea-css` already preserves `--name` declarations verbatim in the AST;
//! this module performs the *computed-value time* work:
//!
//! 1. [`build_env`] collects the winning custom property declarations for an
//!    element (same cascade priority as normal properties), merges them over
//!    the parent's already-resolved environment (custom properties inherit
//!    unless an `@property` registration says otherwise — see below), and
//!    resolves each custom property's own `var()` references with cycle
//!    detection.
//! 2. [`expand`] substitutes `var(--name)` / `var(--name, fallback)` and the
//!    supported `env()` names (see below) in declaration values before the
//!    normal value parser sees them.
//!
//! # Documented choices
//!
//! - Custom property names are **case-sensitive** (CSS semantics) and must be
//!   `--` followed by at least one ident code point.
//! - The fallback in `var(--name, fallback)` is used when the variable is
//!   undefined **or** when its value cannot be resolved (including cycles).
//!   Full CSS Variables distinguishes these cases; GUDEA deliberately does
//!   not.
//! - A custom property whose value cannot be resolved (e.g. a cycle such as
//!   `--a: var(--b); --b: var(--a)`) is dropped from the environment.
//! - A declaration whose `var()` cannot be resolved (and has no usable
//!   fallback) is **dropped**: it contributes no cascade candidate, so value
//!   resolution falls through to the next candidate, then to the property's
//!   inherited value (for inherited properties) or its initial value. This is
//!   the "drop" choice documented in the task; no fake/partial value is
//!   invented.
//! - Substitution is textual on the raw declaration value; nesting and
//!   fallbacks are supported, but `calc()` and CSS-wide keywords produced via
//!   `var()` are not special-cased (the normal value parser handles the
//!   resulting text).
//! - Recursion is bounded to 64 levels; deeper nesting is treated as a
//!   resolution failure.
//!
//! # `@property` registration (subset)
//!
//! A registry built from every `@property` rule in the registered sheets
//! ([`build_registry`]; when a name is registered more than once the **last**
//! rule wins) changes custom-property resolution for that name:
//!
//! - `inherits: false`: the parent's value is **not** inherited; the element
//!   starts from the registration's initial value instead. `inherits: true`
//!   keeps the usual inheritance.
//! - Resolved values are validated against the registered `syntax`
//!   (see [`syntax_validates`]): `"*"` accepts anything; `"<length>"`,
//!   `"<color>"` and `"<number>"` do a single-token classification, and an
//!   alternation (`"A | B"`) of those accepts when any branch does. A
//!   syntax string outside this recognized set (including complex forms
//!   such as `"<length>+"`) falls back to universal (`"*"`)
//!   acceptance — documented raw-storage limitation, never a guessed
//!   rejection.
//! - When a registered property is unset on an element, or its value cannot
//!   be resolved, or it fails validation, it takes: the inherited value
//!   (only when `inherits` is true and a parent value exists), else the
//!   registration's `initial-value` (itself resolved and validated; dropped
//!   when invalid), else it is absent from the environment — so a `var()`
//!   fallback at the use site applies, exactly like an unresolvable
//!   unregistered property.
//! - CSS-wide keywords (`inherit`/`initial`/`unset`) written as a custom
//!   property value are not special-cased here; they go through the same
//!   resolution/validation path as any other text (documented limitation,
//!   consistent with unregistered properties).
//!
//! Unregistered custom properties are completely unaffected by registration.
//!
//! # `env()` subset
//!
//! `env(safe-area-inset-top|right|bottom|left, fallback?)` (names matched
//! ASCII case-insensitively in this subset) evaluates textually during the
//! same substitution pass as `var()`, so it composes inside `var()`
//! fallbacks, inside `env()` fallbacks, inside custom property values, and
//! inside shorthands/`calc()` for free. The value is the matching
//! [`Viewport`](crate::media::Viewport) inset formatted as a px length.
//!
//! - A `0` (or negative/non-finite) inset counts as "not provided": the
//!   fallback is used when present, otherwise `0px`. (A plain `f32` field
//!   cannot distinguish an explicit `0` inset from an unset one —
//!   documented divergence from browsers, which always define these.)
//! - An unknown `env()` name uses its fallback when present; with no
//!   fallback the substitution fails and the declaration is dropped
//!   (invalid-at-computed-value-time behaves like an unresolvable `var()`
//!   in this engine — see above). No other `env()` names exist in this
//!   subset.

use std::collections::HashSet;

use gudea_css::token::{is_ident_code_point, Token};
use gudea_css::Stylesheet;

use crate::cascade::CustomDecl;
use crate::media::Viewport;

/// Resolved custom properties of one element: `(name, value)` in
/// declaration-ish order. Values contain no `var()` after [`build_env`].
pub(crate) type CustomEnv = Vec<(String, String)>;

/// One `@property` registration, cloned out of the stylesheet AST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RegisteredProperty {
    pub name: String,
    pub syntax: String,
    pub inherits: bool,
    pub initial_value: Option<String>,
}

/// The `@property` registry for a set of stylesheets, in first-registration
/// order. When a name is registered more than once the last rule wins
/// (replacing the earlier entry in place).
pub(crate) fn build_registry(sheets: &[Stylesheet]) -> Vec<RegisteredProperty> {
    let mut registry: Vec<RegisteredProperty> = Vec::new();
    for sheet in sheets {
        for rule in sheet.property_rules() {
            let entry = RegisteredProperty {
                name: rule.name.clone(),
                syntax: rule.syntax.clone(),
                inherits: rule.inherits,
                initial_value: rule.initial_value.clone(),
            };
            match registry.iter_mut().find(|r| r.name == entry.name) {
                Some(existing) => *existing = entry,
                None => registry.push(entry),
            }
        }
    }
    registry
}

fn registered<'a>(
    registry: &'a [RegisteredProperty],
    name: &str,
) -> Option<&'a RegisteredProperty> {
    registry.iter().find(|r| r.name == name)
}

const MAX_DEPTH: usize = 64;

/// Build the resolved custom-property environment for an element.
///
/// `inherited` is the parent's resolved environment. `own` must be the
/// element's own custom declarations sorted in descending cascade priority;
/// the first declaration of a given name wins, and any own declaration beats
/// the inherited value of that name. `registry` is the `@property`
/// registry ([`build_registry`]) and `vp` supplies the `env()` insets (see
/// module docs for both subsets).
pub(crate) fn build_env<'a>(
    inherited: &CustomEnv,
    own: Vec<CustomDecl<'a>>,
    registry: &[RegisteredProperty],
    vp: Viewport,
) -> CustomEnv {
    // 1. Filter inherited values through registration: a property
    //    registered with `inherits: false` does not inherit.
    let filtered: CustomEnv = inherited
        .iter()
        .filter(|(name, _)| match registered(registry, name) {
            Some(reg) => reg.inherits,
            None => true,
        })
        .cloned()
        .collect();

    // 2. Merge raw values: inherited first, then the highest-priority own
    //    declaration of each name overrides it.
    let mut raw: CustomEnv = filtered.clone();
    let mut seen: HashSet<String> = HashSet::new();
    for decl in own {
        if !seen.insert(decl.name.clone()) {
            continue;
        }
        match raw.iter_mut().find(|(name, _)| *name == decl.name) {
            Some(entry) => entry.1 = decl.raw.to_string(),
            None => raw.push((decl.name, decl.raw.to_string())),
        }
    }

    // 3. Resolve every custom property value once, in the merged context.
    //    Cyclic / unresolvable values are dropped (documented) — unless
    //    registration supplies a replacement in step 4.
    let mut resolved: CustomEnv = Vec::with_capacity(raw.len());
    let mut failed: Vec<String> = Vec::new();
    for (name, value) in &raw {
        let mut stack = vec![name.clone()];
        match expand_with(value, &raw, &mut stack, 0, vp) {
            Some(v) => resolved.push((name.clone(), v)),
            None => failed.push(name.clone()),
        }
    }

    // 4. Apply @property registration to the resolved environment.
    let replacement = |reg: &RegisteredProperty| -> Option<String> {
        // `unset` behavior: inherited value (inherits:true only — `filtered`
        // already excluded inherits:false values), else initial-value.
        if reg.inherits {
            if let Some((_, v)) = filtered.iter().find(|(n, _)| n == &reg.name) {
                return Some(v.clone());
            }
        }
        reg.initial_value.as_deref().and_then(|initial| {
            let mut stack = vec![reg.name.clone()];
            expand_with(initial, &raw, &mut stack, 0, vp)
                .filter(|v| syntax_validates(&reg.syntax, v))
        })
    };
    let mut out: CustomEnv = Vec::with_capacity(resolved.len());
    for (name, value) in resolved {
        match registered(registry, &name) {
            Some(reg) if !syntax_validates(&reg.syntax, &value) => {
                if let Some(rep) = replacement(reg) {
                    out.push((name, rep));
                }
                // else: invalid at computed-value time with no valid
                // replacement — dropped from the environment (documented).
            }
            _ => out.push((name, value)),
        }
    }
    // Registered properties whose own/inherited value failed to resolve
    // still get their unset replacement.
    for name in &failed {
        if let Some(reg) = registered(registry, name) {
            if !out.iter().any(|(n, _)| n == name) {
                if let Some(rep) = replacement(reg) {
                    out.push((name.clone(), rep));
                }
            }
        }
    }
    // Registered properties never declared anywhere get their initial
    // value, so `var(--x)` sees it instead of any use-site fallback.
    for reg in registry {
        if !raw.iter().any(|(n, _)| n == &reg.name) && !out.iter().any(|(n, _)| n == &reg.name) {
            if let Some(rep) = replacement(reg) {
                out.push((reg.name.clone(), rep));
            }
        }
    }
    out
}

/// Expand every `var()` (and supported `env()`) in a raw declaration value
/// using a resolved environment. `None` means the substitution failed (the
/// declaration must be dropped).
pub(crate) fn expand(raw: &str, env: &CustomEnv, vp: Viewport) -> Option<String> {
    expand_with(raw, env, &mut Vec::new(), 0, vp)
}

/// Core substitution routine. `map` may still contain `var()` (used while
/// resolving custom properties); `stack` holds the names currently being
/// resolved, for cycle detection.
fn expand_with(
    raw: &str,
    map: &CustomEnv,
    stack: &mut Vec<String>,
    depth: usize,
    vp: Viewport,
) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }
    let bytes = raw.as_bytes();
    let mut out = String::new();
    let mut i = 0usize;
    let mut prev: Option<char> = None;
    while i < raw.len() {
        if is_var_at(bytes, i) && !prev.map_or(false, is_ident_code_point) {
            let open = i + 3;
            let close = matching_paren(raw, open)?;
            let inner = &raw[open + 1..close];
            let (name_part, fallback) = split_fallback(inner);
            let name = name_part.trim();
            if !valid_custom_name(name) {
                return None;
            }
            // Resolve the variable, using the fallback on any failure
            // (documented simplification).
            let value = lookup(map, name).and_then(|v| {
                if stack.iter().any(|n| n == name) {
                    return None; // cycle
                }
                stack.push(name.to_string());
                let resolved = expand_with(v, map, stack, depth + 1, vp);
                stack.pop();
                resolved
            });
            match value {
                Some(v) => out.push_str(&v),
                None => match fallback {
                    // CSS strips whitespace around the fallback text.
                    Some(fb) => out.push_str(&expand_with(fb.trim(), map, stack, depth + 1, vp)?),
                    None => return None, // undefined variable, no fallback
                },
            }
            i = close + 1;
            prev = None;
        } else if is_env_at(bytes, i) && !prev.map_or(false, is_ident_code_point) {
            let open = i + 3;
            let close = matching_paren(raw, open)?;
            let inner = &raw[open + 1..close];
            let (name_part, fallback) = split_fallback(inner);
            let name = name_part.trim().to_ascii_lowercase();
            let inset = match name.as_str() {
                "safe-area-inset-top" => Some(vp.safe_area_inset_top),
                "safe-area-inset-right" => Some(vp.safe_area_inset_right),
                "safe-area-inset-bottom" => Some(vp.safe_area_inset_bottom),
                "safe-area-inset-left" => Some(vp.safe_area_inset_left),
                _ => None,
            };
            match inset {
                // A positive finite inset wins over any fallback. A zero
                // (or negative/non-finite) inset counts as "not provided":
                // fallback if present, else `0px` (documented subset).
                Some(v) if v > 0.0 && v.is_finite() => out.push_str(&format_env_length(v)),
                Some(_) => match fallback {
                    Some(fb) => out.push_str(&expand_with(fb.trim(), map, stack, depth + 1, vp)?),
                    None => out.push_str("0px"),
                },
                // Unknown env() name: fallback, else substitution failure
                // (declaration dropped — the var() IACVT behavior).
                None => match fallback {
                    Some(fb) => out.push_str(&expand_with(fb.trim(), map, stack, depth + 1, vp)?),
                    None => return None,
                },
            }
            i = close + 1;
            prev = None;
        } else {
            let c = raw[i..].chars().next().unwrap();
            out.push(c);
            prev = Some(c);
            i += c.len_utf8();
        }
    }
    Some(out)
}

/// Formats a positive finite inset in CSS px (`47px`, `12.5px`).
fn format_env_length(v: f32) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}px", v as i64)
    } else {
        format!("{}px", v)
    }
}

/// Whether `value` satisfies a registered `syntax` string. See the module
/// docs for the exact recognized set and the universal fallback for
/// unrecognized/complex syntax strings.
fn syntax_validates(syntax: &str, value: &str) -> bool {
    let syntax = syntax.trim();
    if syntax.is_empty() {
        return true; // unrecognized -> universal acceptance (documented)
    }
    if syntax.contains('|') {
        let branches: Vec<&str> = syntax.split('|').map(str::trim).collect();
        if branches.iter().any(|b| simple_syntax(b).is_none()) {
            return true; // complex syntax outside the subset: universal
        }
        return branches.iter().any(|b| syntax_validates(b, value));
    }
    match simple_syntax(syntax) {
        Some(SimpleSyntax::Universal) => true,
        Some(kind) => validate_simple(kind, value),
        None => true, // unrecognized syntax string: universal (documented)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SimpleSyntax {
    Universal,
    Length,
    Color,
    Number,
}

fn simple_syntax(syntax: &str) -> Option<SimpleSyntax> {
    match syntax.trim() {
        "*" => Some(SimpleSyntax::Universal),
        "<length>" => Some(SimpleSyntax::Length),
        "<color>" => Some(SimpleSyntax::Color),
        "<number>" => Some(SimpleSyntax::Number),
        _ => None,
    }
}

/// Cheap single-token classification for the recognized syntaxes.
fn validate_simple(kind: SimpleSyntax, value: &str) -> bool {
    match kind {
        SimpleSyntax::Universal => true,
        SimpleSyntax::Color => {
            crate::values::parse_color(value).is_some()
                || significant_tokens(value)
                    .map(|toks| {
                        toks.len() == 1
                            && matches!(&toks[0], Token::Ident(n) if n.eq_ignore_ascii_case("currentcolor"))
                    })
                    .unwrap_or(false)
        }
        SimpleSyntax::Length => significant_tokens(value)
            .map(|toks| match toks.as_slice() {
                [Token::Dimension { unit, .. }] => matches!(
                    unit.to_ascii_lowercase().as_str(),
                    "px" | "em" | "rem"
                ),
                [Token::Number { value, .. }] => *value == 0.0,
                // A whole-value math function is length-ish; the real
                // validation happens in the math evaluator downstream.
                [Token::Function(name), .., Token::RParen] => matches!(
                    name.to_ascii_lowercase().as_str(),
                    "calc" | "min" | "max" | "clamp"
                ),
                _ => false,
            })
            .unwrap_or(false),
        SimpleSyntax::Number => significant_tokens(value)
            .map(|toks| matches!(toks.as_slice(), [Token::Number { .. }]))
            .unwrap_or(false),
    }
}

/// Tokenizes `value` and returns the significant (non-whitespace) tokens.
/// `None` when tokenization produced errors.
fn significant_tokens(raw: &str) -> Option<Vec<Token>> {
    let r = gudea_css::Tokenizer::tokenize(raw);
    if !r.errors.is_empty() {
        return None;
    }
    Some(
        r.tokens
            .into_iter()
            .map(|t| t.token)
            .filter(|t| !matches!(t, Token::Whitespace))
            .collect(),
    )
}

/// Byte-level case-insensitive test for `var(` at `i`.
fn is_var_at(bytes: &[u8], i: usize) -> bool {
    bytes.len() >= i + 4
        && bytes[i].eq_ignore_ascii_case(&b'v')
        && bytes[i + 1].eq_ignore_ascii_case(&b'a')
        && bytes[i + 2].eq_ignore_ascii_case(&b'r')
        && bytes[i + 3] == b'('
}

/// Byte-level case-insensitive test for `env(` at `i`.
fn is_env_at(bytes: &[u8], i: usize) -> bool {
    bytes.len() >= i + 4
        && bytes[i].eq_ignore_ascii_case(&b'e')
        && bytes[i + 1].eq_ignore_ascii_case(&b'n')
        && bytes[i + 2].eq_ignore_ascii_case(&b'v')
        && bytes[i + 3] == b'('
}

/// Byte index of the `)` matching the `(` at `open`, respecting nested
/// parentheses, quotes and backslash escapes.
fn matching_paren(s: &str, open: usize) -> Option<usize> {
    let b = s.as_bytes();
    if b.get(open) != Some(&b'(') {
        return None;
    }
    let mut depth = 1i32;
    let mut i = open + 1;
    let mut quote: Option<u8> = None;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' | b'\'' => quote = Some(c),
            b'\\' => {
                i += 2;
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Split the inside of `var(...)` at the first top-level comma.
fn split_fallback(inner: &str) -> (&str, Option<&str>) {
    let b = inner.as_bytes();
    let mut depth = 0i32;
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' | b'\'' => quote = Some(c),
            b'\\' => {
                i += 2;
                continue;
            }
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => return (&inner[..i], Some(&inner[i + 1..])),
            _ => {}
        }
        i += 1;
    }
    (inner, None)
}

fn valid_custom_name(name: &str) -> bool {
    name.starts_with("--") && name.len() > 2 && name.chars().all(is_ident_code_point)
}

fn lookup<'a>(map: &'a CustomEnv, name: &str) -> Option<&'a str> {
    map.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> CustomEnv {
        pairs
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect()
    }

    fn vp() -> Viewport {
        Viewport::default()
    }

    #[test]
    fn simple_and_nested_substitution() {
        let e = env(&[("--gap", "10px"), ("--double", "var(--gap)")]);
        assert_eq!(expand("var(--gap)", &e, vp()).as_deref(), Some("10px"));
        assert_eq!(
            expand("calc-unaware var(--double)", &e, vp()).as_deref(),
            Some("calc-unaware 10px")
        );
    }

    #[test]
    fn fallbacks_and_cycles() {
        let e = env(&[("--a", "var(--b)"), ("--b", "var(--a)")]);
        assert_eq!(
            expand("var(--missing, 5px)", &e, vp()).as_deref(),
            Some("5px")
        );
        assert_eq!(expand("var(--a, 7px)", &e, vp()).as_deref(), Some("7px"));
        assert_eq!(expand("var(--a)", &e, vp()), None);
    }

    #[test]
    fn var_only_at_ident_boundary() {
        let e = env(&[("--x", "1px")]);
        assert_eq!(expand("var(--x)", &e, vp()).as_deref(), Some("1px"));
        // Not a `var()` token because it is preceded by an ident char.
        assert_eq!(expand("xvar(--x)", &e, vp()).as_deref(), Some("xvar(--x)"));
    }

    #[test]
    fn env_insets_fallbacks_and_unknown_names() {
        let e = env(&[]);
        let mut inset = vp();
        inset.safe_area_inset_top = 47.0;
        inset.safe_area_inset_left = 12.5;
        assert_eq!(
            expand("env(safe-area-inset-top)", &e, inset).as_deref(),
            Some("47px")
        );
        assert_eq!(
            expand("env(safe-area-inset-left, 3px)", &e, inset).as_deref(),
            Some("12.5px"),
            "provided inset wins over fallback"
        );
        assert_eq!(
            expand("env(safe-area-inset-bottom, 3px)", &e, vp()).as_deref(),
            Some("3px"),
            "unset (0) inset uses the fallback"
        );
        assert_eq!(
            expand("env(safe-area-inset-bottom)", &e, vp()).as_deref(),
            Some("0px")
        );
        assert_eq!(
            expand("env(no-such-name, 9px)", &e, vp()).as_deref(),
            Some("9px")
        );
        assert_eq!(expand("env(no-such-name)", &e, vp()), None);
        // env() composes inside var() fallbacks (and vice versa).
        assert_eq!(
            expand("var(--missing, env(safe-area-inset-top))", &e, inset).as_deref(),
            Some("47px")
        );
        assert_eq!(
            expand("xenv(safe-area-inset-top)", &e, inset).as_deref(),
            Some("xenv(safe-area-inset-top)")
        );
    }

    #[test]
    fn syntax_validation_subset() {
        assert!(syntax_validates("*", "anything at all 1px"));
        assert!(syntax_validates("<length>", "10px"));
        assert!(syntax_validates("<length>", "0"));
        assert!(syntax_validates("<length>", "calc(1px + 2px)"));
        assert!(!syntax_validates("<length>", "red"));
        assert!(!syntax_validates("<length>", "10"));
        assert!(!syntax_validates("<length>", "10px 2px"));
        assert!(syntax_validates("<number>", "-2.5"));
        assert!(!syntax_validates("<number>", "2px"));
        assert!(syntax_validates("<color>", "red"));
        assert!(syntax_validates("<color>", "#ff0000"));
        assert!(syntax_validates("<color>", "rgb(1, 2, 3)"));
        assert!(syntax_validates("<color>", "currentcolor"));
        assert!(!syntax_validates("<color>", "10px"));
        assert!(syntax_validates("<length> | <number>", "3"));
        assert!(!syntax_validates("<length> | <number>", "red"));
        // Outside the recognized set: universal acceptance (documented).
        assert!(syntax_validates("<percentage>", "banana"));
        assert!(syntax_validates("<length>+", "banana"));
    }

    #[test]
    fn registry_last_registration_wins() {
        let sheet = gudea_css::parse_stylesheet(
            "@property --x { syntax: \"*\"; inherits: true; initial-value: a } \
             @property --x { syntax: \"<length>\"; inherits: false; initial-value: 1px }",
        )
        .stylesheet;
        let registry = build_registry(std::slice::from_ref(&sheet));
        assert_eq!(registry.len(), 1);
        assert_eq!(registry[0].syntax, "<length>");
        assert!(!registry[0].inherits);
        assert_eq!(registry[0].initial_value.as_deref(), Some("1px"));
    }

    fn reg(name: &str, syntax: &str, inherits: bool, initial: Option<&str>) -> RegisteredProperty {
        RegisteredProperty {
            name: name.into(),
            syntax: syntax.into(),
            inherits,
            initial_value: initial.map(|s| s.to_string()),
        }
    }

    fn lookup_env<'a>(e: &'a CustomEnv, name: &str) -> Option<&'a str> {
        e.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    #[test]
    fn registered_initial_applies_when_unset_and_non_inherited() {
        let registry = vec![reg("--gap", "<length>", false, Some("4px"))];
        let parent = build_env(&env(&[]), Vec::new(), &registry, vp());
        assert_eq!(lookup_env(&parent, "--gap"), Some("4px"));
        // A parent's own value does not reach a child when inherits:false.
        let parent2 = build_env(&env(&[("--gap", "9px")]), Vec::new(), &registry, vp());
        // (parent2's inherited env is filtered, so it also sees the initial)
        assert_eq!(lookup_env(&parent2, "--gap"), Some("4px"));
    }

    #[test]
    fn registered_inherits_true_keeps_parent_value() {
        let registry = vec![reg("--gap", "<length>", true, Some("4px"))];
        let parent = build_env(&env(&[("--gap", "9px")]), Vec::new(), &registry, vp());
        assert_eq!(lookup_env(&parent, "--gap"), Some("9px"));
    }

    #[test]
    fn registered_invalid_value_falls_back_to_initial() {
        let registry = vec![reg("--gap", "<length>", false, Some("4px"))];
        let own = vec![CustomDecl {
            name: "--gap".into(),
            raw: "banana",
            key: (0, 0, (0, 0, 0), 0),
        }];
        let e = build_env(&env(&[]), own, &registry, vp());
        assert_eq!(lookup_env(&e, "--gap"), Some("4px"));
    }
}
