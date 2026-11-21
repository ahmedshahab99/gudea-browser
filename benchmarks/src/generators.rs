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
                        s.push_str("c");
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
        assert!(!FIXTURE_HTML.is_empty());
    }
}
