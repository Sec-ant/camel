//! Conservative paper reconstruction for independently enclosed colored captions.
use crate::{Page, Rect, Span, TextBlock, model::Candidate};
use image::RgbImage;

mod paper_fit;
#[cfg(test)]
mod repair_tests;

use paper_fit::fit_paper;

pub(super) fn prepare(image: &RgbImage, page: &mut Page, candidates: &[Candidate]) {
    prepare_with_local(image, page, candidates, &[]);
}

pub(super) fn prepare_with_local(
    image: &RgbImage,
    page: &mut Page,
    candidates: &[Candidate],
    local_ids: &[u32],
) {
    let mut independent_paper = vec![false; page.regions.len()];
    let mut local_fallback = vec![false; page.regions.len()];
    let text_bounds: Vec<_> = page.regions.iter().map(|r| r.block.bounds).collect();
    for (index, region) in page.regions.iter_mut().enumerate() {
        let bubble = &mut region.bubble;
        if bubble.background.into_iter().all(|c| c >= 225) || bubble.interior.is_empty() {
            continue;
        }
        // Paper fitting validates the source pixels. Word count and OCR score
        // do not determine whether an independently enclosed caption can be fit.
        let candidate = candidates.iter().find(|candidate| {
            candidate.colored
                && !region.block.words.is_empty()
                && region.block.text.chars().any(char::is_alphanumeric)
                && region.block.words.iter().all(|word| {
                    let r = word.bounds;
                    r.width > 0
                        && r.height > 0
                        && r.x >= candidate.bounds.x
                        && r.y >= candidate.bounds.y
                        && r.right() <= candidate.bounds.right()
                        && r.bottom() <= candidate.bounds.bottom()
                })
        });
        // Independently enclosed paper can support lettering beyond the
        // OCR-seeded layout bounds. Include those measured glyphs in the fit.
        // A lone character-like component does not establish extra paper.
        let measured_bounds = if region
            .block
            .text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .nth(1)
            .is_some()
            && region.block.words.iter().all(|word| {
                let bounds = word.bounds;
                bounds.x >= bubble.bounds.x.saturating_sub(3)
                    && bounds.y >= bubble.bounds.y.saturating_sub(3)
                    && bounds.right() <= bubble.bounds.right().saturating_add(3)
                    && bounds.bottom() <= bubble.bounds.bottom().saturating_add(3)
            })
            && crate::lettering::chromatic_glyph_color(image, &region.block, bubble).is_some()
        {
            bubble
                .glyphs
                .iter()
                .fold(bubble.bounds.union(region.block.bounds), |bounds, span| {
                    bounds.union(Rect {
                        x: span.start,
                        y: span.y,
                        width: span.end - span.start,
                        height: 1,
                    })
                })
        } else {
            bubble.bounds
        };
        let fitting_bounds = candidate.map_or(measured_bounds, |candidate| {
            let shared = text_bounds
                .iter()
                .filter(|bounds| {
                    bounds.x < candidate.bounds.right()
                        && candidate.bounds.x < bounds.right()
                        && bounds.y < candidate.bounds.bottom()
                        && candidate.bounds.y < bounds.bottom()
                })
                .take(2)
                .count()
                > 1;
            if !shared {
                return candidate.bounds;
            }
            let bounds = bubble.glyphs.iter().fold(
                bubble.bounds.union(region.block.bounds),
                |bounds, span| {
                    bounds.union(Rect {
                        x: span.start,
                        y: span.y,
                        width: span.end - span.start,
                        height: 1,
                    })
                },
            );
            let x = bounds.x.max(candidate.bounds.x);
            let y = bounds.y.max(candidate.bounds.y);
            Rect {
                x,
                y,
                width: bounds
                    .right()
                    .min(candidate.bounds.right())
                    .saturating_sub(x),
                height: bounds
                    .bottom()
                    .min(candidate.bounds.bottom())
                    .saturating_sub(y),
            }
        });
        // Independent paper components include the ink holes. The OCR-seeded
        // layout mask can still have holes where its old global-color glyph
        // detector missed dark fragments at the light end of a gradient.
        let within_fit = |span: &Span| {
            let start = span.start.max(fitting_bounds.x);
            let end = span.end.min(fitting_bounds.right());
            (span.y >= fitting_bounds.y && span.y < fitting_bounds.bottom() && start < end)
                .then_some(Span {
                    y: span.y,
                    start,
                    end,
                })
        };
        let fitting_interior: Vec<_> = candidate
            .map_or(bubble.interior.as_slice(), |c| c.interior.as_slice())
            .iter()
            .filter_map(within_fit)
            .collect();
        let fitting_glyphs = candidate.map(|_| {
            bubble
                .glyphs
                .iter()
                .filter_map(within_fit)
                .collect::<Vec<_>>()
        });
        match fit_paper(
            image,
            fitting_bounds,
            &fitting_interior,
            fitting_glyphs.as_deref().unwrap_or(&bubble.glyphs),
            &region
                .block
                .words
                .iter()
                .map(|w| w.bounds)
                .collect::<Vec<_>>(),
            candidate.is_some(),
        ) {
            Ok(None) => {
                if candidate.is_some() {
                    independent_paper[index] = true;
                    bubble.bounds = fitting_bounds;
                    bubble.interior = fitting_interior;
                    bubble.erase = bubble.interior.clone();
                }
            }
            Ok(Some((model, erase))) => {
                independent_paper[index] = candidate.is_some();
                bubble.bounds = fitting_bounds;
                bubble.background_model = Some(model);
                bubble.glyphs = erase.clone();
                // Reconstruct a verified caption as one continuous surface;
                // patching only glyphs can retain JPEG halos at patch edges.
                bubble.erase = if candidate.is_some() {
                    fitting_interior.clone()
                } else {
                    erase
                };
                bubble.interior = fitting_interior;
            }
            Err(reason) => {
                let bounded = local_ids
                    .contains(&region.block.id)
                    .then(|| local_candidate(image, &region.block))
                    .flatten();
                let local = candidate
                    .ok_or_else(|| "no independent closed caption".to_string())
                    .and_then(|candidate| {
                        crate::inpaint::propose(image, candidate, &region.block.words)
                            .or_else(|error| {
                                if local_ids.contains(&region.block.id) {
                                    crate::inpaint::propose_detected(
                                        image,
                                        candidate,
                                        &region.block.words,
                                    )
                                } else {
                                    Err(error)
                                }
                            })
                            .map(|(repair, erase)| (repair, erase, true, None))
                    })
                    .or_else(|error| {
                        let Some(candidate) = bounded.as_ref() else {
                            return Err(error);
                        };
                        crate::inpaint::propose_local(image, candidate, &region.block.words)
                            .and_then(|(repair, erase)| {
                                let layout = crate::inpaint::local_layout(
                                    image,
                                    candidate,
                                    &region.block.words,
                                    &erase,
                                )?;
                                Ok((repair, erase, false, Some(layout)))
                            })
                            .map_err(|local| format!("{error}; bounded repair: {local}"))
                    });
                match local {
                    Ok((repair, erase, independent, layout)) => {
                        independent_paper[index] = independent;
                        local_fallback[index] = !independent;
                        bubble.background_repair = Some(repair);
                        if let Some(candidate) = candidate.filter(|_| independent) {
                            bubble.bounds = candidate.bounds;
                            bubble.interior = candidate.interior.clone();
                        } else {
                            let layout = layout.expect("local repair includes a layout mask");
                            let left = layout.iter().map(|s| s.start).min().unwrap();
                            let right = layout.iter().map(|s| s.end).max().unwrap();
                            let top = layout.first().unwrap().y;
                            let bottom = layout.last().unwrap().y + 1;
                            bubble.bounds = Rect {
                                x: left,
                                y: top,
                                width: right - left,
                                height: bottom - top,
                            };
                            bubble.interior = layout;
                            bubble.glyphs = erase.clone();
                        }
                        bubble.erase = erase;
                    }
                    Err(local_reason) => {
                        bubble.background_issue =
                            Some(format!("{reason}; local interpolation: {local_reason}"));
                        bubble.erase.clear();
                        bubble.interior.clear();
                    }
                }
            }
        }
    }
    support_conflicting_white_paper(image, page, candidates, &mut independent_paper);
    resolve_repair_conflicts(page, &independent_paper, &local_fallback);
}

fn local_candidate(image: &RgbImage, block: &TextBlock) -> Option<Candidate> {
    let mut heights: Vec<_> = block
        .words
        .iter()
        .map(|word| word.bounds.height)
        .filter(|&h| h > 0)
        .collect();
    heights.sort_unstable();
    let pad = (heights.get(heights.len() / 2).copied()? / 2).clamp(8, 96);
    let bounds = block.bounds;
    let x = bounds.x.saturating_sub(pad);
    let y = bounds.y.saturating_sub(pad);
    let right = bounds.right().saturating_add(pad).min(image.width());
    let bottom = bounds.bottom().saturating_add(pad).min(image.height());
    if x >= right || y >= bottom {
        return None;
    }
    Some(Candidate {
        bounds: Rect {
            x,
            y,
            width: right - x,
            height: bottom - y,
        },
        interior: (y..bottom)
            .map(|y| Span {
                y,
                start: x,
                end: right,
            })
            .collect(),
        colored: true,
    })
}

fn support_conflicting_white_paper(
    image: &RgbImage,
    page: &Page,
    candidates: &[Candidate],
    independent_paper: &mut [bool],
) {
    // White paper needs no colored-background fit, but that early exit does not
    // mean its text has weaker evidence. Only inspect actual repair conflicts;
    // ordinary white pages keep their existing masks and cost.
    let repairs: Vec<_> = page
        .regions
        .iter()
        .filter(|r| r.bubble.background_repair.is_some())
        .collect();
    if repairs.is_empty() {
        return;
    }
    for (index, region) in page.regions.iter().enumerate() {
        if !independent_paper[index]
            && region.bubble.background.into_iter().all(|c| c >= 225)
            && repairs.iter().any(|other| {
                !std::ptr::eq(region, *other)
                    && crate::spans::overlaps(&region.bubble.erase, &other.bubble.erase)
            })
        {
            independent_paper[index] = enclosed_white_text(image, region, candidates);
        }
    }
}

fn enclosed_white_text(image: &RgbImage, region: &crate::Region, candidates: &[Candidate]) -> bool {
    let words = &region.block.words;
    if words.is_empty()
        || words.iter().any(|w| {
            w.bounds.width == 0
                || w.bounds.height == 0
                || w.bounds.right() > image.width()
                || w.bounds.bottom() > image.height()
        })
        || !words.iter().all(|word| {
            // A borrowed glyph elsewhere in an enlarged OCR block is not text
            // support. Require source ink inside this measured word and its
            // existing assigned glyph mask, independently of OCR confidence.
            region.bubble.glyphs.iter().any(|span| {
                (word.bounds.y..word.bounds.bottom()).contains(&span.y)
                    && (span.start.max(word.bounds.x)..span.end.min(word.bounds.right()))
                        .any(|x| image.get_pixel(x, span.y).0.into_iter().any(|c| c < 225))
            })
        })
    {
        return false;
    }
    candidates.iter().filter(|c| !c.colored).any(|candidate| {
        words.iter().all(|word| {
            let bounds = word.bounds;
            if bounds.x < candidate.bounds.x
                || bounds.y < candidate.bounds.y
                || bounds.right() > candidate.bounds.right()
                || bounds.bottom() > candidate.bounds.bottom()
            {
                return false;
            }
            // Component spans include enclosed glyph holes. Bounding-box or
            // word-center agreement alone can instead land on a tail/neighbor.
            let covered: u64 = candidate
                .interior
                .iter()
                .filter(|span| (bounds.y..bounds.bottom()).contains(&span.y))
                .map(|span| {
                    u64::from(
                        span.end
                            .min(bounds.right())
                            .saturating_sub(span.start.max(bounds.x)),
                    )
                })
                .sum();
            covered == u64::from(bounds.width) * u64::from(bounds.height)
        })
    })
}

fn resolve_repair_conflicts(page: &mut Page, independent_paper: &[bool], local_fallback: &[bool]) {
    // Decide against the complete, unchanged graph. Mutating a rejected mask
    // while scanning pairs would make A-B-C conflicts depend on page order.
    let mut conflicts = vec![Vec::new(); page.regions.len()];
    for (i, region) in page.regions.iter().enumerate() {
        for (j, other) in page.regions[..i].iter().enumerate() {
            if (region.bubble.background_repair.is_some()
                || other.bubble.background_repair.is_some())
                && crate::spans::overlaps(&region.bubble.erase, &other.bubble.erase)
            {
                let local_i = local_fallback.get(i).copied().unwrap_or(false);
                let local_j = local_fallback.get(j).copied().unwrap_or(false);
                match (local_i, local_j, independent_paper[i], independent_paper[j]) {
                    (true, false, _, _) => conflicts[i].push(j),
                    (false, true, _, _) | (_, _, true, false) => conflicts[j].push(i),
                    (_, _, false, true) => conflicts[i].push(j),
                    // Two independently supported reconstructions cannot be
                    // resolved by confidence or application order. Retain both
                    // observations as explicitly unsafe, without erasing them.
                    _ => {
                        conflicts[i].push(j);
                        conflicts[j].push(i);
                    }
                }
            }
        }
    }
    let reasons: Vec<_> = conflicts.iter().map(|neighbors| {
        if neighbors.is_empty() { return None; }
        let mut bounds: Vec<_> = neighbors.iter().map(|&index| {
            let b=page.regions[index].block.bounds;
            (b.x,b.y,b.width,b.height)
        }).collect();
        bounds.sort_unstable();
        bounds.dedup();
        Some(format!("erase mask conflicts with independently reconstructed paper; competing text bounds {bounds:?}"))
    }).collect();
    for (region, reason) in page.regions.iter_mut().zip(reasons) {
        if let Some(reason) = reason {
            region.bubble.background_issue = Some(reason);
            region.bubble.erase.clear();
            region.bubble.interior.clear();
            region.bubble.background_model = None;
            region.bubble.background_repair = None;
        }
    }
}
