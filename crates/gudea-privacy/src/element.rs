//! Element hiding: `example.com##.ad-banner` / `#@#`-style cosmetic filters.
//!
//! **Status: Implemented and tested** for the selector subset below.
//! This crate still does no DOM work: a caller supplies a small
//! [`Element`] description (tag, id, classes, and optionally ancestors) and
//! this module answers whether a selector matches it.
//! [`crate::matcher::RuleSet::check_element`] applies the same block/allow
//! precedence as network rules.
//!
//! # Supported grammar
//!
//! * `domain##selector` — hide a matching element on `domain` and its
//!   subdomains. Several comma-separated domains are allowed; an empty
//!   domain list (`##selector`) applies to every site.
//! * `domain#@#selector` — exception ("show") rule.
//! * A **compound selector** is `#id`, `.class`, a bare tag (`div`), `*` (any
//!   element), or a compound such as `div.banner.ad` / `#ads.big` (multiple
//!   classes are allowed and all must be present).
//! * A **complex selector** joins compounds with the descendant combinator
//!   (a space, e.g. `div.banner a`) or the child combinator (`>`, e.g.
//!   `div.content > .ad`). Combinators may be mixed and chained
//!   (`#app > div.ads span.icon`).
//! * A **selector list** is one or more complex selectors separated by commas
//!   (`div.ad,#banner, main > .promo`); any one matching is enough.
//! * An optional trailing `$important` gives the hide rule the same
//!   `$important` precedence it has for network rules. Other options are
//!   rejected with a per-rule parse error.
//!
//! Identifiers are ASCII letters/digits/`-`/`_`, compared ASCII
//! case-insensitively (HTML rules). Pseudo-classes, attribute selectors,
//! escaping, regex-based cosmetic filters and JS injection are **not
//! supported** and are reported as parse errors — never guessed at.
//!
//! [`parse_simple_selector`] deliberately parses a *single compound* only;
//! use [`parse_selector_list`] (as [`parse_element_selector`] does) for
//! combinators and comma lists. This keeps the two parsing levels separate.
//!
//! This is an independent subset, not an EasyList/uBO-compatible engine.

use crate::classify::parse_host;
use crate::matcher::host_matches;
use crate::regex::{self, Regex};

/// How a compound selector is connected to the compound before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Combinator {
    /// First (outermost) compound of a chain; no preceding compound.
    #[default]
    Root,
    /// Whitespace: the compound matches any descendant of the previous one.
    Descendant,
    /// `>`: the compound matches a direct child of the previous one.
    Child,
}

/// One compound selector (e.g. `#ads`, `.ad-banner`, `div.big.ad`).
///
/// `combinator` describes the relationship to the preceding compound in a
/// complex selector; it is [`Combinator::Root`] for a standalone compound.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SimpleSelector {
    /// Lower-cased tag name; `None` matches any tag.
    pub tag: Option<String>,
    /// Lower-cased `id`; `None` matches any id (including a missing one).
    pub id: Option<String>,
    /// Lower-cased class names; *all* must be present on the element.
    pub classes: Vec<String>,
    /// Relationship to the previous compound in a complex selector.
    pub combinator: Combinator,
    /// `:has-text(/regex/flags)` — the element's text must match the regex.
    /// A bare `/regex/flags` selector sets this field with no other tests.
    pub has_text: Option<Regex>,
    /// `:has(selector)` — a descendant (or direct child when the chain's
    /// first compound uses [`Combinator::Child`]) must match this chain.
    /// Nested pseudos and selector lists inside `:has()` are not supported.
    pub has: Option<Vec<SimpleSelector>>,
}

/// A parsed element-hiding rule body: domains plus one or more selectors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementSelector {
    /// Lower-cased domains; empty means "all sites".
    pub domains: Vec<String>,
    /// All compounds of all selector lists, concatenated in order.
    ///
    /// Use [`ElementSelector::groups`] to recover each comma-separated
    /// alternative as a contiguous `[start, end)` slice of this vector.
    pub selectors: Vec<SimpleSelector>,
    /// Half-open index ranges into `selectors`, one per comma-separated
    /// complex selector. Always non-empty for a successfully parsed rule.
    pub groups: Vec<(usize, usize)>,
}

impl ElementSelector {
    /// Canonical cosmetic-rule text: `domains##selector_list`. Re-parsing it
    /// yields an equivalent [`ElementSelector`].
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if !self.domains.is_empty() {
            out.push_str(&self.domains.join(","));
        }
        out.push_str("##");
        let alternatives: Vec<String> = self
            .groups
            .iter()
            .map(|&(start, end)| {
                self.selectors[start..end]
                    .iter()
                    .enumerate()
                    .map(|(i, selector)| {
                        let mut part = String::new();
                        if i > 0 {
                            match selector.combinator {
                                Combinator::Child => part.push_str(" > "),
                                Combinator::Descendant | Combinator::Root => part.push(' '),
                            }
                        }
                        part.push_str(&compound_text(selector));
                        part
                    })
                    .collect::<String>()
            })
            .collect();
        out.push_str(&alternatives.join(","));
        out
    }
}

fn compound_text(selector: &SimpleSelector) -> String {
    let mut out = String::new();
    if let Some(tag) = &selector.tag {
        out.push_str(tag);
    }
    if let Some(id) = &selector.id {
        out.push('#');
        out.push_str(id);
    }
    for class in &selector.classes {
        out.push('.');
        out.push_str(class);
    }
    if let Some(re) = &selector.has_text {
        let only_test = selector.tag.is_none()
            && selector.id.is_none()
            && selector.classes.is_empty()
            && selector.has.is_none();
        if only_test {
            out.push('/');
            out.push_str(re.source());
            out.push('/');
            out.push_str(re.flags());
        } else {
            out.push_str(":has-text(/");
            out.push_str(re.source());
            out.push('/');
            out.push_str(re.flags());
            out.push(')');
        }
    }
    if let Some(chain) = &selector.has {
        out.push_str(":has(");
        if chain
            .first()
            .is_some_and(|c| c.combinator == Combinator::Child)
        {
            out.push_str("> ");
        }
        for (i, compound) in chain.iter().enumerate() {
            if i > 0 {
                match compound.combinator {
                    Combinator::Child => out.push_str(" > "),
                    Combinator::Descendant | Combinator::Root => out.push(' '),
                }
            }
            out.push_str(&compound_text(compound));
        }
        out.push(')');
    }
    out
}

/// The minimal description of an element a caller wants to test.
///
/// `ancestors` is ordered nearest-first (parent, grandparent, …). It is empty
/// for the simple tag/id/classes use case; supply it via
/// [`Element::with_ancestors`] to evaluate descendant/child combinators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Element<'a> {
    pub tag: &'a str,
    pub id: Option<&'a str>,
    pub classes: &'a [&'a str],
    /// Ancestor elements, nearest first. Empty when unknown.
    pub ancestors: &'a [Element<'a>],
    /// Direct child elements. Used by `:has()`; empty when unknown.
    pub children: &'a [Element<'a>],
    /// Text content of this element. Used by `:has-text()`; empty when the
    /// caller does not supply text (in which case such filters never match).
    pub text: &'a str,
}

impl<'a> Element<'a> {
    /// Build an element description with no ancestor information.
    pub fn new(tag: &'a str, id: Option<&'a str>, classes: &'a [&'a str]) -> Self {
        Element {
            tag,
            id,
            classes,
            ancestors: &[],
            children: &[],
            text: "",
        }
    }

    /// Build an element description with its ancestor chain (nearest first).
    /// Descendant/child combinators are checked against these ancestors;
    /// simple (single-compound) selectors ignore them.
    pub fn with_ancestors(
        tag: &'a str,
        id: Option<&'a str>,
        classes: &'a [&'a str],
        ancestors: &'a [Element<'a>],
    ) -> Self {
        Element {
            tag,
            id,
            classes,
            ancestors,
            children: &[],
            text: "",
        }
    }

    /// Attach direct children for `:has()` matching.
    pub fn with_children(mut self, children: &'a [Element<'a>]) -> Self {
        self.children = children;
        self
    }

    /// Attach text content for `:has-text()` matching.
    pub fn with_text(mut self, text: &'a str) -> Self {
        self.text = text;
        self
    }

    /// Does this element match a single compound selector? All comparisons
    /// are ASCII case-insensitive, as HTML tag/id/class values are.
    pub fn matches(&self, selector: &SimpleSelector) -> bool {
        if let Some(tag) = &selector.tag {
            if !tag.eq_ignore_ascii_case(self.tag) {
                return false;
            }
        }
        if let Some(id) = &selector.id {
            if !self
                .id
                .is_some_and(|actual| actual.eq_ignore_ascii_case(id))
            {
                return false;
            }
        }
        if !selector.classes.iter().all(|wanted| {
            self.classes
                .iter()
                .any(|actual| actual.eq_ignore_ascii_case(wanted))
        }) {
            return false;
        }
        if let Some(re) = &selector.has_text {
            if re.find(self.text, 0).is_none() {
                return false;
            }
        }
        if let Some(chain) = &selector.has {
            if !matches_has_chain(chain, self) {
                return false;
            }
        }
        true
    }

    /// Does this element match a whole complex-selector chain?
    pub fn matches_chain(&self, chain: &[SimpleSelector]) -> bool {
        matches_selector_chain(chain, self)
    }
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn valid_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_ident_char)
}

/// Parse one **compound** selector (e.g. `#ads`, `.ad-banner`, `div.big.ad`).
///
/// Combinators and commas are rejected here on purpose; use
/// [`parse_selector_list`] for complex selectors and selector lists.
pub fn parse_simple_selector(src: &str) -> Result<SimpleSelector, String> {
    let src = src.trim();
    if src.is_empty() {
        return Err("empty element selector".to_string());
    }
    if src == "*" {
        return Ok(SimpleSelector::default());
    }
    // Bare regex shorthand: `/re/i` is `*:has-text(/re/i)`.
    if src.starts_with('/') {
        let (source, flags, tail) =
            regex::split_literal(src).ok_or_else(|| format!("invalid regex selector '{}'", src))?;
        if !tail.is_empty() {
            return Err(format!("invalid regex selector '{}'", src));
        }
        return Ok(SimpleSelector {
            has_text: Some(Regex::parse_with_flags(source, flags)?),
            ..SimpleSelector::default()
        });
    }

    let mut selector = SimpleSelector::default();
    let mut rest = src;
    if rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        let end = rest.find(|c: char| !is_ident_char(c)).unwrap_or(rest.len());
        selector.tag = Some(rest[..end].to_ascii_lowercase());
        rest = &rest[end..];
    }
    while !rest.is_empty() {
        let kind = rest.as_bytes()[0];
        if kind == b':' {
            let after = &rest[1..];
            let end = after
                .find(|c: char| !is_ident_char(c))
                .unwrap_or(after.len());
            let name = &after[..end];
            let mut tail = &after[end..];
            if name.is_empty() {
                return Err(format!("missing pseudo-class name in '{}'", src));
            }
            match name {
                "has-text" | "has" => {
                    if !tail.starts_with('(') {
                        return Err(format!("':{}' expects a '(…)' argument", name));
                    }
                    let (arg, remaining) = extract_paren_arg(&tail[1..])?;
                    tail = remaining;
                    if name == "has-text" {
                        let arg = arg.trim();
                        let (source, flags, extra) = regex::split_literal(arg)
                            .ok_or("':has-text()' expects a /regex/flags argument".to_string())?;
                        if !extra.trim().is_empty() {
                            return Err(
                                "':has-text()' expects a single /regex/flags argument".into()
                            );
                        }
                        selector.has_text = Some(Regex::parse_with_flags(source, flags)?);
                    } else {
                        let mut arg = arg.trim();
                        if arg.contains(',') {
                            return Err("selector lists inside ':has()' are not supported".into());
                        }
                        let leading_child = arg.starts_with('>');
                        if leading_child {
                            arg = arg[1..].trim_start();
                        }
                        let mut chain = parse_complex_selector(arg)?;
                        if chain
                            .iter()
                            .any(|s| s.has_text.is_some() || s.has.is_some())
                        {
                            return Err(
                                "nested pseudo-classes inside ':has()' are not supported".into()
                            );
                        }
                        if leading_child {
                            if let Some(first) = chain.first_mut() {
                                first.combinator = Combinator::Child;
                            }
                        }
                        selector.has = Some(chain);
                    }
                }
                _ => {
                    return Err(format!(
                        "unsupported element selector pseudo-class ':{}'",
                        name
                    ))
                }
            }
            rest = tail;
            continue;
        }
        let after = &rest[1..];
        let end = after
            .find(|c: char| !is_ident_char(c))
            .unwrap_or(after.len());
        let ident = &after[..end];
        if !valid_ident(ident) {
            return Err(format!("invalid identifier in element selector '{}'", src));
        }
        match kind {
            b'#' => selector.id = Some(ident.to_ascii_lowercase()),
            b'.' => selector.classes.push(ident.to_ascii_lowercase()),
            _ => {
                return Err(format!(
                    "unsupported element selector syntax near '{}'",
                    rest
                ))
            }
        }
        rest = &after[end..];
    }
    if selector.tag.is_none()
        && selector.id.is_none()
        && selector.classes.is_empty()
        && selector.has_text.is_none()
        && selector.has.is_none()
    {
        return Err("empty element selector".to_string());
    }
    Ok(selector)
}

/// Return `(argument, remainder)` for a `(…)` pseudo-class argument beginning
/// just after the opening parenthesis. Regex literals and nested parentheses
/// are skipped so `)` inside `/a)b/` does not end the argument.
fn extract_paren_arg(src: &str) -> Result<(&str, &str), String> {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut depth = 1usize;
    let mut in_class = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'/' if !in_class => {
                if let Some(end) = regex::skip_literal_end(src, i) {
                    i = end;
                    continue;
                }
            }
            b'[' => in_class = true,
            b']' => in_class = false,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok((&src[..i], &src[i + 1..]));
                }
            }
            _ => {}
        }
        i += 1;
    }
    Err("unclosed '(' in pseudo-class".into())
}

/// Parse one complex selector: compounds joined by ` ` (descendant) or `>`
/// (child). The result is ordered outermost compound first.
fn flush_pending_space(
    current: &mut String,
    compounds: &mut Vec<String>,
    combinators: &mut Vec<Combinator>,
    pending: &mut bool,
) {
    if *pending && !current.is_empty() {
        compounds.push(std::mem::take(current).trim().to_string());
        combinators.push(Combinator::Descendant);
        *pending = false;
    }
}

fn parse_complex_selector(src: &str) -> Result<Vec<SimpleSelector>, String> {
    let src = src.trim();
    if src.is_empty() {
        return Err("empty element selector".to_string());
    }
    let mut compounds: Vec<String> = Vec::new();
    let mut combinators: Vec<Combinator> = Vec::new();
    let mut current = String::new();
    let mut pending_space = false;
    let mut paren_depth = 0usize;
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let c = src[i..].chars().next().unwrap();
        let clen = c.len_utf8();
        // A regex literal may contain whitespace, `>` and `)` — consume it
        // whole before looking for combinators.
        if c == '/' {
            if let Some(end) = regex::skip_literal_end(src, i) {
                flush_pending_space(
                    &mut current,
                    &mut compounds,
                    &mut combinators,
                    &mut pending_space,
                );
                current.push_str(&src[i..end]);
                i = end;
                continue;
            }
        }
        match c {
            '\\' => {
                flush_pending_space(
                    &mut current,
                    &mut compounds,
                    &mut combinators,
                    &mut pending_space,
                );
                current.push(c);
                i += clen;
                if i < bytes.len() {
                    let next = src[i..].chars().next().unwrap();
                    current.push(next);
                    i += next.len_utf8();
                }
                continue;
            }
            '(' => {
                paren_depth += 1;
                current.push(c);
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                current.push(c);
            }
            '>' if paren_depth == 0 => {
                if current.trim().is_empty() {
                    return Err(format!("missing selector before '>' in '{}'", src));
                }
                compounds.push(std::mem::take(&mut current).trim().to_string());
                combinators.push(Combinator::Child);
                pending_space = false;
            }
            c if c.is_whitespace() && paren_depth == 0 => {
                if !current.is_empty() {
                    pending_space = true;
                }
            }
            _ => {
                flush_pending_space(
                    &mut current,
                    &mut compounds,
                    &mut combinators,
                    &mut pending_space,
                );
                current.push(c);
            }
        }
        i += clen;
    }
    if !current.trim().is_empty() {
        compounds.push(current.trim().to_string());
    }
    if compounds.is_empty() || combinators.len() + 1 != compounds.len() {
        return Err(format!("malformed selector chain '{}'", src));
    }
    let mut out = Vec::with_capacity(compounds.len());
    for (idx, compound) in compounds.iter().enumerate() {
        let mut selector = parse_simple_selector(compound)?;
        selector.combinator = if idx == 0 {
            Combinator::Root
        } else {
            combinators[idx - 1]
        };
        out.push(selector);
    }
    Ok(out)
}

/// Parse a comma-separated selector list. Each comma-separated alternative is
/// a complex selector; any one of them matching is sufficient.
pub fn parse_selector_list(src: &str) -> Result<Vec<SimpleSelector>, String> {
    parse_selector_list_with_groups(src).map(|(selectors, _)| selectors)
}

/// The flat compound vector and the half-open ranges of each
/// comma-separated alternative in a selector list.
type SelectorGroups = (Vec<SimpleSelector>, Vec<(usize, usize)>);

/// Parse the body of an element-hiding rule, returning the flat compound
/// vector and the half-open ranges of each comma-separated alternative.
fn parse_selector_list_with_groups(src: &str) -> Result<SelectorGroups, String> {
    let mut out = Vec::new();
    let mut groups = Vec::new();
    for part in src.split(',') {
        let chain = parse_complex_selector(part)?;
        let start = out.len();
        let end = start + chain.len();
        out.extend(chain);
        groups.push((start, end));
    }
    if out.is_empty() {
        return Err("empty element selector list".to_string());
    }
    Ok((out, groups))
}

/// Parse the body of an element-hiding rule.
///
/// `domain_src` is everything before `##` / `#@#` (`None` for all sites).
pub fn parse_element_selector(
    domain_src: Option<&str>,
    selector_src: &str,
) -> Result<ElementSelector, String> {
    let mut domains = Vec::new();
    if let Some(src) = domain_src {
        let src = src.trim();
        if !src.is_empty() {
            for raw in src.split(',') {
                let host = raw.trim().to_ascii_lowercase();
                if host.is_empty()
                    || !host
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
                {
                    return Err(format!("invalid domain '{}' in element-hiding rule", raw));
                }
                domains.push(host);
            }
        }
    }
    let (selectors, groups) = parse_selector_list_with_groups(selector_src)?;
    Ok(ElementSelector {
        domains,
        selectors,
        groups,
    })
}

/// Search depth limit for `:has()` descendant walks. Callers supply a tree,
/// but a defensive bound keeps a malformed (cyclic) description from looping.
const MAX_DESCENT: usize = 64;

/// Does `:has(chain)` hold for `element`?
///
/// A leading [`Combinator::Child`] on the chain means "direct child"; any
/// other leading combinator means "any descendant". The walk uses the
/// `children` supplied by the caller; for a multi-compound chain the
/// candidate's own `ancestors` resolve the remaining combinators.
fn matches_has_chain(chain: &[SimpleSelector], element: &Element<'_>) -> bool {
    let direct_only = chain
        .first()
        .is_some_and(|first| first.combinator == Combinator::Child);
    fn visit(
        chain: &[SimpleSelector],
        node: &Element<'_>,
        direct_only: bool,
        depth: usize,
    ) -> bool {
        for child in node.children {
            let mut normalized: Vec<SimpleSelector> = chain.to_vec();
            if let Some(first) = normalized.first_mut() {
                first.combinator = Combinator::Root;
            }
            if matches_selector_chain(&normalized, child) {
                return true;
            }
            if !direct_only && depth < MAX_DESCENT && visit(chain, child, direct_only, depth + 1) {
                return true;
            }
        }
        false
    }
    visit(chain, element, direct_only, 0)
}

/// Does `chain` (outermost compound first) match `element` and its ancestors?
pub fn matches_selector_chain(chain: &[SimpleSelector], element: &Element<'_>) -> bool {
    let Some((last, prefix)) = chain.split_last() else {
        return false;
    };
    if !element.matches(last) {
        return false;
    }
    if prefix.is_empty() {
        return true;
    }
    match last.combinator {
        Combinator::Root => false,
        Combinator::Child => element
            .ancestors
            .first()
            .is_some_and(|parent| matches_selector_chain(prefix, parent)),
        Combinator::Descendant => element
            .ancestors
            .iter()
            .any(|ancestor| matches_selector_chain(prefix, ancestor)),
    }
}

/// Does a parsed element rule apply to `url` and match `element`?
pub fn element_rule_matches(rule: &ElementSelector, url: &str, element: &Element<'_>) -> bool {
    if !rule.domains.is_empty() {
        let host = parse_host(url).unwrap_or("").to_ascii_lowercase();
        if !rule
            .domains
            .iter()
            .any(|domain| host_matches(&host, domain))
        {
            return false;
        }
    }
    rule.groups
        .iter()
        .any(|&(start, end)| matches_selector_chain(&rule.selectors[start..end], element))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(domain: Option<&str>, selector: &str) -> ElementSelector {
        parse_element_selector(domain, selector).unwrap()
    }

    fn chain(selector: &str) -> Vec<SimpleSelector> {
        parse_selector_list(selector).unwrap()
    }

    #[test]
    fn parses_class_id_tag_and_universal_selectors() {
        assert_eq!(
            rule(Some("example.com"), ".ad-banner").selectors,
            vec![SimpleSelector {
                classes: vec!["ad-banner".to_string()],
                ..Default::default()
            }]
        );
        assert_eq!(rule(None, "#ads").selectors[0].id.as_deref(), Some("ads"));
        assert_eq!(rule(None, "DIV").selectors[0].tag.as_deref(), Some("div"));
        assert_eq!(rule(None, "*").selectors, vec![SimpleSelector::default()]);
    }

    #[test]
    fn parses_compound_and_multiple_selectors() {
        let r = rule(Some("a.com,b.com"), "div.banner.ad,#ads.big,.tiny");
        assert_eq!(r.domains, vec!["a.com", "b.com"]);
        assert_eq!(r.selectors.len(), 3);
        assert_eq!(r.selectors[0].tag.as_deref(), Some("div"));
        assert_eq!(r.selectors[0].classes, vec!["banner", "ad"]);
        assert_eq!(r.selectors[1].id.as_deref(), Some("ads"));
        assert_eq!(r.selectors[1].classes, vec!["big"]);
        assert_eq!(r.groups, vec![(0, 1), (1, 2), (2, 3)]);
    }

    #[test]
    fn malformed_selectors_are_rejected() {
        for bad in [
            "",
            ".",
            "#",
            "div > span",
            "a:hover",
            "a[href]",
            ".a$b",
            "##",
        ] {
            assert!(
                parse_simple_selector(bad).is_err(),
                "expected an error for {bad:?}"
            );
        }
        assert!(parse_selector_list(".ok,").is_err());
        assert!(parse_element_selector(Some("bad host!"), ".ad").is_err());
        assert!(parse_element_selector(Some("a.com,"), ".ad").is_err());
    }

    #[test]
    fn element_matches_id_class_tag_and_case() {
        let classes = ["Banner", "AD"];
        let e = Element::new("DIV", Some("Ads"), &classes);
        assert!(e.matches(&rule(None, "div#ads.banner").selectors[0]));
        assert!(e.matches(&rule(None, "#ADS").selectors[0]));
        assert!(e.matches(&rule(None, ".ad").selectors[0]));
        assert!(e.matches(&rule(None, "*").selectors[0]));
        assert!(!e.matches(&rule(None, "span").selectors[0]));
        assert!(!e.matches(&rule(None, "#other").selectors[0]));
        assert!(!e.matches(&rule(None, ".missing").selectors[0]));
    }

    #[test]
    fn every_class_of_a_compound_selector_must_be_present() {
        let classes = ["one"];
        let e = Element::new("div", None, &classes);
        assert!(!e.matches(&rule(None, ".one.two").selectors[0]));
        let classes = ["one", "two"];
        let e = Element::new("div", None, &classes);
        assert!(e.matches(&rule(None, ".two.one").selectors[0]));
    }

    #[test]
    fn domain_restriction_matches_exact_and_subdomains() {
        let r = rule(Some("example.com"), ".ad");
        let banner = Element::new("div", None, &["ad"]);
        assert!(element_rule_matches(&r, "https://example.com/a", &banner));
        assert!(element_rule_matches(
            &r,
            "https://www.example.com/a",
            &banner
        ));
        assert!(!element_rule_matches(
            &r,
            "https://example.company/a",
            &banner
        ));
        assert!(!element_rule_matches(&r, "https://other.test/a", &banner));
    }

    #[test]
    fn rule_without_domain_applies_to_any_site() {
        let r = rule(None, "#ads");
        let ads = Element::new("div", Some("ads"), &[]);
        assert!(element_rule_matches(&r, "https://any.test/", &ads));
        assert!(element_rule_matches(&r, "https://other.test/", &ads));
    }

    #[test]
    fn selector_list_matches_any_alternative() {
        let r = rule(None, "#ads,.banner");
        let banner = Element::new("div", None, &["banner"]);
        let ads = Element::new("div", Some("ads"), &[]);
        let plain = Element::new("div", None, &[]);
        assert!(element_rule_matches(&r, "https://x.test/", &banner));
        assert!(element_rule_matches(&r, "https://x.test/", &ads));
        assert!(!element_rule_matches(&r, "https://x.test/", &plain));
    }

    // ----- New coverage: combinators, groups, ancestors -----

    #[test]
    fn descendant_combinator_tokenizes() {
        let c = chain("div.banner a");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].tag.as_deref(), Some("div"));
        assert_eq!(c[0].classes, vec!["banner"]);
        assert_eq!(c[0].combinator, Combinator::Root);
        assert_eq!(c[1].tag.as_deref(), Some("a"));
        assert_eq!(c[1].combinator, Combinator::Descendant);
    }

    #[test]
    fn child_combinator_tokenizes_with_optional_spaces() {
        for src in [
            "div.content>.ad",
            "div.content > .ad",
            "div.content  >  .ad",
        ] {
            let c = chain(src);
            assert_eq!(c.len(), 2, "{src}");
            assert_eq!(c[1].combinator, Combinator::Child, "{src}");
            assert_eq!(c[1].classes, vec!["ad"]);
        }
    }

    #[test]
    fn mixed_and_chained_combinators_tokenize() {
        let c = chain("#app > div.ads span.icon");
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].id.as_deref(), Some("app"));
        assert_eq!(c[1].combinator, Combinator::Child);
        assert_eq!(c[1].classes, vec!["ads"]);
        assert_eq!(c[2].combinator, Combinator::Descendant);
        assert_eq!(c[2].tag.as_deref(), Some("span"));
        assert_eq!(c[2].classes, vec!["icon"]);
    }

    #[test]
    fn child_combinator_requires_an_immediate_parent() {
        let r = rule(None, "div.content > .ad");
        let parent = Element::new("div", None, &["content"]);
        let grandparent = Element::new("body", None, &[]);
        let ancestors = [parent, grandparent];
        let child = Element::with_ancestors("span", None, &["ad"], &ancestors);
        assert!(element_rule_matches(&r, "https://x.test/", &child));

        // A non-matching immediate parent must not be skipped even if a
        // grandparent would satisfy the left-hand compound.
        let wrong_parent = Element::new("section", None, &[]);
        let ancestors = [wrong_parent, grandparent];
        let child = Element::with_ancestors("span", None, &["ad"], &ancestors);
        assert!(!element_rule_matches(&r, "https://x.test/", &child));

        // No ancestors at all cannot satisfy a child combinator.
        let lone = Element::new("span", None, &["ad"]);
        assert!(!element_rule_matches(&r, "https://x.test/", &lone));
    }

    #[test]
    fn descendant_combinator_accepts_any_ancestor() {
        let r = rule(None, "#app .ad");
        let app = Element::new("div", Some("app"), &[]);
        let middle = Element::new("section", None, &[]);
        let ancestors = [middle, app];
        let target = Element::with_ancestors("span", None, &["ad"], &ancestors);
        assert!(element_rule_matches(&r, "https://x.test/", &target));
    }

    #[test]
    fn descendant_combinator_requires_an_ancestor() {
        let r = rule(None, "#app .ad");
        let target = Element::new("span", None, &["ad"]);
        assert!(!element_rule_matches(&r, "https://x.test/", &target));
    }

    #[test]
    fn mixed_chain_matches_only_with_correct_ancestry() {
        // DOM: #app > div.ads > section > span.icon
        let r = rule(None, "#app > div.ads span.icon");
        let app = Element::new("div", Some("app"), &[]);
        let ads_parents = [app];
        let ads = Element::with_ancestors("div", None, &["ads"], &ads_parents);
        let wrapper_parents = [ads];
        let wrapper = Element::with_ancestors("section", None, &[], &wrapper_parents);
        let ancestors = [wrapper, ads];
        let target = Element::with_ancestors("span", None, &["icon"], &ancestors);
        assert!(element_rule_matches(&r, "https://x.test/", &target));

        // DOM: #app > section > div.ads > span.icon — the `> div.ads` link is
        // a direct-child link, so the intervening section breaks it.
        let wrapper_parents = [app];
        let wrapper = Element::with_ancestors("section", None, &[], &wrapper_parents);
        let ads_parents = [wrapper];
        let ads = Element::with_ancestors("div", None, &["ads"], &ads_parents);
        let ancestors = [ads, wrapper];
        let target = Element::with_ancestors("span", None, &["icon"], &ancestors);
        assert!(!element_rule_matches(&r, "https://x.test/", &target));
    }

    #[test]
    fn comma_list_of_complex_selectors_keeps_alternatives_separate() {
        let r = rule(None, "div.ad, #app > .ad, .banner");
        assert_eq!(r.groups, vec![(0, 1), (1, 3), (3, 4)]);
        // First alternative: simple compound.
        let plain = Element::new("div", None, &["ad"]);
        assert!(element_rule_matches(&r, "https://x.test/", &plain));
        // Second alternative: child chain; no ancestors => no match here.
        let app = Element::new("div", Some("app"), &[]);
        let ancestors = [app];
        let child = Element::with_ancestors("span", None, &["ad"], &ancestors);
        assert!(element_rule_matches(&r, "https://x.test/", &child));
        // Third alternative: single class.
        let banner = Element::new("p", None, &["banner"]);
        assert!(element_rule_matches(&r, "https://x.test/", &banner));
        assert!(!element_rule_matches(
            &r,
            "https://x.test/",
            &Element::new("p", None, &[])
        ));
    }

    #[test]
    fn malformed_combinator_chains_are_rejected() {
        for bad in [
            "> .ad",
            "div >",
            "div >> span",
            "div > > span",
            "div,",
            ",div",
            "div #ad >",
        ] {
            assert!(
                parse_selector_list(bad).is_err(),
                "expected an error for {bad:?}"
            );
        }
    }

    #[test]
    fn combinator_rules_respect_domain_restriction() {
        let r = rule(Some("example.com"), "div.content > .ad");
        let parent = Element::new("div", None, &["content"]);
        let ancestors = [parent];
        let target = Element::with_ancestors("span", None, &["ad"], &ancestors);
        assert!(element_rule_matches(
            &r,
            "https://www.example.com/p",
            &target
        ));
        assert!(!element_rule_matches(&r, "https://other.test/p", &target));
    }
}
