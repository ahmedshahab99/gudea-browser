//! Integration tests for the table-family insertion modes and foster parenting.
//!
//! These exercise the "in table", "in table text", "in caption",
//! "in column group", "in table body", "in row" and "in cell" rules, including
//! implied `tbody`/`tr` insertion and the "appropriate place for inserting a
//! node" override that moves misplaced content before the table.

use gudea_dom::{Document, NodeData, NodeId};
use gudea_html::parse;

fn assert_tree(input: &str, expected: &str) {
    let result = parse(input);
    assert_eq!(
        result.document.serialize(result.document.root()),
        expected,
        "input: {input:?}; errors: {:?}",
        result.errors
    );
}

fn assert_fixed_point(input: &str) {
    let first_result = parse(input);
    let first = first_result
        .document
        .serialize(first_result.document.root());
    let second_result = parse(&first);
    let again = second_result
        .document
        .serialize(second_result.document.root());
    assert_eq!(first, again, "not a fixed point for {input:?}");
}

fn body(doc: &Document) -> NodeId {
    let html = doc
        .walk(doc.root())
        .find(|&id| doc.tag_name(id) == Some("html"))
        .unwrap();
    doc.walk(html)
        .find(|&id| doc.tag_name(id) == Some("body"))
        .unwrap()
}

fn first_tag(doc: &Document, root: NodeId, tag: &str) -> NodeId {
    doc.walk(root)
        .find(|&id| doc.tag_name(id) == Some(tag))
        .unwrap_or_else(|| panic!("no <{tag}> in tree"))
}

fn element_tags(doc: &Document, parent: NodeId) -> Vec<&str> {
    doc.children(parent)
        .iter()
        .filter_map(|&id| {
            if matches!(doc.data(id), Some(NodeData::Element { .. })) {
                doc.tag_name(id)
            } else {
                None
            }
        })
        .collect()
}

// ---- implied tbody ---------------------------------------------------------

#[test]
fn implied_tbody_wraps_a_bare_row() {
    let result = parse("<table><tr><td>x</td></tr></table>");
    let doc = &result.document;
    let table = first_tag(doc, doc.root(), "table");
    assert_eq!(element_tags(doc, table), vec!["tbody"]);
    let tbody = first_tag(doc, table, "tbody");
    assert_eq!(element_tags(doc, tbody), vec!["tr"]);
    assert_eq!(
        doc.serialize(doc.root()),
        "<html><head></head><body><table><tbody><tr><td>x</td></tr></tbody></table></body></html>"
    );
}

#[test]
fn implied_tbody_and_row_wrap_a_bare_cell() {
    assert_tree(
        "<table><td>x</table>",
        "<html><head></head><body><table><tbody><tr><td>x</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn bare_th_also_gets_implied_tbody_and_row() {
    assert_tree(
        "<table><th>h</table>",
        "<html><head></head><body><table><tbody><tr><th>h</th></tr></tbody></table></body></html>",
    );
}

#[test]
fn explicit_tbody_is_not_duplicated() {
    assert_tree(
        "<table><tbody><tr><td>x</table>",
        "<html><head></head><body><table><tbody><tr><td>x</td></tr></tbody></table></body></html>",
    );
    let doc = parse("<table><tbody><tr><td>x</table>").document;
    let mut count = 0;
    for id in doc.walk(doc.root()) {
        if doc.tag_name(id) == Some("tbody") {
            count += 1;
        }
    }
    assert_eq!(count, 1);
}

#[test]
fn several_rows_share_one_implied_tbody() {
    let doc = parse("<table><tr><td>a<tr><td>b</table>").document;
    let table = first_tag(&doc, doc.root(), "table");
    assert_eq!(element_tags(&doc, table), vec!["tbody"]);
    let tbody = first_tag(&doc, table, "tbody");
    assert_eq!(element_tags(&doc, tbody), vec!["tr", "tr"]);
}

// ---- sections, rows, cells -------------------------------------------------

#[test]
fn explicit_sections_are_siblings_under_table() {
    let doc = parse("<table><thead><tr><th>h<tbody><tr><td>b<tfoot><tr><td>f</table>").document;
    let table = first_tag(&doc, doc.root(), "table");
    assert_eq!(element_tags(&doc, table), vec!["thead", "tbody", "tfoot"]);
}

#[test]
fn section_start_tag_closes_the_previous_section() {
    assert_tree(
        "<table><tbody><tr><td>a</tbody><tbody><tr><td>b</table>",
        "<html><head></head><body><table><tbody><tr><td>a</td></tr></tbody><tbody><tr><td>b</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn tbody_end_tag_closes_the_open_row_and_cell() {
    assert_tree(
        "<table><tbody><tr><td>x</tbody></table>",
        "<html><head></head><body><table><tbody><tr><td>x</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn row_start_tag_closes_the_previous_row() {
    let doc = parse("<table><tr><td>a<tr><td>b</table>").document;
    let tbody = first_tag(&doc, doc.root(), "tbody");
    assert_eq!(element_tags(&doc, tbody), vec!["tr", "tr"]);
}

#[test]
fn explicit_row_end_tag_closes_row() {
    assert_tree(
        "<table><tr><td>a</tr><tr><td>b</table>",
        "<html><head></head><body><table><tbody><tr><td>a</td></tr><tr><td>b</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn cell_start_tag_closes_previous_cell() {
    assert_tree(
        "<table><tr><td>a<td>b</table>",
        "<html><head></head><body><table><tbody><tr><td>a</td><td>b</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn cell_end_tag_closes_formatting_inside_it() {
    assert_tree(
        "<table><tr><td><b>x</b></td><td>y</table>",
        "<html><head></head><body><table><tbody><tr><td><b>x</b></td><td>y</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn th_and_td_mix_in_one_row() {
    assert_tree(
        "<table><tr><th>h<td>v</table>",
        "<html><head></head><body><table><tbody><tr><th>h</th><td>v</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn formatting_inside_a_cell_is_not_foster_parented() {
    assert_tree(
        "<table><tr><td><b>x</b></td></tr></table>",
        "<html><head></head><body><table><tbody><tr><td><b>x</b></td></tr></tbody></table></body></html>",
    );
}

#[test]
fn adoption_agency_inside_a_cell_is_preserved() {
    assert_tree(
        "<table><tr><td><b><i>x</b>y</i></td></tr></table>",
        "<html><head></head><body><table><tbody><tr><td><b><i>x</i></b><i>y</i></td></tr></tbody></table></body></html>",
    );
}

#[test]
fn in_select_inside_a_cell_is_preserved() {
    assert_tree(
        "<table><tr><td><select><option>a<option>b</select></td></tr></table>",
        "<html><head></head><body><table><tbody><tr><td><select><option>a</option><option>b</option></select></td></tr></tbody></table></body></html>",
    );
}

// ---- caption ---------------------------------------------------------------

#[test]
fn caption_is_a_direct_child_of_table() {
    let doc = parse("<table><caption>c</caption><tr><td>x</table>").document;
    let table = first_tag(&doc, doc.root(), "table");
    assert_eq!(element_tags(&doc, table), vec!["caption", "tbody"]);
}

#[test]
fn caption_end_tag_closes_caption() {
    assert_tree(
        "<table><caption>c</caption><tr><td>x</table>",
        "<html><head></head><body><table><caption>c</caption><tbody><tr><td>x</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn row_start_tag_closes_open_caption() {
    assert_tree(
        "<table><caption>c<tr><td>x</table>",
        "<html><head></head><body><table><caption>c</caption><tbody><tr><td>x</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn caption_start_tag_closes_previous_caption() {
    assert_tree(
        "<table><caption>a<caption>b</table>",
        "<html><head></head><body><table><caption>a</caption><caption>b</caption></table></body></html>",
    );
}

#[test]
fn table_end_tag_closes_open_caption() {
    assert_tree(
        "<table><caption>c</table>",
        "<html><head></head><body><table><caption>c</caption></table></body></html>",
    );
}

// ---- column group ----------------------------------------------------------

#[test]
fn colgroup_and_col_are_direct_children_of_table() {
    let doc = parse("<table><colgroup><col span=\"2\"></colgroup><tr><td>x</table>").document;
    let table = first_tag(&doc, doc.root(), "table");
    assert_eq!(element_tags(&doc, table), vec!["colgroup", "tbody"]);
    let colgroup = first_tag(&doc, table, "colgroup");
    assert_eq!(element_tags(&doc, colgroup), vec!["col"]);
}

#[test]
fn colgroup_end_tag_closes_group() {
    assert_tree(
        "<table><colgroup><col></colgroup><tr><td>x</table>",
        "<html><head></head><body><table><colgroup><col></colgroup><tbody><tr><td>x</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn section_start_tag_closes_open_colgroup() {
    assert_tree(
        "<table><colgroup><col><tbody><tr><td>x</table>",
        "<html><head></head><body><table><colgroup><col></colgroup><tbody><tr><td>x</td></tr></tbody></table></body></html>",
    );
}

#[test]
fn whitespace_in_colgroup_stays_in_colgroup() {
    assert_tree(
        "<table><colgroup> <col></colgroup></table>",
        "<html><head></head><body><table><colgroup> <col></colgroup></table></body></html>",
    );
}

#[test]
fn non_whitespace_text_closes_colgroup_and_is_fostered() {
    assert_tree(
        "<table><colgroup><col>x</table>",
        "<html><head></head><body>x<table><colgroup><col></colgroup></table></body></html>",
    );
}

// ---- foster parenting ------------------------------------------------------

#[test]
fn misplaced_text_is_foster_parented_before_table() {
    assert_tree(
        "<table>x</table>",
        "<html><head></head><body>x<table></table></body></html>",
    );
}

#[test]
fn misplaced_formatting_is_foster_parented_before_table() {
    assert_tree(
        "<table><b>x</table>",
        "<html><head></head><body><b>x</b><table></table></body></html>",
    );
}

#[test]
fn foster_parented_runs_coalesce_with_adjacent_text() {
    assert_tree(
        "<table>x<b>y</b>z</table>",
        "<html><head></head><body>x<b>y</b>z<table></table></body></html>",
    );
}

#[test]
fn text_after_a_fostered_element_is_fostered_until_the_element_closes() {
    assert_tree(
        "<table><b>x</b>y</table>",
        "<html><head></head><body><b>x</b>y<table></table></body></html>",
    );
}

#[test]
fn text_inside_a_fostered_element_stays_in_it() {
    let doc = parse("<table><b>x</table>").document;
    let body = body(&doc);
    let b = first_tag(&doc, body, "b");
    assert_eq!(doc.text_content(b), "x");
}

#[test]
fn whitespace_in_table_stays_in_table() {
    assert_tree(
        "<table> \n </table>",
        "<html><head></head><body><table> \n </table></body></html>",
    );
}

#[test]
fn comment_in_table_stays_in_table() {
    assert_tree(
        "<table><!--c--></table>",
        "<html><head></head><body><table><!--c--></table></body></html>",
    );
}

#[test]
fn foster_parenting_before_a_nested_table_uses_its_parent() {
    assert_tree(
        "<div><table>x</table></div>",
        "<html><head></head><body><div>x<table></table></div></body></html>",
    );
}

#[test]
fn hidden_input_in_table_is_not_fostered() {
    assert_tree(
        "<table><input type=hidden></table>",
        "<html><head></head><body><table><input type=\"hidden\"></table></body></html>",
    );
}

#[test]
fn ordinary_input_in_table_is_fostered() {
    assert_tree(
        "<table><input></table>",
        "<html><head></head><body><input><table></table></body></html>",
    );
}

#[test]
fn stray_formatting_end_tag_in_table_is_fostered() {
    let result = parse("<table></b>x</table>");
    assert_tree(
        "<table></b>x</table>",
        "<html><head></head><body>x<table></table></body></html>",
    );
    assert!(
        result.errors.iter().any(|e| e.message.contains("</b>")),
        "unmatched formatting end tag must be an error: {:?}",
        result.errors
    );
}

// ---- nested tables and recovery --------------------------------------------

#[test]
fn nested_table_inside_cell_keeps_its_own_tbody() {
    assert_tree(
        "<table><tr><td><table><tr><td>inner</table></td></tr></table>",
        "<html><head></head><body><table><tbody><tr><td><table><tbody><tr><td>inner</td></tr></tbody></table></td></tr></tbody></table></body></html>",
    );
}

#[test]
fn stray_table_related_end_tags_are_ignored_with_errors() {
    let result = parse("<table></tr></td></table>");
    assert_tree(
        "<table></tr></td></table>",
        "<html><head></head><body><table></table></body></html>",
    );
    assert_eq!(result.errors.len(), 2, "{:?}", result.errors);
}

#[test]
fn stray_caption_end_tag_in_table_is_ignored() {
    let result = parse("<table></caption></table>");
    assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
    assert_tree(
        "<table></caption></table>",
        "<html><head></head><body><table></table></body></html>",
    );
}

#[test]
fn nested_table_start_tag_closes_the_previous_table() {
    assert_tree(
        "<table>x<table>y</table>",
        "<html><head></head><body>x<table></table>y<table></table></body></html>",
    );
}

// ---- fixed points ----------------------------------------------------------

#[test]
fn table_inputs_reach_serialization_fixed_points() {
    let inputs = [
        "<table><tr><td>x</td></tr></table>",
        "<table><td>x</table>",
        "<table><tbody><tr><td>x</table>",
        "<table><thead><tr><th>h<tbody><tr><td>b</table>",
        "<table><caption>c<colgroup><col></colgroup></table>",
        "<table>x</table>",
        "<table><b>x</table>",
        "<table> \n </table>",
        "<div><table>x</table></div>",
        "<table><tr><td><table><tr><td>inner</table></td></tr></table>",
        "<table><tr><td><b><i>x</b>y</i></td></tr></table>",
        "<table><tr><td><select><option>a<option>b</select></td></tr></table>",
        "<table><colgroup><col>x</table>",
    ];
    for input in inputs {
        assert_fixed_point(input);
    }
}
