use camel::{BackgroundModel, Bubble, Rect, Span, geometry::contours};

#[test]
fn contours_close_at_the_largest_representable_bottom_edge() {
    let bottom = u32::MAX;
    let top = bottom - 1;
    let paths = contours(&[
        Span {
            y: top,
            start: 1,
            end: 3,
        },
        Span {
            y: bottom,
            start: 1,
            end: 3,
        },
    ]);
    assert_eq!(
        paths,
        [vec![[1, top], [3, top], [3, bottom], [1, bottom], [1, top]]]
    );
}

fn bubble_with_glyphs(glyphs: Vec<Span>, width: u32, height: u32) -> Bubble {
    Bubble {
        bounds: Rect {
            x: 0,
            y: 0,
            width,
            height,
        },
        interior: vec![],
        glyphs,
        erase: vec![],
        background: [255; 3],
        background_model: None,
        background_repair: None,
        background_issue: None,
    }
}

#[test]
fn glyph_masks_over_the_persisted_span_limit_cannot_be_saved() {
    let height = 2_000_001;
    let glyphs = (0..height)
        .map(|y| Span {
            y,
            start: 0,
            end: 1,
        })
        .collect();
    let bubble = bubble_with_glyphs(glyphs, 1, height);
    let error = serde_json::to_vec(&bubble).unwrap_err();
    assert!(error.to_string().contains("span count"));
}

#[test]
fn glyph_masks_over_the_persisted_coordinate_budget_cannot_be_saved() {
    let height = 1_600_000;
    let far = 1 << 28;
    // One byte for each row delta and five bytes for each alternating X delta.
    let glyphs = (0..height)
        .map(|y| {
            let start = (y % 2) * far;
            Span {
                y,
                start,
                end: start + 1,
            }
        })
        .collect();
    let bubble = bubble_with_glyphs(glyphs, far + 1, height);
    let error = serde_json::to_vec(&bubble).unwrap_err();
    assert!(error.to_string().contains("decompressed size"));
}

#[test]
fn spans_use_compact_arrays() {
    let span = Span {
        y: 12,
        start: 34,
        end: 56,
    };
    assert_eq!(serde_json::to_string(&span).unwrap(), "[12,34,56]");
    assert_eq!(serde_json::from_str::<Span>("[12,34,56]").unwrap(), span);
}
#[test]
fn glyph_mask_round_trips_source_coordinates() {
    let glyphs = vec![
        Span {
            y: 10,
            start: 30,
            end: 45,
        },
        Span {
            y: 10,
            start: 50,
            end: 63,
        },
        Span {
            y: 11,
            start: 29,
            end: 46,
        },
    ];
    let bubble = Bubble {
        bounds: Rect::default(),
        interior: vec![],
        glyphs: glyphs.clone(),
        erase: vec![],
        background: [255; 3],
        background_model: None,
        background_repair: None,
        background_issue: None,
    };
    let data = serde_json::to_vec(&bubble).unwrap();
    let restored: Bubble = serde_json::from_slice(&data).unwrap();
    assert_eq!(restored.glyphs, glyphs);
}
#[test]
fn glyph_mask_rejects_oversized_decompression_bomb() {
    use base64::Engine as _;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write as _;

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    // > 2_000_000 spans (each 3 zero bytes = 1 span -> 6_000_003 bytes compresses to a few KB).
    let chunk = vec![0u8; 64 * 1024];
    for _ in 0..95 {
        encoder.write_all(&chunk).unwrap();
    }
    let compressed = encoder.finish().unwrap();
    let payload = base64::engine::general_purpose::STANDARD.encode(compressed);
    let json = format!(
        r#"{{"bounds":{{"x":0,"y":0,"width":10,"height":10}},"interior":[],"glyphs":"{payload}","erase":[],"background":[255,255,255]}}"#
    );
    let err = serde_json::from_str::<Bubble>(&json).unwrap_err();
    assert!(
        err.to_string().contains("maximum"),
        "unexpected error: {err}"
    );
}
#[test]
fn old_bubble_metadata_defaults_to_constant_paper() {
    let bubble:Bubble=serde_json::from_str(r#"{"bounds":{"x":0,"y":0,"width":10,"height":10},"interior":[],"erase":[],"background":[255,255,255]}"#).unwrap();
    assert!(bubble.background_model.is_none());
    assert!(bubble.background_repair.is_none());
    assert!(bubble.background_issue.is_none());
}
#[test]
fn background_model_rejects_nonfinite_and_outside_source_coordinates() {
    let mut model = BackgroundModel {
        domain: Rect {
            x: 30,
            y: 40,
            width: 100,
            height: 50,
        },
        coefficients: [[128.0, 20.0, 30.0]; 3],
    };
    assert_eq!(model.color_at(30, 40), Some([78; 3]));
    assert_eq!(model.color_at(130, 50), None);
    assert_eq!(model.color_at(50, 90), None);
    model.coefficients[0][0] = f64::NAN;
    assert_eq!(model.color_at(50, 50), None);
}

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

mod manual_masks {
    use image::{Rgb, RgbImage};

    use super::{Bubble, Rect, Span};
    use camel::{BackgroundModel, BackgroundRepair, geometry, mask::*};

    fn span(y: u32, start: u32, end: u32) -> Span {
        Span { y, start, end }
    }

    fn bubble() -> Bubble {
        Bubble {
            bounds: Rect {
                x: 10,
                y: 10,
                width: 40,
                height: 30,
            },
            interior: (10..40).map(|y| span(y, 10, 50)).collect(),
            glyphs: vec![span(20, 20, 30)],
            erase: vec![span(20, 20, 30)],
            background: [255; 3],
            background_model: None,
            background_repair: None,
            background_issue: None,
        }
    }

    #[test]
    fn spans_are_sorted_merged_and_bounded() {
        let spans = vec![span(3, 5, 8), span(1, 4, 6), span(3, 1, 5), span(3, 9, 10)];
        assert_eq!(
            normalize_spans(spans, (20, 10)).unwrap(),
            [span(1, 4, 6), span(3, 1, 8), span(3, 9, 10)]
        );
        for invalid in [span(0, 4, 4), span(0, 5, 21), span(10, 0, 1)] {
            assert!(matches!(
                normalize_spans(vec![invalid], (20, 10)),
                Err(MaskError::OutsideImage { .. })
            ));
        }
    }

    #[test]
    fn linear_fill_rejects_mask_outside_its_domain() {
        let source = RgbImage::from_pixel(80, 60, Rgb([200; 3]));
        let mut bubble = bubble();
        bubble.background_model = Some(BackgroundModel {
            domain: Rect {
                x: 10,
                y: 10,
                width: 40,
                height: 30,
            },
            coefficients: [[200.0, 0.0, 0.0]; 3],
        });
        let before = bubble.erase.clone();
        assert!(matches!(
            set_erase(&source, &mut bubble, vec![span(20, 5, 15)]),
            Err(MaskError::OutsideModel { .. })
        ));
        assert_eq!(bubble.erase, before);
        set_erase(&source, &mut bubble, vec![span(21, 12, 18)]).unwrap();
        assert_eq!(bubble.erase, [span(21, 12, 18)]);
    }

    #[test]
    fn harmonic_repair_accepts_the_edited_mask() {
        let source = RgbImage::from_fn(80, 60, |x, y| Rgb([(60 + x + y) as u8, 190, 220]));
        let domain = Rect {
            x: 10,
            y: 10,
            width: 40,
            height: 30,
        };
        let mut bubble = bubble();
        bubble.background_repair = Some(BackgroundRepair::HarmonicV1 {
            domain,
            boundary_fingerprint: String::new(),
        });
        set_erase(
            &source,
            &mut bubble,
            vec![span(20, 20, 26), span(21, 20, 26)],
        )
        .unwrap();
        geometry::prepare_erase(&source, &bubble).unwrap();
        assert!(matches!(
            set_erase(&source, &mut bubble, vec![span(20, 5, 26)]),
            Err(MaskError::OutsideRepair(_))
        ));
    }

    #[test]
    fn unresolved_background_rejects_erasing_until_flat_fill() {
        let source = RgbImage::from_pixel(80, 60, Rgb([200; 3]));
        let mut bubble = bubble();
        bubble.erase.clear();
        bubble.background_issue = Some("unsafe".into());
        assert!(matches!(
            set_erase(&source, &mut bubble, vec![span(20, 20, 30)]),
            Err(MaskError::UnresolvedBackground)
        ));
        set_flat_fill(&mut bubble, [10, 20, 30]);
        set_erase(&source, &mut bubble, vec![span(20, 20, 30)]).unwrap();
        assert_eq!(bubble.background, [10, 20, 30]);
        assert!(bubble.background_issue.is_none());
    }

    #[test]
    fn manual_erase_becomes_glyph_evidence_only_when_none_was_detected() {
        let source = RgbImage::from_pixel(80, 60, Rgb([255; 3]));
        let mut detected = bubble();
        set_erase(&source, &mut detected, vec![span(22, 20, 30)]).unwrap();
        assert_eq!(detected.glyphs, [span(20, 20, 30)]);
        let mut manual = bubble();
        manual.glyphs.clear();
        set_erase(&source, &mut manual, vec![span(22, 20, 30)]).unwrap();
        assert_eq!(manual.glyphs, [span(22, 20, 30)]);
    }

    #[test]
    fn interior_edit_grows_bounds_to_contain_the_area() {
        let mut bubble = bubble();
        set_interior(&mut bubble, vec![span(45, 5, 20)], (80, 60)).unwrap();
        assert_eq!(
            bubble.bounds,
            Rect {
                x: 5,
                y: 10,
                width: 45,
                height: 36
            }
        );
        assert!(matches!(
            set_interior(&mut bubble, Vec::new(), (80, 60)),
            Err(MaskError::EmptyInterior)
        ));
    }

    #[test]
    fn rectangle_bubble_samples_border_median_and_clips() {
        let mut image = RgbImage::from_pixel(30, 20, Rgb([240, 230, 220]));
        image.put_pixel(20, 10, Rgb([0, 0, 0]));
        let bubble = rectangle_bubble(
            &image,
            Rect {
                x: 20,
                y: 10,
                width: 20,
                height: 20,
            },
        )
        .unwrap();
        assert_eq!(bubble.background, [240, 230, 220]);
        assert_eq!(
            bubble.bounds,
            Rect {
                x: 20,
                y: 10,
                width: 10,
                height: 10
            }
        );
        assert_eq!(bubble.interior.len(), 10);
        // The one dark pixel is the glyph; the erase mask also covers its neighbours.
        assert_eq!(bubble.glyphs, vec![span(10, 20, 21)]);
        assert_eq!(bubble.erase, vec![span(10, 20, 22), span(11, 20, 22)]);
        assert!(
            rectangle_bubble(
                &image,
                Rect {
                    x: 30,
                    y: 0,
                    width: 5,
                    height: 5
                }
            )
            .is_none()
        );
    }

    #[test]
    fn subtract_removes_blocked_pixels() {
        assert_eq!(
            subtract(
                &[span(1, 0, 10), span(2, 0, 4)],
                &[span(1, 3, 5), span(1, 8, 12)]
            ),
            [span(1, 0, 3), span(1, 5, 8), span(2, 0, 4)]
        );
        assert!(span_bounds(&[span(u32::MAX, 0, 2)]).is_none());
    }
}
