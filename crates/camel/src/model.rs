//! Source-image coordinates and persisted page records.

use serde::{Deserialize, Serialize};

/// Pixel rectangle with exclusive right and bottom edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Horizontal extent in pixels.
    pub width: u32,
    /// Vertical extent in pixels.
    pub height: u32,
}

impl Rect {
    /// Returns the exclusive right edge, saturating at `u32::MAX`.
    #[must_use]
    pub fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }
    /// Returns the exclusive bottom edge, saturating at `u32::MAX`.
    #[must_use]
    pub fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }
    /// Returns the smallest rectangle containing both `self` and `other`.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }
}

/// One OCR word with its source bounds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    /// Recognized text.
    pub text: String,
    /// Word bounds in page pixels.
    pub bounds: Rect,
    /// Recognition confidence in percent (`0.0..=100.0`).
    pub confidence: f32,
    /// Identifier of the source text line the word belongs to.
    pub line: u32,
}

/// One OCR text block: a group of words read as a unit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextBlock {
    /// Block identifier, unique within its page.
    pub id: u32,
    /// Block bounds in page pixels.
    pub bounds: Rect,
    /// Recognized words in reading order.
    pub words: Vec<Word>,
    /// Full source text of the block.
    pub text: String,
}

/// One horizontal run of pixels; `end` is exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Row of the run.
    pub y: u32,
    /// First pixel column of the run.
    pub start: u32,
    /// Column one past the last pixel of the run.
    pub end: u32,
}

impl Serialize for Span {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        [self.y, self.start, self.end].serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let [y, start, end] = <[u32; 3]>::deserialize(deserializer)?;
        Ok(Self { y, start, end })
    }
}

/// A linear RGB paper model in original-image coordinates.
///
/// Each channel stores `[constant, x_slope, y_slope]`. Coordinates are normalized
/// against `domain`: `u = 2*(x-domain.x)/domain.width-1`, likewise for `v`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackgroundModel {
    /// Rectangle the model was fitted on and is valid within.
    pub domain: Rect,
    /// Per-channel `[constant, x_slope, y_slope]` coefficients for R, G, and B.
    pub coefficients: [[f64; 3]; 3],
}

impl BackgroundModel {
    /// Evaluates the model color at a pixel, or `None` outside `domain` or for non-finite data.
    #[must_use]
    pub fn color_at(&self, x: u32, y: u32) -> Option<[u8; 3]> {
        let bounds = self.domain;
        if bounds.width == 0
            || bounds.height == 0
            || x < bounds.x
            || y < bounds.y
            || x >= bounds.right()
            || y >= bounds.bottom()
            || !self.coefficients.iter().flatten().all(|c| c.is_finite())
        {
            return None;
        }
        let u = 2.0 * f64::from(x - bounds.x) / f64::from(bounds.width) - 1.0;
        let v = 2.0 * f64::from(y - bounds.y) / f64::from(bounds.height) - 1.0;
        let mut color = [0; 3];
        for (output, c) in color.iter_mut().zip(self.coefficients) {
            let value = c[0] + c[1] * u + c[2] * v;
            if !value.is_finite() {
                return None;
            }
            *output = value.round().clamp(0.0, 255.0) as u8;
        }
        Some(color)
    }
}

mod glyph_mask {
    use std::io::{BufReader, Read, Write};

    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _, ser::Error as _};

    use super::Span;

    const MAX_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;
    const MAX_SPANS: usize = 2_000_000;
    const SIZE_LIMIT: &str = "glyph mask exceeds maximum decompressed size";
    const SPAN_LIMIT: &str = "glyph mask exceeds maximum span count";

    pub(super) fn serialize<S: Serializer>(
        spans: &[Span],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        if spans.len() > MAX_SPANS {
            return Err(S::Error::custom(SPAN_LIMIT));
        }
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        let mut previous = [0_i64; 3];
        let mut remaining = MAX_DECOMPRESSED_BYTES;
        for span in spans {
            // Each delta fits in 33 zigzag bits, or at most five varint bytes.
            let mut span_bytes = [0_u8; 3 * 5];
            let mut len = 0;
            for (i, value) in [span.y, span.start, span.end].into_iter().enumerate() {
                let delta = i64::from(value) - previous[i];
                previous[i] = i64::from(value);
                let mut value = ((delta << 1) ^ (delta >> 63)) as u64;
                while value >= 128 {
                    span_bytes[len] = (value as u8 & 127) | 128;
                    len += 1;
                    value >>= 7;
                }
                span_bytes[len] = value as u8;
                len += 1;
            }
            remaining = remaining
                .checked_sub(len)
                .ok_or_else(|| S::Error::custom(SIZE_LIMIT))?;
            encoder
                .write_all(&span_bytes[..len])
                .map_err(S::Error::custom)?;
        }
        let bytes = encoder.finish().map_err(S::Error::custom)?;
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Span>, D::Error> {
        let text = String::deserialize(deserializer)?;
        let bytes = STANDARD.decode(text).map_err(D::Error::custom)?;
        let decoder = BufReader::new(
            ZlibDecoder::new(bytes.as_slice()).take(MAX_DECOMPRESSED_BYTES as u64 + 1),
        );
        let mut previous = [0_i64; 3];
        let mut coordinates = [0_u32; 3];
        let mut spans = Vec::new();
        let mut index = 0;
        let mut bytes_read = 0;
        let mut input = decoder.bytes();
        while let Some(first) = input.next() {
            let first = first.map_err(D::Error::custom)?;
            bytes_read += 1;
            if bytes_read > MAX_DECOMPRESSED_BYTES {
                return Err(D::Error::custom(SIZE_LIMIT));
            }
            let mut value = u64::from(first & 127);
            let mut byte = first;
            let mut shift = 7;
            while byte & 128 != 0 {
                byte = input
                    .next()
                    .ok_or_else(|| D::Error::custom("truncated glyph mask"))?
                    .map_err(D::Error::custom)?;
                bytes_read += 1;
                if bytes_read > MAX_DECOMPRESSED_BYTES {
                    return Err(D::Error::custom(SIZE_LIMIT));
                }
                if shift >= 63 {
                    return Err(D::Error::custom("invalid glyph mask integer"));
                }
                value |= u64::from(byte & 127) << shift;
                shift += 7;
            }
            let delta = ((value >> 1) as i64) ^ -((value & 1) as i64);
            previous[index] = previous[index]
                .checked_add(delta)
                .ok_or_else(|| D::Error::custom("invalid glyph mask coordinate"))?;
            coordinates[index] = u32::try_from(previous[index]).map_err(D::Error::custom)?;
            index += 1;
            if index == 3 {
                if spans.len() >= MAX_SPANS {
                    return Err(D::Error::custom(SPAN_LIMIT));
                }
                spans.push(Span {
                    y: coordinates[0],
                    start: coordinates[1],
                    end: coordinates[2],
                });
                index = 0;
            }
        }
        if index != 0 {
            return Err(D::Error::custom("incomplete glyph mask"));
        }
        Ok(spans)
    }
}

/// Method used to reconstruct source paper at the persisted erase pixels.
///
/// All algorithm parameters are fixed by the method version; erasure never reruns OCR.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method")]
pub enum BackgroundRepair {
    /// Global harmonic fill over `domain`.
    #[serde(rename = "harmonic_v1")]
    HarmonicV1 {
        /// Rectangle whose known paper pixels constrain the fill.
        domain: Rect,
        /// Fingerprint of unchanged known paper and the exact erase mask.
        boundary_fingerprint: String,
    },
    /// Harmonic fill over `domain`, with locally bounded paper evidence.
    #[serde(rename = "harmonic_local_v1")]
    HarmonicLocalV1 {
        /// Rectangle whose known paper pixels constrain the fill.
        domain: Rect,
        /// Fingerprint of unchanged known paper and the exact erase mask.
        boundary_fingerprint: String,
    },
}

/// Erasure and typesetting geometry of one text region.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bubble {
    /// Bounds of the bubble or text area in page pixels.
    pub bounds: Rect,
    /// Pixels available for typesetting the translation.
    pub interior: Vec<Span>,
    /// Detected source glyph pixels and their bounded raster fringe. Colored
    /// paper reconstruction may refine this mask against its local background.
    /// The persisted mask is limited to 2,000,000 spans and 16 MiB of encoded
    /// coordinates before compression.
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "glyph_mask")]
    pub glyphs: Vec<Span>,
    /// Pixels replaced when producing a clean balloon.
    pub erase: Vec<Span>,
    /// Flat paper color used to fill erased pixels.
    pub background: [u8; 3],
    /// Optional linear paper gradient that overrides the flat color where defined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_model: Option<BackgroundModel>,
    /// Optional reconstruction method for textured or non-uniform paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_repair: Option<BackgroundRepair>,
    /// An unsafe background leaves both erasure and typesetting disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_issue: Option<String>,
}

/// One translatable text region of a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// Source OCR text.
    pub block: TextBlock,
    /// Erasure and typesetting geometry.
    pub bubble: Bubble,
    /// Translated text, or `None` when the region is untranslated.
    pub translation: Option<String>,
    /// Optional exact font size in original image pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u32>,
}

/// OCR and geometry for one comic page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// Page width in pixels.
    pub width: u32,
    /// Page height in pixels.
    pub height: u32,
    /// Text regions in reading order.
    pub regions: Vec<Region>,
}

/// An enclosed paper component, including the glyph holes inside its boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Bounding box of the component in page pixels.
    pub bounds: Rect,
    /// Paper pixels of the component, with enclosed glyph holes filled.
    pub interior: Vec<Span>,
    /// Colored rectangular paper needs stronger text evidence than white balloons.
    pub colored: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spans_use_compact_arrays() {
        let span = Span {
            y: 12,
            start: 34,
            end: 56,
        };
        assert_eq!(serde_json::to_string(&span).unwrap(), "[12,34,56]");
        assert_eq!(serde_json::from_str::<Span>("[12,34,56]").unwrap(), span);
    }
    #[test]
    fn glyph_mask_round_trips_source_coordinates() {
        let glyphs = vec![
            Span {
                y: 10,
                start: 30,
                end: 45,
            },
            Span {
                y: 10,
                start: 50,
                end: 63,
            },
            Span {
                y: 11,
                start: 29,
                end: 46,
            },
        ];
        let bubble = Bubble {
            bounds: Rect::default(),
            interior: vec![],
            glyphs: glyphs.clone(),
            erase: vec![],
            background: [255; 3],
            background_model: None,
            background_repair: None,
            background_issue: None,
        };
        let data = serde_json::to_vec(&bubble).unwrap();
        let restored: Bubble = serde_json::from_slice(&data).unwrap();
        assert_eq!(restored.glyphs, glyphs);
    }
    #[test]
    fn glyph_mask_rejects_oversized_decompression_bomb() {
        use base64::Engine as _;
        use flate2::{Compression, write::ZlibEncoder};
        use std::io::Write as _;

        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
        // > 2_000_000 spans (each 3 zero bytes = 1 span -> 6_000_003 bytes compresses to a few KB).
        let chunk = vec![0u8; 64 * 1024];
        for _ in 0..95 {
            encoder.write_all(&chunk).unwrap();
        }
        let compressed = encoder.finish().unwrap();
        let payload = base64::engine::general_purpose::STANDARD.encode(compressed);
        let json = format!(
            r#"{{"bounds":{{"x":0,"y":0,"width":10,"height":10}},"interior":[],"glyphs":"{payload}","erase":[],"background":[255,255,255]}}"#
        );
        let err = serde_json::from_str::<Bubble>(&json).unwrap_err();
        assert!(
            err.to_string().contains("maximum"),
            "unexpected error: {err}"
        );
    }
    #[test]
    fn old_bubble_metadata_defaults_to_constant_paper() {
        let bubble:Bubble=serde_json::from_str(r#"{"bounds":{"x":0,"y":0,"width":10,"height":10},"interior":[],"erase":[],"background":[255,255,255]}"#).unwrap();
        assert!(bubble.background_model.is_none());
        assert!(bubble.background_repair.is_none());
        assert!(bubble.background_issue.is_none());
    }
    #[test]
    fn background_model_rejects_nonfinite_and_outside_source_coordinates() {
        let mut model = BackgroundModel {
            domain: Rect {
                x: 30,
                y: 40,
                width: 100,
                height: 50,
            },
            coefficients: [[128.0, 20.0, 30.0]; 3],
        };
        assert_eq!(model.color_at(30, 40), Some([78; 3]));
        assert_eq!(model.color_at(130, 50), None);
        assert_eq!(model.color_at(50, 90), None);
        model.coefficients[0][0] = f64::NAN;
        assert_eq!(model.color_at(50, 50), None);
    }
}
