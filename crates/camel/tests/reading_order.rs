use camel::{
    Bubble, Rect, Region, TextBlock,
    panels::{detect, order, order_regions_with_panels, order_with_panels},
};
use image::{Rgb, RgbImage};

#[test]
fn ordering_regions_preserves_ids_and_translations() {
    let region = |id, x, text: &str| Region {
        font_size: None,
        block: TextBlock {
            id,
            bounds: Rect {
                x,
                y: 10,
                width: 30,
                height: 20,
            },
            text: text.into(),
            words: vec![],
        },
        bubble: Bubble {
            bounds: Rect {
                x,
                y: 10,
                width: 30,
                height: 20,
            },
            interior: vec![],
            glyphs: vec![],
            erase: vec![],
            background: [255; 3],
            background_model: None,
            background_repair: None,
            background_issue: None,
        },
        translation: Some(text.into()),
    };
    let mut regions = [region(7, 80, "right"), region(19, 10, "left")];
    order_regions_with_panels(&[], &mut regions);
    assert_eq!(regions[0].block.id, 19);
    assert_eq!(regions[1].block.id, 7);
    assert_eq!(regions[0].translation.as_deref(), Some("left"));
}
#[test]
fn wide_page_margins_are_not_panels() {
    let mut image = RgbImage::from_pixel(600, 600, Rgb([255; 3]));
    for y in 150..450 {
        for x in 150..450 {
            image.put_pixel(x, y, Rgb([100; 3]));
        }
    }
    assert_eq!(
        detect(&image),
        [Rect {
            x: 150,
            y: 150,
            width: 300,
            height: 300
        }]
    );
    assert_eq!(
        detect(&RgbImage::from_pixel(600, 600, Rgb([255; 3]))),
        [] as [camel::Rect; 0]
    );
}

#[test]
fn rows_with_different_widths_do_not_create_empty_panels() {
    let mut image = RgbImage::from_pixel(600, 600, Rgb([255; 3]));
    let expected = [
        Rect {
            x: 80,
            y: 50,
            width: 220,
            height: 180,
        },
        Rect {
            x: 80,
            y: 350,
            width: 440,
            height: 200,
        },
    ];
    for panel in expected {
        for y in panel.y..panel.bottom() {
            for x in panel.x..panel.right() {
                image.put_pixel(x, y, Rgb([100; 3]));
            }
        }
    }
    assert_eq!(detect(&image), expected);
}

#[test]
fn overlapping_top_balloons_read_from_left_to_right() {
    let image = RgbImage::from_pixel(400, 400, Rgb([100; 3]));
    let mut blocks = vec![
        TextBlock {
            id: 0,
            bounds: Rect {
                x: 250,
                y: 10,
                width: 100,
                height: 100,
            },
            words: vec![],
            text: "right".into(),
        },
        TextBlock {
            id: 1,
            bounds: Rect {
                x: 50,
                y: 60,
                width: 100,
                height: 100,
            },
            words: vec![],
            text: "left".into(),
        },
        TextBlock {
            id: 2,
            bounds: Rect {
                x: 50,
                y: 250,
                width: 100,
                height: 100,
            },
            words: vec![],
            text: "bottom".into(),
        },
    ];
    order(&image, &mut blocks);
    assert_eq!(
        blocks
            .iter()
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>(),
        ["left", "right", "bottom"]
    );
    assert_eq!(
        blocks.iter().map(|block| block.id).collect::<Vec<_>>(),
        [0, 1, 2]
    );
}
#[test]
fn lower_reply_in_left_panel_precedes_top_question_in_right_panel() {
    let mut image = RgbImage::from_pixel(400, 400, Rgb([255; 3]));
    for (left, right) in [(10, 190), (210, 390)] {
        for y in 10..390 {
            for x in left..right {
                image.put_pixel(x, y, Rgb([100; 3]));
            }
        }
    }
    let mut blocks = vec![
        TextBlock {
            id: 0,
            bounds: Rect {
                x: 230,
                y: 30,
                width: 80,
                height: 30,
            },
            text: "question".into(),
            words: vec![],
        },
        TextBlock {
            id: 1,
            bounds: Rect {
                x: 30,
                y: 300,
                width: 80,
                height: 30,
            },
            text: "reply".into(),
            words: vec![],
        },
    ];
    let mut reused = blocks.clone();
    order_with_panels(&detect(&image), &mut reused);
    order(&image, &mut blocks);
    assert_eq!(blocks[0].text, "reply");
    assert_eq!(blocks[1].text, "question");
    assert_eq!(
        serde_json::to_value(&reused).unwrap(),
        serde_json::to_value(&blocks).unwrap()
    );
}

#[test]
fn reused_empty_panels_keep_row_order_and_reset_ids() {
    let mut blocks = vec![
        TextBlock {
            id: 21,
            bounds: Rect {
                x: 120,
                y: 10,
                width: 40,
                height: 30,
            },
            text: "right".into(),
            words: vec![],
        },
        TextBlock {
            id: 57,
            bounds: Rect {
                x: 20,
                y: 20,
                width: 40,
                height: 30,
            },
            text: "left".into(),
            words: vec![],
        },
    ];
    assert_eq!(order_with_panels(&[], &mut blocks), [57, 21]);
    assert_eq!(
        blocks
            .iter()
            .map(|b| (b.id, b.text.as_str()))
            .collect::<Vec<_>>(),
        [(0, "left"), (1, "right")]
    );
}
