//! Builder tests: paint order, clip placement, exactly-once text emission.

use gudea_engine::style::{BorderColors, Color, ComputedStyle, OverflowMode};
use gudea_layout::{BoxKind, LineFragment, Rect};

use crate::builder::build_display_list;
use crate::display_list::DisplayCommand;

use super::{fragment, make_box, rgb, style_with};

/// Paint order for nested boxes: parent background, parent border, child
/// background, child text — all in document order (later = above).
#[test]
fn nested_box_command_order() {
    let parent_style = style_with(rgb(255, 0, 0), rgb(0, 0, 0), 2.0);
    let child_style = style_with(rgb(0, 0, 255), rgb(0, 255, 0), 0.0);
    let mut parent = make_box(
        BoxKind::Block,
        parent_style,
        Rect::new(0.0, 0.0, 40.0, 30.0),
    );
    let child = make_box(BoxKind::Block, child_style, Rect::new(4.0, 4.0, 10.0, 10.0));

    // A text box below the child (later sibling paints above), two runs.
    let mut text = make_box(
        BoxKind::Text,
        style_with(Color::TRANSPARENT, rgb(0, 255, 0), 0.0),
        Rect::new(4.0, 16.0, 12.0, 7.0),
    );
    text.fragments.push(fragment(4.0, 16.0, "hi", 7.0));
    text.fragments.push(fragment(10.0, 16.0, "!", 7.0));
    parent.children.push(child);
    parent.children.push(text);

    let list = build_display_list(&parent);
    assert_eq!(list.len(), 5, "bg, border, child bg, two text runs");

    // 1. parent background over its border box.
    match &list.commands()[0] {
        DisplayCommand::FillRect { rect, color } => {
            assert_eq!(*rect, Rect::new(0.0, 0.0, 40.0, 30.0));
            assert_eq!(*color, rgb(255, 0, 0));
        }
        other => panic!("expected parent FillRect, got {:?}", other),
    }
    // 2. parent border in its per-side border-color (currentColor = black
    // here) with its widths.
    match &list.commands()[1] {
        DisplayCommand::DrawBorder {
            rect,
            widths,
            colors,
        } => {
            assert_eq!(*rect, Rect::new(0.0, 0.0, 40.0, 30.0));
            assert_eq!(widths.top, 2.0);
            assert_eq!(widths.left, 2.0);
            assert_eq!(
                *colors,
                BorderColors {
                    top: rgb(0, 0, 0),
                    right: rgb(0, 0, 0),
                    bottom: rgb(0, 0, 0),
                    left: rgb(0, 0, 0),
                }
            );
        }
        other => panic!("expected parent DrawBorder, got {:?}", other),
    }
    // 3. child background after the parent's own painting.
    match &list.commands()[2] {
        DisplayCommand::FillRect { rect, color } => {
            assert_eq!(*rect, Rect::new(4.0, 4.0, 10.0, 10.0));
            assert_eq!(*color, rgb(0, 0, 255));
        }
        other => panic!("expected child FillRect, got {:?}", other),
    }
    // 4. text run, last (later sibling paints above).
    match &list.commands()[3] {
        DisplayCommand::DrawText {
            x,
            y,
            text,
            font_size,
            color,
        } => {
            assert_eq!((*x, *y), (4.0, 16.0));
            assert_eq!(text, "hi");
            assert_eq!(*font_size, 7.0);
            assert_eq!(*color, rgb(0, 255, 0));
        }
        other => panic!("expected DrawText, got {:?}", other),
    }
    assert!(matches!(
        list.commands()[4],
        DisplayCommand::DrawText { .. }
    ));
}

/// An overflow clip wraps the box's content and descendants, but the box's
/// own background and border are painted before the PushClip.
#[test]
fn clip_rect_wraps_content_after_own_paint() {
    let style = ComputedStyle {
        background_color: rgb(10, 20, 30),
        overflow_x: OverflowMode::Hidden,
        overflow_y: OverflowMode::Hidden,
        ..style_with(rgb(10, 20, 30), rgb(0, 0, 0), 0.0)
    };
    let mut box_ = make_box(BoxKind::Block, style, Rect::new(0.0, 0.0, 30.0, 30.0));
    box_.clip_rect = Some(Rect::new(2.0, 2.0, 10.0, 10.0));
    let child_style = style_with(rgb(200, 0, 0), rgb(0, 0, 0), 0.0);
    box_.children.push(make_box(
        BoxKind::Block,
        child_style,
        Rect::new(5.0, 5.0, 8.0, 8.0),
    ));

    let list = build_display_list(&box_);
    assert_eq!(list.len(), 4);
    assert!(matches!(
        list.commands()[0],
        DisplayCommand::FillRect { .. }
    ));
    assert!(matches!(
        list.commands()[1],
        DisplayCommand::PushClip {
            rect
        } if rect == Rect::new(2.0, 2.0, 10.0, 10.0)
    ));
    assert!(matches!(
        list.commands()[2],
        DisplayCommand::FillRect { .. }
    ));
    assert!(matches!(list.commands()[3], DisplayCommand::PopClip));
}

/// Two siblings: the later sibling's commands come after the earlier's,
/// so it paints above where they overlap.
#[test]
fn later_siblings_paint_above() {
    let s = style_with(rgb(255, 0, 0), rgb(0, 0, 0), 0.0);
    let s2 = style_with(rgb(0, 0, 255), rgb(0, 0, 0), 0.0);
    let mut parent = make_box(
        BoxKind::Block,
        style_with(Color::TRANSPARENT, Color::TRANSPARENT, 0.0),
        Rect::new(0.0, 0.0, 20.0, 20.0),
    );
    parent
        .children
        .push(make_box(BoxKind::Block, s, Rect::new(0.0, 0.0, 10.0, 10.0)));
    parent.children.push(make_box(
        BoxKind::Block,
        s2,
        Rect::new(5.0, 0.0, 10.0, 10.0),
    ));

    let list = build_display_list(&parent);
    assert_eq!(list.len(), 2);
    match (&list.commands()[0], &list.commands()[1]) {
        (DisplayCommand::FillRect { color: a, .. }, DisplayCommand::FillRect { color: b, .. }) => {
            assert_eq!(*a, rgb(255, 0, 0));
            assert_eq!(*b, rgb(0, 0, 255));
        }
        other => panic!("expected two FillRects, got {:?}", other),
    }
}

/// Fully transparent backgrounds and zero-width borders emit nothing.
#[test]
fn transparent_paint_is_skipped() {
    let style = style_with(Color::TRANSPARENT, rgb(0, 0, 0), 0.0);
    let box_ = make_box(BoxKind::Block, style, Rect::new(0.0, 0.0, 10.0, 10.0));
    let list = build_display_list(&box_);
    assert!(list.is_empty(), "no background, no border, no text");

    let style_b = style_with(Color::TRANSPARENT, rgb(0, 0, 0), 1.0);
    let box_b = make_box(BoxKind::Block, style_b, Rect::new(0.0, 0.0, 10.0, 10.0));
    let list_b = build_display_list(&box_b);
    assert_eq!(list_b.len(), 1);
    assert!(matches!(
        list_b.commands()[0],
        DisplayCommand::DrawBorder { .. }
    ));

    // A border whose color is transparent is also skipped.
    let style_c = style_with(Color::TRANSPARENT, Color::TRANSPARENT, 1.0);
    let box_c = make_box(BoxKind::Block, style_c, Rect::new(0.0, 0.0, 10.0, 10.0));
    assert!(build_display_list(&box_c).is_empty());
}

/// Text runs are emitted exactly once, from `Text`/`Marker` boxes — the
/// duplicate fragment lists gudea-layout keeps on `lines[]` and on inline
/// boxes must not produce extra DrawText commands.
#[test]
fn text_emitted_once_from_leaf_boxes() {
    let text_style = style_with(Color::TRANSPARENT, rgb(0, 0, 0), 0.0);
    let mut inline = make_box(BoxKind::Inline, text_style, Rect::new(0.0, 0.0, 20.0, 7.0));
    let mut text_box = make_box(BoxKind::Text, text_style, Rect::new(0.0, 0.0, 10.0, 7.0));
    let frag = fragment(0.0, 0.0, "ab", 7.0);
    text_box.fragments.push(frag.clone());
    // gudea-layout duplicates the fragments of descendants onto inline
    // boxes; the builder must ignore those.
    inline.fragments.push(frag.clone());
    inline.children.push(text_box);

    let mut marker = make_box(BoxKind::Marker, text_style, Rect::new(0.0, 10.0, 10.0, 7.0));
    marker.fragments.push(fragment(0.0, 10.0, "• ", 7.0));

    let mut parent = make_box(BoxKind::Block, text_style, Rect::new(0.0, 0.0, 30.0, 30.0));
    parent.lines.push(LineFragment {
        line_index: 0,
        x: 0.0,
        y: 0.0,
        width: 10.0,
        height: 7.0,
        fragments: vec![frag.clone()],
    });
    parent.children.push(inline);
    parent.children.push(marker);

    let list = build_display_list(&parent);
    let texts: Vec<&str> = list
        .commands()
        .iter()
        .filter_map(|c| match c {
            DisplayCommand::DrawText { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["ab", "• "]);
}

/// `DrawBorder` carries the style's per-side `border_color` values.
#[test]
fn border_command_carries_per_side_colors() {
    let mut style = style_with(Color::TRANSPARENT, rgb(0, 0, 0), 2.0);
    style.border_color = BorderColors {
        top: rgb(255, 0, 0),
        right: rgb(0, 255, 0),
        bottom: rgb(0, 0, 255),
        left: rgb(255, 255, 0),
    };
    let box_ = make_box(BoxKind::Block, style, Rect::new(0.0, 0.0, 10.0, 10.0));
    let list = build_display_list(&box_);
    assert_eq!(list.len(), 1);
    match &list.commands()[0] {
        DisplayCommand::DrawBorder { colors, .. } => assert_eq!(*colors, style.border_color),
        other => panic!("expected DrawBorder, got {:?}", other),
    }
}
