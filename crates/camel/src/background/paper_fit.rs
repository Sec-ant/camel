//! Robust linear paper fitting and classification of residual ink.

use crate::{BackgroundModel, Rect, Span};
use image::RgbImage;

#[derive(Clone, Copy)]
struct Sample {
    features: [f64; 3],
    color: [f64; 3],
    cell: usize,
}

fn features(bounds: Rect, x: u32, y: u32) -> [f64; 3] {
    [
        1.0,
        2.0 * f64::from(x - bounds.x) / f64::from(bounds.width) - 1.0,
        2.0 * f64::from(y - bounds.y) / f64::from(bounds.height) - 1.0,
    ]
}
fn predict(coefficients: [[f64; 3]; 3], features: [f64; 3]) -> [f64; 3] {
    coefficients.map(|channel| {
        channel
            .into_iter()
            .zip(features)
            .map(|(a, b)| a * b)
            .sum::<f64>()
            .clamp(0.0, 255.0)
    })
}
fn error(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max)
}
fn solve(mut matrix: [[f64; 4]; 3], dimensions: usize) -> Option<[f64; 3]> {
    for column in 0..dimensions {
        let pivot = (column..dimensions)
            .max_by(|&a, &b| matrix[a][column].abs().total_cmp(&matrix[b][column].abs()))?;
        if matrix[pivot][column].abs() < 1e-9 {
            return None;
        }
        matrix.swap(pivot, column);
        let scale = matrix[column][column];
        for cell in &mut matrix[column][column..=dimensions] {
            *cell /= scale;
        }
        let pivot = matrix[column];
        for (row, cells) in matrix.iter_mut().enumerate().take(dimensions) {
            if row == column {
                continue;
            }
            let scale = cells[column];
            for (cell, pivot) in cells[column..=dimensions]
                .iter_mut()
                .zip(&pivot[column..=dimensions])
            {
                *cell -= scale * pivot;
            }
        }
    }
    let mut answer = [0.0; 3];
    for i in 0..dimensions {
        answer[i] = matrix[i][dimensions];
    }
    Some(answer)
}
fn fit(samples: &[Sample], dimensions: usize) -> Option<[[f64; 3]; 3]> {
    let mut model = [[0.0; 3]; 3];
    for iteration in 0..5 {
        let mut matrices = [[[0.0; 4]; 3]; 3];
        for sample in samples {
            let residual = error(predict(model, sample.features), sample.color);
            let weight = if iteration == 0 || residual <= 8.0 {
                1.0
            } else {
                8.0 / residual
            };
            for (channel, matrix) in matrices.iter_mut().enumerate() {
                for (row, cells) in matrix.iter_mut().enumerate().take(dimensions) {
                    for (column, cell) in cells.iter_mut().enumerate().take(dimensions) {
                        *cell += weight * sample.features[row] * sample.features[column];
                    }
                    cells[dimensions] += weight * sample.features[row] * sample.color[channel];
                }
            }
        }
        for (channel, matrix) in matrices.into_iter().enumerate() {
            model[channel] = solve(matrix, dimensions)?;
        }
    }
    Some(model)
}
fn residual_summary(samples: &[Sample], coefficients: [[f64; 3]; 3]) -> [f64; 3] {
    if samples.len() < 64 {
        return [f64::INFINITY; 3];
    }
    let mut residuals: Vec<_> = samples
        .iter()
        .map(|s| error(predict(coefficients, s.features), s.color))
        .collect();
    residuals.sort_by(f64::total_cmp);
    [
        residuals[residuals.len() / 2],
        residuals[residuals.len() * 95 / 100],
        residuals[residuals.len() * 99 / 100],
    ]
}
fn acceptable(samples: &[Sample], coefficients: [[f64; 3]; 3]) -> bool {
    let [median, p95, p99] = residual_summary(samples, coefficients);
    median <= 4.0 && p95 <= 12.0 && p99 <= 22.0
}
pub(super) fn fit_paper(
    image: &RgbImage,
    bounds: Rect,
    interior: &[Span],
    glyphs: &[Span],
    words: &[Rect],
    closed_caption: bool,
) -> Result<Option<(BackgroundModel, Vec<Span>)>, String> {
    if bounds.width == 0
        || bounds.height == 0
        || bounds.right() > image.width()
        || bounds.bottom() > image.height()
    {
        return Err("invalid colored paper bounds".into());
    }
    let width = bounds.width as usize;
    let height = bounds.height as usize;
    let mut inside = vec![false; width * height];
    let mut excluded = vec![false; width * height];
    for span in interior {
        if span.y < bounds.y || span.y >= bounds.bottom() {
            continue;
        }
        let row = (span.y - bounds.y) as usize * width;
        let (left, right) = (span.start.max(bounds.x), span.end.min(bounds.right()));
        if left >= right {
            continue;
        }
        inside[row + (left - bounds.x) as usize..row + (right - bounds.x) as usize].fill(true);
    }
    // Three source pixels cover the JPEG/antialias halo seen around these glyph
    // masks. Every added pixel is still clipped to independently found paper.
    for span in glyphs {
        let top = span.y.saturating_sub(3).max(bounds.y);
        let bottom = span.y.saturating_add(4).min(bounds.bottom());
        let left = span.start.saturating_sub(3).max(bounds.x);
        let right = span.end.saturating_add(3).min(bounds.right());
        if left >= right {
            continue;
        }
        for y in top..bottom {
            let row = (y - bounds.y) as usize * width;
            excluded[row + (left - bounds.x) as usize..row + (right - bounds.x) as usize]
                .fill(true);
        }
    }
    let mut train = Vec::new();
    let mut holdout = Vec::new();
    let mut counts = [0_u32; 16];
    for y in 0..height {
        for x in (0..width).step_by(2) {
            let index = y * width + x;
            if !inside[index] || excluded[index] {
                continue;
            }
            // Initial glyph masks can miss letters. Known text boxes must not
            // become training samples for the background they will reconstruct.
            let px = bounds.x + x as u32;
            let py = bounds.y + y as u32;
            if words.iter().any(|word| {
                px >= word.x.saturating_sub(3)
                    && px < word.right().saturating_add(3)
                    && py >= word.y.saturating_sub(3)
                    && py < word.bottom().saturating_add(3)
            }) {
                continue;
            }
            let cell = (y * 4 / height).min(3) * 4 + (x * 4 / width).min(3);
            counts[cell] += 1;
            let sample = Sample {
                features: features(bounds, bounds.x + x as u32, bounds.y + y as u32),
                color: image
                    .get_pixel(bounds.x + x as u32, bounds.y + y as u32)
                    .0
                    .map(f64::from),
                cell,
            };
            // Whole spatial cells are withheld, rather than interleaved nearby pixels.
            if (cell % 4 + (cell / 4) * 3).is_multiple_of(4) {
                holdout.push(sample);
            } else {
                train.push(sample);
            }
        }
    }
    if train.len() < 256 || holdout.len() < 64 || counts.iter().filter(|&&n| n >= 16).count() < 12 {
        return Err("colored paper has insufficient spatial support outside glyphs".into());
    }
    let constant = fit(&train, 1).ok_or("colored paper fit is singular")?;
    let is_constant = acceptable(&train, constant) && acceptable(&holdout, constant);
    if !is_constant && !closed_caption {
        return Err("variable colored background is not an independently enclosed caption".into());
    }
    let linear = if is_constant {
        constant
    } else {
        fit(&train, 3).ok_or("caption linear background fit is singular")?
    };
    if words.iter().any(|word| {
        word.x < bounds.x
            || word.y < bounds.y
            || word.right() > bounds.right()
            || word.bottom() > bounds.bottom()
    }) {
        return Err("recognized caption lettering extends outside the fitted paper domain".into());
    }
    if glyphs.iter().any(|span| {
        span.y < bounds.y
            || span.y >= bounds.bottom()
            || span.start < bounds.x
            || span.end > bounds.right()
    }) {
        return Err("recognized glyph mask extends outside the fitted paper domain".into());
    }
    if !acceptable(&train, linear) || !acceptable(&holdout, linear) {
        return Err(format!(
            "caption linear background residuals train/holdout median,p95,p99 {:?}/{:?} exceed 4/12/22 RGB levels",
            residual_summary(&train, linear).map(|v| (v * 10.0).round() / 10.0),
            residual_summary(&holdout, linear).map(|v| (v * 10.0).round() / 10.0)
        ));
    }
    // A smooth fit must work throughout the region, not only in one easy corner.
    for cell in 0..16 {
        let mut errors: Vec<_> = train
            .iter()
            .chain(&holdout)
            .filter(|s| s.cell == cell)
            .map(|s| error(predict(linear, s.features), s.color))
            .collect();
        errors.sort_by(f64::total_cmp);
        if errors.len() >= 16 && errors[errors.len() / 2] > 6.0 {
            return Err(format!(
                "caption background spatial cell {cell} median residual {:.1} exceeds 6 RGB levels",
                errors[errors.len() / 2]
            ));
        }
    }
    // Re-evaluate ink against the fitted *local* paper. A single global paper
    // color can miss glyph fragments at the light end of a strong gradient.
    // Only OCR word neighborhoods may add ink anchors; uncertain artwork outside
    // those neighborhoods causes rejection instead of broad painting.
    let mut extra = Vec::new();
    for (index, &is_inside) in inside.iter().enumerate() {
        if !is_inside {
            continue;
        }
        let (x, y) = (
            bounds.x + (index % width) as u32,
            bounds.y + (index / width) as u32,
        );
        let dark = error(
            predict(linear, features(bounds, x, y)),
            image.get_pixel(x, y).0.map(f64::from),
        ) > 35.0;
        if dark
            && words.iter().any(|word| {
                x >= word.x.saturating_sub(2)
                    && x < word.right().saturating_add(2)
                    && y >= word.y.saturating_sub(2)
                    && y < word.bottom().saturating_add(2)
            })
        {
            extra.push(index);
        }
    }
    for index in extra {
        let (x, y) = (index % width, index / width);
        for ny in y.saturating_sub(3)..=(y + 3).min(height - 1) {
            for nx in x.saturating_sub(3)..=(x + 3).min(width - 1) {
                excluded[ny * width + nx] = true;
            }
        }
    }
    let remaining_ink = inside
        .iter()
        .enumerate()
        .filter(|&(index, &is_inside)| {
            if !is_inside || excluded[index] {
                return false;
            }
            let (x, y) = (
                bounds.x + (index % width) as u32,
                bounds.y + (index / width) as u32,
            );
            error(
                predict(linear, features(bounds, x, y)),
                image.get_pixel(x, y).0.map(f64::from),
            ) > 35.0
        })
        .count();
    if remaining_ink > 4 {
        return Err(format!(
            "caption has {remaining_ink} unassigned high-contrast pixels outside recognized glyphs"
        ));
    }
    if is_constant {
        return Ok(None);
    }
    let mut erase = Vec::new();
    for y in 0..height {
        let mut x = 0;
        while x < width {
            if !inside[y * width + x] || !excluded[y * width + x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && inside[y * width + x] && excluded[y * width + x] {
                x += 1;
            }
            erase.push(Span {
                y: bounds.y + y as u32,
                start: bounds.x + start as u32,
                end: bounds.x + x as u32,
            });
        }
    }
    Ok(Some((
        BackgroundModel {
            domain: bounds,
            coefficients: linear,
        },
        erase,
    )))
}
