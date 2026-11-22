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
//! [`DisplayCommand::DrawImage`], [`DisplayCommand::FillGradient`] (linear and
//! radial, sRGB-space stop interpolation), [`DisplayCommand::DrawShadow`]
//! (separable box-blur approximation) and the [`Transform`] state commands
//! [`DisplayCommand::PushTransform`]/[`DisplayCommand::PopTransform`].
//! **Planned**: non-rectangular paths, real Gaussian shadows, antialiasing —
//! the enum is designed to grow additively.
//!
//! ### Documented limitations
//! * Gradient stops are interpolated in **gamma-encoded sRGB** space (each
//!   channel, including alpha, is lerped as a plain `u8`-scale value). This is
//!   *not* linear-light interpolation and is not premultiplied sRGB as CSS
//!   specifies. It is a deliberate, deterministic simplification; see
//!   [`crate::raster`].
//! * Shadows use a two-pass **box blur** (horizontal then vertical) as a
//!   deterministic approximation of a Gaussian blur, not a true Gaussian.
//! * Transforms are affine (no perspective). Clip rects are device-space and
//!   are not transformed. The transform stack is depth-bounded (see
//!   [`crate::raster::MAX_TRANSFORM_STACK`]).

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

/// A single color stop of a gradient. `offset` is a normalized position in
/// `[0.0, 1.0]` (out-of-range values are clamped when the gradient is
/// sampled); `color` is straight (non-premultiplied) sRGB with alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorStop {
    pub offset: f32,
    pub color: Color,
}

/// A linear gradient defined by a start/end point in the drawing's **local**
/// coordinate space. A pixel's parameter is the projection of its centre onto
/// the line `start → end`, clamped to `[0, 1]` by the stop sampler.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearGradient {
    pub start: (f32, f32),
    pub end: (f32, f32),
    pub stops: Vec<ColorStop>,
}

/// A radial gradient centred at `center` (local space) with `radius` in
/// pixels. A pixel's parameter is its centre's distance from `center` divided
/// by `radius`.
#[derive(Debug, Clone, PartialEq)]
pub struct RadialGradient {
    pub center: (f32, f32),
    pub radius: f32,
    pub stops: Vec<ColorStop>,
}

/// A gradient paint source. Stops may be supplied in any order; the rasterizer
/// sorts them by offset once per draw command. Adjacent stops are
/// interpolated in sRGB space (documented limitation above).
#[derive(Debug, Clone, PartialEq)]
pub enum Gradient {
    Linear(LinearGradient),
    Radial(RadialGradient),
}

/// A 2D affine transform in CSS matrix convention:
///
/// ```text
/// [ a  c  e ]
/// [ b  d  f ]
/// [ 0  0  1 ]
/// ```
///
/// mapping a point `(x, y)` to `(a·x + c·y + e, b·x + d·y + f)`.
/// [`Self::translate`], [`Self::scale`] and [`Self::rotate`] construct the
/// three supported primitives; [`Self::concat`] composes them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Transform {
    /// The identity transform.
    pub const IDENTITY: Transform = Transform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    /// The identity transform.
    pub fn identity() -> Transform {
        Transform::IDENTITY
    }

    /// A translation by `(dx, dy)`.
    pub fn translate(dx: f32, dy: f32) -> Transform {
        Transform {
            e: dx,
            f: dy,
            ..Transform::IDENTITY
        }
    }

    /// A scale by `(sx, sy)` about the origin.
    pub fn scale(sx: f32, sy: f32) -> Transform {
        Transform {
            a: sx,
            d: sy,
            ..Transform::IDENTITY
        }
    }

    /// A counter-clockwise rotation by `radians` about the origin (screen
    /// coordinates have `y` down, so this appears clockwise on screen).
    pub fn rotate(radians: f32) -> Transform {
        let (s, c) = radians.sin_cos();
        Transform {
            a: c,
            b: s,
            c: -s,
            d: c,
            ..Transform::IDENTITY
        }
    }

    /// Composes two transforms: the result applies `next` first, then `self`
    /// (matrix product `self · next`). Pushing a transform `T` onto the state
    /// stack with current transform `CTM` yields `CTM.concat(T)`.
    pub fn concat(self, next: Transform) -> Transform {
        Transform {
            a: self.a * next.a + self.c * next.b,
            b: self.b * next.a + self.d * next.b,
            c: self.a * next.c + self.c * next.d,
            d: self.b * next.c + self.d * next.d,
            e: self.a * next.e + self.c * next.f + self.e,
            f: self.b * next.e + self.d * next.f + self.f,
        }
    }

    /// Maps a local point through this transform.
    pub fn map_point(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// The inverse transform, or `None` for a singular (zero-determinant)
    /// matrix. Used both for inverse-mapping pixels during rasterization and
    /// as groundwork for future hit-testing (device → local coordinates).
    pub fn inverse(self) -> Option<Transform> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let ia = self.d / det;
        let ib = -self.b / det;
        let ic = -self.c / det;
        let id = self.a / det;
        Some(Transform {
            a: ia,
            b: ib,
            c: ic,
            d: id,
            e: -(ia * self.e + ic * self.f),
            f: -(ib * self.e + id * self.f),
        })
    }

    /// Maps a **device** point back to local coordinates through the inverse,
    /// returning `None` when this transform is singular. This is the inverse
    /// mapping hit-testing will use; no hit-testing is implemented yet.
    pub fn map_point_inverse(self, x: f32, y: f32) -> Option<(f32, f32)> {
        self.inverse().map(|inv| inv.map_point(x, y))
    }

    /// The axis-aligned bounding box of the four transformed corners of
    /// `rect`.
    pub fn map_rect(self, rect: Rect) -> Rect {
        let (x0, y0) = self.map_point(rect.x, rect.y);
        let (x1, y1) = self.map_point(rect.right(), rect.y);
        let (x2, y2) = self.map_point(rect.x, rect.bottom());
        let (x3, y3) = self.map_point(rect.right(), rect.bottom());
        let min_x = x0.min(x1).min(x2).min(x3);
        let max_x = x0.max(x1).max(x2).max(x3);
        let min_y = y0.min(y1).min(y2).min(y3);
        let max_y = y0.max(y1).max(y2).max(y3);
        Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }

    /// Whether this is exactly the identity transform.
    pub fn is_identity(self) -> bool {
        self == Transform::IDENTITY
    }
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
    /// Draws the string `text` with its top-left at `(x, y)` at `font_size`
    /// CSS pixels. The command carries no family/weight/italic: those come
    /// from the [`Rasterizer`](crate::Rasterizer)'s configured
    /// [`TextStyle`](crate::TextStyle). When a [`FontBook`](crate::FontBook)
    /// is configured, the real font path shapes outlines and composites
    /// cached coverage masks; otherwise (or if no face is available) the
    /// embedded bitmap font is the explicit fallback. Command semantics are
    /// the same in both cases.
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
    /// Fills `rect` with a gradient. `gradient` carries the stops and the
    /// linear/radial geometry; `opacity` (`0.0`–`1.0`) scales the sampled
    /// stop alpha during src-over compositing. Stop colours and alpha are
    /// interpolated in sRGB space (see the module-level limitations). Clip,
    /// layer and transform state apply like to every other command.
    FillGradient {
        rect: Rect,
        gradient: Gradient,
        opacity: f32,
    },
    /// Draws a box shadow: the shadow shape is `rect` expanded by `spread`
    /// pixels on every side (negative `spread` shrinks it) and moved by
    /// `offset` `(dx, dy)`. `blur` is a deterministic separable box-blur
    /// amount in pixels (see [`crate::raster`]). The shape is composited in
    /// `color` (src-over), so callers should issue this before the box's own
    /// paint. Clip, layer and transform state apply.
    DrawShadow {
        rect: Rect,
        offset: (f32, f32),
        blur: f32,
        spread: f32,
        color: Color,
    },
    /// Pushes a transform onto the transform state stack. Every subsequent
    /// draw command maps its local geometry through the composed transform
    /// until the matching [`Self::PopTransform`]. The three primitives are
    /// built with [`Transform::translate`], [`Transform::scale`] and
    /// [`Transform::rotate`] and combined with [`Transform::concat`]. The
    /// stack is depth-bounded (see [`crate::raster::MAX_TRANSFORM_STACK`]).
    PushTransform { transform: Transform },
    /// Pops the innermost transform.
    PopTransform,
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
