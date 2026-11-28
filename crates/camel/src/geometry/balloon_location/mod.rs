//! OCR-seeded region interiors, glyph masks, and ownership of overlapping pixels.

use image::RgbImage;

use crate::{
    Bubble, Page, Rect, Region, TextBlock,
    coordinates::{clip, color_distance, contains, expand, neighbors},
    lettering::{estimate_paper_color, recover_chromatic_ink},
    spans::{raster_to_spans, span_bounds},
};

pub(super) fn locate_page(
    image: &RgbImage,
    blocks: Vec<TextBlock>,
    panels: &[Rect],
    hints: &[(u32, Rect)],
) -> Page {
    let partition = TextPartition::new(&blocks);
    let existing = (!hints.is_empty()).then(|| {
        TextPartition::new(
            &blocks
                .iter()
                .filter(|block| !hints.iter().any(|(id, _)| *id == block.id))
                .cloned()
                .collect::<Vec<_>>(),
        )
    });
    let regions = blocks
        .into_iter()
        .map(|block| {
            let panel = panels
                .iter()
                .copied()
                .filter_map(|panel| {
                    let width = panel
                        .right()
                        .min(block.bounds.right())
                        .saturating_sub(panel.x.max(block.bounds.x));
                    let height = panel
                        .bottom()
                        .min(block.bounds.bottom())
                        .saturating_sub(panel.y.max(block.bounds.y));
                    let area = u64::from(width) * u64::from(height);
                    (area > 0).then_some((area, panel))
                })
                .max_by_key(|(area, _)| *area)
                .map(|(_, panel)| panel);
            let hint = hints
                .iter()
                .find(|(id, _)| *id == block.id)
                .map(|(_, bounds)| *bounds);
            let partition = if hint.is_some() {
                &partition
            } else {
                existing.as_ref().unwrap_or(&partition)
            };
            Region {
                font_size: None,
                bubble: locate(image, &block, partition, panel, hint),
                block,
                translation: None,
            }
        })
        .collect();
    Page {
        width: image.width(),
        height: image.height(),
        regions,
    }
}

fn locate(
    image: &RgbImage,
    block: &TextBlock,
    partition: &TextPartition,
    panel: Option<Rect>,
    hint: Option<Rect>,
) -> Bubble {
    let bounds = clip(block.bounds, image.width(), image.height());
    let (background, paper_tolerance) = estimate_paper_color(image, block);
    if bounds.width == 0 || bounds.height == 0 || block.words.is_empty() {
        return Bubble {
            bounds,
            interior: Vec::new(),
            glyphs: Vec::new(),
            erase: Vec::new(),
            background,
            background_model: None,
            background_repair: None,
            background_issue: None,
        };
    }
    let mut heights: Vec<_> = block
        .words
        .iter()
        .map(|word| word.bounds.height)
        .filter(|&h| h > 0)
        .collect();
    heights.sort_unstable();
    let line_height = heights.get(heights.len() / 2).copied().unwrap_or(1);
    let roi = expand(
        bounds,
        (bounds.width / 2).max(line_height.saturating_mul(3)),
        (bounds.height / 2).max(line_height.saturating_mul(3)),
        image.width(),
        image.height(),
    );
    let roi = hint.map_or(roi, |hint| {
        expand(
            clip(hint, image.width(), image.height()).union(bounds),
            3,
            3,
            image.width(),
            image.height(),
        )
    });
    let width = roi.width as usize;
    let height = roi.height as usize;
    let mut ink = vec![false; width * height];
    let mut paper = vec![false; width * height];
    for y in 0..height {
        for x in 0..width {
            let difference = color_distance(
                image.get_pixel(roi.x + x as u32, roi.y + y as u32).0,
                background,
            );
            ink[y * width + x] = difference > paper_tolerance.saturating_add(5);
            paper[y * width + x] = difference <= paper_tolerance;
        }
    }
    let mut erase_mask = glyph_mask(image, block, roi, &ink, background, line_height);
    let glyphs = raster_to_spans(&erase_mask, roi);
    for (free, &glyph) in paper.iter_mut().zip(&erase_mask) {
        *free |= glyph;
    }

    let clearance = distance_transform(&paper, width, height, false);
    let seed = (0..paper.len())
        .filter(|&i| {
            contains(
                bounds,
                roi.x + (i % width) as u32,
                roi.y + (i / width) as u32,
            )
        })
        .max_by_key(|&i| clearance[i]);
    let Some(seed) = seed.filter(|&i| paper[i]) else {
        return Bubble {
            bounds,
            interior: Vec::new(),
            glyphs,
            erase: raster_to_spans(&erase_mask, roi),
            background,
            background_model: None,
            background_repair: None,
            background_issue: None,
        };
    };
    // Opening the background removes narrow necks linking balloons to gutters.
    let radius = (line_height / 2)
        .max(2)
        .min(clearance[seed].saturating_sub(1));
    let mut core = vec![false; paper.len()];
    let mut queue = vec![seed];
    core[seed] = true;
    let mut head = 0;
    while head < queue.len() {
        let index = queue[head];
        head += 1;
        for next in neighbors(index, width, height).into_iter().flatten() {
            if !core[next] && clearance[next] > radius {
                core[next] = true;
                queue.push(next);
            }
        }
    }
    let distance = distance_transform(&core, width, height, true);
    let mut interior: Vec<_> = paper
        .iter()
        .zip(distance)
        .map(|(&free, distance)| free && distance <= radius)
        .collect();
    // A neighboring panel can stop the local flood before it reaches an ROI edge.
    // Keep that inter-panel paper out of the layout; source lettering may extend
    // slightly beyond its panel, so retain its measured extent plus a small inset.
    let text_extent = expand(
        bounds,
        line_height / 4,
        line_height / 4,
        image.width(),
        image.height(),
    );
    for y in 0..height {
        for x in 0..width {
            let px = roi.x + x as u32;
            let py = roi.y + y as u32;
            if !contains(text_extent, px, py) && !panel.is_some_and(|panel| contains(panel, px, py))
            {
                interior[y * width + x] = false;
            }
        }
    }
    // Cutting the gutter can disconnect paper reached through that gutter.
    // Retain only the component still attached to this dialogue's seed.
    let mut connected = vec![false; interior.len()];
    queue.clear();
    if interior[seed] {
        connected[seed] = true;
        queue.push(seed);
    }
    head = 0;
    while head < queue.len() {
        let current = queue[head];
        head += 1;
        for next in neighbors(current, width, height).into_iter().flatten() {
            if interior[next] && !connected[next] {
                connected[next] = true;
                queue.push(next);
            }
        }
    }
    interior = connected;
    // Preserve the bounded physical paper only when a layout partition actually
    // cuts it. The extra raster is allocated lazily, once per affected balloon.
    let white_paper = background.into_iter().all(|c| c >= 225);
    if white_paper {
        // A white island inside a letter must not become the block's paper.
        // Use physical paper before layout partitioning, weighted by word area
        // so isolated OCR specks do not discard a supported balloon.
        let (supported, total) =
            block
                .words
                .iter()
                .fold((0_u64, 0_u64), |(supported, total), word| {
                    let x = word.bounds.x.saturating_add(word.bounds.width / 2);
                    let y = word.bounds.y.saturating_add(word.bounds.height / 2);
                    let area = u64::from(word.bounds.width) * u64::from(word.bounds.height);
                    let inside = contains(roi, x, y)
                        && interior[(y - roi.y) as usize * width + (x - roi.x) as usize];
                    (supported + if inside { area } else { 0 }, total + area)
                });
        if supported * 2 < total {
            return Bubble {
                bounds,
                interior: Vec::new(),
                glyphs,
                erase: Vec::new(),
                background,
                background_model: None,
                background_repair: None,
                background_issue: Some(
                    "located paper does not support most of the recognized lettering".into(),
                ),
            };
        }
    }
    let mut unpartitioned_paper = None;
    // Divide touching balloons after detecting openings, so neighboring text
    // does not hide a connection between this balloon and a panel gutter.
    let mut partitioned = false;
    if partition.multiple {
        // The last hierarchy node is a leaf. Reuse each pixel's nearest leaf
        // as a valid upper bound for the next query in the scanline.
        let mut nearest_anchor = partition.nodes.len() - 1;
        for y in 0..height {
            for x in 0..width {
                if !interior[y * width + x] {
                    continue;
                }
                let px = roi.x + x as u32;
                let py = roi.y + y as u32;
                if partition.owner(px, py, &mut nearest_anchor) != block.id {
                    partitioned = true;
                    if white_paper && unpartitioned_paper.is_none() {
                        unpartitioned_paper = Some(interior.clone());
                    }
                    interior[y * width + x] = false;
                }
            }
        }
    }
    // Keep glyph rasterization away from the balloon outline.
    let edge = distance_transform(&interior, width, height, false);
    for (inside, distance) in interior.iter_mut().zip(edge) {
        *inside &= distance > 2;
    }
    if partitioned {
        // A leftover corner without a source word is not a dialogue body.
        // Reuse the flood buffers to keep only components with word anchors.
        core.fill(false);
        queue.clear();
        for word in &block.words {
            let x = word.bounds.x.saturating_add(word.bounds.width / 2);
            let y = word.bounds.y.saturating_add(word.bounds.height / 2);
            if contains(roi, x, y) {
                let index = (y - roi.y) as usize * width + (x - roi.x) as usize;
                if interior[index] && !core[index] {
                    core[index] = true;
                    queue.push(index);
                }
            }
        }
        head = 0;
        while head < queue.len() {
            let current = queue[head];
            head += 1;
            for next in neighbors(current, width, height).into_iter().flatten() {
                if interior[next] && !core[next] {
                    core[next] = true;
                    queue.push(next);
                }
            }
        }
        interior = core;
    }
    for (erase, inside) in erase_mask.iter_mut().zip(&interior) {
        *erase |= *inside;
    }
    if let Some(paper) = unpartitioned_paper {
        // A layout boundary is not a physical ink edge. Complete the paper
        // immediately around measured words even when a competing block owns
        // that layout area. Keep the same two-pixel protection around actual
        // balloon outlines and unassigned ink holes. The fixed three-pixel
        // raster margin covers observed word-box antialias/JPEG edges without
        // growing a font-sized rectangle or filling unknown neighboring words.
        let edge = distance_transform(&paper, width, height, false);
        for word in &block.words {
            let support = expand(word.bounds, 3, 3, image.width(), image.height());
            for y in support.y.max(roi.y)..support.bottom().min(roi.bottom()) {
                for x in support.x.max(roi.x)..support.right().min(roi.right()) {
                    let index = (y - roi.y) as usize * width + (x - roi.x) as usize;
                    erase_mask[index] |= paper[index] && edge[index] > 2;
                }
            }
        }
    }
    let interior = raster_to_spans(&interior, roi);
    let balloon_bounds = span_bounds(&interior).unwrap_or(bounds);
    Bubble {
        bounds: balloon_bounds,
        interior,
        glyphs,
        erase: raster_to_spans(&erase_mask, roi),
        background,
        background_model: None,
        background_repair: None,
        background_issue: None,
    }
}

#[cfg(test)]
mod hinted_bubble_tests {
    use super::*;
    use crate::Word;

    #[test]
    fn detected_bubble_bounds_expand_the_search_for_small_text() {
        let mut image = RgbImage::from_pixel(200, 180, image::Rgb([255; 3]));
        for x in 20..180 {
            image.put_pixel(x, 20, image::Rgb([0; 3]));
            image.put_pixel(x, 160, image::Rgb([0; 3]));
        }
        for y in 20..=160 {
            image.put_pixel(20, y, image::Rgb([0; 3]));
            image.put_pixel(179, y, image::Rgb([0; 3]));
        }
        for x in [92, 99, 106] {
            for y in 88..92 {
                for px in x..x + 4 {
                    image.put_pixel(px, y, image::Rgb([0; 3]));
                }
            }
        }
        let bounds = Rect {
            x: 92,
            y: 88,
            width: 18,
            height: 4,
        };
        let block = TextBlock {
            id: 0,
            bounds,
            text: "...".into(),
            words: vec![Word {
                text: "...".into(),
                bounds,
                confidence: 0.0,
                line: 0,
            }],
        };
        let partition = TextPartition::new(std::slice::from_ref(&block));
        let hint = Rect {
            x: 20,
            y: 20,
            width: 160,
            height: 141,
        };
        let panel = Rect {
            x: 0,
            y: 0,
            width: image.width(),
            height: image.height(),
        };
        let bubble = locate(&image, &block, &partition, Some(panel), Some(hint));
        assert!(
            bubble.bounds.width > 120 && bubble.bounds.height > 100,
            "{:?}",
            bubble.bounds
        );
        assert_ne!(bubble.glyphs, [] as [crate::Span; 0]);
    }
}

/// One page-wide hierarchy of text anchors, shared by all balloon floods.
struct TextPartition {
    nodes: Vec<AnchorNode>,
    multiple: bool,
}

struct AnchorNode {
    bounds: Rect,
    owner: u32,
    children: Option<[usize; 2]>,
}

impl TextPartition {
    fn new(blocks: &[TextBlock]) -> Self {
        let mut anchors = Vec::new();
        for block in blocks {
            // Overlapping outer rectangles include empty corners. Use the
            // actual word extents where these rectangles cannot decide ownership.
            let overlaps = blocks.iter().any(|other| {
                other.id != block.id
                    && block.bounds.x < other.bounds.right()
                    && other.bounds.x < block.bounds.right()
                    && block.bounds.y < other.bounds.bottom()
                    && other.bounds.y < block.bounds.bottom()
            });
            if overlaps && !block.words.is_empty() {
                anchors.extend(block.words.iter().map(|w| (w.bounds, block.id)));
            } else {
                anchors.push((block.bounds, block.id));
            }
        }
        // Identical anchors share the deterministic lowest-ID owner.
        anchors.sort_unstable_by_key(|&(r, id)| (r.x, r.y, r.width, r.height, id));
        anchors.dedup_by(|a, b| a.0 == b.0);
        let mut index = Self {
            nodes: Vec::with_capacity(anchors.len().saturating_mul(2).saturating_sub(1)),
            multiple: blocks.len() > 1,
        };
        if !anchors.is_empty() {
            index.build(&mut anchors);
        }
        index
    }

    fn build(&mut self, anchors: &mut [(Rect, u32)]) -> usize {
        let bounds = anchors.iter().map(|a| a.0).reduce(Rect::union).unwrap();
        let index = self.nodes.len();
        self.nodes.push(AnchorNode {
            bounds,
            owner: anchors.iter().map(|a| a.1).min().unwrap(),
            children: None,
        });
        if anchors.len() > 1 {
            let middle = anchors.len() / 2;
            anchors.select_nth_unstable_by_key(middle, |(r, _)| {
                if bounds.width >= bounds.height {
                    u64::from(r.x) * 2 + u64::from(r.width)
                } else {
                    u64::from(r.y) * 2 + u64::from(r.height)
                }
            });
            let (left, right) = anchors.split_at_mut(middle);
            let children = [self.build(left), self.build(right)];
            self.nodes[index].children = Some(children);
        }
        index
    }

    fn owner(&self, x: u32, y: u32, hint: &mut usize) -> u32 {
        let node = &self.nodes[*hint];
        let best = (distance_to_rect(node.bounds, x, y), node.owner, *hint);
        let best = self.nearest(0, x, y, best);
        *hint = best.2;
        best.1
    }

    fn nearest(
        &self,
        index: usize,
        x: u32,
        y: u32,
        mut best: (u64, u32, usize),
    ) -> (u64, u32, usize) {
        let node = &self.nodes[index];
        let Some([a, b]) = node.children else {
            let candidate = (distance_to_rect(node.bounds, x, y), node.owner);
            return if candidate < (best.0, best.1) {
                (candidate.0, candidate.1, index)
            } else {
                best
            };
        };
        let a_distance = (
            distance_to_rect(self.nodes[a].bounds, x, y),
            self.nodes[a].owner,
        );
        let b_distance = (
            distance_to_rect(self.nodes[b].bounds, x, y),
            self.nodes[b].owner,
        );
        let children = if a_distance <= b_distance {
            [(a, a_distance), (b, b_distance)]
        } else {
            [(b, b_distance), (a, a_distance)]
        };
        for (child, lower_bound) in children {
            if lower_bound < (best.0, best.1) {
                best = self.nearest(child, x, y, best);
            }
        }
        best
    }
}

fn distance_to_rect(rect: Rect, x: u32, y: u32) -> u64 {
    let dx = if x < rect.x {
        rect.x - x
    } else {
        x.saturating_sub(rect.right())
    };
    let dy = if y < rect.y {
        rect.y - y
    } else {
        y.saturating_sub(rect.bottom())
    };
    u64::from(dx).pow(2) + u64::from(dy).pow(2)
}

fn glyph_mask(
    image: &RgbImage,
    block: &TextBlock,
    roi: Rect,
    ink: &[bool],
    background: [u8; 3],
    line_height: u32,
) -> Vec<bool> {
    let width = roi.width as usize;
    let height = roi.height as usize;
    let mut seen = vec![false; ink.len()];
    let mut mask = vec![false; ink.len()];
    let mut component = Vec::new();
    let anchors: Vec<_> = block
        .words
        .iter()
        .map(|word| {
            expand(
                word.bounds,
                line_height / 2,
                line_height / 4,
                image.width(),
                image.height(),
            )
        })
        .collect();
    let max_word_width = block
        .words
        .iter()
        .map(|word| word.bounds.width)
        .max()
        .unwrap_or(0);
    let measured: Vec<_> = block
        .words
        .iter()
        .map(|word| expand(word.bounds, 3, 3, image.width(), image.height()))
        .collect();
    for start in 0..ink.len() {
        if !ink[start] || seen[start] {
            continue;
        }
        component.clear();
        component.push(start);
        seen[start] = true;
        let mut head = 0;
        let mut left = width;
        let mut right = 0;
        let mut top = height;
        let mut bottom = 0;
        let mut anchored = false;
        while head < component.len() {
            let index = component[head];
            head += 1;
            let x = index % width;
            let y = index / width;
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
            anchored = anchored
                || anchors
                    .iter()
                    .any(|&bounds| contains(bounds, roi.x + x as u32, roi.y + y as u32));
            for next in neighbors(index, width, height).into_iter().flatten() {
                if ink[next] && !seen[next] {
                    seen[next] = true;
                    component.push(next);
                }
            }
        }
        let single_line = (right - left) as u32 <= max_word_width.saturating_add(4)
            && (bottom - top) as u32 <= line_height.saturating_mul(3) / 2 + 4;
        let measured_component = anchored
            && !single_line
            && component.iter().all(|&index| {
                measured.iter().any(|&bounds| {
                    contains(
                        bounds,
                        roi.x + (index % width) as u32,
                        roi.y + (index / width) as u32,
                    )
                })
            });
        // Large initials and letters touching across lines can exceed the
        // median height. Their full ink must belong to measured words;
        // a stroke continuing into the illustration remains outside the mask.
        if anchored
            && left > 0
            && top > 0
            && right + 1 < width
            && bottom + 1 < height
            && (single_line || measured_component)
        {
            for &index in &component {
                mask[index] = true;
            }
        }
    }
    // Include the lighter antialias fringe, retaining nearby paper pixels.
    let core = mask.clone();
    for index in 0..mask.len() {
        if core[index] {
            continue;
        }
        let x = index % width;
        let y = index / width;
        if color_distance(
            image.get_pixel(roi.x + x as u32, roi.y + y as u32).0,
            background,
        ) > 6
            && neighbors(index, width, height)
                .into_iter()
                .flatten()
                .any(|next| core[next])
        {
            mask[index] = true;
        }
    }
    recover_chromatic_ink(image, block, roi, background, &core, &mut mask);
    mask
}

fn distance_transform(mask: &[bool], width: usize, height: usize, to_true: bool) -> Vec<u32> {
    let infinity = (width + height + 1).min(u32::MAX as usize) as u32;
    let mut distance = vec![infinity; mask.len()];
    for y in 0..height {
        for x in 0..width {
            let index = y * width + x;
            if mask[index] == to_true {
                distance[index] = 0;
                continue;
            }
            if !to_true && (x == 0 || y == 0 || x + 1 == width || y + 1 == height) {
                distance[index] = 1;
            }
            if x > 0 {
                distance[index] = distance[index].min(distance[index - 1] + 1);
            }
            if y > 0 {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    distance[index] = distance[index].min(distance[(y - 1) * width + nx] + 1);
                }
            }
        }
    }
    for y in (0..height).rev() {
        for x in (0..width).rev() {
            let index = y * width + x;
            if x + 1 < width {
                distance[index] = distance[index].min(distance[index + 1] + 1);
            }
            if y + 1 < height {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    distance[index] = distance[index].min(distance[(y + 1) * width + nx] + 1);
                }
            }
        }
    }
    distance
}

#[cfg(test)]
mod location_tests;
