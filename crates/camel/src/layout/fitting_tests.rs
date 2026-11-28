use super::{
    line_breaking::{LineRanges, break_allowed, break_lines_with_words, orphan_line},
    *,
};
use crate::Span;

fn fit_size(
    chars: &[char],
    metrics: &[Metrics],
    shape: &Shape,
    size: u32,
    options: LayoutOptions,
    placement: Placement,
) -> Option<Layout> {
    fit_size_with_words(
        chars,
        metrics,
        shape,
        size,
        options,
        placement,
        &WordBreaks {
            words: &word_splits(chars),
            hints: &vec![false; chars.len() + 1],
        },
    )
}

pub(super) fn fit_candidates(
    chars: &[char],
    metrics: &[Metrics],
    shape: &Shape,
    size: u32,
    options: LayoutOptions,
    placement: Placement,
) -> Option<Vec<LayoutCandidate>> {
    fit_candidates_with_words(
        chars,
        metrics,
        shape,
        size,
        options,
        placement,
        &WordBreaks {
            words: &word_splits(chars),
            hints: &vec![false; chars.len() + 1],
        },
    )
}

pub(super) fn break_lines(
    chars: &[char],
    metrics: &[Metrics],
    bands: &[(u32, u32)],
) -> Option<(f64, LineRanges)> {
    break_lines_with_words(
        chars,
        metrics,
        bands,
        &WordBreaks {
            words: &word_splits(chars),
            hints: &vec![false; chars.len() + 1],
        },
    )
    .map(|(_, score, ranges)| (score, ranges))
}

#[test]
fn chinese_words_prefer_intact_lines_but_can_split_when_needed() {
    let chars: Vec<_> = "我会考虑的".chars().collect();
    let splits = word_splits(&chars);
    assert!(!splits[2]);
    assert!(splits[3]);
    let (_, lines) = break_lines(&chars, &metrics(&chars, 10), &[(0, 30), (0, 30)]).unwrap();
    assert_eq!(lines, [(0, 2), (2, 5)]);

    let chars: Vec<_> = "心脏病".chars().collect();
    assert!(word_splits(&chars)[1..3].iter().all(|&split| split));
    assert!(break_lines(&chars, &metrics(&chars, 10), &[(0, 20), (0, 20)]).is_some());

    let chars: Vec<_> = "这节课快结束了".chars().collect();
    let splits = word_splits(&chars);
    assert!(!splits[1]);
    assert!(!splits[3]);
    assert!(splits[6]);

    let chars: Vec<_> = "再说了……他们追不上我们".chars().collect();
    assert!(word_splits(&chars)[2]);
}

#[test]
fn numeric_punctuation_stays_inside_the_number() {
    for text in ["8:00", "3.14", "1,000", "８：００"] {
        let chars: Vec<_> = text.chars().collect();
        assert!(
            (1..chars.len()).all(|end| !break_allowed(&chars, end)),
            "{text}"
        );
    }
    let chars: Vec<_> = "上午8:00开门".chars().collect();
    let (_, lines) =
        break_lines(&chars, &metrics(&chars, 10), &[(0, 20), (0, 40), (0, 20)]).unwrap();
    let lines: Vec<String> = lines
        .into_iter()
        .map(|(start, end)| chars[start..end].iter().collect())
        .collect();
    assert_eq!(lines, ["上午", "8:00", "开门"]);
}

#[test]
fn particle_boundary_is_counted_only_when_it_starts_a_line() {
    let chars: Vec<_> = "再说了……他们追不上我们".chars().collect();
    let splits = word_splits(&chars);
    let layout = |lines: &[&str]| Layout {
        font_size: 28,
        lines: lines
            .iter()
            .map(|text| Line {
                text: (*text).into(),
                bounds: Rect::default(),
            })
            .collect(),
        glyphs: Vec::new(),
    };
    assert_eq!(
        layout_particle_splits(
            &chars,
            &layout(&["再说", "了……他们", "追不上我们"]),
            &splits
        ),
        1
    );
    assert_eq!(
        layout_particle_splits(&chars, &layout(&["再说了……", "他们追不上我们"]), &splits),
        0
    );
}

#[test]
fn confirmed_term_guides_line_breaks_without_forcing_an_overflow() {
    let chars: Vec<_> = "我们在莫勒双子这里".chars().collect();
    let hints = vec!["莫勒双子".chars().collect::<Vec<_>>()];
    let hint_splits = word_hint_splits(&chars, &hints);
    let mut splits = word_splits(&chars);
    for (word, hint) in splits.iter_mut().zip(&hint_splits) {
        *word |= *hint;
    }
    let (_, _, ranges) = break_lines_with_words(
        &chars,
        &metrics(&chars, 10),
        &[(0, 60), (0, 60)],
        &WordBreaks {
            words: &splits,
            hints: &hint_splits,
        },
    )
    .unwrap();
    let lines: Vec<String> = ranges
        .iter()
        .map(|&(start, end)| chars[start..end].iter().collect())
        .collect();
    assert_eq!(lines, ["我们在", "莫勒双子这里"]);
    // If the term itself is wider than every line, splitting remains possible.
    let (_, _, ranges) = break_lines_with_words(
        &chars,
        &metrics(&chars, 10),
        &[(0, 30), (0, 30), (0, 30)],
        &WordBreaks {
            words: &splits,
            hints: &hint_splits,
        },
    )
    .unwrap();
    assert_eq!(ranges.len(), 3);
}

pub(super) fn rectangle_bubble(width: u32, height: u32) -> Bubble {
    Bubble {
        bounds: Rect {
            x: 10,
            y: 20,
            width,
            height,
        },
        interior: (20..20 + height)
            .map(|y| Span {
                y,
                start: 10,
                end: 10 + width,
            })
            .collect(),
        glyphs: Vec::new(),
        erase: Vec::new(),
        background: [255; 3],
        background_model: None,
        background_repair: None,
        background_issue: None,
    }
}

fn mask_bubble(width: u32, height: u32, inside: impl Fn(u32, u32) -> bool) -> Bubble {
    let mut bubble = rectangle_bubble(width, height);
    bubble.interior.clear();
    for y in 0..height {
        let mut x = 0;
        while x < width {
            if !inside(x, y) {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && inside(x, y) {
                x += 1;
            }
            bubble.interior.push(Span {
                y: y + 20,
                start: start + 10,
                end: x + 10,
            });
        }
    }
    bubble
}

fn assert_inside(layout: &Layout, shape: &Shape, padding: u32) {
    for glyph in &layout.glyphs {
        for y in glyph.bounds.y - padding..glyph.bounds.bottom() + padding {
            assert!(
                shape
                    .row(y)
                    .iter()
                    .any(|&(left, right)| glyph.bounds.x >= left + padding
                        && glyph.bounds.right() + padding <= right)
            );
        }
    }
}

fn metrics(chars: &[char], size: u32) -> Vec<Metrics> {
    chars
        .iter()
        .map(|&c| Metrics {
            xmin: -1,
            ymin: -2,
            width: if c.is_whitespace() { 0 } else { size as usize },
            height: if c.is_whitespace() { 0 } else { size as usize },
            advance_width: size as f32,
        })
        .collect()
}

#[test]
fn fits_bearings_and_descenders_inside_rows() {
    let shape = Shape::new(&rectangle_bubble(62, 48)).unwrap();
    let chars: Vec<_> = "你好，世界！".chars().collect();
    let options = LayoutOptions::default();
    let layout = fit_size(
        &chars,
        &metrics(&chars, 16),
        &shape,
        16,
        options,
        shape.bbox_placement(),
    )
    .unwrap();
    assert_eq!(layout.lines.len(), 2);
    for glyph in layout.glyphs {
        for y in glyph.bounds.y..glyph.bounds.bottom() {
            assert!(
                shape
                    .row(y)
                    .iter()
                    .any(|&(l, r)| l + options.padding <= glyph.bounds.x
                        && glyph.bounds.right() + options.padding <= r)
            );
        }
    }
}

#[test]
fn punctuation_stays_with_its_phrase() {
    let chars: Vec<_> = "你好，世界！".chars().collect();
    let (_, lines) = break_lines(&chars, &metrics(&chars, 10), &[(0, 32), (0, 32)]).unwrap();
    assert_eq!(lines, [(0, 3), (3, 6)]);
    let chars: Vec<_> = "甲（乙）丙".chars().collect();
    let (_, lines) =
        break_lines(&chars, &metrics(&chars, 10), &[(0, 15), (0, 32), (0, 15)]).unwrap();
    assert_eq!(lines, [(0, 1), (1, 4), (4, 5)]);
}

#[test]
fn balances_a_chinese_tail_without_overriding_an_explicit_short_paragraph() {
    let chars: Vec<_> = "甲乙丙丁戊己庚。".chars().collect();
    let (_, ranges) = break_lines(&chars, &metrics(&chars, 10), &[(0, 60), (0, 60)]).unwrap();
    assert_eq!(ranges.first().unwrap().0, 0);
    assert_eq!(ranges.last().unwrap().1, chars.len());
    assert!(
        ranges
            .iter()
            .all(|&(start, end)| !orphan_line(&chars, start, end))
    );
    assert!(!orphan_line(
        &"甲乙丙\n好。".chars().collect::<Vec<_>>(),
        4,
        6
    ));
    assert!(orphan_line(&"甲乙丙丁。".chars().collect::<Vec<_>>(), 3, 5));
    assert!(orphan_line(&"这样呢？！".chars().collect::<Vec<_>>(), 0, 1));
    assert!(!orphan_line(
        &"好。\n继续".chars().collect::<Vec<_>>(),
        0,
        2
    ));
    assert!(!orphan_line(
        &"哦……管他呢！".chars().collect::<Vec<_>>(),
        0,
        3
    ));
}

#[test]
fn large_ink_keeps_relative_padding_even_when_pixel_minimum_is_zero() {
    let shape = Shape::new(&rectangle_bubble(130, 60)).unwrap();
    let chars: Vec<_> = "甲乙丙".chars().collect();
    let options = LayoutOptions {
        padding: 0,
        ..LayoutOptions::default()
    };
    // 120px ink plus 8px on each side exceeds this 130px interior.
    assert!(
        fit_size(
            &chars,
            &metrics(&chars, 40),
            &shape,
            40,
            options,
            shape.bbox_placement()
        )
        .is_none()
    );
    let layout = fit_size(
        &chars,
        &metrics(&chars, 36),
        &shape,
        36,
        options,
        shape.bbox_placement(),
    )
    .unwrap();
    for glyph in layout.glyphs {
        assert!(glyph.bounds.x >= shape.bounds.x + 8);
        assert!(glyph.bounds.right() + 8 <= shape.bounds.right());
        assert!(glyph.bounds.y >= shape.bounds.y + 8);
        assert!(glyph.bounds.bottom() + 8 <= shape.bounds.bottom());
    }
}

#[test]
#[expect(
    clippy::float_cmp,
    reason = "an exact source height maps to an exact preferred height"
)]
fn source_scale_uses_geometry_independently_of_ocr_score_scale() {
    let mut block = TextBlock {
        id: 0,
        bounds: Rect::default(),
        text: "WORD WORD . noise".into(),
        words: vec![],
    };
    for (text, height, confidence) in [
        ("WORD", 20, 90.0),
        ("WORD", 22, 90.0),
        (".", 3, 99.0),
        ("noise", 100, 10.0),
    ] {
        block.words.push(crate::Word {
            text: text.into(),
            bounds: Rect {
                x: 0,
                y: 0,
                width: 20,
                height,
            },
            confidence,
            line: 0,
        });
    }
    assert_eq!(source_ink_height(&block), Some(22));
    for score in [0.0, 0.9, 90.0] {
        for word in &mut block.words {
            word.confidence = score;
        }
        assert_eq!(source_ink_height(&block), Some(22));
    }
    assert_eq!(preferred_ink_height(20, 20), 26.0);
    for height in [18, 19, 21, 22] {
        assert!((preferred_ink_height(20, height) - 26.0).abs() < 0.001);
    }
    assert!(preferred_ink_height(20, 30) > 26.0);
    assert!(preferred_ink_height(20, 200) <= 26.0 * 1.15);
}

#[test]
fn open_edges_use_a_bounded_source_hint_in_all_four_directions() {
    let chars: Vec<_> = "甲乙丙丁戊己庚辛".chars().collect();
    let options = LayoutOptions::default();
    for rotation in 0..4 {
        let horizontal = rotation % 2 == 1;
        let bubble = mask_bubble(
            if horizontal { 140 } else { 200 },
            if horizontal { 200 } else { 140 },
            |x, y| {
                let (x, y) = match rotation {
                    0 => (x, y),
                    1 => (y, 139 - x),
                    2 => (199 - x, 139 - y),
                    _ => (199 - y, x),
                };
                let inset = y * 60 / 139;
                x >= inset && x < 200 - inset
            },
        );
        let (x, y, width, height) = match rotation {
            0 => (20, 3, 160, 80),
            1 => (57, 20, 80, 160),
            2 => (20, 57, 160, 80),
            _ => (3, 20, 80, 160),
        };
        let source = Rect {
            x: x + 10,
            y: y + 20,
            width,
            height,
        };
        let shape = Shape::new(&bubble).unwrap();
        let placement = shape.placement(Some(source));
        let source_center = [
            f64::from(source.x) + f64::from(source.width) / 2.0,
            f64::from(source.y) + f64::from(source.height) / 2.0,
        ];
        let axis = usize::from(!horizontal);
        assert!(
            (placement.center[axis] - source_center[axis]).abs()
                < (placement.body_center[axis] - source_center[axis]).abs()
        );
        assert!(
            (placement.center[axis] - placement.body_center[axis]).abs()
                < (source_center[axis] - placement.body_center[axis]).abs()
        );
        let aligned =
            fit_size(&chars, &metrics(&chars, 16), &shape, 16, options, placement).unwrap();
        assert_inside(&aligned, &shape, 4);
    }
}

#[test]
#[expect(
    clippy::float_cmp,
    reason = "identical inputs must yield bit-identical centers"
)]
fn closed_round_and_boxed_regions_keep_geometric_center() {
    let mut bubble = rectangle_bubble(200, 140);
    let source = Rect {
        x: 20,
        y: 23,
        width: 180,
        height: 134,
    };
    let shape = Shape::new(&bubble).unwrap();
    assert_eq!(
        shape.placement(Some(source)).center,
        shape.placement(None).center
    );
    for span in &mut bubble.interior {
        let inset = span.y.abs_diff(90) * 60 / 70;
        span.start += inset;
        span.end -= inset;
    }
    let shape = Shape::new(&bubble).unwrap();
    assert_eq!(
        shape.placement(Some(source)).center,
        shape.placement(None).center
    );
}

#[test]
fn thin_tail_does_not_pull_the_body_or_text_towards_it() {
    let chars: Vec<_> = "甲乙丙丁\n戊己庚辛\n壬癸子丑".chars().collect();
    let mut centers = Vec::new();
    for tail in [20, 180] {
        let bubble = mask_bubble(140 + tail, 140, |x, y| x < 140 || (66..74).contains(&y));
        let shape = Shape::new(&bubble).unwrap();
        let placement = shape.placement(None);
        centers.push(placement.center);
        assert!((placement.center[0] - 80.0).abs() < 1.0);
        let layout = fit_size(
            &chars,
            &metrics(&chars, 16),
            &shape,
            16,
            LayoutOptions::default(),
            placement,
        )
        .unwrap();
        for line in &layout.lines {
            assert!(
                (f64::from(line.bounds.x) + f64::from(line.bounds.width) / 2.0
                    - placement.center[0])
                    .abs()
                    <= 0.5
            );
        }
        assert_inside(&layout, &shape, 4);
    }
    assert!((centers[0][0] - centers[1][0]).abs() < 0.1);
}

#[test]
fn asymmetric_rows_share_one_horizontal_center() {
    let bubble = mask_bubble(220, 160, |x, y| {
        let inset = y.abs_diff(80) / 3;
        x >= inset + y / 5 && x < 180 - inset + y / 5
    });
    let shape = Shape::new(&bubble).unwrap();
    let chars: Vec<_> = "甲乙丙丁\n戊己庚辛\n壬癸子丑".chars().collect();
    let placement = shape.placement(None);
    let layout = fit_size(
        &chars,
        &metrics(&chars, 16),
        &shape,
        16,
        LayoutOptions::default(),
        placement,
    )
    .unwrap();
    let centers: Vec<_> = layout
        .lines
        .iter()
        .map(|line| line.bounds.x * 2 + line.bounds.width)
        .collect();
    assert!(centers.iter().max().unwrap() - centers.iter().min().unwrap() <= 1);
    assert_inside(&layout, &shape, 4);
}

#[test]
fn long_rectangular_prose_starts_at_top_and_indents_paragraphs() {
    let shape = Shape::new(&rectangle_bubble(140, 360)).unwrap();
    let chars: Vec<_> = "甲乙丙丁戊己庚辛\n壬癸子丑寅卯辰巳\n午未申酉戌亥"
        .chars()
        .collect();
    let layout = fit_size(
        &chars,
        &metrics(&chars, 10),
        &shape,
        10,
        LayoutOptions::default(),
        shape.placement(None),
    )
    .unwrap();
    assert_eq!(layout.lines.len(), 3);
    assert_eq!(layout.lines[1].bounds.x, layout.lines[0].bounds.x + 20);
    assert_eq!(layout.lines[2].bounds.x, layout.lines[0].bounds.x + 20);
    assert!(layout.lines[0].bounds.y < shape.bounds.y + 20);
    assert_inside(&layout, &shape, 3);
}

#[test]
fn short_dialogue_is_not_rewarded_for_filling_a_narrow_cap() {
    let bubble = mask_bubble(160, 160, |x, y| {
        (f64::from(x) + 0.5 - 80.0).powi(2) + (f64::from(y) + 0.5 - 80.0).powi(2)
            <= 80.0_f64.powi(2)
    });
    let shape = Shape::new(&bubble).unwrap();
    let chars: Vec<_> = "当然。".chars().collect();
    let placement = shape.placement(None);
    let layout = fit_size(
        &chars,
        &metrics(&chars, 16),
        &shape,
        16,
        LayoutOptions::default(),
        placement,
    )
    .unwrap();
    assert_eq!(layout.lines.len(), 1);
    let bounds = layout.lines[0].bounds;
    assert!(
        (f64::from(bounds.y) + f64::from(bounds.height) / 2.0 - placement.center[1]).abs() <= 0.5
    );
    assert!(
        (f64::from(bounds.x) + f64::from(bounds.width) / 2.0 - placement.center[0]).abs() <= 0.5
    );
    assert_inside(&layout, &shape, 4);
}

#[test]
fn round_body_prefers_a_wider_paragraph_over_matching_its_outline() {
    let bubble = mask_bubble(320, 320, |x, y| {
        (f64::from(x) + 0.5 - 160.0).powi(2) + (f64::from(y) + 0.5 - 160.0).powi(2)
            <= 160.0_f64.powi(2)
    });
    let shape = Shape::new(&bubble).unwrap();
    let chars: Vec<_> = "甲乙丙丁".repeat(10).chars().collect();
    let placement = shape.placement(None);
    let candidates = fit_candidates(
        &chars,
        &metrics(&chars, 16),
        &shape,
        16,
        LayoutOptions::default(),
        placement,
    )
    .unwrap();
    // Forty 16px glyphs cannot fit in two 312px padded rows. Three rows
    // do fit; a rounder six-row block must not win simply for being square.
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.layout.lines.len() >= 3)
    );
    assert!(
        candidates
            .iter()
            .any(|candidate| candidate.layout.lines.len() == 6)
    );
    let best = candidates
        .iter()
        .min_by(|a, b| a.score().total_cmp(&b.score()))
        .unwrap();
    assert_eq!(best.layout.lines.len(), 3);
    assert_inside(&best.layout, &shape, 4);
}

#[test]
fn fewer_lines_does_not_force_a_very_long_single_strip() {
    let shape = Shape::new(&rectangle_bubble(1400, 160)).unwrap();
    let chars: Vec<_> = "甲乙丙丁".repeat(15).chars().collect();
    let candidates = fit_candidates(
        &chars,
        &metrics(&chars, 16),
        &shape,
        16,
        LayoutOptions::default(),
        shape.placement(None),
    )
    .unwrap();
    assert!(
        candidates
            .iter()
            .any(|candidate| candidate.layout.lines.len() == 1)
    );
    let best = candidates
        .iter()
        .min_by(|a, b| a.score().total_cmp(&b.score()))
        .unwrap();
    assert_eq!(best.layout.lines.len(), 3);
    assert_inside(&best.layout, &shape, 4);
}

#[test]
fn an_extra_line_can_preserve_breathing_room_when_fewer_lines_are_cramped() {
    let shape = Shape::new(&rectangle_bubble(120, 160)).unwrap();
    let chars: Vec<_> = "甲乙丙丁戊己庚辛壬癸子丑寅卯".chars().collect();
    let candidates = fit_candidates(
        &chars,
        &metrics(&chars, 16),
        &shape,
        16,
        LayoutOptions::default(),
        shape.placement(None),
    )
    .unwrap();
    assert!(
        candidates
            .iter()
            .any(|candidate| candidate.layout.lines.len() == 2)
    );
    let best = candidates
        .iter()
        .min_by(|a, b| a.score().total_cmp(&b.score()))
        .unwrap();
    assert_eq!(best.layout.lines.len(), 3);
    assert_inside(&best.layout, &shape, 4);
}

#[test]
fn connected_lobes_choose_the_body_overlapping_the_source() {
    let bubble = mask_bubble(230, 100, |x, y| {
        !(90..140).contains(&x) || (46..54).contains(&y)
    });
    let shape = Shape::new(&bubble).unwrap();
    let chars: Vec<_> = "甲乙\n丙丁".chars().collect();
    for x in [30, 170] {
        let source = Rect {
            x,
            y: 40,
            width: 50,
            height: 60,
        };
        let placement = shape.placement(Some(source));
        assert!((placement.center[0] - f64::from(x + 25)).abs() < 1.0);
        let layout = fit_size(
            &chars,
            &metrics(&chars, 16),
            &shape,
            16,
            LayoutOptions::default(),
            placement,
        )
        .unwrap();
        for line in &layout.lines {
            assert!(
                (f64::from(line.bounds.x) + f64::from(line.bounds.width) / 2.0
                    - placement.center[0])
                    .abs()
                    <= 0.5
            );
        }
        assert_inside(&layout, &shape, 4);
    }
}

#[test]
fn respects_holes_and_disconnected_spans() {
    let mut bubble = rectangle_bubble(100, 80);
    bubble.interior.retain(|span| span.y != 55);
    let shape = Shape::new(&bubble).unwrap();
    assert!(shape.band(40, 30, 0, 60.0).is_none());
    assert_eq!(shape.band(25, 10, 3, 60.0), Some((13, 107)));
}

#[test]
fn no_fit_preserves_words_and_explicit_breaks() {
    let chars: Vec<_> = "Invincible".chars().collect();
    assert!(break_lines(&chars, &metrics(&chars, 10), &[(0, 50), (0, 50)]).is_none());
    let chars: Vec<_> = "甲乙\n丙丁".chars().collect();
    let (_, ranges) = break_lines(&chars, &metrics(&chars, 10), &[(0, 80), (0, 80)]).unwrap();
    assert_eq!(ranges, [(0, 2), (3, 5)]);
    let chars: Vec<_> = "don't".chars().collect();
    assert!(break_lines(&chars, &metrics(&chars, 10), &[(0, 30), (0, 30)]).is_none());
    let chars: Vec<_> = "……真的吗？".chars().collect();
    assert!(break_lines(&chars, &metrics(&chars, 10), &[(0, 60)]).is_some());
    let chars: Vec<_> = "甲乙——丙丁".chars().collect();
    assert!(!break_allowed(&chars, 3));
    let (_, ranges) = break_lines(&chars, &metrics(&chars, 10), &[(0, 40), (0, 30)]).unwrap();
    assert!(ranges.iter().all(|&(_, end)| end != 3));
}

#[test]
fn validates_options_text_and_shape() {
    assert!(matches!(characters(" \n\t "), Err(LayoutError::EmptyText)));
    assert!(matches!(
        validate_options(LayoutOptions {
            line_spacing: f32::NAN,
            ..LayoutOptions::default()
        }),
        Err(LayoutError::InvalidOptions)
    ));
    let mut bubble = rectangle_bubble(80, 50);
    bubble.interior[0].end = 1000;
    assert!(matches!(
        Shape::new(&bubble),
        Err(LayoutError::InvalidShape)
    ));
}
