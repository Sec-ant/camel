//! Scanline operations, raster conversion, and pixel-edge contours.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
};

use crate::{Rect, Span};

/// Sorts spans by `(y, start)` and merges overlapping or touching runs on the same row.
pub(super) fn sort_and_merge_spans(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_unstable_by_key(|span| (span.y, span.start));
    let mut merged: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        match merged.last_mut() {
            Some(last) if last.y == span.y && last.end >= span.start => {
                last.end = last.end.max(span.end);
            }
            _ => merged.push(span),
        }
    }
    merged
}

/// Converts a row-major boolean raster over `domain` into sorted scanline [`Span`]s.
pub(super) fn raster_to_spans(mask: &[bool], domain: Rect) -> Vec<Span> {
    let width = domain.width as usize;
    let height = domain.height as usize;
    let mut spans = Vec::new();
    for y in 0..height {
        let row = &mask[y * width..(y + 1) * width];
        let mut x = 0;
        while x < width {
            if !row[x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && row[x] {
                x += 1;
            }
            spans.push(Span {
                y: domain.y + y as u32,
                start: domain.x + start as u32,
                end: domain.x + x as u32,
            });
        }
    }
    spans
}

/// Smallest rectangle containing every span, or `None` for an empty mask.
#[must_use]
pub fn span_bounds(spans: &[Span]) -> Option<Rect> {
    let left = spans.iter().map(|span| span.start).min()?;
    let right = spans.iter().map(|span| span.end).max()?;
    let top = spans.iter().map(|span| span.y).min()?;
    let bottom = spans.iter().map(|span| span.y).max()?.checked_add(1)?;
    Some(Rect {
        x: left,
        y: top,
        width: right.checked_sub(left)?,
        height: bottom - top,
    })
}

fn is_sorted_by_pos(spans: &[Span]) -> bool {
    spans
        .windows(2)
        .all(|pair| (pair[0].y, pair[0].start) <= (pair[1].y, pair[1].start))
}

fn is_sorted_disjoint(spans: &[Span]) -> bool {
    spans.windows(2).all(|pair| {
        pair[0].y < pair[1].y || (pair[0].y == pair[1].y && pair[0].end < pair[1].start)
    })
}

fn sorted_spans(spans: &[Span]) -> Cow<'_, [Span]> {
    if is_sorted_by_pos(spans) {
        Cow::Borrowed(spans)
    } else {
        let mut owned = spans.to_vec();
        owned.sort_unstable_by_key(|span| (span.y, span.start));
        Cow::Owned(owned)
    }
}

fn sorted_merged_spans(spans: &[Span]) -> Cow<'_, [Span]> {
    if is_sorted_disjoint(spans) {
        return Cow::Borrowed(spans);
    }
    let mut owned = spans.to_vec();
    owned.sort_unstable_by_key(|span| (span.y, span.start));
    let mut merged: Vec<Span> = Vec::with_capacity(owned.len());
    for span in owned {
        if span.start >= span.end {
            continue;
        }
        match merged.last_mut() {
            Some(last) if last.y == span.y && last.end >= span.start => {
                last.end = last.end.max(span.end);
            }
            _ => merged.push(span),
        }
    }
    Cow::Owned(merged)
}

/// Separable $O(W \cdot H)$ square box dilation of radius `radius`.
pub(super) fn dilate_mask(mask: &[bool], width: usize, height: usize, radius: usize) -> Vec<bool> {
    if width == 0 || height == 0 || radius == 0 {
        return mask.to_vec();
    }
    let mut horiz = vec![false; width * height];
    let init_x = radius.min(width - 1);
    for y in 0..height {
        let row = y * width;
        let mut active = 0usize;
        for x in 0..=init_x {
            active += usize::from(mask[row + x]);
        }
        for x in 0..width {
            horiz[row + x] = active > 0;
            if x >= radius {
                active -= usize::from(mask[row + x - radius]);
            }
            if x + radius + 1 < width {
                active += usize::from(mask[row + x + radius + 1]);
            }
        }
    }
    let mut out = vec![false; width * height];
    let mut col_counts = vec![0usize; width];
    let init_y = radius.min(height - 1);
    for yy in 0..=init_y {
        let row = &horiz[yy * width..(yy + 1) * width];
        for (count, &flag) in col_counts.iter_mut().zip(row) {
            *count += usize::from(flag);
        }
    }
    for y in 0..height {
        let dst = &mut out[y * width..(y + 1) * width];
        for (cell, &count) in dst.iter_mut().zip(&col_counts) {
            *cell = count > 0;
        }
        if y >= radius {
            let leaving = &horiz[(y - radius) * width..(y - radius + 1) * width];
            for (count, &flag) in col_counts.iter_mut().zip(leaving) {
                *count -= usize::from(flag);
            }
        }
        if y + radius + 1 < height {
            let entering = &horiz[(y + radius + 1) * width..(y + radius + 2) * width];
            for (count, &flag) in col_counts.iter_mut().zip(entering) {
                *count += usize::from(flag);
            }
        }
    }
    out
}

/// Removes every pixel covered by `blocked` from `spans`.
#[must_use]
pub fn subtract(spans: &[Span], blocked: &[Span]) -> Vec<Span> {
    if spans.is_empty() || blocked.is_empty() {
        return spans.to_vec();
    }
    let blocked = sorted_merged_spans(blocked);
    let mut out = Vec::with_capacity(spans.len());
    let sorted_input = is_sorted_by_pos(spans);
    let mut row_start = 0usize;
    let mut last_y = None;
    for span in spans {
        if span.start >= span.end {
            continue;
        }
        if sorted_input {
            if last_y != Some(span.y) {
                while row_start < blocked.len() && blocked[row_start].y < span.y {
                    row_start += 1;
                }
                last_y = Some(span.y);
            }
        } else {
            row_start = blocked.partition_point(|block| block.y < span.y);
        }
        let mut cursor = span.start;
        let mut j = row_start;
        while j < blocked.len() && blocked[j].y == span.y {
            let block = blocked[j];
            j += 1;
            if block.end <= cursor {
                continue;
            }
            if block.start >= span.end {
                break;
            }
            if block.start > cursor {
                out.push(Span {
                    y: span.y,
                    start: cursor,
                    end: block.start,
                });
            }
            cursor = block.end;
            if cursor >= span.end {
                break;
            }
        }
        if cursor < span.end {
            out.push(Span {
                y: span.y,
                start: cursor,
                end: span.end,
            });
        }
    }
    out
}

/// True when two masks share at least one pixel.
#[must_use]
pub fn overlaps(a: &[Span], b: &[Span]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let a = sorted_spans(a);
    let b = sorted_spans(b);
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.len() && j < b.len() {
        let left = a[i];
        let right = b[j];
        if left.start >= left.end {
            i += 1;
        } else if right.start >= right.end {
            j += 1;
        } else if left.y < right.y {
            i += 1;
        } else if right.y < left.y {
            j += 1;
        } else if left.end <= right.start {
            i += 1;
        } else if right.end <= left.start {
            j += 1;
        } else {
            return true;
        }
    }
    false
}

/// Traces closed pixel-edge polygons, including holes and disjoint interiors.
///
/// Outer paths run clockwise in image coordinates; hole paths run counterclockwise.
/// Empty spans and rows without a representable exclusive bottom edge are skipped.
///
/// # Panics
///
/// Panics only if the traced span edges fail to form closed paths, which
/// cannot happen for any set of spans.
#[must_use]
pub fn contours(spans: &[Span]) -> Vec<Vec<[u32; 2]>> {
    let mut rows: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    for span in spans {
        if span.start < span.end && span.y < u32::MAX {
            rows.entry(span.y).or_default().push((span.start, span.end));
        }
    }
    for runs in rows.values_mut() {
        runs.sort_unstable();
        let mut count = 0;
        for index in 0..runs.len() {
            let (start, end) = runs[index];
            if count > 0 && start <= runs[count - 1].1 {
                runs[count - 1].1 = runs[count - 1].1.max(end);
            } else {
                runs[count] = (start, end);
                count += 1;
            }
        }
        runs.truncate(count);
    }
    let mut edges = Vec::new();
    for (&y, runs) in &rows {
        let next_y = y + 1;
        let above = y.checked_sub(1).and_then(|y| rows.get(&y));
        let below = rows.get(&next_y);
        exposed_edges(runs, above.map_or(&[], Vec::as_slice), |start, end| {
            edges.push(([start, y], [end, y]));
        });
        exposed_edges(runs, below.map_or(&[], Vec::as_slice), |start, end| {
            edges.push(([end, next_y], [start, next_y]));
        });
        for &(start, end) in runs {
            edges.push(([start, next_y], [start, y]));
            edges.push(([end, y], [end, next_y]));
        }
    }
    let mut outgoing: HashMap<[u32; 2], Vec<usize>> = HashMap::new();
    for (index, &(start, _)) in edges.iter().enumerate() {
        outgoing.entry(start).or_default().push(index);
    }
    let mut used = vec![false; edges.len()];
    let mut polygons = Vec::new();
    for first in 0..edges.len() {
        if used[first] {
            continue;
        }
        let mut path = vec![edges[first].0];
        let mut current = first;
        loop {
            used[current] = true;
            let (start, end) = edges[current];
            path.push(end);
            if end == path[0] {
                break;
            }
            let incoming = edge_direction(start, end);
            // Keep diagonally touching components separate by turning right first.
            current = outgoing[&end]
                .iter()
                .copied()
                .filter(|&next| !used[next])
                .min_by_key(|&next| {
                    let turn = (edge_direction(edges[next].0, edges[next].1) + 4 - incoming) % 4;
                    match turn {
                        1 => 0,
                        0 => 1,
                        3 => 2,
                        _ => 3,
                    }
                })
                .expect("pixel boundaries form closed paths");
        }
        path.pop();
        let mut simplified = Vec::new();
        for index in 0..path.len() {
            let previous = path[(index + path.len() - 1) % path.len()];
            let current = path[index];
            let next = path[(index + 1) % path.len()];
            if !(previous[0] == current[0] && current[0] == next[0]
                || previous[1] == current[1] && current[1] == next[1])
            {
                simplified.push(current);
            }
        }
        simplified.push(simplified[0]);
        polygons.push(simplified);
    }
    polygons
}

fn exposed_edges(runs: &[(u32, u32)], neighbors: &[(u32, u32)], mut emit: impl FnMut(u32, u32)) {
    let mut first = 0;
    for &(start, end) in runs {
        while first < neighbors.len() && neighbors[first].1 <= start {
            first += 1;
        }
        let mut cursor = start;
        for &(left, right) in &neighbors[first..] {
            if left >= end {
                break;
            }
            if cursor < left {
                emit(cursor, left.min(end));
            }
            cursor = cursor.max(right).min(end);
            if cursor == end {
                break;
            }
        }
        if cursor < end {
            emit(cursor, end);
        }
    }
}

fn edge_direction(start: [u32; 2], end: [u32; 2]) -> u8 {
    if end[0] > start[0] {
        0
    } else if end[1] > start[1] {
        1
    } else if end[0] < start[0] {
        2
    } else {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polygon_area(path: &[[u32; 2]]) -> i64 {
        path.windows(2)
            .map(|edge| {
                i64::from(edge[0][0]) * i64::from(edge[1][1])
                    - i64::from(edge[1][0]) * i64::from(edge[0][1])
            })
            .sum::<i64>()
            / 2
    }

    #[test]
    fn rectangle_contour_uses_exclusive_edges_and_simplifies_straight_runs() {
        let paths = contours(&[
            Span {
                y: 3,
                start: 2,
                end: 7,
            },
            Span {
                y: 4,
                start: 2,
                end: 7,
            },
        ]);
        assert_eq!(paths, vec![vec![[2, 3], [7, 3], [7, 5], [2, 5], [2, 3]]]);
    }

    #[test]
    fn concave_contour_keeps_the_inward_corner() {
        let paths = contours(&[
            Span {
                y: 2,
                start: 1,
                end: 3,
            },
            Span {
                y: 3,
                start: 1,
                end: 2,
            },
        ]);
        assert_eq!(
            paths,
            vec![vec![[1, 2], [3, 2], [3, 3], [2, 3], [2, 4], [1, 4], [1, 2]]]
        );
    }

    #[test]
    fn hole_contour_has_opposite_winding() {
        let paths = contours(&[
            Span {
                y: 0,
                start: 0,
                end: 3,
            },
            Span {
                y: 1,
                start: 0,
                end: 1,
            },
            Span {
                y: 1,
                start: 2,
                end: 3,
            },
            Span {
                y: 2,
                start: 0,
                end: 3,
            },
        ]);
        assert_eq!(paths.len(), 2);
        assert_eq!(
            paths
                .iter()
                .map(|path| polygon_area(path))
                .collect::<Vec<_>>(),
            vec![9, -1]
        );
        assert!(paths.iter().all(|path| path.first() == path.last()));
    }

    #[test]
    fn disjoint_and_diagonally_touching_components_have_separate_paths() {
        for offset in [1, 3] {
            let paths = contours(&[
                Span {
                    y: 0,
                    start: 0,
                    end: 1,
                },
                Span {
                    y: offset,
                    start: offset,
                    end: offset + 1,
                },
            ]);
            assert_eq!(paths.len(), 2);
            assert!(paths.iter().all(|path| polygon_area(path) == 1));
        }
    }

    #[test]
    fn contours_reproduce_every_three_by_three_pixel_topology() {
        for mask in 0_u32..512 {
            let spans: Vec<_> = (0..9)
                .filter(|&index| mask & (1 << index) != 0)
                .map(|index| Span {
                    y: index / 3,
                    start: index % 3,
                    end: index % 3 + 1,
                })
                .rev()
                .collect();
            let paths = contours(&spans);
            assert_eq!(
                paths.iter().map(|path| polygon_area(path)).sum::<i64>(),
                i64::from(mask.count_ones())
            );
            for y in 0..4 {
                for x in 0..4 {
                    let px = x * 2 + 1;
                    let py = y * 2 + 1;
                    let intersections = paths
                        .iter()
                        .flat_map(|path| path.windows(2))
                        .filter(|edge| {
                            edge[0][0] == edge[1][0]
                                && edge[0][0] * 2 > px
                                && (edge[0][1] * 2 > py) != (edge[1][1] * 2 > py)
                        })
                        .count();
                    let expected = x < 3 && y < 3 && mask & (1 << (y * 3 + x)) != 0;
                    assert_eq!(
                        intersections % 2 == 1,
                        expected,
                        "mask={mask}, x={x}, y={y}"
                    );
                }
            }
        }
    }
}
