//! Tolerant extraction of conformance scenarios from corpus markdown files.
//!
//! Corpus format, per scenario (see conformance/scenarios/*.md):
//!
//! ```text
//! ### Scenario name
//!
//! Input (HTML):
//!
//! ```html
//! <p>hi
//! ```
//!
//! Expected serialization (the fixed point):
//!
//! ```html
//! <html><head></head><body><p>hi</p></body></html>
//! ```
//! ```
//!
//! Labels may be plain text, bold (`**Input (HTML):**`), or headings; the
//! extractor normalizes markdown emphasis, bullets and trailing colons and
//! matches labels case-insensitively ("input", "expected serialization",
//! "expected dom outline", ...). Fence info strings (e.g. ```` ```html ````)
//! are kept but are not required.
//!
//! Deviations are tolerated where unambiguous; otherwise the scenario or
//! file is SKIPPED with a printed reason — never silently ignored.
//!
//! Block text is normalized for comparison: CRLF/CR -> LF, common
//! indentation of the fenced block stripped, trailing whitespace trimmed.

/// The kind of a fenced block, inferred from its label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockLabel {
    Input,
    Expected,
    Outline,
    Other,
}

/// A scenario extracted from one `### ` section of a corpus file.
#[derive(Debug, Clone)]
pub struct Scenario {
    pub name: String,
    pub heading_line: usize,
    pub input: String,
    pub input_line: usize,
    pub expected: String,
    pub expected_line: usize,
    pub outline: Option<String>,
    /// Non-fatal observations (extra blocks, unterminated fences, ...).
    pub notes: Vec<String>,
}

/// A section (or file) that could not yield a scenario, with the reason.
#[derive(Debug, Clone)]
pub struct Skip {
    pub scenario: String,
    pub reason: String,
}

/// Everything extracted from one corpus file.
#[derive(Debug, Default)]
pub struct FileExtract {
    pub scenarios: Vec<Scenario>,
    pub skipped: Vec<Skip>,
    /// File-level observations printed by the harness.
    pub notes: Vec<String>,
}

/// Normalizes block/file text for comparison: CRLF/CR to LF and trailing
/// whitespace removed.
pub fn norm_text(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").trim_end().to_string()
}

/// Strips the common leading indentation of non-empty lines (markdown code
/// blocks nested in lists keep their indent; HTML semantics are preserved
/// because relative indentation is kept).
fn strip_common_indent(lines: &[&str]) -> String {
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let joined = lines
        .iter()
        .map(|l| if l.len() >= indent { &l[indent..] } else { l.trim_start() })
        .collect::<Vec<_>>()
        .join("\n");
    norm_text(&joined)
}

/// Normalizes a label line to plain comparable text: strips markdown
/// emphasis/backticks, bullets, leading `#`, and trailing `:`.
fn normalize_label(raw: &str) -> String {
    let mut s = raw.trim();
    while s.starts_with('#') {
        s = s[1..].trim_start();
    }
    if s.starts_with("- ") || s.starts_with("* ") || s.starts_with("+ ") {
        s = s[2..].trim_start();
    }
    let s: String = s
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '`'))
        .collect();
    s.trim().trim_end_matches(':').trim().to_string()
}

/// Classifies a fenced block from the label line above it and/or its fence
/// info string. Matching is deliberately tolerant.
fn classify(label: &str, info: &str) -> BlockLabel {
    let mut l = normalize_label(label).to_ascii_lowercase();
    if l.is_empty() {
        l = normalize_label(info).to_ascii_lowercase();
    }
    if l.contains("outline") {
        BlockLabel::Outline
    } else if l.contains("input") {
        BlockLabel::Input
    } else if (l.contains("expect") || l.contains("want") || l.contains("output"))
        && (l.contains("serial") || l.contains("fixed") || l.contains("point") || l.contains("output"))
        || (l.contains("serial") && l.contains("point"))
    {
        BlockLabel::Expected
    } else {
        BlockLabel::Other
    }
}

/// A scanning event: an ATX heading or a fenced code block.
enum Ev {
    Heading {
        level: usize,
        text: String,
        line: usize,
    },
    Fence {
        label_hint: String,
        text: String,
        line: usize,
    },
}

/// Scans markdown lines into heading/fence events. Fence contents are never
/// interpreted as markdown, so `### ` inside code blocks cannot split
/// scenarios.
fn scan(text: &str) -> (Vec<Ev>, Vec<String>) {
    let mut events = Vec::new();
    let mut notes = Vec::new();
    let mut last_label = String::new();
    let mut fence: Option<(char, usize, Vec<&str>, usize)> = None;
    for (i, raw) in text.lines().enumerate() {
        let line_no = i + 1;
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        if let Some((ch, width, buf, _)) = fence.as_mut() {
            let closes = trimmed.starts_with(*ch)
                && trimmed.chars().take_while(|c| *c == *ch).count() >= *width
                && trimmed.chars().skip_while(|c| *c == *ch).all(|c| c.is_whitespace());
            if closes {
                let (ch2, width2, content, start2) = fence.take().unwrap();
                let _ = (ch2, width2);
                events.push(Ev::Fence {
                    label_hint: std::mem::take(&mut last_label),
                    text: strip_common_indent(&content),
                    line: start2,
                });
            } else {
                buf.push(line);
            }
            continue;
        }
        let is_fence = trimmed.starts_with("```") || trimmed.starts_with("~~~");
        if is_fence {
            let ch = trimmed.chars().next().unwrap();
            let width = trimmed.chars().take_while(|c| *c == ch).count();
            fence = Some((ch, width, Vec::new(), line_no));
            continue;
        }
        let t = trimmed.trim();
        if t.starts_with('#') {
            let level = t.chars().take_while(|c| *c == '#').count();
            let head = t[level..].trim().trim_end_matches('#').trim().to_string();
            events.push(Ev::Heading {
                level,
                text: head.clone(),
                line: line_no,
            });
            last_label = head;
        } else if !t.is_empty() {
            last_label = t.to_string();
        }
    }
    if let Some((_, _, content, start)) = fence.take() {
        notes.push(format!(
            "unterminated fenced block starting at line {start} was used up to end of file"
        ));
        events.push(Ev::Fence {
            label_hint: std::mem::take(&mut last_label),
            text: strip_common_indent(&content),
            line: start,
        });
    }
    (events, notes)
}

struct Builder {
    name: String,
    heading_line: usize,
    input: Option<(String, usize)>,
    expected: Option<(String, usize)>,
    outline: Option<(String, usize)>,
    notes: Vec<String>,
    blocks: usize,
}

/// Extracts all scenarios from one corpus file's text.
pub fn extract_file(text: &str) -> FileExtract {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let (events, mut notes) = scan(&text);
    let mut out = FileExtract::default();
    let mut cur: Option<Builder> = None;
    for ev in events {
        match ev {
            Ev::Heading { level, text, line } => {
                if level <= 2 {
                    if let Some(b) = cur.take() {
                        finish(b, &mut out);
                    }
                } else {
                    if let Some(b) = cur.take() {
                        finish(b, &mut out);
                    }
                    cur = Some(Builder {
                        name: text,
                        heading_line: line,
                        input: None,
                        expected: None,
                        outline: None,
                        notes: Vec::new(),
                        blocks: 0,
                    });
                }
            }
            Ev::Fence {
                label_hint,
                text,
                line,
            } => {
                let label = classify(&label_hint, "");
                if let Some(b) = cur.as_mut() {
                    b.blocks += 1;
                    match label {
                        BlockLabel::Input if b.input.is_none() => b.input = Some((text, line)),
                        BlockLabel::Expected if b.expected.is_none() => {
                            b.expected = Some((text, line))
                        }
                        BlockLabel::Outline if b.outline.is_none() => {
                            b.outline = Some((text, line))
                        }
                        other => {
                            let what = match other {
                                BlockLabel::Input => "duplicate Input block",
                                BlockLabel::Expected => "duplicate Expected serialization block",
                                BlockLabel::Outline => "duplicate DOM outline block",
                                BlockLabel::Other => "unlabeled/unknown fenced block",
                            };
                            b.notes.push(format!(
                                "{what} at line {line} ignored (label {label_hint:?})"
                            ));
                        }
                    }
                } else {
                    notes.push(format!(
                        "fenced block at line {line} outside any `### ` scenario section ignored"
                    ));
                }
            }
        }
    }
    if let Some(b) = cur.take() {
        finish(b, &mut out);
    }
    if out.scenarios.is_empty() && out.skipped.is_empty() {
        out.skipped.push(Skip {
            scenario: "(whole file)".to_string(),
            reason: "no `### ` scenario sections found in file".to_string(),
        });
    }
    out.notes.append(&mut notes);
    out
}

/// Turns one scenario section into a scenario or a skip with a reason.
fn finish(b: Builder, out: &mut FileExtract) {
    let name = b.name.clone();
    let found = |label: &str| -> String {
        let mut kinds = Vec::new();
        if b.input.is_some() {
            kinds.push("Input");
        }
        if b.expected.is_some() {
            kinds.push("Expected");
        }
        if b.outline.is_some() {
            kinds.push("Outline");
        }
        format!(
            "{label} (fenced blocks found: {})",
            if kinds.is_empty() {
                "none".to_string()
            } else {
                kinds.join(", ")
            }
        )
    };
    let (scenario, skip) = match (&b.input, &b.expected) {
        (Some((input, iline)), Some((expected, eline))) => (
            Some(Scenario {
                name,
                heading_line: b.heading_line,
                input: input.clone(),
                input_line: *iline,
                expected: expected.clone(),
                expected_line: *eline,
                outline: b.outline.as_ref().map(|(t, _)| t.clone()),
                notes: b.notes,
            }),
            None,
        ),
        (None, None) if b.blocks == 0 => (
            None,
            Some(Skip {
                scenario: name,
                reason: "section contains no fenced code blocks".to_string(),
            }),
        ),
        (None, None) => (
            None,
            Some(Skip {
                scenario: name,
                reason: found("no blocks labeled `Input (HTML)` or `Expected serialization`"),
            }),
        ),
        (None, Some(_)) => (
            None,
            Some(Skip {
                scenario: name,
                reason: found("missing `Input (HTML):` fenced block"),
            }),
        ),
        (Some(_), None) => (
            None,
            Some(Skip {
                scenario: name,
                reason: found("missing `Expected serialization (the fixed point):` fenced block"),
            }),
        ),
    };
    if let Some(s) = scenario {
        out.scenarios.push(s);
    }
    if let Some(s) = skip {
        out.skipped.push(s);
    }
}
