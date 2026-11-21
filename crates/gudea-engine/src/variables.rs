//! CSS custom properties (`--name: value`) and `var()` substitution.
//!
//! `gudea-css` already preserves `--name` declarations verbatim in the AST;
//! this module performs the *computed-value time* work:
//!
//! 1. [`build_env`] collects the winning custom property declarations for an
//!    element (same cascade priority as normal properties), merges them over
//!    the parent's already-resolved environment (custom properties inherit),
//!    and resolves each custom property's own `var()` references with cycle
//!    detection.
//! 2. [`expand`] substitutes `var(--name)` / `var(--name, fallback)` in
//!    declaration values before the normal value parser sees them.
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

use std::collections::HashSet;

use gudea_css::token::is_ident_code_point;

use crate::cascade::CustomDecl;

/// Resolved custom properties of one element: `(name, value)` in
/// declaration-ish order. Values contain no `var()` after [`build_env`].
pub(crate) type CustomEnv = Vec<(String, String)>;

const MAX_DEPTH: usize = 64;

/// Build the resolved custom-property environment for an element.
///
/// `inherited` is the parent's resolved environment. `own` must be the
/// element's own custom declarations sorted in descending cascade priority;
/// the first declaration of a given name wins, and any own declaration beats
/// the inherited value of that name.
pub(crate) fn build_env<'a>(inherited: &CustomEnv, own: Vec<CustomDecl<'a>>) -> CustomEnv {
    // 1. Merge raw values: inherited first, then the highest-priority own
    //    declaration of each name overrides it.
    let mut raw: CustomEnv = inherited.clone();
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

    // 2. Resolve every custom property value once, in the merged context.
    //    Cyclic / unresolvable values are dropped (documented).
    let mut resolved: CustomEnv = Vec::with_capacity(raw.len());
    for (name, value) in &raw {
        let mut stack = vec![name.clone()];
        if let Some(v) = expand_with(value, &raw, &mut stack, 0) {
            resolved.push((name.clone(), v));
        }
    }
    resolved
}

/// Expand every `var()` in a raw declaration value using a resolved
/// environment. `None` means the substitution failed (the declaration must
/// be dropped).
pub(crate) fn expand(raw: &str, env: &CustomEnv) -> Option<String> {
    expand_with(raw, env, &mut Vec::new(), 0)
}

/// Core substitution routine. `map` may still contain `var()` (used while
/// resolving custom properties); `stack` holds the names currently being
/// resolved, for cycle detection.
fn expand_with(
    raw: &str,
    map: &CustomEnv,
    stack: &mut Vec<String>,
    depth: usize,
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
                let resolved = expand_with(v, map, stack, depth + 1);
                stack.pop();
                resolved
            });
            match value {
                Some(v) => out.push_str(&v),
                None => match fallback {
                    // CSS strips whitespace around the fallback text.
                    Some(fb) => out.push_str(&expand_with(fb.trim(), map, stack, depth + 1)?),
                    None => return None, // undefined variable, no fallback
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

/// Byte-level case-insensitive test for `var(` at `i`.
fn is_var_at(bytes: &[u8], i: usize) -> bool {
    bytes.len() >= i + 4
        && bytes[i].eq_ignore_ascii_case(&b'v')
        && bytes[i + 1].eq_ignore_ascii_case(&b'a')
        && bytes[i + 2].eq_ignore_ascii_case(&b'r')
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

    #[test]
    fn simple_and_nested_substitution() {
        let e = env(&[("--gap", "10px"), ("--double", "var(--gap)")]);
        assert_eq!(expand("var(--gap)", &e).as_deref(), Some("10px"));
        assert_eq!(
            expand("calc-unaware var(--double)", &e).as_deref(),
            Some("calc-unaware 10px")
        );
    }

    #[test]
    fn fallbacks_and_cycles() {
        let e = env(&[("--a", "var(--b)"), ("--b", "var(--a)")]);
        assert_eq!(expand("var(--missing, 5px)", &e).as_deref(), Some("5px"));
        assert_eq!(expand("var(--a, 7px)", &e).as_deref(), Some("7px"));
        assert_eq!(expand("var(--a)", &e), None);
    }

    #[test]
    fn var_only_at_ident_boundary() {
        let e = env(&[("--x", "1px")]);
        assert_eq!(expand("var(--x)", &e).as_deref(), Some("1px"));
        // Not a `var()` token because it is preceded by an ident char.
        assert_eq!(expand("xvar(--x)", &e).as_deref(), Some("xvar(--x)"));
    }
}
