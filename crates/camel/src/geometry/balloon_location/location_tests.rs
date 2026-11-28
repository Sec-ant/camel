use super::*;
use crate::geometry::{
    analyze, analyze_with_candidates_and_hints, candidate_ink_height, candidates, erase,
};
use crate::{Span, Word, model::Candidate};
use image::Rgb;

fn fixture(background: [u8; 3]) -> (RgbImage, TextBlock) {
    let mut image = RgbImage::from_pixel(160, 120, Rgb([80, 60, 30]));
    for y in 10..110 {
        for x in 10..150 {
            let d = ((x as f32 - 80.0) / 65.0).powi(2) + ((y as f32 - 60.0) / 45.0).powi(2);
            if d < 1.0 {
                image.put_pixel(x, y, Rgb(if d > 0.9 { [0; 3] } else { background }));
            }
        }
    }
    for y in 50..64 {
        for x in [58, 59, 69, 70, 80, 81, 91, 92] {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    let bounds = Rect {
        x: 57,
        y: 49,
        width: 37,
        height: 16,
    };
    let block = TextBlock {
        id: 0,
        bounds,
        words: vec![Word {
            text: "TEST".into(),
            bounds,
            confidence: 1.0,
            line: 0,
        }],
        text: "TEST".into(),
    };
    (image, block)
}

#[test]
fn single_caption_word_uses_source_ink_independently_of_ocr_score() {
    let mut image = RgbImage::from_pixel(60, 32, image::Rgb([250, 240, 180]));
    let candidate = Candidate {
        bounds: Rect {
            x: 2,
            y: 2,
            width: 56,
            height: 28,
        },
        interior: (2..30)
            .map(|y| Span {
                y,
                start: 2,
                end: 58,
            })
            .collect(),
        colored: true,
    };
    let bounds = Rect {
        x: 10,
        y: 10,
        width: 30,
        height: 8,
    };
    for x in [10, 22, 37] {
        for yy in 10..18 {
            for xx in x..x + 3 {
                image.put_pixel(xx, yy, image::Rgb([0; 3]));
            }
        }
    }
    let mut block = TextBlock {
        id: 0,
        bounds,
        words: vec![Word {
            text: "CITY".into(),
            bounds,
            confidence: 0.0,
            line: 0,
        }],
        text: "CITY".into(),
    };
    for score in [0.0, 0.8, 80.0] {
        block.words[0].confidence = score;
        assert_eq!(candidate_ink_height(&image, &candidate, &block), Ok(8));
    }
    for y in 20..26 {
        for x in 45..49 {
            image.put_pixel(x, y, image::Rgb([0; 3]));
        }
    }
    candidate_ink_height(&image, &candidate, &block).unwrap_err();
}

#[test]
fn large_initial_uses_its_measured_word_extent() {
    let roi = Rect {
        x: 0,
        y: 0,
        width: 100,
        height: 80,
    };
    let mut image = RgbImage::from_pixel(100, 80, Rgb([255; 3]));
    // A tall F shares the baseline of three ordinary-height letters.
    for y in 15..45 {
        for x in 20..25 {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    for y in (15..20).chain(27..32) {
        for x in 25..35 {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    for y in 35..45 {
        for x in (38..43).chain(55..60).chain(68..73) {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    let words: Vec<_> = [(20, 15, 23, 30), (55, 35, 5, 10), (68, 35, 5, 10)]
        .into_iter()
        .map(|(x, y, width, height)| Word {
            text: "WORD".into(),
            confidence: 0.0,
            line: 0,
            bounds: Rect {
                x,
                y,
                width,
                height,
            },
        })
        .collect();
    let block = TextBlock {
        id: 0,
        bounds: words[0].bounds.union(words[2].bounds),
        text: "WORD WORD WORD".into(),
        words,
    };
    let ink: Vec<_> = image.pixels().map(|p| p.0[0] == 0).collect();
    let mask = glyph_mask(&image, &block, roi, &ink, [255; 3], 10);
    assert!(ink.iter().zip(mask).all(|(&ink, mask)| !ink || mask));
    // A continuation into the illustration is not part of the measured word.
    for y in 5..15 {
        image.put_pixel(22, y, Rgb([0; 3]));
    }
    let ink: Vec<_> = image.pixels().map(|p| p.0[0] == 0).collect();
    let mask = glyph_mask(&image, &block, roi, &ink, [255; 3], 10);
    assert!(!mask[20 * 100 + 22]);
}

#[test]
fn joined_line_ink_is_erased_only_when_all_of_it_belongs_to_measured_words() {
    let roi = Rect {
        x: 0,
        y: 0,
        width: 90,
        height: 90,
    };
    let mut image = RgbImage::from_pixel(90, 90, Rgb([255; 3]));
    for y in (20..30).chain(33..43) {
        for x in 30..35 {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    for y in 29..34 {
        image.put_pixel(32, y, Rgb([0; 3]));
    }
    let words: Vec<_> = [20, 33]
        .into_iter()
        .enumerate()
        .map(|(line, y)| Word {
            text: "I".into(),
            confidence: 0.0,
            line: line as u32,
            bounds: Rect {
                x: 30,
                y,
                width: 5,
                height: 10,
            },
        })
        .collect();
    let block = TextBlock {
        id: 0,
        bounds: words[0].bounds.union(words[1].bounds),
        text: "I I".into(),
        words,
    };
    let ink: Vec<_> = image.pixels().map(|p| p.0[0] == 0).collect();
    let mask = glyph_mask(&image, &block, roi, &ink, [255; 3], 10);
    assert!(ink.iter().zip(mask).all(|(&ink, mask)| !ink || mask));
    for y in 43..75 {
        image.put_pixel(32, y, Rgb([0; 3]));
    }
    let ink: Vec<_> = image.pixels().map(|p| p.0[0] == 0).collect();
    let mask = glyph_mask(&image, &block, roi, &ink, [255; 3], 10);
    assert!(
        mask.iter().all(|&p| !p),
        "a stroke continuing outside measured text must remain intact"
    );
}

#[test]
fn closed_balloon_keeps_outline_and_removes_glyphs() {
    let (mut image, block) = fixture([255; 3]);
    let original = image.clone();
    let page = analyze(&image, vec![block]);
    let bubble = &page.regions[0].bubble;
    assert_ne!(bubble.interior, [] as [crate::Span; 0]);
    assert!(bubble.bounds.width > 37);
    erase(&mut image, bubble).unwrap();
    assert_eq!(image.get_pixel(58, 55).0, [255; 3]);
    for (x, y, pixel) in image.enumerate_pixels() {
        if !(55..=96).contains(&x) || !(47..=67).contains(&y) {
            assert_eq!(pixel, original.get_pixel(x, y));
        }
    }
}

#[test]
fn noisy_balloon_is_uniform_without_changing_pixels_outside_erase_mask() {
    let (mut image, block) = fixture([255; 3]);
    for y in 25..95 {
        for x in 30..130 {
            if image.get_pixel(x, y).0 == [255; 3] && (x + y) % 3 == 0 {
                image.put_pixel(x, y, Rgb([246 + ((x * y) % 9) as u8; 3]));
            }
        }
    }
    let original = image.clone();
    let page = analyze(&image, vec![block]);
    let bubble = &page.regions[0].bubble;
    assert_eq!(bubble.background, [255; 3]);
    assert_ne!(bubble.glyphs, [] as [crate::Span; 0]);
    assert!(
        bubble.erase.iter().map(|s| s.end - s.start).sum::<u32>()
            > bubble.glyphs.iter().map(|s| s.end - s.start).sum::<u32>()
    );
    erase(&mut image, bubble).unwrap();
    for span in &bubble.interior {
        for x in span.start..span.end {
            assert_eq!(image.get_pixel(x, span.y).0, [255; 3]);
        }
    }
    for (x, y, pixel) in image.enumerate_pixels() {
        if !bubble
            .erase
            .iter()
            .any(|s| s.y == y && (s.start..s.end).contains(&x))
        {
            assert_eq!(pixel, original.get_pixel(x, y));
        }
    }
}

#[test]
fn colored_background_is_estimated_from_text_neighborhood() {
    let (mut image, block) = fixture([250, 226, 143]);
    let page = analyze(&image, vec![block]);
    let bubble = &page.regions[0].bubble;
    assert_eq!(bubble.background, [250, 226, 143]);
    erase(&mut image, bubble).unwrap();
    assert_eq!(image.get_pixel(69, 60).0, [250, 226, 143]);
}

#[test]
fn bold_ink_does_not_decide_background_color() {
    for (paper, ink) in [([40, 80, 160], [255; 3]), ([255, 240, 180], [0; 3])] {
        let mut image = RgbImage::from_pixel(160, 100, Rgb(paper));
        let bounds = Rect {
            x: 30,
            y: 30,
            width: 100,
            height: 30,
        };
        for y in bounds.y..bounds.bottom() {
            for x in bounds.x..bounds.right() {
                if (x - bounds.x) % 10 < 8 {
                    image.put_pixel(x, y, Rgb(ink));
                }
            }
        }
        let block = TextBlock {
            id: 0,
            bounds,
            text: "BOLD".into(),
            words: vec![Word {
                text: "BOLD".into(),
                bounds,
                confidence: 0.0,
                line: 0,
            }],
        };
        assert_eq!(estimate_paper_color(&image, &block).0, paper);
        let mut page = analyze(&image, vec![block.clone()]);
        assert!(page.regions[0].bubble.background_issue.is_none());
        erase(&mut image, &page.regions.remove(0).bubble).unwrap();
        for y in bounds.y..bounds.bottom() {
            for x in bounds.x..bounds.right() {
                assert_eq!(image.get_pixel(x, y).0, paper);
            }
        }
    }
}

#[test]
fn background_estimation_is_independent_of_transcription_length() {
    let (mut image, mut block) = fixture([240, 210, 150]);
    for y in 35..75 {
        for x in 45..115 {
            if image.get_pixel(x, y).0 != [0; 3] {
                image.put_pixel(x, y, Rgb([240, 210, 120 + (y - 35) as u8 * 2]));
            }
        }
    }
    let expected = estimate_paper_color(&image, &block);
    block.text = "AN ENTIRELY DIFFERENT TRANSCRIPTION".into();
    block.words[0].text = block.text.clone();
    block.words[0].confidence = 99.0;
    assert_eq!(estimate_paper_color(&image, &block), expected);
    block.words = vec![block.words[0].clone(); 3];
    assert_eq!(estimate_paper_color(&image, &block), expected);
}

#[test]
fn isolated_ocr_speck_does_not_discard_the_supported_balloon() {
    let (image, mut block) = fixture([255; 3]);
    let stray = Rect {
        x: 1,
        y: 1,
        width: 2,
        height: 2,
    };
    block.bounds = block.bounds.union(stray);
    block.words.push(Word {
        text: "I".into(),
        bounds: stray,
        confidence: 99.0,
        line: 1,
    });
    block.text.push_str(" I");
    let page = analyze(&image, vec![block]);
    assert!(page.regions[0].bubble.background_issue.is_none());
    assert_ne!(page.regions[0].bubble.interior, [] as [crate::Span; 0]);
    let mut erased = image.clone();
    erase(&mut erased, &page.regions[0].bubble).unwrap();
    assert_eq!(erased.get_pixel(58, 55).0, [255; 3]);
}

#[test]
fn reused_image_detections_preserve_geometry_for_changed_text_blocks() {
    for color in [[255; 3], [250, 226, 143]] {
        let (image, block) = fixture(color);
        let panels = crate::panels::detect(&image);
        let candidates = candidates(&image);
        for blocks in [vec![block.clone()], Vec::new()] {
            let expected = analyze(&image, blocks.clone());
            let reused =
                analyze_with_candidates_and_hints(&image, blocks, &panels, &candidates, &[], &[]);
            assert_eq!(
                serde_json::to_value(expected).unwrap(),
                serde_json::to_value(reused).unwrap()
            );
        }
    }
}

#[test]
fn narrow_neck_does_not_admit_gutter() {
    let (mut image, block) = fixture([255; 3]);
    for y in 0..25 {
        for x in 78..83 {
            image.put_pixel(x, y, Rgb([255; 3]));
        }
    }
    for y in 0..8 {
        for x in 0..160 {
            image.put_pixel(x, y, Rgb([255; 3]));
        }
    }
    let page = analyze(&image, vec![block]);
    assert!(
        page.regions[0]
            .bubble
            .interior
            .iter()
            .all(|span| span.y > 8)
    );
}

#[test]
fn wide_opening_stays_near_text_anchor() {
    let (mut image, block) = fixture([255; 3]);
    for y in 0..50 {
        for x in 0..160 {
            image.put_pixel(x, y, Rgb([255; 3]));
        }
    }
    let page = analyze(&image, vec![block]);
    assert!(
        page.regions[0]
            .bubble
            .interior
            .iter()
            .all(|span| span.y >= 37)
    );
}

#[test]
fn slight_ocr_overhang_and_antialias_fringe_are_erased() {
    let (mut image, block) = fixture([255; 3]);
    image.put_pixel(58, 48, Rgb([0; 3]));
    image.put_pixel(58, 49, Rgb([0; 3]));
    image.put_pixel(58, 47, Rgb([220; 3]));
    let page = analyze(&image, vec![block]);
    erase(&mut image, &page.regions[0].bubble).unwrap();
    assert_eq!(image.get_pixel(58, 47).0, [255; 3]);
}

#[test]
fn out_of_image_and_empty_rectangles_produce_empty_regions() {
    let (image, mut block) = fixture([255; 3]);
    block.bounds.x = u32::MAX;
    block.words[0].bounds = block.bounds;
    let page = analyze(&image, vec![block]);
    assert_eq!(page.regions[0].bubble.interior, [] as [crate::Span; 0]);
    assert_eq!(page.regions[0].bubble.erase, [] as [crate::Span; 0]);
    assert_eq!(
        analyze(&RgbImage::new(0, 0), Vec::new()).regions,
        [] as [crate::Region; 0]
    );
}

#[test]
fn neighboring_text_anchors_have_disjoint_typesetting_interiors() {
    let (image, first) = fixture([255; 3]);
    let mut second = first.clone();
    second.id = 1;
    second.bounds.x += 25;
    second.words[0].bounds = second.bounds;
    let page = analyze(&image, vec![first, second]);
    for a in &page.regions[0].bubble.interior {
        for b in &page.regions[1].bubble.interior {
            assert!(a.y != b.y || a.end <= b.start || b.end <= a.start);
        }
    }
}

#[test]
fn overlapping_block_corners_do_not_claim_neighboring_words() {
    let mut image = RgbImage::from_pixel(360, 240, Rgb([255; 3]));
    let make_block = |id, positions: &[(u32, u32, u32)]| {
        let words: Vec<_> = positions
            .iter()
            .enumerate()
            .map(|(line, &(x, y, width))| Word {
                text: "WORD".into(),
                bounds: Rect {
                    x,
                    y,
                    width,
                    height: 20,
                },
                confidence: 1.0,
                line: line as u32,
            })
            .collect();
        TextBlock {
            id,
            bounds: words.iter().map(|w| w.bounds).reduce(Rect::union).unwrap(),
            text: "WORD".into(),
            words,
        }
    };
    let first = make_block(0, &[(80, 60, 160), (70, 105, 200), (80, 150, 80)]);
    let second = make_block(1, &[(220, 150, 70), (230, 180, 50)]);
    let blocks = [first, second];
    for word in blocks.iter().flat_map(|b| &b.words) {
        for y in word.bounds.y + 2..word.bounds.bottom() - 2 {
            for x in word.bounds.x + 2..word.bounds.right() - 2 {
                if x % 8 < 2 {
                    image.put_pixel(x, y, Rgb([0; 3]));
                }
            }
        }
    }
    for reverse_ids in [false, true] {
        let mut blocks = blocks.to_vec();
        if reverse_ids {
            blocks[0].id = 1;
            blocks[1].id = 0;
        }
        let panel = Some(Rect {
            x: 0,
            y: 0,
            width: 360,
            height: 240,
        });
        let bubbles: Vec<_> = blocks
            .iter()
            .map(|b| locate(&image, b, &TextPartition::new(&blocks), panel, None))
            .collect();
        for (block, bubble) in blocks.iter().zip(&bubbles) {
            for word in &block.words {
                let y = word.bounds.y + word.bounds.height / 2;
                assert!(
                    bubble.interior.iter().any(|s| {
                        s.y == y && s.start <= word.bounds.x && s.end >= word.bounds.right()
                    }),
                    "each source word belongs to its own dialogue"
                );
            }
        }
        for a in &bubbles[0].interior {
            for b in &bubbles[1].interior {
                assert!(a.y != b.y || a.end <= b.start || b.end <= a.start);
            }
        }
    }
}

#[test]
fn text_partition_matches_exhaustive_distances_and_reading_order_ties() {
    let words: Vec<_> = (0..32)
        .map(|i| Word {
            text: "WORD".into(),
            bounds: Rect {
                x: (i * 37) % 130,
                y: (i * 23) % 100,
                width: 4 + i % 25,
                height: 5 + i % 12,
            },
            confidence: 1.0,
            line: i,
        })
        .collect();
    let block = TextBlock {
        id: 0,
        bounds: words.iter().map(|w| w.bounds).reduce(Rect::union).unwrap(),
        text: String::new(),
        words,
    };
    let mut blocks = vec![block.clone(), block.clone(), block];
    for (i, b) in blocks.iter_mut().enumerate() {
        b.id = [8, 3, 12][i];
        b.words
            .retain(|w| w.line % 3 == i as u32 || w.line % 7 == 0);
        b.bounds = b
            .words
            .iter()
            .map(|w| w.bounds)
            .reduce(Rect::union)
            .unwrap();
    }
    let index = TextPartition::new(&blocks);
    let mut hint = index.nodes.len() - 1;
    for y in 0..130 {
        for x in 0..170 {
            let expected = blocks
                .iter()
                .flat_map(|b| {
                    b.words
                        .iter()
                        .map(move |w| (distance_to_rect(w.bounds, x, y), b.id))
                })
                .min()
                .unwrap()
                .1;
            assert_eq!(index.owner(x, y, &mut hint), expected, "{x},{y}");
        }
    }
    blocks.reverse();
    let reversed = TextPartition::new(&blocks);
    let mut reversed_hint = reversed.nodes.len() - 1;
    assert_eq!(
        index.owner(10, 20, &mut hint),
        reversed.owner(10, 20, &mut reversed_hint)
    );
}

#[test]
fn duplicate_word_edges_do_not_create_an_unanchored_layout() {
    let (image, mut block) = fixture([255; 3]);
    block.id = 1;
    let mut competitor = block.clone();
    competitor.id = 0;
    competitor.bounds = Rect {
        x: 51,
        y: 47,
        width: 39,
        height: 20,
    };
    competitor.words[0].bounds = competitor.bounds;
    let bubble = locate(
        &image,
        &block,
        &TextPartition::new(&[competitor, block.clone()]),
        Some(Rect {
            x: 0,
            y: 0,
            width: image.width(),
            height: image.height(),
        }),
        None,
    );
    assert!(
        bubble.interior.is_empty(),
        "the surviving right edge has no source word anchor"
    );
}

#[test]
fn overlapping_layout_does_not_leave_supported_low_contrast_letter_edges() {
    let (mut image, mut block) = fixture([255; 3]);
    block.id = 1;
    // Light raster edges span several pixels, including values deliberately
    // below the glyph-mask >6 contrast cutoff.
    for y in 47..67 {
        for x in 55..97 {
            if image.get_pixel(x, y).0 == [255; 3] && (x + y) % 3 == 0 {
                image.put_pixel(x, y, Rgb([249 + ((x + y) % 6) as u8; 3]));
            }
        }
    }
    // A neighboring unrecognized letter and its pale edge are not ours.
    for y in 45..70 {
        for x in 111..120 {
            image.put_pixel(
                x,
                y,
                Rgb(if (114..117).contains(&x) {
                    [0; 3]
                } else {
                    [252; 3]
                }),
            );
        }
    }
    // Nor is a disconnected near-white drawing mark.
    for y in 75..79 {
        for x in 105..116 {
            image.put_pixel(x, y, Rgb([235; 3]));
        }
    }
    let original = image.clone();
    let mut competitor = block.clone();
    competitor.id = 0;
    let bubble = locate(
        &image,
        &block,
        &TextPartition::new(&[competitor, block.clone()]),
        Some(Rect {
            x: 0,
            y: 0,
            width: image.width(),
            height: image.height(),
        }),
        None,
    );
    assert_eq!(bubble.background, [255; 3]);
    assert!(
        bubble.interior.is_empty(),
        "identical source anchors resolve to one owner"
    );
    erase(&mut image, &bubble).unwrap();
    for y in 47..67 {
        for x in 55..97 {
            assert_eq!(
                image.get_pixel(x, y).0,
                [255; 3],
                "supported edge at {x},{y}"
            );
        }
    }
    let support = expand(block.bounds, 3, 3, image.width(), image.height());
    for (x, y, pixel) in image.enumerate_pixels() {
        if !contains(support, x, y) {
            assert_eq!(
                pixel,
                original.get_pixel(x, y),
                "unknown ink, pale drawing, and border at {x},{y}"
            );
        }
    }
}

#[test]
fn panel_boundary_limits_gutter_without_cutting_real_balloon_sides() {
    let mut image = RgbImage::from_pixel(500, 500, Rgb([255; 3]));
    for (top, bottom) in [(20, 200), (240, 480)] {
        for y in top..bottom {
            for x in 20..480 {
                let border = !(24..476).contains(&x) || !(top + 4..bottom - 4).contains(&y);
                image.put_pixel(x, y, Rgb(if border { [0; 3] } else { [100; 3] }));
            }
        }
    }
    for y in 200..330 {
        for x in 170..330 {
            let d = ((x as f32 - 250.0) / 80.0).powi(2) + ((y as f32 - 255.0) / 75.0).powi(2);
            if d < 1.0 {
                image.put_pixel(x, y, Rgb([255; 3]));
            }
        }
    }
    let bounds = Rect {
        x: 215,
        y: 250,
        width: 70,
        height: 24,
    };
    for y in 250..274 {
        for x in [220, 235, 250, 265, 280] {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    let block = TextBlock {
        id: 0,
        bounds,
        text: "WORDS".into(),
        words: vec![Word {
            text: "WORDS".into(),
            bounds,
            confidence: 95.0,
            line: 0,
        }],
    };
    let page = analyze(&image, vec![block]);
    let bubble = &page.regions[0].bubble;
    assert!(bubble.interior.iter().all(|s| s.y >= 240));
    assert!(
        bubble.bounds.x < bounds.x - 24,
        "the real lateral curve should survive"
    );
    assert!(
        bubble
            .glyphs
            .iter()
            .any(|s| s.y == 260 && s.start <= 250 && s.end > 250)
    );
    let mut overhang = page.regions[0].block.clone();
    overhang.bounds.y = 238;
    overhang.words[0].bounds.y = 238;
    let bubble = locate(
        &image,
        &overhang,
        &TextPartition::new(std::slice::from_ref(&overhang)),
        Some(Rect {
            x: 20,
            y: 240,
            width: 460,
            height: 240,
        }),
        None,
    );
    // A short source overhang must not open a strip across the whole panel.
    for span in bubble.interior.iter().filter(|s| s.y < 240) {
        assert!(span.start >= 209 && span.end <= 291);
    }
}
#[test]
fn paper_completion_keeps_real_outline_and_unassigned_ink_holes() {
    let (mut image, mut block) = fixture([255; 3]);
    block.id = 1;
    // This long outline crosses the measured word neighborhood. Its
    // connected height makes it ineligible for the bounded glyph mask.
    for y in 20..100 {
        image.put_pixel(56, y, Rgb([0; 3]));
    }
    for y in 20..100 {
        image.put_pixel(55, y, Rgb([250; 3]));
    }
    let original = image.clone();
    let mut competitor = block.clone();
    competitor.id = 0;
    let bubble = locate(
        &image,
        &block,
        &TextPartition::new(&[competitor, block.clone()]),
        None,
        None,
    );
    erase(&mut image, &bubble).unwrap();
    for y in 20..100 {
        assert_eq!(image.get_pixel(56, y), original.get_pixel(56, y));
        assert_eq!(image.get_pixel(55, y), original.get_pixel(55, y));
    }
}

#[test]
fn paper_gradient_does_not_let_solid_dark_ink_win_background_vote() {
    let (mut image, mut block) = fixture([255, 235, 140]);
    block.text = "THREE CLEAR WORDS".into();
    block.words = vec![block.words[0].clone(); 3];
    for y in 35..75 {
        for x in 45..115 {
            if image.get_pixel(x, y).0 != [0; 3] {
                image.put_pixel(x, y, Rgb([255, 235, 140 + (y - 35) as u8 * 2]));
            }
        }
    }
    for y in 50..64 {
        for start in [58, 69, 80, 91] {
            for x in start..start + 4 {
                image.put_pixel(x, y, Rgb([0; 3]));
            }
        }
    }
    let (color, tolerance) = estimate_paper_color(&image, &block);
    assert!(color[0] > 240);
    assert!(tolerance >= 35);
}
