//! Comic geometry, erasure, translation, and typesetting.
//!
//! A [`Page`] holds the OCR regions of one comic page; each [`Region`] pairs a
//! source [`TextBlock`] with the [`Bubble`] geometry used to erase and re-letter it.
//! All coordinates are pixels in the original page image with the origin at the
//! top-left corner, x growing right and y growing down; right and bottom edges are exclusive.

#![warn(missing_docs)]

pub mod analysis;
mod background;
pub mod comic;
mod coordinates;
mod erasure;
pub mod geometry;
mod inpaint;
pub mod layout;
mod lettering;
pub mod mask;
mod model;
pub mod panels;
mod paper_candidates;
mod spans;
pub mod translation;

pub use model::{
    BackgroundModel, BackgroundRepair, Bubble, Page, Rect, Region, Span, TextBlock, Word,
};
