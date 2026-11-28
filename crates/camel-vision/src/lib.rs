//! In-process comic detection and line recognition.
//!
//! [`Detector`] finds speech bubbles and text regions, [`Recognizer`] reads single
//! horizontal text lines, and [`Engine`] combines both into page-level OCR.
//! All coordinates are pixels in the original page image with the origin at the
//! top-left corner, x growing right and y growing down.

#![warn(missing_docs)]

mod bubble_ink;
mod ellipsis;
mod glyph;
mod pipeline;
mod reconcile;
mod resize;
mod segment;

pub use pipeline::Engine;

use std::{path::Path, sync::Arc};

use image::RgbImage;
use rten::{Model, RunOptions, ThreadPool, Value};

/// Failure to load or run a vision model.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The model file could not be loaded or inference failed.
    #[error("vision model: {0}")]
    Model(String),
    /// The model produced tensors with an unexpected count, shape, or content.
    #[error("unexpected model output: {0}")]
    Output(String),
    /// The input image has zero width or height.
    #[error("image must not be empty")]
    EmptyImage,
}

fn model_error(error: impl std::fmt::Display) -> Error {
    Error::Model(error.to_string())
}

fn options(pool: &Arc<ThreadPool>) -> RunOptions {
    let mut options = RunOptions::default();
    options.thread_pool = Some(Arc::clone(pool));
    options
}

/// An inference thread pool `threads` wide, at least one.
fn pool(threads: usize) -> Arc<ThreadPool> {
    Arc::new(ThreadPool::with_num_threads(threads.max(1)))
}

/// A detected object in original-image coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detection {
    /// Detector class of the object.
    pub kind: DetectionKind,
    /// Bounding box as `[x0, y0, x1, y1]` in page pixels, with `x1 > x0` and `y1 > y0`.
    pub bounds: [f32; 4],
    /// Detector score in `0.0..=1.0`.
    pub confidence: f32,
}

/// The detector's comic-specific classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectionKind {
    /// A speech bubble outline.
    Bubble,
    /// Text inside a speech bubble.
    BubbleText,
    /// Text outside bubbles, such as captions and sound effects.
    FreeText,
}

/// RT-DETR comic object detector; clones share the loaded model and thread pool.
#[derive(Clone, Debug)]
pub struct Detector {
    model: Arc<Model>,
    pool: Arc<ThreadPool>,
}

impl Detector {
    /// Loads a detector model from an ONNX or `.rten` file, running inference
    /// on its own `threads`-wide pool.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Model`] when the file cannot be loaded and [`Error::Output`]
    /// when the model does not have two inputs and three outputs.
    pub fn load(path: &Path, threads: usize) -> Result<Self, Error> {
        Self::new(Model::load_file(path).map_err(model_error)?, pool(threads))
    }

    /// Loads a detector model from ONNX or `.rten` bytes already in memory.
    ///
    /// # Errors
    ///
    /// Same as [`Detector::load`].
    pub fn from_bytes(bytes: Vec<u8>, threads: usize) -> Result<Self, Error> {
        Self::new(Model::load(bytes).map_err(model_error)?, pool(threads))
    }

    fn new(model: Model, pool: Arc<ThreadPool>) -> Result<Self, Error> {
        if model.input_ids().len() != 2 || model.output_ids().len() != 3 {
            return Err(Error::Output(
                "detector needs two inputs and three outputs".into(),
            ));
        }
        Ok(Self {
            model: Arc::new(model),
            pool,
        })
    }

    /// Detects bubbles and text in a decoded RGB page, keeping results scoring at least `threshold`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyImage`] for an empty image, [`Error::Model`] when inference
    /// fails, and [`Error::Output`] when the output tensors are malformed.
    pub fn detect(&self, image: &RgbImage, threshold: f32) -> Result<Vec<Detection>, Error> {
        if image.width() == 0 || image.height() == 0 {
            return Err(Error::EmptyImage);
        }
        let resized = resize::resize(image, 640, 640);
        let area = 640 * 640;
        let mut data = vec![0.0; 3 * area];
        for (index, pixel) in resized.pixels().enumerate() {
            for channel in 0..3 {
                data[channel * area + index] = f32::from(pixel[channel]) / 255.0;
            }
        }
        let input = Value::from_shape([1, 3, 640, 640], data).map_err(model_error)?;
        let size = Value::from_shape([1, 2], vec![image.width() as i32, image.height() as i32])
            .map_err(model_error)?;
        let outputs = self
            .model
            .run(
                vec![
                    (self.model.input_ids()[0], input.into()),
                    (self.model.input_ids()[1], size.into()),
                ],
                self.model.output_ids(),
                Some(options(&self.pool)),
            )
            .map_err(model_error)?;
        let [labels, boxes, scores]: [Value; 3] =
            outputs.try_into().map_err(|outputs: Vec<Value>| {
                Error::Output(format!(
                    "detector returned {} tensors, expected 3",
                    outputs.len()
                ))
            })?;
        let (labels_shape, labels) = labels.into_shape_vec::<i32, 2>().map_err(model_error)?;
        let (boxes_shape, boxes) = boxes.into_shape_vec::<f32, 3>().map_err(model_error)?;
        let (scores_shape, scores) = scores.into_shape_vec::<f32, 2>().map_err(model_error)?;
        if labels_shape != scores_shape
            || labels_shape[0] != 1
            || boxes_shape != [1, labels.len(), 4]
        {
            return Err(Error::Output("detector tensor shapes disagree".into()));
        }
        let mut detections = Vec::new();
        let (boxes, _) = boxes.as_chunks::<4>();
        for ((&class, &confidence), &bounds) in labels.iter().zip(&scores).zip(boxes) {
            let kind = match class {
                0 => DetectionKind::Bubble,
                1 => DetectionKind::BubbleText,
                2 => DetectionKind::FreeText,
                _ => return Err(Error::Output(format!("unknown detector class {class}"))),
            };
            if confidence.is_finite()
                && confidence >= threshold
                && bounds.iter().all(|v| v.is_finite())
                && bounds[2] > bounds[0]
                && bounds[3] > bounds[1]
            {
                detections.push(Detection {
                    kind,
                    bounds,
                    confidence,
                });
            }
        }
        Ok(detections)
    }
}

/// A line of recognized text and its mean character score.
#[derive(Clone, Debug, PartialEq)]
pub struct Recognition {
    /// Decoded text.
    pub text: String,
    /// Mean CTC score of the decoded characters, or `0.0` when no character was decoded.
    pub confidence: f32,
}

/// One recognized word with an approximate horizontal interval in its input crop.
#[derive(Clone, Debug)]
pub struct RecognizedWord {
    /// Decoded word text without surrounding spaces.
    pub text: String,
    /// Mean CTC score of the word's characters.
    pub confidence: f32,
    /// Left edge of the word in crop pixels.
    pub start: u32,
    /// Right edge of the word in crop pixels, clamped to the crop width.
    pub end: u32,
}

/// PP-OCR line recognizer with a model-provided character dictionary.
#[derive(Clone, Debug)]
pub struct Recognizer {
    model: Arc<Model>,
    pool: Arc<ThreadPool>,
    characters: Arc<[String]>,
}

impl Recognizer {
    /// Loads a PP-OCR recognizer whose character dictionary is stored in model
    /// metadata, running inference on its own `threads`-wide pool.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Model`] when the file cannot be loaded and [`Error::Output`]
    /// when the model shape is wrong or the `character` metadata is missing.
    pub fn load(path: &Path, threads: usize) -> Result<Self, Error> {
        Self::new(Model::load_file(path).map_err(model_error)?, pool(threads))
    }

    /// Loads a recognizer from ONNX or `.rten` bytes already in memory.
    ///
    /// # Errors
    ///
    /// Same as [`Recognizer::load`].
    pub fn from_bytes(bytes: Vec<u8>, threads: usize) -> Result<Self, Error> {
        Self::new(Model::load(bytes).map_err(model_error)?, pool(threads))
    }

    fn new(model: Model, pool: Arc<ThreadPool>) -> Result<Self, Error> {
        if model.input_ids().len() != 1 || model.output_ids().len() != 1 {
            return Err(Error::Output(
                "recognizer needs one input and one output".into(),
            ));
        }
        let dictionary = model
            .metadata()
            .get("character")
            .ok_or_else(|| Error::Output("missing character dictionary".into()))?;
        let mut characters = vec![String::new()];
        characters.extend(dictionary.lines().map(str::to_owned));
        characters.push(" ".into());
        Ok(Self {
            model: Arc::new(model),
            pool,
            characters: characters.into(),
        })
    }

    /// Recognizes one horizontal text line; segmentation is performed by the caller.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyImage`] for an empty image and [`Error::Model`] or
    /// [`Error::Output`] when inference fails or yields malformed tensors.
    pub fn recognize(&self, image: &RgbImage) -> Result<Recognition, Error> {
        let (_, data) = self.infer(image)?;
        Ok(decode(&data, &self.characters))
    }

    /// Recognizes one text line as space-separated words with approximate horizontal extents.
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Recognizer::recognize`].
    pub fn recognize_words(&self, image: &RgbImage) -> Result<Vec<RecognizedWord>, Error> {
        let (width, data) = self.infer(image)?;
        let steps = data.len() / self.characters.len();
        let scale = width as f64 / steps as f64 * f64::from(image.height()) / 48.0;
        Ok(decode_words(&data, &self.characters, scale, image.width()))
    }

    fn infer(&self, image: &RgbImage) -> Result<(usize, Vec<f32>), Error> {
        if image.width() == 0 || image.height() == 0 {
            return Err(Error::EmptyImage);
        }
        let (width, data) = preprocess(image);
        let input = Value::from_shape([1, 3, 48, width], data).map_err(model_error)?;
        let output = self
            .model
            .run_one(input.into(), Some(options(&self.pool)))
            .map_err(model_error)?;
        let (shape, data) = output.into_shape_vec::<f32, 3>().map_err(model_error)?;
        if shape[0] != 1 || shape[2] != self.characters.len() {
            return Err(Error::Output(
                "recognizer tensor shape disagrees with dictionary".into(),
            ));
        }
        Ok((width, data))
    }
}

fn decode_words(
    data: &[f32],
    characters: &[String],
    scale: f64,
    width: u32,
) -> Vec<RecognizedWord> {
    let mut words = Vec::new();
    let mut previous = usize::MAX;
    let mut text = String::new();
    let mut total = 0.0;
    let mut count = 0;
    let mut start = 0;
    for (step, row) in data.chunks_exact(characters.len()).enumerate() {
        let (index, score) =
            row.iter()
                .copied()
                .enumerate()
                .fold((0, f32::NEG_INFINITY), |best, next| {
                    if next.1 > best.1 { next } else { best }
                });
        if index != 0 && index != previous {
            if characters[index].trim().is_empty() {
                let end = (((step as f64 + 0.5) * scale).round() as u32).min(width);
                if count > 0 {
                    words.push(RecognizedWord {
                        text: std::mem::take(&mut text),
                        confidence: total / count as f32,
                        start,
                        end,
                    });
                    total = 0.0;
                    count = 0;
                }
                start = end;
            } else {
                text.push_str(&characters[index]);
                total += score;
                count += 1;
            }
        }
        previous = index;
    }
    if count > 0 {
        words.push(RecognizedWord {
            text,
            confidence: total / count as f32,
            start,
            end: width,
        });
    }
    words
}

fn preprocess(image: &RgbImage) -> (usize, Vec<f32>) {
    let height = 48_usize;
    let src_w = image.width();
    let src_h = image.height();
    let ratio = f64::from(src_w) / f64::from(src_h);
    let resized_width = (height as f64 * ratio).ceil() as usize;
    let width = resized_width.div_ceil(32) * 32 + 32;
    let plane_len = height * width;
    let mut data = vec![0.0; 3 * plane_len];
    let x_table: Vec<(usize, usize, f64, f64)> = (0..resized_width)
        .map(|x| {
            let sx = ((x as f64 + 0.5) * f64::from(src_w) / resized_width as f64 - 0.5).max(0.0);
            let x0 = (sx.floor() as u32).min(src_w - 1);
            let x1 = (x0 + 1).min(src_w - 1);
            let fx = sx - f64::from(x0);
            (x0 as usize * 3, x1 as usize * 3, 1.0 - fx, fx)
        })
        .collect();
    let raw = image.as_raw();
    let row_stride = src_w as usize * 3;
    let (plane0, rest) = data.split_at_mut(plane_len);
    let (plane1, plane2) = rest.split_at_mut(plane_len);
    for y in 0..height {
        let sy = ((y as f64 + 0.5) * f64::from(src_h) / height as f64 - 0.5).max(0.0);
        let y0 = (sy.floor() as u32).min(src_h - 1);
        let y1 = (y0 + 1).min(src_h - 1);
        let fy = sy - f64::from(y0);
        let wy0 = 1.0 - fy;
        let row0 = &raw[y0 as usize * row_stride..(y0 as usize + 1) * row_stride];
        let row1 = &raw[y1 as usize * row_stride..(y1 as usize + 1) * row_stride];
        let dst_off = y * width;
        for (x, &(x0, x1, wx0, fx)) in x_table.iter().enumerate() {
            let p00 = &row0[x0..x0 + 3];
            let p10 = &row0[x1..x1 + 3];
            let p01 = &row1[x0..x0 + 3];
            let p11 = &row1[x1..x1 + 3];
            let out_idx = dst_off + x;
            let b = (f64::from(p00[2]) * wx0 + f64::from(p10[2]) * fx) * wy0
                + (f64::from(p01[2]) * wx0 + f64::from(p11[2]) * fx) * fy;
            let g = (f64::from(p00[1]) * wx0 + f64::from(p10[1]) * fx) * wy0
                + (f64::from(p01[1]) * wx0 + f64::from(p11[1]) * fx) * fy;
            let r = (f64::from(p00[0]) * wx0 + f64::from(p10[0]) * fx) * wy0
                + (f64::from(p01[0]) * wx0 + f64::from(p11[0]) * fx) * fy;
            plane0[out_idx] = b.round() as f32 / 127.5 - 1.0;
            plane1[out_idx] = g.round() as f32 / 127.5 - 1.0;
            plane2[out_idx] = r.round() as f32 / 127.5 - 1.0;
        }
    }
    (width, data)
}

fn decode(data: &[f32], characters: &[String]) -> Recognition {
    let mut previous = usize::MAX;
    let mut text = String::new();
    let mut total = 0.0;
    let mut count = 0;
    for row in data.chunks_exact(characters.len()) {
        let (index, score) =
            row.iter()
                .copied()
                .enumerate()
                .fold((0, f32::NEG_INFINITY), |best, next| {
                    if next.1 > best.1 { next } else { best }
                });
        if index != 0 && index != previous {
            text.push_str(&characters[index]);
            total += score;
            count += 1;
        }
        previous = index;
    }
    Recognition {
        text,
        confidence: if count == 0 {
            0.0
        } else {
            total / count as f32
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ctc_keeps_repeated_characters_separated_by_a_blank() {
        let chars = ["", "A", " ", "B"].map(str::to_owned);
        let mut rows = Vec::new();
        for token in [0, 1, 1, 0, 1, 2, 2, 3] {
            let mut row = [0.0; 4];
            row[token] = 1.0;
            rows.extend(row);
        }
        rows.extend([0.5, 0.5, 0.0, 0.0]);
        assert_eq!(
            decode(&rows, &chars),
            Recognition {
                text: "AA B".into(),
                confidence: 1.0
            }
        );
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "one-hot CTC rows yield exact confidences")]
    fn ctc_word_intervals_follow_spaces_without_merging_repeated_letters() {
        let characters = ["", "A", " ", "B"].map(str::to_owned);
        let data: Vec<_> = [1, 1, 0, 1, 2, 2, 3, 0]
            .into_iter()
            .flat_map(|token| {
                let mut row = [0.0; 4];
                row[token] = 1.0;
                row
            })
            .collect();
        let words = decode_words(&data, &characters, 10.0, 80);
        assert_eq!(
            words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
            ["AA", "B"]
        );
        assert_eq!(
            (words[0].start, words[0].end, words[1].start, words[1].end),
            (0, 45, 45, 80)
        );
        assert!(words.iter().all(|w| w.confidence == 1.0));
    }
    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "saturated pixels normalize to exact values"
    )]
    fn line_preprocessing_respects_aspect_ratio_and_bgr() {
        let red = RgbImage::from_pixel(600, 43, image::Rgb([255, 0, 0]));
        let (width, data) = preprocess(&red);
        assert_eq!(width, 704);
        assert_eq!(data[0], -1.0);
        assert_eq!(data[2 * 48 * width], 1.0);
        let (width, data) = preprocess(&RgbImage::from_pixel(2, 1, image::Rgb([255, 0, 0])));
        assert_eq!(width, 128);
        assert_eq!(data[96], 0.0);
    }
}
