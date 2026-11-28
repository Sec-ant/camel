mod memory;
mod visual;

use super::{
    dialogue_style::omit_terminal_full_stop,
    prompt::{INSTRUCTIONS, VISUAL_INSTRUCTIONS, VISUAL_NON_TEXT_INSTRUCTIONS, instructions},
    protocol::{MAX_RETURNED_TERMS, MAX_TERM_CHARS},
    *,
};
use futures::executor::block_on;

// The page function is async; these tests drive it to completion.
fn translate_text(
    translator: &impl Translator,
    page: &mut Page,
    upcoming: Option<&Page>,
    context: &mut Context,
    target_language: &str,
) -> Result<Vec<TermConflict>, TranslationError> {
    translate_missing(
        translator,
        page,
        upcoming,
        context,
        target_language,
        None,
        None,
    )
}

fn translate_visual(
    translator: &impl Translator,
    page: &mut Page,
    upcoming: Option<&Page>,
    context: &mut Context,
    target_language: &str,
    analysis: &mut AnalysisMetadata,
    jpeg: &[u8],
) -> Result<Vec<TermConflict>, TranslationError> {
    translate_missing(
        translator,
        page,
        upcoming,
        context,
        target_language,
        Some(analysis),
        Some(jpeg),
    )
}

fn translate_missing(
    translator: &impl Translator,
    page: &mut Page,
    upcoming: Option<&Page>,
    context: &mut Context,
    target_language: &str,
    analysis: Option<&mut AnalysisMetadata>,
    jpeg: Option<&[u8]>,
) -> Result<Vec<TermConflict>, TranslationError> {
    block_on(translate_missing_page(
        translator,
        page,
        upcoming,
        context,
        target_language,
        analysis,
        jpeg.map(|jpeg| VisualInput { jpeg, crops: &[] }),
    ))
}

use crate::analysis::Panel;
use crate::{Bubble, Region, TextBlock, Word};
use serde_json::json;
use std::cell::{Cell, RefCell};
struct Reply<'a>(&'a str);
impl Translator for Reply<'_> {
    async fn complete(&self, _: &str, input: &str) -> Result<String, TranslationError> {
        assert!(input.contains("upcoming"));
        Ok(self.0.into())
    }
}
fn page() -> Page {
    Page {
        width: 100,
        height: 100,
        regions: vec![Region {
            font_size: None,
            block: TextBlock {
                id: 1,
                text: "Hello, Mark!".into(),
                words: vec![],
                bounds: Rect::default(),
            },
            bubble: Bubble {
                bounds: Rect::default(),
                interior: vec![],
                glyphs: vec![],
                erase: vec![],
                background: [255; 3],
                background_model: None,
                background_repair: None,
                background_issue: None,
            },
            translation: None,
        }],
    }
}
#[test]
fn response_is_atomic() {
    for raw in [
        r#"{"translations":[]}"#,
        r#"{"translations":[{"id":1,"text":"你好"},{"id":1,"text":"你好"}]}"#,
        r#"{"translations":[{"id":2,"text":"你好"}]}"#,
    ] {
        let mut page = page();
        let mut context = Context::default();
        translate_text(&Reply(raw), &mut page, None, &mut context, "zh-CN").unwrap_err();
        assert!(page.regions[0].translation.is_none());
        assert!(context.recent.is_empty());
    }
}
#[test]
fn extra_response_metadata_does_not_discard_valid_translations() {
    let mut page = page();
    let mut context = Context::default();
    translate_text(&Reply(r#"{"translations":[{"id":1,"text":"你好，马克！"}],"scene_summary_note":"Additional model explanation"}"#),
    &mut page,
    None,
    &mut context,
    "zh-CN",)
    .unwrap();
    assert_eq!(page.regions[0].translation.as_deref(), Some("你好，马克！"));
    assert_eq!(context.recent.len(), 1);

    let mut incomplete_page = self::page();
    let mut context = Context::default();
    translate_text(
        &Reply(r#"{"translations":[],"scene_summary_note":"Not a translation"}"#),
        &mut incomplete_page,
        None,
        &mut context,
        "zh-CN",
    )
    .unwrap_err();
    assert!(incomplete_page.regions[0].translation.is_none());
    assert!(context.recent.is_empty());
}
#[test]
fn model_candidates_can_be_corrected_but_confirmation_is_authoritative() {
    let mut page = page();
    let mut context = Context::default();
    translate_text(&Reply(r#"{"translations":[{"id":1,"text":"你好，马克！"}],"terms":[{"source":"Mark","target":"马克"}]}"#), &mut page, None, &mut context, "zh-CN").unwrap();
    assert!(context.glossary.is_empty());
    assert_eq!(context.proposed_terms["Mark"], "马克");
    assert_eq!(context.recent.len(), 1);
    assert_eq!(page.regions[0].translation.as_deref(), Some("你好，马克！"));
    page.regions[0].translation = None;
    translate_text(&Reply(r#"{"translations":[{"id":1,"text":"你好，马可！"}],"terms":[{"source":" MARK ","target":"马可"}]}"#), &mut page, None, &mut context, "zh-CN").unwrap();
    assert!(context.glossary.is_empty());
    assert_eq!(
        context.proposed_terms,
        BTreeMap::from([("MARK".into(), "马可".into())])
    );
    context
        .confirm_terms(&BTreeMap::from([("Mark".into(), "马克".into())]))
        .unwrap();
    assert!(context.proposed_terms.is_empty());
    page.regions[0].translation = None;
    let conflicts = translate_text(&Reply(r#"{"translations":[{"id":1,"text":"你好"}],"terms":[{"source":" mark ","target":"马可"}]}"#), &mut page, None, &mut context, "zh-CN").unwrap();
    assert_eq!(page.regions[0].translation.as_deref(), Some("你好"));
    assert_eq!(context.glossary["Mark"], "马克");
    assert!(context.proposed_terms.is_empty());
    assert_eq!(
        conflicts,
        vec![TermConflict {
            source: "Mark".into(),
            confirmed_target: "马克".into(),
            proposed_target: "马可".into()
        }]
    );
}

#[test]
fn confirming_terms_resolves_aliases_atomically_without_changing_history() {
    // Matching aliases may disagree; an explicit correction resolves them.
    let mut context = Context {
        glossary: BTreeMap::from([
            ("OMNI-MAN".into(), "奥姆尼曼".into()),
            (" Omni-Man ".into(), "欧姆尼曼".into()),
            ("Omniman".into(), "a distinct spelling".into()),
        ]),
        ..Context::default()
    };
    context
        .proposed_terms
        .insert("omni-man".into(), "另一个候选".into());
    context.remember("OMNI-MAN".into(), "人工审校的旧译文。".into());
    context
        .confirm_terms(&BTreeMap::from([(" Omni-Man ".into(), " 全能侠 ".into())]))
        .unwrap();
    assert_eq!(context.glossary.len(), 2);
    assert_eq!(context.glossary["Omni-Man"], "全能侠");
    assert_eq!(context.glossary["Omniman"], "a distinct spelling");
    assert!(context.proposed_terms.is_empty());
    assert_eq!(context.recent[0].target, "人工审校的旧译文。");
    let before = serde_json::to_value(&context).unwrap();
    for invalid in [
        BTreeMap::from([
            ("omni-man".into(), "新名字".into()),
            ("Other".into(), " ".into()),
        ]),
        BTreeMap::from([("Other".into(), "a".into()), (" OTHER ".into(), "b".into())]),
        BTreeMap::from([(" ".into(), "名字".into())]),
        BTreeMap::from([("Other".into(), "字".repeat(MAX_TERM_CHARS + 1))]),
    ] {
        assert!(context.confirm_terms(&invalid).is_err());
        assert_eq!(serde_json::to_value(&context).unwrap(), before);
    }
    let mut bounded = Context::default();
    bounded
        .confirm_terms(
            &(0..600)
                .map(|i| (format!("Name{i}"), "字".repeat(MAX_TERM_CHARS)))
                .collect(),
        )
        .unwrap();
    assert_eq!(bounded.glossary.len(), 600);
    bounded
        .confirm_terms(&BTreeMap::from([("Extra".into(), "名字".into())]))
        .unwrap();
    assert_eq!(bounded.glossary.len(), 601);
}

#[test]
fn conflicting_model_aliases_reject_text_and_visual_transactions() {
    let terms =
        json!([{"source":"Cecil","target":"塞西尔"},{"source":" CECIL ","target":"西塞尔"}]);
    let (mut page, mut analysis, mut context) = visual_page();
    let before = serde_json::to_value((&page, &analysis, &context)).unwrap();
    let text = json!({"translations":[{"id":1,"text":"不会保存"}],"terms":terms}).to_string();
    translate_text(&Reply(&text), &mut page, None, &mut context, "zh-CN").unwrap_err();
    assert_eq!(
        serde_json::to_value((&page, &analysis, &context)).unwrap(),
        before
    );
    let response = VisualReply::new(
        json!({"translations":[{"id":1,"text":"不会保存","source":"Corrected","speaker":"person"}],"terms":terms,"scene_summary":"Not saved"}),
    );
    translate_visual(
        &response,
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

#[test]
fn visual_translation_reports_conflicting_confirmed_terms() {
    let (mut page, mut analysis, mut context) = visual_page();
    let reply = VisualReply::new(json!({
        "translations":[{"id":1,"text":"你好","source":"Hello, Mark!"}],
        "terms":[{"source":" mark ","target":"马可"}]
    }));
    let conflicts = translate_visual(
        &reply,
        &mut page,
        None,
        &mut context,
        "zh-CN",
        &mut analysis,
        &[255, 216, 255, 217],
    )
    .unwrap();
    assert_eq!(page.regions[0].translation.as_deref(), Some("你好"));
    assert_eq!(context.glossary["Mark"], "马克");
    assert_eq!(
        conflicts,
        vec![TermConflict {
            source: "Mark".into(),
            confirmed_target: "马克".into(),
            proposed_target: "马可".into()
        }]
    );
}

#[test]
fn model_candidate_budget_is_validated_before_state_changes() {
    let mut page = page();
    let mut context = Context {
        proposed_terms: (0..MAX_RETURNED_TERMS)
            .map(|i| (format!("Name{i}"), "名字".into()))
            .collect(),
        ..Context::default()
    };
    let extra = Reply(
        r#"{"translations":[{"id":1,"text":"继续翻译"}],"terms":[{"source":"Extra","target":"名字"}]}"#,
    );
    translate_text(&extra, &mut page, None, &mut context, "zh-CN").unwrap();
    assert_eq!(context.proposed_terms.len(), MAX_RETURNED_TERMS + 1);
    let correction = Reply(
        r#"{"translations":[{"id":1,"text":"已更正"}],"terms":[{"source":" NAME0 ","target":"新名字"},{"source":"name0","target":"新名字"}]}"#,
    );
    page.regions[0].translation = None;
    translate_text(&correction, &mut page, None, &mut context, "zh-CN").unwrap();
    assert_eq!(context.proposed_terms.len(), MAX_RETURNED_TERMS + 1);
    assert_eq!(context.proposed_terms["NAME0"], "新名字");
    assert!(context.glossary.is_empty());

    page.regions[0].translation = None;
    let before = serde_json::to_value((&page, &context)).unwrap();
    let oversized = json!({"translations":[{"id":1,"text":"不会保存"}],"terms":(0..=MAX_RETURNED_TERMS).map(|i| json!({"source":format!("New{i}"),"target":"名字"})).collect::<Vec<_>>()}).to_string();
    translate_text(&Reply(&oversized), &mut page, None, &mut context, "zh-CN").unwrap_err();
    assert_eq!(serde_json::to_value((&page, &context)).unwrap(), before);

    // Invalid stored terminology still fails before a model call.
    context.proposed_terms.insert(" ".into(), "名字".into());
    let captured = CapturedRequests::default();
    translate_text(&captured, &mut page, None, &mut context, "zh-CN").unwrap_err();
    assert!(captured.0.borrow().is_empty());
}

#[test]
fn long_book_keeps_vocabulary_but_sends_relevant_bounded_terms() {
    let mut context = Context::default();
    context.glossary.insert("Hero599".into(), "英雄599".into());
    for i in [597, 598, 599] {
        context
            .proposed_terms
            .insert(format!("Place{i}"), format!("地点{i}"));
    }
    context.remember("Place598".into(), "地点598".into());
    let mut expanded = context.clone();
    for i in 0..599 {
        expanded
            .glossary
            .insert(format!("Hero{i}"), format!("英雄{i}"));
    }
    for i in 0..597 {
        expanded
            .proposed_terms
            .insert(format!("Place{i}"), format!("地点{i}"));
    }
    let before = serde_json::to_value(&context).unwrap();
    let mut current = page();
    current.regions[0].block.text = "HERO599, go to PLACE599!".into();
    let mut next = page();
    next.regions[0].block.text = "Place597 is empty.".into();
    let small = CapturedRequests::default();
    let large = CapturedRequests::default();
    translate_text(
        &small,
        &mut current.clone(),
        Some(&next),
        &mut context.clone(),
        "zh-CN",
    )
    .unwrap();
    translate_text(
        &large,
        &mut current,
        Some(&next),
        &mut expanded.clone(),
        "zh-CN",
    )
    .unwrap();
    let input = &large.0.borrow()[0].1;
    assert_eq!(input, &small.0.borrow()[0].1);
    assert_eq!(input["glossary"]["Hero599"], "英雄599");
    for i in [597, 598, 599] {
        assert_eq!(
            input["proposed_terms"][format!("Place{i}")],
            format!("地点{i}")
        );
    }
    assert!(input["proposed_terms"].get("Place0").is_none());
    let size: usize = ["glossary", "proposed_terms"]
        .into_iter()
        .flat_map(|field| input[field].as_object().unwrap())
        .map(|(key, value)| key.chars().count() + value.as_str().unwrap().chars().count())
        .sum();
    assert!(size <= TERM_CONTEXT_CHARS);
    assert_eq!(serde_json::to_value(&context).unwrap(), before);
    assert_eq!(expanded.glossary.len(), 600);
    assert_eq!(expanded.proposed_terms.len(), 600);
}

#[test]
fn terminology_matches_names_not_word_substrings_or_unreviewed_aliases() {
    let mut context = Context::default();
    context.proposed_terms.insert("Mark".into(), "马克".into());
    context
        .proposed_terms
        .insert("New York".into(), "纽约".into());
    let mut current = page();
    current.regions[0].block.text = "A MARKET in NEW\nYORK".into();
    let input = request(&current, None, &context, "zh-CN", None).unwrap();
    assert!(!input.proposed_terms.contains_key("Mark"));
    assert_eq!(input.proposed_terms["New York"], "纽约");
    current.regions[0].block.text = "Mark's home".into();
    let input = request(&current, None, &context, "zh-CN", None).unwrap();
    assert_eq!(input.proposed_terms["Mark"], "马克");
}

#[test]
fn directly_relevant_confirmed_terms_survive_the_optional_context_budget() {
    let context = Context {
        glossary: (0..80)
            .map(|i| (format!("Hero{i}"), "字".repeat(80)))
            .collect(),
        ..Context::default()
    };
    let mut current = page();
    current.regions[0].block.text = context
        .glossary
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let captured = CapturedRequests::default();
    translate_text(&captured, &mut current, None, &mut context.clone(), "zh-CN").unwrap();
    let input = &captured.0.borrow()[0].1;
    assert_eq!(input["glossary"].as_object().unwrap().len(), 80);
}

struct VisualReply {
    raw: String,
    calls: Cell<usize>,
    request: RefCell<Option<serde_json::Value>>,
}

impl VisualReply {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "callers pass `json!` literals directly"
    )]
    fn new(raw: serde_json::Value) -> Self {
        Self {
            raw: raw.to_string(),
            calls: Cell::new(0),
            request: RefCell::new(None),
        }
    }
}

impl Translator for VisualReply {
    async fn complete(&self, _: &str, _: &str) -> Result<String, TranslationError> {
        panic!("visual translation must delegate the image")
    }

    async fn complete_with_image(
        &self,
        system: &str,
        input: &str,
        jpeg: &[u8],
    ) -> Result<String, TranslationError> {
        assert!(system.contains("ORIGINAL image dimensions"));
        assert_eq!(jpeg, &[255, 216, 255, 217]);
        self.calls.set(self.calls.get() + 1);
        *self.request.borrow_mut() = Some(serde_json::from_str(input).unwrap());
        Ok(self.raw.clone())
    }
}

#[derive(Default)]
struct CapturedRequests(RefCell<Vec<(String, serde_json::Value, bool)>>);

impl CapturedRequests {
    fn record(&self, system: &str, input: &str, visual: bool) -> Result<String, TranslationError> {
        self.0
            .borrow_mut()
            .push((system.into(), serde_json::from_str(input)?, visual));
        Ok(
            json!({"translations":[{"id":1,"text":"不，不行。这是我的决定。真的吗？！等……别——"}]})
                .to_string(),
        )
    }
}

impl Translator for CapturedRequests {
    async fn complete(&self, system: &str, input: &str) -> Result<String, TranslationError> {
        self.record(system, input, false)
    }

    async fn complete_with_image(
        &self,
        system: &str,
        input: &str,
        jpeg: &[u8],
    ) -> Result<String, TranslationError> {
        assert_eq!(jpeg, &[255, 216, 255, 217]);
        self.record(system, input, true)
    }
}

#[test]
fn nontext_guidance_follows_visual_prompt_selection() {
    let default = translation_instructions(true, "zh-CN", None, None).unwrap();
    assert!(default.system.contains(VISUAL_NON_TEXT_INSTRUCTIONS));
    let custom =
        translation_instructions(true, "zh-CN", Some("{{response_schema}}"), None).unwrap();
    assert!(!custom.system.contains(VISUAL_NON_TEXT_INSTRUCTIONS));
}

#[test]
fn custom_prompt_can_omit_terminology_and_keep_existing_context() {
    #[derive(Default)]
    struct Deferred(RefCell<Vec<(String, serde_json::Value)>>);
    impl Translator for Deferred {
        fn prompt_template(&self) -> Option<&str> {
            Some(
                "Translate to {{target_language}}. Keep names in original spelling and script. {{visual}} {{style}} {{response_schema}}",
            )
        }
        async fn complete(&self, system: &str, input: &str) -> Result<String, TranslationError> {
            self.0
                .borrow_mut()
                .push((system.into(), serde_json::from_str(input)?));
            Ok(
                json!({"translations":[{"id":1,"text":"Mauler Twins 越狱了"}],
                "terms":[{"source":"Omni-Man","target":"错误译名"}]})
                .to_string(),
            )
        }
        async fn complete_with_image(
            &self,
            system: &str,
            input: &str,
            _: &[u8],
        ) -> Result<String, TranslationError> {
            self.complete(system, input).await
        }
    }
    let service = Deferred::default();
    let (mut page, mut analysis, mut context) = visual_page();
    context.glossary.insert("Omni-Man".into(), "全能侠".into());
    context
        .proposed_terms
        .insert("Mauler Twins".into(), "莫勒双子".into());
    context.remember("Earlier source".into(), "前文译文".into());
    context.scene_summary = Some("Earlier scene".into());
    let mut visual_page = page.clone();
    let mut visual_context = context.clone();
    translate_missing(&service, &mut page, None, &mut context, "zh-CN", None, None).unwrap();
    translate_missing(
        &service,
        &mut visual_page,
        None,
        &mut visual_context,
        "zh-CN",
        Some(&mut analysis),
        Some(&[255, 216, 255, 217]),
    )
    .unwrap();
    for (system, input) in service.0.borrow().iter() {
        assert!(system.contains("original spelling and script"));
        assert!(!system.contains("未知时自然音译"));
        assert!(input.get("glossary").is_none());
        assert!(input.get("proposed_terms").is_none());
        assert_eq!(input["previous"], json!([]));
        assert!(input.get("scene_summary").is_none());
    }
    for (page, context) in [(page, context), (visual_page, visual_context)] {
        assert_eq!(
            page.regions[0].translation.as_deref(),
            Some("Mauler Twins 越狱了")
        );
        assert_eq!(context.glossary["Omni-Man"], "全能侠");
        assert_eq!(context.proposed_terms["Mauler Twins"], "莫勒双子");
    }
}

#[test]
fn prompt_variables_are_composable_and_unknown_names_are_reported() {
    let prompt = translation_instructions(true, "zh-CN", Some("{{ target_language }}|{{visual}}|{{style}}|{{response_schema}}|{{terminology}}|{literal}"), None).unwrap();
    assert!(prompt.include_terminology);
    assert!(prompt.system.contains("zh-CN"));
    assert!(prompt.system.contains("ORIGINAL image coordinates"));
    assert!(prompt.system.contains(VISUAL_NON_TEXT_INSTRUCTIONS));
    assert!(prompt.system.contains("简中漫画对白"));
    assert!(prompt.system.contains("caller-confirmed terms"));
    assert!(prompt.system.ends_with("{literal}"));
    let prompt = translation_instructions(
        false,
        "en",
        Some("{{visual}}|{{style}}|{{response_schema}}"),
        None,
    )
    .unwrap();
    assert!(!prompt.include_terminology);
    assert!(prompt.system.starts_with("||"));
    assert!(!prompt.system.contains(VISUAL_NON_TEXT_INSTRUCTIONS));
    let variables = BTreeMap::from([
        ("series".into(), "Invincible".into()),
        ("note".into(), "{{terminology}}".into()),
    ]);
    let prompt =
        translation_instructions(false, "en", Some("{{series}} {{note}}"), Some(&variables))
            .unwrap();
    assert_eq!(prompt.system, "Invincible {{terminology}}");
    assert!(!prompt.include_terminology);
    assert!(translation_instructions(false, "en", Some("{{typo}}"), None).is_err());
    assert!(translation_instructions(false, "en", Some("{{style"), None).is_err());
}

#[test]
fn custom_prompt_can_request_relevant_terminology() {
    struct WithTerms;
    impl Translator for WithTerms {
        fn prompt_template(&self) -> Option<&str> {
            Some(
                "Translate to {{target_language}}. {{context}} {{terminology}} {{response_schema}}",
            )
        }
        async fn complete(&self, _: &str, input: &str) -> Result<String, TranslationError> {
            let input: serde_json::Value = serde_json::from_str(input)?;
            assert_eq!(input["glossary"]["Mark"], "马克");
            assert!(
                input["previous"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| item["source"] == "Earlier source")
            );
            Ok(json!({"translations":[{"id":1,"text":"马克来了"}]}).to_string())
        }
    }
    let (mut page, _, mut context) = visual_page();
    page.regions[0].block.text = "Mark arrives".into();
    context.glossary.insert("Mark".into(), "马克".into());
    context.remember("Earlier source".into(), "前文译文".into());
    translate_text(&WithTerms, &mut page, None, &mut context, "zh-CN").unwrap();
    assert_eq!(page.regions[0].translation.as_deref(), Some("马克来了"));
}

#[test]
fn custom_prompt_controls_default_dialogue_formatting() {
    struct Prompt(&'static str);
    impl Translator for Prompt {
        fn prompt_template(&self) -> Option<&str> {
            Some(self.0)
        }
        async fn complete(&self, _: &str, _: &str) -> Result<String, TranslationError> {
            Ok(json!({"translations":[{"id":1,"text":"好。"}]}).to_string())
        }
    }
    for (prompt, expected) in [
        ("{{response_schema}}", "好。"),
        ("{{style}} {{response_schema}}", "好"),
    ] {
        let (mut page, _, mut context) = visual_page();
        translate_missing(
            &Prompt(prompt),
            &mut page,
            None,
            &mut context,
            "zh-CN",
            None,
            None,
        )
        .unwrap();
        assert_eq!(page.regions[0].translation.as_deref(), Some(expected));
    }
}

#[test]
fn terminal_full_stop_cleanup_keeps_meaningful_punctuation() {
    for (input, expected) in [
        ("好。", "好"),
        ("不，不行。这是我的决定。", "不，不行。这是我的决定"),
        ("好。 \n", "好 \n"),
        ("版本 3.14。", "版本 3.14"),
        ("他叫我‘回去’。", "他叫我‘回去’"),
        ("“好。”", "“好。”"),
        ("真的？！", "真的？！"),
        ("等……别——", "等……别——"),
        ("好。。", "好。。"),
        ("。", "。"),
        ("……。", "……。"),
        ("U.S.", "U.S."),
        ("", ""),
    ] {
        let mut output = input.to_owned();
        omit_terminal_full_stop(&mut output);
        assert_eq!(output, expected, "{input:?}");
    }
}

#[test]
fn generated_question_marks_follow_unambiguous_source_and_particles() {
    for (source, translation, expected) in [
        (
            "WHY WOULD WE HAVE COME OTHERWISE?",
            "不然我们来这儿干什么",
            "不然我们来这儿干什么",
        ),
        (
            "MIND IF I STEP IN?",
            "介意我插句话吗。  ",
            "介意我插句话吗？  ",
        ),
        ("ARE YOU SURE？", "你确定吗？", "你确定吗？"),
        ("ARE YOU SURE?", "你确定吗？！", "你确定吗？！"),
        ("TELL ME.", "你知道吗", "你知道吗"),
        (
            "WHAT HAPPENED?",
            "我想知道发生了什么事",
            "我想知道发生了什么事",
        ),
        ("HE SAID, ‘REALLY?’", "他说‘真的吗’", "他说‘真的吗’"),
    ] {
        let mut text = translation.to_owned();
        format_simplified_dialogue(source, &mut text);
        assert_eq!(text, expected, "{source:?}");
    }
}

#[test]
fn question_punctuation_uses_corrected_and_reviewed_source() {
    let (mut page, mut analysis, mut context) = visual_page();
    let response = VisualReply::new(json!({
        "translations":[{"id":1,"text":"介意我插句话吗","source":"MIND IF I STEP IN?"}]
    }));
    translate_visual(
        &response,
        &mut page,
        None,
        &mut context,
        "zh-CN",
        &mut analysis,
        &[255, 216, 255, 217],
    )
    .unwrap();
    assert_eq!(
        page.regions[0].translation.as_deref(),
        Some("介意我插句话吗？")
    );
    assert_eq!(context.recent.last().unwrap().target, "介意我插句话吗？");

    page.regions[0].translation = None;
    analysis.regions[0].corrected_source = Some("A statement.".into());
    let response = VisualReply::new(json!({
        "translations":[{"id":1,"text":"你知道吗","source":"A question?"}]
    }));
    translate_missing(
        &response,
        &mut page,
        None,
        &mut context,
        "zh-CN",
        Some(&mut analysis),
        Some(&[255, 216, 255, 217]),
    )
    .unwrap();
    assert_eq!(page.regions[0].translation.as_deref(), Some("你知道吗"));
    assert_eq!(
        analysis.regions[0].corrected_source.as_deref(),
        Some("A statement.")
    );

    let mut text_page = self::page();
    text_page.regions[0].block.text = "MIND IF I STEP IN?".into();
    let mut context = Context::default();
    translate_text(
        &Reply(r#"{"translations":[{"id":1,"text":"介意我插句话吗"}]}"#),
        &mut text_page,
        None,
        &mut context,
        "zh-CN",
    )
    .unwrap();
    assert_eq!(
        text_page.regions[0].translation.as_deref(),
        Some("介意我插句话吗？")
    );
    assert_eq!(context.recent.last().unwrap().target, "介意我插句话吗？");
}

#[test]
fn generated_style_applies_to_both_transports_and_history_only() {
    for (language, expected) in [
        ("zh-CN", "好"),
        ("zh_Hans", "好"),
        ("zh-TW", "好。"),
        ("ja", "好。"),
    ] {
        let (mut page, mut analysis, mut context) = visual_page();
        context.remember("Reviewed".into(), "人工审校。".into());
        let mut text_page = page.clone();
        let mut text_context = context.clone();
        translate_text(
            &Reply(r#"{"translations":[{"id":1,"text":"好。"}]}"#),
            &mut text_page,
            None,
            &mut text_context,
            language,
        )
        .unwrap();
        translate_visual(
            &VisualReply::new(json!({
                "translations":[{"id":1,"text":"好。","source":"Fine.","speaker":"母亲。"}],
                "scene_summary":"母亲答应了。"
            })),
            &mut page,
            None,
            &mut context,
            language,
            &mut analysis,
            &[255, 216, 255, 217],
        )
        .unwrap();
        for (page, context) in [(page, context), (text_page, text_context)] {
            assert_eq!(page.regions[0].translation.as_deref(), Some(expected));
            assert_eq!(context.recent[1].target, "人工审校。");
            assert_eq!(context.recent.last().unwrap().target, expected);
        }
        assert_eq!(
            analysis.regions[0].corrected_source.as_deref(),
            Some("Fine.")
        );
        assert_eq!(analysis.regions[0].speaker.as_deref(), Some("母亲。"));
        assert_eq!(analysis.scene_summary.as_deref(), Some("母亲答应了。"));
    }
}

#[test]
fn language_style_is_shared_at_request_time_without_rewriting_dialogue() {
    for (language, simplified) in [
        ("zh-CN", true),
        (" ZH_Hans_CN ", true),
        ("zh-SG", true),
        ("zh", true),
        ("en", false),
        ("ja", false),
        ("zh-Hant", false),
        ("zh-TW", false),
        ("zh-HK", false),
    ] {
        let captured = CapturedRequests::default();
        let (mut text_page, _, mut text_context) = visual_page();
        let reviewed = "人工审校句号。保留重复：不，不。";
        text_context.remember("Cecil's reviewed dialogue".into(), reviewed.into());
        text_context
            .proposed_terms
            .insert("Cecil".into(), "塞西尔".into());
        let mut visual_page = text_page.clone();
        let mut visual_context = text_context.clone();
        let mut analysis =
            AnalysisMetadata::new(&image::RgbImage::new(100, 100), vec![], &visual_page);
        translate_text(&captured, &mut text_page, None, &mut text_context, language).unwrap();
        translate_visual(
            &captured,
            &mut visual_page,
            None,
            &mut visual_context,
            language,
            &mut analysis,
            &[255, 216, 255, 217],
        )
        .unwrap();
        let requests = captured.0.borrow();
        assert_eq!(requests.len(), 2);
        assert!(!requests[0].2);
        assert!(requests[1].2);
        for (system, input, _) in requests.iter() {
            assert!(!system.contains(PAGE_CONTEXT_INSTRUCTIONS));
            assert!(input.get("page_context").is_none());
            assert_eq!(input["target_language"], language);
            assert_eq!(input["previous"][1]["target"], reviewed);
            assert_eq!(input["glossary"], json!({"Mark":"马克"}));
            assert_eq!(input["proposed_terms"], json!({"Cecil":"塞西尔"}));
        }
        // Both transports share terminology policy and receive the same
        // language supplement only for Simplified Chinese.
        let text_prefix = instructions(INSTRUCTIONS, "en");
        let visual_prefix = instructions(VISUAL_INSTRUCTIONS, "en");
        let text_style = requests[0].0.strip_prefix(&text_prefix).unwrap();
        let visual_guidance = format!("\n\n{VISUAL_NON_TEXT_INSTRUCTIONS}");
        let visual_style = requests[1]
            .0
            .strip_prefix(&visual_prefix)
            .unwrap()
            .strip_suffix(&visual_guidance)
            .unwrap();
        assert_eq!(text_style, visual_style);
        assert_eq!(!text_style.is_empty(), simplified, "{language}");
        assert!(text_style.chars().count() <= 260);
        if simplified {
            assert!(text_style.contains("未知时自然音译"));
            assert!(text_style.contains("片尾署名、商标、缩写"));
        }
        for (page, context) in [(text_page, text_context), (visual_page, visual_context)] {
            assert_eq!(
                page.regions[0].translation.as_deref(),
                Some("不，不行。这是我的决定。真的吗？！等……别——")
            );
            assert_eq!(context.recent[1].target, reviewed);
            assert_eq!(
                context.glossary,
                BTreeMap::from([("Mark".into(), "马克".into())])
            );
            assert_eq!(
                context.proposed_terms,
                BTreeMap::from([("Cecil".into(), "塞西尔".into())])
            );
        }
    }
}

fn visual_page() -> (Page, AnalysisMetadata, Context) {
    let mut page = page();
    let bounds = Rect {
        x: 10,
        y: 20,
        width: 60,
        height: 20,
    };
    page.regions[0].block.bounds = bounds;
    page.regions[0].block.text = "Hell0, Mark!".into();
    page.regions[0].block.words = vec![Word {
        text: "Hell0,".into(),
        bounds,
        confidence: 48.0,
        line: 0,
    }];
    let mut analysis = AnalysisMetadata::new(
        &image::RgbImage::new(100, 100),
        vec![page.regions[0].block.clone()],
        &page,
    );
    analysis.panels = vec![Panel {
        id: 9,
        bounds: Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
        },
        contour: vec![],
    }];
    analysis.regions[0].panel_id = Some(9);
    analysis.regions[0].speaker_id = Some("reviewed-character-4".into());
    let mut context = Context::default();
    context.glossary.insert("Mark".into(), "马克".into());
    context.scene_summary = Some("Mark arrived home.".into());
    context.remember("Mark?".into(), "马克？".into());
    (page, analysis, context)
}
