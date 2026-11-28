//! Shape bands and placement derived from the bubble’s scanline spans.

use crate::{Bubble, Rect, Span};

use super::layout_result::LayoutError;

pub(super) struct Shape {
    pub(super) bounds: Rect,
    spans: Vec<(u32, u32)>,
    offsets: Vec<usize>,
    pub(super) covered: u64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Placement {
    pub(super) center: [f64; 2],
    pub(super) body_center: [f64; 2],
    pub(super) aspect: f64,
}

#[derive(Default)]
struct Moments {
    weight: f64,
    first: [f64; 2],
    second: [f64; 2],
    source_overlap: f64,
}

impl Moments {
    fn center(&self) -> [f64; 2] {
        self.first.map(|sum| sum / self.weight)
    }
}

impl Shape {
    pub(super) fn new(bubble: &Bubble) -> Result<Self, LayoutError> {
        let bounds = bubble.bounds;
        if bounds.width == 0 || bounds.height == 0 || bubble.interior.is_empty() {
            return Err(LayoutError::InvalidShape);
        }
        let mut raw = Vec::with_capacity(bubble.interior.len());
        for &Span { y, start, end } in &bubble.interior {
            if start >= end
                || start < bounds.x
                || end > bounds.right()
                || y < bounds.y
                || y >= bounds.bottom()
            {
                return Err(LayoutError::InvalidShape);
            }
            raw.push((y, start, end));
        }
        raw.sort_unstable();
        let height = bounds.height as usize;
        let mut spans: Vec<(u32, u32)> = Vec::with_capacity(raw.len());
        let mut offsets = vec![0usize; height + 1];
        let mut covered = 0u64;
        let mut idx = 0;
        for (row, offset) in offsets.iter_mut().enumerate().take(height) {
            let y = bounds.y + row as u32;
            *offset = spans.len();
            let row_start = spans.len();
            while idx < raw.len() && raw[idx].0 == y {
                let (_, start, end) = raw[idx];
                if spans.len() > row_start && start <= spans[spans.len() - 1].1 {
                    let last = spans.last_mut().expect("row has at least one span");
                    if end > last.1 {
                        covered += u64::from(end - last.1);
                        last.1 = end;
                    }
                } else {
                    covered += u64::from(end - start);
                    spans.push((start, end));
                }
                idx += 1;
            }
        }
        offsets[height] = spans.len();
        Ok(Self {
            bounds,
            spans,
            offsets,
            covered,
        })
    }

    #[inline]
    pub(super) fn row(&self, y: u32) -> &[(u32, u32)] {
        if y < self.bounds.y || y >= self.bounds.bottom() {
            return &[];
        }
        let row = (y - self.bounds.y) as usize;
        &self.spans[self.offsets[row]..self.offsets[row + 1]]
    }

    pub(super) fn bbox_placement(&self) -> Placement {
        let center = [
            f64::from(self.bounds.x) + f64::from(self.bounds.width) / 2.0,
            f64::from(self.bounds.y) + f64::from(self.bounds.height) / 2.0,
        ];
        Placement {
            center,
            body_center: center,
            aspect: f64::from(self.bounds.width) / f64::from(self.bounds.height),
        }
    }

    /// Clearance-weighted moments describe the thick body without letting a
    /// narrow tail move its center. Separated cores select the lobe containing
    /// the original text, rather than averaging across a connecting neck.
    fn body_placement(&self, source: Option<Rect>) -> Placement {
        let mut placement = self.bbox_placement();
        let width = self.bounds.width as usize;
        let height = self.bounds.height as usize;
        let Some(area) = width.checked_mul(height) else {
            return placement;
        };
        let mut distance = Vec::<u32>::new();
        if distance.try_reserve_exact(area).is_err() {
            return placement;
        }
        distance.resize(area, 0);
        for row_idx in 0..height {
            let row = row_idx * width;
            for &(left, right) in &self.spans[self.offsets[row_idx]..self.offsets[row_idx + 1]] {
                distance
                    [row + (left - self.bounds.x) as usize..row + (right - self.bounds.x) as usize]
                    .fill(u32::MAX / 2);
            }
        }
        // Two passes compute city-block distance to the exterior, including holes.
        for y in 0..height {
            for x in 0..width {
                let index = y * width + x;
                if distance[index] > 0 {
                    let left = if x == 0 { 0 } else { distance[index - 1] };
                    let top = if y == 0 { 0 } else { distance[index - width] };
                    distance[index] = distance[index].min(left.min(top) + 1);
                }
            }
        }
        for y in (0..height).rev() {
            for x in (0..width).rev() {
                let index = y * width + x;
                if distance[index] > 0 {
                    let right = if x + 1 == width {
                        0
                    } else {
                        distance[index + 1]
                    };
                    let bottom = if y + 1 == height {
                        0
                    } else {
                        distance[index + width]
                    };
                    distance[index] = distance[index].min(right.min(bottom) + 1);
                }
            }
        }
        let core_depth = (distance.iter().copied().max().unwrap_or(1) / 3).max(1);
        let mut components = Vec::new();
        let mut queue = Vec::new();
        for index in 0..area {
            if distance[index] < core_depth {
                continue;
            }
            let mut moments = Moments::default();
            queue.push((index, distance[index]));
            distance[index] = 0;
            while let Some((index, clearance)) = queue.pop() {
                let x = index % width;
                let y = index / width;
                let point = [x as f64 + 0.5, y as f64 + 0.5];
                let weight = f64::from(clearance).powi(2);
                moments.weight += weight;
                for (axis, coordinate) in point.into_iter().enumerate() {
                    moments.first[axis] += weight * coordinate;
                    moments.second[axis] += weight * coordinate * coordinate;
                }
                if source.is_some_and(|bounds| {
                    let x = self.bounds.x + x as u32;
                    let y = self.bounds.y + y as u32;
                    x >= bounds.x && x < bounds.right() && y >= bounds.y && y < bounds.bottom()
                }) {
                    moments.source_overlap += weight;
                }
                let neighbors = [
                    (x > 0).then(|| index - 1),
                    (x + 1 < width).then_some(index + 1),
                    (y > 0).then(|| index - width),
                    (y + 1 < height).then_some(index + width),
                ];
                for next in neighbors.into_iter().flatten() {
                    if distance[next] >= core_depth {
                        queue.push((next, distance[next]));
                        distance[next] = 0;
                    }
                }
            }
            components.push(moments);
        }
        let Some(body) = components.into_iter().max_by(|a, b| {
            a.source_overlap
                .total_cmp(&b.source_overlap)
                .then(a.weight.total_cmp(&b.weight))
        }) else {
            return placement;
        };
        let center = body.center();
        let variance =
            [0, 1].map(|axis| (body.second[axis] / body.weight - center[axis].powi(2)).max(1.0));
        placement.center = [
            f64::from(self.bounds.x) + center[0],
            f64::from(self.bounds.y) + center[1],
        ];
        placement.body_center = placement.center;
        placement.aspect = (variance[0] / variance[1]).sqrt().clamp(0.25, 4.0);
        placement
    }

    pub(super) fn placement(&self, source: Option<Rect>) -> Placement {
        let mut placement = self.body_placement(source);
        if let Some(source) = source.filter(|source| source.width > 0 && source.height > 0) {
            // A long straight cut near an OCR edge suggests an open side. This
            // is only a bounded hint: opposite flat sides cancel, so a boxed
            // caption or reliable closed body does not inherit OCR misalignment.
            let row_width = |y| {
                self.row(y)
                    .iter()
                    .map(|&(left, right)| right - left)
                    .sum::<u32>()
            };
            let mut left_touch = 0usize;
            let mut right_touch = 0usize;
            for row_idx in 0..self.bounds.height as usize {
                let spans = &self.spans[self.offsets[row_idx]..self.offsets[row_idx + 1]];
                if spans
                    .first()
                    .is_some_and(|&(left, _)| left == self.bounds.x)
                {
                    left_touch += 1;
                }
                if spans
                    .last()
                    .is_some_and(|&(_, right)| right == self.bounds.right())
                {
                    right_touch += 1;
                }
            }
            let coverage = [
                left_touch as f64 / f64::from(self.bounds.height),
                right_touch as f64 / f64::from(self.bounds.height),
                f64::from(row_width(self.bounds.y)) / f64::from(self.bounds.width),
                f64::from(row_width(self.bounds.bottom() - 1)) / f64::from(self.bounds.width),
            ];
            let gaps = [
                source.x.abs_diff(self.bounds.x),
                source.right().abs_diff(self.bounds.right()),
                source.y.abs_diff(self.bounds.y),
                source.bottom().abs_diff(self.bounds.bottom()),
            ];
            let source_center = [
                f64::from(source.x) + f64::from(source.width) / 2.0,
                f64::from(source.y) + f64::from(source.height) / 2.0,
            ];
            for (axis, source_center) in source_center.into_iter().enumerate() {
                let extent = f64::from(if axis == 0 {
                    self.bounds.width
                } else {
                    self.bounds.height
                });
                let source_extent = f64::from(if axis == 0 {
                    source.width
                } else {
                    source.height
                });
                let flatness = |side: usize| ((coverage[side] - 0.45) / 0.35).clamp(0.0, 1.0);
                let direction = flatness(axis * 2 + 1) - flatness(axis * 2);
                let side = axis * 2 + usize::from(direction > 0.0);
                let proximity =
                    (1.0 - f64::from(gaps[side]) / (source_extent * 0.2).max(3.0)).clamp(0.0, 1.0);
                let delta = source_center - placement.center[axis];
                if delta * direction > 0.0 {
                    placement.center[axis] += 0.8
                        * direction.abs()
                        * proximity
                        * delta.clamp(-extent * 0.2, extent * 0.2);
                }
            }
        }
        placement
    }

    #[cfg(test)]
    pub(super) fn band(
        &self,
        top: u32,
        height: u32,
        padding: u32,
        center: f64,
    ) -> Option<(u32, u32)> {
        let mut common = Vec::new();
        let mut intersection = Vec::new();
        self.band_into(top, height, padding, center, &mut common, &mut intersection)
    }

    pub(super) fn band_into(
        &self,
        top: u32,
        height: u32,
        padding: u32,
        center: f64,
        common: &mut Vec<(u32, u32)>,
        intersection: &mut Vec<(u32, u32)>,
    ) -> Option<(u32, u32)> {
        let first = top.checked_sub(padding)?;
        let end = top.checked_add(height)?.checked_add(padding)?;
        if first < self.bounds.y || end > self.bounds.bottom() {
            return None;
        }
        common.clear();
        common.push((self.bounds.x, self.bounds.right()));
        let start_row = (first - self.bounds.y) as usize;
        let end_row = (end - self.bounds.y) as usize;
        for row_idx in start_row..end_row {
            let spans = &self.spans[self.offsets[row_idx]..self.offsets[row_idx + 1]];
            if spans.is_empty() {
                return None;
            }
            if common.len() == 1 && spans.len() == 1 {
                let left = common[0].0.max(spans[0].0);
                let right = common[0].1.min(spans[0].1);
                if left >= right {
                    return None;
                }
                common[0] = (left, right);
                continue;
            }
            intersection.clear();
            let mut a = 0;
            let mut b = 0;
            while a < common.len() && b < spans.len() {
                let left = common[a].0.max(spans[b].0);
                let right = common[a].1.min(spans[b].1);
                if left < right {
                    intersection.push((left, right));
                }
                if common[a].1 < spans[b].1 {
                    a += 1;
                } else {
                    b += 1;
                }
            }
            if intersection.is_empty() {
                return None;
            }
            std::mem::swap(common, intersection);
        }
        common
            .iter()
            .copied()
            .filter_map(|(left, right)| {
                let left = left.checked_add(padding)?;
                let right = right.checked_sub(padding)?;
                (left < right).then_some((left, right))
            })
            .min_by(|&(a, b), &(c, d)| {
                let distance =
                    |left, right| (center - center.clamp(f64::from(left), f64::from(right))).abs();
                distance(a, b)
                    .total_cmp(&distance(c, d))
                    .then((d - c).cmp(&(b - a)))
            })
    }
}
