//! The CSS cascade for the frozen property set.
//!
//! Declaration candidates are collected per element from the registered
//! author stylesheets and ordered by cascade priority:
//!
//! 1. **Origin & importance**: author `!important` beats author normal
//!    (user and UA origins beyond the UA default table below are
//!    **Planned**).
//! 2. **Cascade layer**: within one importance class, unlayered declarations
//!    beat layered ones and later layers beat earlier layers. For
//!    `!important` declarations the layer order is **reversed**: layered
//!    declarations beat unlayered ones and earlier layers beat later layers.
//! 3. **Specificity** of the matching selector (for a selector list, the
//!    most specific *matching* selector wins the rule's declarations).
//! 4. **Source order**: stylesheet registration order, then rule order,
//!    then declaration order — expressed as one monotonically increasing
//!    `order` counter assigned while flattening the rule trees in order.
//!
//! Layer order comes from [`Stylesheet::layer_order`] (first appearance in
//! source order), combined across registered sheets by name so a layer with
//! the same name in two sheets is the same layer. Anonymous `@layer { … }`
//! blocks share one synthetic layer ordered after all named layers (a
//! documented simplification — the CSS AST deliberately omits their names).
//!
//! The candidate lists returned by [`collect`] are sorted in *descending*
//! priority; value parsing happens later, and an invalid value falls
//! through to the next candidate (CSS declaration semantics).
//!
//! # Conditional and nested rules
//!
//! - Rules inside an `@media` block are flattened **only** when the parsed
//!   media query list matches the caller-supplied [`Viewport`]
//!   ([`crate::media`]); nested `@media` blocks compose with `and` semantics.
//! - Rules inside an `@container` block are flattened **only** when a
//!   container size was supplied by the caller and the parsed condition
//!   matches it ([`crate::container`]); a malformed prelude never matches.
//! - Rules nested in a style rule have their selector expanded against the
//!   enclosing rule's selector ([`gudea_css::expand_selector_list`]) before
//!   matching, so `& .child` and `.parent &` work and `&` never needs a
//!   special case in the matcher.
//! - Rules inside an `@supports` block are flattened **only** when the
//!   parsed condition holds for this engine ([`crate::supports`]): known
//!   property with a valid value (or a deferred `var()`/`env()` value).
//!   Nesting composes to the same extent as `@media` nesting, because
//!   gating happens at every level of the walk (`@supports` inside
//!   `@media`, inside a style rule, and vice versa all require every
//!   enclosing condition to hold).
//! - Other at-rules remain skipped (documented non-goals).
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
//! - `@supports` tests for custom properties (`--x: …`) are unsupported in
//!   this subset (see [`crate::supports`]).
//! - Only a single layer level is tracked for nested `@layer a { @layer b { … } }`
//!   (the innermost name is used); full dotted layer names are **Planned**.

use std::collections::HashSet;

use gudea_css::{
    expand_selector_list, AtRule, AtRuleBlock, Declaration, LayerPrelude, NestedRule,
    QualifiedRule, Rule, SelectorList, Stylesheet,
};
use gudea_dom::{Document, NodeId};

use crate::container::{matches_container_condition, ContainerSize};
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

/// Cascade key: (important, layer rank, specificity, declaration order).
/// Lexicographic ordering *is* the cascade priority order (larger wins).
type Key = (u8, u32, (u32, u32, u32), u32);

/// Synthetic layer name for anonymous `@layer { … }` blocks. CSS idents
/// cannot contain NUL, so this never collides with an authored layer name.
const ANONYMOUS_LAYER: &str = "\u{0}anonymous-layer";

/// Which cascade layer a rule belongs to while the rule tree is walked.
#[derive(Clone, Copy, Debug)]
enum LayerRef<'a> {
    Unlayered,
    Named(&'a str),
    Anonymous,
}

/// Global layer order: named layers by first appearance across all sheets,
/// plus one trailing slot for anonymous layers.
fn build_layer_order(sheets: &[Stylesheet]) -> Vec<String> {
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    for sheet in sheets {
        for name in sheet.layer_order() {
            if seen.insert(name.clone()) {
                order.push(name);
            }
        }
    }
    seen.insert(ANONYMOUS_LAYER.to_string());
    order.push(ANONYMOUS_LAYER.to_string());
    order
}

fn layer_index(layer: LayerRef<'_>, order: &[String]) -> Option<usize> {
    match layer {
        LayerRef::Unlayered => None,
        LayerRef::Named(name) => order.iter().position(|n| n.as_str() == name),
        LayerRef::Anonymous => order.iter().position(|n| n == ANONYMOUS_LAYER),
    }
}

/// Priority rank of a declaration's layer inside its importance class.
/// Normal: unlayered > later layers > earlier layers. Important: reversed.
fn layer_rank(index: Option<usize>, important: bool, layer_count: usize) -> u32 {
    match (important, index) {
        (false, None) => (layer_count + 1) as u32,
        (false, Some(i)) => (i + 1) as u32,
        (true, None) => 0,
        (true, Some(i)) => (layer_count - i) as u32,
    }
}

/// Context threaded through the rule-tree walk.
#[derive(Clone, Copy)]
struct WalkCtx<'a> {
    viewport: Viewport,
    container: Option<ContainerSize>,
    layer: LayerRef<'a>,
}

/// A flattened qualified rule: concrete (already nesting-expanded) selector,
/// its declarations, and the layer it came from.
struct FlatRule<'a> {
    selector: SelectorList,
    declarations: &'a [Declaration],
    layer: LayerRef<'a>,
}

/// Collects the cascade candidates for one element from all registered
/// sheets (registration order = source order).
pub(crate) fn collect<'a>(
    sheets: &'a [Stylesheet],
    doc: &Document,
    id: NodeId,
    viewport: Viewport,
    container: Option<ContainerSize>,
) -> Collected<'a> {
    let layer_order = build_layer_order(sheets);
    let layer_count = layer_order.len();
    let ctx = WalkCtx {
        viewport,
        container,
        layer: LayerRef::Unlayered,
    };
    let mut entries: Vec<Vec<(Key, &'a str)>> = (0..Property::COUNT).map(|_| Vec::new()).collect();
    let mut custom: Vec<CustomDecl<'a>> = Vec::new();
    let mut order = 0u32;

    for sheet in sheets {
        // Flatten the rule tree (media/container conditions, nesting and
        // layer tracking). The resulting rules are in source order.
        let mut flat: Vec<FlatRule<'a>> = Vec::new();
        walk_rules(&sheet.rules, ctx, None, &mut flat);
        for fr in flat {
            // Specificity of the most specific matching selector of the
            // (already nesting-expanded) selector list.
            let mut best: Option<(u32, u32, u32)> = None;
            for sel in fr.selector.iter() {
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
            let layer_idx = layer_index(fr.layer, &layer_order);
            for decl in fr.declarations {
                let important = decl.important;
                let key: Key = (
                    if important { 1 } else { 0 },
                    layer_rank(layer_idx, important, layer_count),
                    spec,
                    order,
                );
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
        list.sort_by_key(|a| std::cmp::Reverse(a.0));
        out.lists[i] = list.into_iter().map(|(_, raw)| raw).collect();
    }
    custom.sort_by_key(|a| std::cmp::Reverse(a.key));
    Collected {
        candidates: out,
        custom,
    }
}

/// Walk a list of top-level rules in source order.
fn walk_rules<'a>(
    rules: &'a [Rule],
    ctx: WalkCtx<'a>,
    parent: Option<&SelectorList>,
    out: &mut Vec<FlatRule<'a>>,
) {
    for rule in rules {
        match rule {
            Rule::Qualified(q) => walk_qualified(q, ctx, parent, out),
            Rule::At(at) => walk_at(at, ctx, parent, out),
        }
    }
}

/// Walk rules nested in a style rule's declaration block.
fn walk_nested_rules<'a>(
    rules: &'a [NestedRule],
    ctx: WalkCtx<'a>,
    parent: Option<&SelectorList>,
    out: &mut Vec<FlatRule<'a>>,
) {
    for rule in rules {
        match rule {
            NestedRule::Style(q) => walk_qualified(q, ctx, parent, out),
            NestedRule::At(at) => walk_at(at, ctx, parent, out),
        }
    }
}

/// Expand `q`'s selector against `parent` (if any), record the rule, and
/// recurse into its own nested rules using the expanded selector as parent.
fn walk_qualified<'a>(
    q: &'a QualifiedRule,
    ctx: WalkCtx<'a>,
    parent: Option<&SelectorList>,
    out: &mut Vec<FlatRule<'a>>,
) {
    let selector = match parent {
        Some(p) => expand_selector_list(&q.selector_list, p),
        None => q.selector_list.clone(),
    };
    out.push(FlatRule {
        selector: selector.clone(),
        declarations: &q.declarations,
        layer: ctx.layer,
    });
    walk_nested_rules(&q.nested_rules, ctx, Some(&selector), out);
}

/// Descend into a conditional at-rule only when its condition holds, keeping
/// the current layer and parent selector for nested content.
fn walk_at<'a>(
    at: &'a AtRule,
    ctx: WalkCtx<'a>,
    parent: Option<&SelectorList>,
    out: &mut Vec<FlatRule<'a>>,
) {
    let inner = match &at.block {
        AtRuleBlock::Rules(rules) => rules,
        _ => return,
    };
    if at.name.eq_ignore_ascii_case("media") {
        let list = match at.media.as_ref() {
            Some(list) => list,
            None => return, // malformed prelude: never matches
        };
        if !media::matches_media_query_list(list, ctx.viewport) {
            return;
        }
        walk_rules(inner, ctx, parent, out);
        return;
    }
    if at.name.eq_ignore_ascii_case("layer") {
        let next = match &at.layer {
            Some(LayerPrelude::Block(Some(name))) => {
                let mut c = ctx;
                c.layer = LayerRef::Named(name.as_str());
                c
            }
            Some(LayerPrelude::Block(None)) => {
                let mut c = ctx;
                c.layer = LayerRef::Anonymous;
                c
            }
            // `@layer a, b;` carries no rules; malformed preludes are skipped.
            Some(LayerPrelude::Statement(_)) | None => return,
        };
        walk_rules(inner, next, parent, out);
        return;
    }
    if at.name.eq_ignore_ascii_case("supports") {
        let cond = match at.supports.as_ref() {
            Some(cond) => cond,
            None => return, // malformed prelude: never matches
        };
        if !crate::supports::matches_supports_condition(cond) {
            return;
        }
        walk_rules(inner, ctx, parent, out);
        return;
    }
    if at.name.eq_ignore_ascii_case("container") {
        let size = match ctx.container {
            Some(size) => size,
            None => return, // no container context: never matches
        };
        let cond = match at.container.as_ref() {
            Some(cond) => cond,
            None => return, // malformed prelude: never matches
        };
        if !matches_container_condition(cond, size) {
            return;
        }
        walk_rules(inner, ctx, parent, out);
    }
    // All other at-rules are skipped (documented non-goal).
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
