//! Original lettering colors and source paper estimates from OCR evidence.

use image::RgbImage;

use crate::{
    Bubble, Rect, TextBlock,
    coordinates::{clip, color_distance, contains, expand, neighbors},
};

pub(super) fn estimate_paper_color(image: &RgbImage, block: &TextBlock) -> ([u8; 3], u8) {
    let areas: Vec<_> = block
        .words
        .iter()
        .flat_map(|word| {
            let r = clip(word.bounds, image.width(), image.height());
            let outer = expand(r, 2, 2, image.width(), image.height());
            // Background surrounds the measured glyphs. Voting inside the word
            // can mistake bold lettering for paper, especially with white ink.
            [
                Rect {
                    height: r.y - outer.y,
                    ..outer
                },
                Rect {
                    y: r.bottom(),
                    height: outer.bottom() - r.bottom(),
                    ..outer
                },
                Rect {
                    x: outer.x,
                    width: r.x - outer.x,
                    ..r
                },
                Rect {
                    x: r.right(),
                    width: outer.right() - r.right(),
                    ..r
                },
            ]
        })
        .filter(|r| r.width > 0 && r.height > 0)
        .collect();
    // Vote over neighboring color bins: a gentle paper gradient must not split
    // into many smaller votes while dark lettering wins a single narrow bin.
    let mut bins = vec![0_u32; 4096];
    for r in &areas {
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let rgb = image.get_pixel(x, y).0;
                let key = (usize::from(rgb[0] >> 4) << 8)
                    | (usize::from(rgb[1] >> 4) << 4)
                    | usize::from(rgb[2] >> 4);
                bins[key] += 1;
            }
        }
    }
    let mut smoothed = bins.clone();
    for axis in [1, 16, 256] {
        let previous = smoothed.clone();
        for (index, count) in smoothed.iter_mut().enumerate() {
            let coordinate = (index / axis) % 16;
            *count = (coordinate.saturating_sub(2)..=(coordinate + 2).min(15))
                .map(|next| previous[index - coordinate * axis + next * axis])
                .sum();
        }
    }
    let (cluster, count) = smoothed
        .iter()
        .enumerate()
        .max_by_key(|(_, count)| *count)
        .expect("color bins are nonempty");
    if *count == 0 {
        return ([255; 3], 35);
    }
    let mut channels = [[0_u32; 256]; 3];
    let mut samples = 0;
    for r in &areas {
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let [r, g, b] = image.get_pixel(x, y).0.map(usize::from);
                if (r >> 4).abs_diff((cluster >> 8) & 15) <= 2
                    && (g >> 4).abs_diff((cluster >> 4) & 15) <= 2
                    && (b >> 4).abs_diff(cluster & 15) <= 2
                {
                    for (histogram, value) in channels.iter_mut().zip([r, g, b]) {
                        histogram[value] += 1;
                    }
                    samples += 1;
                }
            }
        }
    }
    let mut color = channels.map(|histogram| {
        let mut cumulative = 0;
        histogram
            .into_iter()
            .position(|count| {
                cumulative += count;
                cumulative > samples / 2
            })
            .unwrap_or(255) as u8
    });
    let dominant = bins
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            ((index >> 8) & 15).abs_diff((cluster >> 8) & 15) <= 2
                && ((index >> 4) & 15).abs_diff((cluster >> 4) & 15) <= 2
                && (index & 15).abs_diff(cluster & 15) <= 2
        })
        .max_by_key(|(_, count)| **count)
        .map(|(index, count)| (index, *count))
        .unwrap();
    if dominant.1 * 2 >= samples {
        // Flat paper still uses its actual modal pixel, preserving pure white
        // instead of lowering it to the median of JPEG's letter fringe.
        bins.fill(0);
        for r in &areas {
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    let [r, g, b] = image.get_pixel(x, y).0.map(usize::from);
                    if ((r >> 4) << 8) | ((g >> 4) << 4) | (b >> 4) == dominant.0 {
                        bins[((r & 15) << 8) | ((g & 15) << 4) | (b & 15)] += 1;
                    }
                }
            }
        }
        let fine = bins
            .iter()
            .enumerate()
            .max_by_key(|(_, count)| **count)
            .unwrap()
            .0;
        color = [
            (((dominant.0 >> 8) & 15) << 4 | ((fine >> 8) & 15)) as u8,
            (((dominant.0 >> 4) & 15) << 4 | ((fine >> 4) & 15)) as u8,
            ((dominant.0 & 15) << 4 | (fine & 15)) as u8,
        ];
    }
    if color.into_iter().all(|c| c >= 225) {
        return (color, 35);
    }
    let mut distances = [0_u32; 256];
    let mut total = 0;
    for r in &areas {
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                distances[usize::from(color_distance(image.get_pixel(x, y).0, color))] += 1;
                total += 1;
            }
        }
    }
    let mut cumulative = 0;
    let spread = distances
        .into_iter()
        .position(|count| {
            cumulative += count;
            cumulative * 10 >= total * 7
        })
        .unwrap_or(35) as u8;
    (color, spread.saturating_add(5).clamp(35, 65))
}

// Separate colored glyphs from a dark frame even when their pixels touch.
// Antialiasing lies approximately on the line between ink and paper colors.
struct ChromaticInk {
    paper: [u8; 3],
    direction: [f64; 3],
    norm: f64,
}

impl ChromaticInk {
    fn matches(&self, pixel: [u8; 3]) -> bool {
        let alpha = (0..3)
            .map(|c| (f64::from(self.paper[c]) - f64::from(pixel[c])) * self.direction[c])
            .sum::<f64>()
            / self.norm;
        (0.1..=1.35).contains(&alpha)
            && (0..3).all(|c| {
                (f64::from(self.paper[c]) - alpha * self.direction[c] - f64::from(pixel[c])).abs()
                    <= 18.0
            })
    }
}

fn chromatic_ink(
    image: &RgbImage,
    block: &TextBlock,
    roi: Rect,
    background: [u8; 3],
    core: &[bool],
) -> Option<ChromaticInk> {
    let width = roi.width as usize;
    let mut histogram = [[0_u32; 256]; 3];
    let (mut samples, mut chromatic) = (0_u32, 0_u32);
    for (i, &selected) in core.iter().enumerate() {
        let x = roi.x + (i % width) as u32;
        let y = roi.y + (i / width) as u32;
        if !selected || !block.words.iter().any(|word| contains(word.bounds, x, y)) {
            continue;
        }
        let color = image.get_pixel(x, y).0;
        if color_distance(color, background) < 64 {
            continue;
        }
        samples += 1;
        if color.iter().max().unwrap() - color.iter().min().unwrap() >= 24 {
            chromatic += 1;
            for (channel, level) in color.into_iter().enumerate() {
                histogram[channel][usize::from(level)] += 1;
            }
        }
    }
    if chromatic < 32 || chromatic * 2 < samples {
        return None;
    }
    let color = histogram.map(|levels| {
        let mut count = 0;
        levels
            .iter()
            .position(|n| {
                count += n;
                count * 2 >= chromatic
            })
            .unwrap_or(0) as u8
    });
    let direction = [0, 1, 2].map(|c| f64::from(background[c]) - f64::from(color[c]));
    let norm: f64 = direction.iter().map(|v| v * v).sum();
    (norm > 0.0).then_some(ChromaticInk {
        paper: background,
        direction,
        norm,
    })
}

pub(super) fn chromatic_glyph_color(
    image: &RgbImage,
    block: &TextBlock,
    bubble: &Bubble,
) -> Option<[u8; 3]> {
    let roi = bubble
        .glyphs
        .iter()
        .fold(bubble.bounds.union(block.bounds), |bounds, span| {
            bounds.union(Rect {
                x: span.start,
                y: span.y,
                width: span.end - span.start,
                height: 1,
            })
        });
    let roi = clip(roi, image.width(), image.height());
    if roi.width == 0 || roi.height == 0 {
        return None;
    }
    let width = roi.width as usize;
    let mut core = vec![false; width * roi.height as usize];
    for span in &bubble.glyphs {
        if span.y < roi.y || span.y >= roi.bottom() {
            continue;
        }
        let left = span.start.max(roi.x);
        let right = span.end.min(roi.right());
        if left < right {
            let row = (span.y - roi.y) as usize * width;
            core[row + (left - roi.x) as usize..row + (right - roi.x) as usize].fill(true);
        }
    }
    chromatic_ink(image, block, roi, bubble.background, &core).map(|ink| {
        std::array::from_fn(|c| (f64::from(ink.paper[c]) - ink.direction[c]).round() as u8)
    })
}

pub(super) fn recover_chromatic_ink(
    image: &RgbImage,
    block: &TextBlock,
    roi: Rect,
    background: [u8; 3],
    core: &[bool],
    mask: &mut [bool],
) {
    let Some(model) = chromatic_ink(image, block, roi, background, core) else {
        return;
    };
    let width = roi.width as usize;
    let height = roi.height as usize;
    let anchors: Vec<_> = block
        .words
        .iter()
        .map(|word| {
            expand(
                word.bounds,
                word.bounds.height / 2,
                4,
                image.width(),
                image.height(),
            )
        })
        .collect();
    let mut candidate = vec![false; core.len()];
    for anchor in anchors {
        for y in anchor.y.max(roi.y)..anchor.bottom().min(roi.bottom()) {
            for x in anchor.x.max(roi.x)..anchor.right().min(roi.right()) {
                let index = (y - roi.y) as usize * width + (x - roi.x) as usize;
                if candidate[index] {
                    continue;
                }
                candidate[index] = model.matches(image.get_pixel(x, y).0);
            }
        }
    }
    let mut queue = Vec::new();
    for start in 0..candidate.len() {
        if !candidate[start] {
            continue;
        }
        candidate[start] = false;
        queue.clear();
        queue.push(start);
        let (mut head, mut left, mut right, mut top, mut bottom) = (0, width, 0, height, 0);
        while head < queue.len() {
            let index = queue[head];
            head += 1;
            let (x, y) = (index % width, index / width);
            left = left.min(x);
            right = right.max(x + 1);
            top = top.min(y);
            bottom = bottom.max(y + 1);
            for next in neighbors(index, width, height).into_iter().flatten() {
                if candidate[next] {
                    candidate[next] = false;
                    queue.push(next);
                }
            }
        }
        let rect = Rect {
            x: roi.x + left as u32,
            y: roi.y + top as u32,
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        };
        let supported = block.words.iter().any(|word| {
            let r = word.bounds;
            let gap = rect.x.max(r.x).saturating_sub(rect.right().min(r.right()));
            rect.y < r.bottom()
                && r.y < rect.bottom()
                && gap <= r.height / 2
                && rect.height <= r.height * 3 / 2 + 4
                && rect.width <= r.width + r.height
        });
        if supported {
            for &index in &queue {
                mask[index] = true;
            }
        }
    }
}

/// Find a same-colored text row clipped by the bottom edge of its panel.
#[must_use]
pub fn clipped_chromatic_line(
    image: &RgbImage,
    block: &TextBlock,
    detection: Rect,
    panel: Rect,
) -> Option<Rect> {
    let first = block.words.first()?;
    if !block.words.iter().any(|word| word.line != first.line) {
        return None;
    }
    let mut heights: Vec<_> = block.words.iter().map(|word| word.bounds.height).collect();
    heights.sort_unstable();
    let typical = *heights.get(heights.len() / 2)?;
    let detection = clip(detection, image.width(), image.height());
    if typical == 0
        || detection.width == 0
        || detection.height == 0
        || detection.bottom() > panel.bottom()
        || panel.bottom() - detection.bottom() > typical / 2
    {
        return None;
    }
    let top = block
        .words
        .iter()
        .map(|word| word.bounds.bottom())
        .max()?
        .saturating_add(3);
    if top >= detection.bottom() {
        return None;
    }
    let (paper, _) = estimate_paper_color(image, block);
    let width = detection.width as usize;
    let mut core = vec![false; width * detection.height as usize];
    for word in &block.words {
        for y in word.bounds.y.max(detection.y)..word.bounds.bottom().min(detection.bottom()) {
            for x in word.bounds.x.max(detection.x)..word.bounds.right().min(detection.right()) {
                core[(y - detection.y) as usize * width + (x - detection.x) as usize] = true;
            }
        }
    }
    let model = chromatic_ink(image, block, detection, paper, &core)?;
    let mut current: Option<Rect> = None;
    let mut found = None;
    for y in top..detection.bottom() {
        let mut left = detection.right();
        let mut right = detection.x;
        let mut count = 0;
        for x in detection.x..detection.right() {
            if model.matches(image.get_pixel(x, y).0) {
                left = left.min(x);
                right = right.max(x + 1);
                count += 1;
            }
        }
        if count >= 3 {
            let row = Rect {
                x: left,
                y,
                width: right - left,
                height: 1,
            };
            current = Some(current.map_or(row, |previous| previous.union(row)));
        } else if let Some(row) = current.take() {
            found = Some(row);
        }
    }
    let row = current.or(found)?;
    (row.bottom().saturating_add((typical / 8).max(2)) >= detection.bottom()
        && row.height * 3 >= typical
        && row.width >= row.height * 3)
        .then_some(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Span, Word};
    use image::Rgb;

    #[test]
    fn chromatic_glyph_color_ignores_neutral_ink() {
        let paper = [250, 240, 210];
        let mut image = RgbImage::from_pixel(30, 30, Rgb(paper));
        let bounds = Rect {
            x: 8,
            y: 8,
            width: 10,
            height: 8,
        };
        let glyphs: Vec<_> = (8..16)
            .map(|y| Span {
                y,
                start: 8,
                end: 18,
            })
            .collect();
        let block = TextBlock {
            id: 0,
            bounds,
            text: "TEST".into(),
            words: vec![Word {
                text: "TEST".into(),
                bounds,
                confidence: 1.0,
                line: 0,
            }],
        };
        let bubble = Bubble {
            bounds,
            interior: glyphs.clone(),
            glyphs,
            erase: Vec::new(),
            background: paper,
            background_model: None,
            background_repair: None,
            background_issue: None,
        };
        for y in 8..16 {
            for x in 8..18 {
                image.put_pixel(x, y, Rgb([240, 40, 30]));
            }
        }
        assert_eq!(
            chromatic_glyph_color(&image, &block, &bubble),
            Some([240, 40, 30])
        );
        for y in 8..16 {
            for x in 8..18 {
                image.put_pixel(x, y, Rgb([10, 10, 10]));
            }
        }
        assert_eq!(chromatic_glyph_color(&image, &block, &bubble), None);
    }
}
