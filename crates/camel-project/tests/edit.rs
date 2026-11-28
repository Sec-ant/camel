use camel_project::{
    Record,
    edit::{Edit, apply},
};
use serde_json::json;

#[test]
fn restoring_ocr_and_completing_translation_resolves_page_failure() {
    let bounds = json!({"x": 1, "y": 1, "width": 10, "height": 10});
    let mut record: Record = serde_json::from_value(json!({
        "source": "@0:test",
        "page": {"width": 20, "height": 20, "regions": [{
            "block": {"id": 1, "text": "Hello", "bounds": bounds, "words": []},
            "bubble": {"bounds": bounds, "interior": [], "erase": [], "background": [255, 255, 255]},
            "translation": null
        }]},
        "analysis": {
            "schema_version": 1, "coordinate_system": "image_pixels_top_left",
            "panels": [], "initial_ocr": [],
            "regions": [{"region_id": 1, "corrected_source": "Help", "contours": []}]
        },
        "context": {"glossary": {}, "scene_summary": "Someone asks for help."},
        "translated_source": [[1, "Hello"]],
        "issues": [
            {"kind": "content_filter", "error": "request refused"},
            {"kind": "content_filter_context"}
        ]
    }))
    .unwrap();
    let result = apply(
        &mut record,
        vec![Edit::SetSource {
            region: 1,
            text: "Hello".into(),
        }],
        &mut || Err("source text edits do not load the image".into()),
    )
    .unwrap();
    assert!(result.plan_changed);
    assert!(record.summary_invalidated);
    assert!(
        record.analysis.as_ref().unwrap().regions[0]
            .corrected_source
            .is_none()
    );
    assert!(
        record
            .issues
            .iter()
            .any(camel_project::Issue::is_translation_failure)
    );

    apply(
        &mut record,
        vec![Edit::SetTranslation {
            region: 1,
            text: Some("你好".into()),
        }],
        &mut || Err("translation edits do not load the image".into()),
    )
    .unwrap();
    assert_eq!(record.issues, [camel_project::Issue::ContentFilterContext]);
}
