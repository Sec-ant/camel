//! Detection of enclosed balloon and caption paper before fitting lettering.

use image::RgbImage;

use crate::{
    Rect, Span, TextBlock,
    coordinates::{color_distance, neighbors},
    model::Candidate,
    spans::raster_to_spans,
};

/// Corroborates a closed colored candidate's own font scale with original ink.
///
/// This is not a text classifier: connected ink is not counted as characters,
/// and background validation still decides whether erasure is possible.
///
/// # Errors
///
/// Returns a static reason when the words do not fit the candidate or their ink
/// rows do not support one consistent local text height.
pub fn candidate_ink_height(
    image: &RgbImage,
    candidate: &Candidate,
    block: &TextBlock,
) -> Result<u32, &'static str> {
    if block.words.is_empty() || !block.text.chars().any(char::is_alphanumeric) {
        return Err("local text scale needs an alphanumeric word observation");
    }
    if block.words.iter().any(|word| {
        let r = word.bounds;
        r.width == 0
            || r.height == 0
            || r.x < candidate.bounds.x
            || r.y < candidate.bounds.y
            || r.right() > candidate.bounds.right().min(image.width())
            || r.bottom() > candidate.bounds.bottom().min(image.height())
    }) {
        return Err("word boxes extend beyond the independent candidate");
    }
    let mut rows = std::collections::BTreeMap::<_, Vec<_>>::new();
    for span in &candidate.interior {
        rows.entry(span.y).or_default().push(span);
    }
    let mut paper_pixels = vec![0_u64; block.words.len()];
    let mut ink_rows: Vec<_> = block
        .words
        .iter()
        .map(|w| vec![0_u32; w.bounds.height as usize])
        .collect();
    let mut total_ink = 0_u64;
    let mut owned_ink = 0_u64;
    for (y, spans) in rows {
        if y >= image.height() {
            return Err("candidate extends beyond the image");
        }
        let paper = spans
            .iter()
            .flat_map(|s| s.start..s.end.min(image.width()))
            .fold([0; 3], |mut paper, x| {
                for (channel, level) in image.get_pixel(x, y).0.into_iter().enumerate() {
                    paper[channel] = paper[channel].max(level);
                }
                paper
            });
        for span in spans {
            for x in span.start..span.end.min(image.width()) {
                let ink = image
                    .get_pixel(x, y)
                    .0
                    .into_iter()
                    .zip(paper)
                    .any(|(level, paper)| u16::from(level) + 32 < u16::from(paper));
                total_ink += u64::from(ink);
                let mut owned = false;
                for (index, word) in block.words.iter().enumerate() {
                    let r = word.bounds;
                    if y >= r.y && y < r.bottom() && x >= r.x && x < r.right() {
                        paper_pixels[index] += 1;
                        ink_rows[index][(y - r.y) as usize] += u32::from(ink);
                    }
                    owned |= x >= r.x.saturating_sub(1)
                        && x <= r.right()
                        && y >= r.y.saturating_sub(1)
                        && y <= r.bottom();
                }
                owned_ink += u64::from(ink && owned);
            }
        }
    }
    if total_ink == 0 || owned_ink * 20 < total_ink * 19 {
        return Err("candidate contains substantial ink outside its recognized words");
    }
    let mut heights = Vec::new();
    for ((word, rows), paper) in block.words.iter().zip(ink_rows).zip(paper_pixels) {
        let r = word.bounds;
        let area = u64::from(r.width) * u64::from(r.height);
        let ink: u64 = rows.iter().map(|&count| u64::from(count)).sum();
        if paper * 10 < area * 9 || ink * 12 < area || ink * 3 > area * 2 {
            return Err("word boxes lack supported paper and bounded ink density");
        }
        // Tiny JPEG flecks must not determine a word's measured ink height.
        let row_minimum = (r.width / 12).max(1);
        let top = rows.iter().position(|&count| count >= row_minimum);
        let bottom = rows.iter().rposition(|&count| count >= row_minimum);
        let (Some(top), Some(bottom)) = (top, bottom) else {
            return Err("word has no supported ink rows");
        };
        let height = (bottom - top + 1) as u32;
        if height < 2 || u64::from(height) * 3 < u64::from(r.height) * 2 {
            return Err("actual ink height disagrees with its OCR word box");
        }
        heights.push(height);
    }
    heights.sort_unstable();
    let height = heights[heights.len() / 2];
    if heights.iter().any(|&h| {
        u64::from(h) * 3 < u64::from(height) * 2 || u64::from(h) * 2 > u64::from(height) * 3
    }) {
        return Err("candidate words do not share a consistent local ink height");
    }
    Ok(height)
}

/// Find enclosed white balloons and smooth rectangular colored caption paper.
/// Candidates only propose an OCR crop; callers must validate the recognized text.
#[must_use]
pub fn candidates(image: &RgbImage) -> Vec<Candidate> {
    candidates_with_colored_text(image, &[], &[])
}

/// Also consider colored paper around detected balloon text.
#[must_use]
pub fn candidates_with_colored_text(
    image: &RgbImage,
    blocks: &[TextBlock],
    balloon_text_ids: &[u32],
) -> Vec<Candidate> {
    let seeds: Vec<_> = blocks
        .iter()
        .filter(|block| balloon_text_ids.contains(&block.id) && !block.words.is_empty())
        .map(|block| block.bounds)
        .collect();
    let mut candidates = paper_candidates(image, false, &[]);
    candidates.extend(paper_candidates(image, true, &seeds));
    candidates
}

pub(super) fn paper_candidates(image: &RgbImage, colored: bool, seeds: &[Rect]) -> Vec<Candidate> {
    let width = image.width() as usize;
    let height = image.height() as usize;
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let mut paper = vec![0; width * height];
    for y in 0..height {
        for x in 0..width {
            let rgb = image.get_pixel(x as u32, y as u32).0;
            paper[y * width + x] = u8::from(if colored {
                // Local smoothness also admits gently shaded paper. Strong ink
                // and drawing boundaries remain barriers, regardless of hue.
                rgb.into_iter().map(u32::from).sum::<u32>() >= 384
                    && [
                        (x.saturating_sub(1), y),
                        ((x + 1).min(width - 1), y),
                        (x, y.saturating_sub(1)),
                        (x, (y + 1).min(height - 1)),
                    ]
                    .into_iter()
                    .all(|(nx, ny)| {
                        color_distance(rgb, image.get_pixel(nx as u32, ny as u32).0) <= 24
                    })
            } else {
                rgb.into_iter().all(|channel| channel >= 225)
            });
        }
    }
    let mut candidates = Vec::new();
    let mut detected_candidates = Vec::new();
    let mut runs = Vec::new();
    let min_area = (paper.len() / 5000).max(200);
    let max_area = paper.len() * 8 / 100;
    for index in 0..paper.len() {
        if paper[index] == 0 {
            continue;
        }
        runs.clear();
        let y = index / width;
        let (start, end) = take_run(&mut paper, width, index % width, y);
        runs.push((y, start, end));
        let mut left = start;
        let mut right = end;
        let mut top = y;
        let mut bottom = y;
        let mut area = 0;
        let mut head = 0;
        while head < runs.len() {
            let (y, start, end) = runs[head];
            head += 1;
            area += end - start;
            left = left.min(start);
            right = right.max(end);
            top = top.min(y);
            bottom = bottom.max(y);
            for next_y in [y.checked_sub(1), (y + 1 < height).then_some(y + 1)]
                .into_iter()
                .flatten()
            {
                let mut x = start;
                while x < end {
                    if paper[next_y * width + x] == 0 {
                        x += 1;
                        continue;
                    }
                    let (start, end) = take_run(&mut paper, width, x, next_y);
                    runs.push((next_y, start, end));
                    x = end;
                }
            }
        }
        let region_width = right - left;
        let region_height = bottom - top + 1;
        if left > 0
            && top > 0
            && right < width
            && bottom + 1 < height
            && (min_area..=max_area).contains(&area)
            && region_width > 20
            && region_height > 20
        {
            let bounds = Rect {
                x: left as u32,
                y: top as u32,
                width: region_width as u32,
                height: region_height as u32,
            };
            let seeded = colored
                && seeds.iter().any(|seed| {
                    seed.x >= bounds.x
                        && seed.y >= bounds.y
                        && seed.right() <= bounds.right()
                        && seed.bottom() <= bounds.bottom()
                });
            if colored
                && (region_width < region_height
                    || area * 100 < region_width * region_height * if seeded { 40 } else { 45 })
            {
                continue;
            }
            let mut interior = fill_component(&runs, bounds);
            let mut detected_only = false;
            if colored {
                let filled: u64 = interior.iter().map(|s| u64::from(s.end - s.start)).sum();
                let rectangle = u64::from(bounds.width) * u64::from(bounds.height);
                let strict = filled * 100 >= rectangle * 96 || caption_has_step(&interior, bounds);
                detected_only = !strict;
                if !strict && seeded && filled * 100 >= rectangle * 65 {
                    let mut hull: Vec<Span> = Vec::new();
                    for span in &interior {
                        if let Some(last) = hull.last_mut().filter(|last| last.y == span.y) {
                            last.end = span.end;
                        } else {
                            hull.push(*span);
                        }
                    }
                    interior = hull;
                }
                // Closed rectangular or stepped captions supply paper without
                // treating arbitrary similarly colored artwork as a balloon.
                if (!strict && (!seeded || filled * 100 < rectangle * 65))
                    || !caption_holes_are_small(&runs, &interior, bounds)
                {
                    continue;
                }
                let nonwhite = runs
                    .iter()
                    .map(|&(y, start, end)| {
                        (start..end)
                            .filter(|&x| {
                                image
                                    .get_pixel(x as u32, y as u32)
                                    .0
                                    .into_iter()
                                    .any(|c| c < 225)
                            })
                            .count()
                    })
                    .sum::<usize>();
                if nonwhite * 10 < area {
                    continue;
                }
            }
            let candidate = Candidate {
                bounds,
                interior,
                colored,
            };
            if detected_only {
                detected_candidates.push(candidate);
            } else {
                candidates.push(candidate);
            }
        }
    }
    candidates.extend(detected_candidates);
    candidates
}

fn caption_has_step(interior: &[Span], bounds: Rect) -> bool {
    if interior.len() != bounds.height as usize {
        return false;
    }
    let mut bands: Vec<(Span, u32)> = Vec::new();
    for (row, span) in interior.iter().copied().enumerate() {
        if span.y != bounds.y + row as u32 || span.start >= span.end {
            return false;
        }
        if let Some((first, height)) = bands.last_mut()
            && span.start.abs_diff(first.start) <= 2
            && span.end.abs_diff(first.end) <= 2
        {
            *height += 1;
        } else {
            bands.push((span, 1));
            if bands.len() > 2 {
                return false;
            }
        }
    }
    let [(a, height_a), (b, height_b)] = bands.as_slice() else {
        return false;
    };
    *height_a >= 3
        && *height_b >= 3
        && (a.start.abs_diff(b.start) <= 2 || a.end.abs_diff(b.end) <= 2)
        && ((a.start <= b.start.saturating_add(2) && b.end <= a.end.saturating_add(2))
            || (b.start <= a.start.saturating_add(2) && a.end <= b.end.saturating_add(2)))
}

#[cfg(test)]
#[test]
fn stepped_caption_requires_two_aligned_straight_bands() {
    let bounds = Rect {
        x: 10,
        y: 20,
        width: 30,
        height: 10,
    };
    let mut spans: Vec<_> = (20..30)
        .map(|y| Span {
            y,
            start: 10,
            end: if y < 25 { 40 } else { 25 },
        })
        .collect();
    assert!(caption_has_step(&spans, bounds));
    spans[7].start = 15;
    assert!(!caption_has_step(&spans, bounds));
}

fn caption_holes_are_small(
    runs: &[(usize, usize, usize)],
    interior: &[Span],
    bounds: Rect,
) -> bool {
    let (width, height) = (bounds.width as usize, bounds.height as usize);
    let mut holes = vec![0_u8; width * height];
    for span in interior {
        let row = (span.y - bounds.y) as usize * width;
        holes[row + (span.start - bounds.x) as usize..row + (span.end - bounds.x) as usize].fill(1);
    }
    for &(y, start, end) in runs {
        let row = (y - bounds.y as usize) * width;
        holes[row + start - bounds.x as usize..row + end - bounds.x as usize].fill(0);
    }
    let mut queue = Vec::new();
    for seed in 0..holes.len() {
        if holes[seed] == 0 {
            continue;
        }
        queue.clear();
        queue.push(seed);
        holes[seed] = 0;
        let (mut top, mut bottom, mut left, mut right, mut head) =
            (seed / width, seed / width, seed % width, seed % width, 0);
        while head < queue.len() {
            let index = queue[head];
            head += 1;
            top = top.min(index / width);
            bottom = bottom.max(index / width);
            left = left.min(index % width);
            right = right.max(index % width);
            for next in neighbors(index, width, height).into_iter().flatten() {
                if holes[next] != 0 {
                    holes[next] = 0;
                    queue.push(next);
                }
            }
        }
        // Tight italic rows can form one connected ink component. Reject large
        // solid drawings, not a thin network of letters spanning several rows.
        let large = (bottom - top + 1) * 3 > height * 2 || queue.len() * 10 > holes.len();
        let horizontal_row = (bottom - top + 1) * 2 < height && (right - left + 1) * 2 >= width;
        if large
            && !horizontal_row
            && queue.len() * 10 > (bottom - top + 1) * (right - left + 1) * 7
        {
            return false;
        }
    }
    true
}

fn fill_component(runs: &[(usize, usize, usize)], bounds: Rect) -> Vec<Span> {
    let (width, height) = (bounds.width as usize, bounds.height as usize);
    let mut paper = vec![false; width * height];
    for &(y, start, end) in runs {
        let row = (y - bounds.y as usize) * width;
        paper[row + start - bounds.x as usize..row + end - bounds.x as usize].fill(true);
    }
    let mut exterior = vec![false; paper.len()];
    let mut queue = Vec::new();
    for y in 0..height {
        for x in 0..width {
            if (x == 0 || y == 0 || x + 1 == width || y + 1 == height) && !paper[y * width + x] {
                exterior[y * width + x] = true;
                queue.push(y * width + x);
            }
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let current = queue[head];
        head += 1;
        for next in neighbors(current, width, height).into_iter().flatten() {
            if !paper[next] && !exterior[next] {
                exterior[next] = true;
                queue.push(next);
            }
        }
    }
    for (inside, outside) in paper.iter_mut().zip(exterior) {
        *inside = !outside;
    }
    raster_to_spans(&paper, bounds)
}

fn take_run(paper: &mut [u8], width: usize, x: usize, y: usize) -> (usize, usize) {
    let row = &mut paper[y * width..(y + 1) * width];
    let mut start = x;
    let mut end = x + 1;
    while start > 0 && row[start - 1] == 1 {
        start -= 1;
    }
    while end < width && row[end] == 1 {
        end += 1;
    }
    row[start..end].fill(0);
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinates::contains;
    use image::Rgb;

    #[test]
    fn colored_caption_candidates_accept_different_hues_and_gentle_gradients() {
        for color in [[245, 220, 100], [110, 180, 225], [120, 210, 150]] {
            let mut image = RgbImage::from_pixel(400, 300, Rgb([40; 3]));
            for y in 80..125 {
                for x in 60..240 {
                    image.put_pixel(
                        x,
                        y,
                        Rgb(color.map(|c: u8| c.saturating_add((y - 80) as u8 / 2))),
                    );
                }
            }
            for x in [80, 100, 120, 140, 160, 180, 200] {
                for y in 95..110 {
                    for px in x..x + 5 {
                        image.put_pixel(px, y, Rgb([20; 3]));
                    }
                }
            }
            let found = candidates(&image);
            let caption = found
                .iter()
                .find(|c| c.colored && contains(c.bounds, 150, 100))
                .unwrap();
            assert!(
                caption
                    .interior
                    .iter()
                    .any(|s| s.y == 100 && s.start <= 82 && s.end > 82),
                "ink holes must survive"
            );
            assert!(caption.bounds.x > 59 && caption.bounds.right() < 241);
        }
    }

    #[test]
    fn colored_art_with_large_internal_drawing_is_not_a_caption_candidate() {
        let mut image = RgbImage::from_pixel(400, 300, Rgb([40; 3]));
        for y in 80..140 {
            for x in 60..240 {
                image.put_pixel(x, y, Rgb([100, 190, 220]));
            }
        }
        for y in 90..132 {
            for x in 130..165 {
                image.put_pixel(x, y, Rgb([10; 3]));
            }
        }
        assert!(candidates(&image).iter().all(|c| !c.colored));
    }

    #[test]
    fn enclosed_white_paper_is_a_candidate_without_ocr_words() {
        let mut image = RgbImage::from_pixel(400, 400, Rgb([80; 3]));
        for y in 100..150 {
            for x in 100..160 {
                image.put_pixel(
                    x,
                    y,
                    Rgb(if x == 100 || x == 159 || y == 100 || y == 149 {
                        [0; 3]
                    } else {
                        [250; 3]
                    }),
                );
            }
        }
        for y in 118..130 {
            for x in 120..124 {
                image.put_pixel(x, y, Rgb([0; 3]));
            }
        }
        assert_eq!(
            candidates(&image)
                .into_iter()
                .map(|candidate| candidate.bounds)
                .collect::<Vec<_>>(),
            vec![Rect {
                x: 101,
                y: 101,
                width: 58,
                height: 48
            }]
        );
    }

    #[test]
    fn boundary_connected_gutters_are_not_candidates() {
        let mut image = RgbImage::from_pixel(400, 400, Rgb([80; 3]));
        for y in 0..150 {
            for x in 100..160 {
                image.put_pixel(x, y, Rgb([255; 3]));
            }
        }
        assert_eq!(candidates(&image), [] as [crate::model::Candidate; 0]);
        assert_eq!(
            candidates(&RgbImage::new(0, 0)),
            [] as [crate::model::Candidate; 0]
        );
    }

    #[test]
    fn long_tail_candidate_keeps_glyph_holes_and_excludes_neighboring_balloon() {
        let mut image = RgbImage::from_pixel(400, 400, Rgb([80; 3]));
        for y in 50..90 {
            for x in 60..140 {
                image.put_pixel(x, y, Rgb([255; 3]));
            }
        }
        for y in 90..250 {
            for x in 98..102 {
                image.put_pixel(x, y, Rgb([255; 3]));
            }
        }
        for y in 64..78 {
            for x in 80..85 {
                image.put_pixel(x, y, Rgb([0; 3]));
            }
        }
        // Its rectangle overlaps the first candidate's long tail rectangle.
        for y in 130..165 {
            for x in 110..145 {
                image.put_pixel(x, y, Rgb([255; 3]));
            }
        }
        let candidates = candidates(&image);
        let first = candidates.iter().find(|c| c.bounds.y == 50).unwrap();
        let contains = |x, y| {
            first
                .interior
                .iter()
                .any(|s| s.y == y && (s.start..s.end).contains(&x))
        };
        assert!(contains(82, 70));
        assert!(contains(100, 200));
        assert!(!contains(120, 140));
    }
}
