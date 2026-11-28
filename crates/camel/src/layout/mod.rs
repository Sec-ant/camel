//! Shape-aware horizontal typesetting with glyph-bound checks.
//!
//! [`Typesetter`] fits translated text into each bubble's typesetting interior,
//! choosing the largest font size whose rasterized glyphs stay inside the interior,
//! then erases the source text and draws the result. Layout geometry is in
//! original-image pixels with a top-left origin.

use std::collections::HashMap;

#[cfg(test)]
mod fitting_tests;
mod font;
mod line_breaking;
#[cfg(test)]
mod rendering_tests;
mod shape;
use self::{
    font::{Font, Metrics},
    line_breaking::{
        BreakScratch, CachedBreaks, WordBreaks, break_lines_with_words_scratch, layout_orphans,
        layout_particle_splits, layout_word_splits, word_hint_splits, word_splits,
    },
    shape::{Placement, Shape},
};

#[cfg(test)]
use image::Rgb;
use image::{Pixel, RgbImage, Rgba, RgbaImage};
use serde::Serialize;

use crate::{Bubble, Page, Rect, TextBlock};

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

/// Fits and renders translated text with one loaded font.
pub struct Typesetter {
    font: Font,
    word_break_hints: Vec<Vec<char>>,
}

impl std::fmt::Debug for Typesetter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Typesetter").finish_non_exhaustive()
    }
}

impl Typesetter {
    /// Loads a typesetter from TrueType or OpenType font data.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::Font`] when the font data cannot be parsed.
    pub fn new(font_bytes: &[u8]) -> Result<Self, LayoutError> {
        Font::from_bytes(font_bytes)
            .map(|font| Self {
                font,
                word_break_hints: Vec::new(),
            })
            .map_err(LayoutError::Font)
    }

    /// Prefers keeping these words together when a balanced layout permits it.
    #[must_use]
    pub fn with_word_break_hints(mut self, words: &[String]) -> Self {
        self.word_break_hints = words
            .iter()
            .map(|word| word.chars().collect::<Vec<_>>())
            .filter(|word| word.len() > 1 && !word.contains(&'\n'))
            .collect();
        self
    }

    /// Finds the largest integer font size with font-relative breathing room.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::InvalidOptions`], [`LayoutError::EmptyText`],
    /// [`LayoutError::MissingGlyph`], or [`LayoutError::InvalidShape`] for invalid
    /// inputs, and [`LayoutError::NoFit`] when no allowed size fits.
    pub fn fit(
        &self,
        text: &str,
        bubble: &Bubble,
        options: LayoutOptions,
    ) -> Result<Layout, LayoutError> {
        self.fit_internal(text, bubble, options, false, None, false)
    }

    fn fit_internal(
        &self,
        text: &str,
        bubble: &Bubble,
        options: LayoutOptions,
        avoid_orphans: bool,
        source_bounds: Option<Rect>,
        anchor_to_source: bool,
    ) -> Result<Layout, LayoutError> {
        validate_options(options)?;
        let chars = characters(text)?;
        for &character in &chars {
            if !character.is_whitespace() && self.font.lookup_glyph_index(character) == 0 {
                return Err(LayoutError::MissingGlyph(character));
            }
        }
        let hint_splits = word_hint_splits(&chars, &self.word_break_hints);
        let mut word_splits = word_splits(&chars);
        for (word, hint) in word_splits.iter_mut().zip(&hint_splits) {
            *word |= *hint;
        }
        let breaks = WordBreaks {
            words: &word_splits,
            hints: &hint_splits,
        };
        let shape = Shape::new(bubble)?;
        let mut placement = shape.placement(source_bounds);
        if let Some(source) =
            source_bounds.filter(|source| anchor_to_source && source.width > 0 && source.height > 0)
        {
            placement.center = [
                f64::from(source.x) + f64::from(source.width) / 2.0,
                f64::from(source.y) + f64::from(source.height) / 2.0,
            ];
            placement.body_center = placement.center;
            placement.aspect =
                (f64::from(source.width) / f64::from(source.height)).clamp(0.25, 4.0);
        }
        let mut fallback: Option<(usize, Layout)> = None;
        let mut smallest_candidate = options.min_font_size;
        let metrics_at = |size| {
            chars
                .iter()
                .map(|&c| {
                    if c == '\n' {
                        Metrics::default()
                    } else {
                        self.font.metrics(c, size as f32)
                    }
                })
                .collect::<Vec<_>>()
        };
        for size in (options.min_font_size..=options.max_font_size).rev() {
            if size < smallest_candidate {
                break;
            }
            let metrics = metrics_at(size);
            if let Some(layout) =
                fit_size_with_words(&chars, &metrics, &shape, size, options, placement, &breaks)
            {
                let orphans = layout_orphans(&chars, &layout);
                if !avoid_orphans || orphans == 0 {
                    let split_count = layout_word_splits(&chars, &layout, &word_splits);
                    let particles = layout_particle_splits(&chars, &layout, &word_splits);
                    if avoid_orphans && particles > 0 && size >= 20 {
                        let floor = options
                            .min_font_size
                            .max(size.saturating_sub(2))
                            .max((u64::from(size) * 92).div_ceil(100) as u32);
                        for smaller in (floor..size).rev() {
                            if let Some(candidate) = fit_size_with_words(
                                &chars,
                                &metrics_at(smaller),
                                &shape,
                                smaller,
                                options,
                                placement,
                                &breaks,
                            ) && candidate.lines.len() <= layout.lines.len()
                                && layout_orphans(&chars, &candidate) == 0
                                && layout_particle_splits(&chars, &candidate, &word_splits)
                                    < particles
                                && layout_word_splits(&chars, &candidate, &word_splits)
                                    <= split_count
                            {
                                return Ok(candidate);
                            }
                        }
                    }
                    if avoid_orphans && split_count > 0 && size >= 20 {
                        let floor = options
                            .min_font_size
                            .max(size.saturating_sub(3))
                            .max((u64::from(size) * 90).div_ceil(100) as u32);
                        for smaller in (floor..size).rev() {
                            if let Some(candidate) = fit_size_with_words(
                                &chars,
                                &metrics_at(smaller),
                                &shape,
                                smaller,
                                options,
                                placement,
                                &breaks,
                            ) && candidate.lines.len() == layout.lines.len()
                                && layout_orphans(&chars, &candidate) == 0
                                && layout_word_splits(&chars, &candidate, &word_splits)
                                    < split_count
                            {
                                return Ok(candidate);
                            }
                        }
                    }
                    return Ok(layout);
                }
                if fallback.is_none() {
                    // A modest reduction is preferable to an isolated final character.
                    // Keep a floor so a difficult shape cannot make all text tiny.
                    smallest_candidate = options
                        .min_font_size
                        .max((u64::from(size) * 85 / 100) as u32);
                }
                if fallback.as_ref().is_none_or(|(count, _)| orphans < *count) {
                    fallback = Some((orphans, layout));
                }
            }
        }
        fallback
            .map(|(_, layout)| layout)
            .ok_or(LayoutError::NoFit(options.min_font_size))
    }

    /// Typesets every translated region of `page` onto `image` and returns the layouts.
    ///
    /// Uses a page-wide OCR text scale and prefers balanced final lines.
    /// Balances the text block within the balloon body; open edges may use the
    /// original text center as a limited placement hint in either axis.
    /// Without source word heights, uses the largest fitting sizes.
    /// Preflights every translation before modifying the image.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::Region`] when any region cannot be fitted,
    /// [`LayoutError::Dimensions`] for a mismatched image, and
    /// [`LayoutError::Erasure`] when source text cannot be erased.
    pub fn render(
        &self,
        image: &mut RgbImage,
        page: &Page,
        options: LayoutOptions,
    ) -> Result<Vec<Layout>, LayoutError> {
        self.render_with_source_anchors(image, page, options, &[])
    }

    /// Typesets like [`Typesetter::render`], anchoring listed regions to their source text.
    ///
    /// Regions whose IDs appear in `source_anchors` keep their source position and scale.
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Typesetter::render`].
    pub fn render_with_source_anchors(
        &self,
        image: &mut RgbImage,
        page: &Page,
        options: LayoutOptions,
        source_anchors: &[u32],
    ) -> Result<Vec<Layout>, LayoutError> {
        let (layouts, colors) = self.prepare_layouts(image, page, options, source_anchors)?;
        let erasures = crate::erasure::prepare_erasures(
            image,
            page.regions
                .iter()
                .filter(|region| region.translation.is_some())
                .map(|region| &region.bubble),
        )?;
        for erasure in erasures {
            erasure.apply(image)?;
        }
        let mut bitmaps = HashMap::new();
        for (layout, color) in layouts.iter().zip(colors) {
            for glyph in &layout.glyphs {
                let bitmap = bitmaps
                    .entry((glyph.character, layout.font_size))
                    .or_insert_with(|| {
                        self.font
                            .rasterize(glyph.character, layout.font_size as f32)
                            .1
                    });
                for (index, &alpha) in bitmap.iter().enumerate() {
                    if alpha == 0 {
                        continue;
                    }
                    let x = glyph.bounds.x + index as u32 % glyph.bounds.width;
                    let y = glyph.bounds.y + index as u32 / glyph.bounds.width;
                    let pixel = image.get_pixel_mut(x, y);
                    for (channel, foreground) in pixel.0.iter_mut().zip(color) {
                        *channel = ((u32::from(*channel) * (255 - u32::from(alpha))
                            + u32::from(foreground) * u32::from(alpha)
                            + 127)
                            / 255) as u8;
                    }
                }
            }
        }
        Ok(layouts)
    }

    /// Rasterizes translated regions as individually positioned transparent text layers.
    ///
    /// `source` is only read for text color and scale; regions without glyphs get no layer.
    ///
    /// # Errors
    ///
    /// Fails under the same fitting conditions as [`Typesetter::render`].
    pub fn text_layers(
        &self,
        source: &RgbImage,
        page: &Page,
        options: LayoutOptions,
        source_anchors: &[u32],
    ) -> Result<Vec<TextLayer>, LayoutError> {
        let (layouts, colors) = self.prepare_layouts(source, page, options, source_anchors)?;
        let mut bitmaps = HashMap::new();
        let mut layers = Vec::new();
        for ((region, layout), color) in page
            .regions
            .iter()
            .filter(|region| region.translation.is_some())
            .zip(layouts)
            .zip(colors)
        {
            let Some(bounds) = layout
                .glyphs
                .iter()
                .map(|glyph| glyph.bounds)
                .reduce(Rect::union)
            else {
                continue;
            };
            let mut image = RgbaImage::new(bounds.width, bounds.height);
            for glyph in &layout.glyphs {
                let bitmap = bitmaps
                    .entry((glyph.character, layout.font_size))
                    .or_insert_with(|| {
                        self.font
                            .rasterize(glyph.character, layout.font_size as f32)
                            .1
                    });
                for (index, &alpha) in bitmap.iter().enumerate() {
                    if alpha == 0 {
                        continue;
                    }
                    let x = glyph.bounds.x - bounds.x + index as u32 % glyph.bounds.width;
                    let y = glyph.bounds.y - bounds.y + index as u32 / glyph.bounds.width;
                    image
                        .get_pixel_mut(x, y)
                        .blend(&Rgba([color[0], color[1], color[2], alpha]));
                }
            }
            layers.push(TextLayer {
                region_id: region.block.id,
                bounds,
                layout,
                image,
            });
        }
        Ok(layers)
    }

    fn prepare_layouts(
        &self,
        image: &RgbImage,
        page: &Page,
        options: LayoutOptions,
        source_anchors: &[u32],
    ) -> Result<(Vec<Layout>, Vec<[u8; 3]>), LayoutError> {
        validate_options(options)?;
        if image.dimensions() != (page.width, page.height) {
            return Err(LayoutError::Dimensions);
        }
        let source_heights: Vec<_> = page
            .regions
            .iter()
            .filter(|region| region.translation.is_some())
            .map(|region| source_ink_height(&region.block))
            .collect();
        let page_height = median(source_heights.iter().flatten().copied().collect());
        let reference = if page.regions.iter().any(|region| {
            region
                .translation
                .as_ref()
                .is_some_and(|text| text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)))
        }) && self.font.lookup_glyph_index('国') != 0
        {
            '国'
        } else {
            'M'
        };
        let reference_height = self.font.metrics(reference, 64.0).height.max(1) as f32;
        let mut layouts = Vec::new();
        let mut translated_index = 0;
        for region in &page.regions {
            if let Some(text) = &region.translation {
                let bubble = &region.bubble;
                if bubble.bounds.right() > page.width
                    || bubble.bounds.bottom() > page.height
                    || bubble
                        .erase
                        .iter()
                        .any(|s| s.start >= s.end || s.end > page.width || s.y >= page.height)
                {
                    return Err(LayoutError::Dimensions);
                }
                if bubble.background_issue.is_some()
                    || bubble.background_model.as_ref().is_some_and(|model| {
                        model.domain.right() > page.width
                            || model.domain.bottom() > page.height
                            || bubble.erase.iter().any(|span| {
                                model.color_at(span.start, span.y).is_none()
                                    || model.color_at(span.end - 1, span.y).is_none()
                            })
                    })
                {
                    return Err(LayoutError::InvalidShape);
                }
                let mut region_options = options;
                if let Some(size) = region.font_size {
                    if size < options.min_font_size || size > options.max_font_size {
                        return Err(LayoutError::Region {
                            id: region.block.id,
                            source: Box::new(LayoutError::InvalidOptions),
                        });
                    }
                    region_options.min_font_size = size;
                    region_options.max_font_size = size;
                } else if let Some(page_height) = page_height {
                    let source_height = source_heights[translated_index].unwrap_or(page_height);
                    let ink_height = if source_anchors.contains(&region.block.id) {
                        source_height as f32 * 1.3
                    } else {
                        preferred_ink_height(page_height, source_height)
                    };
                    let preferred_size = (ink_height * 64.0 / reference_height).round() as u32;
                    region_options.max_font_size =
                        preferred_size.clamp(options.min_font_size, options.max_font_size);
                }
                translated_index += 1;
                layouts.push(
                    self.fit_internal(
                        text,
                        bubble,
                        region_options,
                        true,
                        Some(region.block.bounds),
                        source_anchors.contains(&region.block.id),
                    )
                    .map_err(|source| LayoutError::Region {
                        id: region.block.id,
                        source: Box::new(source),
                    })?,
                );
            }
        }
        let colors: Vec<_> = page
            .regions
            .iter()
            .filter(|region| region.translation.is_some())
            .map(|region| {
                crate::lettering::chromatic_glyph_color(image, &region.block, &region.bubble)
                    .unwrap_or_else(|| {
                        let [r, g, b] = region.bubble.background.map(u32::from);
                        let foreground = if r * 299 + g * 587 + b * 114 < 128_000 {
                            255
                        } else {
                            0
                        };
                        [foreground; 3]
                    })
            })
            .collect();
        Ok((layouts, colors))
    }
}

fn median(mut values: Vec<u32>) -> Option<u32> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    Some(values[values.len() / 2])
}

fn source_ink_height(block: &TextBlock) -> Option<u32> {
    median(
        block
            .words
            .iter()
            .filter(|word| word.bounds.height > 0 && word.text.chars().any(char::is_alphabetic))
            .map(|word| word.bounds.height)
            .collect(),
    )
}

fn preferred_ink_height(page_height: u32, local_height: u32) -> f32 {
    // CJK strokes need a little more ink height than Latin capitals. A median
    // per bubble prevents long news captions from dominating the page style.
    // Small differences between OCR boxes should not create different Chinese
    // sizes; larger differences can still represent deliberate emphasis.
    let page_height = page_height as f32;
    let local_ratio = (local_height as f32 / page_height).clamp(0.5, 1.5);
    let difference = local_ratio - 1.0;
    let emphasis = difference.signum() * (difference.abs() - 0.1).max(0.0) * 0.375;
    page_height * 1.3 * (1.0 + emphasis)
}

fn validate_options(options: LayoutOptions) -> Result<(), LayoutError> {
    if options.min_font_size == 0
        || options.min_font_size > options.max_font_size
        || !options.line_spacing.is_finite()
        || options.line_spacing < 1.0
    {
        return Err(LayoutError::InvalidOptions);
    }
    Ok(())
}

fn characters(text: &str) -> Result<Vec<char>, LayoutError> {
    let mut chars = Vec::new();
    for character in text.trim().chars() {
        let character = if character.is_whitespace() && character != '\n' {
            ' '
        } else {
            character
        };
        if character == ' ' && chars.last().is_some_and(|c| *c == ' ' || *c == '\n') {
            continue;
        }
        if character == '\n' && chars.last() == Some(&' ') {
            chars.pop();
        }
        if character == '\n' && chars.last() == Some(&'\n') {
            continue;
        }
        chars.push(character);
    }
    if chars.is_empty() {
        Err(LayoutError::EmptyText)
    } else {
        Ok(chars)
    }
}

struct LayoutCandidate {
    layout: Layout,
    hint_splits: usize,
    line_score: f64,
    position_score: f64,
    wrapping_score: f64,
}

impl LayoutCandidate {
    fn score(&self) -> f64 {
        self.line_score + self.position_score + self.wrapping_score
    }

    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        self.hint_splits
            .cmp(&other.hint_splits)
            .then_with(|| self.score().total_cmp(&other.score()))
    }
}

fn fit_size_with_words(
    chars: &[char],
    metrics: &[Metrics],
    shape: &Shape,
    size: u32,
    options: LayoutOptions,
    placement: Placement,
    breaks: &WordBreaks<'_>,
) -> Option<Layout> {
    fit_candidates_with_words(chars, metrics, shape, size, options, placement, breaks)?
        .into_iter()
        .min_by(LayoutCandidate::compare)
        .map(|candidate| candidate.layout)
}

fn fit_candidates_with_words(
    chars: &[char],
    metrics: &[Metrics],
    shape: &Shape,
    size: u32,
    options: LayoutOptions,
    placement: Placement,
    breaks: &WordBreaks<'_>,
) -> Option<Vec<LayoutCandidate>> {
    let covered = shape.covered;
    let area = u64::from(shape.bounds.width) * u64::from(shape.bounds.height);
    // Long rectangular text regions are prose, even when they contain a
    // single paragraph or the rectangle is wider than a typical caption.
    let prose = covered >= area - area / 10
        && (chars.iter().filter(|&&c| c == '\n').count() >= 2
            && u64::from(shape.bounds.height) >= u64::from(shape.bounds.width) * 2
            || chars.iter().filter(|c| !c.is_whitespace()).count() >= 120);
    let ink_top = metrics
        .iter()
        .map(|m| m.ymin + m.height as i32)
        .max()?
        .max(0);
    let ink_bottom = metrics.iter().map(|m| m.ymin).min()?.min(0);
    let ink_height = (ink_top - ink_bottom) as u32;
    if ink_height == 0 {
        return None;
    }
    let padding = options.padding.max(ink_height.div_ceil(5));
    let step = ((size as f32 * options.line_spacing).ceil() as u32).max(ink_height);
    let max_lines = (shape.bounds.height.checked_sub(ink_height)? / step + 1) as usize;
    let mut candidates = Vec::new();
    let mut band_common = Vec::new();
    let mut band_scratch = Vec::new();
    let mut bands = Vec::new();
    let mut dp_scratch = BreakScratch::default();
    for count in 1..=max_lines.min(chars.len()) {
        let mut best: Option<LayoutCandidate> = None;
        let Some(height) = (count as u32 - 1)
            .checked_mul(step)
            .and_then(|extra| ink_height.checked_add(extra))
        else {
            break;
        };
        let minimum_top = shape.bounds.y.checked_add(padding)?;
        let Some(maximum_top) = height
            .checked_add(padding)
            .and_then(|total| shape.bounds.bottom().checked_sub(total))
        else {
            continue;
        };
        if minimum_top > maximum_top {
            continue;
        }
        let clamp_top = |top: f64| {
            top.round()
                .clamp(f64::from(minimum_top), f64::from(maximum_top)) as u32
        };
        let mut positions: Vec<_> = [
            placement.center[1],
            placement.body_center[1],
            shape.bbox_placement().center[1],
        ]
        .into_iter()
        .map(|center| clamp_top(center - f64::from(height) / 2.0))
        .collect();
        // Sampling the full feasible range also handles concavities or holes
        // crossing the preferred center. Exact target positions are always tried.
        positions.extend((minimum_top..=maximum_top).step_by(ink_height.div_ceil(2) as usize));
        if prose {
            positions.push(minimum_top);
        }
        positions.push(maximum_top);
        positions.sort_unstable();
        positions.dedup();
        let refinement_limit = positions.len() + 3;
        let mut candidate = 0;
        let mut previous_breaks: Option<CachedBreaks> = None;
        while candidate < positions.len() {
            let top = positions[candidate];
            candidate += 1;
            bands.clear();
            let mut all_bands_ok = true;
            for i in 0..count {
                if let Some(band) = shape.band_into(
                    top + i as u32 * step,
                    ink_height,
                    padding,
                    placement.center[0],
                    &mut band_common,
                    &mut band_scratch,
                ) {
                    bands.push(band);
                } else {
                    all_bands_ok = false;
                    break;
                }
            }
            if !all_bands_ok {
                continue;
            }
            let line_breaks = if let Some(cached) = previous_breaks
                .as_ref()
                .filter(|cached| cached.bands == bands)
            {
                cached.result.clone()
            } else {
                let result =
                    break_lines_with_words_scratch(chars, metrics, &bands, breaks, &mut dp_scratch);
                previous_breaks = Some(CachedBreaks {
                    bands: bands.clone(),
                    result: result.clone(),
                });
                result
            };
            let Some((hint_breaks, line_score, ranges)) = line_breaks else {
                continue;
            };
            let widths: Vec<_> = ranges
                .iter()
                .map(|&(start, end)| {
                    let (left, right) = ink_bounds(&metrics[start..end]);
                    (right - left) as u32
                })
                .collect();
            let origins: Vec<_> = bands
                .iter()
                .zip(&widths)
                .zip(&ranges)
                .map(|((&(left, right), &width), &(start, _))| {
                    if prose {
                        let indent = if start > 0 && chars[start - 1] == '\n' {
                            size.saturating_mul(2).min(right - left - width)
                        } else {
                            0
                        };
                        left + indent
                    } else {
                        (placement.center[0] - f64::from(width) / 2.0)
                            .round()
                            .clamp(f64::from(left), f64::from(right - width))
                            as u32
                    }
                })
                .collect();
            let total_width: f64 = widths.iter().map(|&width| f64::from(width)).sum();
            let mut center = [0.0, 0.0];
            let mut position_score = 0.0;
            for (line, (&width, &left)) in widths.iter().zip(&origins).enumerate() {
                let mass = f64::from(width) / total_width;
                let x = f64::from(left) + f64::from(width) / 2.0;
                center[0] += mass * x;
                center[1] +=
                    mass * (f64::from(top + line as u32 * step) + f64::from(ink_height) / 2.0);
                position_score +=
                    0.1 * mass * ((x - placement.center[0]) / f64::from(size)).powi(2);
            }
            let corrected_top = clamp_top(f64::from(top) + placement.center[1] - center[1]);
            if !prose && positions.len() < refinement_limit && !positions.contains(&corrected_top) {
                positions.push(corrected_top);
            }
            if prose {
                position_score += 0.5 * (f64::from(top - minimum_top) / f64::from(size)).powi(2);
            } else {
                position_score += 0.5
                    * center
                        .into_iter()
                        .zip(placement.center)
                        .map(|(actual, desired)| ((actual - desired) / f64::from(size)).powi(2))
                        .sum::<f64>();
            }
            let aspect = f64::from(*widths.iter().max().unwrap()) / f64::from(height);
            // A paragraph does not need to resemble the balloon's outline.
            // Prefer fewer balanced lines; only discourage an excessively long,
            // shallow strip. Wider bodies relax this upper limit, never impose
            // a target ratio or reward making a round paragraph taller.
            let max_aspect = (placement.aspect * 2.0).max(6.0);
            let wrapping_score =
                0.12 * (count - 1) as f64 + 0.5 * (aspect / max_aspect).ln().max(0.0).powi(2);
            let score = line_score + position_score + wrapping_score;
            if best.as_ref().is_some_and(|candidate| {
                candidate.hint_splits < hint_breaks
                    || (candidate.hint_splits == hint_breaks && candidate.score() <= score)
            }) {
                continue;
            }
            let mut glyphs = Vec::new();
            let mut lines = Vec::new();
            for (line, (start, end)) in ranges.into_iter().enumerate() {
                let (min_x, _) = ink_bounds(&metrics[start..end]);
                let origin = i64::from(origins[line]) - i64::from(min_x);
                let baseline = i64::from(top + line as u32 * step) + i64::from(ink_top);
                let mut advance = 0.0_f32;
                let mut bounds: Option<Rect> = None;
                for index in start..end {
                    let m = metrics[index];
                    if m.width > 0 && m.height > 0 {
                        let rect = Rect {
                            x: (origin + advance.round() as i64 + i64::from(m.xmin)) as u32,
                            y: (baseline - i64::from(m.ymin) - m.height as i64) as u32,
                            width: m.width as u32,
                            height: m.height as u32,
                        };
                        bounds = Some(bounds.map_or(rect, |b| b.union(rect)));
                        glyphs.push(PositionedGlyph {
                            character: chars[index],
                            bounds: rect,
                        });
                    }
                    advance += m.advance_width;
                }
                lines.push(Line {
                    text: chars[start..end].iter().collect(),
                    bounds: bounds.unwrap_or_default(),
                });
            }
            best = Some(LayoutCandidate {
                hint_splits: hint_breaks,
                line_score,
                position_score,
                wrapping_score,
                layout: Layout {
                    font_size: size,
                    lines,
                    glyphs,
                },
            });
        }
        if let Some(best) = best {
            candidates.push(best);
        }
    }
    Some(candidates)
}

fn ink_bounds(metrics: &[Metrics]) -> (i32, i32) {
    let mut left = i32::MAX;
    let mut right = i32::MIN;
    let mut advance = 0.0_f32;
    for m in metrics {
        if m.width > 0 && m.height > 0 {
            let x = advance.round() as i32 + m.xmin;
            left = left.min(x);
            right = right.max(x + m.width as i32);
        }
        advance += m.advance_width;
    }
    if left == i32::MAX {
        (0, 0)
    } else {
        (left, right)
    }
}
