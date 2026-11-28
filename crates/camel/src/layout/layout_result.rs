//! Typesetting options, failures, and outputs in source pixels.

use image::RgbaImage;
use serde::Serialize;

use crate::Rect;

/// Font size, spacing, and padding limits for fitting text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOptions {
    /// Smallest font size, in pixels, that may be used.
    pub min_font_size: u32,
    /// Largest font size, in pixels, that may be used.
    pub max_font_size: u32,
    /// Minimum edge clearance; actual clearance is at least one fifth of ink height.
    pub padding: u32,
    /// Line advance as a multiple of the font size; must be at least 1.
    pub line_spacing: f32,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            min_font_size: 10,
            max_font_size: 64,
            padding: 3,
            line_spacing: 1.15,
        }
    }
}

/// Failure to fit or render translated text.
#[derive(Debug, thiserror::Error)]
pub enum LayoutError {
    /// Erasing the source text failed.
    #[error("paper erasure failed: {0}")]
    Erasure(#[from] crate::erasure::EraseError),
    /// The font data could not be parsed.
    #[error("invalid font: {0}")]
    Font(String),
    /// The font cannot render a character of the translation.
    #[error("font has no glyph for {0:?}")]
    MissingGlyph(char),
    /// The translation contains no renderable text.
    #[error("translation is empty")]
    EmptyText,
    /// The [`LayoutOptions`] are out of range.
    #[error(
        "font sizes must be positive and ordered, and line spacing must be finite and at least 1"
    )]
    InvalidOptions,
    /// The bubble interior is empty or extends beyond its bounds.
    #[error("bubble spans must lie inside a nonempty bounding rectangle")]
    InvalidShape,
    /// The text does not fit even at the given minimum font size.
    #[error("translation does not fit at the minimum font size of {0}px")]
    NoFit(u32),
    /// The page does not match the image it is rendered onto.
    #[error("page dimensions or region bounds do not match the image")]
    Dimensions,
    /// Typesetting one region failed.
    #[error("typeset region {id}")]
    Region {
        /// Identifier of the failing region.
        id: u32,
        /// Underlying failure.
        #[source]
        source: Box<LayoutError>,
    },
}

/// One glyph placed in page pixels.
#[derive(Clone, Debug, Serialize)]
pub struct PositionedGlyph {
    /// Rendered character.
    pub character: char,
    /// Bitmap bounds of the rasterized glyph.
    pub bounds: Rect,
}

/// One typeset line of text.
#[derive(Clone, Debug, Serialize)]
pub struct Line {
    /// Line text.
    pub text: String,
    /// Line bounds in page pixels.
    pub bounds: Rect,
}

/// A fitted text layout for one region.
#[derive(Clone, Debug, Serialize)]
pub struct Layout {
    /// Chosen font size in pixels.
    pub font_size: u32,
    /// Lines in top-to-bottom order.
    pub lines: Vec<Line>,
    /// Every rendered glyph in reading order.
    pub glyphs: Vec<PositionedGlyph>,
}

/// A positioned, transparent text layer for one dialogue region.
#[derive(Debug)]
pub struct TextLayer {
    /// Identifier of the typeset region.
    pub region_id: u32,
    /// Layer bounds in page pixels.
    pub bounds: Rect,
    /// Layout the layer was rendered from.
    pub layout: Layout,
    /// Text pixels over a transparent background, sized to the glyph union.
    pub image: RgbaImage,
}
