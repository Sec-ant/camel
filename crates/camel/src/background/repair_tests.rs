use super::*;
use crate::BackgroundModel;
use image::Rgb;

fn conflict_region(id: u32, repair: bool, ranges: &[(u32, u32)]) -> crate::Region {
    let bounds = Rect {
        x: id * 10,
        y: 0,
        width: 10,
        height: 10,
    };
    let spans: Vec<_> = ranges
        .iter()
        .map(|&(start, end)| Span { y: 5, start, end })
        .collect();
    crate::Region {
        font_size: None,
        block: crate::TextBlock {
            id,
            bounds,
            words: Vec::new(),
            text: format!("observation {id}"),
        },
        bubble: crate::Bubble {
            bounds,
            interior: spans.clone(),
            glyphs: spans.clone(),
            erase: spans,
            background: [255; 3],
            background_model: None,
            background_repair: repair.then(|| crate::BackgroundRepair::HarmonicV1 {
                domain: Rect {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 10,
                },
                boundary_fingerprint: "fixture".into(),
            }),
            background_issue: None,
        },
        translation: None,
    }
}

fn white_conflict_fixture() -> (RgbImage, crate::Region, Vec<Candidate>) {
    let mut image = RgbImage::from_pixel(400, 400, Rgb([80; 3]));
    for y in 100..150 {
        for x in 100..160 {
            let border = x == 100 || x == 159 || y == 100 || y == 149;
            image.put_pixel(x, y, Rgb(if border { [0; 3] } else { [255; 3] }));
        }
    }
    let mut glyphs = Vec::new();
    for y in 118..130 {
        for start in [114, 120, 138, 144, 150] {
            glyphs.push(Span {
                y,
                start,
                end: start + 2,
            });
            for x in start..start + 2 {
                image.put_pixel(x, y, Rgb([0; 3]));
            }
        }
    }
    let candidates = crate::paper_candidates::candidates(&image);
    assert_eq!(candidates.len(), 1);
    assert!(!candidates[0].colored);
    let words: Vec<_> = [("WE", 112), ("LIVE", 136)]
        .into_iter()
        .map(|(text, x)| crate::Word {
            text: text.into(),
            bounds: Rect {
                x,
                y: 118,
                width: 18,
                height: 12,
            },
            confidence: 50.0,
            line: 0,
        })
        .collect();
    let mut region = conflict_region(0, false, &[]);
    region.block.bounds = words[0].bounds.union(words[1].bounds);
    region.block.text = "WE LIVE".into();
    region.block.words = words;
    region.bubble.bounds = candidates[0].bounds;
    region.bubble.interior = candidates[0].interior.clone();
    region.bubble.erase = candidates[0].interior.clone();
    region.bubble.glyphs = glyphs;
    (image, region, candidates)
}

#[test]
fn real_closed_white_text_does_not_automatically_lose_to_colored_repair() {
    let (image, white, candidates) = white_conflict_fixture();
    let mut colored = conflict_region(1, true, &[]);
    colored.bubble.background = [240, 210, 150];
    colored.bubble.erase = vec![Span {
        y: 120,
        start: 128,
        end: 133,
    }];
    for text in [None, Some("?"), Some("!"), Some("…")] {
        let mut white = white.clone();
        if let Some(text) = text {
            white.block.text = text.into();
            for word in &mut white.block.words {
                word.text = text.into();
            }
        }
        let regions = [white, colored.clone()];
        for order in [[0, 1], [1, 0]] {
            let mut page = Page {
                width: 400,
                height: 400,
                regions: order.map(|i| regions[i].clone()).to_vec(),
            };
            let mut evidence = order.map(|i| i == 1);
            support_conflicting_white_paper(&image, &page, &candidates, &mut evidence);
            assert_eq!(evidence, [true, true]);
            resolve_repair_conflicts(&mut page, &evidence, &[]);
            for region in &page.regions {
                assert!(region.bubble.background_issue.is_some());
                assert_eq!(region.bubble.erase, [] as [crate::Span; 0]);
                assert_eq!(region.bubble.interior, [] as [crate::Span; 0]);
                let original = &regions[region.block.id as usize];
                assert_eq!(region.block.text, original.block.text);
                assert_eq!(region.bubble.glyphs, original.bubble.glyphs);
            }
        }
    }
}

#[test]
fn speculative_local_repair_does_not_displace_existing_text() {
    let original = conflict_region(0, false, &[(10, 30)]);
    let recovered = conflict_region(1, true, &[(20, 40)]);
    for order in [[0, 1], [1, 0]] {
        let regions = [original.clone(), recovered.clone()];
        let mut page = Page {
            width: 100,
            height: 100,
            regions: order.map(|i| regions[i].clone()).to_vec(),
        };
        let fallback = order.map(|i| i == 1);
        resolve_repair_conflicts(&mut page, &[false, false], &fallback);
        for region in &page.regions {
            if region.block.id == 0 {
                assert!(region.bubble.background_issue.is_none());
                assert_ne!(region.bubble.erase, [] as [crate::Span; 0]);
            } else {
                assert!(region.bubble.background_issue.is_some());
                assert_eq!(region.bubble.erase, [] as [crate::Span; 0]);
            }
        }
    }
}

#[test]
fn closed_white_evidence_requires_owned_ink_and_full_component_support() {
    let (image, region, mut candidates) = white_conflict_fixture();
    assert!(enclosed_white_text(&image, &region, &candidates));
    for text in ["?", "!", "…", "—"] {
        let mut punctuation = region.clone();
        punctuation.block.text = text.into();
        for word in &mut punctuation.block.words {
            word.text = text.into();
        }
        assert!(enclosed_white_text(&image, &punctuation, &candidates));
    }
    let mut no_ink = image.clone();
    for span in &region.bubble.glyphs {
        for x in span.start..span.end {
            no_ink.put_pixel(x, span.y, Rgb([255; 3]));
        }
    }
    assert!(!enclosed_white_text(&no_ink, &region, &candidates));
    let mut borrowed = region.clone();
    borrowed.bubble.glyphs = vec![Span {
        y: 100,
        start: 100,
        end: 160,
    }];
    assert!(!enclosed_white_text(&image, &borrowed, &candidates));
    // A candidate box and word center still agree after cutting this notch,
    // but the source word is no longer enclosed by that paper component.
    candidates[0].interior.retain(|span| span.y != 118);
    assert!(!enclosed_white_text(&image, &region, &candidates));
}

#[test]
fn repair_conflicts_use_paper_evidence_without_changing_other_glyphs() {
    let regions = [
        conflict_region(0, true, &[(10, 20)]),
        conflict_region(1, false, &[(15, 18), (35, 38)]),
        conflict_region(2, false, &[(18, 19)]),
        conflict_region(3, true, &[(35, 45)]),
    ];
    for a in 0..4 {
        for b in 0..4 {
            for c in 0..4 {
                for d in 0..4 {
                    let order = [a, b, c, d];
                    if order
                        .iter()
                        .enumerate()
                        .any(|(i, v)| order[..i].contains(v))
                    {
                        continue;
                    }
                    let mut page = Page {
                        width: 100,
                        height: 10,
                        regions: order.map(|i| regions[i].clone()).to_vec(),
                    };
                    let evidence: Vec<_> = order.map(|i| i == 0 || i == 3).to_vec();
                    resolve_repair_conflicts(&mut page, &evidence, &[]);
                    for region in &page.regions {
                        let original = &regions[region.block.id as usize];
                        assert_eq!(region.block.text, original.block.text);
                        assert_eq!(region.bubble.glyphs, original.bubble.glyphs);
                        if [1, 2].contains(&region.block.id) {
                            assert!(region.bubble.background_issue.is_some());
                            assert_eq!(region.bubble.interior, [] as [crate::Span; 0]);
                            assert_eq!(region.bubble.erase, [] as [crate::Span; 0]);
                        } else {
                            assert!(region.bubble.background_issue.is_none());
                            assert_eq!(
                                serde_json::to_value(&region.bubble).unwrap(),
                                serde_json::to_value(&original.bubble).unwrap()
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn independently_supported_conflict_chain_is_explicit_in_every_order() {
    let regions = [
        conflict_region(0, true, &[(10, 20)]),
        conflict_region(1, false, &[(15, 18), (35, 38)]),
        conflict_region(2, false, &[(18, 19)]),
        conflict_region(3, true, &[(35, 45)]),
    ];
    let mut reference = None;
    for order in [[0, 1, 2, 3], [3, 2, 1, 0], [1, 3, 0, 2], [2, 0, 3, 1]] {
        let mut page = Page {
            width: 100,
            height: 10,
            regions: order.map(|i| regions[i].clone()).to_vec(),
        };
        // B has independent linear-paper evidence as well as A/D's
        // repairs. A-B and B-D must both be reported, even if B is rejected.
        let evidence = order.map(|i| i != 2);
        resolve_repair_conflicts(&mut page, &evidence, &[]);
        let outcomes: std::collections::BTreeMap<_, _> = page
            .regions
            .iter()
            .map(|r| {
                assert_eq!(r.bubble.erase, [] as [crate::Span; 0]);
                assert_eq!(r.bubble.interior, [] as [crate::Span; 0]);
                assert!(r.bubble.background_repair.is_none());
                (r.block.id, r.bubble.background_issue.clone().unwrap())
            })
            .collect();
        if let Some(reference) = &reference {
            assert_eq!(&outcomes, reference);
        } else {
            reference = Some(outcomes);
        }
    }
}
fn fixture(textured: bool) -> (RgbImage, Rect, Vec<Span>, Vec<Span>) {
    let bounds = Rect {
        x: 20,
        y: 30,
        width: 200,
        height: 80,
    };
    let model = BackgroundModel {
        domain: bounds,
        coefficients: [[230.0, 0.0, 8.0], [200.0, 3.0, 15.0], [140.0, 0.0, 35.0]],
    };
    let mut image = RgbImage::from_pixel(260, 150, Rgb([40; 3]));
    let mut inside = Vec::new();
    for y in bounds.y..bounds.bottom() {
        inside.push(Span {
            y,
            start: bounds.x,
            end: bounds.right(),
        });
        for x in bounds.x..bounds.right() {
            let color = if textured && ((x / 12 + y / 9) % 2 == 0) {
                [180, 130, 80]
            } else {
                model.color_at(x, y).unwrap()
            };
            image.put_pixel(x, y, Rgb(color));
        }
    }
    let mut glyphs = Vec::new();
    for y in 55..75 {
        for x in [55, 85, 115, 145, 175] {
            glyphs.push(Span {
                y,
                start: x,
                end: x + 5,
            });
            for px in x..x + 5 {
                image.put_pixel(px, y, Rgb([10; 3]));
            }
        }
    }
    (image, bounds, inside, glyphs)
}
#[test]
fn caption_fit_recovers_lettering_missing_from_the_initial_mask() {
    let (image, bounds, inside, glyphs) = fixture(false);
    let word = Rect {
        x: 55,
        y: 55,
        width: 125,
        height: 20,
    };
    let (model, erase) = fit_paper(&image, bounds, &inside, &[], &[word], true)
        .unwrap()
        .unwrap();
    for glyph in &glyphs {
        for x in glyph.start..glyph.end {
            assert!(
                erase
                    .iter()
                    .any(|s| s.y == glyph.y && s.start <= x && x < s.end)
            );
        }
    }
    assert!(erase.iter().map(|s| s.end - s.start).sum::<u32>() < bounds.width * bounds.height / 2);
    for y in [35, 95] {
        for x in [30, 120, 210] {
            let actual = model.color_at(x, y).unwrap();
            let expected = image.get_pixel(x, y).0;
            assert!(
                actual
                    .into_iter()
                    .zip(expected)
                    .all(|(a, b)| a.abs_diff(b) <= 2)
            );
        }
    }
}

#[test]
fn short_caption_uses_paper_evidence_independently_of_ocr_score() {
    let (image, bounds, interior, glyphs) = fixture(false);
    let word_bounds = Rect {
        x: 55,
        y: 55,
        width: 125,
        height: 20,
    };
    let candidate = Candidate {
        bounds,
        interior: interior.clone(),
        colored: true,
    };
    let mut accepted = None;
    for score in [0.0, 0.9, 90.0] {
        let mut page = Page {
            width: image.width(),
            height: image.height(),
            regions: vec![crate::Region {
                font_size: None,
                block: crate::TextBlock {
                    id: 0,
                    bounds: word_bounds,
                    text: "CITY".into(),
                    words: vec![crate::Word {
                        text: "CITY".into(),
                        bounds: word_bounds,
                        confidence: score,
                        line: 0,
                    }],
                },
                bubble: crate::Bubble {
                    bounds,
                    interior: interior.clone(),
                    glyphs: glyphs.clone(),
                    erase: interior.clone(),
                    background: [230, 200, 140],
                    background_model: None,
                    background_repair: None,
                    background_issue: None,
                },
                translation: None,
            }],
        };
        prepare(&image, &mut page, std::slice::from_ref(&candidate));
        let bubble = &page.regions[0].bubble;
        assert!(bubble.background_issue.is_none());
        assert!(bubble.background_model.is_some());
        let mut clean = image.clone();
        crate::erasure::erase(&mut clean, bubble).unwrap();
        for y in 0..image.height() {
            for x in 0..image.width() {
                let expected = if interior
                    .iter()
                    .any(|s| s.y == y && s.start <= x && x < s.end)
                {
                    bubble
                        .background_model
                        .as_ref()
                        .unwrap()
                        .color_at(x, y)
                        .unwrap()
                } else {
                    image.get_pixel(x, y).0
                };
                assert_eq!(
                    clean.get_pixel(x, y).0,
                    expected,
                    "caption surface or exterior changed incorrectly at {x},{y}"
                );
            }
        }
        let value = serde_json::to_value(bubble).unwrap();
        if let Some(previous) = &accepted {
            assert_eq!(previous, &value);
        }
        accepted = Some(value);

        let mut drawing = image.clone();
        for y in 88..100 {
            for x in 160..178 {
                drawing.put_pixel(x, y, Rgb([10; 3]));
            }
        }
        prepare(&drawing, &mut page, std::slice::from_ref(&candidate));
        assert!(page.regions[0].bubble.background_issue.is_some());
        assert_eq!(page.regions[0].bubble.erase, [] as [crate::Span; 0]);
    }
}

#[test]
fn reconstructs_gradient_only_on_glyph_fringe_and_respects_source_coordinates() {
    let (image, bounds, inside, glyphs) = fixture(false);
    let (model, erase) = fit_paper(
        &image,
        bounds,
        &inside,
        &glyphs,
        &[Rect {
            x: 55,
            y: 55,
            width: 125,
            height: 20,
        }],
        true,
    )
    .unwrap()
    .unwrap();
    assert!(erase.iter().map(|s| s.end - s.start).sum::<u32>() < bounds.width * bounds.height / 2);
    assert!(erase.iter().all(|s| s.y >= bounds.y
        && s.y < bounds.bottom()
        && s.start >= bounds.x
        && s.end <= bounds.right()));
    assert_eq!(model.color_at(10, 50), None);
    assert!(model.color_at(55, 60).unwrap()[2] > 100);
    let serialized = serde_json::to_string(&model).unwrap();
    let loaded = serde_json::from_str::<BackgroundModel>(&serialized).unwrap();
    for y in bounds.y..bounds.bottom() {
        for x in bounds.x..bounds.right() {
            assert_eq!(model.color_at(x, y), loaded.color_at(x, y));
        }
    }
    let bubble = crate::Bubble {
        bounds,
        interior: inside,
        glyphs,
        erase,
        background: [0; 3],
        background_model: Some(model),
        background_repair: None,
        background_issue: None,
    };
    let mut clean = image.clone();
    crate::erasure::erase(&mut clean, &bubble).unwrap();
    for y in 0..image.height() {
        for x in 0..image.width() {
            if bubble
                .erase
                .iter()
                .any(|s| s.y == y && (s.start..s.end).contains(&x))
            {
                assert_eq!(
                    clean.get_pixel(x, y).0,
                    bubble
                        .background_model
                        .as_ref()
                        .unwrap()
                        .color_at(x, y)
                        .unwrap()
                );
            } else {
                assert_eq!(clean.get_pixel(x, y), image.get_pixel(x, y));
            }
        }
    }
}
#[test]
fn constant_colored_paper_still_rejects_overhangs_and_unassigned_ink() {
    let (mut image, bounds, inside, glyphs) = fixture(false);
    for span in &inside {
        for x in span.start..span.end {
            image.put_pixel(x, span.y, Rgb([230, 200, 140]));
        }
    }
    for span in &glyphs {
        for x in span.start..span.end {
            image.put_pixel(x, span.y, Rgb([10; 3]));
        }
    }
    let words = [Rect {
        x: 55,
        y: 55,
        width: 125,
        height: 20,
    }];
    assert!(
        fit_paper(&image, bounds, &inside, &glyphs, &words, true)
            .unwrap()
            .is_none()
    );
    let overhang = [Rect {
        x: bounds.x - 2,
        y: 55,
        width: 125,
        height: 20,
    }];
    assert!(
        fit_paper(&image, bounds, &inside, &glyphs, &overhang, true)
            .unwrap_err()
            .contains("lettering extends")
    );
    let mut crossing = glyphs.clone();
    crossing.push(Span {
        y: 60,
        start: bounds.x - 2,
        end: bounds.x + 2,
    });
    assert!(
        fit_paper(&image, bounds, &inside, &crossing, &words, true)
            .unwrap_err()
            .contains("glyph mask extends")
    );
    for y in 100..103 {
        for x in 210..213 {
            image.put_pixel(x, y, Rgb([10; 3]));
        }
    }
    assert!(
        fit_paper(&image, bounds, &inside, &glyphs, &words, true)
            .unwrap_err()
            .contains("unassigned")
    );
}

#[test]
fn independent_caption_paper_restores_ink_holes_missing_from_layout_mask() {
    let (mut image, bounds, paper, glyphs) = fixture(false);
    for y in 60..63 {
        for x in 65..67 {
            image.put_pixel(x, y, Rgb([10; 3]));
        }
    }
    let interior: Vec<_> = paper
        .iter()
        .flat_map(|span| {
            if (60..63).contains(&span.y) {
                vec![
                    Span {
                        y: span.y,
                        start: span.start,
                        end: 65,
                    },
                    Span {
                        y: span.y,
                        start: 67,
                        end: span.end,
                    },
                ]
            } else {
                vec![*span]
            }
        })
        .collect();
    let words = [("THREE", 55, 40), ("CLEAR", 95, 40), ("WORDS", 135, 45)]
        .into_iter()
        .map(|(text, x, width)| crate::Word {
            text: text.into(),
            bounds: Rect {
                x,
                y: 55,
                width,
                height: 20,
            },
            confidence: 95.0,
            line: 0,
        })
        .collect();
    let bubble = crate::Bubble {
        bounds,
        interior: interior.clone(),
        glyphs,
        erase: interior,
        background: [230, 200, 140],
        background_model: None,
        background_repair: None,
        background_issue: None,
    };
    let mut page = Page {
        width: image.width(),
        height: image.height(),
        regions: vec![crate::Region {
            font_size: None,
            block: crate::TextBlock {
                id: 0,
                bounds,
                text: "THREE CLEAR WORDS".into(),
                words,
            },
            bubble,
            translation: None,
        }],
    };
    prepare(
        &image,
        &mut page,
        &[Candidate {
            bounds,
            interior: paper,
            colored: true,
        }],
    );
    let bubble = &page.regions[0].bubble;
    assert!(
        bubble.background_model.is_some(),
        "{:?}",
        bubble.background_issue
    );
    assert!(
        bubble
            .erase
            .iter()
            .any(|s| s.y == 61 && (s.start..s.end).contains(&65))
    );
    assert!(
        bubble
            .interior
            .iter()
            .any(|s| s.y == 61 && (s.start..s.end).contains(&65))
    );
}

#[test]
fn local_paper_recovers_missed_glyph_bits_but_does_not_erase_unassigned_drawing() {
    let (mut image, bounds, inside, glyphs) = fixture(false);
    let words = [Rect {
        x: 55,
        y: 55,
        width: 125,
        height: 20,
    }];
    for y in 60..63 {
        for x in 65..67 {
            image.put_pixel(x, y, Rgb([10; 3]));
        }
    }
    let (_, erase) = fit_paper(&image, bounds, &inside, &glyphs, &words, true)
        .unwrap()
        .unwrap();
    assert!(
        erase
            .iter()
            .any(|s| s.y == 61 && (s.start..s.end).contains(&65))
    );
    for y in 100..103 {
        for x in 210..213 {
            image.put_pixel(x, y, Rgb([10; 3]));
        }
    }
    let error = fit_paper(&image, bounds, &inside, &glyphs, &words, true).unwrap_err();
    assert!(error.contains("unassigned"), "{error}");
}

#[test]
fn rejects_texture_unenclosed_gradient_and_missing_spatial_support() {
    let (image, bounds, inside, glyphs) = fixture(true);
    fit_paper(&image, bounds, &inside, &glyphs, &[], true).unwrap_err();
    let (image, bounds, inside, glyphs) = fixture(false);
    fit_paper(&image, bounds, &inside, &glyphs, &[], false).unwrap_err();
    fit_paper(&image, bounds, &inside[..3], &glyphs, &[], true).unwrap_err();
}
