use camel::{Rect, Span, mask};

use image::{Rgb, RgbImage};
use serde_json::json;

use camel_project::{
    Issue, Record,
    edit::{Edit, EditError, apply},
};

fn rect(x: u32, y: u32) -> serde_json::Value {
    json!({"x": x, "y": y, "width": 20, "height": 10})
}

fn region(id: u32, x: u32, text: &str, translation: Option<&str>) -> serde_json::Value {
    json!({
        "block": {"id": id, "text": text, "bounds": rect(x, 10), "words": []},
        "bubble": {"bounds": rect(x, 10), "interior": (10..20).map(|y| json!([y, x, x + 20])).collect::<Vec<_>>(),
            "erase": [], "background": [255, 255, 255]},
        "translation": translation
    })
}

fn record() -> Record {
    let lost = json!({"id": 6, "text": "LOST", "bounds": rect(80, 60), "words": []});
    serde_json::from_value(json!({
        "source": "@0:test",
        "page": {"width": 200, "height": 100, "regions": [
            region(0, 10, "ONE", Some("甲")),
            region(1, 150, "TWO", None),
        ]},
        "context": {"glossary": {}, "scene_summary": "scene"},
        "translated_source": [[0, "ONE"], [1, "TWO"]],
        "translation_models": {"0": "model"},
        "issues": [{"kind": "unresolved_text", "x": 80, "y": 60, "reason": "no area"}, {"kind": "translation_failed", "error": "failed"}],
        "analysis": {
            "schema_version": 1, "coordinate_system": "image_pixels_top_left",
            "panels": [{"id": 0, "bounds": {"x": 0, "y": 0, "width": 200, "height": 100}, "contour": []}],
            "initial_ocr": [{"id": 5, "text": "OLD", "bounds": rect(0, 0), "words": []}, lost],
            "regions": [
                {"region_id": 0, "panel_id": 0, "corrected_source": "ONE!", "contours": []},
                {"region_id": 1, "panel_id": 0, "contours": []}
            ],
            "unresolved_regions": [{"block": lost, "reason": "no area"}]
        }
    }))
    .unwrap()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "matches the fallible page image loader"
)]
fn white() -> Result<RgbImage, String> {
    Ok(RgbImage::from_pixel(200, 100, Rgb([250, 240, 230])))
}

#[test]
fn source_correction_keeps_translation_checkpoint_consistent() {
    let mut record = record();
    let edits = vec![Edit::SetSource {
        region: 0,
        text: " UNO ".into(),
    }];
    let applied = apply(&mut record, edits, &mut white).unwrap();
    assert!(applied.plan_changed);
    assert_eq!(record.page.regions[0].block.text, "UNO");
    assert_eq!(
        record.translated_source.as_deref(),
        Some([(0, "UNO".to_owned()), (1, "TWO".to_owned())].as_slice())
    );
    let context = record.context.as_ref().unwrap();
    assert_eq!(context.scene_summary, None);
    assert!(record.summary_invalidated);
    assert_eq!(
        record.analysis.as_ref().unwrap().regions[0].corrected_source,
        None
    );
    assert_eq!(record.page.regions[0].translation.as_deref(), Some("甲"));
}

#[test]
fn completing_the_page_drops_model_and_translation_issue() {
    let mut record = record();
    let edits = vec![
        Edit::SetTranslation {
            region: 0,
            text: Some("丙".into()),
        },
        Edit::SetTranslation {
            region: 1,
            text: Some("丁".into()),
        },
    ];
    let applied = apply(&mut record, edits, &mut white).unwrap();
    assert!(!applied.plan_changed);
    assert!(record.translation_models.is_empty());
    assert_eq!(
        record.issues,
        [Issue::UnresolvedText {
            x: 80,
            y: 60,
            reason: "no area".into()
        }]
    );
    assert!(!record.summary_invalidated);
}

#[test]
fn added_region_joins_reading_order_and_checkpoint() {
    let mut record = record();
    let edits = vec![Edit::AddRegion {
        bounds: Rect {
            x: 90,
            y: 10,
            width: 20,
            height: 10,
        },
        source: "NEW".into(),
        translation: Some("新".into()),
    }];
    let applied = apply(&mut record, edits, &mut white).unwrap();
    assert_eq!(applied.created, [7]);
    let ids: Vec<_> = record.page.regions.iter().map(|r| r.block.id).collect();
    assert_eq!(ids, [0, 7, 1]);
    let added = &record.page.regions[1];
    assert_ne!(added.bubble.interior, [] as [camel::Span; 0]);
    assert_eq!(added.translation.as_deref(), Some("新"));
    assert!(
        record
            .analysis
            .as_ref()
            .unwrap()
            .regions
            .iter()
            .any(|g| g.region_id == 7)
    );
    assert_eq!(
        record.translated_source.as_ref().unwrap()[1],
        (7, "NEW".into())
    );
}

#[test]
fn added_region_never_claims_existing_region_pixels() {
    let mut record = record();
    let overlapping = Rect {
        x: 20,
        y: 10,
        width: 30,
        height: 10,
    };
    let edits = vec![Edit::AddRegion {
        bounds: overlapping,
        source: "NEW".into(),
        translation: None,
    }];
    let created = apply(&mut record, edits, &mut white).unwrap().created[0];
    let [existing, added] = [0, created].map(|id| {
        record
            .page
            .regions
            .iter()
            .find(|region| region.block.id == id)
            .unwrap()
    });
    assert_ne!(added.bubble.interior, [] as [camel::Span; 0]);
    assert!(!mask::overlaps(
        &added.bubble.interior,
        &existing.bubble.interior
    ));

    let mut record = self::record();
    let covered = Edit::AddRegion {
        bounds: Rect {
            x: 10,
            y: 10,
            width: 20,
            height: 10,
        },
        source: "NEW".into(),
        translation: None,
    };
    let error = apply(&mut record, vec![covered], &mut white).unwrap_err();
    assert!(
        error.to_string().contains("overlaps existing regions"),
        "{error}"
    );
}

#[test]
fn promoted_candidate_keeps_its_id_and_resolves_its_issue() {
    let mut record = record();
    let edits = vec![Edit::PromoteUnresolved { unresolved: 6 }];
    let applied = apply(&mut record, edits, &mut white).unwrap();
    assert_eq!(applied.created, [6]);
    let analysis = record.analysis.as_ref().unwrap();
    assert!(analysis.unresolved_regions.is_empty());
    assert_eq!(analysis.initial_ocr.len(), 2);
    assert!(
        !record
            .issues
            .iter()
            .any(|issue| matches!(issue, Issue::UnresolvedText { .. }))
    );
    assert!(
        record
            .page
            .regions
            .iter()
            .any(|r| r.block.id == 6 && r.block.text == "LOST")
    );
    assert!(matches!(
        apply(
            &mut record,
            vec![Edit::PromoteUnresolved { unresolved: 6 }],
            &mut white
        ),
        Err(EditError::UnknownUnresolved(6))
    ));
}

#[test]
fn dismissing_a_candidate_removes_it_and_its_issue_but_keeps_the_ocr_evidence() {
    let mut record = record();
    let evidence = record.analysis.as_ref().unwrap().initial_ocr.len();
    apply(
        &mut record,
        vec![Edit::DismissUnresolved { unresolved: 6 }],
        &mut white,
    )
    .unwrap();
    let analysis = record.analysis.as_ref().unwrap();
    assert!(analysis.unresolved_regions.is_empty());
    assert_eq!(analysis.initial_ocr.len(), evidence);
    assert!(
        !record
            .issues
            .iter()
            .any(|issue| matches!(issue, Issue::UnresolvedText { .. }))
    );
    assert_eq!(record.page.regions.len(), 2);
    assert!(matches!(
        apply(
            &mut record,
            vec![Edit::DismissUnresolved { unresolved: 6 }],
            &mut white
        ),
        Err(EditError::UnknownUnresolved(6))
    ));
}

#[test]
fn removing_the_missing_region_completes_the_page() {
    let mut record = record();
    apply(
        &mut record,
        vec![Edit::RemoveRegion { region: 1 }],
        &mut white,
    )
    .unwrap();
    assert_eq!(record.page.regions.len(), 1);
    assert_eq!(
        record.translated_source.as_deref(),
        Some([(0, "ONE".to_owned())].as_slice())
    );
    assert!(!record.issues.iter().any(Issue::is_translation_failure));
    assert!(record.summary_invalidated);
}

#[test]
fn invalid_edits_are_rejected() {
    let mut record = record();
    for (edit, expected) in [
        (
            Edit::SetFontSize {
                region: 0,
                size: Some(65),
            },
            "Invalid",
        ),
        (
            Edit::SetSource {
                region: 0,
                text: "  ".into(),
            },
            "Invalid",
        ),
        (
            Edit::SetTranslation {
                region: 9,
                text: None,
            },
            "UnknownRegion",
        ),
        (
            Edit::SetInterior {
                region: 0,
                spans: Vec::new(),
            },
            "Invalid",
        ),
        (
            Edit::SetErase {
                region: 0,
                spans: vec![Span {
                    y: 10,
                    start: 190,
                    end: 201,
                }],
            },
            "Invalid",
        ),
    ] {
        let error = apply(&mut record, vec![edit], &mut white).unwrap_err();
        assert!(format!("{error:?}").starts_with(expected), "{error:?}");
    }
}
