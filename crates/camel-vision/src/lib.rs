//! In-process comic detection and line recognition.
//!
//! [`Detector`] finds speech bubbles and text regions, [`Recognizer`] reads single
//! horizontal text lines, and [`Engine`] combines both into page-level OCR.
//! All coordinates are pixels in the original page image with the origin at the
//! top-left corner, x growing right and y growing down.

#![warn(missing_docs)]

mod engine;
mod inference;

pub use engine::Engine;
pub use inference::{
    Detection, DetectionKind, Detector, Error, Recognition, RecognizedWord, Recognizer,
};
