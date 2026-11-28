//! Pixel evidence for unread text detections.

use camel::Rect;
use image::RgbImage;

pub(super) fn bubble_text_bounds(image: &RgbImage, bounds: Rect) -> Option<Rect> {
    let (width, height) = (bounds.width, bounds.height);
    if width == 0
        || height == 0
        || bounds.right() > image.width()
        || bounds.bottom() > image.height()
    {
        return None;
    }
    let mut seen = vec![false; (width * height) as usize];
    let mut components = Vec::new();
    let dark = |x: u32, y: u32| {
        image
            .get_pixel(bounds.x + x, bounds.y + y)
            .0
            .into_iter()
            .max()
            .unwrap()
            < 170
    };
    for y in 0..height {
        for x in 0..width {
            let index = (y * width + x) as usize;
            if seen[index] || !dark(x, y) {
                continue;
            }
            seen[index] = true;
            let mut queue = vec![(x, y)];
            let (mut head, mut left, mut top, mut right, mut bottom) = (0, x, y, x, y);
            while let Some(&(x, y)) = queue.get(head) {
                head += 1;
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
                for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                    for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                        let i = (ny * width + nx) as usize;
                        if !seen[i] && dark(nx, ny) {
                            seen[i] = true;
                            queue.push((nx, ny));
                        }
                    }
                }
            }
            if queue.len() >= 3 && left > 0 && top > 0 && right + 1 < width && bottom + 1 < height {
                components.push((
                    Rect {
                        x: bounds.x + left,
                        y: bounds.y + top,
                        width: right - left + 1,
                        height: bottom - top + 1,
                    },
                    queue.len(),
                ));
            }
        }
    }
    let &(anchor, _) = components.iter().max_by_key(|(_, pixels)| *pixels)?;
    components
        .into_iter()
        .map(|(rect, _)| rect)
        .filter(|rect| {
            let overlap = rect
                .bottom()
                .min(anchor.bottom())
                .saturating_sub(rect.y.max(anchor.y));
            let gap = rect
                .x
                .max(anchor.x)
                .saturating_sub(rect.right().min(anchor.right()));
            rect.height * 4 >= anchor.height
                && overlap * 2 >= rect.height.min(anchor.height)
                && gap <= anchor.height
        })
        .reduce(Rect::union)
}

pub(super) fn is_ellipsis(image: &RgbImage, line: Rect) -> bool {
    if line.width == 0
        || line.height == 0
        || line.right() > image.width()
        || line.bottom() > image.height()
    {
        return false;
    }
    let mut runs = Vec::new();
    let mut run = None;
    for x in line.x..line.right() {
        let occupied = (line.y..line.bottom())
            .any(|y| image.get_pixel(x, y).0.into_iter().max().unwrap() < 170);
        if occupied {
            if run.is_none() {
                run = Some(x);
            }
        } else if let Some(start) = run.take() {
            runs.push((start, x));
        }
    }
    if let Some(start) = run {
        runs.push((start, line.right()));
    }
    let [(a0, a1), (b0, b1), (c0, c1)] = runs.as_slice() else {
        return false;
    };
    let widths = [a1 - a0, b1 - b0, c1 - c0];
    let min_width = *widths.iter().min().unwrap();
    let max_width = *widths.iter().max().unwrap();
    if min_width < 2
        || max_width > min_width * 2
        || line.height > max_width * 3
        || max_width > line.height * 2
    {
        return false;
    }
    let gaps = [b0 - a1, c0 - b1];
    if gaps.iter().any(|&gap| gap == 0 || gap > max_width * 4)
        || gaps[0].max(gaps[1]) > gaps[0].min(gaps[1]) * 3
    {
        return false;
    }
    let mut centers = Vec::new();
    for &(start, end) in &runs {
        let mut ys = Vec::new();
        for y in line.y..line.bottom() {
            for x in start..end {
                if image.get_pixel(x, y).0.into_iter().max().unwrap() < 170 {
                    ys.push(y);
                }
            }
        }
        if ys.len() < 3 {
            return false;
        }
        let top = *ys.iter().min().unwrap();
        let bottom = *ys.iter().max().unwrap();
        if bottom - top + 1 > max_width * 3 {
            return false;
        }
        centers.push(i64::from(top + bottom));
    }
    centers.iter().max().unwrap() - centers.iter().min().unwrap() <= i64::from(line.height)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_three_similar_aligned_dots() {
        let mut image = RgbImage::from_pixel(24, 6, image::Rgb([255, 255, 255]));
        for x in [1, 9, 17] {
            for dy in 1..5 {
                for dx in 0..4 {
                    image.put_pixel(x + dx, dy, image::Rgb([0, 0, 0]));
                }
            }
        }
        let line = Rect {
            x: 1,
            y: 1,
            width: 20,
            height: 4,
        };
        assert!(is_ellipsis(&image, line));
        for y in 1..5 {
            for x in 9..13 {
                image.put_pixel(x, y, image::Rgb([255, 255, 255]));
            }
        }
        assert!(!is_ellipsis(&image, line));
    }
}
