//! Pixel rectangles, raster adjacency, and distance between RGB colors.

use crate::Rect;

pub(super) fn clip(rect: Rect, width: u32, height: u32) -> Rect {
    let x = rect.x.min(width);
    let y = rect.y.min(height);
    Rect {
        x,
        y,
        width: rect.right().min(width) - x,
        height: rect.bottom().min(height) - y,
    }
}

pub(super) fn expand(rect: Rect, dx: u32, dy: u32, width: u32, height: u32) -> Rect {
    let x = rect.x.saturating_sub(dx);
    let y = rect.y.saturating_sub(dy);
    Rect {
        x,
        y,
        width: rect.right().saturating_add(dx).min(width).saturating_sub(x),
        height: rect
            .bottom()
            .saturating_add(dy)
            .min(height)
            .saturating_sub(y),
    }
}

pub(super) fn contains(rect: Rect, x: u32, y: u32) -> bool {
    x >= rect.x && x < rect.right() && y >= rect.y && y < rect.bottom()
}

pub(super) fn color_distance(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0)
}

pub(super) fn valid_domain(domain: Rect, dimensions: (u32, u32)) -> bool {
    domain.width > 0
        && domain.height > 0
        && domain
            .x
            .checked_add(domain.width)
            .is_some_and(|v| v <= dimensions.0)
        && domain
            .y
            .checked_add(domain.height)
            .is_some_and(|v| v <= dimensions.1)
}

pub(super) fn neighbors(index: usize, width: usize, height: usize) -> [Option<usize>; 8] {
    let x = index % width;
    let y = index / width;
    let left = x.checked_sub(1);
    let right = (x + 1 < width).then_some(x + 1);
    let top = y.checked_sub(1);
    let bottom = (y + 1 < height).then_some(y + 1);
    [
        left.map(|x| y * width + x),
        right.map(|x| y * width + x),
        top.map(|y| y * width + x),
        bottom.map(|y| y * width + x),
        left.zip(top).map(|(x, y)| y * width + x),
        right.zip(top).map(|(x, y)| y * width + x),
        left.zip(bottom).map(|(x, y)| y * width + x),
        right.zip(bottom).map(|(x, y)| y * width + x),
    ]
}

// Chebyshev distance, using two linear raster sweeps.
