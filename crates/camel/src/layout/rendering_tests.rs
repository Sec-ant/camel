use super::{
    fitting_tests::{break_lines, fit_candidates, rectangle_bubble},
    line_breaking::{closing, opening},
    *,
};
use crate::Span;

#[test]
#[ignore = "set CAMEL_TEST_FONT to a CJK font to test rasterization"]
fn font_rasterization_and_atomic_preflight() {
    let path = std::env::var("CAMEL_TEST_FONT").unwrap();
    let typesetter = Typesetter::new(&std::fs::read(path).unwrap()).unwrap();
    let mut bubble = rectangle_bubble(120, 100);
    bubble.erase.push(Span {
        y: 30,
        start: 20,
        end: 40,
    });
    let region = crate::Region {
        font_size: None,
        block: crate::TextBlock {
            id: 0,
            bounds: bubble.bounds,
            words: vec![],
            text: String::new(),
        },
        bubble,
        translation: Some("你好，世界！".into()),
    };
    let mut page = Page {
        width: 160,
        height: 140,
        regions: vec![region.clone(), region],
    };
    page.regions[1].translation = Some("\u{10ffff}".into());
    let mut image = RgbImage::from_pixel(160, 140, Rgb([200; 3]));
    let original = image.clone();
    assert!(matches!(
        typesetter.render(&mut image, &page, LayoutOptions::default()),
        Err(LayoutError::Region { source, .. }) if matches!(*source, LayoutError::MissingGlyph(_))
    ));
    assert_eq!(image, original);
    page.regions.pop();
    let layers = typesetter
        .text_layers(&original, &page, LayoutOptions::default(), &[])
        .unwrap();
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].region_id, page.regions[0].block.id);
    let mut composite = original.clone();
    crate::erasure::prepare_erase(&original, &page.regions[0].bubble)
        .unwrap()
        .apply(&mut composite)
        .unwrap();
    for (x, y, pixel) in layers[0].image.enumerate_pixels() {
        let [r, g, b, alpha] = pixel.0;
        let target = composite.get_pixel_mut(x + layers[0].bounds.x, y + layers[0].bounds.y);
        for (channel, foreground) in target.0.iter_mut().zip([r, g, b]) {
            *channel = ((u32::from(*channel) * (255 - u32::from(alpha))
                + u32::from(foreground) * u32::from(alpha)
                + 127)
                / 255) as u8;
        }
    }
    let layouts = typesetter
        .render(&mut image, &page, LayoutOptions::default())
        .unwrap();
    assert!(
        image.pixels().zip(composite.pixels()).all(|(a, b)| a
            .0
            .into_iter()
            .zip(b.0)
            .all(|(x, y)| x.abs_diff(y) <= 2))
    );
    assert_eq!(layouts.len(), 1);
    assert_ne!(image, original);
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel != original.get_pixel(x, y) {
            let bubble = &page.regions[0].bubble;
            assert!(
                bubble
                    .interior
                    .iter()
                    .chain(&bubble.erase)
                    .any(|span| span.y == y && x >= span.start && x < span.end)
            );
        }
    }
    let mut bubble = rectangle_bubble(300, 240);
    bubble.interior = (20..260)
        .map(|y| {
            let offset = ((y as f32 - 140.0) / 120.0).powi(2);
            let inset = (offset * 80.0) as u32;
            Span {
                y,
                start: 10 + inset,
                end: 310 - inset,
            }
        })
        .collect();
    let text = "等等！你真的相信他吗？\n我得先弄清楚发生了什么。";
    let layout = typesetter
        .fit(text, &bubble, LayoutOptions::default())
        .unwrap();
    for line in &layout.lines {
        assert!(!closing(line.text.chars().next().unwrap()));
        assert!(!opening(line.text.chars().last().unwrap()));
    }
    for glyph in &layout.glyphs {
        for y in glyph.bounds.y..glyph.bounds.bottom() {
            assert!(bubble.interior.iter().any(|span| span.y == y
                && span.start <= glyph.bounds.x
                && glyph.bounds.right() <= span.end));
        }
    }
    if layout.font_size < LayoutOptions::default().max_font_size {
        assert!(matches!(
            typesetter.fit(
                text,
                &bubble,
                LayoutOptions {
                    min_font_size: layout.font_size + 1,
                    ..LayoutOptions::default()
                }
            ),
            Err(LayoutError::NoFit(_))
        ));
    }
    let mut preview = RgbImage::from_pixel(330, 280, Rgb([220; 3]));
    for span in &bubble.interior {
        for x in span.start..span.end {
            preview.put_pixel(x, span.y, Rgb([255; 3]));
        }
    }
    let page = Page {
        width: 330,
        height: 280,
        regions: vec![crate::Region {
            font_size: None,
            block: crate::TextBlock {
                id: 0,
                bounds: bubble.bounds,
                words: vec![],
                text: String::new(),
            },
            bubble,
            translation: Some(text.into()),
        }],
    };
    typesetter
        .render(&mut preview, &page, LayoutOptions::default())
        .unwrap();
    std::fs::create_dir_all("target").unwrap();
    preview.save("target/layout-preview.png").unwrap();
}

#[test]
#[ignore = "set CAMEL_TEST_FONT to a CJK font"]
fn region_font_size_is_shared_by_render_and_text_layers() {
    let font = std::fs::read(std::env::var("CAMEL_TEST_FONT").unwrap()).unwrap();
    let typesetter = Typesetter::new(&font).unwrap();
    let bubble = rectangle_bubble(120, 100);
    let mut page = Page {
        width: 160,
        height: 140,
        regions: vec![crate::Region {
            font_size: None,
            block: crate::TextBlock {
                id: 7,
                bounds: bubble.bounds,
                words: vec![],
                text: "original".into(),
            },
            bubble,
            translation: Some("你好".into()),
        }],
    };
    let image = RgbImage::from_pixel(160, 140, Rgb([255; 3]));
    let original_default = typesetter
        .text_layers(&image, &page, LayoutOptions::default(), &[])
        .unwrap();
    let json = serde_json::to_value(&page).unwrap();
    assert!(json["regions"][0].get("font_size").is_none());
    let restored: Page = serde_json::from_value(json).unwrap();
    let restored_default = typesetter
        .text_layers(&image, &restored, LayoutOptions::default(), &[])
        .unwrap();
    assert_eq!(
        original_default[0].layout.font_size,
        restored_default[0].layout.font_size
    );

    page.regions[0].font_size = Some(32);
    let layers = typesetter
        .text_layers(&image, &page, LayoutOptions::default(), &[])
        .unwrap();
    let layouts = typesetter
        .render(&mut image.clone(), &page, LayoutOptions::default())
        .unwrap();
    assert_eq!(layers[0].layout.font_size, 32);
    assert_eq!(layouts[0].font_size, 32);
    assert_eq!(
        layers[0]
            .layout
            .glyphs
            .iter()
            .map(|g| g.bounds)
            .collect::<Vec<_>>(),
        layouts[0]
            .glyphs
            .iter()
            .map(|g| g.bounds)
            .collect::<Vec<_>>()
    );

    page.regions[0].font_size = Some(64);
    page.regions[0].translation = Some("这句话太长了无法放进这个小区域".into());
    let mut unchanged = image.clone();
    assert!(
        matches!(typesetter.render(&mut unchanged, &page, LayoutOptions::default()),
        Err(LayoutError::Region { id: 7, source }) if matches!(*source, LayoutError::NoFit(64)))
    );
    assert_eq!(unchanged, image);
    assert!(
        matches!(typesetter.text_layers(&image, &page, LayoutOptions::default(), &[]),
        Err(LayoutError::Region { id: 7, source }) if matches!(*source, LayoutError::NoFit(64)))
    );
}

#[test]
#[ignore = "set CAMEL_TEST_FONT to a CJK font to test page typography"]
fn page_scale_does_not_enlarge_short_dialogue_to_fill_its_bubble() {
    let font = std::fs::read(std::env::var("CAMEL_TEST_FONT").unwrap()).unwrap();
    let typesetter = Typesetter::new(&font).unwrap();
    let regions = [
        (280, 180, "当然。"),
        (480, 300, "提前十分钟就准备好了。我真不该怀疑你，儿子。"),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (width, height, text))| {
        let mut bubble = rectangle_bubble(width, height);
        let offset = index as u32 * 220;
        bubble.bounds.y += offset;
        for span in &mut bubble.interior {
            span.y += offset;
        }
        crate::Region {
            font_size: None,
            block: TextBlock {
                id: index as u32,
                bounds: bubble.bounds,
                text: "ORIGINAL".into(),
                words: vec![crate::Word {
                    text: "ORIGINAL".into(),
                    bounds: Rect {
                        x: 20,
                        y: 40 + offset,
                        width: 100,
                        height: 20,
                    },
                    confidence: 95.0,
                    line: 0,
                }],
            },
            bubble,
            translation: Some(text.into()),
        }
    })
    .collect();
    let page = Page {
        width: 520,
        height: 560,
        regions,
    };
    let mut image = RgbImage::from_pixel(page.width, page.height, Rgb([255; 3]));
    let layouts = typesetter
        .render(&mut image, &page, LayoutOptions::default())
        .unwrap();
    assert_eq!(layouts[0].font_size, layouts[1].font_size);
    assert!(layouts[0].font_size < LayoutOptions::default().max_font_size / 2);
    for (layout, region) in layouts.iter().zip(&page.regions) {
        assert_eq!(
            layout_orphans(
                &characters(region.translation.as_ref().unwrap()).unwrap(),
                layout
            ),
            0
        );
        for glyph in &layout.glyphs {
            for y in glyph.bounds.y..glyph.bounds.bottom() {
                assert!(region.bubble.interior.iter().any(|span| span.y == y
                    && span.start <= glyph.bounds.x
                    && glyph.bounds.right() <= span.end));
            }
        }
    }
}

#[test]
#[ignore = "set CAMEL_TEST_FONT to a CJK font to test artwork lettering"]
fn source_anchored_lettering_preserves_position_and_scale_without_changing_dialogue() {
    let font = std::fs::read(std::env::var("CAMEL_TEST_FONT").unwrap()).unwrap();
    let typesetter = Typesetter::new(&font).unwrap();
    let regions = (0..3)
        .map(|index| {
            let offset = index * 320;
            let mut bubble = rectangle_bubble(400, 280);
            bubble.bounds.y += offset;
            for span in &mut bubble.interior {
                span.y += offset;
            }
            let bounds = Rect {
                x: 100,
                y: offset + 50,
                width: 200,
                height: if index == 0 { 70 } else { 20 },
            };
            crate::Region {
                font_size: None,
                block: TextBlock {
                    id: index,
                    bounds,
                    text: "ORIGINAL".into(),
                    words: vec![crate::Word {
                        text: "ORIGINAL".into(),
                        bounds,
                        confidence: 95.0,
                        line: 0,
                    }],
                },
                bubble,
                translation: Some(
                    if index == 0 {
                        "校长办公室"
                    } else {
                        "马上就来"
                    }
                    .into(),
                ),
            }
        })
        .collect();
    let page = Page {
        width: 440,
        height: 960,
        regions,
    };
    let image = RgbImage::from_pixel(page.width, page.height, Rgb([255; 3]));
    let old = typesetter
        .render(&mut image.clone(), &page, LayoutOptions::default())
        .unwrap();
    let anchored = typesetter
        .render_with_source_anchors(&mut image.clone(), &page, LayoutOptions::default(), &[0])
        .unwrap();
    assert!(anchored[0].font_size > old[0].font_size);
    let center_y = |layout: &Layout| {
        let bounds = layout
            .lines
            .iter()
            .map(|line| line.bounds)
            .reduce(Rect::union)
            .unwrap();
        bounds.y + bounds.height / 2
    };
    assert!(center_y(&anchored[0]).abs_diff(85) < center_y(&old[0]).abs_diff(85));
    for index in 1..3 {
        assert_eq!(anchored[index].font_size, old[index].font_size);
        assert_eq!(anchored[index].lines[0].bounds, old[index].lines[0].bounds);
    }
}

#[test]
#[ignore = "set CAMEL_TEST_FONT and CAMEL_TEST_PAGE to render an analyzed sample"]
fn actual_page_typography() {
    let font = std::fs::read(std::env::var("CAMEL_TEST_FONT").unwrap()).unwrap();
    let project_page = std::path::PathBuf::from(std::env::var("CAMEL_TEST_PAGE").unwrap());
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&project_page).unwrap()).unwrap();
    let page: Page = serde_json::from_value(record["page"].clone()).unwrap();
    let source = project_page
        .parent()
        .unwrap()
        .join(record["source"].as_str().unwrap());
    let mut image = image::open(source).unwrap().to_rgb8();
    let typesetter = Typesetter::new(&font).unwrap();
    let layouts = typesetter
        .render(&mut image, &page, LayoutOptions::default())
        .unwrap();
    let mut report = Vec::new();
    for (layout, region) in layouts.iter().zip(
        page.regions
            .iter()
            .filter(|region| region.translation.is_some()),
    ) {
        for glyph in &layout.glyphs {
            for y in glyph.bounds.y..glyph.bounds.bottom() {
                assert!(region.bubble.interior.iter().any(|span| span.y == y
                    && span.start <= glyph.bounds.x
                    && glyph.bounds.right() <= span.end));
            }
        }
        let measure = |layout: &Layout| {
            let ink = layout
                .lines
                .iter()
                .map(|line| line.bounds)
                .reduce(Rect::union)
                .unwrap();
            serde_json::json!({
                "ink_bounds": ink,
                "top_margin": ink.y - region.bubble.bounds.y,
                "bottom_margin": region.bubble.bounds.bottom() - ink.bottom(),
                "left_margin": ink.x - region.bubble.bounds.x,
                "right_margin": region.bubble.bounds.right() - ink.right(),
            })
        };
        let baseline = typesetter
            .fit_internal(
                region.translation.as_ref().unwrap(),
                &region.bubble,
                LayoutOptions {
                    min_font_size: layout.font_size,
                    max_font_size: layout.font_size,
                    ..LayoutOptions::default()
                },
                true,
                None,
                false,
            )
            .ok();
        let shape = Shape::new(&region.bubble).unwrap();
        let placement = shape.placement(Some(region.block.bounds));
        let chars = characters(region.translation.as_ref().unwrap()).unwrap();
        let metrics: Vec<_> = chars
            .iter()
            .map(|&c| {
                if c == '\n' {
                    Metrics::default()
                } else {
                    typesetter.font.metrics(c, layout.font_size as f32)
                }
            })
            .collect();
        let alternatives = fit_candidates(
            &chars,
            &metrics,
            &shape,
            layout.font_size,
            LayoutOptions::default(),
            placement,
        )
        .unwrap();
        // Independently exhaust every vertical pixel for smaller line
        // counts, rather than treating a missed sampled candidate as proof
        // that fewer lines cannot fit.
        let ink_top = metrics
            .iter()
            .map(|m| m.ymin + m.height as i32)
            .max()
            .unwrap()
            .max(0);
        let ink_bottom = metrics.iter().map(|m| m.ymin).min().unwrap().min(0);
        let ink_height = (ink_top - ink_bottom) as u32;
        let padding = LayoutOptions::default().padding.max(ink_height.div_ceil(5));
        let step = ((layout.font_size as f32 * LayoutOptions::default().line_spacing).ceil()
            as u32)
            .max(ink_height);
        let first_count = alternatives
            .iter()
            .map(|candidate| candidate.layout.lines.len())
            .min()
            .unwrap();
        let smaller_counts: Vec<_> = (1..first_count)
            .map(|count| {
                let height = ink_height + (count as u32 - 1) * step;
                let fits = (shape.bounds.y + padding..=shape.bounds.bottom() - height - padding)
                    .any(|top| {
                        let bands = (0..count)
                            .map(|line| {
                                shape.band(
                                    top + line as u32 * step,
                                    ink_height,
                                    padding,
                                    placement.center[0],
                                )
                            })
                            .collect::<Option<Vec<_>>>();
                        bands.is_some_and(|bands| break_lines(&chars, &metrics, &bands).is_some())
                    });
                serde_json::json!({"line_count": count, "fits_any_vertical_pixel": fits})
            })
            .collect();
        let alternatives: Vec<_> = alternatives.iter().map(|candidate| {
            let bounds = candidate.layout.lines.iter().map(|line| line.bounds).reduce(Rect::union).unwrap();
            let aspect = f64::from(bounds.width) / f64::from(bounds.height);
            serde_json::json!({
                "line_count": candidate.layout.lines.len(), "bounds": bounds,
                "lines": candidate.layout.lines.iter().map(|line| &line.text).collect::<Vec<_>>(),
                "line_bounds": candidate.layout.lines.iter().map(|line| line.bounds).collect::<Vec<_>>(),
                "score": candidate.score(), "line_score": candidate.line_score,
                "position_score": candidate.position_score, "wrapping_score": candidate.wrapping_score,
                "former_ratio_penalty": 0.2 * (aspect / placement.aspect).ln().powi(2),
            })
        }).collect();
        report.push(serde_json::json!({
            "id": region.block.id, "font_size": layout.font_size,
            "orphans": layout_orphans(&characters(region.translation.as_ref().unwrap()).unwrap(), layout),
            "lines": layout.lines.iter().map(|line| &line.text).collect::<Vec<_>>(),
            "line_centers": layout.lines.iter().map(|line| [
                f64::from(line.bounds.x) + f64::from(line.bounds.width) / 2.0,
                f64::from(line.bounds.y) + f64::from(line.bounds.height) / 2.0,
            ]).collect::<Vec<_>>(),
            "position": measure(layout),
            "geometry_only": baseline.as_ref().map(measure),
            "source_center_y": f64::from(region.block.bounds.y) + f64::from(region.block.bounds.height) / 2.0,
            "source_center_x": f64::from(region.block.bounds.x) + f64::from(region.block.bounds.width) / 2.0,
            "visual_center": Shape::new(&region.bubble).unwrap().placement(Some(region.block.bounds)).center,
            "body_center": Shape::new(&region.bubble).unwrap().placement(Some(region.block.bounds)).body_center,
            "line_count_candidates": alternatives,
            "smaller_counts_exhaustive": smaller_counts,
        }));
    }
    let output = std::path::PathBuf::from(
        std::env::var("CAMEL_TEST_OUTPUT").unwrap_or_else(|_| "target/layout-page-preview".into()),
    );
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    image.save(output.with_extension("png")).unwrap();
    std::fs::write(
        output.with_extension("json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    eprintln!("{}", serde_json::to_string_pretty(&report).unwrap());
}
