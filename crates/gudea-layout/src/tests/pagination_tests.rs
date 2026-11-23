//! Paged-media pagination tests: multi-page text, forced breaks, avoid breaks,
//! page margins, nested spanning boxes, empty pages and screen-path regression.

use gudea_dom::Document;
use gudea_engine::style::{BreakValue, PageMargins, PageStyle, SizeValue};

use super::{approx, block_style, find, run};
use crate::{
    paginate, paginate_with_margins, paginate_with_style, LayoutResult, StyleMap, StyleSource,
};

/// Builds a document with `n` consecutive block children of the given heights.
/// Each block contains a short single-line text run ("xy", 16 px wide), so
/// block geometry is fully determined by the explicit heights.
fn doc_with_blocks(
    heights: &[f32],
) -> (
    Document,
    gudea_dom::NodeId,
    Vec<gudea_dom::NodeId>,
    StyleMap,
) {
    let mut doc = Document::new();
    let root = doc.root();
    let host = doc.create_element("host");
    doc.append_child(root, host).unwrap();
    let mut styles = StyleMap::new();
    styles.insert(host, block_style());
    let mut ids = Vec::new();
    for &h in heights {
        let b = doc.create_element("b");
        doc.append_child(host, b).unwrap();
        let mut s = block_style();
        s.height = SizeValue::Px(h);
        s.line_height = 20.0;
        styles.insert(b, s);
        let t = doc.create_text("xy");
        doc.append_child(b, t).unwrap();
        ids.push(b);
    }
    (doc, host, ids, styles)
}

fn layout(doc: &Document, root: gudea_dom::NodeId, styles: &StyleMap) -> LayoutResult {
    run(doc, root, styles, 200.0)
}

// --- natural pagination ----------------------------------------------------

#[test]
fn single_page_when_content_fits() {
    let (doc, root, _, styles) = doc_with_blocks(&[40.0, 40.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].number, 1);
    assert!(!pages[0].is_empty());
}

#[test]
fn multi_page_text_splits_into_bands() {
    let (doc, root, _, styles) = doc_with_blocks(&[60.0, 60.0, 60.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].band, (0.0, 100.0));
    assert_eq!(pages[1].band, (100.0, 180.0));
}

#[test]
fn page_count_matches_height_exactly_at_multiple() {
    let (doc, root, _, styles) = doc_with_blocks(&[100.0, 100.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(
        pages.len(),
        2,
        "no third page for exactly two pages of content"
    );
}

#[test]
fn empty_document_produces_one_empty_page() {
    let mut doc = Document::new();
    let root = doc.root();
    let host = doc.create_element("host");
    doc.append_child(root, host).unwrap();
    let mut styles = StyleMap::new();
    styles.insert(host, block_style());
    let pages = paginate(&layout(&doc, host, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 1);
    assert!(pages[0].is_empty());
    assert_eq!(pages[0].band, (0.0, 0.0));
}

#[test]
fn degenerate_page_yields_one_empty_page() {
    let (doc, root, _, styles) = doc_with_blocks(&[60.0, 60.0]);
    let pages = paginate(&layout(&doc, root, &styles), 50.0, 0.0);
    assert_eq!(pages.len(), 1);
    assert!(pages[0].is_empty());
}

#[test]
fn page_indices_and_numbers_are_sequential() {
    let (doc, root, _, styles) = doc_with_blocks(&[60.0, 60.0, 60.0, 60.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 3);
    for (i, p) in pages.iter().enumerate() {
        assert_eq!(p.index, i);
        assert_eq!(p.number, i + 1);
        assert!(!p.blank);
    }
}

// --- y offsets and fragment repetition ------------------------------------

#[test]
fn second_page_y_offsets_restart_at_page_top() {
    let (doc, root, ids, styles) = doc_with_blocks(&[60.0, 60.0, 60.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    let block2_doc = find(&layout(&doc, root, &styles), ids[2]).border_box.y;
    assert_eq!(block2_doc, 120.0);
    let on_page = pages[1].find_by_node(ids[2]).unwrap();
    approx(on_page.border_box.y, 20.0); // 120 - band_start(100)
}

#[test]
fn spanning_box_is_repeated_on_each_page() {
    let (doc, root, ids, styles) = doc_with_blocks(&[250.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 3);
    for (i, page) in pages.iter().enumerate() {
        let piece = page.find_by_node(ids[0]).unwrap();
        approx(
            piece.border_box.height,
            (250.0 - i as f32 * 100.0).min(100.0),
        );
    }
}

#[test]
fn nested_box_spanning_pages_is_sliced() {
    let mut doc = Document::new();
    let root = doc.root();
    let host = doc.create_element("host");
    doc.append_child(root, host).unwrap();
    let outer = doc.create_element("outer");
    let inner = doc.create_element("inner");
    doc.append_child(host, outer).unwrap();
    doc.append_child(outer, inner).unwrap();
    let t = doc.create_text("xy");
    doc.append_child(inner, t).unwrap();
    let mut styles = StyleMap::new();
    styles.insert(host, block_style());
    let mut os = block_style();
    os.height = SizeValue::Px(250.0);
    styles.insert(outer, os);
    let mut ins = block_style();
    ins.height = SizeValue::Px(250.0);
    styles.insert(inner, ins);
    let pages = paginate(&layout(&doc, host, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 3);
    let inner_page0 = pages[0].find_by_node(inner).unwrap();
    let inner_page2 = pages[2].find_by_node(inner).unwrap();
    approx(inner_page0.border_box.y, 0.0);
    approx(inner_page2.border_box.y, 0.0);
    approx(inner_page0.border_box.height, 100.0);
    approx(inner_page2.border_box.height, 50.0);
}

#[test]
fn line_fragments_are_distributed_across_pages() {
    let mut doc = Document::new();
    let root = doc.root();
    let host = doc.create_element("host");
    doc.append_child(root, host).unwrap();
    let block = doc.create_element("block");
    doc.append_child(host, block).unwrap();
    let text = (0..10)
        .map(|i| format!("l{}", i))
        .collect::<Vec<_>>()
        .join("\n");
    let t = doc.create_text(&text);
    doc.append_child(block, t).unwrap();
    let mut styles = StyleMap::new();
    styles.insert(host, block_style());
    let mut bs = block_style();
    bs.height = SizeValue::Px(200.0);
    bs.line_height = 20.0;
    bs.white_space = gudea_engine::style::WhiteSpaceMode::Pre;
    styles.insert(block, bs);
    let pages = paginate(&layout(&doc, host, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 2);
    let block0 = pages[0].find_by_node(block).unwrap();
    let block1 = pages[1].find_by_node(block).unwrap();
    assert_eq!(block0.lines.len(), 5);
    assert_eq!(block1.lines.len(), 5);
    assert_eq!(block0.lines[0].line_index, 0);
    assert_eq!(block1.lines[0].line_index, 5);
    approx(block1.lines[0].y, 0.0);
}

#[test]
fn inline_text_fragments_keep_page_local_y() {
    let (doc, root, ids, styles) = doc_with_blocks(&[60.0, 60.0, 60.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    let text_id = {
        let l = layout(&doc, root, &styles);
        l.root.find_by_node(ids[2]).unwrap().children[0]
            .node
            .unwrap()
    };
    let fragments = pages[1].text_fragments();
    let fragment = fragments
        .iter()
        .find(|f| f.node == Some(text_id))
        .expect("text fragment on page 2");
    approx(fragment.y, 20.0);
    assert_eq!(fragment.text, "xy");
}

#[test]
fn page_text_helper_collects_placed_text() {
    let (doc, root, _, styles) = doc_with_blocks(&[60.0, 60.0, 60.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages[0].text(), "xyxy");
    // Documented subset: a box is assigned to the page containing its top
    // edge; straddling boxes are not split across pages, so page 2 only
    // contains the third block's text (no duplicated fragments).
    assert_eq!(pages[1].text(), "xy");
}

// --- margins ---------------------------------------------------------------

#[test]
fn page_margins_translate_content_to_page_local_origin() {
    let (doc, root, ids, styles) = doc_with_blocks(&[40.0]);
    let pages = paginate_with_margins(
        &layout(&doc, root, &styles),
        200.0,
        100.0,
        PageMargins {
            top: 10.0,
            right: 5.0,
            bottom: 10.0,
            left: 7.0,
        },
    );
    let b = pages[0].find_by_node(ids[0]).unwrap();
    approx(b.border_box.x, 7.0);
    approx(b.border_box.y, 10.0);
    approx(pages[0].content_rect.x, 7.0);
    approx(pages[0].content_rect.y, 10.0);
    approx(pages[0].content_rect.width, 188.0);
    approx(pages[0].content_rect.height, 80.0);
}

#[test]
fn page_margins_reduce_content_height_and_can_add_a_page() {
    let (doc, root, ids, styles) = doc_with_blocks(&[45.0, 45.0]);
    let result = layout(&doc, root, &styles);
    assert_eq!(paginate(&result, 200.0, 100.0).len(), 1);
    let with_margins = paginate_with_margins(
        &result,
        200.0,
        100.0,
        PageMargins {
            top: 20.0,
            right: 0.0,
            bottom: 20.0,
            left: 0.0,
        },
    );
    assert_eq!(with_margins.len(), 2);
    approx(with_margins[1].band.0, 60.0);
    approx(
        with_margins[1].find_by_node(ids[1]).unwrap().border_box.y,
        20.0, // 60 - band_start(60) + margin_top(20)
    );
}

#[test]
fn clip_rect_is_translated_and_clipped() {
    let (doc, root, ids, styles) = doc_with_blocks(&[250.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[0]);
    s.overflow_x = gudea_engine::style::OverflowMode::Hidden;
    s.overflow_y = gudea_engine::style::OverflowMode::Hidden;
    styles.insert(ids[0], s);
    let pages = paginate_with_margins(
        &layout(&doc, root, &styles),
        200.0,
        100.0,
        PageMargins {
            top: 5.0,
            right: 0.0,
            bottom: 5.0,
            left: 0.0,
        },
    );
    let clip = pages[1].find_by_node(ids[0]).unwrap().clip_rect.unwrap();
    approx(clip.y, 5.0);
    approx(clip.height, 90.0);
}

// --- forced breaks ---------------------------------------------------------

#[test]
fn break_before_always_forces_a_cut() {
    let (doc, root, ids, styles) = doc_with_blocks(&[30.0, 30.0, 30.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[1]);
    s.break_before = BreakValue::Always;
    styles.insert(ids[1], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].band, (0.0, 30.0));
    assert_eq!(pages[1].band, (30.0, 90.0));
}

#[test]
fn break_after_always_forces_a_cut() {
    let (doc, root, ids, styles) = doc_with_blocks(&[30.0, 30.0, 30.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[0]);
    s.break_after = BreakValue::Always;
    styles.insert(ids[0], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].band, (0.0, 30.0));
    assert_eq!(pages[1].band, (30.0, 90.0));
}

#[test]
fn break_before_page_value_behaves_like_always() {
    let (doc, root, ids, styles) = doc_with_blocks(&[30.0, 30.0, 30.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[1]);
    s.break_before = BreakValue::Page;
    styles.insert(ids[1], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].band, (0.0, 30.0));
}

#[test]
fn break_after_page_value_behaves_like_always() {
    let (doc, root, ids, styles) = doc_with_blocks(&[30.0, 30.0, 30.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[2]);
    s.break_after = BreakValue::Page;
    styles.insert(ids[2], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    // A break at the very end of the document does not add a page.
    assert_eq!(pages.len(), 1);
}

#[test]
fn multiple_forced_breaks_produce_multiple_pages() {
    let (doc, root, ids, styles) = doc_with_blocks(&[20.0, 20.0, 20.0, 20.0]);
    let mut styles = styles;
    for i in [1usize, 2usize] {
        let mut s = styles.style(&doc, ids[i]);
        s.break_before = BreakValue::Always;
        styles.insert(ids[i], s);
    }
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[0].band, (0.0, 20.0));
    assert_eq!(pages[1].band, (20.0, 40.0));
    assert_eq!(pages[2].band, (40.0, 80.0));
}

#[test]
fn break_auto_and_avoid_do_not_force_a_cut() {
    let (doc, root, ids, styles) = doc_with_blocks(&[30.0, 30.0, 30.0]);
    let mut styles = styles;
    for v in [BreakValue::Auto, BreakValue::Avoid] {
        let mut s = styles.style(&doc, ids[1]);
        s.break_before = v;
        s.break_after = v;
        styles.insert(ids[1], s);
        let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
        assert_eq!(pages.len(), 1);
    }
}

#[test]
fn forced_break_at_document_top_adds_no_empty_page() {
    let (doc, root, ids, styles) = doc_with_blocks(&[30.0, 30.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[0]);
    s.break_before = BreakValue::Always;
    styles.insert(ids[0], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 1);
    assert!(!pages[0].is_empty());
}

#[test]
fn forced_break_at_document_end_adds_no_page() {
    let (doc, root, ids, styles) = doc_with_blocks(&[30.0, 30.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[1]);
    s.break_after = BreakValue::Always;
    styles.insert(ids[1], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 1);
}

// --- left/right parity and blank pages ------------------------------------

#[test]
fn break_right_inserts_a_blank_page_when_parity_is_wrong() {
    let (doc, root, ids, styles) = doc_with_blocks(&[60.0, 60.0, 40.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[1]);
    s.break_before = BreakValue::Right;
    styles.insert(ids[1], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 3);
    assert!(!pages[0].blank);
    assert!(pages[1].blank);
    assert!(pages[1].is_empty());
    assert_eq!(pages[1].number, 2);
    assert!(!pages[2].blank);
    assert_eq!(pages[2].number, 3); // odd = right page
}

#[test]
fn break_right_needs_no_blank_page_when_parity_already_matches() {
    // content height 50, break at y=100 => the next content page is page 3.
    let (doc, root, ids, styles) = doc_with_blocks(&[50.0, 50.0, 50.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[2]);
    s.break_before = BreakValue::Right;
    styles.insert(ids[2], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 50.0);
    assert_eq!(pages.len(), 3);
    assert!(pages.iter().all(|p| !p.blank));
    assert_eq!(pages[2].number, 3);
}

#[test]
fn break_left_requires_an_even_page() {
    // Break at y=60: next content page would be page 2 (even) => no blank.
    let (doc, root, ids, styles) = doc_with_blocks(&[60.0, 60.0, 40.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[1]);
    s.break_before = BreakValue::Left;
    styles.insert(ids[1], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|p| !p.blank));
    assert_eq!(pages[1].number, 2);
}

#[test]
fn break_after_left_uses_even_parity_without_blank() {
    let (doc, root, ids, styles) = doc_with_blocks(&[60.0, 60.0, 40.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[0]);
    s.break_after = BreakValue::Left;
    styles.insert(ids[0], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    // Cut at 60, next page would be page 2 (even = left), so no blank.
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|p| !p.blank));
}

// --- break-inside: avoid ---------------------------------------------------

#[test]
fn break_inside_avoid_moves_the_cut_before_the_block() {
    let (doc, root, ids, styles) = doc_with_blocks(&[60.0, 60.0, 60.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[1]);
    s.break_inside = BreakValue::Avoid;
    styles.insert(ids[1], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[0].band, (0.0, 60.0));
    assert_eq!(pages[1].band, (60.0, 160.0));
    assert_eq!(pages[2].band, (160.0, 180.0));
    // The avoided block is whole on the middle page.
    assert!(pages[1].find_by_node(ids[1]).is_some());
    approx(
        pages[1].find_by_node(ids[1]).unwrap().border_box.height,
        60.0,
    );
    assert!(pages[0].find_by_node(ids[1]).is_none());
}

#[test]
fn break_inside_avoid_is_ignored_when_block_is_taller_than_page() {
    let (doc, root, ids, styles) = doc_with_blocks(&[150.0, 60.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[0]);
    s.break_inside = BreakValue::Avoid;
    styles.insert(ids[0], s);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[0].band, (0.0, 100.0));
    assert!(pages[0].find_by_node(ids[0]).is_some());
}

#[test]
fn break_inside_auto_allows_the_cut_to_split_a_block() {
    let (doc, root, ids, styles) = doc_with_blocks(&[60.0, 60.0, 60.0]);
    let result = layout(&doc, root, &styles);
    let pages = paginate(&result, 200.0, 100.0);
    assert_eq!(pages.len(), 2);
    assert!(pages[0].find_by_node(ids[1]).is_some());
    assert!(pages[1].find_by_node(ids[1]).is_some());
}

#[test]
fn nested_break_inside_avoid_keeps_the_nested_box_whole() {
    let mut doc = Document::new();
    let root = doc.root();
    let host = doc.create_element("host");
    doc.append_child(root, host).unwrap();
    let pre = doc.create_element("pre");
    let outer = doc.create_element("outer");
    let inner = doc.create_element("inner");
    doc.append_child(host, pre).unwrap();
    doc.append_child(host, outer).unwrap();
    doc.append_child(outer, inner).unwrap();
    let mut styles = StyleMap::new();
    styles.insert(host, block_style());
    let mut ps = block_style();
    ps.height = SizeValue::Px(80.0);
    styles.insert(pre, ps);
    let mut os = block_style();
    os.height = SizeValue::Px(200.0);
    styles.insert(outer, os);
    let mut ins = block_style();
    ins.height = SizeValue::Px(50.0);
    ins.break_inside = BreakValue::Avoid;
    styles.insert(inner, ins);
    let pages = paginate(&layout(&doc, host, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 3);
    assert!(pages[1].find_by_node(inner).is_some());
    approx(
        pages[1].find_by_node(inner).unwrap().border_box.height,
        50.0,
    );
}

#[test]
fn forced_break_takes_precedence_over_break_inside_avoid() {
    let (doc, root, ids, styles) = doc_with_blocks(&[60.0, 60.0, 60.0]);
    let mut styles = styles;
    let mut s = styles.style(&doc, ids[1]);
    s.break_inside = BreakValue::Avoid;
    styles.insert(ids[1], s);
    let mut s2 = styles.style(&doc, ids[2]);
    s2.break_before = BreakValue::Always;
    styles.insert(ids[2], s2);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages[0].band, (0.0, 60.0));
    assert_eq!(pages[1].band, (60.0, 120.0));
    assert_eq!(pages[2].band, (120.0, 180.0));
}

// --- style/API and screen-path regression ---------------------------------

#[test]
fn paginate_equals_paginate_with_zero_margin_style() {
    let (doc, root, _, styles) = doc_with_blocks(&[60.0, 60.0, 60.0]);
    let result = layout(&doc, root, &styles);
    let a = paginate(&result, 200.0, 100.0);
    let b = paginate_with_style(&result, &PageStyle::new(200.0, 100.0));
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x.band, y.band);
        assert_eq!(x.content_rect, y.content_rect);
        assert_eq!(x.text(), y.text());
    }
}

#[test]
fn paginate_with_style_uses_custom_page_size() {
    let (doc, root, _, styles) = doc_with_blocks(&[40.0, 40.0]);
    let pages = paginate_with_style(
        &layout(&doc, root, &styles),
        &PageStyle {
            width: 300.0,
            height: 80.0,
            margin: PageMargins {
                top: 4.0,
                right: 6.0,
                bottom: 4.0,
                left: 6.0,
            },
        },
    );
    assert_eq!(pages.len(), 2);
    approx(pages[0].rect.width, 300.0);
    approx(pages[0].rect.height, 80.0);
    approx(pages[0].content_rect.width, 288.0);
    approx(pages[0].content_rect.height, 72.0);
}

#[test]
fn break_styles_do_not_change_screen_layout() {
    let (doc, root, ids, styles) = doc_with_blocks(&[40.0, 40.0]);
    let before = layout(&doc, root, &styles);
    let mut styled = styles;
    for id in ids {
        let mut s = styled.style(&doc, id);
        s.break_before = BreakValue::Always;
        s.break_inside = BreakValue::Avoid;
        styled.insert(id, s);
    }
    let after = layout(&doc, root, &styled);
    approx(before.content_height, after.content_height);
    assert_eq!(before.root.border_box, after.root.border_box);
}

#[test]
fn page_rect_and_content_rect_are_page_local() {
    let (doc, root, _, styles) = doc_with_blocks(&[40.0]);
    let pages = paginate_with_margins(
        &layout(&doc, root, &styles),
        210.0,
        297.0,
        PageMargins {
            top: 20.0,
            right: 15.0,
            bottom: 20.0,
            left: 10.0,
        },
    );
    approx(pages[0].rect.x, 0.0);
    approx(pages[0].rect.y, 0.0);
    approx(pages[0].content_rect.x, 10.0);
    approx(pages[0].content_rect.y, 20.0);
    approx(pages[0].content_rect.width, 185.0);
    approx(pages[0].content_rect.height, 257.0);
}

#[test]
fn root_fragment_is_present_on_every_non_blank_page() {
    let (doc, root, _, styles) = doc_with_blocks(&[60.0, 60.0, 60.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    for p in &pages {
        assert_eq!(p.boxes.len(), 1);
        assert!(p.boxes[0].find_by_node(root).is_some());
    }
}

#[test]
fn two_paragraphs_split_at_the_natural_boundary() {
    let (doc, root, ids, styles) = doc_with_blocks(&[100.0, 100.0]);
    let pages = paginate(&layout(&doc, root, &styles), 200.0, 100.0);
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].text(), "xy");
    assert_eq!(pages[1].text(), "xy");
    assert!(pages[0].find_by_node(ids[0]).is_some());
    assert!(pages[1].find_by_node(ids[1]).is_some());
}
