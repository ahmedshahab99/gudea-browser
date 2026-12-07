//! Selector matching against [`gudea_dom`] document trees.
//!
//! Matching follows the `gudea-css` selector AST ([`gudea_css::selector`]):
//! complex selectors are matched right-to-left across the **element** tree.
//!
//! # Semantics implemented
//!
//! - Combinators operate on the element tree: descendant (whitespace),
//!   child (`>`), next-sibling (`+`) and later-sibling (`~`) — text and
//!   comment nodes never break or satisfy a combinator (Selectors 4
//!   "sibling elements" semantics) — **Implemented and tested**.
//! - Type selectors (ASCII case-insensitive tag match), universal `*`,
//!   `#id` (case-sensitive), `.class` (whitespace-token match),
//!   `[attr]` with `=` `~=` `|=` `^=` `$=` `*=` and `i`/`s` flags —
//!   **Implemented and tested**.
//! - Selector lists (`,`): any complex selector matching suffices —
//!   **Implemented and tested**.
//! - Pseudo-classes `:root :first-child :last-child :only-child
//!   :first-of-type :last-of-type :empty :not() :is() :where()
//!   :nth-child(an+b [of S]) :nth-of-type(an+b) :has()` really matched
//!   against the DOM — **Implemented and tested**. `:empty` follows
//!   Selectors 4: element children and non-whitespace text children make an
//!   element non-empty; comments and doctypes do not. `:has()` evaluates its
//!   relative selectors forward (leading `> + ~` or implicit descendant).
//! - Structural pseudo-classes count **element** siblings only (per
//!   Selectors 4); the root element is the first/last/only element child of
//!   the document node.
//!
//! # Documented limitations (never faked)
//!
//! - Dynamic pseudo-classes (`:hover :focus :active :visited :link
//!   :enabled :disabled :checked`) **never match**: GUDEA has no
//!   interaction/element-state tracking yet — **Planned**.
//! - Pseudo-elements (`::before ::after ::placeholder ::selection
//!   ::marker`) **never match an element** — a selector containing one is
//!   unmatched (pseudo-element box generation is **Planned**).
//! - Namespace prefixes are parsed by `gudea-css` but no namespace URI
//!   resolution exists; during matching every namespace prefix
//!   (`ns|tag`, `|tag`, `*|tag`) is treated as matching any element —
//!   **Planned**.
//! - Attribute names are matched ASCII case-insensitively (HTML-style);
//!   attribute *values* are matched case-sensitively unless the `i` flag
//!   is given (the XML/SVG attribute-specific default case-sensitivity
//!   table is **Planned**).

use gudea_css::{
    AttrOp, CaseFlag, Combinator, CompoundSelector, PseudoClass, RelativeSelector,
    RelativeSelectorList, Selector, SelectorList, SimpleSelector,
};
use gudea_dom::{Document, NodeData, NodeId};

/// Matches a comma-separated selector list against an element.
///
/// Returns `true` when any selector in the list matches. Non-element nodes
/// never match.
pub fn matches_selector_list(doc: &Document, id: NodeId, list: &SelectorList) -> bool {
    list.iter().any(|sel| matches_selector(doc, id, sel))
}

/// Matches one complex selector against an element.
///
/// Non-element nodes never match. Selectors containing a pseudo-element
/// never match (see module docs).
pub fn matches_selector(doc: &Document, id: NodeId, sel: &Selector) -> bool {
    if !is_element(doc, id) {
        return false;
    }
    let compounds: Vec<&CompoundSelector> = std::iter::once(&sel.first)
        .chain(sel.rest.iter().map(|(_, c)| c))
        .collect();
    let combinators: Vec<Combinator> = sel.rest.iter().map(|(k, _)| *k).collect();
    match_tail(doc, id, &compounds, &combinators, compounds.len() - 1)
}

/// True when `id` is an element node of `doc`.
pub(crate) fn is_element(doc: &Document, id: NodeId) -> bool {
    matches!(doc.data(id), Some(NodeData::Element { .. }))
}

/// Matches compounds `0..=i` where `i` is anchored at `id`.
fn match_tail(
    doc: &Document,
    id: NodeId,
    compounds: &[&CompoundSelector],
    combinators: &[Combinator],
    i: usize,
) -> bool {
    if !match_compound(doc, id, compounds[i]) {
        return false;
    }
    if i == 0 {
        return true;
    }
    match combinators[i - 1] {
        Combinator::Child => match doc.parent(id) {
            Some(p) if is_element(doc, p) => match_tail(doc, p, compounds, combinators, i - 1),
            _ => false,
        },
        Combinator::Descendant => {
            let mut cur = doc.parent(id);
            while let Some(p) = cur {
                if is_element(doc, p) && match_tail(doc, p, compounds, combinators, i - 1) {
                    return true;
                }
                cur = doc.parent(p);
            }
            false
        }
        Combinator::NextSibling => match prev_element_sibling(doc, id) {
            Some(p) => match_tail(doc, p, compounds, combinators, i - 1),
            None => false,
        },
        Combinator::LaterSibling => {
            let mut cur = prev_element_sibling(doc, id);
            while let Some(s) = cur {
                if match_tail(doc, s, compounds, combinators, i - 1) {
                    return true;
                }
                cur = prev_element_sibling(doc, s);
            }
            false
        }
    }
}

/// All simple selectors of a compound must match.
fn match_compound(doc: &Document, id: NodeId, compound: &CompoundSelector) -> bool {
    compound.0.iter().all(|s| match_simple(doc, id, s))
}

/// The previous element sibling of `id` (skipping text/comment nodes).
pub(crate) fn prev_element_sibling(doc: &Document, id: NodeId) -> Option<NodeId> {
    let parent = doc.parent(id)?;
    let siblings = doc.children(parent);
    let pos = siblings.iter().position(|&c| c == id)?;
    siblings[..pos]
        .iter()
        .rev()
        .copied()
        .find(|&c| is_element(doc, c))
}

/// The next element sibling of `id` (skipping text/comment nodes).
pub(crate) fn next_element_sibling(doc: &Document, id: NodeId) -> Option<NodeId> {
    let parent = doc.parent(id)?;
    let siblings = doc.children(parent);
    let pos = siblings.iter().position(|&c| c == id)?;
    siblings[pos + 1..]
        .iter()
        .copied()
        .find(|&c| is_element(doc, c))
}

/// The element siblings of `id` (excluding `id` itself is NOT done — the
/// caller includes `id`; this returns all element siblings including it).
pub(crate) fn element_siblings(doc: &Document, id: NodeId) -> Vec<NodeId> {
    match doc.parent(id) {
        Some(p) => doc
            .children(p)
            .iter()
            .copied()
            .filter(|&c| is_element(doc, c))
            .collect(),
        None => vec![id],
    }
}

fn match_simple(doc: &Document, id: NodeId, sel: &SimpleSelector) -> bool {
    match sel {
        // Namespace prefixes are ignored (no namespace resolution exists).
        SimpleSelector::Universal(_) => true,
        SimpleSelector::Type { name, .. } => doc
            .tag_name(id)
            .map(|t| t.eq_ignore_ascii_case(name))
            .unwrap_or(false),
        SimpleSelector::Id(name) => doc.attribute(id, "id") == Some(name.as_str()),
        SimpleSelector::Class(name) => doc.has_class(id, name),
        SimpleSelector::Attribute(attr) => match doc.attribute(id, &attr.name) {
            None => false,
            Some(value) => match (attr.op, attr.value.as_deref()) {
                (None, _) => true,
                (Some(op), Some(want)) => attr_match(op, value, want, attr.case_sensitivity),
                (Some(_), None) => false,
            },
        },
        SimpleSelector::PseudoClass(p) => match_pseudo_class(doc, id, p),
        // `&` is a nesting marker: the cascade expands nested selectors via
        // `gudea_css::expand_selector_list` before calling the matcher, so a
        // bare `&` reaching here has no parent context and cannot match.
        SimpleSelector::Nesting => false,
        // Pseudo-elements never match a real element (documented).
        SimpleSelector::PseudoElement(_) => false,
    }
}

/// Attribute value matching with the `i`/`s` case flags. Values are
/// case-sensitive by default; names were already matched
/// case-insensitively by `Document::attribute`.
fn attr_match(op: AttrOp, value: &str, want: &str, flag: Option<CaseFlag>) -> bool {
    if matches!(flag, Some(CaseFlag::Insensitive)) {
        return attr_match_ci(op, value, want);
    }
    let (v, w): (&str, &str) = (value, want);
    match op {
        AttrOp::Equals => v == w,
        AttrOp::Includes => !w.is_empty() && v.split_whitespace().any(|part| part == w),
        AttrOp::Dash => v == w || v.strip_prefix(w).map_or(false, |r| r.starts_with('-')),
        AttrOp::Prefix => !w.is_empty() && v.starts_with(w),
        AttrOp::Suffix => !w.is_empty() && v.ends_with(w),
        AttrOp::Substring => !w.is_empty() && v.contains(w),
    }
}

fn attr_match_ci(op: AttrOp, value: &str, want: &str) -> bool {
    let v = value.to_ascii_lowercase();
    let w = want.to_ascii_lowercase();
    match op {
        AttrOp::Equals => v == w,
        AttrOp::Includes => !w.is_empty() && v.split_whitespace().any(|part| part == w),
        AttrOp::Dash => v == w || v.strip_prefix(&w).map_or(false, |r| r.starts_with('-')),
        AttrOp::Prefix => !w.is_empty() && v.starts_with(&w),
        AttrOp::Suffix => !w.is_empty() && v.ends_with(&w),
        AttrOp::Substring => !w.is_empty() && v.contains(&w),
    }
}

// ---------------------------------------------------------------------------
// Pseudo-classes
// ---------------------------------------------------------------------------

/// True when `id` is the root element: the (first) element child of the
/// document node.
fn is_root(doc: &Document, id: NodeId) -> bool {
    match doc.parent(id) {
        Some(p) => matches!(doc.data(p), Some(NodeData::Document)),
        None => false,
    }
}

/// Selectors 4 `:empty`: no element children and no non-whitespace text
/// children (comments and doctypes do not count).
fn is_empty(doc: &Document, id: NodeId) -> bool {
    doc.children(id).iter().all(|&c| match doc.data(c) {
        Some(NodeData::Text(s)) => s.trim().is_empty(),
        Some(NodeData::Comment(_)) | Some(NodeData::Doctype { .. }) => true,
        _ => false,
    })
}

/// True when index `i` (1-based) satisfies `an+b` for some integer `n >= 0`.
fn anb_matches(a: i32, b: i32, i: i32) -> bool {
    if a == 0 {
        return i == b;
    }
    let n = i - b;
    n % a == 0 && n / a >= 0
}

fn match_pseudo_class(doc: &Document, id: NodeId, p: &PseudoClass) -> bool {
    match p {
        PseudoClass::Root => is_root(doc, id),
        PseudoClass::FirstChild => prev_element_sibling(doc, id).is_none(),
        PseudoClass::LastChild => next_element_sibling(doc, id).is_none(),
        PseudoClass::OnlyChild => {
            prev_element_sibling(doc, id).is_none() && next_element_sibling(doc, id).is_none()
        }
        PseudoClass::FirstOfType => {
            let tag = doc.tag_name(id);
            let mut cur = prev_element_sibling(doc, id);
            while let Some(s) = cur {
                if doc.tag_name(s) == tag {
                    return false;
                }
                cur = prev_element_sibling(doc, s);
            }
            true
        }
        PseudoClass::LastOfType => {
            let tag = doc.tag_name(id);
            let mut cur = next_element_sibling(doc, id);
            while let Some(s) = cur {
                if doc.tag_name(s) == tag {
                    return false;
                }
                cur = next_element_sibling(doc, s);
            }
            true
        }
        PseudoClass::Empty => is_empty(doc, id),
        PseudoClass::Not(list) => !matches_selector_list(doc, id, list),
        PseudoClass::Is(list) | PseudoClass::Where(list) => matches_selector_list(doc, id, list),
        PseudoClass::NthChild { a, b, of } => {
            let siblings = element_siblings(doc, id);
            let index = nth_index(doc, id, &siblings, of);
            match index {
                Some(i) => anb_matches(*a, *b, i),
                None => false,
            }
        }
        PseudoClass::NthOfType { a, b } => {
            let tag = doc.tag_name(id);
            let siblings: Vec<NodeId> = element_siblings(doc, id)
                .into_iter()
                .filter(|&s| doc.tag_name(s) == tag)
                .collect();
            match siblings.iter().position(|&s| s == id) {
                Some(pos) => anb_matches(*a, *b, pos as i32 + 1),
                None => false,
            }
        }
        PseudoClass::Has(list) => match_has(doc, id, list),
        // Dynamic pseudo-classes: GUDEA has no interaction/element state
        // tracking; without state these never match (documented, Planned).
        PseudoClass::Hover
        | PseudoClass::Focus
        | PseudoClass::Active
        | PseudoClass::Visited
        | PseudoClass::Link
        | PseudoClass::Enabled
        | PseudoClass::Disabled
        | PseudoClass::Checked => false,
    }
}

// ---------------------------------------------------------------------------
// `:has()` (relative selector matching)
// ---------------------------------------------------------------------------

/// `:has(list)`: true when any relative selector finds a forward match from
/// `anchor`. The leading combinator (implicit descendant) picks the first
/// hop, then the rest of the complex selector is matched forward.
fn match_has(doc: &Document, anchor: NodeId, list: &RelativeSelectorList) -> bool {
    list.0.iter().any(|rel| match_relative(doc, anchor, rel))
}

fn match_relative(doc: &Document, anchor: NodeId, rel: &RelativeSelector) -> bool {
    let compounds: Vec<&CompoundSelector> = std::iter::once(&rel.selector.first)
        .chain(rel.selector.rest.iter().map(|(_, c)| c))
        .collect();
    let combinators: Vec<Combinator> = rel.selector.rest.iter().map(|(k, _)| *k).collect();
    let leading = rel.leading_combinator.unwrap_or(Combinator::Descendant);
    for candidate in step_forward(doc, anchor, leading) {
        if match_compound(doc, candidate, compounds[0])
            && match_forward(doc, candidate, &compounds, &combinators, 1)
        {
            return true;
        }
    }
    false
}

/// Match compounds `i..` forward from `current` (already matched `i - 1`).
fn match_forward(
    doc: &Document,
    current: NodeId,
    compounds: &[&CompoundSelector],
    combinators: &[Combinator],
    i: usize,
) -> bool {
    if i == compounds.len() {
        return true;
    }
    step_forward(doc, current, combinators[i - 1])
        .into_iter()
        .any(|next| {
            match_compound(doc, next, compounds[i])
                && match_forward(doc, next, compounds, combinators, i + 1)
        })
}

/// Element nodes reachable from `id` through one combinator.
fn step_forward(doc: &Document, id: NodeId, combinator: Combinator) -> Vec<NodeId> {
    let elements = |ids: Vec<NodeId>| -> Vec<NodeId> {
        ids.into_iter().filter(|&c| is_element(doc, c)).collect()
    };
    match combinator {
        Combinator::Child => elements(doc.children(id).to_vec()),
        Combinator::Descendant => elements(doc.walk(id).skip(1).collect()),
        Combinator::NextSibling => next_element_sibling(doc, id).into_iter().collect(),
        Combinator::LaterSibling => {
            let mut out = Vec::new();
            let mut cur = next_element_sibling(doc, id);
            while let Some(s) = cur {
                out.push(s);
                cur = next_element_sibling(doc, s);
            }
            out
        }
    }
}

/// 1-based index of `id` among its element siblings, optionally filtered by
/// a `:nth-child(... of S)` selector list.
fn nth_index(
    doc: &Document,
    id: NodeId,
    siblings: &[NodeId],
    of: &Option<SelectorList>,
) -> Option<i32> {
    match of {
        None => siblings.iter().position(|&s| s == id).map(|p| p as i32 + 1),
        Some(list) => {
            let mut count = 0;
            for &s in siblings {
                if matches_selector_list(doc, s, list) {
                    count += 1;
                    if s == id {
                        return Some(count);
                    }
                }
            }
            // `id` itself does not match `of S` → :nth-child() does not match.
            None
        }
    }
}
