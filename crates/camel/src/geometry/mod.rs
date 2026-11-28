//! OCR-seeded balloon interiors and glyph masks.
//!
//! Given recognized [`TextBlock`]s, this module locates the paper area around
//! each block (the typesetting interior), the source glyph pixels to erase, and the
//! paper color behind them. Geometry is expressed as scanline [`crate::Span`]s and closed
//! pixel-edge contours in original-image pixels with a top-left origin.

mod balloon_location;

use image::RgbImage;

pub use crate::erasure::{
    EraseError, EraseLayer, PreparedErase, erase, prepare_erase, prepare_erasures,
};
pub use crate::lettering::clipped_chromatic_line;
pub use crate::model::Candidate;
pub use crate::paper_candidates::{candidate_ink_height, candidates, candidates_with_colored_text};
pub use crate::spans::contours;

use crate::{Page, Rect, TextBlock, paper_candidates::paper_candidates};
use balloon_location::locate_page;

/// Locate balloon interiors and the ink belonging to recognized words.
#[must_use]
pub fn analyze(image: &RgbImage, blocks: Vec<TextBlock>) -> Page {
    let panels = crate::panels::detect(image);
    let mut page = locate_page(image, blocks, &panels, &[]);
    if page
        .regions
        .iter()
        .any(|r| r.bubble.background.into_iter().any(|c| c < 225))
    {
        crate::background::prepare(image, &mut page, &paper_candidates(image, true, &[]));
    }
    page
}

/// Reuse image-only detections from this same, unchanged source image.
///
/// Text-dependent balloon geometry is recomputed for the supplied blocks;
/// detected bubble bounds in `hints` set the search area for individual blocks.
#[must_use]
pub fn analyze_with_candidates_and_hints(
    image: &RgbImage,
    blocks: Vec<TextBlock>,
    panels: &[Rect],
    candidates: &[Candidate],
    hints: &[(u32, Rect)],
    local_caption_ids: &[u32],
) -> Page {
    let mut page = locate_page(image, blocks, panels, hints);
    crate::background::prepare_with_local(image, &mut page, candidates, local_caption_ids);
    page
}
