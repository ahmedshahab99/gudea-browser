//! Integration tests for the documented SVG/MathML foreign-content subset.
//!
//! These exercise real structure through the `gudea_dom` API: namespaces on
//! `NodeData::Element`, adjusted attribute names, self-closing foreign
//! elements, HTML integration points, breakout recovery and the
//! parse -> serialize -> parse fixed point.

use gudea_dom::{Document, Namespace, NodeData, NodeId};
use gudea_html::parse;

// ---- helpers ---------------------------------------------------------------

fn body(doc: &Document) -> NodeId {
    doc.walk(doc.root())
        .find(|&id| doc.tag_name(id) == Some("body"))
        .expect("document has a body")
}

fn find(doc: &Document, tag: &str) -> Option<NodeId> {
    doc.walk(doc.root())
        .find(|&id| doc.tag_name(id) == Some(tag))
}

fn require(doc: &Document, tag: &str) -> NodeId {
    find(doc, tag)
        .unwrap_or_else(|| panic!("no <{tag}> element in {:?}", doc.serialize(doc.root())))
}

/// Direct element children of `parent`.
fn element_children(doc: &Document, parent: NodeId) -> Vec<NodeId> {
    doc.children(parent)
        .iter()
        .copied()
        .filter(|&id| doc.data(id).is_some_and(NodeData::is_element))
        .collect()
}

/// A canonical digest of the tree, including namespaces and attribute case.
/// Used to verify that re-parsing a serialization recreates the same tree.
fn digest(doc: &Document) -> String {
    let mut out = String::new();
    for id in doc.walk(doc.root()) {
        match doc.data(id) {
            Some(NodeData::Element {
                tag_name,
                attributes,
                namespace,
            }) => {
                out.push_str(&format!("E({namespace:?},{tag_name},"));
                for attr in attributes {
                    out.push_str(&format!("{}={};", attr.name, attr.value));
                }
                out.push(')');
            }
            Some(NodeData::Text(text)) => out.push_str(&format!("T({text})")),
            Some(NodeData::Comment(data)) => out.push_str(&format!("C({data})")),
            Some(NodeData::Doctype { name, .. }) => out.push_str(&format!("D({name})")),
            Some(NodeData::Document) => out.push('R'),
            Some(NodeData::DocumentFragment) => out.push('F'),
            None => out.push('?'),
        }
    }
    out
}

/// Parses `source`, serializes, re-parses and returns `(serialized, tree_digest)`.
fn round_trip(source: &str) -> (String, String) {
    let first = parse(source).document;
    let serialized = first.serialize(first.root());
    let second = parse(&serialized).document;
    assert_eq!(
        digest(&first),
        digest(&second),
        "tree changed after round trip"
    );
    assert_eq!(
        serialized,
        second.serialize(second.root()),
        "serialization is unstable"
    );
    (serialized, digest(&first))
}

// ---- SVG namespace ---------------------------------------------------------

#[test]
fn svg_element_is_in_svg_namespace() {
    let doc = parse("<svg></svg>").document;
    let svg = require(&doc, "svg");
    assert_eq!(doc.namespace(svg), Namespace::Svg);
    assert_eq!(doc.parent(svg), Some(body(&doc)));
}

#[test]
fn ordinary_html_elements_stay_in_html_namespace() {
    let doc = parse("<div><span>x</span></div>").document;
    let div = require(&doc, "div");
    let span = require(&doc, "span");
    assert_eq!(doc.namespace(div), Namespace::Html);
    assert_eq!(doc.namespace(span), Namespace::Html);
}

#[test]
fn nested_svg_and_g_are_svg_namespace() {
    let doc = parse("<svg><g><circle r='1'/></g></svg>").document;
    for tag in ["svg", "g", "circle"] {
        assert_eq!(doc.namespace(require(&doc, tag)), Namespace::Svg, "<{tag}>");
    }
    let g = require(&doc, "g");
    assert_eq!(doc.parent(require(&doc, "circle")), Some(g));
}

#[test]
fn svg_tag_names_are_case_adjusted() {
    let doc =
        parse("<svg><linearGradient><feGaussianBlur/><clipPath/></linearGradient></svg>").document;
    assert!(find(&doc, "linearGradient").is_some());
    assert!(find(&doc, "feGaussianBlur").is_some());
    assert!(find(&doc, "clipPath").is_some());
    // The lowercased spellings are not present as adjusted DOM tag names.
    assert!(find(&doc, "lineargradient").is_none());
}

#[test]
fn svg_viewbox_attribute_is_case_adjusted() {
    let doc = parse("<svg viewBox='0 0 10 10'></svg>").document;
    let svg = require(&doc, "svg");
    assert_eq!(doc.attributes(svg)[0].name, "viewBox");
    assert_eq!(doc.attribute(svg, "viewbox"), Some("0 0 10 10"));
}

#[test]
fn svg_preserve_aspect_ratio_attribute_is_case_adjusted() {
    let doc = parse("<svg preserveAspectRatio='xMidYMid meet'></svg>").document;
    let svg = require(&doc, "svg");
    assert_eq!(doc.attributes(svg)[0].name, "preserveAspectRatio");
}

#[test]
fn svg_gradient_attributes_are_case_adjusted() {
    let doc = parse(
        "<svg><linearGradient gradientUnits='userSpaceOnUse' \
         gradientTransform='rotate(30)'/></svg>",
    )
    .document;
    let gradient = require(&doc, "linearGradient");
    let names: Vec<&str> = doc
        .attributes(gradient)
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    assert_eq!(names, vec!["gradientUnits", "gradientTransform"]);
}

#[test]
fn full_svg_attribute_case_table() {
    // Every pair is (tokenizer spelling, adjusted DOM spelling).
    let pairs: &[(&str, &str)] = &[
        ("attributename", "attributeName"),
        ("attributetype", "attributeType"),
        ("basefrequency", "baseFrequency"),
        ("baseprofile", "baseProfile"),
        ("calcmode", "calcMode"),
        ("clippathunits", "clipPathUnits"),
        ("diffuseconstant", "diffuseConstant"),
        ("edgemode", "edgeMode"),
        ("filterunits", "filterUnits"),
        ("glyphref", "glyphRef"),
        ("gradienttransform", "gradientTransform"),
        ("gradientunits", "gradientUnits"),
        ("kernelmatrix", "kernelMatrix"),
        ("kernelunitlength", "kernelUnitLength"),
        ("keypoints", "keyPoints"),
        ("keysplines", "keySplines"),
        ("keytimes", "keyTimes"),
        ("lengthadjust", "lengthAdjust"),
        ("limitingconeangle", "limitingConeAngle"),
        ("markerheight", "markerHeight"),
        ("markerunits", "markerUnits"),
        ("markerwidth", "markerWidth"),
        ("maskcontentunits", "maskContentUnits"),
        ("maskunits", "maskUnits"),
        ("numoctaves", "numOctaves"),
        ("pathlength", "pathLength"),
        ("patterncontentunits", "patternContentUnits"),
        ("patterntransform", "patternTransform"),
        ("patternunits", "patternUnits"),
        ("pointsatx", "pointsAtX"),
        ("pointsaty", "pointsAtY"),
        ("pointsatz", "pointsAtZ"),
        ("preservealpha", "preserveAlpha"),
        ("preserveaspectratio", "preserveAspectRatio"),
        ("primitiveunits", "primitiveUnits"),
        ("refx", "refX"),
        ("refy", "refY"),
        ("repeatcount", "repeatCount"),
        ("repeatdur", "repeatDur"),
        ("requiredextensions", "requiredExtensions"),
        ("requiredfeatures", "requiredFeatures"),
        ("specularconstant", "specularConstant"),
        ("specularexponent", "specularExponent"),
        ("spreadmethod", "spreadMethod"),
        ("startoffset", "startOffset"),
        ("stddeviation", "stdDeviation"),
        ("stitchtiles", "stitchTiles"),
        ("surfacescale", "surfaceScale"),
        ("systemlanguage", "systemLanguage"),
        ("tablevalues", "tableValues"),
        ("targetx", "targetX"),
        ("targety", "targetY"),
        ("textlength", "textLength"),
        ("viewbox", "viewBox"),
        ("viewtarget", "viewTarget"),
        ("xchannelselector", "xChannelSelector"),
        ("ychannelselector", "yChannelSelector"),
        ("zoomandpan", "zoomAndPan"),
    ];
    let attrs: String = pairs
        .iter()
        .map(|(from, _)| format!("{from}='v'"))
        .collect::<Vec<_>>()
        .join(" ");
    let doc = parse(&format!("<svg {attrs}></svg>")).document;
    let svg = require(&doc, "svg");
    let stored: Vec<&str> = doc
        .attributes(svg)
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    let expected: Vec<&str> = pairs.iter().map(|(_, to)| *to).collect();
    assert_eq!(stored, expected);
}

#[test]
fn svg_unknown_attribute_is_lowercased() {
    let doc = parse("<svg fooBar='x'></svg>").document;
    let svg = require(&doc, "svg");
    assert_eq!(doc.attributes(svg)[0].name, "foobar");
}

#[test]
fn xlink_and_xmlns_attributes_keep_qualified_names() {
    let doc =
        parse("<svg xmlns:xlink='http://x'>\n<use xlink:href='#a' xml:space='preserve'/>\n</svg>")
            .document;
    let use_el = require(&doc, "use");
    let names: Vec<&str> = doc
        .attributes(use_el)
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    assert_eq!(names, vec!["xlink:href", "xml:space"]);
    let svg = require(&doc, "svg");
    assert_eq!(doc.attributes(svg)[0].name, "xmlns:xlink");
}

#[test]
fn svg_self_closing_element_is_empty_and_popped() {
    let doc = parse("<svg><circle r='1'/><rect/></svg>").document;
    let svg = require(&doc, "svg");
    let children = element_children(&doc, svg);
    assert_eq!(children.len(), 2);
    assert_eq!(doc.children(children[0]).len(), 0);
    assert_eq!(doc.children(children[1]).len(), 0);
    assert_eq!(doc.tag_name(children[0]), Some("circle"));
    assert_eq!(doc.tag_name(children[1]), Some("rect"));
}

#[test]
fn self_closing_svg_root_is_empty_and_error_free() {
    let result = parse("<svg/>");
    let svg = require(&result.document, "svg");
    assert_eq!(doc_children_len(&result.document, svg), 0);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

fn doc_children_len(doc: &Document, id: NodeId) -> usize {
    doc.children(id).len()
}

#[test]
fn self_closing_html_element_still_records_an_error() {
    let result = parse("<div/>");
    assert!(result
        .errors
        .iter()
        .any(|e| e.message.contains("self-closing")));
}

#[test]
fn end_svg_exits_foreign_content() {
    let doc = parse("<svg><circle/></svg><div>x</div>").document;
    let svg = require(&doc, "svg");
    let div = require(&doc, "div");
    assert_eq!(doc.namespace(div), Namespace::Html);
    assert_eq!(doc.parent(div), Some(body(&doc)));
    assert_eq!(doc.parent(svg), Some(body(&doc)));
}

#[test]
fn end_svg_inside_g_pops_through_to_html() {
    let doc = parse("<svg><g><circle/></g></svg><p>x</p>").document;
    let p = require(&doc, "p");
    assert_eq!(doc.namespace(p), Namespace::Html);
    assert_eq!(doc.parent(p), Some(body(&doc)));
}

#[test]
fn unclosed_svg_at_eof_leaves_svg_open() {
    let doc = parse("<svg><circle/></svg><span>x</span>").document;
    assert_eq!(doc.namespace(require(&doc, "span")), Namespace::Html);
}

// ---- HTML integration points -----------------------------------------------

#[test]
fn foreign_object_switches_back_to_html() {
    let doc = parse("<svg><foreignObject><div id='x'>hi</div></foreignObject></svg>").document;
    let foreign = require(&doc, "foreignObject");
    assert_eq!(doc.namespace(foreign), Namespace::Svg);
    let div = require(&doc, "div");
    assert_eq!(doc.namespace(div), Namespace::Html);
    assert_eq!(doc.parent(div), Some(foreign));
    assert_eq!(doc.text_content(div), "hi");
}

#[test]
fn foreign_object_children_use_html_formatting_rules() {
    let doc = parse("<svg><foreignObject><p><b>x</b></p></foreignObject></svg>").document;
    assert_eq!(doc.namespace(require(&doc, "b")), Namespace::Html);
    assert_eq!(doc.namespace(require(&doc, "p")), Namespace::Html);
}

#[test]
fn desc_and_title_are_html_integration_points() {
    let doc = parse("<svg><title><b>t</b></title><desc><i>d</i></desc></svg>").document;
    assert_eq!(doc.namespace(require(&doc, "b")), Namespace::Html);
    assert_eq!(doc.namespace(require(&doc, "i")), Namespace::Html);
}

#[test]
fn foreign_object_then_more_svg_content() {
    let doc = parse("<svg><foreignObject><span>x</span></foreignObject><circle/></svg>").document;
    let circle = require(&doc, "circle");
    assert_eq!(doc.namespace(circle), Namespace::Svg);
    let foreign = require(&doc, "foreignObject");
    assert_eq!(doc.parent(circle), Some(require(&doc, "svg")));
    assert_eq!(doc.parent(require(&doc, "span")), Some(foreign));
}

#[test]
fn nested_svg_inside_foreign_object_is_svg() {
    let doc = parse("<svg><foreignObject><svg><circle/></svg></foreignObject></svg>").document;
    let svgs: Vec<NodeId> = doc
        .walk(doc.root())
        .filter(|&id| doc.tag_name(id) == Some("svg"))
        .collect();
    assert_eq!(svgs.len(), 2);
    assert!(svgs.iter().all(|&id| doc.namespace(id) == Namespace::Svg));
}

// ---- MathML ----------------------------------------------------------------

#[test]
fn math_element_is_in_mathml_namespace() {
    let doc = parse("<math></math>").document;
    let math = require(&doc, "math");
    assert_eq!(doc.namespace(math), Namespace::MathMl);
    assert_eq!(doc.parent(math), Some(body(&doc)));
}

#[test]
fn mathml_token_elements_keep_their_text() {
    let doc =
        parse("<math><mi>x</mi><mo>+</mo><mn>1</mn><ms>y</ms><mtext>t</mtext></math>").document;
    for (tag, text) in [
        ("mi", "x"),
        ("mo", "+"),
        ("mn", "1"),
        ("ms", "y"),
        ("mtext", "t"),
    ] {
        let el = require(&doc, tag);
        assert_eq!(doc.namespace(el), Namespace::MathMl, "<{tag}>");
        assert_eq!(doc.text_content(el), text, "<{tag}>");
    }
}

#[test]
fn mathml_definitionurl_is_case_adjusted() {
    let doc = parse("<math><mi definitionurl='http://x'>a</mi></math>").document;
    let mi = require(&doc, "mi");
    assert_eq!(doc.attributes(mi)[0].name, "definitionURL");
}

#[test]
fn annotation_xml_text_html_is_html_integration_point() {
    let doc =
        parse("<math><annotation-xml encoding='text/html'><div>x</div></annotation-xml></math>")
            .document;
    let annotation = require(&doc, "annotation-xml");
    assert_eq!(doc.namespace(annotation), Namespace::MathMl);
    let div = require(&doc, "div");
    assert_eq!(doc.namespace(div), Namespace::Html);
    assert_eq!(doc.parent(div), Some(annotation));
}

#[test]
fn annotation_xml_encoding_is_case_insensitive_and_lowercased() {
    let doc = parse("<math><annotation-xml encoding='TEXT/HTML'><b>x</b></annotation-xml></math>")
        .document;
    let annotation = require(&doc, "annotation-xml");
    assert_eq!(doc.attribute(annotation, "encoding"), Some("text/html"));
    assert_eq!(doc.namespace(require(&doc, "b")), Namespace::Html);
}

#[test]
fn annotation_xml_xhtml_encoding_is_html_integration_point() {
    let doc = parse(
        "<math><annotation-xml encoding='application/xhtml+xml'><p>x</p></annotation-xml></math>",
    )
    .document;
    assert_eq!(doc.namespace(require(&doc, "p")), Namespace::Html);
}

#[test]
fn annotation_xml_without_html_encoding_stays_foreign() {
    let doc = parse("<math><annotation-xml><mi>x</mi></annotation-xml></math>").document;
    let annotation = require(&doc, "annotation-xml");
    assert_eq!(doc.attribute(annotation, "encoding"), None);
    assert_eq!(doc.namespace(require(&doc, "mi")), Namespace::MathMl);
}

#[test]
fn mathml_self_closing_token_has_no_children() {
    let doc = parse("<math><mi/><mo>+</mo></math>").document;
    let mi = require(&doc, "mi");
    assert_eq!(doc.children(mi).len(), 0);
    assert_eq!(doc.text_content(require(&doc, "mo")), "+");
}

// ---- recovery and breakout -------------------------------------------------

#[test]
fn html_breakout_tag_closes_foreign_content() {
    let result = parse("<svg><g><div>x</div></svg>");
    let div = require(&result.document, "div");
    assert_eq!(result.document.namespace(div), Namespace::Html);
    assert_eq!(result.document.parent(div), Some(body(&result.document)));
    assert!(result
        .errors
        .iter()
        .any(|e| e.message.contains("broke out of foreign content")));
}

#[test]
fn breakout_preserves_svg_children_before_the_break() {
    let doc = parse("<svg><circle/><span>x</span></svg>").document;
    let svg = require(&doc, "svg");
    let circle = require(&doc, "circle");
    assert_eq!(doc.parent(circle), Some(svg));
    assert_eq!(doc.namespace(require(&doc, "span")), Namespace::Html);
}

#[test]
fn unknown_foreign_tag_is_inserted_in_current_namespace() {
    let doc = parse("<svg><bogus><circle/></bogus></svg>").document;
    let bogus = require(&doc, "bogus");
    assert_eq!(doc.namespace(bogus), Namespace::Svg);
    assert_eq!(doc.parent(require(&doc, "circle")), Some(bogus));
}

#[test]
fn stray_end_tag_in_foreign_content_records_error() {
    let result = parse("<svg></g></svg>");
    assert!(result
        .errors
        .iter()
        .any(|e| e.message.contains("stray </g>")));
}

#[test]
fn end_tag_closes_nearest_matching_foreign_ancestor() {
    let doc = parse("<svg><g><circle/></g></svg><div>x</div>").document;
    assert_eq!(doc.namespace(require(&doc, "div")), Namespace::Html);
    assert!(find(&doc, "g").is_some());
}

#[test]
fn html_after_math_exits_foreign_content() {
    let doc = parse("<math><mi>x</mi></math><div>y</div>").document;
    assert_eq!(doc.namespace(require(&doc, "div")), Namespace::Html);
}

// ---- serialization fixed points -------------------------------------------

#[test]
fn fixed_point_svg_self_closing() {
    let (serialized, _) = round_trip("<svg><circle r='1'/><rect/></svg>");
    assert_eq!(
        serialized,
        "<html><head></head><body><svg><circle r=\"1\"/><rect/></svg></body></html>"
    );
}

#[test]
fn fixed_point_svg_attribute_case() {
    let (serialized, _) = round_trip("<svg viewBox='0 0 10 10' preserveAspectRatio='none'></svg>");
    assert!(serialized.contains("viewBox=\"0 0 10 10\""), "{serialized}");
    assert!(
        serialized.contains("preserveAspectRatio=\"none\""),
        "{serialized}"
    );
}

#[test]
fn fixed_point_nested_svg_groups() {
    let (serialized, _) = round_trip("<svg><g><g><circle/></g></g></svg>");
    assert_eq!(
        serialized,
        "<html><head></head><body><svg><g><g><circle/></g></g></svg></body></html>"
    );
}

#[test]
fn fixed_point_foreign_object() {
    let (serialized, _) =
        round_trip("<svg><foreignObject><div class='x'>hi</div></foreignObject></svg>");
    assert!(
        serialized.contains("<foreignObject><div class=\"x\">hi</div></foreignObject>"),
        "{serialized}"
    );
}

#[test]
fn fixed_point_mathml_tokens() {
    let (serialized, _) = round_trip("<math><mi>x</mi><mo>+</mo><mn>1</mn><mtext>t</mtext></math>");
    assert!(
        serialized.contains("<math><mi>x</mi><mo>+</mo><mn>1</mn><mtext>t</mtext></math>"),
        "{serialized}"
    );
}

#[test]
fn fixed_point_mixed_html_and_foreign() {
    let source = "<div>a</div><svg viewBox='0 0 1 1'><g><circle r='1'/></g></svg><p>b</p>";
    let (serialized, _) = round_trip(source);
    assert!(serialized.contains("<div>a</div>"), "{serialized}");
    assert!(serialized.contains("<p>b</p>"), "{serialized}");
    assert!(serialized.contains("viewBox=\"0 0 1 1\""), "{serialized}");
}

#[test]
fn fixed_point_svg_tag_case_adjustment() {
    let (serialized, _) = round_trip("<svg><linearGradient gradientUnits='userSpaceOnUse'/></svg>");
    assert!(
        serialized.contains("<linearGradient gradientUnits=\"userSpaceOnUse\"/>"),
        "{serialized}"
    );
}

#[test]
fn fixed_point_broken_foreign_markup() {
    let source = "<svg><bogus><circle/></bogus><div>break</div></svg>";
    let (_, digest) = round_trip(source);
    assert!(digest.contains("Svg,bogus"), "{digest}");
    assert!(digest.contains("Html,div"), "{digest}");
}
