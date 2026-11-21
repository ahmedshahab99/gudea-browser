//! Filter-rule parsing for the Privacy Shield rule subset.
//!
//! # Supported rule forms (**Implemented and tested**)
//!
//! | Form | Meaning |
//! |------|---------|
//! | `! comment` and `[Header]` lines | skipped silently (not rules) |
//! | `plain/substring` | matches if the URL contains the substring |
//! | `\|\|host^` | domain anchor: matches `host` and any subdomain of it |
//! | `\|\|host/path` | domain anchor plus an anchored path pattern |
//! | `\|prefix` / `suffix\|` / `\|both\|` | start / end / both URL anchors |
//! | `*` | wildcard: any sequence of characters, including empty |
//! | `^` | separator: one character outside `[A-Za-z0-9_-.%]`, or end of URL |
//! | `@@rule` | exception (allow) rule; any of the forms above |
//! | `rule$options` | options (below) |
//! | `domain##selector` | element-hiding rule (see [`crate::element`]) |
//! | `domain#@#selector` | element-hiding exception rule |
//!
//! `$` is reserved: the **first** `$` in a rule starts the option list.
//! Literal `$` inside patterns is therefore **not supported** (documented
//! limitation; a rule that would need it is dropped with an error).
//!
//! # Options
//!
//! * **Resource types**: `script`, `image`, `stylesheet`, `xhr` (alias
//!   `xmlhttprequest`), `fetch`, `document`, `subdocument`, `font`, `media`,
//!   `websocket`, `other`. A rule with positive type options matches only
//!   those types; `~type` excludes a type. Both may be combined.
//! * **`third-party` / `~third-party`**: restricts the rule to third-party
//!   or first-party requests. Giving both is a parse error.
//! * **`domain=a|b|~c`**: the rule applies only when the *page* host is `a`
//!   or `b` (or a subdomain of either), and is not `c` (or a subdomain of
//!   it). Exclusions win over inclusions.
//! * **`~domain=a|b`**: shorthand for `domain=~a|~b` — every listed page
//!   host is an exclusion. It may be combined with `domain=`; exclusions
//!   still win. (The `~` on individual `domain=` entries remains supported.)
//! * **`important`**: a blocking rule marked `$important` overrides `@@`
//!   exception rules (see the precedence table in [`crate::matcher`]).
//!   `$important` on an exception rule is a parse error.
//!
//! Options are ASCII case-insensitive. Any *other* option (e.g. `match-case`,
//! `popup`) is **unsupported**: the rule is dropped and a [`RuleParseError`]
//! explains why. Malformed rules are never applied and never panic the
//! parser — every dropped rule produces a per-rule error with its line
//! number, source text, and reason.
//!
//! # Status / coverage
//!
//! The subset above plus `##` / `#@#` element-hiding rules with descendant /
//! child combinators is **Implemented and tested** (see [`crate::element`]
//! for the selector grammar). Full EasyList / uBlock Origin syntax
//! (regular-expression rules, pseudo-classes and attribute selectors in
//! cosmetic filters, scriptlet injection, `replace`/`removeparam` modifiers,
//! redirects, …) is **Planned** — do not treat this parser as
//! EasyList-compatible.

use crate::classify::ResourceType;
use crate::element::{parse_element_selector, ElementSelector};
use std::fmt;

/// One token of a URL pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Literal text that must match exactly.
    Literal(String),
    /// `*` — matches any sequence of characters, including the empty one.
    Any,
    /// `^` — matches one separator character (anything except ASCII
    /// alphanumerics and `_`, `-`, `.`, `%`) or the end of the URL.
    Separator,
}

/// A compiled URL pattern.
///
/// * `host == None`: `segments` are matched against the whole URL. With
///   `start_anchor` the match must begin at position 0; with `end_anchor` it
///   must consume the rest of the URL; with neither it may match anywhere.
/// * `host == Some(h)` (`||h` rules): the request host must be `h` or a
///   subdomain of it (ASCII case-insensitive), and `segments` are matched
///   anchored at the start of the URL's path/query part (everything after
///   the authority). `end_anchor` additionally requires consuming it all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub host: Option<String>,
    pub segments: Vec<Segment>,
    pub start_anchor: bool,
    pub end_anchor: bool,
}

impl Pattern {
    /// The longest literal segment — a necessary substring of any URL this
    /// pattern can match. Used as the bucket key by the matcher's literal
    /// index. Empty when the pattern has no literal at all (e.g. `*^*`).
    pub fn mandatory_literal(&self) -> &str {
        let mut best = "";
        for seg in &self.segments {
            if let Segment::Literal(l) = seg {
                if l.len() > best.len() {
                    best = l.as_str();
                }
            }
        }
        best
    }
}

/// The options attached to a rule via `$…`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleOptions {
    /// Positive resource-type list; empty means "all types".
    pub types: Vec<ResourceType>,
    /// `~type` exclusions.
    pub excluded_types: Vec<ResourceType>,
    /// `Some(true)` = only third-party, `Some(false)` = only first-party.
    pub third_party: Option<bool>,
    /// `domain=a` entries: page host must be one of these or a subdomain.
    pub domain_include: Vec<String>,
    /// `domain=~c` entries: page host must not be one of these or a subdomain.
    pub domain_exclude: Vec<String>,
    /// `$important`: this blocking rule beats `@@` exceptions.
    pub important: bool,
}

/// A parsed filter rule with its source text and assigned id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// Stable id assigned by the parser (source order of valid rules).
    pub id: u32,
    /// The original rule text (trimmed), kept for matched-rule reporting.
    pub raw: String,
    /// `true` for `@@` exception (allow) rules.
    pub exception: bool,
    /// Empty for element-hiding rules: they never match network requests.
    pub pattern: Pattern,
    pub options: RuleOptions,
    /// `Some(..)` for `##` / `#@#` cosmetic rules, `None` for network rules.
    pub element: Option<ElementSelector>,
}

impl Rule {
    pub fn is_important(&self) -> bool {
        self.options.important
    }
}

/// Why a line was dropped. Every malformed rule produces exactly one of
/// these; nothing is dropped silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleParseError {
    /// 1-based line number in the source text.
    pub line: usize,
    /// The offending line, trimmed.
    pub text: String,
    /// Human-readable reason the rule was rejected.
    pub reason: String,
}

impl fmt::Display for RuleParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}: {}", self.line, self.reason, self.text)
    }
}

impl std::error::Error for RuleParseError {}

/// Result of parsing a rule list.
#[derive(Debug, Default, Clone)]
pub struct ParseOutput {
    pub rules: Vec<Rule>,
    /// One entry per malformed rule; the rule is dropped from `rules`.
    pub errors: Vec<RuleParseError>,
    /// Number of lines skipped as comments / `[metadata]` headers / blanks.
    pub skipped: usize,
}

/// Parse a whole filter list (one rule per line).
///
/// Ids are assigned in source order to the rules that parse successfully.
pub fn parse_rules(text: &str) -> ParseOutput {
    let mut out = ParseOutput::default();
    let mut next_id = 0u32;
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        match parse_line(line, next_id, line_no) {
            Ok(Some(rule)) => {
                out.rules.push(rule);
                next_id += 1;
            }
            Ok(None) => out.skipped += 1,
            Err(e) => out.errors.push(e),
        }
    }
    out
}

/// Parse one line. `Ok(None)` means the line is a comment, metadata header,
/// or blank (skipped, not an error). `Err` describes a malformed rule.
pub fn parse_line(line: &str, id: u32, line_no: usize) -> Result<Option<Rule>, RuleParseError> {
    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('!')
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
    {
        return Ok(None);
    }
    let err = |reason: String| RuleParseError {
        line: line_no,
        text: trimmed.to_string(),
        reason,
    };

    // Element-hiding rules use `##` / `#@#` instead of `@@` + `$options`.
    if let Some((domain_src, exception, selector_src)) = split_element_hiding(trimmed) {
        return parse_element_line(domain_src, exception, selector_src, trimmed, id, &err);
    }

    let mut rest = trimmed;
    let exception = rest.starts_with("@@");
    if exception {
        rest = &rest[2..];
    }

    let (pattern_src, options_src) = match rest.find('$') {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };

    let pattern = parse_pattern(pattern_src).map_err(err)?;
    if pattern.host.is_none() && pattern.segments.is_empty() {
        return Err(err("rule has an empty pattern".to_string()));
    }

    let options = match options_src {
        Some(src) => parse_options(src).map_err(err)?,
        None => RuleOptions::default(),
    };
    if exception && options.important {
        return Err(err(
            "'important' is not valid on exception (@@) rules".to_string()
        ));
    }

    Ok(Some(Rule {
        id,
        raw: trimmed.to_string(),
        exception,
        pattern,
        options,
        element: None,
    }))
}

/// Split `domain##selector` / `domain#@#selector` into its parts.
/// `Ok(None)` for any line without the cosmetic-filter separator.
fn split_element_hiding(line: &str) -> Option<(Option<&str>, bool, &str)> {
    let (domain, exception, selector) = match line.find("#@#") {
        Some(i) => (&line[..i], true, &line[i + 3..]),
        None => {
            let i = line.find("##")?;
            (&line[..i], false, &line[i + 2..])
        }
    };
    let domain = domain.trim();
    Some((
        if domain.is_empty() {
            None
        } else {
            Some(domain)
        },
        exception,
        selector,
    ))
}

/// Finish parsing an element-hiding line, reusing the shared error type.
fn parse_element_line(
    domain_src: Option<&str>,
    exception: bool,
    selector_src: &str,
    raw: &str,
    id: u32,
    err: &impl Fn(String) -> RuleParseError,
) -> Result<Option<Rule>, RuleParseError> {
    // Only `$important` is meaningful for a cosmetic rule; other network
    // options are rejected rather than silently ignored.
    let (selector_src, important) = match selector_src.find('$') {
        Some(i) => {
            let option = selector_src[i + 1..].trim();
            if !option.eq_ignore_ascii_case("important") {
                return Err(err(
                    "element-hiding rules only support the 'important' option".into(),
                ));
            }
            (&selector_src[..i], true)
        }
        None => (selector_src, false),
    };
    if exception && important {
        return Err(err(
            "'important' is not valid on exception (#@#) rules".into()
        ));
    }
    let element = parse_element_selector(domain_src, selector_src).map_err(err)?;
    Ok(Some(Rule {
        id,
        raw: raw.to_string(),
        exception,
        pattern: Pattern {
            host: None,
            segments: Vec::new(),
            start_anchor: false,
            end_anchor: false,
        },
        options: RuleOptions {
            important,
            ..RuleOptions::default()
        },
        element: Some(element),
    }))
}

/// Parse a pattern body (everything before `$`).
fn parse_pattern(src: &str) -> Result<Pattern, String> {
    if let Some(after) = src.strip_prefix("||") {
        // Domain-anchored form: ||host[^][/path-pattern]
        let (host_part, path_part) = match after.find('/') {
            Some(i) => (&after[..i], &after[i..]),
            None => (after, ""),
        };
        let host_part = match host_part.strip_suffix('^') {
            Some(h) => h, // '^' terminator: the host boundary already enforces it
            None => host_part,
        };
        if host_part.is_empty() {
            return Err("domain-anchored rule has an empty host".to_string());
        }
        if !host_part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
        {
            return Err(format!(
                "invalid host '{}' in domain anchor (allowed: letters, digits, '.', '-', '_')",
                host_part
            ));
        }
        let (segments, _start, end_anchor) = parse_pattern_body(path_part)?;
        return Ok(Pattern {
            host: Some(host_part.to_string()),
            segments,
            start_anchor: false,
            end_anchor,
        });
    }
    let (segments, start_anchor, end_anchor) = parse_pattern_body(src)?;
    Ok(Pattern {
        host: None,
        segments,
        start_anchor,
        end_anchor,
    })
}

/// Split off `|` anchors and tokenize the body into segments.
///
/// A leading `|` is a start anchor, a trailing `|` an end anchor. Any other
/// `|` is a literal character (documented subset behaviour).
fn parse_pattern_body(src: &str) -> Result<(Vec<Segment>, bool, bool), String> {
    let mut body = src;
    let mut start_anchor = false;
    if let Some(rest) = body.strip_prefix('|') {
        start_anchor = true;
        body = rest;
    }
    let mut end_anchor = false;
    if let Some(rest) = body.strip_suffix('|') {
        end_anchor = true;
        body = rest;
    }
    let mut segments = Vec::new();
    let mut literal = String::new();
    let flush = |literal: &mut String, segments: &mut Vec<Segment>| {
        if !literal.is_empty() {
            segments.push(Segment::Literal(std::mem::take(literal)));
        }
    };
    for c in body.chars() {
        match c {
            '*' => {
                flush(&mut literal, &mut segments);
                if !matches!(segments.last(), Some(Segment::Any)) {
                    segments.push(Segment::Any);
                }
            }
            '^' => {
                flush(&mut literal, &mut segments);
                segments.push(Segment::Separator);
            }
            _ => literal.push(c),
        }
    }
    flush(&mut literal, &mut segments);
    Ok((segments, start_anchor, end_anchor))
}

/// Parse the option list (everything after the first `$`).
fn parse_options(src: &str) -> Result<RuleOptions, String> {
    let mut opts = RuleOptions::default();
    for raw in src.split(',') {
        let item = raw.trim().to_ascii_lowercase();
        if item.is_empty() {
            return Err("empty option in option list".to_string());
        }
        if let Some(list) = item.strip_prefix("domain=") {
            parse_domain_entries(list, "domain=", false, &mut opts)?;
            continue;
        }
        if let Some(list) = item.strip_prefix("~domain=") {
            parse_domain_entries(list, "~domain=", true, &mut opts)?;
            continue;
        }
        let (negated, name) = match item.strip_prefix('~') {
            Some(n) => (true, n),
            None => (false, item.as_str()),
        };
        if name == "important" {
            if negated {
                return Err("'~important' is not valid".to_string());
            }
            opts.important = true;
        } else if name == "third-party" || name == "thirdparty" {
            let value = !negated;
            if opts.third_party.is_some() && opts.third_party != Some(value) {
                return Err("conflicting 'third-party' and '~third-party' options".to_string());
            }
            opts.third_party = Some(value);
        } else if let Some(rt) = ResourceType::from_keyword(name) {
            if negated {
                opts.excluded_types.push(rt);
            } else {
                opts.types.push(rt);
            }
        } else {
            let shown = if negated {
                format!("~{}", name)
            } else {
                name.to_string()
            };
            return Err(format!("unsupported option '{}'", shown));
        }
    }
    Ok(opts)
}

/// Parse the value of a `domain=` / `~domain=` option.
///
/// For `domain=`, each entry may carry its own leading `~`; for `~domain=`
/// every entry is an exclusion (a redundant leading `~` is accepted).
fn parse_domain_entries(
    list: &str,
    option: &str,
    negate_all: bool,
    opts: &mut RuleOptions,
) -> Result<(), String> {
    if list.is_empty() {
        return Err(format!("'{}' option has no domains", option));
    }
    for entry in list.split('|') {
        let entry = entry.trim();
        if entry.is_empty() {
            return Err(format!("'{}' option has an empty entry", option));
        }
        let negated = negate_all || entry.starts_with('~');
        let host = entry.strip_prefix('~').unwrap_or(entry);
        check_domain_host(host)?;
        if negated {
            opts.domain_exclude.push(host.to_string());
        } else {
            opts.domain_include.push(host.to_string());
        }
    }
    Ok(())
}

fn check_domain_host(host: &str) -> Result<(), String> {
    if host.is_empty() {
        return Err("'domain=' entry is empty".to_string());
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
    {
        return Err(format!(
            "invalid domain host '{}' in 'domain=' option",
            host
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Rule {
        parse_line(line, 0, 1).unwrap().expect("expected a rule")
    }

    fn one_err(line: &str) -> RuleParseError {
        parse_line(line, 0, 1).unwrap_err()
    }

    #[test]
    fn comments_and_headers_are_skipped() {
        let out = parse_rules("! comment\n[Adblock Plus 2.0]\n\n||example.com^\n");
        assert_eq!(out.rules.len(), 1);
        assert_eq!(out.skipped, 3);
        assert!(out.errors.is_empty());
    }

    #[test]
    fn plain_substring_rule() {
        let r = one("/banner/");
        assert!(!r.exception);
        assert_eq!(r.pattern.host, None);
        assert_eq!(
            r.pattern.segments,
            vec![Segment::Literal("/banner/".to_string())]
        );
        assert!(!r.pattern.start_anchor && !r.pattern.end_anchor);
    }

    #[test]
    fn domain_anchor_rule() {
        let r = one("||example.com^");
        assert_eq!(r.pattern.host.as_deref(), Some("example.com"));
        assert!(r.pattern.segments.is_empty());
        let r2 = one("||Example.COM^");
        assert_eq!(r2.pattern.host.as_deref(), Some("Example.COM"));
    }

    #[test]
    fn domain_anchor_with_path_pattern() {
        let r = one("||example.com/ads/");
        assert_eq!(r.pattern.host.as_deref(), Some("example.com"));
        assert_eq!(
            r.pattern.segments,
            vec![Segment::Literal("/ads/".to_string())]
        );
        assert!(!r.pattern.end_anchor);
        let r2 = one("||example.com/ads/|");
        assert!(r2.pattern.end_anchor);
    }

    #[test]
    fn anchors_and_wildcards_tokenize() {
        let r = one("|http://a/|");
        assert!(r.pattern.start_anchor && r.pattern.end_anchor);
        assert_eq!(
            r.pattern.segments,
            vec![Segment::Literal("http://a/".to_string())]
        );
        let r2 = one("ban*ner^x");
        assert_eq!(
            r2.pattern.segments,
            vec![
                Segment::Literal("ban".to_string()),
                Segment::Any,
                Segment::Literal("ner".to_string()),
                Segment::Separator,
                Segment::Literal("x".to_string()),
            ]
        );
    }

    #[test]
    fn exception_and_options_parse() {
        let r = one("@@||example.com^$script,image,~font,third-party,domain=a.com|~b.com");
        assert!(r.exception);
        assert!(!r.options.important);
        assert_eq!(
            r.options.types,
            vec![ResourceType::Script, ResourceType::Image]
        );
        assert_eq!(r.options.excluded_types, vec![ResourceType::Font]);
        assert_eq!(r.options.third_party, Some(true));
        assert_eq!(r.options.domain_include, vec!["a.com".to_string()]);
        assert_eq!(r.options.domain_exclude, vec!["b.com".to_string()]);
        // 'important' is for blocking rules only (tested as an error below).
        let r2 = one("ads$script,image,important");
        assert!(r2.is_important());
    }

    #[test]
    fn option_negation_and_aliases() {
        let r = one("ads$~third-party,xmlhttprequest");
        assert_eq!(r.options.third_party, Some(false));
        assert_eq!(r.options.types, vec![ResourceType::Xhr]);
    }

    #[test]
    fn malformed_rules_report_errors() {
        assert!(one_err("$script").reason.contains("empty pattern"));
        assert!(one_err("||^").reason.contains("empty host"));
        assert!(one_err("||exa mple.com^").reason.contains("invalid host"));
        assert!(one_err("ads$bogus-option")
            .reason
            .contains("unsupported option"));
        assert!(one_err("ads$~important").reason.contains("~important"));
        assert!(one_err("ads$third-party,~third-party")
            .reason
            .contains("conflicting"));
        assert!(one_err("ads$domain=").reason.contains("no domains"));
        assert!(one_err("@@ads$important").reason.contains("exception"));
    }

    #[test]
    fn errors_carry_line_and_text() {
        let out = parse_rules("ok$script\nbad$nope\n");
        assert_eq!(out.rules.len(), 1);
        assert_eq!(out.errors.len(), 1);
        assert_eq!(out.errors[0].line, 2);
        assert_eq!(out.errors[0].text, "bad$nope");
    }

    #[test]
    fn ids_follow_source_order() {
        let out = parse_rules("a\nbad$nope\nb\n");
        assert_eq!(
            out.rules.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert_eq!(out.rules[1].raw, "b");
    }

    #[test]
    fn mandatory_literal_picks_longest() {
        let r = one("ban*nerlong*");
        assert_eq!(r.pattern.mandatory_literal(), "nerlong");
        let r2 = one("*^*");
        assert_eq!(r2.pattern.mandatory_literal(), "");
    }

    #[test]
    fn element_hiding_rules_parse_without_a_network_pattern() {
        let r = one("example.com##.ad-banner");
        assert!(!r.exception);
        assert!(r.pattern.segments.is_empty() && r.pattern.host.is_none());
        let element = r.element.unwrap();
        assert_eq!(element.domains, vec!["example.com"]);
        assert_eq!(element.selectors[0].classes, vec!["ad-banner"]);
        // No domain prefix: the `##` (or `#@#`) separator is still required.
        let r2 = one("##.ad");
        let no_domain = r2.element.as_ref().unwrap();
        assert_eq!(no_domain.domains, Vec::<String>::new());
        assert_eq!(no_domain.selectors[0].classes, vec!["ad"]);
        let id_rule = one("example.com###ads");
        assert_eq!(
            id_rule.element.unwrap().selectors[0].id.as_deref(),
            Some("ads")
        );
        let r3 = one("example.com#@#.ad");
        assert!(r3.exception);
    }

    #[test]
    fn element_hiding_important_and_domain_list() {
        let r = one("a.com,B.com##div.ad$important");
        assert!(r.is_important());
        assert_eq!(r.element.unwrap().domains, vec!["a.com", "b.com"]);
        let r2 = one("a.com##.ad,span");
        assert_eq!(r2.element.unwrap().selectors.len(), 2);
    }

    #[test]
    fn malformed_element_rules_report_errors_not_panics() {
        assert!(one_err("##.bad:hover")
            .reason
            .contains("unsupported element selector"));
        assert!(one_err("bad host!##.ad").reason.contains("invalid domain"));
        assert!(one_err("a.com##.ad$script").reason.contains("only support"));
        assert!(one_err("a.com#@#.ad$important")
            .reason
            .contains("exception"));
        let out = parse_rules("ok.js\na.com##.ad\nbad##a:hover\n");
        assert_eq!(out.rules.len(), 2);
        assert_eq!(out.errors.len(), 1);
        assert_eq!(out.errors[0].line, 3);
    }

    #[test]
    fn element_rules_share_ids_and_do_not_become_network_rules() {
        let out = parse_rules("||ads.test^\nexample.com##.banner\n@@ads.js\n");
        assert!(out.errors.is_empty());
        assert_eq!(
            out.rules.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(out.rules[0].element.is_none());
        assert!(out.rules[1].element.is_some());
        assert!(out.rules[2].element.is_none());
        assert_eq!(out.rules[1].raw, "example.com##.banner");
    }

    // ----- New coverage -----

    #[test]
    fn tilde_domain_option_marks_all_entries_as_exclusions() {
        let r = one("/x$~domain=a.com|b.com");
        assert!(r.options.domain_include.is_empty());
        assert_eq!(
            r.options.domain_exclude,
            vec!["a.com".to_string(), "b.com".to_string()]
        );
    }

    #[test]
    fn tilde_domain_and_domain_options_combine() {
        let r = one("/x$domain=good.test|~bad.test,~domain=also.bad.test|~nested.bad.test");
        assert_eq!(r.options.domain_include, vec!["good.test".to_string()]);
        assert_eq!(
            r.options.domain_exclude,
            vec![
                "bad.test".to_string(),
                "also.bad.test".to_string(),
                "nested.bad.test".to_string(),
            ]
        );
    }

    #[test]
    fn domain_options_are_ascii_case_insensitive() {
        let r = one("/x$DOMAIN=News.Test|~OLD.NEWS.TEST");
        assert_eq!(r.options.domain_include, vec!["news.test".to_string()]);
        assert_eq!(r.options.domain_exclude, vec!["old.news.test".to_string()]);
        let r2 = one("/x$~DOMAIN=Blocked.Test");
        assert_eq!(r2.options.domain_exclude, vec!["blocked.test".to_string()]);
    }

    #[test]
    fn duplicate_domain_options_accumulate() {
        let r = one("/x$domain=a.test,domain=~b.test,~domain=c.test");
        assert_eq!(r.options.domain_include, vec!["a.test".to_string()]);
        assert_eq!(
            r.options.domain_exclude,
            vec!["b.test".to_string(), "c.test".to_string()]
        );
    }

    #[test]
    fn malformed_tilde_domain_options_are_rejected() {
        assert!(one_err("/x$~domain=").reason.contains("no domains"));
        assert!(one_err("/x$~domain=a||b").reason.contains("empty entry"));
        assert!(one_err("/x$~domain=bad host")
            .reason
            .contains("invalid domain host"));
    }

    #[test]
    fn redundant_tilde_inside_tilde_domain_is_accepted() {
        let r = one("/x$~domain=~a.test|b.test");
        assert_eq!(
            r.options.domain_exclude,
            vec!["a.test".to_string(), "b.test".to_string()]
        );
    }

    #[test]
    fn host_anchor_boundary_and_wildcards_parse() {
        let anchored = one("||example.com^");
        assert_eq!(anchored.pattern.host.as_deref(), Some("example.com"));
        assert!(anchored.pattern.segments.is_empty());
        let exact = one("|https://example.com/a.js|");
        assert!(exact.pattern.start_anchor && exact.pattern.end_anchor);
        let wild = one("/ads/*/track?.js^");
        let has_any = wild
            .pattern
            .segments
            .iter()
            .any(|s| matches!(s, Segment::Any));
        let has_sep = wild
            .pattern
            .segments
            .iter()
            .any(|s| matches!(s, Segment::Separator));
        assert!(has_any && has_sep);
    }

    #[test]
    fn element_combinators_parse_through_parse_line() {
        let r = one("example.com##div.content > .ad, #app span.icon");
        let el = r.element.unwrap();
        assert_eq!(el.domains, vec!["example.com"]);
        assert_eq!(el.groups, vec![(0, 2), (2, 4)]);
        assert_eq!(
            el.selectors[1].combinator,
            crate::element::Combinator::Child
        );
        assert_eq!(
            el.selectors[3].combinator,
            crate::element::Combinator::Descendant
        );
        assert!(r.pattern.segments.is_empty() && r.pattern.host.is_none());
    }

    #[test]
    fn element_combinators_keep_exception_and_important_flags() {
        let hide = one("a.com##main > .ad$important");
        assert!(hide.is_important());
        assert!(!hide.exception);
        let exception = one("a.com#@#main > .ad");
        assert!(exception.exception);
        assert!(!exception.is_important());
        let bad = one_err("a.com#@#main > .ad$important");
        assert!(bad.reason.contains("exception"));
    }

    #[test]
    fn element_combinator_chains_are_rejected_when_malformed() {
        assert!(one_err("a.com##div >")
            .reason
            .contains("malformed selector chain"));
        assert!(one_err("a.com##> .ad").reason.contains("missing selector"));
        assert!(one_err("a.com##div > > .ad")
            .reason
            .contains("missing selector"));
    }
}
