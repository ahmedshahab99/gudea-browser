//! Geometry tests for animated styles: an interpolated width/margin/padding
//! changes box positions at sampled times, fed through
//! [`StyleMap::apply_animated_override`] without changing the layout API.

use gudea_dom::{Document, NodeId};
use gudea_engine::style::{ComputedStyle, DisplayMode, SizeValue};
use gudea_engine::{
    interpolate, AnimationClock, CssName, TimingFunction, TransitionDriver, TransitionList,
    TransitionSpec,
};

use super::{approx, block_style, find, run};
use crate::StyleMap;

const LINEAR: TransitionSpec = TransitionSpec::new(1.0, TimingFunction::Linear, 0.0);

/// `r` is a block; `a` and `b` are inline-block siblings so a width/margin
/// change on `a` shifts `b`'s x position on the same line.
fn two_boxes() -> (Document, NodeId, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let a = doc.create_element("a");
    let b = doc.create_element("b");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, a).unwrap();
    doc.append_child(r, b).unwrap();
    (doc, r, a, b)
}

fn inline_block(width: f32) -> ComputedStyle {
    let mut s = block_style();
    s.display = DisplayMode::InlineBlock;
    s.width = SizeValue::Px(width);
    s.height = SizeValue::Px(20.0);
    s
}

fn base_map(r: NodeId, a: NodeId, a_style: ComputedStyle, b: NodeId) -> StyleMap {
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(a, a_style);
    styles.insert(b, inline_block(30.0));
    styles
}

#[test]
fn animated_width_shifts_following_inline_box() {
    let (doc, r, a, b) = two_boxes();
    let from = inline_block(100.0);
    let to = inline_block(200.0);
    let viewport = 400.0;

    for (t, expected_width) in [(0.0, 100.0), (0.5, 150.0), (1.0, 200.0)] {
        let p = LINEAR.progress_at(t);
        let animated = interpolate(&from, &to, p);
        let styles = base_map(r, a, animated, b);
        let res = run(&doc, r, &styles, viewport);
        approx(find(&res, a).border_box.width, expected_width);
        approx(find(&res, b).border_box.x, expected_width);
        assert!(styles.get(a).is_some());
    }
}

#[test]
fn animated_margin_left_shifts_following_inline_box() {
    let (doc, r, a, b) = two_boxes();
    let mut from = inline_block(50.0);
    from.margin.left = SizeValue::Px(0.0);
    let mut to = inline_block(50.0);
    to.margin.left = SizeValue::Px(40.0);

    for (t, expected_margin) in [(0.0, 0.0), (0.5, 20.0), (1.0, 40.0)] {
        let animated = interpolate(&from, &to, LINEAR.progress_at(t));
        let styles = base_map(r, a, animated, b);
        let res = run(&doc, r, &styles, 200.0);
        // The margin is animated on `a`; `b` follows it down the line.
        approx(find(&res, a).border_box.x, expected_margin);
        approx(find(&res, b).border_box.x, 50.0 + expected_margin);
    }
}

#[test]
fn animated_padding_shifts_content_box() {
    let (doc, r, a, _) = two_boxes();
    let mut from = block_style();
    from.width = SizeValue::Px(100.0);
    from.padding.left = 0.0;
    let mut to = from;
    to.padding.left = 20.0;
    let viewport = 200.0;

    for (t, expected) in [(0.0, 0.0), (0.5, 10.0), (1.0, 20.0)] {
        let animated = interpolate(&from, &to, LINEAR.progress_at(t));
        let mut styles = StyleMap::new();
        styles.insert(r, block_style());
        styles.insert(a, animated);
        let res = run(&doc, r, &styles, viewport);
        approx(find(&res, a).content_box.x, expected);
        // content-box width stays 100; the animated padding widens the border box.
        approx(find(&res, a).border_box.width, 100.0 + expected);
    }
}

#[test]
fn eased_progress_drives_geometry_not_linear_progress() {
    let (doc, r, a, b) = two_boxes();
    let from = inline_block(100.0);
    let to = inline_block(200.0);
    let spec = TransitionSpec::new(1.0, TimingFunction::EaseIn, 0.0);
    let p = spec.progress_at(0.5);
    assert!(p < 0.5, "ease-in is behind linear at the midpoint");
    let animated = interpolate(&from, &to, p);

    let styles = base_map(r, a, animated, b);
    let res = run(&doc, r, &styles, 400.0);
    let expected = 100.0 + 100.0 * p;
    approx(find(&res, a).border_box.width, expected);
    approx(find(&res, b).border_box.x, expected);
}

#[test]
fn animated_override_changes_geometry_and_can_be_cleared() {
    let (doc, r, a, b) = two_boxes();
    let base = inline_block(100.0);
    let mut styles = base_map(r, a, base, b);

    let from = inline_block(100.0);
    let to = inline_block(200.0);
    let animated = interpolate(&from, &to, 0.75);
    assert!(styles.apply_animated_override(a, animated).is_some());
    assert!(styles.has_animated_override(a));

    let res = run(&doc, r, &styles, 400.0);
    approx(find(&res, a).border_box.width, 175.0);
    approx(find(&res, b).border_box.x, 175.0);

    assert!(styles.clear_animated_override(a));
    assert!(!styles.has_animated_override(a));
    assert!(
        !styles.clear_animated_override(a),
        "second clear is a no-op"
    );
    let res = run(&doc, r, &styles, 400.0);
    approx(find(&res, a).border_box.width, 100.0);
    approx(find(&res, b).border_box.x, 100.0);
}

#[test]
fn repeated_override_keeps_the_original_base() {
    let (doc, r, a, b) = two_boxes();
    let mut styles = base_map(r, a, inline_block(100.0), b);
    let from = inline_block(100.0);
    let to = inline_block(200.0);

    styles.apply_animated_override(a, interpolate(&from, &to, 0.5));
    styles.apply_animated_override(a, interpolate(&from, &to, 1.0));
    let res = run(&doc, r, &styles, 400.0);
    approx(find(&res, a).border_box.width, 200.0);

    styles.clear_animated_override(a);
    let res = run(&doc, r, &styles, 400.0);
    approx(find(&res, a).border_box.width, 100.0);
}

#[test]
fn discrete_display_is_not_interpolated_in_layout() {
    let (doc, r, a, b) = two_boxes();
    let mut from = inline_block(100.0);
    from.display = DisplayMode::Block;
    let mut to = inline_block(100.0);
    to.display = DisplayMode::None;

    for p in [0.0, 0.25, 0.5, 1.0] {
        let animated = interpolate(&from, &to, p);
        assert_eq!(
            animated.display,
            DisplayMode::None,
            "target value, never a blend"
        );
        let styles = base_map(r, a, animated, b);
        let res = run(&doc, r, &styles, 400.0);
        assert!(
            res.root.find_by_node(a).is_none(),
            "display:none prunes the box at every progress"
        );
    }
}

#[test]
fn transition_driver_drives_layout_geometry() {
    let (doc, r, a, b) = two_boxes();
    let from = inline_block(100.0);
    let mut to = inline_block(200.0);
    to.transitions = TransitionList::from_slice(&[TransitionSpec::with_property(
        CssName::from_str("width").unwrap(),
        1.0,
        TimingFunction::Linear,
        0.0,
    )])
    .unwrap();

    let mut driver = TransitionDriver::new();
    driver.set_targets(from, to);
    let clock = AnimationClock::new(0.0);

    for (now_ms, expected_width) in [(0.0, 100.0), (500.0, 150.0), (1_000.0, 200.0)] {
        let sampled = if now_ms == 0.0 {
            driver.sample_clock(&clock)
        } else {
            driver.sample(now_ms)
        };
        // Base style stays at the from-width; only the sampled override moves.
        let mut styles = base_map(r, a, from, b);
        styles.apply_animated_override(a, sampled);
        let res = run(&doc, r, &styles, 400.0);
        approx(find(&res, a).border_box.width, expected_width);
        approx(find(&res, b).border_box.x, expected_width);
    }
}
