//! Workload definitions: every stage runs a real engine call.
//!
//! A [`Workload`] owns its generated input and, for pipeline stages, a
//! prepared [`Pipeline`]. Preparation (parse the HTML, parse the CSS,
//! precompute styles) happens once, untimed, before measurement; the timed
//! [`Workload::run`] then executes exactly the stage it claims to measure
//! and returns a real work-unit count (nodes, declarations, boxes, pixels
//! or result characters).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gudea_engine::Viewport;
use gudea_network::cache::{lookup as cache_lookup, CacheKey, HttpCache};
use gudea_network::http::{Method, Response};
use gudea_privacy::{Action, Request, ResourceType, RuleSet};
use gudea_renderer::{build_display_list, render_to_canvas, Color};

use crate::cli::Profile;
use crate::generators::{
    gen_cache_urls, gen_css_sheet, gen_flex_css, gen_flex_html, gen_float_css, gen_float_html,
    gen_grid_css, gen_grid_html, gen_html_doc, gen_js_builtins, gen_js_concat, gen_js_fib,
    gen_js_loop, gen_media_vars_css, gen_media_vars_html, gen_privacy_rules, gen_privacy_urls,
    gen_webapi_html, gen_webapi_script,
};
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
    "style-media-vars",
    "layout-flex",
    "layout-float",
    "layout-grid",
    "js-builtins",
    "webapi",
    "http-cache",
    "privacy",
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
    /// Media-query + custom-property style computation at a fixed viewport.
    StyleMediaVars(Pipeline, Viewport),
    /// Flexbox layout of generated flex containers.
    LayoutFlex(Pipeline),
    /// Float layout of generated floated spans and wrap-around text.
    LayoutFloat(Pipeline),
    /// `display: grid` layout (currently the documented block fallback).
    LayoutGrid(Pipeline),
    /// JS `map`/`filter`/`reduce` plus string concatenation via builtins.
    JsBuiltins(String),
    /// WebAPI DOM evaluation: (generated HTML, mutation script).
    WebApi(String, String),
    /// HTTP cache lookups with injected time — no network involved.
    HttpCache(CacheWorkload),
    /// Privacy rule matching over generated request URLs.
    Privacy(PrivacyWorkload),
}

/// Prepared HTTP-cache workload: a populated private cache plus the keys to
/// look up and the injected "now" used for every freshness decision.
struct CacheWorkload {
    cache: HttpCache,
    keys: Vec<CacheKey>,
    now: SystemTime,
}

/// Prepared privacy workload: a compiled rule set and the request URLs to
/// decide against a fixed page host.
struct PrivacyWorkload {
    rules: RuleSet,
    urls: Vec<String>,
    page_host: String,
}

/// Generated input sizes for the subsystem stages, scaled by `--profile`.
/// These are input sizes, not measurements; the harness reports real byte
/// lengths separately.
struct ExtraSizes {
    media_rules: usize,
    flex_rows: usize,
    flex_items: usize,
    float_blocks: usize,
    grid_cells: usize,
    builtins_n: u64,
    webapi_nodes: usize,
    cache_entries: usize,
    privacy_rules: usize,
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
            Kind::StyleMediaVars(p, viewport) => {
                let mut computed = 0usize;
                for &id in &p.elements {
                    let _ = p.engine.compute_with_viewport(&p.doc, id, *viewport);
                    computed += 1;
                }
                computed
            }
            Kind::LayoutFlex(p) | Kind::LayoutFloat(p) | Kind::LayoutGrid(p) => {
                let styles = style_map_for(p);
                let layout = layout_at(p, &styles).expect("generated HTML must lay out");
                count_boxes(&layout.root)
            }
            Kind::JsBuiltins(source) => {
                let value = gudea_javascript::eval_program(source)
                    .expect("generated JavaScript must evaluate");
                value.to_debug_string().len()
            }
            Kind::WebApi(html, script) => {
                let doc = gudea_html::parse(html).document;
                let mut runtime = gudea_webapi::Runtime::from_document(doc);
                let _ = runtime
                    .eval(script)
                    .expect("generated WebAPI script must run");
                let doc = runtime.document();
                doc.walk(doc.root()).count()
            }
            Kind::HttpCache(data) => {
                let mut decisions = 0usize;
                for key in &data.keys {
                    let _ = cache_lookup(data.cache.get(key), data.now);
                    decisions += 1;
                }
                decisions
            }
            Kind::Privacy(data) => {
                let mut blocks = 0usize;
                for url in &data.urls {
                    let request = Request::from_url(url, ResourceType::Script, &data.page_host);
                    if data.rules.check(&request).action == Action::Block {
                        blocks += 1;
                    }
                }
                blocks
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

/// Input sizes for the subsystem stages. All values are deterministic
/// targets; the report carries the real byte length of every input.
fn extra_sizes(profile: Profile) -> ExtraSizes {
    match profile {
        Profile::Small => ExtraSizes {
            media_rules: 8,
            flex_rows: 8,
            flex_items: 6,
            float_blocks: 12,
            grid_cells: 24,
            builtins_n: 120,
            webapi_nodes: 16,
            cache_entries: 32,
            privacy_rules: 24,
        },
        Profile::Medium => ExtraSizes {
            media_rules: 40,
            flex_rows: 40,
            flex_items: 10,
            float_blocks: 80,
            grid_cells: 160,
            builtins_n: 1_500,
            webapi_nodes: 120,
            cache_entries: 200,
            privacy_rules: 160,
        },
        Profile::Large => ExtraSizes {
            media_rules: 150,
            flex_rows: 150,
            flex_items: 16,
            float_blocks: 400,
            grid_cells: 600,
            builtins_n: 8_000,
            webapi_nodes: 500,
            cache_entries: 800,
            privacy_rules: 600,
        },
    }
}

/// Builds all sixteen workloads for `profile`. `html_override`, when present,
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

    let extra = extra_sizes(profile);

    // Media-query + custom-property workload, evaluated at a fixed viewport
    // derived from --width (real media-query evaluation inside compute).
    let media_html = gen_media_vars_html(extra.media_rules);
    let media_css = gen_media_vars_css(extra.media_rules);
    let media_bytes = media_html.len() + media_css.len();
    let media_pipeline = build_pipeline(&media_html, &media_css);
    let media_viewport = Viewport {
        width: width as f32,
        height: VIEWPORT_HEIGHT,
        device_pixel_ratio: 1.0,
        ..Viewport::default()
    };

    // Flexbox, float and grid layout workloads each own a prepared pipeline.
    let flex_html = gen_flex_html(extra.flex_rows, extra.flex_items);
    let flex_css = gen_flex_css();
    let flex_bytes = flex_html.len() + flex_css.len();
    let flex_pipeline = build_pipeline(&flex_html, &flex_css);

    let float_html = gen_float_html(extra.float_blocks);
    let float_css = gen_float_css();
    let float_bytes = float_html.len() + float_css.len();
    let float_pipeline = build_pipeline(&float_html, &float_css);

    let grid_html = gen_grid_html(extra.grid_cells);
    let grid_css = gen_grid_css();
    let grid_bytes = grid_html.len() + grid_css.len();
    let grid_pipeline = build_pipeline(&grid_html, &grid_css);

    // JS builtins workload: map/filter/reduce plus the concat shape.
    let builtins_src = gen_js_builtins(extra.builtins_n);
    let builtins_bytes = builtins_src.len();

    // WebAPI workload: generated HTML plus a deterministic mutation script.
    let webapi_html = gen_webapi_html(extra.webapi_nodes);
    let webapi_script = gen_webapi_script(extra.webapi_nodes);
    let webapi_bytes = webapi_html.len() + webapi_script.len();

    // HTTP cache: every time value is injected; no network call is made.
    let cache_urls = gen_cache_urls(extra.cache_entries);
    let mut cache = HttpCache::new();
    let received = UNIX_EPOCH + Duration::from_secs(1_000);
    let mut cache_bytes = 0usize;
    let mut keys = Vec::with_capacity(cache_urls.len());
    for url in &cache_urls {
        let body = format!("body for {}", url);
        cache_bytes += body.len();
        let mut response = Response::new(200, body.into_bytes());
        response.headers.insert("Cache-Control", "max-age=600");
        let key = CacheKey::new(&Method::Get, url.clone());
        assert!(
            cache.insert(key.clone(), &response, received),
            "generated response must be cacheable"
        );
        keys.push(key);
    }
    let cache_input_bytes = cache_bytes + cache_urls.iter().map(|u| u.len()).sum::<usize>();
    let cache_workload = CacheWorkload {
        cache,
        keys,
        now: received + Duration::from_secs(5),
    };

    // Privacy: a compiled rule set and the requests to decide against it.
    let rules_text = gen_privacy_rules(extra.privacy_rules);
    let parsed_rules = gudea_privacy::parse_rules(&rules_text);
    assert!(parsed_rules.errors.is_empty(), "generated rules must parse");
    let rules = RuleSet::compile(parsed_rules.rules);
    let request_urls = gen_privacy_urls(extra.privacy_rules);
    let privacy_bytes = rules_text.len() + request_urls.iter().map(|u| u.len()).sum::<usize>();
    let privacy_workload = PrivacyWorkload {
        rules,
        urls: request_urls,
        page_host: "page.example".to_string(),
    };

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
        Workload {
            id: "style-media-vars",
            label: "Media query + custom property style compute",
            units: "computed styles",
            input_bytes: media_bytes,
            kind: Kind::StyleMediaVars(media_pipeline, media_viewport),
        },
        Workload {
            id: "layout-flex",
            label: "Flexbox layout",
            units: "layout boxes",
            input_bytes: flex_bytes,
            kind: Kind::LayoutFlex(flex_pipeline),
        },
        Workload {
            id: "layout-float",
            label: "Float layout",
            units: "layout boxes",
            input_bytes: float_bytes,
            kind: Kind::LayoutFloat(float_pipeline),
        },
        Workload {
            id: "layout-grid",
            label: "Grid container layout (display: grid)",
            units: "layout boxes",
            input_bytes: grid_bytes,
            kind: Kind::LayoutGrid(grid_pipeline),
        },
        Workload {
            id: "js-builtins",
            label: "JavaScript: map/filter/reduce + concat",
            units: "result characters",
            input_bytes: builtins_bytes,
            kind: Kind::JsBuiltins(builtins_src),
        },
        Workload {
            id: "webapi",
            label: "WebAPI DOM evaluation + mutation",
            units: "DOM nodes",
            input_bytes: webapi_bytes,
            kind: Kind::WebApi(webapi_html, webapi_script),
        },
        Workload {
            id: "http-cache",
            label: "HTTP cache lookup (injected time)",
            units: "cache lookups",
            input_bytes: cache_input_bytes,
            kind: Kind::HttpCache(cache_workload),
        },
        Workload {
            id: "privacy",
            label: "Privacy rule matching",
            units: "requests blocked",
            input_bytes: privacy_bytes,
            kind: Kind::Privacy(privacy_workload),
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

    const NEW_IDS: &[&str] = &[
        "style-media-vars",
        "layout-flex",
        "layout-float",
        "layout-grid",
        "js-builtins",
        "webapi",
        "http-cache",
        "privacy",
    ];

    fn by_id<'a>(workloads: &'a [Workload], id: &str) -> &'a Workload {
        workloads
            .iter()
            .find(|w| w.id == id)
            .unwrap_or_else(|| panic!("missing workload {id}"))
    }

    #[test]
    fn new_stage_ids_are_registered() {
        for id in NEW_IDS {
            assert!(STAGE_IDS.contains(id), "STAGE_IDS missing {id}");
        }
        assert_eq!(STAGE_IDS.len(), 16);
    }

    #[test]
    fn builds_sixteen_workloads_with_unique_ids() {
        let workloads = build_workloads(Profile::Small, 1280, None);
        assert_eq!(workloads.len(), 16);
        let mut seen = std::collections::HashSet::new();
        for workload in &workloads {
            assert!(seen.insert(workload.id), "duplicate id {}", workload.id);
        }
    }

    #[test]
    fn style_media_vars_produces_real_work() {
        let workloads = build_workloads(Profile::Small, 1280, None);
        let w = by_id(&workloads, "style-media-vars");
        assert_eq!(w.units, "computed styles");
        assert!(w.input_bytes > 0);
        assert!(w.run() > 0);
    }

    #[test]
    fn layout_flex_produces_real_work() {
        let workloads = build_workloads(Profile::Small, 1280, None);
        let w = by_id(&workloads, "layout-flex");
        assert_eq!(w.units, "layout boxes");
        assert!(w.input_bytes > 0);
        assert!(w.run() > 0);
    }

    #[test]
    fn layout_float_produces_real_work() {
        let workloads = build_workloads(Profile::Small, 1280, None);
        let w = by_id(&workloads, "layout-float");
        assert!(w.input_bytes > 0);
        assert!(w.run() > 0);
    }

    #[test]
    fn layout_grid_produces_real_work() {
        let workloads = build_workloads(Profile::Small, 1280, None);
        let w = by_id(&workloads, "layout-grid");
        assert!(w.label.contains("Grid"));
        assert!(w.input_bytes > 0);
        assert!(w.run() > 0);
    }

    #[test]
    fn js_builtins_produces_real_work() {
        let workloads = build_workloads(Profile::Small, 1280, None);
        let w = by_id(&workloads, "js-builtins");
        assert_eq!(w.units, "result characters");
        assert!(w.input_bytes > 0);
        assert!(w.run() > 0);
    }

    #[test]
    fn webapi_produces_real_work() {
        let workloads = build_workloads(Profile::Small, 1280, None);
        let w = by_id(&workloads, "webapi");
        assert_eq!(w.units, "DOM nodes");
        assert!(w.input_bytes > 0);
        assert!(w.run() > 0);
    }

    #[test]
    fn http_cache_produces_real_work() {
        let workloads = build_workloads(Profile::Small, 1280, None);
        let w = by_id(&workloads, "http-cache");
        assert_eq!(w.units, "cache lookups");
        assert!(w.input_bytes > 0);
        assert!(w.run() > 0);
    }

    #[test]
    fn privacy_produces_real_work() {
        let workloads = build_workloads(Profile::Small, 1280, None);
        let w = by_id(&workloads, "privacy");
        assert_eq!(w.units, "requests blocked");
        assert!(w.input_bytes > 0);
        assert!(w.run() > 0);
    }

    #[test]
    fn new_stages_scale_with_profile() {
        let small = build_workloads(Profile::Small, 1280, None);
        let medium = build_workloads(Profile::Medium, 1280, None);
        for id in NEW_IDS {
            assert!(
                by_id(&medium, id).input_bytes > by_id(&small, id).input_bytes,
                "{id} did not scale with --profile"
            );
        }
    }
}
