//! Reading order from whitespace-separated comic panels.

use image::RgbImage;

use crate::{Rect, Region, TextBlock};

/// Order dialogue by panel, then by overlapping text rows within each panel.
pub fn order(image: &RgbImage, blocks: &mut [TextBlock]) {
    order_with_panels(&detect(image), blocks);
}

/// Order and renumber blocks, returning their previous IDs in reading order.
pub fn order_with_panels(panels: &[Rect], blocks: &mut [TextBlock]) -> Vec<u32> {
    sort_with_panels(panels, blocks, |block| block.bounds);
    blocks
        .iter_mut()
        .enumerate()
        .map(|(id, block)| std::mem::replace(&mut block.id, id as u32))
        .collect()
}

/// Order complete regions without changing their stable dialogue IDs.
pub fn order_regions_with_panels(panels: &[Rect], regions: &mut [Region]) {
    sort_with_panels(panels, regions, |region| region.block.bounds);
}

fn sort_with_panels<T>(panels: &[Rect], items: &mut [T], bounds: impl Fn(&T) -> Rect) {
    let panel_index = |item: &T| {
        let bounds = bounds(item);
        panels
            .iter()
            .enumerate()
            .max_by_key(|&(index, panel)| {
                let width = panel
                    .right()
                    .min(bounds.right())
                    .saturating_sub(panel.x.max(bounds.x));
                let height = panel
                    .bottom()
                    .min(bounds.bottom())
                    .saturating_sub(panel.y.max(bounds.y));
                (
                    u64::from(width) * u64::from(height),
                    std::cmp::Reverse(index),
                )
            })
            .map_or(panels.len(), |(index, _)| index)
    };
    items.sort_by_key(|item| {
        let bounds = bounds(item);
        (panel_index(item), bounds.y, bounds.x)
    });
    // Top-aligned balloons can have slightly different tops; read those left to right.
    let mut first = 0;
    while first < items.len() {
        let panel = panel_index(&items[first]);
        let bottom = bounds(&items[first]).bottom();
        let mut end = first + 1;
        while end < items.len()
            && panel_index(&items[end]) == panel
            && bounds(&items[end]).y < bottom
        {
            end += 1;
        }
        items[first..end].sort_by_key(|item| bounds(item).x);
        first = end;
    }
}

/// Find rectangular panels by recursive horizontal and vertical gutter cuts.
#[must_use]
pub fn detect(image: &RgbImage) -> Vec<Rect> {
    let mut panels = Vec::new();
    split(
        image,
        Rect {
            x: 0,
            y: 0,
            width: image.width(),
            height: image.height(),
        },
        &mut panels,
        0,
    );
    panels
}

fn content_bounds(image: &RgbImage, rect: Rect) -> Option<Rect> {
    let mut left = rect.right();
    let mut top = rect.bottom();
    let mut right = 0;
    let mut bottom = 0;
    for y in rect.y..rect.bottom() {
        for x in rect.x..rect.right() {
            if image
                .get_pixel(x, y)
                .0
                .into_iter()
                .any(|channel| channel < 235)
            {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
        }
    }
    (left < right && top < bottom).then_some(Rect {
        x: left,
        y: top,
        width: right.saturating_sub(left),
        height: bottom.saturating_sub(top),
    })
}

fn split(image: &RgbImage, rect: Rect, panels: &mut Vec<Rect>, depth: u8) {
    let Some(rect) = content_bounds(image, rect) else {
        return;
    };
    if depth >= 12 {
        panels.push(rect);
        return;
    }
    for horizontal in [true, false] {
        let length = if horizontal { rect.height } else { rect.width };
        let breadth = if horizontal { rect.width } else { rect.height };
        let min_panel = (if horizontal {
            image.height()
        } else {
            image.width()
        } / 20)
            .max(32);
        if length < min_panel * 2 {
            continue;
        }
        let min_gutter = (length / 200).max(3);
        let mut start = None;
        let mut best = None;
        for i in min_panel..length - min_panel {
            let dark = (0..breadth)
                .filter(|&j| {
                    let (x, y) = if horizontal {
                        (rect.x + j, rect.y + i)
                    } else {
                        (rect.x + i, rect.y + j)
                    };
                    image.get_pixel(x, y).0.into_iter().min().unwrap_or(0) < 235
                })
                .count();
            if dark * 100 <= breadth as usize * 3 {
                start.get_or_insert(i);
            } else if let Some(begin) = start.take()
                && i - begin >= min_gutter
                && best.is_none_or(|(a, b)| i - begin > b - a)
            {
                best = Some((begin, i));
            }
        }
        if let Some(begin) = start {
            let end = length - min_panel;
            if end - begin >= min_gutter && best.is_none_or(|(a, b)| end - begin > b - a) {
                best = Some((begin, end));
            }
        }
        if let Some((start, end)) = best {
            let cut = start + (end - start) / 2;
            let (a, b) = if horizontal {
                (
                    Rect {
                        height: cut,
                        ..rect
                    },
                    Rect {
                        y: rect.y + cut,
                        height: rect.height - cut,
                        ..rect
                    },
                )
            } else {
                (
                    Rect { width: cut, ..rect },
                    Rect {
                        x: rect.x + cut,
                        width: rect.width - cut,
                        ..rect
                    },
                )
            };
            split(image, a, panels, depth + 1);
            split(image, b, panels, depth + 1);
            return;
        }
    }
    panels.push(rect);
}
