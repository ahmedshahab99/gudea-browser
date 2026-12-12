//! Test helpers.
//!
//! All tests construct [`ComputedStyle`] values directly
//! (`Default::default()` + field overrides) via [`StyleMap`] — no test
//! depends on the style engine at runtime. Text is measured with the
//! documented placeholder [`FixedWidthMeasurer`] (0.5 × font-size per
//! character: 8 px per char at the default 16 px font size).

use gudea_dom::{Document, NodeId};
use gudea_engine::style::{ComputedStyle, DisplayMode};

use crate::{layout_document, FixedWidthMeasurer, LayoutBox, LayoutResult, StyleMap};

/// A minimal block-level style: `display: block`, everything else initial.
pub(crate) fn block_style() -> ComputedStyle {
    ComputedStyle {
        display: DisplayMode::Block,
        ..ComputedStyle::default()
    }
}

/// Asserts that `actual` equals `expected` within 1e-3 (geometry epsilon).
pub(crate) fn approx(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() <= 1e-3,
        "expected {}, got {}",
        expected,
        actual
    );
}

/// Lays out `root` in a 200 × 1000 viewport.
pub(crate) fn run(
    doc: &Document,
    root: NodeId,
    styles: &StyleMap,
    viewport_width: f32,
) -> LayoutResult {
    run_sized(doc, root, styles, viewport_width, 1000.0)
}

/// Lays out `root` in an explicit viewport.
pub(crate) fn run_sized(
    doc: &Document,
    root: NodeId,
    styles: &StyleMap,
    viewport_width: f32,
    viewport_height: f32,
) -> LayoutResult {
    layout_document(
        doc,
        root,
        styles,
        &FixedWidthMeasurer::new(),
        viewport_width,
        viewport_height,
    )
    .expect("root must not be display:none")
}

/// The laid-out box for a DOM node.
pub(crate) fn find(r: &LayoutResult, id: NodeId) -> &LayoutBox {
    r.root.find_by_node(id).expect("expected a box for node")
}

mod animation_tests;
mod block_tests;
mod constraints_tests;
mod flex_tests;
mod float_tests;
mod grid_tests;
mod hit_tests;
mod image_tests;
mod inline_tests;
mod pagination_tests;
mod position_tests;
mod table_tests;
