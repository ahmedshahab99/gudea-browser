//! Key/value rows over an already-computed [`ComputedStyle`].
//!
//! This module never parses CSS text. It only formats fields that the style
//! engine has already resolved, so every displayed value is the exact value
//! layout will consume.

use gudea_benchmarks::json::Json;
use gudea_engine::style::ComputedStyle;

use crate::format::{
    fmt_border_colors, fmt_color, fmt_edge_f32, fmt_edge_sizes, fmt_f32, fmt_size,
};

/// Grouping used by the future panel's property grid.
pub const SECTION_DISPLAY: &str = "display";
pub const SECTION_BOX_MODEL: &str = "box-model";
pub const SECTION_COLORS: &str = "colors";
pub const SECTION_FONT: &str = "font";
pub const SECTION_OVERFLOW: &str = "overflow";
pub const SECTION_FLOAT_CLEAR: &str = "float-clear";
pub const SECTION_FLEX: &str = "flex";
pub const SECTION_GRID: &str = "grid";

/// Every section emitted by [`inspect_style`], in stable order.
pub const SECTIONS: &[&str] = &[
    SECTION_DISPLAY,
    SECTION_BOX_MODEL,
    SECTION_COLORS,
    SECTION_FONT,
    SECTION_OVERFLOW,
    SECTION_FLOAT_CLEAR,
    SECTION_FLEX,
    SECTION_GRID,
];

/// One resolved property row: `section`, `property`, `value`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleRow {
    pub section: &'static str,
    pub property: &'static str,
    pub value: String,
}

impl StyleRow {
    /// JSON representation of this row.
    pub fn to_json_value(&self) -> Json {
        Json::object(vec![
            ("section", Json::string(self.section)),
            ("property", Json::string(self.property)),
            ("value", Json::string(self.value.clone())),
        ])
    }
}

fn row(rows: &mut Vec<StyleRow>, section: &'static str, property: &'static str, value: String) {
    rows.push(StyleRow {
        section,
        property,
        value,
    });
}

/// Lists every resolved property of `style` as a key/value row.
///
/// The row order is deterministic and follows [`SECTIONS`]. There is no
/// filtering of "default" values: a panel must be able to show what the
/// engine actually computed, including inherited and initial values.
pub fn inspect_style(style: &ComputedStyle) -> Vec<StyleRow> {
    let mut rows = Vec::with_capacity(40);

    row(
        &mut rows,
        SECTION_DISPLAY,
        "display",
        format!("{:?}", style.display),
    );
    row(
        &mut rows,
        SECTION_DISPLAY,
        "position",
        format!("{:?}", style.position),
    );

    row(&mut rows, SECTION_BOX_MODEL, "width", fmt_size(style.width));
    row(
        &mut rows,
        SECTION_BOX_MODEL,
        "height",
        fmt_size(style.height),
    );
    row(
        &mut rows,
        SECTION_BOX_MODEL,
        "box-sizing",
        format!("{:?}", style.box_sizing),
    );
    row(
        &mut rows,
        SECTION_BOX_MODEL,
        "margin",
        fmt_edge_sizes(style.margin),
    );
    row(
        &mut rows,
        SECTION_BOX_MODEL,
        "padding",
        fmt_edge_f32(style.padding),
    );
    row(
        &mut rows,
        SECTION_BOX_MODEL,
        "border-width",
        fmt_edge_f32(style.border_width),
    );
    row(&mut rows, SECTION_BOX_MODEL, "top", fmt_size(style.top));
    row(&mut rows, SECTION_BOX_MODEL, "right", fmt_size(style.right));
    row(
        &mut rows,
        SECTION_BOX_MODEL,
        "bottom",
        fmt_size(style.bottom),
    );
    row(&mut rows, SECTION_BOX_MODEL, "left", fmt_size(style.left));

    row(&mut rows, SECTION_COLORS, "color", fmt_color(style.color));
    row(
        &mut rows,
        SECTION_COLORS,
        "background-color",
        fmt_color(style.background_color),
    );
    row(
        &mut rows,
        SECTION_COLORS,
        "border-color",
        fmt_border_colors(style.border_color),
    );

    row(
        &mut rows,
        SECTION_FONT,
        "font-size",
        fmt_f32(style.font_size),
    );
    row(
        &mut rows,
        SECTION_FONT,
        "font-weight",
        style.font_weight.to_string(),
    );
    row(
        &mut rows,
        SECTION_FONT,
        "line-height",
        fmt_f32(style.line_height),
    );
    row(
        &mut rows,
        SECTION_FONT,
        "text-align",
        format!("{:?}", style.text_align),
    );
    row(
        &mut rows,
        SECTION_FONT,
        "white-space",
        format!("{:?}", style.white_space),
    );

    row(
        &mut rows,
        SECTION_OVERFLOW,
        "overflow-x",
        format!("{:?}", style.overflow_x),
    );
    row(
        &mut rows,
        SECTION_OVERFLOW,
        "overflow-y",
        format!("{:?}", style.overflow_y),
    );

    row(
        &mut rows,
        SECTION_FLOAT_CLEAR,
        "float",
        format!("{:?}", style.float),
    );
    row(
        &mut rows,
        SECTION_FLOAT_CLEAR,
        "clear",
        format!("{:?}", style.clear),
    );

    row(
        &mut rows,
        SECTION_FLEX,
        "flex-direction",
        format!("{:?}", style.flex_direction),
    );
    row(
        &mut rows,
        SECTION_FLEX,
        "flex-wrap",
        format!("{:?}", style.flex_wrap),
    );
    row(
        &mut rows,
        SECTION_FLEX,
        "justify-content",
        format!("{:?}", style.justify_content),
    );
    row(
        &mut rows,
        SECTION_FLEX,
        "align-items",
        format!("{:?}", style.align_items),
    );
    row(
        &mut rows,
        SECTION_FLEX,
        "align-self",
        format!("{:?}", style.align_self),
    );
    row(
        &mut rows,
        SECTION_FLEX,
        "flex-grow",
        fmt_f32(style.flex_grow),
    );
    row(
        &mut rows,
        SECTION_FLEX,
        "flex-shrink",
        fmt_f32(style.flex_shrink),
    );
    row(
        &mut rows,
        SECTION_FLEX,
        "flex-basis",
        fmt_size(style.flex_basis),
    );
    row(&mut rows, SECTION_FLEX, "row-gap", fmt_size(style.row_gap));
    row(
        &mut rows,
        SECTION_FLEX,
        "column-gap",
        fmt_size(style.column_gap),
    );

    row(
        &mut rows,
        SECTION_GRID,
        "grid-template-columns",
        format!("{:?}", style.grid_template_columns),
    );
    row(
        &mut rows,
        SECTION_GRID,
        "grid-template-rows",
        format!("{:?}", style.grid_template_rows),
    );
    row(
        &mut rows,
        SECTION_GRID,
        "grid-column-start",
        format!("{:?}", style.grid_column_start),
    );
    row(
        &mut rows,
        SECTION_GRID,
        "grid-column-end",
        format!("{:?}", style.grid_column_end),
    );
    row(
        &mut rows,
        SECTION_GRID,
        "grid-row-start",
        format!("{:?}", style.grid_row_start),
    );
    row(
        &mut rows,
        SECTION_GRID,
        "grid-row-end",
        format!("{:?}", style.grid_row_end),
    );

    rows
}

/// Returns only the rows of one section (empty for an unknown section).
pub fn inspect_section(style: &ComputedStyle, section: &str) -> Vec<StyleRow> {
    inspect_style(style)
        .into_iter()
        .filter(|r| r.section == section)
        .collect()
}

/// Finds one row by property name.
pub fn find_row<'a>(rows: &'a [StyleRow], property: &str) -> Option<&'a StyleRow> {
    rows.iter().find(|r| r.property == property)
}

/// Serializes rows as a JSON array of `{section, property, value}` objects.
pub fn rows_to_json(rows: &[StyleRow]) -> String {
    Json::Arr(rows.iter().map(StyleRow::to_json_value).collect()).to_json()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_engine::style::{
        AlignItems, BorderColors, Clear, Color, DisplayMode, EdgeF32, EdgeSizes, FlexDirection,
        Float, OverflowMode, PositionMode, SizeValue,
    };

    #[test]
    fn default_style_is_fully_listed() {
        let rows = inspect_style(&ComputedStyle::default());
        assert_eq!(rows.len(), 40);
        assert_eq!(find_row(&rows, "display").unwrap().value, "Inline");
        assert_eq!(find_row(&rows, "font-size").unwrap().value, "16");
        assert_eq!(find_row(&rows, "line-height").unwrap().value, "19.2");
        assert_eq!(find_row(&rows, "flex-shrink").unwrap().value, "1");
    }

    #[test]
    fn every_property_name_is_unique() {
        let rows = inspect_style(&ComputedStyle::default());
        for (i, a) in rows.iter().enumerate() {
            for b in rows.iter().skip(i + 1) {
                assert_ne!(a.property, b.property, "duplicate property {}", a.property);
            }
        }
    }

    #[test]
    fn sections_cover_every_row() {
        let rows = inspect_style(&ComputedStyle::default());
        for row in &rows {
            assert!(
                SECTIONS.contains(&row.section),
                "unknown section {}",
                row.section
            );
        }
        for section in SECTIONS {
            assert!(!inspect_section(&ComputedStyle::default(), section).is_empty());
        }
    }

    #[test]
    fn display_and_position_come_from_the_computed_style() {
        let style = ComputedStyle {
            display: DisplayMode::Flex,
            position: PositionMode::Absolute,
            ..ComputedStyle::default()
        };
        let rows = inspect_style(&style);
        assert_eq!(find_row(&rows, "display").unwrap().value, "Flex");
        assert_eq!(find_row(&rows, "position").unwrap().value, "Absolute");
    }

    #[test]
    fn box_model_rows_show_resolved_sizes() {
        let style = ComputedStyle {
            width: SizeValue::Percent(50.0),
            margin: EdgeSizes {
                top: SizeValue::Px(1.0),
                right: SizeValue::Px(2.0),
                bottom: SizeValue::Px(3.0),
                left: SizeValue::Px(4.0),
            },
            padding: EdgeF32 {
                top: 5.0,
                right: 6.0,
                bottom: 7.0,
                left: 8.0,
            },
            ..ComputedStyle::default()
        };
        let rows = inspect_style(&style);
        assert_eq!(find_row(&rows, "width").unwrap().value, "50%");
        assert_eq!(find_row(&rows, "margin").unwrap().value, "1px 2px 3px 4px");
        assert_eq!(find_row(&rows, "padding").unwrap().value, "5px 6px 7px 8px");
    }

    #[test]
    fn colors_are_reported_verbatim() {
        let mut style = ComputedStyle::default();
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        style.color = red;
        style.background_color = Color::TRANSPARENT;
        style.border_color = BorderColors {
            top: red,
            right: red,
            bottom: red,
            left: red,
        };
        let rows = inspect_style(&style);
        assert_eq!(
            find_row(&rows, "color").unwrap().value,
            "rgba(255, 0, 0, 255)"
        );
        assert_eq!(
            find_row(&rows, "background-color").unwrap().value,
            "rgba(0, 0, 0, 0)"
        );
        assert!(find_row(&rows, "border-color")
            .unwrap()
            .value
            .contains("top=rgba(255, 0, 0, 255)"));
    }

    #[test]
    fn font_rows_reflect_computed_values() {
        let style = ComputedStyle {
            font_size: 24.0,
            font_weight: 700,
            ..ComputedStyle::default()
        };
        assert_eq!(
            find_row(&inspect_style(&style), "font-size").unwrap().value,
            "24"
        );
        assert_eq!(
            find_row(&inspect_style(&style), "font-weight")
                .unwrap()
                .value,
            "700"
        );
    }

    #[test]
    fn flex_grid_float_and_clear_are_listed() {
        let style = ComputedStyle {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            float: Float::Left,
            clear: Clear::Both,
            overflow_x: OverflowMode::Hidden,
            ..ComputedStyle::default()
        };
        let rows = inspect_style(&style);
        assert_eq!(find_row(&rows, "flex-direction").unwrap().value, "Column");
        assert_eq!(find_row(&rows, "align-items").unwrap().value, "Center");
        assert_eq!(find_row(&rows, "float").unwrap().value, "Left");
        assert_eq!(find_row(&rows, "clear").unwrap().value, "Both");
        assert_eq!(find_row(&rows, "overflow-x").unwrap().value, "Hidden");
        assert_eq!(find_row(&rows, "grid-column-start").unwrap().value, "Auto");
    }

    #[test]
    fn rows_serialize_to_json() {
        let style = ComputedStyle {
            float: Float::Right,
            ..ComputedStyle::default()
        };
        let json = rows_to_json(&inspect_style(&style));
        assert!(json.starts_with('['));
        assert!(json.contains("\"property\":\"float\""));
        assert!(json.contains("\"value\":\"Right\""));
        assert!(json.contains("\"section\":\"grid\""));
    }

    #[test]
    fn unknown_section_and_property_are_empty() {
        let style = ComputedStyle::default();
        assert!(inspect_section(&style, "nope").is_empty());
        assert!(find_row(&inspect_style(&style), "nope").is_none());
    }
}
