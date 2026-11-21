//! The display-list model: the retained command stream consumed by the
//! rasterizer today and by the GPU (wgpu) back end later.
//!
//! A display list is a flat, ordered sequence of [`DisplayCommand`]s. Order
//! is paint order: commands issued later paint above earlier ones. Clip and
//! layer scopes are balanced (`PushClip`/`PopClip`, `PushLayer`/`PopLayer`);
//! the rasterizer treats unbalanced input as a caller error (the clip/layer
//! stacks simply unwind at the end).
//!
//! **Implemented and tested**: the command model and
//! [`DisplayList`](DisplayList) container (see `src/tests/`), including
//! [`DisplayCommand::DrawImage`].
//! **Planned**: non-rectangular paths, gradients, shadows, transforms — the
//! enum is designed to grow additively.

use std::sync::Arc;

use gudea_engine::style::{BorderColors, Color, EdgeF32};
use gudea_layout::Rect;

use crate::image::RgbaImage;

/// How source pixels are sampled when an image is scaled into its rect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageFilter {
    /// Pick the single nearest source texel (crisp for pixel art).
    #[default]
    Nearest,
    /// Bilinear interpolation of the four neighbouring texels (smooth).
    Bilinear,
}

/// One drawing/state command of a display list.
///
/// All geometry is in CSS pixels (see the crate docs for the coordinate
/// system). Colors are straight (non-premultiplied) sRGB with alpha.
#[derive(Debug, Clone, PartialEq)]
pub enum DisplayCommand {
    /// Fills `rect` with `color` using src-over alpha blending.
    FillRect { rect: Rect, color: Color },
    /// Draws a box border inside `rect` with per-edge widths `widths`
    /// (top/right/bottom/left, pixels), painted inward from the rect edges,
    /// each edge in its own color from `colors` (top/right/bottom/left).
    DrawBorder {
        rect: Rect,
        widths: EdgeF32,
        colors: BorderColors,
    },
    /// Draws the string `text` with its top-left at `(x, y)`, using the
    /// embedded placeholder micro-font at `font_size` CSS pixels (see
    /// [`crate::font`] — this is not real font rendering yet).
    DrawText {
        x: f32,
        y: f32,
        text: String,
        font_size: f32,
        color: Color,
    },
    /// Draws a decoded image into `rect` (the image is stretched to fill the
    /// rect), using `filter` to sample source pixels and src-over compositing
    /// with the source alpha multiplied by `opacity` (`0.0`–`1.0`). Clip and
    /// layer scopes apply like to every other command.
    DrawImage {
        rect: Rect,
        image: Arc<RgbaImage>,
        opacity: f32,
        filter: ImageFilter,
    },
    /// Intersects the clip stack with `rect` until the matching [`Self::PopClip`].
    PushClip { rect: Rect },
    /// Pops the innermost clip.
    PopClip,
    /// Starts an isolated layer; everything until the matching
    /// [`Self::PopLayer`] is composited as a group with `opacity`
    /// (`0.0`–`1.0`) applied uniformly at pop time (group opacity, not
    /// per-primitive opacity).
    PushLayer { opacity: f32 },
    /// Composites and pops the innermost layer.
    PopLayer,
}

/// An ordered display list (paint order).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DisplayList {
    pub commands: Vec<DisplayCommand>,
}

impl DisplayList {
    /// An empty display list.
    pub fn new() -> Self {
        DisplayList {
            commands: Vec::new(),
        }
    }

    /// Appends a command (later = painted above).
    pub fn push(&mut self, command: DisplayCommand) {
        self.commands.push(command);
    }

    /// The commands in paint order.
    pub fn commands(&self) -> &[DisplayCommand] {
        &self.commands
    }

    /// Consumes the list into its commands.
    pub fn into_commands(self) -> Vec<DisplayCommand> {
        self.commands
    }

    /// Number of commands.
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// `true` when the list has no commands.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

impl From<Vec<DisplayCommand>> for DisplayList {
    fn from(commands: Vec<DisplayCommand>) -> Self {
        DisplayList { commands }
    }
}

impl FromIterator<DisplayCommand> for DisplayList {
    fn from_iter<I: IntoIterator<Item = DisplayCommand>>(iter: I) -> Self {
        DisplayList {
            commands: iter.into_iter().collect(),
        }
    }
}
