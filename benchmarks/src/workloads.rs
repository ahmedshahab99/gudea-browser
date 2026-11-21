//! Workload definitions: every stage runs a real engine call.
//!
//! A [`Workload`] owns its generated input and, for pipeline stages, a
//! prepared [`Pipeline`]. Preparation (parse the HTML, parse the CSS,
//! precompute styles) happens once, untimed, before measurement; the timed
//! [`Workload::run`] then executes exactly the stage it claims to measure
//! and returns a real work-unit count (nodes, declarations, boxes, pixels
//! or result characters).

use gudea_renderer::{build_display_list, render_to_canvas, Color};

use crate::cli::Profile;
use crate::generators::{gen_css_sheet, gen_html_doc, gen_js_concat, gen_js_fib, gen_js_loop};
use crate::pipeline::{
    build_pipeline, count_boxes, count_decls, layout_at, style_map_for, Pipeline, VIEWPORT_HEIGHT,
};

/// Stable stage identifiers accepted by `--stage` and printed in reports.
pub const STAGE_IDS: &[&str] = &[
    "html-parse",
    "css-parse",
    "style-compute",
    "layout",
    "render",
    "js-fib",
    "js-loop",
    "js-concat",
];

/// One measured engine stage with its prepared input.
pub struct Workload {
    /// Stable identifier (also the `--stage` selector).
    pub id: &'static str,
    /// Human-readable stage name for the text report.
    pub label: &'static str,
    /// What [`Self::run`]'s return value counts.
    pub units: &'static str,
    /// Actual byte length of the input fed to this stage.
    pub input_bytes: usize,
    kind: Kind,
}

enum Kind {
    HtmlParse(String),
    CssParse(String),
    StyleCompute(Pipeline),
    Layout(Pipeline),
    Render(Pipeline, u32),
    Js(String),
}

impl Workload {
    /// Runs this stage once and returns the measured work-unit count.
    ///
    /// This is the closure `time_iterations` times; no caching and no
    /// synthetic results are involved.
    pub fn run(&self) -> usize {
        match &self.kind {
            Kind::HtmlParse(source) => {
                let parsed = gudea_html::parse(source);
                parsed.document.walk(parsed.document.root()).count()
            }
            Kind::CssParse(css) => {
                let parsed = gudea_css::parse_stylesheet(css);
                count_decls(&parsed.stylesheet.rules)
            }
            Kind::StyleCompute(p) => {
                let mut computed = 0usize;
                for &id in &p.elements {
                    let _ = p.engine.compute(&p.doc, id);
                    computed += 1;
                }
                computed
            }
            Kind::Layout(p) => {
                let styles = style_map_for(p);
                let layout = layout_at(p, &styles).expect("generated HTML must lay out");
                count_boxes(&layout.root)
            }
            Kind::Render(p, width) => {
                let styles = style_map_for(p);
                let layout = layout_at(p, &styles).expect("generated HTML must lay out");
                let list = build_display_list(&layout.root);
                let white = Color {
                    r: 255,
                    g: 255,
                    b: 255,
                    a: 255,
                };
                let canvas = render_to_canvas(
                    &list,
                    *width as usize,
                    VIEWPORT_HEIGHT as usize,
                    Some(white),
                );
                canvas.width() * canvas.height()
            }
            Kind::Js(source) => {
                let value = gudea_javascript::eval_program(source)
                    .expect("generated JavaScript must evaluate");
                value.to_debug_string().len()
            }
        }
    }
}

/// Generated input sizes for one profile. All values are documented here
/// rather than hidden in the generators so a report reader can reproduce
/// the exact input from `--profile` alone.
fn sizes(profile: Profile) -> (usize, usize, u32, u64, u64) {
    match profile {
        Profile::Small => (16 * 1024, 50, 15, 2_000, 200),
        Profile::Medium => (128 * 1024, 400, 18, 20_000, 1_500),
        Profile::Large => (512 * 1024, 1_500, 20, 100_000, 5_000),
    }
}

/// Builds all eight workloads for `profile`. `html_override`, when present,
/// replaces the generated HTML only for the `html-parse` stage; the
/// pipeline stages continue to use generated input so their numbers stay
/// comparable across runs.
pub fn build_workloads(
    profile: Profile,
    width: u32,
    html_override: Option<String>,
) -> Vec<Workload> {
    let (html_bytes, css_rules, fib_n, loop_iters, concat_appends) = sizes(profile);
    let generated_html = gen_html_doc(html_bytes);
    let html = html_override.unwrap_or_else(|| generated_html.clone());
    let css = gen_css_sheet(css_rules);
    let html_input_bytes = html.len();
    let css_input_bytes = css.len();

    // Prepared pipelines for the style/layout/render stages. Each stage
    // owns its own pipeline; construction is setup work and is never timed.
    let style_pipeline = build_pipeline(&generated_html, &css);
    let layout_pipeline = build_pipeline(&generated_html, &css);
    let render_pipeline = build_pipeline(&generated_html, &css);

    vec![
        Workload {
            id: "html-parse",
            label: "HTML tokenize + tree build",
            units: "nodes/tree",
            input_bytes: html_input_bytes,
            kind: Kind::HtmlParse(html),
        },
        Workload {
            id: "css-parse",
            label: "CSS tokenize + parse",
            units: "declarations",
            input_bytes: css_input_bytes,
            kind: Kind::CssParse(css),
        },
        Workload {
            id: "style-compute",
            label: "Selector match + cascade + compute",
            units: "computed styles",
            input_bytes: html_input_bytes + css_input_bytes,
            kind: Kind::StyleCompute(style_pipeline),
        },
        Workload {
            id: "layout",
            label: "Box tree + block/inline layout",
            units: "layout boxes",
            input_bytes: html_input_bytes + css_input_bytes,
            kind: Kind::Layout(layout_pipeline),
        },
        Workload {
            id: "render",
            label: "Display list + software raster",
            units: "rasterized pixels",
            input_bytes: html_input_bytes + css_input_bytes,
            kind: Kind::Render(render_pipeline, width),
        },
        Workload {
            id: "js-fib",
            label: "JavaScript: recursive fibonacci",
            units: "result characters",
            input_bytes: gen_js_fib(fib_n).len(),
            kind: Kind::Js(gen_js_fib(fib_n)),
        },
        Workload {
            id: "js-loop",
            label: "JavaScript: counted arithmetic loop",
            units: "result characters",
            input_bytes: gen_js_loop(loop_iters).len(),
            kind: Kind::Js(gen_js_loop(loop_iters)),
        },
        Workload {
            id: "js-concat",
            label: "JavaScript: string concatenation loop",
            units: "result characters",
            input_bytes: gen_js_concat(concat_appends, "abcd").len(),
            kind: Kind::Js(gen_js_concat(concat_appends, "abcd")),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_every_stage_with_positive_units() {
        for profile in [Profile::Small, Profile::Medium] {
            let workloads = build_workloads(profile, 1280, None);
            assert_eq!(workloads.len(), STAGE_IDS.len());
            for (workload, id) in workloads.iter().zip(STAGE_IDS.iter()) {
                assert_eq!(workload.id, *id);
                assert!(workload.input_bytes > 0, "{} has no input", workload.id);
                assert!(workload.run() > 0, "{} produced no work units", workload.id);
            }
        }
    }

    #[test]
    fn html_override_only_reaches_the_html_stage() {
        let workloads = build_workloads(Profile::Small, 1280, Some("<p>hi</p>".to_string()));
        assert_eq!(workloads[0].input_bytes, 9);
        assert!(workloads[1].input_bytes > 100);
    }
}
