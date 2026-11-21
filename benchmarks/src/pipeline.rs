//! Shared pipeline plumbing for the render-side workloads:
//! HTML parse → CSS parse → style compute → layout → display list → raster.
//!
//! Every helper here runs the real engine crates; setup passes are untimed
//! but genuinely execute the stage they measure work units for.

use gudea_dom::{Document, NodeId};
use gudea_engine::StyleEngine;
use gudea_layout::{layout_document, FixedWidthMeasurer, LayoutBox, LayoutResult, StyleMap};

/// Fixed layout viewport used by the layout/render workloads (CSS px).
pub const VIEWPORT_WIDTH: f32 = 1280.0;
/// See [`VIEWPORT_WIDTH`].
pub const VIEWPORT_HEIGHT: f32 = 720.0;

/// A parsed document plus its style engine and the element ids to visit.
pub struct Pipeline {
    pub doc: Document,
    pub engine: StyleEngine,
    pub elements: Vec<NodeId>,
}

/// Parses `html`, parses `css` into the style engine, and collects the
/// element ids of the resulting tree (setup work — untimed).
pub fn build_pipeline(html: &str, css: &str) -> Pipeline {
    let doc = gudea_html::parse(html).document;
    let parsed_css = gudea_css::parse_stylesheet(css);
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed_css.stylesheet);
    let elements: Vec<NodeId> = doc
        .walk(doc.root())
        .filter(|&id| doc.data(id).map_or(false, |d| d.is_element()))
        .collect();
    Pipeline {
        doc,
        engine,
        elements,
    }
}

/// Precomputes the computed style of every element into a [`StyleMap`]
/// (setup work — untimed), so the layout workload measures pure layout.
pub fn style_map_for(p: &Pipeline) -> StyleMap {
    let mut map = StyleMap::new();
    for &id in &p.elements {
        map.insert(id, p.engine.compute(&p.doc, id));
    }
    map
}

/// Runs [`layout_document`] at the fixed viewport.
pub fn layout_at(p: &Pipeline, styles: &StyleMap) -> Option<LayoutResult> {
    let measurer = FixedWidthMeasurer::new();
    layout_document(
        &p.doc,
        p.doc.root(),
        styles,
        &measurer,
        VIEWPORT_WIDTH,
        VIEWPORT_HEIGHT,
    )
}

/// Counts layout boxes recursively (work-unit helper).
pub fn count_boxes(b: &LayoutBox) -> usize {
    1 + b.children.iter().map(count_boxes).sum::<usize>()
}

/// Counts text fragments recursively (work-unit helper).
pub fn count_fragments(b: &LayoutBox) -> usize {
    b.fragments.len()
        + b.lines.iter().map(|l| l.fragments.len()).sum::<usize>()
        + b.children.iter().map(count_fragments).sum::<usize>()
}

/// Counts declarations recursively across rule lists (work-unit helper).
pub fn count_decls(rules: &[gudea_css::Rule]) -> usize {
    rules
        .iter()
        .map(|r| match r {
            gudea_css::Rule::Qualified(q) => q.declarations.len(),
            gudea_css::Rule::At(a) => match &a.block {
                gudea_css::AtRuleBlock::Rules(rs) => count_decls(rs),
                _ => 0,
            },
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generators::{gen_css_sheet, gen_html_doc};

    #[test]
    fn pipeline_finds_elements_and_lays_out() {
        let html = gen_html_doc(2 * 1024);
        let css = gen_css_sheet(10);
        let p = build_pipeline(&html, &css);
        assert!(!p.elements.is_empty());
        let map = style_map_for(&p);
        assert_eq!(map.len(), p.elements.len());
        let layout = layout_at(&p, &map).expect("tiny document must lay out");
        assert!(count_boxes(&layout.root) >= 1);
    }

    #[test]
    fn decl_counter_sees_generated_rules() {
        let css = gen_css_sheet(8);
        let parsed = gudea_css::parse_stylesheet(&css);
        assert!(count_decls(&parsed.stylesheet.rules) >= 2 * 8);
    }
}
