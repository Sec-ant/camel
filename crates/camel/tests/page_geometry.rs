use camel::{Bubble, Rect, Span, geometry::contours};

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
