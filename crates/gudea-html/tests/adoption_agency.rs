//! Regression tests for the list of active formatting elements and the WHATWG
//! adoption agency algorithm.
//!
//! Every tree assertion is made through the `gudea_dom` API and canonical
//! serialization; several tests also assert the serialization fixed point
//! (`parse → serialize → parse → identical tree`).

use gudea_dom::Document;
use gudea_html::parse;

fn body_of(doc: &Document) -> gudea_dom::NodeId {
    let html = doc
        .children(doc.root())
        .iter()
        .copied()
        .find(|&id| doc.tag_name(id) == Some("html"))
        .expect("html element");
    doc.children(html)
        .iter()
        .copied()
        .find(|&id| doc.tag_name(id) == Some("body"))
        .expect("body element")
}

fn count_tag(doc: &Document, root: gudea_dom::NodeId, tag: &str) -> usize {
    doc.walk(root)
        .filter(|&id| doc.tag_name(id) == Some(tag))
        .count()
}

fn assert_tree(input: &str, expected: &str) {
    let result = parse(input);
    let actual = result.document.serialize(result.document.root());
    assert_eq!(actual, expected, "input: {input:?}");
}

fn assert_fixed_point(input: &str) {
    let first = parse(input).document;
    let s1 = first.serialize(first.root());
    let second = parse(&s1).document;
    let s2 = second.serialize(second.root());
    assert_eq!(s1, s2, "parse/serialize not a fixed point for {input:?}");
}

// ---- canonical misnesting --------------------------------------------------

#[test]
fn canonical_b_i_misnest_reparents_trailing_text() {
    assert_tree(
        "<b><i>x</b>y</i>",
        "<html><head></head><body><b><i>x</i></b><i>y</i></body></html>",
    );
    let result = parse("<b><i>x</b>y</i>");
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.message.contains("misnested")),
        "the crossing </b> is a parse error: {:?}",
        result.errors
    );
}

#[test]
fn spec_example_p_b_i_reconstructs_inner_i() {
    // 13.2.10.1 Misnested tags: <b><i></b></i>
    assert_tree(
        "<p>1<b>2<i>3</b>4</i>5</p>",
        "<html><head></head><body><p>1<b>2<i>3</i></b><i>4</i>5</p></body></html>",
    );
}

#[test]
fn spec_example_b_p_uses_furthest_block_and_clone() {
    // 13.2.10.2 Misnested tags: <b><p></b></p>
    assert_tree(
        "<b>1<p>2</b>3</p>",
        "<html><head></head><body><b>1</b><p><b>2</b>3</p></body></html>",
    );
}

#[test]
fn adoption_preserves_attributes_on_the_clone() {
    assert_tree(
        "<b class=one id=x>1<p>2</b>3</p>",
        "<html><head></head><body><b class=\"one\" id=\"x\">1</b><p><b class=\"one\" id=\"x\">2</b>3</p></body></html>",
    );
}

#[test]
fn every_formatting_tag_triggers_adoption_agency() {
    for tag in [
        "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt",
        "u",
    ] {
        let input = format!("<{tag}>1<p>2</{tag}>3</p>");
        let expected = format!(
            "<html><head></head><body><{tag}>1</{tag}><p><{tag}>2</{tag}>3</p></body></html>"
        );
        let actual = parse(&input).document;
        assert_eq!(
            actual.serialize(actual.root()),
            expected,
            "adoption agency for <{tag}>"
        );
    }
}

#[test]
fn adoption_for_repeated_nested_b_and_i() {
    assert_tree(
        "<b><b><i>x</b>y</b>z</i>",
        "<html><head></head><body><b><b><i>x</i></b><i>y</i></b><i>z</i></body></html>",
    );
}

#[test]
fn adoption_reconstructs_two_reopened_formatting_elements() {
    assert_tree(
        "<b><i><em>x</b>y</em></i>",
        "<html><head></head><body><b><i><em>x</em></i></b><i><em>y</em></i></body></html>",
    );
}

#[test]
fn reversed_i_b_family_uses_the_same_algorithm() {
    assert_tree(
        "<i><b>x</i>y</b>",
        "<html><head></head><body><i><b>x</b></i><b>y</b></body></html>",
    );
}

#[test]
fn adoption_prunes_nodes_past_the_first_three_in_the_inner_loop() {
    // Twelve nested <b> elements put four formatting nodes between the
    // formatting element and the furthest block, exercising the
    // `innerLoopCounter > 3` pruning branch and the outer-loop limit.
    let input = format!("{}x</b><p>y</p>", "<b>".repeat(12));
    let result = parse(&input);
    let doc = &result.document;
    let body = body_of(doc);
    assert_eq!(doc.text_content(body), "xy", "no text is lost");
    assert!(count_tag(doc, body, "b") >= 12);
    assert_fixed_point(&input);
}

#[test]
fn text_order_is_preserved_across_adoption_and_reconstruction() {
    let input = "<b>1<p>2<i>3</b>4</i>5</p>6</b>";
    assert_tree(
        input,
        "<html><head></head><body><b>1</b><p><b>2<i>3</i></b><i>4</i>5</p>6</body></html>",
    );
    let doc = parse(input).document;
    assert_eq!(doc.text_content(body_of(&doc)), "123456");
}

#[test]
fn different_formatting_elements_interact() {
    assert_tree(
        "<em>a<strong>b</em>c</strong>",
        "<html><head></head><body><em>a<strong>b</strong></em><strong>c</strong></body></html>",
    );
    assert_tree(
        "<b>1<p><i>2</b>3</i>4</p>",
        "<html><head></head><body><b>1</b><p><b><i>2</i></b><i>3</i>4</p></body></html>",
    );
}

#[test]
fn link_end_tag_closes_the_inner_formatting_element() {
    assert_tree(
        "<a>1<b>2</a>3</b>",
        "<html><head></head><body><a>1<b>2</b></a><b>3</b></body></html>",
    );
}

// ---- reconstruction --------------------------------------------------------

#[test]
fn character_token_reconstructs_after_an_implied_end_tag() {
    assert_tree(
        "<p><b>x</p>y",
        "<html><head></head><body><p><b>x</b></p><b>y</b></body></html>",
    );
}

#[test]
fn structural_start_tag_after_body_inserts_at_current_node() {
    // Strict WHATWG: `</body>` only switches to "after body"; it does not pop
    // the stack. A following start tag re-enters "in body" and is inserted at
    // the current node — still inside the open <b> — without reconstructing.
    assert_tree(
        "<b>x</body><div>y",
        "<html><head></head><body><b>x<div>y</div></b></body></html>",
    );
}

#[test]
fn reconstruction_uses_the_original_token_attributes() {
    // Closing the enclosing <p> pops <b> off the stack but leaves it in the
    // active formatting list; the following text reconstructs it with the
    // original token's attributes (strict parse5 behaviour).
    assert_tree(
        "<p><b class=x>1</p>2",
        "<html><head></head><body><p><b class=\"x\">1</b></p><b class=\"x\">2</b></body></html>",
    );
}

#[test]
fn unmatched_formatting_end_tag_falls_back_to_the_simple_rule() {
    let result = parse("<b>x</i>");
    let doc = &result.document;
    assert_eq!(
        doc.serialize(doc.root()),
        "<html><head></head><body><b>x</b></body></html>"
    );
    assert!(
        result.errors.iter().any(|e| e.message.contains("stray")),
        "no active <i> exists, so </i> is a stray end tag: {:?}",
        result.errors
    );
}

// ---- markers ---------------------------------------------------------------

#[test]
fn marker_prevents_formatting_from_leaking_into_the_next_cell() {
    assert_tree(
        "<table><tr><td><b>x</td><td>y</table>",
        "<html><head></head><body><table><tbody><tr><td><b>x</b></td><td>y</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn implied_cell_close_clears_formatting_up_to_the_marker() {
    assert_tree(
        "<table><tr><td><i>a<td><i>b<tr><td><i>c</table>",
        "<html><head></head><body><table><tbody><tr><td><i>a</i></td><td><i>b</i></td></tr><tr><td><i>c</i></td></tr></tbody></table></body></html>",
    );
}

#[test]
fn marker_is_inserted_at_a_caption_boundary() {
    assert_tree(
        "<table><caption><b>x</caption><tr><td>y</table>",
        "<html><head></head><body><table><caption><b>x</b></caption><tbody><tr><td>y</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn marker_is_inserted_at_an_object_boundary() {
    assert_tree(
        "<object><b>x</object>y",
        "<html><head></head><body><object><b>x</b></object>y</body></html>",
    );
}

#[test]
fn formatting_outside_a_table_does_not_leak_into_cells() {
    assert_tree(
        "<b><table><tr><td>x</table>y</b>",
        "<html><head></head><body><b><table><tbody><tr><td>x</td></tr></tbody></table>y</b></body></html>",
    );
}

// ---- Noah's Ark clause ------------------------------------------------------

#[test]
fn noahs_ark_keeps_only_three_identical_active_formatting_elements() {
    // Closing the enclosing <p> pops the four <b> elements off the stack;
    // reconstructing on "y" keeps only the last three in the active list.
    let input = "<p><b><b><b><b>x</p>y";
    assert_tree(
        input,
        "<html><head></head><body><p><b><b><b><b>x</b></b></b></b></p><b><b><b>y</b></b></b></body></html>",
    );
    let doc = parse(input).document;
    // Four original <b> elements plus three reconstructed ones. Without the
    // Noah's Ark clause a fourth one would be reconstructed.
    assert_eq!(count_tag(&doc, doc.root(), "b"), 7);
}

#[test]
fn noahs_ark_does_not_merge_different_attributes() {
    let doc = parse("<p><b class=a><b class=b><b class=a><b class=b>x</p>y").document;
    // Noah's Ark compares attributes as well as the tag name: the two
    // attribute families each have two entries, so none is evicted and all
    // four are reconstructed after `</p>` (eight <b> elements in total).
    assert_eq!(count_tag(&doc, doc.root(), "b"), 8);
}

// ---- <a> and <nobr> special rules ------------------------------------------

#[test]
fn nested_a_start_tag_closes_the_previous_link() {
    assert_tree(
        "<a href=x>1<a href=y>2</a>3",
        "<html><head></head><body><a href=\"x\">1</a><a href=\"y\">2</a>3</body></html>",
    );
    let result = parse("<a href=x>1<a href=y>2</a>3");
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.message.contains("nested <a>")),
        "nested links are a parse error: {:?}",
        result.errors
    );
}

#[test]
fn nested_nobr_start_tag_closes_the_previous_nobr() {
    assert_tree(
        "<nobr>1<nobr>2</nobr>3",
        "<html><head></head><body><nobr>1</nobr><nobr>2</nobr>3</body></html>",
    );
}

// ---- documented subset preserved -------------------------------------------

#[test]
fn non_formatting_end_tags_keep_the_simple_stack_rule() {
    assert_tree(
        "<div><span>x</div>y",
        "<html><head></head><body><div><span>x</span></div>y</body></html>",
    );
}

#[test]
fn misnested_table_content_is_foster_parented() {
    // "In table" routes formatting elements through the in-body rules with
    // foster parenting enabled, so <b> (and its text) end up before the table.
    assert_tree(
        "<table><b>x</table>",
        "<html><head></head><body><b>x</b><table></table></body></html>",
    );
}

// ---- serialization fixed points --------------------------------------------

#[test]
fn serialization_is_a_fixed_point_for_adoption_agency_inputs() {
    let inputs = [
        "<b><i>x</b>y</i>",
        "<p>1<b>2<i>3</b>4</i>5</p>",
        "<b>1<p>2</b>3</p>",
        "<b class=one>1<p>2</b>3</p>",
        "<b><b><i>x</b>y</b>z</i>",
        "<b><i><em>x</b>y</em></i>",
        "<i><b>x</i>y</b>",
        "<b><i><b>x</i>y</b>",
        "<em>a<strong>b</em>c</strong>",
        "<a>1<b>2</a>3</b>",
        "<a href=x>1<a href=y>2</a>3",
        "<nobr>1<nobr>2</nobr>3",
        "<p><b>x</p>y",
        "<b>x</body><div>y",
        "<b class=x>1</body>2",
        "<table><tr><td><b>x</td><td>y</table>",
        "<table><tr><td><i>a<td><i>b<tr><td><i>c</table>",
        "<table><caption><b>x</caption><tr><td>y</table>",
        "<object><b>x</object>y",
        "<b><b><b><b>x</body>y",
        "<b><b><b><b>x</b></b></b></b>y",
        "<b>1<p>2<i>3</b>4</i>5</p>6</b>",
        "<table><b>x</table>",
        "<b>1<i>2</b>3</i>4",
    ];
    for input in &inputs {
        assert_fixed_point(input);
    }
}
