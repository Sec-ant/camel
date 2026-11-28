use super::{
    super::protocol::{MAX_SPEAKER_CHARS, MAX_TEXT_CHARS},
    *,
};

#[test]
fn visual_translation_delegates_one_image_call_and_preserves_ocr() {
    let (mut page, mut analysis, mut context) = visual_page();
    let original_block = serde_json::to_value(&page.regions[0].block).unwrap();
    let original_ocr = serde_json::to_value(&analysis.initial_ocr).unwrap();
    let reply = VisualReply::new(
        json!({"translations":[{"id":1,"text":"你好，马克！","source":"Hello, Mark!","speaker":"woman beside the table"}],"terms":[{"source":"Mark","target":"马克"}],"scene_summary":"Mark speaks with the woman at home."}),
    );
    translate_visual(
        &reply,
        &mut page,
        None,
        &mut context,
        "zh-CN",
        &mut analysis,
        &[255, 216, 255, 217],
    )
    .unwrap();
    assert_eq!(reply.calls.get(), 1);
    let request = reply.request.borrow();
    let request = request.as_ref().unwrap();
    assert_eq!(request["original_size"], json!({"width":100,"height":100}));
    assert_eq!(request["coordinate_system"], "image_pixels_top_left");
    assert_eq!(
        request["regions"][0]["bounds"],
        json!({"x":10,"y":20,"width":60,"height":20})
    );
    assert_eq!(request["regions"][0]["panel_id"], 9);
    assert_eq!(request["regions"][0]["source"], "Hell0, Mark!");
    assert_eq!(request["scene_summary"], "Mark arrived home.");
    assert_eq!(
        serde_json::to_value(&page.regions[0].block).unwrap(),
        original_block
    );
    assert_eq!(
        serde_json::to_value(&analysis.initial_ocr).unwrap(),
        original_ocr
    );
    assert_eq!(
        analysis.regions[0].corrected_source.as_deref(),
        Some("Hello, Mark!")
    );
    assert_eq!(
        analysis.regions[0].speaker.as_deref(),
        Some("woman beside the table")
    );
    assert_eq!(
        analysis.regions[0].speaker_id.as_deref(),
        Some("reviewed-character-4")
    );
    assert_eq!(
        analysis.regions[0].semantic_source,
        Some(SemanticSource::Model)
    );
    assert_eq!(analysis.scene_summary_source, Some(SemanticSource::Model));
    assert_eq!(context.scene_summary, analysis.scene_summary);
    assert_eq!(context.recent.last().unwrap().source, "Hello, Mark!");
    assert_eq!(
        context.recent.last().unwrap().speaker,
        analysis.regions[0].speaker
    );
}

#[test]
fn rejects_visual_responses_atomically_across_all_three_outputs() {
    for raw in [
        json!({"translations":[]}),
        json!({"translations":[{"id":1,"text":"你好","source":"Hello"},{"id":1,"text":"你好"}]}),
        json!({"translations":[{"id":2,"text":"你好"}]}),
        json!({"translations":[{"id":1,"text":"你好","source":" "}]}),
        json!({"translations":[{"id":1,"text":"你好","source":"字".repeat(MAX_TEXT_CHARS+1)}]}),
        json!({"translations":[{"id":1,"text":"你好","speaker":"人".repeat(MAX_SPEAKER_CHARS+1)}]}),
        json!({"translations":[{"id":1,"text":"你好","source":"Hello"}],"scene_summary":"字".repeat(MAX_SUMMARY_CHARS+1)}),
    ] {
        let (mut page, mut analysis, mut context) = visual_page();
        let before = serde_json::to_value((&page, &analysis, &context)).unwrap();
        translate_visual(
            &VisualReply::new(raw),
            &mut page,
            None,
            &mut context,
            "zh-CN",
            &mut analysis,
            &[255, 216, 255, 217],
        )
        .unwrap_err();
        assert_eq!(
            serde_json::to_value((&page, &analysis, &context)).unwrap(),
            before
        );
    }
}

#[test]
fn visual_metadata_ids_are_validated_before_the_call() {
    let (mut page, mut analysis, mut context) = visual_page();
    let reply = VisualReply::new(json!({"translations":[{"id":1,"text":"你好"}]}));
    analysis.regions.push(analysis.regions[0].clone());
    translate_visual(
        &reply,
        &mut page,
        None,
        &mut context,
        "zh-CN",
        &mut analysis,
        &[255, 216, 255, 217],
    )
    .unwrap_err();
    analysis.regions.clear();
    translate_visual(
        &reply,
        &mut page,
        None,
        &mut context,
        "zh-CN",
        &mut analysis,
        &[255, 216, 255, 217],
    )
    .unwrap_err();
    assert_eq!(reply.calls.get(), 0);
}

#[test]
fn visual_responses_map_by_id_and_keep_page_order_in_history() {
    let (mut page, mut analysis, mut context) = visual_page();
    let mut second = page.regions[0].clone();
    second.block.id = 3;
    second.block.text = "Second".into();
    page.regions.push(second);
    let mut geometry = analysis.regions[0].clone();
    geometry.region_id = 3;
    analysis.regions.push(geometry);
    let reply = VisualReply::new(
        json!({"translations":[{"id":3,"text":"第二句","source":"Second!"},{"id":1,"text":"第一句","source":"Hello!"}]}),
    );
    translate_visual(
        &reply,
        &mut page,
        None,
        &mut context,
        "zh-CN",
        &mut analysis,
        &[255, 216, 255, 217],
    )
    .unwrap();
    assert_eq!(page.regions[0].translation.as_deref(), Some("第一句"));
    assert_eq!(page.regions[1].translation.as_deref(), Some("第二句"));
    assert_eq!(
        analysis.regions[0].corrected_source.as_deref(),
        Some("Hello!")
    );
    assert_eq!(
        analysis.regions[1].corrected_source.as_deref(),
        Some("Second!")
    );
    assert_eq!(context.recent[1].source, "Hello!");
    assert_eq!(context.recent[2].source, "Second!");
    assert_eq!(context.scene_summary.as_deref(), Some("Mark arrived home."));
}

#[test]
fn missing_visual_translation_preserves_reviewed_state_and_replays_the_whole_page_once() {
    let (mut page, mut analysis, mut context) = visual_page();
    page.regions[0].translation = Some("人工第一句。".into());
    let mut missing = page.regions[0].clone();
    missing.block.id = 0;
    missing.block.text = "Second OCR".into();
    missing.translation = None;
    page.regions.push(missing);
    let mut geometry = analysis.regions[0].clone();
    geometry.region_id = 0;
    analysis.regions.push(geometry);
    for geometry in &mut analysis.regions {
        geometry.corrected_source = Some(format!("Reviewed {}", geometry.region_id));
        geometry.speaker = Some(format!("Speaker {}", geometry.region_id));
    }
    analysis.scene_summary = Some("Reviewed scene".into());
    context.proposed_terms = [
        ("Reviewed 1", "审校原文"),
        ("Reviewed 0", "待译原文"),
        ("Speaker 1", "审校说话者"),
        ("Reviewed scene", "审校场景"),
        ("First line", "人工第一句"),
        ("Unrelated", "无关"),
    ]
    .into_iter()
    .map(|(source, target)| (source.into(), target.into()))
    .collect();
    let before_analysis = serde_json::to_value(&analysis).unwrap();
    let reply = VisualReply::new(json!({
        "translations":[{"id":0,"text":"新译文。","source":"Do not replace reviewed OCR","speaker":"Wrong speaker"}],
        "scene_summary":"Do not replace reviewed scene"
    }));
    translate_missing(
        &reply,
        &mut page,
        None,
        &mut context,
        "zh-CN",
        Some(&mut analysis),
        Some(&[255, 216, 255, 217]),
    )
    .unwrap();
    let input = reply.request.borrow();
    let input = input.as_ref().unwrap();
    assert_eq!(input["regions"].as_array().unwrap().len(), 1);
    assert_eq!(input["regions"][0]["id"], 0);
    assert_eq!(input["regions"][0]["source"], "Reviewed 0");
    assert_eq!(input["page_context"][0]["translation"], "人工第一句。");
    assert_eq!(
        input["page_context"][1]["translation"],
        serde_json::Value::Null
    );
    assert_eq!(input["scene_summary"], "Reviewed scene");
    let terms = input["proposed_terms"].as_object().unwrap();
    assert_eq!(terms.len(), 5);
    for source in [
        "Reviewed 1",
        "Reviewed 0",
        "Speaker 1",
        "Reviewed scene",
        "First line",
    ] {
        assert!(terms.contains_key(source), "missing {source}");
    }
    assert!(!terms.contains_key("Unrelated"));
    assert_eq!(page.regions[0].translation.as_deref(), Some("人工第一句。"));
    assert_eq!(page.regions[1].translation.as_deref(), Some("新译文"));
    assert_eq!(serde_json::to_value(&analysis).unwrap(), before_analysis);
    assert_eq!(context.recent.len(), 3);
    assert_eq!(context.recent[1].source, "Reviewed 1");
    assert_eq!(context.recent[2].source, "Reviewed 0");
    assert_eq!(context.recent[2].speaker.as_deref(), Some("Speaker 0"));
    assert_eq!(context.scene_summary.as_deref(), Some("Reviewed scene"));
}

#[test]
fn missing_translation_rejects_extra_reviewed_ids_without_any_mutation() {
    let (mut page, mut analysis, mut context) = visual_page();
    let mut reviewed = page.regions[0].clone();
    reviewed.block.id = 2;
    reviewed.translation = Some("人工译文".into());
    page.regions.push(reviewed);
    let mut geometry = analysis.regions[0].clone();
    geometry.region_id = 2;
    analysis.regions.push(geometry);
    let before = serde_json::to_value((&page, &analysis, &context)).unwrap();
    let reply = VisualReply::new(
        json!({"translations":[{"id":1,"text":"新译文"},{"id":2,"text":"覆盖人工"}]}),
    );
    translate_missing(
        &reply,
        &mut page,
        None,
        &mut context,
        "zh-CN",
        Some(&mut analysis),
        Some(&[255, 216, 255, 217]),
    )
    .unwrap_err();
    assert_eq!(
        serde_json::to_value((&page, &analysis, &context)).unwrap(),
        before
    );
}

#[test]
fn complete_missing_translation_calls_no_transport_and_keeps_manual_punctuation() {
    let mut page = page();
    page.regions[0].translation = Some("人工句号。".into());
    let before = serde_json::to_value(&page).unwrap();
    let reply = VisualReply::new(json!({}));
    let mut context = Context::default();
    translate_missing(&reply, &mut page, None, &mut context, "zh-CN", None, None).unwrap();
    assert_eq!(reply.calls.get(), 0);
    assert_eq!(serde_json::to_value(&page).unwrap(), before);
    assert_eq!(context.recent.len(), 1);
    assert_eq!(context.recent[0].target, "人工句号。");
}

#[test]
fn summary_and_neighbor_context_obey_character_budgets() {
    let (mut page, mut analysis, mut context) = visual_page();
    context.recent = (0..20)
        .map(|_| Exchange {
            source: "a".repeat(120),
            target: "字".repeat(120),
            speaker: Some("人".repeat(80)),
        })
        .collect();
    let mut upcoming = page.clone();
    upcoming.regions[0].block.text = "下".repeat(3000);
    let summary = "景".repeat(MAX_SUMMARY_CHARS);
    let reply =
        VisualReply::new(json!({"translations":[{"id":1,"text":"你好"}],"scene_summary":summary}));
    translate_visual(
        &reply,
        &mut page,
        Some(&upcoming),
        &mut context,
        "zh-CN",
        &mut analysis,
        &[255, 216, 255, 217],
    )
    .unwrap();
    let request = reply.request.borrow();
    let request = request.as_ref().unwrap();
    assert_eq!(request["previous"].as_array().unwrap().len(), 7);
    assert_eq!(
        request["upcoming"][0].as_str().unwrap().chars().count(),
        MAX_UPCOMING_CHARS
    );
    assert_eq!(context.scene_summary.as_deref(), Some(summary.as_str()));
    assert!(context.recent.len() <= 12);
}

#[test]
fn image_transport_support_is_explicit_and_old_context_deserializes() {
    let (mut page, mut analysis, mut context) = visual_page();
    let before = serde_json::to_value((&page, &analysis, &context)).unwrap();
    assert!(matches!(
        translate_visual(
            &Reply("unused"),
            &mut page,
            None,
            &mut context,
            "zh-CN",
            &mut analysis,
            &[255, 216, 255, 217]
        ),
        Err(TranslationError::UnsupportedVision)
    ));
    assert_eq!(
        serde_json::to_value((&page, &analysis, &context)).unwrap(),
        before
    );
    let old: Context = serde_json::from_value(
        json!({"glossary":{},"recent":[{"source":"Hello","target":"你好"}]}),
    )
    .unwrap();
    assert!(old.scene_summary.is_none());
    assert!(old.proposed_terms.is_empty());
    assert!(old.recent[0].speaker.is_none());
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("proposed_terms")
            .is_none()
    );
}
