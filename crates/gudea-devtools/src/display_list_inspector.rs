//! Counts and summarizes the variants of a built [`gudea_renderer::DisplayList`].
//!
//! Nothing is rendered here: this is a data view over the exact command
//! stream produced by `DisplayListBuilder::build`.

use gudea_benchmarks::json::Json;
use gudea_renderer::{DisplayCommand, DisplayList};

use crate::format::{fmt_color, fmt_f32, fmt_rect};

/// Every variant of [`DisplayCommand`], in a stable order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandKind {
    FillRect,
    DrawBorder,
    DrawText,
    PushClip,
    PopClip,
    PushLayer,
    PopLayer,
    DrawImage,
    /// Any additive future command variant (never guessed from its payload).
    Other,
}

impl CommandKind {
    /// All variants in the order used by [`DisplayListSummary::counts`].
    pub const ALL: [CommandKind; 9] = [
        CommandKind::FillRect,
        CommandKind::DrawBorder,
        CommandKind::DrawText,
        CommandKind::PushClip,
        CommandKind::PopClip,
        CommandKind::PushLayer,
        CommandKind::PopLayer,
        CommandKind::DrawImage,
        CommandKind::Other,
    ];

    /// Stable lowercase name for JSON and text dashboards.
    pub fn as_str(self) -> &'static str {
        match self {
            CommandKind::FillRect => "fill_rect",
            CommandKind::DrawBorder => "draw_border",
            CommandKind::DrawText => "draw_text",
            CommandKind::PushClip => "push_clip",
            CommandKind::PopClip => "pop_clip",
            CommandKind::PushLayer => "push_layer",
            CommandKind::PopLayer => "pop_layer",
            CommandKind::DrawImage => "draw_image",
            CommandKind::Other => "other",
        }
    }
}

/// A bounded, human-readable detail for one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandDetail {
    /// Zero-based paint-order index in the display list.
    pub index: usize,
    pub kind: CommandKind,
    /// Short description using only values carried by the command.
    pub summary: String,
}

impl CommandDetail {
    /// JSON representation of this detail.
    pub fn to_json_value(&self) -> Json {
        Json::object(vec![
            ("index", Json::Num(self.index as u64)),
            ("kind", Json::string(self.kind.as_str())),
            ("summary", Json::string(self.summary.clone())),
        ])
    }
}

/// Summary of one display list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayListSummary {
    pub total_commands: usize,
    /// Counts indexed by [`CommandKind`] order; zeros are real counts.
    pub counts: [usize; 9],
    /// Details for the first commands (bounded by the caller's limit).
    pub details: Vec<CommandDetail>,
}

impl DisplayListSummary {
    /// Count of one variant.
    pub fn count(&self, kind: CommandKind) -> usize {
        self.counts[kind as usize]
    }

    /// Key/value rows (one per variant, including zero-count variants).
    pub fn rows(&self) -> Vec<(String, usize)> {
        CommandKind::ALL
            .iter()
            .map(|&kind| (kind.as_str().to_string(), self.count(kind)))
            .collect()
    }

    /// Human-readable summary with one line per variant.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "display list: {} command(s)\n",
            self.total_commands
        ));
        for (name, count) in self.rows() {
            out.push_str(&format!("  {:<12} {}\n", name, count));
        }
        out
    }

    /// JSON representation of the summary.
    pub fn to_json_value(&self) -> Json {
        let counts = Json::Obj(
            CommandKind::ALL
                .iter()
                .map(|&kind| {
                    (
                        kind.as_str().to_string(),
                        Json::Num(self.count(kind) as u64),
                    )
                })
                .collect(),
        );
        Json::object(vec![
            ("total_commands", Json::Num(self.total_commands as u64)),
            ("counts", counts),
            (
                "details",
                Json::Arr(
                    self.details
                        .iter()
                        .map(CommandDetail::to_json_value)
                        .collect(),
                ),
            ),
        ])
    }

    /// Compact JSON string for the summary.
    pub fn to_json(&self) -> String {
        self.to_json_value().to_json()
    }
}

/// Summarizes a display list, keeping details for at most `max_details` commands.
pub fn summarize_with_limit(list: &DisplayList, max_details: usize) -> DisplayListSummary {
    summarize_commands(list.commands(), max_details)
}

/// Summarizes a display list with no command details kept.
pub fn summarize(list: &DisplayList) -> DisplayListSummary {
    summarize_with_limit(list, 0)
}

/// Summarizes a command slice directly.
pub fn summarize_commands(commands: &[DisplayCommand], max_details: usize) -> DisplayListSummary {
    let mut counts = [0usize; 9];
    let mut details = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        let kind = kind_of(command);
        counts[kind as usize] += 1;
        if details.len() < max_details {
            details.push(CommandDetail {
                index,
                kind,
                summary: describe(command),
            });
        }
    }
    DisplayListSummary {
        total_commands: commands.len(),
        counts,
        details,
    }
}

/// Maps a command to its variant.
///
/// The wildcard is intentionally retained so an additive future
/// [`DisplayCommand`] variant cannot break the panel: it is counted as
/// [`CommandKind::Other`] rather than guessed from unfamiliar fields.
#[allow(unreachable_patterns)]
pub fn kind_of(command: &DisplayCommand) -> CommandKind {
    match command {
        DisplayCommand::FillRect { .. } => CommandKind::FillRect,
        DisplayCommand::DrawBorder { .. } => CommandKind::DrawBorder,
        DisplayCommand::DrawText { .. } => CommandKind::DrawText,
        DisplayCommand::PushClip { .. } => CommandKind::PushClip,
        DisplayCommand::PopClip => CommandKind::PopClip,
        DisplayCommand::PushLayer { .. } => CommandKind::PushLayer,
        DisplayCommand::PopLayer => CommandKind::PopLayer,
        DisplayCommand::DrawImage { .. } => CommandKind::DrawImage,
        // The enum is designed to grow additively; an unknown variant is
        // counted, never guessed from fields that may not exist.
        _ => CommandKind::Other,
    }
}

#[allow(unreachable_patterns)]
fn describe(command: &DisplayCommand) -> String {
    match command {
        DisplayCommand::FillRect { rect, color } => {
            format!("rect={} color={}", fmt_rect(*rect), fmt_color(*color))
        }
        DisplayCommand::DrawBorder {
            rect,
            widths,
            colors,
        } => {
            format!(
                "rect={} widths={} colors={}",
                fmt_rect(*rect),
                crate::format::fmt_edge_f32(*widths),
                crate::format::fmt_border_colors(*colors)
            )
        }
        DisplayCommand::DrawText {
            x,
            y,
            text,
            font_size,
            color,
        } => {
            format!(
                "text={:?} at ({}, {}) size={} color={}",
                text,
                fmt_f32(*x),
                fmt_f32(*y),
                fmt_f32(*font_size),
                fmt_color(*color)
            )
        }
        DisplayCommand::PushClip { rect } => format!("rect={}", fmt_rect(*rect)),
        DisplayCommand::PopClip => String::new(),
        DisplayCommand::PushLayer { opacity } => format!("opacity={}", fmt_f32(*opacity)),
        DisplayCommand::PopLayer => String::new(),
        DisplayCommand::DrawImage {
            rect,
            opacity,
            filter,
            ..
        } => format!(
            "rect={} opacity={} filter={:?}",
            fmt_rect(*rect),
            fmt_f32(*opacity),
            filter
        ),
        _ => "unrecognized command (future variant)".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_dom::Document;
    use gudea_engine::style::{
        BorderColors, Color, ComputedStyle, DisplayMode, EdgeF32, OverflowMode, SizeValue,
    };
    use gudea_layout::{layout_document, FixedWidthMeasurer, StyleMap};
    use gudea_renderer::build_display_list;

    fn built_list() -> DisplayList {
        let mut doc = Document::new();
        let root = doc.root();
        let div = doc.create_element("div");
        doc.append_text(div, "hello").unwrap();
        doc.append_child(root, div).unwrap();

        let mut styles = StyleMap::new();
        let border_color = Color {
            r: 1,
            g: 2,
            b: 3,
            a: 255,
        };
        let style = ComputedStyle {
            display: DisplayMode::Block,
            width: SizeValue::Px(100.0),
            background_color: Color {
                r: 0,
                g: 128,
                b: 255,
                a: 255,
            },
            border_color: BorderColors {
                top: border_color,
                right: border_color,
                bottom: border_color,
                left: border_color,
            },
            border_width: EdgeF32 {
                top: 1.0,
                right: 1.0,
                bottom: 1.0,
                left: 1.0,
            },
            overflow_x: OverflowMode::Hidden,
            ..ComputedStyle::default()
        };
        styles.insert(div, style);

        let layout = layout_document(
            &doc,
            root,
            &styles,
            &FixedWidthMeasurer::new(),
            400.0,
            300.0,
        )
        .unwrap();
        build_display_list(&layout.root)
    }

    #[test]
    fn empty_list_has_all_zero_counts() {
        let summary = summarize(&DisplayList::new());
        assert_eq!(summary.total_commands, 0);
        assert_eq!(summary.counts, [0; 9]);
        assert!(summary.details.is_empty());
    }

    #[test]
    fn built_list_has_real_bg_border_text_and_clip_commands() {
        let list = built_list();
        let summary = summarize(&list);
        assert_eq!(summary.total_commands, list.len());
        assert!(summary.count(CommandKind::FillRect) >= 1);
        // The builder also paints borders on inherited-style text boxes, so
        // the exact count depends on the real tree; it must be non-zero.
        assert!(summary.count(CommandKind::DrawBorder) >= 1);
        assert!(summary.count(CommandKind::DrawText) >= 1);
        // Descendants inherit the clipped style, so clip scopes may nest.
        assert!(summary.count(CommandKind::PushClip) >= 1);
        assert_eq!(
            summary.count(CommandKind::PushClip),
            summary.count(CommandKind::PopClip)
        );
        assert_eq!(summary.count(CommandKind::PushLayer), 0);
        assert_eq!(summary.count(CommandKind::PopLayer), 0);
    }

    #[test]
    fn counts_sum_to_total() {
        let summary = summarize(&built_list());
        assert_eq!(summary.counts.iter().sum::<usize>(), summary.total_commands);
    }

    #[test]
    fn all_variants_are_countable() {
        assert_eq!(CommandKind::ALL.len(), 9);
        for (i, kind) in CommandKind::ALL.iter().enumerate() {
            assert_eq!(*kind as usize, i);
            assert!(!kind.as_str().is_empty());
        }
    }

    #[test]
    fn details_are_bounded_and_use_real_values() {
        let list = built_list();
        let summary = summarize_with_limit(&list, 2);
        assert_eq!(summary.details.len(), 2);
        assert_eq!(summary.details[0].index, 0);
        assert_eq!(summary.details[0].kind, kind_of(&list.commands()[0]));
        assert!(summary
            .details
            .iter()
            .any(|d| d.kind == CommandKind::FillRect));
    }

    #[test]
    fn manual_commands_cover_every_variant() {
        use gudea_layout::Rect;
        let commands = vec![
            DisplayCommand::FillRect {
                rect: Rect::new(0.0, 0.0, 1.0, 1.0),
                color: Color::BLACK,
            },
            DisplayCommand::DrawBorder {
                rect: Rect::new(0.0, 0.0, 1.0, 1.0),
                widths: EdgeF32 {
                    top: 1.0,
                    right: 1.0,
                    bottom: 1.0,
                    left: 1.0,
                },
                colors: BorderColors::default(),
            },
            DisplayCommand::DrawText {
                x: 0.0,
                y: 0.0,
                text: "x".into(),
                font_size: 16.0,
                color: Color::BLACK,
            },
            DisplayCommand::PushClip {
                rect: Rect::new(0.0, 0.0, 1.0, 1.0),
            },
            DisplayCommand::PopClip,
            DisplayCommand::PushLayer { opacity: 0.5 },
            DisplayCommand::PopLayer,
        ];
        let summary = summarize_commands(&commands, 7);
        assert_eq!(summary.total_commands, 7);
        assert_eq!(summary.counts, [1, 1, 1, 1, 1, 1, 1, 0, 0]);
        assert_eq!(summary.details.len(), 7);
        assert!(summary.details[5].summary.contains("0.5"));
    }

    #[test]
    fn draw_image_variant_is_counted() {
        let command = DisplayCommand::DrawImage {
            rect: gudea_layout::Rect::new(0.0, 0.0, 4.0, 4.0),
            image: gudea_renderer::placeholder_image(1, 1),
            opacity: 0.5,
            filter: gudea_renderer::ImageFilter::Bilinear,
        };
        let summary = summarize_commands(&[command], 1);
        assert_eq!(summary.total_commands, 1);
        assert_eq!(summary.count(CommandKind::DrawImage), 1);
        assert!(summary.details[0].summary.contains("Bilinear"));
        assert!(summary.details[0].summary.contains("0.5"));
    }

    #[test]
    fn text_and_json_summaries_report_counts() {
        let summary = summarize(&built_list());
        let text = summary.to_text();
        assert!(text.contains("display list:"));
        assert!(text.contains("draw_text"));
        let json = summary.to_json();
        assert!(json.contains("\"total_commands\""));
        assert!(json.contains(&format!(
            "\"draw_border\":{}",
            summary.count(CommandKind::DrawBorder)
        )));
        assert!(json.contains("\"counts\""));
    }
}
