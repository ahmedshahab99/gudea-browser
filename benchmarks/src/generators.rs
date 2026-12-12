//! Deterministic workload source generators — std-only, no RNG.
//!
//! All generators are pure functions of their size parameters: the same
//! call always produces byte-identical input, so a live run is reproducible
//! from the command line alone. Generated sizes are approximate targets;
//! the harness reports the *actual* byte length of every input it feeds to
//! the engine.

/// The workspace HTML integration fixture (`tests/fixtures/sample.html`).
pub const FIXTURE_HTML: &str = include_str!("../../tests/fixtures/sample.html");

/// Generates an HTML document of roughly `target_bytes` bytes built from
/// nested divs, tables and text paragraphs (plus a small `<style>` block
/// and an entity reference, so tokenization exercises real paths).
pub fn gen_html_doc(target_bytes: usize) -> String {
    let mut s = String::with_capacity(target_bytes + 256);
    s.push_str(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <title>gudea-bench generated document</title>\n<style>\n\
         body { margin: 8px; color: #222; }\n.row { padding: 4px 8px; }\n\
         .cell { display: inline-block; }\ntable { border-collapse: collapse; }\n\
         td { padding: 2px 6px; }\n</style>\n</head>\n<body>\n",
    );
    let mut i = 0usize;
    while s.len() < target_bytes {
        match i % 3 {
            0 => {
                // Nested divs, depth varying with the block index.
                let depth = 3 + (i % 5);
                for d in 0..depth {
                    s.push_str("<div class=\"nest-");
                    push_num(&mut s, i);
                    s.push_str(" depth-");
                    push_num(&mut s, d);
                    s.push_str("\">");
                    s.push_str("<span class=\"label\">row ");
                    push_num(&mut s, i);
                    s.push_str(" level ");
                    push_num(&mut s, d);
                    s.push_str(" &amp; more</span>\n");
                }
                for _ in 0..depth {
                    s.push_str("</div>\n");
                }
            }
            1 => {
                // A small table.
                s.push_str("<table class=\"grid-");
                push_num(&mut s, i);
                s.push_str("\">\n");
                for r in 0..3 {
                    s.push_str("<tr>");
                    for c in 0..4 {
                        s.push_str("<td>r");
                        push_num(&mut s, r);
                        s.push('c');
                        push_num(&mut s, c);
                        s.push_str(" cell ");
                        push_num(&mut s, i);
                        s.push_str("</td>");
                    }
                    s.push_str("</tr>\n");
                }
                s.push_str("</table>\n");
            }
            _ => {
                // A text paragraph.
                s.push_str("<p class=\"note-");
                push_num(&mut s, i);
                s.push_str(
                    "\">Lorem ipsum dolor sit amet, consectetur adipiscing \
                     elit, sed do eiusmod tempor incididunt ut labore #",
                );
                push_num(&mut s, i);
                s.push_str(" et dolore magna aliqua.</p>\n");
            }
        }
        i += 1;
    }
    s.push_str("</body>\n</html>\n");
    s
}

/// Generates a CSS sheet with exactly `n_rules` top-level rules mixing
/// simple, descendant, child and structural selectors with 2–4
/// declarations each.
pub fn gen_css_sheet(n_rules: usize) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(n_rules * 96);
    for i in 0..n_rules {
        match i % 4 {
            0 => {
                let _ = writeln!(
                    s,
                    "div.row-{} {{ margin: {}px {}px; color: #336699; font-size: {}px; }}",
                    i,
                    i % 12,
                    (i + 3) % 9,
                    10 + (i % 14)
                );
            }
            1 => {
                let _ = writeln!(
                    s,
                    "table.grid-{} td:nth-child({}) {{ padding: 2px 4px; border: 1px solid #ccc; }}",
                    i,
                    1 + (i % 3)
                );
            }
            2 => {
                let _ = writeln!(
                    s,
                    "#item-{} > p.note-{} {{ background: #f4f4f4; line-height: {}; }}",
                    i,
                    i,
                    12 + (i % 8)
                );
            }
            _ => {
                let _ = writeln!(
                    s,
                    "p.note-{}, li.item-{}, span.hl-{} {{ display: block; width: {}%; }}",
                    i,
                    i,
                    i,
                    25 + (i % 70)
                );
            }
        }
    }
    s
}

/// Generated JS: naive recursive `fib(n)`; the program's completion value
/// is `fib(n)`.
pub fn gen_js_fib(n: u32) -> String {
    format!(
        "function fib(n) {{\n  if (n < 2) {{ return n; }}\n  \
         return fib(n - 1) + fib(n - 2);\n}}\nfib({})\n",
        n
    )
}

/// Generated JS: a counting loop of `iters` iterations with a little
/// arithmetic in the body; the completion value is the accumulator.
pub fn gen_js_loop(iters: u64) -> String {
    format!(
        "var acc = 0;\nfor (var i = 0; i < {}; i++) {{\n  acc = acc + i * 2 - 1;\n}}\nacc\n",
        iters
    )
}

/// Generated JS: `appends` string concatenations of `chunk`; the
/// completion value is the resulting string (the harness checks its
/// length).
pub fn gen_js_concat(appends: u64, chunk: &str) -> String {
    format!(
        "var s = \"\";\nvar chunk = \"{}\";\nfor (var i = 0; i < {}; i++) {{\n  \
         s = s + chunk;\n}}\ns\n",
        chunk, appends
    )
}

// ---------------------------------------------------------------------------
// Generators for the subsystem stages. Like the originals, these are pure
// functions of their size arguments: no RNG, no clock, byte-identical output
// for identical input. The harness reports the *actual* byte length of every
// generated input, so these sizes are targets, not claimed measurements.
// ---------------------------------------------------------------------------

/// Generates an HTML document with `n` classed `<section>` cards for the
/// media-query + custom-property style workload.
pub fn gen_media_vars_html(n: usize) -> String {
    let mut s = String::with_capacity(n * 64 + 128);
    s.push_str("<!DOCTYPE html>\n<html><head><title>media-vars</title></head><body><main>\n");
    for i in 0..n {
        s.push_str(&format!(
            "<section class=\"card-{}\"><p>card text {}</p></section>\n",
            i, i
        ));
    }
    s.push_str("</main></body></html>\n");
    s
}

/// Generates a CSS sheet with custom properties (`--x`), `var()` substitution
/// and `@media` blocks whose rules only apply above a viewport width.
pub fn gen_media_vars_css(n: usize) -> String {
    let mut s = String::with_capacity(n * 160 + 96);
    s.push_str(":root { --brand: #123456; --gap: 4px; }\n");
    for i in 0..n {
        s.push_str(&format!(
            ".card-{} {{ --accent: #654321; line-height: {}; }}\n",
            i,
            12 + (i % 8)
        ));
        s.push_str(&format!(
            "@media (min-width: 600px) {{\n  .card-{} {{ color: var(--brand); padding-left: var(--gap); }}\n}}\n",
            i
        ));
        s.push_str(&format!(
            "@media screen and (max-width: 1440px) {{\n  .card-{} {{ border-color: var(--accent); }}\n}}\n",
            i
        ));
    }
    s
}

/// Generates an HTML document of `rows` flex containers with `items` children
/// each, for the flexbox layout workload.
pub fn gen_flex_html(rows: usize, items: usize) -> String {
    let mut s = String::with_capacity(rows * items * 32 + 128);
    s.push_str("<!DOCTYPE html>\n<html><head><title>flex</title></head><body>\n");
    for r in 0..rows {
        s.push_str("<div class=\"row\">");
        for c in 0..items {
            s.push_str(&format!("<span class=\"item\">r{}c{}</span>", r, c));
        }
        s.push_str("</div>\n");
    }
    s.push_str("</body></html>\n");
    s
}

/// CSS for the flexbox layout workload (exercises documented flex subset).
pub fn gen_flex_css() -> String {
    ".row { display: flex; flex-wrap: wrap; gap: 4px; width: 90%; }\n\
     .item { flex: 1 1 0; padding: 2px; background: #eee; }\n"
        .to_string()
}

/// Generates an HTML document with `blocks` floated spans followed by
/// wrap-around paragraphs and clearing divs, for the float layout workload.
pub fn gen_float_html(blocks: usize) -> String {
    let mut s = String::with_capacity(blocks * 200 + 128);
    s.push_str("<!DOCTYPE html>\n<html><head><title>float</title></head><body>\n");
    for i in 0..blocks {
        s.push_str(&format!(
            "<div class=\"frame\"><span class=\"float\">float {}</span>\
             <p>Lorem ipsum dolor sit amet consectetur adipiscing elit text {} \
             with enough words to wrap beside the float for a while.</p></div>\n\
             <div class=\"clear\"></div>\n",
            i, i
        ));
    }
    s.push_str("</body></html>\n");
    s
}

/// CSS for the float layout workload (`float`, `clear`).
pub fn gen_float_css() -> String {
    ".float { float: left; width: 60px; height: 30px; margin: 4px; background: #ccc; }\n\
     .clear { clear: both; }\n\
     .frame p { margin: 0; }\n"
        .to_string()
}

/// Generates an HTML document with `cells` grid items inside one container.
pub fn gen_grid_html(cells: usize) -> String {
    let mut s = String::with_capacity(cells * 40 + 128);
    s.push_str(
        "<!DOCTYPE html>\n<html><head><title>grid</title></head><body><div class=\"grid\">\n",
    );
    for i in 0..cells {
        s.push_str(&format!("<div class=\"cell\">cell {}</div>\n", i));
    }
    s.push_str("</div></body></html>\n");
    s
}

/// CSS for the grid workload: a real `display: grid` container. The stage
/// times whichever path the engine actually takes for this declaration.
pub fn gen_grid_css() -> String {
    ".grid { display: grid; grid-template-columns: repeat(4, 1fr); gap: 6px; width: 95%; }\n\
     .cell { background: #ddd; padding: 4px; }\n"
        .to_string()
}

/// Generates JS that exercises `Array.prototype.map` / `filter` / `reduce`
/// over an `n`-element array and also performs `n` string concatenations,
/// reusing the same concat shape as [`gen_js_concat`]. The completion value
/// is the concatenated string plus the reduced total.
pub fn gen_js_builtins(n: u64) -> String {
    format!(
        "var xs = [];\n\
         for (var i = 0; i < {n}; i++) {{ xs.push(i % 13); }}\n\
         var mapped = xs.map(function (v) {{ return v * 2; }});\n\
         var filtered = mapped.filter(function (v) {{ return v >= 4; }});\n\
         var total = filtered.reduce(function (a, v) {{ return a + v; }}, 0);\n\
         var s = \"\";\n\
         for (var j = 0; j < {n}; j++) {{ s = s + \"ab\"; }}\n\
         s + \":\" + total\n",
        n = n
    )
}

/// Generates an HTML document with `n` addressable elements for the WebAPI
/// DOM workload.
pub fn gen_webapi_html(n: usize) -> String {
    let mut s = String::with_capacity(n * 64 + 128);
    s.push_str("<!DOCTYPE html>\n<html><head><title>webapi</title></head><body>\n");
    for i in 0..n {
        s.push_str(&format!(
            "<div id=\"item-{}\" class=\"row\">original-{}</div>\n",
            i, i
        ));
    }
    s.push_str("</body></html>\n");
    s
}

/// Generates a deterministic DOM-mutation script for the WebAPI workload:
/// rewrites the text and an attribute of every `item-*` element and appends
/// `n` new elements through `document.createElement` / `appendChild`.
pub fn gen_webapi_script(n: usize) -> String {
    format!(
        "var b = document.body;\n\
         for (var i = 0; i < {n}; i++) {{\n\
         \x20 var el = document.getElementById(\"item-\" + i);\n\
         \x20 el.textContent = \"changed-\" + i;\n\
         \x20 el.setAttribute(\"data-bench\", \"\" + i);\n\
         }}\n\
         for (var k = 0; k < {n}; k++) {{\n\
         \x20 var node = document.createElement(\"span\");\n\
         \x20 node.textContent = \"added\";\n\
         \x20 b.appendChild(node);\n\
         }}\n",
        n = n
    )
}

/// Generates `n` deterministic cache keys (URLs) for the HTTP-cache workload.
pub fn gen_cache_urls(n: usize) -> Vec<String> {
    (0..n)
        .map(|i| format!("https://example.com/resource-{}.json", i))
        .collect()
}

/// Generates `n` domain-anchored blocking rules for the privacy workload.
pub fn gen_privacy_rules(n: usize) -> String {
    let mut s = String::with_capacity(n * 32);
    for i in 0..n {
        s.push_str(&format!("||tracker{}.example^\n", i));
    }
    s
}

/// Generates `n` request URLs that match the rules from [`gen_privacy_rules`].
pub fn gen_privacy_urls(n: usize) -> Vec<String> {
    (0..n)
        .map(|i| format!("https://tracker{}.example/ads/{}.js", i, i))
        .collect()
}

/// Appends `n` to `s` without pulling in `write!` for one number.
fn push_num(s: &mut String, n: usize) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut v = n;
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    s.push_str(std::str::from_utf8(&buf[i..]).unwrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_generator_hits_targets_and_closes_tags() {
        for target in [64usize, 10 * 1024] {
            let html = gen_html_doc(target);
            assert!(html.len() >= target, "target {} reached", target);
            assert!(html.starts_with("<!DOCTYPE html>"));
            assert!(html.trim_end().ends_with("</html>"));
        }
    }

    #[test]
    fn css_generator_emits_exact_rule_count() {
        let css = gen_css_sheet(7);
        let parsed = gudea_css::parse_stylesheet(&css);
        assert_eq!(parsed.stylesheet.rules.len(), 7);
        assert!(parsed.errors.is_empty());
    }

    #[test]
    fn js_generators_are_nonempty() {
        assert!(gen_js_fib(10).contains("fib(10)"));
        assert!(gen_js_loop(100).contains("i < 100"));
        assert!(gen_js_concat(5, "abcd").contains("i < 5"));
    }

    #[test]
    fn fixture_is_the_workspace_fixture() {
        assert!(FIXTURE_HTML.contains("GUDEA integration fixture"));
        // Length assertion instead of `!is_empty()` (clippy::const_is_empty
        // on the MSRV toolchain: the constant is known non-empty at
        // compile time, so the predicate is vacuous — this pins the actual
        // minimum size of the embedded fixture instead).
        assert!(FIXTURE_HTML.len() > 100);
    }

    #[test]
    fn media_vars_generators_scale_and_parse() {
        let small_html = gen_media_vars_html(4);
        let large_html = gen_media_vars_html(20);
        assert!(large_html.len() > small_html.len());
        assert!(small_html.contains("class=\"card-0\""));
        let css = gen_media_vars_css(5);
        assert!(css.contains("--brand"));
        assert!(css.contains("var(--brand)"));
        assert!(css.contains("@media (min-width: 600px)"));
        let parsed = gudea_css::parse_stylesheet(&css);
        assert!(!parsed.stylesheet.rules.is_empty());
    }

    #[test]
    fn flex_generators_scale_and_close_tags() {
        let html = gen_flex_html(3, 4);
        assert!(html.contains("class=\"row\""));
        assert!(html.contains("r2c3"));
        assert!(gen_flex_html(30, 4).len() > html.len());
        let css = gen_flex_css();
        assert!(css.contains("display: flex"));
        assert!(gudea_css::parse_stylesheet(&css).errors.is_empty());
    }

    #[test]
    fn float_generators_emit_float_and_clear() {
        let html = gen_float_html(3);
        assert!(html.contains("class=\"float\""));
        assert!(html.contains("class=\"clear\""));
        assert!(gen_float_html(30).len() > html.len());
        let css = gen_float_css();
        assert!(css.contains("float: left"));
        assert!(css.contains("clear: both"));
    }

    #[test]
    fn grid_generators_emit_grid_container_and_cells() {
        let html = gen_grid_html(3);
        assert!(html.contains("class=\"grid\""));
        assert!(html.contains("cell 2"));
        assert!(gen_grid_html(30).len() > html.len());
        assert!(gen_grid_css().contains("display: grid"));
    }

    #[test]
    fn js_builtins_generator_uses_map_filter_reduce() {
        let src = gen_js_builtins(50);
        for needle in [".map(", ".filter(", ".reduce(", "s = s + \"ab\""] {
            assert!(src.contains(needle), "missing {needle:?}");
        }
        let value = gudea_javascript::eval_program(&src).expect("builtins must evaluate");
        assert!(value.to_debug_string().len() > 50);
    }

    #[test]
    fn webapi_generators_emit_ids_and_mutations() {
        let html = gen_webapi_html(3);
        assert!(html.contains("id=\"item-0\""));
        assert!(gen_webapi_html(30).len() > html.len());
        let script = gen_webapi_script(3);
        for needle in [
            "getElementById",
            "textContent",
            "setAttribute",
            "createElement",
            "appendChild",
        ] {
            assert!(script.contains(needle), "missing {needle:?}");
        }
    }

    #[test]
    fn cache_urls_are_deterministic_and_scale() {
        let a = gen_cache_urls(5);
        assert_eq!(a, gen_cache_urls(5));
        assert!(a[0].contains("resource-0"));
        assert!(gen_cache_urls(50).len() > a.len());
    }

    #[test]
    fn privacy_generators_are_deterministic_and_scale() {
        let rules = gen_privacy_rules(5);
        assert_eq!(rules, gen_privacy_rules(5));
        assert!(rules.contains("||tracker0.example^"));
        let urls = gen_privacy_urls(5);
        assert_eq!(urls, gen_privacy_urls(5));
        assert!(urls[0].contains("tracker0.example"));
    }
}
