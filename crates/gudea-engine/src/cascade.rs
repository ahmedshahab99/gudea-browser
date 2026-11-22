//! The CSS cascade for the frozen property set.
//!
//! Declaration candidates are collected per element from the registered
//! author stylesheets and ordered by cascade priority:
//!
//! 1. **Origin & importance**: author `!important` beats author normal
//!    (user and UA origins beyond the UA default table below are
//!    **Planned**).
//! 2. **Specificity** of the matching selector (for a selector list, the
//!    most specific *matching* selector wins the rule's declarations).
//! 3. **Source order**: stylesheet registration order, then rule order,
//!    then declaration order — expressed as one monotonically increasing
//!    `order` counter assigned while flattening the rule trees in order.
//!
//! The candidate lists returned by [`collect`] are sorted in *descending*
//! priority; value parsing happens later, and an invalid value falls
//! through to the next candidate (CSS declaration semantics).
//!
//! # Media queries
//!
//! Rules inside an `@media` block are flattened into the cascade **only**
//! when the parsed media query list matches the caller-supplied
//! [`Viewport`] ([`crate::media`]). Nested `@media` rules compose with `and`
//! semantics (both the outer and inner condition must match). A rule with a
//! malformed prelude (`media: None`) is skipped — never applied
//! unconditionally. Other at-rules (`@supports`, `@container`, …) remain
//! skipped (documented non-goals).
//!
//! # Custom properties
//!
//! `--name: value` declarations are collected as [`CustomDecl`] candidates
//! with the same priority key as normal declarations. [`crate::variables`]
//! turns them into the element's inherited/resolved custom-property
//! environment; they do not participate in the frozen property lists.
//!
//! # UA default element table
//!
//! The only UA-origin styling in this milestone is the `display` default
//! table used by [`ua_display`] (overridable by author declarations, as an
//! origin below author in the cascade). Exact contents:
//!
//! - **Block**: `html body address article aside blockquote caption center
//!   colgroup dd details dialog dir div dl dt fieldset figcaption figure
//!   footer form h1 h2 h3 h4 h5 h6 header hgroup hr main menu nav ol p pre
//!   section summary ul`
//! - **Table display values**: `table` → `Table`; `thead` → `TableHeaderGroup`;
//!   `tbody` → `TableRowGroup`; `tfoot` → `TableFooterGroup`; `tr` →
//!   `TableRow`; `td`/`th` → `TableCell`. All are overridable by author
//!   declarations (as an origin below author in the cascade).
//! - **ListItem**: `li`
//! - **Inline**: `a abbr b bdi bdo big blink code data del dfn em font i
//!   ins kbd label mark output q rp rt ruby s samp small span strike strong
//!   sub sup time tt u var`
//! - **None** (never rendered): `base head link meta param script style
//!   template title track`
//! - Every other element: `Inline` (the CSS initial value of `display`).
//!
//! UA/user stylesheets as a concept are **Planned**; the table above is the
//! whole UA origin for now.
//!
//! # Documented limitations
//!
//! - `@import` is not fetched/processed — **Planned**.
//! - Unknown property names are ignored (normal CSS behavior).
//! - `@supports` / `@container` conditions are not evaluated — **Planned**.

use gudea_css::{AtRuleBlock, QualifiedRule, Rule, Stylesheet};
use gudea_dom::{Document, NodeId};

use crate::matching;
use crate::media::{self, Viewport};
use crate::values::{self, Property};

/// Per-property declaration candidates for one element, in descending
/// cascade priority (first entry is the winning declaration *if* its value
/// parses; otherwise resolution falls through to the next entry).
pub(crate) struct Candidates<'a> {
    lists: Vec<Vec<&'a str>>,
}

impl<'a> Candidates<'a> {
    fn new() -> Self {
        Candidates {
            lists: (0..Property::COUNT).map(|_| Vec::new()).collect(),
        }
    }

    /// Consume into the per-property lists (used to expand `var()` once).
    pub(crate) fn into_lists(self) -> Vec<Vec<&'a str>> {
        self.lists
    }
}

/// One custom property declaration candidate (highest priority first after
/// [`collect`] sorts them).
pub(crate) struct CustomDecl<'a> {
    pub name: String,
    pub raw: &'a str,
    pub key: Key,
}

/// Everything the cascade contributes for one element.
pub(crate) struct Collected<'a> {
    /// Normal-property candidates, highest priority first.
    pub candidates: Candidates<'a>,
    /// Own custom property declarations, highest priority first.
    pub custom: Vec<CustomDecl<'a>>,
}

/// Cascade key: (important, specificity, declaration order). Lexicographic
/// ordering *is* the cascade priority order.
type Key = (u8, (u32, u32, u32), u32);

/// Collects the cascade candidates for one element from all registered
/// sheets (registration order = source order).
pub(crate) fn collect<'a>(
    sheets: &'a [Stylesheet],
    doc: &Document,
    id: NodeId,
    viewport: Viewport,
) -> Collected<'a> {
    let mut entries: Vec<Vec<(Key, &'a str)>> = (0..Property::COUNT).map(|_| Vec::new()).collect();
    let mut custom: Vec<CustomDecl<'a>> = Vec::new();
    let mut order = 0u32;

    for sheet in sheets {
        // Flatten the rule tree, applying @media conditions. The resulting
        // qualified rules are already in source order.
        let mut flat: Vec<&'a QualifiedRule> = Vec::new();
        walk_rules(&sheet.rules, viewport, &mut flat);
        for q in flat {
            // Specificity of the most specific matching selector.
            let mut best: Option<(u32, u32, u32)> = None;
            for sel in q.selector_list.iter() {
                if matching::matches_selector(doc, id, sel) {
                    let spec = sel.specificity();
                    best = Some(match best {
                        Some(b) if b >= spec => b,
                        _ => spec,
                    });
                }
            }
            let spec = match best {
                Some(s) => s,
                None => continue,
            };
            for decl in q.declarations.iter() {
                let key: Key = (if decl.important { 1 } else { 0 }, spec, order);
                order += 1;
                if decl.is_custom_property {
                    custom.push(CustomDecl {
                        name: decl.name.clone(),
                        raw: &decl.value_raw,
                        key,
                    });
                    continue;
                }
                let target = match values::target_for(&decl.name.to_ascii_lowercase()) {
                    Some(t) => t,
                    None => continue,
                };
                let pairs = match values::expand_shorthand(target, &decl.value_raw) {
                    Some(p) => p,
                    None => continue, // invalid shorthand: declaration is dropped
                };
                for (prop, raw) in pairs {
                    entries[prop.index()].push((key, raw));
                }
            }
        }
    }

    let mut out = Candidates::new();
    for (i, mut list) in entries.into_iter().enumerate() {
        // Stable sort keeps later declarations first among equal keys
        // (they have strictly larger order, so this is deterministic).
        list.sort_by(|a, b| b.0.cmp(&a.0));
        out.lists[i] = list.into_iter().map(|(_, raw)| raw).collect();
    }
    custom.sort_by(|a, b| b.key.cmp(&a.key));
    Collected {
        candidates: out,
        custom,
    }
}

/// Append qualified rules from `rules` in source order, descending into
/// `@media` blocks whose conditions match this viewport.
fn walk_rules<'a>(rules: &'a [Rule], viewport: Viewport, out: &mut Vec<&'a QualifiedRule>) {
    for rule in rules {
        match rule {
            Rule::Qualified(q) => out.push(q),
            Rule::At(at) => {
                if !at.name.eq_ignore_ascii_case("media") {
                    continue;
                }
                let list = match at.media.as_ref() {
                    Some(list) => list,
                    None => continue, // malformed prelude: never matches
                };
                if !media::matches_media_query_list(list, viewport) {
                    continue;
                }
                if let AtRuleBlock::Rules(inner) = &at.block {
                    walk_rules(inner, viewport, out);
                }
            }
        }
    }
}

/// The UA-origin `display` default for a lower-cased element tag name.
///
/// See the module documentation for the exact table. Unknown elements get
/// `Inline` (the CSS initial value of `display`).
pub fn ua_display(tag: &str) -> crate::style::DisplayMode {
    use crate::style::DisplayMode::*;
    match tag {
        "html" | "body" | "address" | "article" | "aside" | "blockquote" | "caption" | "center"
        | "colgroup" | "dd" | "details" | "dialog" | "dir" | "div" | "dl" | "dt" | "fieldset"
        | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
        | "header" | "hgroup" | "hr" | "main" | "menu" | "nav" | "ol" | "p" | "pre" | "section"
        | "summary" | "ul" => Block,
        "table" => Table,
        "thead" => TableHeaderGroup,
        "tbody" => TableRowGroup,
        "tfoot" => TableFooterGroup,
        "tr" => TableRow,
        "td" | "th" => TableCell,
        "li" => ListItem,
        "base" | "head" | "link" | "meta" | "param" | "script" | "style" | "template" | "title"
        | "track" => None,
        _ => Inline,
    }
}
