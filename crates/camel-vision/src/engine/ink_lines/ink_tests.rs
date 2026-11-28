use super::*;
use image::Rgb;

#[test]
fn mixed_type_sizes_keep_both_heading_and_body_rows() {
    let image = RgbImage::from_fn(160, 170, |x, y| {
        let heading = [15, 55, 95].into_iter().any(|top| {
            (top..top + 30).contains(&y)
                && [20, 45, 70, 95]
                    .into_iter()
                    .any(|left| (left..left + 15).contains(&x))
        });
        let body =
            (140..150).contains(&y) && (0..14).any(|n| (20 + n * 8..25 + n * 8).contains(&x));
        Rgb([if heading || body { 0 } else { 255 }; 3])
    });
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 10,
            y: 5,
            width: 140,
            height: 155,
        },
    );
    let rows = ink.lines();
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(
        rows.iter().map(|r| r.y).collect::<Vec<_>>(),
        [15, 55, 95, 140]
    );
}

#[test]
fn punctuation_majority_keeps_the_short_utterances_letter() {
    for mark_y in [28, 37] {
        let image = RgbImage::from_fn(110, 70, |x, y| {
            let letter = (20..26).contains(&x) && (20..40).contains(&y);
            let marks = (mark_y..mark_y + 4).contains(&y)
                && [35, 44, 53]
                    .into_iter()
                    .any(|left| (left..left + 4).contains(&x));
            Rgb([if letter || marks { 0 } else { 255 }; 3])
        });
        let mut ink = Ink::new(
            &image,
            Rect {
                x: 10,
                y: 10,
                width: 90,
                height: 50,
            },
        );
        assert_eq!(
            ink.lines(),
            [Rect {
                x: 20,
                y: 20,
                width: 37,
                height: 20.max(mark_y + 4 - 20)
            }]
        );
        assert!(ink.contains(22, 20));
        assert!(ink.contains(54, mark_y));
    }
}

#[test]
fn aligned_letters_outweigh_marks_above_and_below_their_band() {
    let image = RgbImage::from_fn(110, 70, |x, y| {
        let letters = (20..40).contains(&y)
            && [35, 47, 59]
                .into_iter()
                .any(|left| (left..left + 6).contains(&x));
        let rays = [18, 28, 38]
            .into_iter()
            .any(|top| (top..top + 4).contains(&y))
            && ((20..27).contains(&x) || (73..80).contains(&x));
        Rgb([if letters || rays { 0 } else { 255 }; 3])
    });
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 10,
            y: 10,
            width: 85,
            height: 45,
        },
    )
    .in_bubble();
    let lines = ink.lines();
    assert_eq!(lines.len(), 1);
    for x in [35, 47, 59] {
        assert!(ink.contains(x, 20));
    }
}

#[test]
fn punctuation_follows_body_spans_without_chaining_between_rows() {
    let image = RgbImage::from_fn(130, 110, |x, y| {
        let upper = (20..40).contains(&y)
            && [20, 35, 50]
                .into_iter()
                .any(|left| (left..left + 5).contains(&x));
        let lower = (50..70).contains(&y)
            && [20, 35]
                .into_iter()
                .any(|left| (left..left + 5).contains(&x));
        let comma = (56..60).contains(&x) && (38..48).contains(&y);
        let first_speck = (88..90).contains(&x) && (55..58).contains(&y);
        let next_speck = (96..98).contains(&x) && (74..77).contains(&y);
        Rgb([if upper || lower || comma || first_speck || next_speck {
            0
        } else {
            255
        }; 3])
    });
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 10,
            y: 10,
            width: 110,
            height: 80,
        },
    );
    assert_eq!(
        ink.lines(),
        [
            Rect {
                x: 20,
                y: 20,
                width: 40,
                height: 28
            },
            Rect {
                x: 20,
                y: 50,
                width: 20,
                height: 20
            }
        ]
    );
    assert!(ink.contains(56, 47));
    assert!(!ink.contains(88, 55));
    assert!(!ink.contains(96, 74));
}

#[test]
fn punctuation_chooses_the_nearby_run_on_a_shared_baseline() {
    let image = RgbImage::from_fn(260, 90, |x, y| {
        let letters = (20..40).contains(&y)
            && [20, 35, 180, 195]
                .into_iter()
                .any(|left| (left..left + 5).contains(&x));
        let period = (205..208).contains(&x) && (38..41).contains(&y);
        Rgb([if letters || period { 0 } else { 255 }; 3])
    });
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 10,
            y: 10,
            width: 225,
            height: 55,
        },
    );
    assert_eq!(
        ink.lines(),
        [
            Rect {
                x: 20,
                y: 20,
                width: 20,
                height: 20
            },
            Rect {
                x: 180,
                y: 20,
                width: 28,
                height: 21
            }
        ]
    );
    assert!(ink.contains(205, 40));
}

#[test]
fn descending_comma_stays_with_the_upper_baseline_when_rows_overlap() {
    let image = RgbImage::from_fn(120, 100, |x, y| {
        let upper = (20..42).contains(&y)
            && [20, 35, 50]
                .into_iter()
                .any(|left| (left..left + 5).contains(&x));
        let lower = (45..69).contains(&y)
            && [20, 35, 50, 65]
                .into_iter()
                .any(|left| (left..left + 5).contains(&x));
        let comma = (59..63).contains(&x) && (37..46).contains(&y);
        Rgb([if upper || lower || comma { 0 } else { 255 }; 3])
    });
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 10,
            y: 10,
            width: 90,
            height: 70,
        },
    );
    assert_eq!(
        ink.lines(),
        [
            Rect {
                x: 20,
                y: 20,
                width: 43,
                height: 26
            },
            Rect {
                x: 20,
                y: 45,
                width: 50,
                height: 24
            }
        ]
    );
    assert!(ink.contains(59, 45));
}

#[test]
fn detached_small_text_keeps_its_own_row() {
    let image = RgbImage::from_fn(180, 110, |x, y| {
        let normal = (20..40).contains(&y)
            && [20, 35, 50]
                .into_iter()
                .any(|left| (left..left + 5).contains(&x));
        let small = (130..134).contains(&x) && (70..80).contains(&y);
        Rgb([if normal || small { 0 } else { 255 }; 3])
    });
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 10,
            y: 10,
            width: 150,
            height: 85,
        },
    );
    assert_eq!(
        ink.lines(),
        [
            Rect {
                x: 20,
                y: 20,
                width: 35,
                height: 20
            },
            Rect {
                x: 130,
                y: 70,
                width: 4,
                height: 10
            }
        ]
    );
}

#[test]
fn clipped_initial_does_not_absorb_a_shape_spanning_staggered_rows() {
    let mut image = RgbImage::from_pixel(120, 90, Rgb([255; 3]));
    for y in 15..45 {
        for x in 18..23 {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    for y in (15..20).chain(27..32) {
        for x in 23..33 {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    for y in 15..25 {
        for x in 75..81 {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    for y in 35..45 {
        for x in (38..44).chain(51..57).chain(64..70) {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 25,
            y: 10,
            width: 60,
            height: 50,
        },
    );
    assert_eq!(
        ink.lines(),
        [
            Rect {
                x: 75,
                y: 15,
                width: 6,
                height: 10
            },
            Rect {
                x: 38,
                y: 35,
                width: 32,
                height: 10
            }
        ]
    );
    assert!(!ink.contains(18, 15));
}

#[test]
fn paper_support_keeps_thin_letters_counters_and_neighboring_bubbles() {
    let image = RgbImage::from_fn(140, 120, |x, y| {
        let main_letters =
            (20..35).contains(&y) && ((25..29).contains(&x) || (40..44).contains(&x) || x == 60);
        let punctuation = (68..70).contains(&x) && (33..35).contains(&y);
        let divider = (70..73).contains(&y);
        let bubble = (95..135).contains(&x) && (76..116).contains(&y);
        let bubble_edge = bubble && (!(97..133).contains(&x) || !(78..114).contains(&y));
        let second_letters = (84..99).contains(&y) && ((103..107).contains(&x) || x == 119);
        let art = (84..99).contains(&y) && (x == 25 || x == 31);
        let ring = (55..69).contains(&x)
            && (84..99).contains(&y)
            && (x == 55 || x == 68 || y == 84 || y == 98);
        let inner_c =
            (59..65).contains(&x) && (88..95).contains(&y) && (x == 59 || y == 88 || y == 94);
        Rgb(
            if main_letters
                || punctuation
                || divider
                || bubble_edge
                || second_letters
                || art
                || ring
                || inner_c
            {
                [0; 3]
            } else if y < 70 || bubble {
                [255; 3]
            } else {
                [240, 170, 170]
            },
        )
    });
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 10,
            y: 10,
            width: 120,
            height: 105,
        },
    );
    assert_eq!(ink.lines().len(), 2);
    for (x, y) in [
        (25, 20),
        (60, 20),
        (68, 33),
        (103, 84),
        (119, 84),
        (55, 84),
        (59, 88),
    ] {
        assert!(ink.contains(x, y), "letter or punctuation lost at {x},{y}");
    }
    for (x, y) in [(25, 84), (31, 84)] {
        assert!(!ink.contains(x, y), "outside hairline retained at {x},{y}");
    }
}

#[test]
fn uniformly_thin_lettering_does_not_require_a_thicker_anchor() {
    let image = RgbImage::from_fn(100, 70, |x, y| {
        let letter = [20, 35, 50].into_iter().any(|left| {
            (left..left + 9).contains(&x)
                && (20..35).contains(&y)
                && (x == left || x == left + 8 || y == 27)
        });
        Rgb([if letter { 0 } else { 255 }; 3])
    });
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 15,
            y: 15,
            width: 50,
            height: 25,
        },
    );
    assert_eq!(
        ink.lines(),
        [Rect {
            x: 20,
            y: 20,
            width: 39,
            height: 15
        }]
    );
    for x in [20, 35, 50] {
        assert!(ink.contains(x, 20));
        assert!(ink.contains(x + 4, 27));
    }
}

#[test]
fn symbols_on_supported_paper_keep_detached_thin_inner_letters() {
    for thickness in [1, 3] {
        let image = RgbImage::from_fn(120, 70, |x, y| {
            let ring = (70..93).contains(&x)
                && (20..43).contains(&y)
                && (!(70 + thickness..93 - thickness).contains(&x)
                    || !(20 + thickness..43 - thickness).contains(&y));
            let inner =
                (76..86).contains(&x) && (26..37).contains(&y) && (x == 76 || y == 26 || y == 36);
            let body = (20..25).contains(&x) && (20..35).contains(&y);
            Rgb([if ring || inner || body { 0 } else { 255 }; 3])
        });
        let mut ink = Ink::new(
            &image,
            Rect {
                x: 10,
                y: 10,
                width: 95,
                height: 45,
            },
        );
        ink.lines();
        assert!(ink.contains(70, 20), "symbol outline lost");
        assert!(
            ink.contains(76, 30),
            "thin inner letter lost inside {thickness}px outline"
        );
    }
}

#[test]
fn segmentation_tracks_coordinates_and_foreground_polarity() {
    for (paper, text) in [
        ([240; 3], [20; 3]),
        ([20; 3], [240; 3]),
        ([255; 3], [255, 40, 0]),
        ([255; 3], [0, 180, 255]),
        ([225; 3], [255, 0, 120]),
        ([35, 120, 190], [5; 3]),
    ] {
        let mut image = RgbImage::from_pixel(80, 60, Rgb(paper));
        for y in (15..25).chain(35..45) {
            for x in (20..30).chain(38..48) {
                image.put_pixel(x, y, Rgb(text));
            }
        }
        let mut ink = Ink::new(
            &image,
            Rect {
                x: 10,
                y: 10,
                width: 50,
                height: 40,
            },
        );
        let lines = ink.lines();
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            Rect {
                x: 20,
                y: 15,
                width: 28,
                height: 10
            }
        );
        assert_eq!(ink.separator(lines[0], 38, 20), 37);
        assert_eq!(
            ink.tighten(Rect {
                x: 30,
                y: 15,
                width: 8,
                height: 10
            }),
            None
        );
    }
}

#[test]
fn staggered_lines_do_not_require_an_empty_horizontal_row() {
    let mut image = RgbImage::from_pixel(80, 60, Rgb([255; 3]));
    for (x, y) in [(10, 15), (25, 17), (45, 24), (60, 26)] {
        for yy in y..y + 10 {
            for xx in x..x + 7 {
                image.put_pixel(xx, yy, Rgb([0; 3]));
            }
        }
    }
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 0,
            y: 0,
            width: 80,
            height: 60,
        },
    );
    let lines = ink.lines();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        Rect {
            x: 10,
            y: 15,
            width: 22,
            height: 12
        }
    );
    assert_eq!(
        lines[1],
        Rect {
            x: 45,
            y: 24,
            width: 22,
            height: 12
        }
    );
}

#[test]
fn distant_ink_does_not_expand_a_line_across_the_page() {
    let mut image = RgbImage::from_pixel(1000, 80, Rgb([255; 3]));
    for (x, y, width, height) in [
        (20, 20, 8, 12),
        (35, 21, 8, 12),
        (500, 22, 7, 12),
        (950, 30, 3, 3),
    ] {
        for yy in y..y + height {
            for xx in x..x + width {
                image.put_pixel(xx, yy, Rgb([0; 3]));
            }
        }
    }
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 0,
            y: 0,
            width: 1000,
            height: 80,
        },
    );
    let lines = ink.lines();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        Rect {
            x: 20,
            y: 20,
            width: 23,
            height: 13
        }
    );
    assert_eq!(
        lines[1],
        Rect {
            x: 500,
            y: 22,
            width: 7,
            height: 12
        }
    );
}

#[test]
fn touching_glyphs_between_lines_are_split_instead_of_dropped() {
    let mut image = RgbImage::from_pixel(100, 70, Rgb([255; 3]));
    for y in (20..30).chain(33..43) {
        for x in (15..20).chain(26..31).chain(37..42).chain(48..53) {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    for y in 29..34 {
        image.put_pixel(50, y, Rgb([0; 3]));
    }
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 5,
            y: 10,
            width: 60,
            height: 45,
        },
    );
    let lines = ink.lines();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].right(), 53);
    assert_eq!(lines[1].right(), 53);
    assert!(lines[0].bottom() <= lines[1].y);
    assert_eq!(lines[0].y, 20);
    assert_eq!(lines[1].bottom(), 43);
}

#[test]
fn drop_cap_belongs_to_the_first_of_two_real_text_rows() {
    for (paper, letter) in [([255; 3], [0; 3]), ([20, 80, 130], [255; 3])] {
        for letters_per_row in [1, 3] {
            let mut image = RgbImage::from_pixel(100, 70, Rgb(paper));
            for y in 20..46 {
                for x in 20..34 {
                    image.put_pixel(x, y, Rgb(letter));
                }
            }
            for top in [20, 36] {
                for n in 0..letters_per_row {
                    for y in top..top + 10 {
                        for x in 40 + n * 10..45 + n * 10 {
                            image.put_pixel(x, y, Rgb(letter));
                        }
                    }
                }
            }
            let original = image.clone();
            let mut ink = Ink::new(
                &image,
                Rect {
                    x: 15,
                    y: 15,
                    width: 70,
                    height: 40,
                },
            );
            let lines = ink.lines();
            if letters_per_row == 1 {
                assert!(lines.iter().all(|&line| ink.drop_cap(line).is_none()));
                continue;
            }
            assert_eq!(lines.len(), 2);
            assert_eq!(
                lines[0],
                Rect {
                    x: 40,
                    y: 20,
                    width: 25,
                    height: 10
                }
            );
            assert_eq!(
                lines[1],
                Rect {
                    x: 40,
                    y: 36,
                    width: 25,
                    height: 10
                }
            );
            assert_eq!(
                ink.drop_cap(lines[0]),
                Some(Rect {
                    x: 20,
                    y: 20,
                    width: 14,
                    height: 26
                })
            );
            assert!(ink.drop_cap(lines[1]).is_none());
            let (crop, offset) = ink.recognition_crop(&image, lines[0]);
            assert_eq!(offset, 11);
            let offset = u32::try_from(offset).unwrap();
            assert_eq!(crop.dimensions(), (36, 10));
            for y in 0..10 {
                for x in 0..25 {
                    assert_eq!(
                        crop.get_pixel(offset + x, y),
                        image.get_pixel(40 + x, 20 + y)
                    );
                }
            }
            assert_eq!(image, original);
            assert_eq!(
                ink.tighten(Rect {
                    x: 20,
                    y: 20,
                    width: 14,
                    height: 26
                })
                .unwrap()
                .height,
                26
            );
        }
    }
}

#[test]
fn clipped_initial_expands_one_baseline_without_absorbing_multiline_art() {
    for extra_line in [false, true] {
        let mut image = RgbImage::from_pixel(120, 90, Rgb([255; 3]));
        for y in 15..45 {
            for x in 18..23 {
                image.put_pixel(x, y, Rgb([0; 3]));
            }
        }
        for y in (15..20).chain(27..32) {
            for x in 23..33 {
                image.put_pixel(x, y, Rgb([0; 3]));
            }
        }
        for top in if extra_line { vec![15, 35] } else { vec![35] } {
            for y in top..top + 10 {
                for x in (38..44).chain(51..57).chain(64..70) {
                    image.put_pixel(x, y, Rgb([0; 3]));
                }
            }
        }
        if !extra_line {
            for y in 15..19 {
                for x in 36..120 {
                    image.put_pixel(x, y, Rgb([0; 3]));
                }
            }
        }
        let mut ink = Ink::new(
            &image,
            Rect {
                x: 25,
                y: 10,
                width: 60,
                height: 50,
            },
        );
        let lines = ink.lines();
        if extra_line {
            assert_eq!(
                lines,
                [
                    Rect {
                        x: 38,
                        y: 15,
                        width: 32,
                        height: 10
                    },
                    Rect {
                        x: 38,
                        y: 35,
                        width: 32,
                        height: 10
                    }
                ]
            );
        } else {
            assert_eq!(
                lines,
                [Rect {
                    x: 18,
                    y: 15,
                    width: 52,
                    height: 30
                }]
            );
            assert_eq!(
                ink.tighten(Rect {
                    x: 38,
                    y: 15,
                    width: 32,
                    height: 30
                }),
                Some(Rect {
                    x: 38,
                    y: 35,
                    width: 32,
                    height: 10
                })
            );
        }
    }
}

#[test]
fn disconnected_letter_counters_do_not_form_one_caption_surface() {
    let mut image = RgbImage::from_fn(120, 100, |x, y| {
        let frame = (20..100).contains(&x)
            && (20..78).contains(&y)
            && (!(22..98).contains(&x) || !(22..76).contains(&y) || (60..62).contains(&x));
        let glyphs = ((40..48).contains(&x) || (72..80).contains(&x)) && (42..54).contains(&y);
        Rgb([if frame || glyphs { 0 } else { 255 }; 3])
    });
    let bounds = Rect {
        x: 20,
        y: 20,
        width: 80,
        height: 58,
    };
    for joined in [false, true] {
        if joined {
            for y in 22..76 {
                for x in 60..62 {
                    image.put_pixel(x, y, Rgb([255; 3]));
                }
            }
        }
        let ink = Ink::new(&image, bounds);
        let seed = |x, y| ((y - ink.bounds.y) * ink.bounds.width + x - ink.bounds.x) as usize;
        let frame = Component {
            bounds,
            seed: seed(20, 20),
            has_core: true,
        };
        let components = [
            frame,
            Component {
                bounds: Rect {
                    x: 40,
                    y: 42,
                    width: 8,
                    height: 12,
                },
                seed: seed(40, 42),
                has_core: true,
            },
            Component {
                bounds: Rect {
                    x: 72,
                    y: 42,
                    width: 8,
                    height: 12,
                },
                seed: seed(72, 42),
                has_core: true,
            },
        ];
        assert_eq!(ink.is_caption_frame(frame, &components, 12), joined);
    }
}

#[test]
fn outlined_oval_is_not_a_rectangular_caption_frame() {
    let image = RgbImage::from_fn(120, 100, |x, y| {
        let dx = (f64::from(x) - 60.) / 40.;
        let dy = (f64::from(y) - 49.) / 29.;
        let r = dx * dx + dy * dy;
        let outline = (0.8..=1.).contains(&r);
        let letters = [45, 58, 71]
            .iter()
            .any(|&left| (left..left + 6).contains(&x))
            && [28, 44, 60].iter().any(|&top| (top..top + 12).contains(&y));
        Rgb([if outline || letters { 0 } else { 255 }; 3])
    });
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 20,
            y: 20,
            width: 80,
            height: 58,
        },
    );
    assert!(ink.lines().iter().any(|r| r.x < 30));
}

#[test]
fn closed_frame_is_separate_from_the_lines_it_encloses() {
    for scale in [1, 2] {
        for inverted in [false, true] {
            let mut image = RgbImage::from_fn(120 * scale, 100 * scale, |x, y| {
                let (x, y) = (x / scale, y / scale);
                let frame = (20..100).contains(&x)
                    && (20..78).contains(&y)
                    && (!(22..98).contains(&x) || !(22..76).contains(&y));
                let letter = [(30, 38), (50, 58), (70, 78)]
                    .iter()
                    .any(|&(a, b)| (a..b).contains(&x))
                    && [28, 45, 62].iter().any(|&top| (top..top + 12).contains(&y));
                Rgb([if (frame || letter) == inverted {
                    255
                } else {
                    0
                }; 3])
            });
            let bounds = Rect {
                x: 20 * scale,
                y: 20 * scale,
                width: 80 * scale,
                height: 58 * scale,
            };
            let mut ink = Ink::new(&image, bounds);
            assert_eq!(
                ink.lines(),
                [28, 45, 62].map(|y| Rect {
                    x: 30 * scale,
                    y: y * scale,
                    width: 48 * scale,
                    height: 12 * scale
                })
            );
            for y in 40 * scale..45 * scale {
                for x in 98 * scale..100 * scale {
                    image.put_pixel(x, y, Rgb([if inverted { 0 } else { 255 }; 3]));
                }
            }
            // The same bounding box with an opening is not an enclosing
            // contour. Keep its tall connected ink for ordinary grouping.
            let mut open = Ink::new(&image, bounds);
            assert!(open.lines().iter().any(|r| r.x == 20 * scale));
        }
    }
}

#[test]
fn caption_frame_does_not_invert_foreground_and_paper() {
    let mut image = RgbImage::from_pixel(80, 60, Rgb([0; 3]));
    for y in 10..45 {
        for x in 10..70 {
            image.put_pixel(x, y, Rgb([250, 240, 180]));
        }
    }
    for y in 20..32 {
        for x in (20..28).chain(35..43) {
            image.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    let mut ink = Ink::new(
        &image,
        Rect {
            x: 12,
            y: 12,
            width: 56,
            height: 31,
        },
    );
    assert_eq!(
        ink.lines(),
        [Rect {
            x: 20,
            y: 20,
            width: 23,
            height: 12
        }]
    );
}
