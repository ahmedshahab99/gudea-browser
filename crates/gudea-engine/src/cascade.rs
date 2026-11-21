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
//! 3. **Source order**: stylesheet registration order, then rule order
//!    within the sheet, then declaration order within the rule.
//!
//! The candidate lists returned by [`collect`] are sorted in *descending*
//! priority; value parsing happens later, and an invalid value falls
//! through to the next candidate (CSS declaration semantics).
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
//!   section summary table tbody td tfoot th thead tr ul`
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
//! - Rules nested in at-rules (`@media`, `@supports`, `@container`,
//!   `@layer`, …) are **not applied**: condition evaluation is
//!   **Planned**, and applying them unconditionally would be wrong.
//! - `@import` is not fetched/processed — **Planned**.
//! - Custom properties (`--x`) and `var()` are **Planned**; such
//!   declarations never participate in the cascade for the frozen set.
//! - Unknown property names are ignored (normal CSS behavior).

use gudea_css::{Rule, Stylesheet};
use gudea_dom::{Document, NodeId};

use crate::matching;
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

    /// Candidates for `prop`, highest cascade priority first.
    pub(crate) fn get(&self, prop: Property) -> &[&'a str] {
        &self.lists[prop.index()]
    }
}

/// Cascade key: (important, specificity, source order). Lexicographic
/// ordering *is* the cascade priority order.
type Key = (u8, (u32, u32, u32), (u32, u32, u32));

/// Collects the cascade candidates for one element from all registered
/// sheets (registration order = source order).
pub(crate) fn collect<'a>(sheets: &'a [Stylesheet], doc: &Document, id: NodeId) -> Candidates<'a> {
    let mut entries: Vec<Vec<(Key, &'a str)>> = (0..Property::COUNT).map(|_| Vec::new()).collect();

    for (si, sheet) in sheets.iter().enumerate() {
        for (ri, rule) in sheet.rules.iter().enumerate() {
            let q = match rule {
                Rule::Qualified(q) => q,
                // Nested rule lists inside at-rules are not applied
                // (conditions are not evaluated — documented, Planned).
                Rule::At(_) => continue,
            };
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
            for (di, decl) in q.declarations.iter().enumerate() {
                if decl.is_custom_property {
                    continue;
                }
                let target = match values::target_for(&decl.name.to_ascii_lowercase()) {
                    Some(t) => t,
                    None => continue,
                };
                let key: Key = (
                    if decl.important { 1 } else { 0 },
                    spec,
                    (si as u32, ri as u32, di as u32),
                );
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
    out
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
        | "summary" | "table" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" | "ul" => Block,
        "li" => ListItem,
        "base" | "head" | "link" | "meta" | "param" | "script" | "style" | "template" | "title"
        | "track" => None,
        _ => Inline,
    }
}
