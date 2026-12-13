//! Deterministic property / fuzz hardening tests for `gudea-css`.
//!
//! Dependency-free: the PRNG below is a local `splitmix64`, so every run is
//! reproducible from a fixed seed. These tests complement the seeded
//! random-byte robustness tests in `gudea-tests` (which can only assert "no
//! panic") by checking structural properties of the parsers and the
//! serializers:
//!
//! * tokenizing and parsing arbitrary soups never panics and always
//!   terminates, including unbalanced blocks, invalid escapes, bad strings,
//!   bad urls and huge numbers;
//! * every selector the selector parser accepts serializes back to a
//!   selector that re-parses to the *same AST* (canonical fixed point), and
//!   its specificity is preserved;
//! * a stylesheet that parses without errors serializes to CSS that parses
//!   without errors and re-serializes to the same text (stylesheet fixed
//!   point);
//! * the documented nesting caps reject over-deep input with an error
//!   instead of overflowing the call stack, at exactly cap and cap + 1;
//! * the historical stack-overflow inputs (deep declaration parentheses,
//!   nested at-rules, nested selectors, nested math/supports/container
//!   conditions, long `and` chains, deep `&` expansion) are all handled
//!   iteratively or rejected at the cap.

use gudea_css::container::{MAX_CONDITION_TERMS, MAX_CONTAINER_NESTING_DEPTH};
use gudea_css::math::MAX_MATH_NESTING_DEPTH;
use gudea_css::media::MAX_MEDIA_CONDITION_TERMS;
use gudea_css::parser::MAX_RULE_NESTING_DEPTH;
use gudea_css::selector::{parse_selectors, MAX_SELECTOR_NESTING_DEPTH};
use gudea_css::supports::MAX_SUPPORTS_NESTING_DEPTH;
use gudea_css::{
    expand_selector_list, parse_container_condition_from_str, parse_math_expr,
    parse_media_query_list_from_str, parse_stylesheet, parse_supports_condition_from_str,
    SelectorList, Token, Tokenizer,
};

// ---------------------------------------------------------------------------
// Deterministic PRNG (splitmix64) â€” no dependencies.
// ---------------------------------------------------------------------------

/// A tiny deterministic PRNG (`splitmix64`) for reproducible input generation.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        assert!(bound > 0, "bound must be positive");
        (self.next_u64() % bound as u64) as usize
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.next_u64().is_multiple_of(n)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    /// Picks a `&str` item.
    ///
    /// A dedicated helper rather than relying on `pick`'s inference: when the
    /// result flows into `String::push_str` (which takes `&str`), the MSRV
    /// toolchain infers `T = str` (unsized) and rejects `&'a [T]`, while newer
    /// rustc infers `T = &str`. Spelling the type here keeps both toolchains
    /// happy without an explicit-deref lint on either.
    fn pick_str<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

// ---------------------------------------------------------------------------
// Input generators
// ---------------------------------------------------------------------------

/// Curated CSS fragments: valid constructs, delimiters, at-rule keywords and
/// deliberately broken pieces (unbalanced blocks, invalid escapes, bad urls).
const CSS_ALPHABET: &[&str] = &[
    "a",
    "div",
    ".cls",
    "#id",
    "*",
    "|",
    "ns|",
    "a.b#c",
    ">",
    "+",
    "~",
    ",",
    " ",
    "\n",
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    ":",
    ";",
    ":hover",
    "::before",
    ":not(",
    ":is(",
    ":where(",
    ":has(>",
    ":nth-child(2n+1)",
    ":nth-child(2n of .x)",
    "&",
    ".parent &",
    "&:hover",
    "[a=b]",
    "[a=\"b\"]",
    "[a^=b i]",
    "color",
    "red",
    "1px",
    "50%",
    "1e3",
    "-1",
    ".5",
    "calc(",
    "min(",
    "clamp(",
    "1px + 2px",
    "var(--x)",
    "url(x)",
    "url(\"x\")",
    "url(a b)",
    "/*c*/",
    "\\",
    "\\31 ",
    "\\110000",
    "\"str\"",
    "'str'",
    "\"unterminated",
    "'unterminated",
    "!important",
    "--x",
    "@media",
    "@supports",
    "@layer",
    "@container",
    "@page",
    "@property",
    "@font-face",
    "@import",
    "screen",
    "and",
    "or",
    "not",
    "only",
    "(min-width: 100px)",
    "(display: grid)",
    "(width: 100px)",
    "display: grid",
    "content: \"x\"",
    "x: y",
    "}",
    ")",
    "]",
    "@",
    "\\0",
];

/// A soup of curated fragments (mostly invalid): used for the no-panic and
/// termination properties.
fn random_soup(rng: &mut Rng, max_parts: usize) -> String {
    let parts = rng.below(max_parts + 1);
    let mut out = String::new();
    for _ in 0..parts {
        out.push_str(rng.pick_str(CSS_ALPHABET));
    }
    out
}

/// A random string of arbitrary Unicode scalars (random "byte string" input).
fn random_text(rng: &mut Rng, max_len: usize) -> String {
    let len = rng.below(max_len + 1);
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let c = loop {
            let value = rng.below(0x11_0000) as u32;
            if let Some(c) = char::from_u32(value) {
                break c;
            }
        };
        out.push(c);
    }
    out
}

// ---- valid-ish generators (for fixed-point properties) --------------------

const SELECTOR_SHAPES: &[&str] = &[
    "a",
    "div.item",
    "#main",
    "*",
    "a.b#c",
    "[href]",
    "[href=\"x\"]",
    "[href^='h' i]",
    "a > b",
    "a + b",
    "a ~ b",
    "a b",
    ":hover",
    ":not(.x)",
    ":is(a, .b)",
    ":where(#x)",
    ":has(> .x)",
    ":nth-child(2n+1)",
    ":nth-child(2n of .x)",
    "&",
    "& .child",
    ".parent &",
    "&:hover",
    "::before",
];

fn random_selector(rng: &mut Rng) -> String {
    let count = 1 + rng.below(3);
    let mut out = String::new();
    for i in 0..count {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(rng.pick_str(SELECTOR_SHAPES));
        // A pseudo-element may only appear in the final compound; the shapes
        // above keep it last, so a combinator tail is never appended.
    }
    out
}

const VALUE_SHAPES: &[&str] = &[
    "red",
    "#fff",
    "1px solid black",
    "calc(100% - 10px)",
    "0 1px 2px rgba(0, 0, 0, 0.5)",
    "url(\"x.png\")",
    "url(x.png)",
    "var(--x, 1px)",
    "\"a b\"",
    "1e3",
    "50%",
    "-1px",
    "none",
    "translate(10px, 20px)",
    "1fr 2fr",
    "minmax(10px, 1fr)",
    "repeat(2, 1fr)",
    "1px /* keep */ 2px",
];

const PROPERTIES: &[&str] = &[
    "color",
    "margin",
    "display",
    "width",
    "background",
    "content",
    "grid-template-columns",
    "--custom",
    "--gap",
];

/// A random declaration block interior (no braces), always syntactically
/// valid.
fn random_declarations(rng: &mut Rng) -> String {
    let count = 1 + rng.below(3);
    let mut out = String::new();
    for i in 0..count {
        if i > 0 {
            out.push_str("; ");
        }
        let property = rng.pick(PROPERTIES);
        let value = if rng.one_in(4) {
            // Empty custom-property values are valid CSS.
            String::new()
        } else {
            rng.pick(VALUE_SHAPES).to_string()
        };
        out.push_str(property);
        out.push_str(": ");
        out.push_str(&value);
        if rng.one_in(4) {
            out.push_str(" !important");
        }
    }
    out
}

const MEDIA_PRELUDES: &[&str] = &[
    "screen",
    "print",
    "all",
    "not screen",
    "only screen",
    "screen and (min-width: 100px)",
    "(orientation: landscape)",
    "screen and (min-width: 1px) and (max-width: 9px)",
];

const SUPPORTS_PRELUDES: &[&str] = &[
    "(display: grid)",
    "not (display: grid)",
    "(display: grid) and (color: red)",
    "((display: grid) or (color: red))",
];

const CONTAINER_PRELUDES: &[&str] = &["(width: 100px)", "card (width: 100px)"];

const LAYER_NAMES: &[&str] = &["a", "b", "theme", "a.b"];

fn random_rule(rng: &mut Rng, depth: usize) -> String {
    // Depth-bounded so generation itself is cheap; nested rules exercise CSS
    // Nesting and nested at-rules.
    match rng.below(10) {
        0..=3 => {
            let mut rule = format!(
                "{} {{ {} }}",
                random_selector(rng),
                random_declarations(rng)
            );
            if depth < 2 && rng.one_in(3) {
                // Nested style rule and/or nested at-rule inside the block.
                let inner = random_rule(rng, depth + 1);
                rule.insert_str(rule.len() - 2, &format!("; {inner} "));
            }
            rule
        }
        4 => format!(
            "@media {} {{ {} }}",
            rng.pick(MEDIA_PRELUDES),
            random_rule(rng, depth + 1)
        ),
        5 => format!(
            "@supports {} {{ {} }}",
            rng.pick(SUPPORTS_PRELUDES),
            random_rule(rng, depth + 1)
        ),
        6 => format!(
            "@layer {} {{ {} }}",
            rng.pick(LAYER_NAMES),
            random_rule(rng, depth + 1)
        ),
        7 => format!(
            "@container {} {{ {} }}",
            rng.pick(CONTAINER_PRELUDES),
            random_rule(rng, depth + 1)
        ),
        8 => "@page { size: A4; margin: 1cm }".to_string(),
        _ => "@font-face { src: url(\"f.woff2\") }".to_string(),
    }
}

fn random_stylesheet(rng: &mut Rng) -> String {
    let count = 1 + rng.below(4);
    let mut out = String::new();
    for i in 0..count {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&random_rule(rng, 0));
    }
    out
}

// ---------------------------------------------------------------------------
// No-panic / termination properties
// ---------------------------------------------------------------------------

#[test]
fn parsing_random_soup_never_panics() {
    let mut rng = Rng::new(0xC55_0001);
    for _ in 0..500 {
        let source = random_soup(&mut rng, 24);
        let parsed = parse_stylesheet(&source);
        // Serialization of whatever survived must also not panic.
        let _ = parsed.stylesheet.to_css();
        let _ = parse_selectors(&source);
        let _ = parse_math_expr(&source);
        let _ = parse_media_query_list_from_str(&source);
        let _ = parse_supports_condition_from_str(&source);
        let _ = parse_container_condition_from_str(&source);
    }
}

#[test]
fn parsing_random_unicode_never_panics() {
    let mut rng = Rng::new(0xC55_0002);
    for _ in 0..300 {
        let source = random_text(&mut rng, 48);
        let parsed = parse_stylesheet(&source);
        let _ = parsed.stylesheet.to_css();
        let _ = parse_selectors(&source);
    }
}

#[test]
fn tokenizer_terminates_on_random_soup() {
    let mut rng = Rng::new(0xC55_0003);
    for _ in 0..300 {
        let source = random_soup(&mut rng, 32);
        let result = Tokenizer::tokenize(&source);
        // Every token consumes at least one byte of the input.
        assert!(
            result.tokens.len() <= source.len() + 1,
            "token count {} exceeds input length {} for {:?}",
            result.tokens.len(),
            source.len(),
            source
        );
        // No bad tokens leak into the token stream unnoticed: a bad string or
        // bad url may only appear when an error was recorded.
        let has_bad = result
            .tokens
            .iter()
            .any(|t| matches!(t.token, Token::BadString | Token::BadUrl));
        if has_bad {
            assert!(
                !result.errors.is_empty(),
                "bad token without a recorded error for {source:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Serialization fixed points
// ---------------------------------------------------------------------------

/// Asserts the canonical stylesheet fixed point: parse â†’ serialize â†’ parse â†’
/// serialize yields the same text, and the re-parse records no errors.
fn assert_stylesheet_fixed_point(source: &str) {
    let first = parse_stylesheet(source);
    let text = first.stylesheet.to_css();
    let second = parse_stylesheet(&text);
    assert!(
        second.errors.is_empty(),
        "re-parsing the serialization of {source:?} produced errors: {:?} (serialized {text:?})",
        second.errors
    );
    assert_eq!(
        second.stylesheet.to_css(),
        text,
        "stylesheets are not a serialization fixed point for {source:?}"
    );
}

#[test]
fn generated_stylesheets_are_fixed_points() {
    let mut rng = Rng::new(0xC55_0010);
    let mut error_free = 0usize;
    for _ in 0..250 {
        let source = random_stylesheet(&mut rng);
        let parsed = parse_stylesheet(&source);
        if parsed.errors.is_empty() {
            error_free += 1;
            assert_stylesheet_fixed_point(&source);
        }
    }
    assert!(
        error_free > 200,
        "generated stylesheets should almost always be valid, only {error_free}/250 were"
    );
}

#[test]
fn parsed_selectors_are_ast_fixed_points() {
    let mut rng = Rng::new(0xC55_0011);
    let mut checked = 0usize;
    for _ in 0..300 {
        let source = random_soup(&mut rng, 12);
        if let Ok(list) = parse_selectors(&source) {
            assert_selector_ast_fixed_point(&list);
            checked += 1;
        }
    }
    // Also exercise the curated shapes directly, which are all supported.
    for shape in SELECTOR_SHAPES {
        let list = parse_selectors(shape)
            .unwrap_or_else(|errors| panic!("selector shape {shape:?} failed: {errors:?}"));
        assert_selector_ast_fixed_point(&list);
        checked += 1;
    }
    assert!(checked > SELECTOR_SHAPES.len(), "too few selectors checked");
}

/// Every accepted selector must serialize to a re-parseable selector with an
/// identical AST and identical specificity.
fn assert_selector_ast_fixed_point(list: &SelectorList) {
    for selector in list.iter() {
        let css = selector.to_css();
        let reparsed = parse_selectors(&css).unwrap_or_else(|errors| {
            panic!("selector {css:?} (from AST) does not re-parse: {errors:?}")
        });
        assert_eq!(
            reparsed,
            SelectorList(vec![selector.clone()]),
            "selector AST is not a fixed point through serialization: {css:?}"
        );
        assert_eq!(
            reparsed.0[0].specificity(),
            selector.specificity(),
            "specificity changed through serialization for {css:?}"
        );
        // Serializing twice is stable.
        assert_eq!(reparsed.0[0].to_css(), css);
    }
}

// ---------------------------------------------------------------------------
// Declaration-value hardening
// ---------------------------------------------------------------------------

/// Balanced nested parentheses of any depth are scanned iteratively, so they
/// parse without recursion (and without a depth error).
#[test]
fn deeply_parenthesized_declaration_values_do_not_overflow() {
    for depth in 1..=512 {
        let source = format!(
            "a {{ color: {}1px{} }}",
            "(".repeat(depth),
            ")".repeat(depth)
        );
        let parsed = parse_stylesheet(&source);
        assert_eq!(
            parsed.stylesheet.rules.len(),
            1,
            "balanced parentheses at depth {depth} dropped the rule: {:?}",
            parsed.errors
        );
        assert!(
            parsed.errors.is_empty(),
            "balanced parentheses at depth {depth} produced errors: {:?}",
            parsed.errors
        );
        assert_stylesheet_fixed_point(&source);
    }
}

/// A `calc()` nested past the math cap is recorded as a math error (the
/// declaration itself is still kept verbatim), never a stack overflow.
#[test]
fn deeply_nested_calc_is_rejected_at_the_math_cap() {
    let calc = |depth: usize| {
        format!(
            "a {{ width: {}1px{} }}",
            "calc(".repeat(depth),
            ")".repeat(depth)
        )
    };
    // At the cap the expression parses and is attached as a math AST.
    let at_cap = parse_stylesheet(&calc(MAX_MATH_NESTING_DEPTH));
    assert!(
        at_cap.errors.is_empty(),
        "calc() at the math cap produced errors: {:?}",
        at_cap.errors
    );
    // One level past the cap is rejected with a recorded error, and the
    // declaration is still stored verbatim.
    let over_cap = parse_stylesheet(&calc(MAX_MATH_NESTING_DEPTH + 1));
    assert!(
        !over_cap.errors.is_empty(),
        "calc() past the math cap was accepted without an error"
    );
    let over_cap_decl = declaration_value(&over_cap);
    assert_eq!(
        over_cap_decl.as_deref().map(|v| v.starts_with("calc(")),
        Some(true),
        "the over-cap declaration must be kept verbatim"
    );
}

/// Returns the `value_raw` of the first declaration of the first rule.
fn declaration_value(parsed: &gudea_css::ParsedStylesheet) -> Option<String> {
    use gudea_css::{AtRuleBlock, Rule};
    fn first_qualified(rules: &[Rule]) -> Option<&gudea_css::QualifiedRule> {
        for rule in rules {
            match rule {
                Rule::Qualified(q) => return Some(q),
                Rule::At(at) => {
                    if let AtRuleBlock::Rules(inner) = &at.block {
                        if let Some(q) = first_qualified(inner) {
                            return Some(q);
                        }
                    }
                }
            }
        }
        None
    }
    first_qualified(&parsed.stylesheet.rules)
        .and_then(|q| q.declarations.first().map(|d| d.value_raw.clone()))
}

/// Huge numbers, invalid escapes, bad strings and bad urls in declaration
/// values are stored or rejected without panicking.
#[test]
fn oversized_and_invalid_declaration_values_do_not_panic() {
    let mut values: Vec<String> = Vec::new();
    values.push("9".repeat(10_000));
    values.push(format!("1e{}", "9".repeat(1_000)));
    values.push(format!("-0.{}", "0".repeat(10_000)));
    values.push("1px".to_string());
    // Invalid or truncated escapes.
    values.push("\\".to_string());
    values.push("\\110000".to_string());
    values.push("\\0".to_string());
    values.push("\\31".to_string());
    values.push("\\1".to_string());
    // Bad string / bad url.
    values.push("\"unterminated".to_string());
    values.push("'unterminated".to_string());
    values.push("url(a b)".to_string());
    values.push("url(".to_string());
    values.push("url(\"x\"".to_string());
    // Unbalanced constructs.
    values.push("(".repeat(64));
    values.push(")".repeat(64));
    values.push("[".repeat(64));
    values.push("{".repeat(64));
    values.push("calc(1px + ".to_string());
    for value in values {
        let source = format!("a {{ content: {value} }}");
        let parsed = parse_stylesheet(&source);
        let _ = parsed.stylesheet.to_css();
        // Whatever survives must round-trip.
        if parsed.errors.is_empty() {
            assert_stylesheet_fixed_point(&source);
        }
    }
    // A very long ident/string must not panic either.
    let long_ident = format!("a {{ {n}: {n} }}", n = "x".repeat(20_000));
    let parsed = parse_stylesheet(&long_ident);
    let _ = parsed.stylesheet.to_css();
}

// ---------------------------------------------------------------------------
// Documented nesting caps: at cap + 1 the input is rejected, not a crash
// ---------------------------------------------------------------------------

fn nested_at_rule(depth: usize) -> String {
    format!(
        "{}a {{ color: red }}{}",
        "@media x { ".repeat(depth),
        " }".repeat(depth)
    )
}

fn nested_style_rules(depth: usize) -> String {
    // `depth` total style rules: the outermost one is a top-level rule, so
    // there are `depth - 1` *nested* rules.
    format!("{}color: red{}", "a { ".repeat(depth), " }".repeat(depth))
}

#[test]
fn at_rule_nesting_cap_is_enforced() {
    // Exactly at the cap: accepted, no recorded error.
    let at_cap = parse_stylesheet(&nested_at_rule(MAX_RULE_NESTING_DEPTH));
    assert!(
        at_cap.errors.is_empty(),
        "at-rule nesting at the cap ({MAX_RULE_NESTING_DEPTH}) produced errors: {:?}",
        at_cap.errors
    );
    // One level deeper: rejected with an error (and no crash).
    let over_cap = parse_stylesheet(&nested_at_rule(MAX_RULE_NESTING_DEPTH + 1));
    assert!(
        !over_cap.errors.is_empty(),
        "at-rule nesting past the cap ({}) was accepted",
        MAX_RULE_NESTING_DEPTH + 1
    );
    // The at-rule itself survives, so the rest of the stylesheet is parsed.
    assert_eq!(over_cap.stylesheet.rules.len(), 1);
}

/// The cap must be safe on a *small* stack, not merely on whatever stack the
/// test harness happens to provide. Parser recursion depth is one frame per
/// nesting level and frame sizes differ between targets, so a cap tuned to
/// x86_64/Windows has silently overflowed on other configurations before:
/// `MAX_RULE_NESTING_DEPTH` was originally 256, which overflowed a 1 MiB
/// stack and crashed the Linux CI runner with `STATUS_STACK_OVERFLOW` and no
/// failing-test name.
///
/// This pins the invariant for every recursive construct: each parser is
/// driven to its cap (and past it) on a thread with a deliberately small
/// stack, so a regression aborts here rather than as an unexplained CI crash.
/// The stack is 1 MiB — half of every platform's default 2 MiB thread stack —
/// so passing implies real margin on the configurations GUDEA runs on. (512
/// KiB also passes for each construct in isolation; 1 MiB is used because
/// this single test exercises the whole battery back to back.)
#[test]
fn every_recursive_cap_is_safe_on_a_small_stack() {
    // Half of every platform's default thread stack (2 MiB).
    const SMALL_STACK: usize = 1024 * 1024;

    let handle = std::thread::Builder::new()
        .stack_size(SMALL_STACK)
        .spawn(|| {
            let mut problems: Vec<&'static str> = Vec::new();

            // Rule / block nesting, at the cap and far past it.
            if !parse_stylesheet(&nested_at_rule(MAX_RULE_NESTING_DEPTH))
                .errors
                .is_empty()
            {
                problems.push("at-rule at cap rejected");
            }
            if parse_stylesheet(&nested_at_rule(MAX_RULE_NESTING_DEPTH * 8))
                .errors
                .is_empty()
            {
                problems.push("at-rule past cap accepted");
            }

            // @supports condition nesting (`not` chains) at the cap.
            let supports = format!(
                "{} (display: grid)",
                "not ".repeat(MAX_SUPPORTS_NESTING_DEPTH)
            );
            if parse_supports_condition_from_str(&supports).is_err() {
                problems.push("supports at cap rejected");
            }
            let supports_deep = format!(
                "{} (display: grid)",
                "not ".repeat(MAX_SUPPORTS_NESTING_DEPTH * 8)
            );
            if parse_supports_condition_from_str(&supports_deep).is_ok() {
                problems.push("supports past cap accepted");
            }

            // Selector nesting at the cap.
            let selector = format!(
                "{}div{}",
                ":not(".repeat(MAX_SELECTOR_NESTING_DEPTH),
                ")".repeat(MAX_SELECTOR_NESTING_DEPTH)
            );
            if parse_selectors(&selector).is_err() {
                problems.push("selector at cap rejected");
            }
            let selector_deep = format!(
                "{}div{}",
                ":not(".repeat(MAX_SELECTOR_NESTING_DEPTH * 8),
                ")".repeat(MAX_SELECTOR_NESTING_DEPTH * 8)
            );
            if parse_selectors(&selector_deep).is_ok() {
                problems.push("selector past cap accepted");
            }

            // Math nesting at the cap (inside a declaration value, so the
            // whole stylesheet path is exercised).
            let math = format!(
                "a {{ width: {}1px{}; }}",
                "calc(".repeat(MAX_MATH_NESTING_DEPTH),
                ")".repeat(MAX_MATH_NESTING_DEPTH)
            );
            if !parse_stylesheet(&math).errors.is_empty() {
                problems.push("math at cap rejected");
            }

            problems
        })
        .expect("spawn parser thread");

    let problems = handle.join().expect("caps must not overflow a small stack");
    assert!(problems.is_empty(), "cap regressions: {problems:?}");
}

/// Diagnostic for the individual recursive parsers. One process per
/// configuration (a stack overflow aborts the process), parameterised by
/// `GUIDEA_CSS_PARSER` (`selector` | `math` | `supports`), `GUIDEA_CSS_DEPTH`
/// and `GUIDEA_CSS_STACK_KB`. Used to re-measure the caps documented on each
/// `MAX_*_NESTING_DEPTH` constant.
#[test]
#[ignore = "diagnostic for cap tuning, not a correctness gate"]
fn diagnostic_parser_depth() {
    let kb: usize = std::env::var("GUIDEA_CSS_STACK_KB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(256);
    let depth: usize = std::env::var("GUIDEA_CSS_DEPTH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(32);
    let parser = std::env::var("GUIDEA_CSS_PARSER").unwrap_or_else(|_| "selector".to_string());

    let survived = std::thread::Builder::new()
        .stack_size(kb * 1024)
        .spawn(move || match parser.as_str() {
            "math" => {
                let src = format!("{}1px{}", "calc(".repeat(depth), ")".repeat(depth));
                let _ = parse_math_expr(&src);
            }
            "supports" => {
                let src = format!("{} (display: grid)", "not ".repeat(depth));
                let _ = parse_supports_condition_from_str(&src);
            }
            "stylesheet_math" => {
                let src = format!(
                    "a {{ width: {}1px{}; }}",
                    "calc(".repeat(depth),
                    ")".repeat(depth)
                );
                let _ = parse_stylesheet(&src);
            }
            "stylesheet_rule" => {
                let _ = parse_stylesheet(&nested_at_rule(depth));
            }
            _ => {
                let src = format!("{}div{}", ":not(".repeat(depth), ")".repeat(depth));
                let _ = parse_selectors(&src);
            }
        })
        .expect("spawn")
        .join()
        .is_ok();
    println!("parser survived={survived} stack={kb}KiB depth={depth}");
}

#[test]
fn nested_style_rule_depth_cap_is_enforced() {
    // `MAX_RULE_NESTING_DEPTH` nested rules need one extra top-level rule.
    let at_cap = parse_stylesheet(&nested_style_rules(MAX_RULE_NESTING_DEPTH + 1));
    assert!(
        at_cap.errors.is_empty(),
        "style-rule nesting at the cap produced errors: {:?}",
        at_cap.errors
    );
    let over_cap = parse_stylesheet(&nested_style_rules(MAX_RULE_NESTING_DEPTH + 2));
    assert!(
        !over_cap.errors.is_empty(),
        "style-rule nesting past the cap was accepted"
    );
}

#[test]
fn deeply_nested_at_rules_do_not_overflow_the_stack() {
    // Far past the cap: the parser must stop recursing and skip the block.
    let source = nested_at_rule(100_000);
    let parsed = parse_stylesheet(&source);
    assert_eq!(parsed.stylesheet.rules.len(), 1);
    assert!(!parsed.errors.is_empty());
    // Deeply nested style rules use the same cap. The sample is smaller
    // because each nested style block copies its interior token slice
    // (O(cap Ã— input)), which is a cost independent of the recursion fix.
    let nested_style = nested_style_rules(1_000);
    let parsed = parse_stylesheet(&nested_style);
    assert!(!parsed.errors.is_empty());
}

// ---------------------------------------------------------------------------
// Specific depth caps of the condition, selector and math parsers
// ---------------------------------------------------------------------------

#[test]
fn selector_nesting_cap_is_enforced() {
    let nested = |depth: usize| format!("{}div{}", ":not(".repeat(depth), ")".repeat(depth));
    assert!(
        parse_selectors(&nested(MAX_SELECTOR_NESTING_DEPTH)).is_ok(),
        "selector nesting at the cap ({MAX_SELECTOR_NESTING_DEPTH}) was rejected"
    );
    let errors = parse_selectors(&nested(MAX_SELECTOR_NESTING_DEPTH + 1))
        .expect_err("selector nesting past the cap must be rejected");
    assert!(!errors.is_empty());
    // Far past the cap: rejected without a stack overflow.
    assert!(parse_selectors(&nested(100_000)).is_err());
}

#[test]
fn math_nesting_cap_is_enforced() {
    let nested = |depth: usize| format!("{}1px{}", "calc(".repeat(depth), ")".repeat(depth));
    assert!(
        parse_math_expr(&nested(MAX_MATH_NESTING_DEPTH)).is_ok(),
        "math nesting at the cap ({MAX_MATH_NESTING_DEPTH}) was rejected"
    );
    assert!(
        parse_math_expr(&nested(MAX_MATH_NESTING_DEPTH + 1)).is_err(),
        "math nesting past the cap must be rejected"
    );
    assert!(parse_math_expr(&nested(100_000)).is_err());
}

#[test]
fn parenthesized_math_nesting_cap_is_enforced() {
    let nested = |depth: usize| format!("{}1px{}", "(".repeat(depth), ")".repeat(depth));
    assert!(parse_math_expr(&nested(MAX_MATH_NESTING_DEPTH)).is_ok());
    assert!(parse_math_expr(&nested(MAX_MATH_NESTING_DEPTH + 1)).is_err());
    assert!(parse_math_expr(&nested(100_000)).is_err());
}

#[test]
fn supports_nesting_cap_is_enforced() {
    let nested = |depth: usize| format!("{} (display: grid)", "not ".repeat(depth));
    assert!(
        parse_supports_condition_from_str(&nested(MAX_SUPPORTS_NESTING_DEPTH)).is_ok(),
        "supports nesting at the cap was rejected"
    );
    assert!(
        parse_supports_condition_from_str(&nested(MAX_SUPPORTS_NESTING_DEPTH + 1)).is_err(),
        "supports nesting past the cap must be rejected"
    );
    assert!(parse_supports_condition_from_str(&nested(100_000)).is_err());
    // Deep parentheses take the same path.
    let parens = |depth: usize| format!("{}display: grid{}", "(".repeat(depth), ")".repeat(depth));
    assert!(parse_supports_condition_from_str(&parens(MAX_SUPPORTS_NESTING_DEPTH)).is_ok());
    assert!(parse_supports_condition_from_str(&parens(100_000)).is_err());
}

#[test]
fn container_nesting_cap_is_enforced() {
    let nested = |depth: usize| format!("{} (width: 100px)", "not ".repeat(depth));
    assert!(
        parse_container_condition_from_str(&nested(MAX_CONTAINER_NESTING_DEPTH)).is_ok(),
        "container nesting at the cap was rejected"
    );
    assert!(
        parse_container_condition_from_str(&nested(MAX_CONTAINER_NESTING_DEPTH + 1)).is_err(),
        "container nesting past the cap must be rejected"
    );
    assert!(parse_container_condition_from_str(&nested(100_000)).is_err());
}

#[test]
fn support_condition_chain_cap_is_enforced() {
    let chain = |terms: usize| format!("(display: grid){}", " and (color: red)".repeat(terms - 1));
    assert!(
        parse_supports_condition_from_str(&chain(MAX_CONDITION_TERMS)).is_ok(),
        "supports chain at the cap was rejected"
    );
    assert!(
        parse_supports_condition_from_str(&chain(MAX_CONDITION_TERMS + 1)).is_err(),
        "supports chain past the cap must be rejected"
    );
    // A very long chain is rejected without a stack overflow in `Drop`.
    assert!(parse_supports_condition_from_str(&chain(100_000)).is_err());
}

#[test]
fn container_condition_chain_cap_is_enforced() {
    let chain =
        |terms: usize| format!("(width: 100px){}", " and (height: 100px)".repeat(terms - 1));
    assert!(
        parse_container_condition_from_str(&chain(MAX_CONDITION_TERMS)).is_ok(),
        "container chain at the cap was rejected: {:?}",
        parse_container_condition_from_str(&chain(MAX_CONDITION_TERMS)).err()
    );
    assert!(parse_container_condition_from_str(&chain(MAX_CONDITION_TERMS + 1)).is_err());
    assert!(parse_container_condition_from_str(&chain(100_000)).is_err());
}

#[test]
fn media_query_chain_cap_is_enforced() {
    let chain = |terms: usize| format!("screen{}", " and (min-width: 1px)".repeat(terms - 1));
    assert!(
        parse_media_query_list_from_str(&chain(MAX_MEDIA_CONDITION_TERMS)).is_ok(),
        "media chain at the cap was rejected"
    );
    assert!(
        parse_media_query_list_from_str(&chain(MAX_MEDIA_CONDITION_TERMS + 1)).is_err(),
        "media chain past the cap must be rejected"
    );
    // The accepted AST is dropped here: past the cap this used to overflow
    // the stack while dropping the left-nested chain.
    assert!(parse_media_query_list_from_str(&chain(100_000)).is_err());
}

// ---------------------------------------------------------------------------
// Nesting expansion (`&`) is iterative
// ---------------------------------------------------------------------------

#[test]
fn selector_expansion_handles_thousands_of_nesting_markers() {
    let child = format!("{}x", "& ".repeat(10_000));
    let child_list = parse_selectors(&child).expect("deeply nested `&` selector should parse");
    let parent = parse_selectors("a").expect("parent selector");
    let expanded = expand_selector_list(&child_list, &parent);
    assert_eq!(expanded.0.len(), 1);
    assert!(expanded.0[0].to_css().starts_with('a'));
    // Expansion is a fixed point: the result has no `&` left, so re-parsing
    // and serializing is stable.
    let css = expanded.to_css();
    let reparsed = parse_selectors(&css).expect("expanded selector must re-parse");
    assert_eq!(reparsed.to_css(), css);
}
