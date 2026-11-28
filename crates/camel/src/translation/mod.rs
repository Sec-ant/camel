//! Bounded context and validated, page-level translation transactions.
//!
//! A page is translated in one model request built from its OCR regions, a
//! bounded window of earlier dialogue ([`Context`]), confirmed terminology, and the
//! next page's source text. Responses are validated as a whole before any region,
//! context, or analysis field is updated. Region bounds sent to visual models are
//! original-image pixels with a top-left origin.

mod dialogue_style;
mod prompt;
mod response;
#[cfg(test)]
#[expect(
    clippy::unused_async_trait_impl,
    reason = "test transports answer without waiting"
)]
mod translation_tests;

use dialogue_style::{format_simplified_dialogue, simplified_chinese};
pub use prompt::template_uses;
use prompt::{
    PAGE_CONTEXT_INSTRUCTIONS, RenderedPrompt, add_memory_instructions, add_requested_ids,
    translation_instructions,
};
pub use response::TermConflict;
use response::validate_response;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisMetadata, CoordinateSystem, SemanticSource};
use crate::{Page, Rect};

/// Longest accepted scene summary, in characters.
pub const MAX_SUMMARY_CHARS: usize = 600;
/// Longest accepted speaker description, in characters.
const MAX_SPEAKER_CHARS: usize = 120;
/// Longest accepted translated or corrected region text, in characters.
const MAX_TEXT_CHARS: usize = 4096;
/// Longest accepted glossary source or target, in characters.
const MAX_TERM_CHARS: usize = 128;
/// Most proposed terms accepted from one response.
const MAX_RETURNED_TERMS: usize = 256;
/// Character budget of glossary entries sent per request beyond directly relevant confirmed terms.
const TERM_CONTEXT_CHARS: usize = 4096;
/// Character budget of earlier dialogue kept in the context window.
const MAX_HISTORY_CHARS: usize = 2400;
/// Character budget of next-page source text sent as upcoming context.
const MAX_UPCOMING_CHARS: usize = 1600;
/// Character budget of translation-memory candidates sent per request.
const MAX_MEMORY_CHARS: usize = 600;
/// Most distinct earlier translations remembered per source text.
const MAX_MEMORY_VARIANTS: usize = 2;
/// Most regions that receive translation-memory hints per request.
const MAX_MEMORY_HINTS: usize = 12;

/// Failure to obtain or validate a page translation.
#[derive(Debug, thiserror::Error)]
pub enum TranslationError {
    /// The pending translation request was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// The translation service rejected the request.
    #[error("translation service: {0}")]
    Service(String),
    /// The translation service failed in a way that may succeed on retry.
    #[error("translation service temporarily unavailable: {0}")]
    TransientService(String),
    /// The service requested a wait longer than this run can honor.
    #[error("translation service temporarily unavailable: {0}; rerun later")]
    DeferredService(String),
    /// The translation service refused the content.
    #[error("translation service content_filter: {0}")]
    ContentFilter(String),
    /// The translator cannot accept image input.
    #[error("translation provider does not support image input")]
    UnsupportedVision,
    /// The request could not be serialized or the response is not valid JSON.
    #[error("invalid translation JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// The input or response violates the translation contract.
    #[error("translation response: {0}")]
    Invalid(String),
}

/// A magnified source-image region supplied alongside the page image.
#[derive(Clone, Debug)]
pub struct VisualCrop {
    /// Region shown in the crop.
    pub region_id: u32,
    /// JPEG-encoded crop.
    pub jpeg: Vec<u8>,
}

/// A page image and its optional labeled source close-ups.
#[derive(Clone, Copy, Debug)]
pub struct VisualInput<'a> {
    /// JPEG-encoded page image.
    pub jpeg: &'a [u8],
    /// Labeled close-ups of individual regions.
    pub crops: &'a [VisualCrop],
}

/// Adapter for an asynchronous chat-completion transport.
///
/// Futures carry no `Send` bound so single-threaded hosts such as
/// WebAssembly can implement the transport with their own primitives.
#[expect(
    async_fn_in_trait,
    reason = "translation futures are polled on the caller's executor; wasm transports are !Send"
)]
pub trait Translator {
    /// Completes one text-only request and returns the raw model reply.
    ///
    /// # Errors
    ///
    /// Returns a service error when the transport or provider fails.
    async fn complete(&self, system: &str, input: &str) -> Result<String, TranslationError>;

    /// Optional system prompt template; built-in instructions are used by default.
    fn prompt_template(&self) -> Option<&str> {
        None
    }

    /// Additional literal values available to a custom prompt template.
    fn prompt_variables(&self) -> Option<&BTreeMap<String, String>> {
        None
    }

    /// Completes one request with an accompanying JPEG page image.
    ///
    /// # Errors
    ///
    /// The default implementation returns [`TranslationError::UnsupportedVision`].
    async fn complete_with_image(
        &self,
        _system: &str,
        _input: &str,
        _jpeg: &[u8],
    ) -> Result<String, TranslationError> {
        Err(TranslationError::UnsupportedVision)
    }

    /// Completes a visual request with separately identified source crops.
    ///
    /// # Errors
    ///
    /// The default implementation delegates to [`Translator::complete_with_image`]
    /// without crops and returns [`TranslationError::UnsupportedVision`] otherwise.
    async fn complete_with_crops(
        &self,
        system: &str,
        input: &str,
        jpeg: &[u8],
        crops: &[VisualCrop],
    ) -> Result<String, TranslationError> {
        if crops.is_empty() {
            self.complete_with_image(system, input, jpeg).await
        } else {
            Err(TranslationError::UnsupportedVision)
        }
    }
}

/// Translation state carried from page to page.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Context {
    /// Caller-confirmed terms available to the current translation context.
    pub glossary: BTreeMap<String, String>,
    /// Model suggestions, never automatically promoted to confirmed terms.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub proposed_terms: BTreeMap<String, String>,
    /// Most recent reviewed dialogue, bounded by a character budget.
    pub recent: Vec<Exchange>,
    /// Summary of the most recently translated scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_summary: Option<String>,
    /// Earlier translations indexed by exact normalized source text.
    /// Rebuilt from reviewed pages when resuming a project.
    #[serde(skip)]
    pub translation_memory: Arc<BTreeMap<String, Vec<String>>>,
}

impl Context {
    /// Confirms or corrects terminology atomically without rewriting dialogue.
    ///
    /// Matching trims surrounding whitespace and folds ASCII case only;
    /// punctuation such as a hyphen remains significant. Confirmed entries
    /// replace matching old values and remove matching model suggestions.
    ///
    /// # Errors
    ///
    /// Returns [`TranslationError::Invalid`] without changing the context when a
    /// term is empty, too long, or conflicts with another confirmed term.
    pub fn confirm_terms(
        &mut self,
        terms: &BTreeMap<String, String>,
    ) -> Result<(), TranslationError> {
        let confirmed = term_index(terms.iter().map(|(s, t)| (s.as_str(), t.as_str())))?;
        let mut glossary = self.glossary.clone();
        let mut proposed = self.proposed_terms.clone();
        // Remove matching aliases before validation so an explicit correction
        // can resolve conflicting case and whitespace variants of a term.
        glossary.retain(|source, _| !confirmed.contains_key(&term_key(source)));
        proposed.retain(|source, _| !confirmed.contains_key(&term_key(source)));
        glossary.extend(confirmed.into_values());
        let glossary = term_index(glossary.iter().map(|(s, t)| (s.as_str(), t.as_str())))?;
        let mut proposed = term_index(proposed.iter().map(|(s, t)| (s.as_str(), t.as_str())))?;
        proposed.retain(|key, _| !glossary.contains_key(key));
        self.glossary = glossary.into_values().collect();
        self.proposed_terms = proposed.into_values().collect();
        Ok(())
    }

    /// Adds reviewed dialogue to the bounded context window.
    pub fn remember(&mut self, source: String, target: String) {
        self.remember_with_speaker(source, target, None);
    }

    /// Adds reviewed dialogue and an optional page-local speaker description.
    pub fn remember_with_speaker(
        &mut self,
        source: String,
        target: String,
        speaker: Option<String>,
    ) {
        self.remember_exchange(Exchange {
            source,
            target,
            speaker,
        });
    }

    fn remember_exchange(&mut self, exchange: Exchange) {
        let key = match_text(&exchange.source);
        if key.chars().any(char::is_alphanumeric) && !exchange.target.trim().is_empty() {
            let variants = Arc::make_mut(&mut self.translation_memory)
                .entry(key)
                .or_default();
            if let Some(index) = variants
                .iter()
                .position(|target| target == &exchange.target)
            {
                variants.remove(index);
            }
            variants.push(exchange.target.clone());
            if variants.len() > MAX_MEMORY_VARIANTS {
                variants.remove(0);
            }
        }
        self.recent.push(exchange);
        let count = recent_start(&self.recent);
        self.recent.drain(..count);
    }
}

fn term_key(source: &str) -> String {
    source.trim().to_ascii_lowercase()
}

/// The lookup key is normalized; the value retains a trimmed display spelling.
fn term_index<'a>(
    terms: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<BTreeMap<String, (String, String)>, TranslationError> {
    let mut indexed = BTreeMap::new();
    for (source, target) in terms {
        validate_text(source, MAX_TERM_CHARS, "term source")?;
        validate_text(target, MAX_TERM_CHARS, "term target")?;
        let source = source.trim();
        let target = target.trim();
        let key = term_key(source);
        if let Some((_, existing)) = indexed.get(&key) {
            if existing != target {
                return Err(TranslationError::Invalid(format!(
                    "conflicting glossary entry: {source}"
                )));
            }
        } else {
            indexed.insert(key, (source.to_owned(), target.to_owned()));
        }
    }
    Ok(indexed)
}

/// One reviewed source/translation pair.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Exchange {
    /// Source dialogue.
    pub source: String,
    /// Reviewed translation.
    pub target: String,
    /// Page-local speaker description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

#[derive(Debug, Serialize)]
struct Request<'a> {
    target_language: &'a str,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    glossary: BTreeMap<&'a str, &'a str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    proposed_terms: BTreeMap<&'a str, &'a str>,
    previous: &'a [Exchange],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    translation_memory: Vec<MemoryHint<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scene_summary: Option<&'a str>,
    regions: Vec<InputRegion<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    page_context: Vec<PageDialogue<'a>>,
    upcoming: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_size: Option<ImageSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    coordinate_system: Option<CoordinateSystem>,
}

impl Request<'_> {
    fn clear_history(&mut self) {
        self.previous = &[];
        self.upcoming.clear();
        self.translation_memory.clear();
        self.scene_summary = None;
    }
}

#[derive(Debug, Serialize)]
struct MemoryHint<'a> {
    id: u32,
    candidates: Vec<&'a str>,
}

#[derive(Debug, Serialize)]
struct PageDialogue<'a> {
    id: u32,
    source: &'a str,
    translation: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speaker: Option<&'a str>,
}

#[derive(Debug, Serialize)]
struct ImageSize {
    width: u32,
    height: u32,
}

#[derive(Debug, Serialize)]
struct InputRegion<'a> {
    id: u32,
    source: &'a str,
    area: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    bounds: Option<Rect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    panel_id: Option<u32>,
}

/// Fills only missing or blank translations, preserving existing dialogue and annotations.
///
/// `upcoming` supplies raw dialogue from the next page without another model
/// call. The full page is supplied as read-only context, then remembered once
/// in reading order after the response validates. Visual input selects visual
/// translation and requires analysis metadata. Complete and empty pages do not
/// call the translator. Returns the model's suggestions that disagree with
/// confirmed terms.
///
/// # Errors
///
/// Returns the translator's error, or [`TranslationError::Json`] or
/// [`TranslationError::Invalid`] when the input or response fails validation,
/// including an empty page image or `analysis` that does not describe `page`;
/// on error the page, context, and analysis are unchanged.
///
/// # Panics
///
/// Panics only if a region validated against the page or analysis disappears
/// between validation and application, which cannot happen.
pub async fn translate_missing_page(
    translator: &impl Translator,
    page: &mut Page,
    upcoming: Option<&Page>,
    context: &mut Context,
    target_language: &str,
    mut analysis: Option<&mut AnalysisMetadata>,
    visual: Option<VisualInput<'_>>,
) -> Result<Vec<TermConflict>, TranslationError> {
    let jpeg = visual.map(|input| input.jpeg);
    let crops = visual.map_or(&[][..], |input| input.crops);
    let expected: BTreeSet<_> = page
        .regions
        .iter()
        .filter(|region| {
            region
                .translation
                .as_deref()
                .is_none_or(|text| text.trim().is_empty())
        })
        .map(|region| region.block.id)
        .collect();
    if expected.is_empty() {
        remember_page(page, analysis.as_deref(), context);
        return Ok(Vec::new());
    }
    if jpeg.is_some_and(|jpeg| jpeg.is_empty() || analysis.is_none()) {
        return Err(TranslationError::Invalid(
            "visual translation requires analysis and a page image".into(),
        ));
    }
    if !crops.is_empty()
        && (jpeg.is_none()
            || crops
                .iter()
                .any(|crop| crop.jpeg.is_empty() || !expected.contains(&crop.region_id)))
    {
        return Err(TranslationError::Invalid(
            "crops must identify requested regions and include an image".into(),
        ));
    }
    let metadata = analysis.as_deref();
    let mut request = request(page, upcoming, context, target_language, metadata)?;
    let RenderedPrompt {
        mut system,
        include_terminology: include_terms,
        include_context,
        use_style,
    } = translation_instructions(
        jpeg.is_some(),
        target_language,
        translator.prompt_template(),
        translator.prompt_variables(),
    )?;
    if !include_terms {
        request.glossary.clear();
        request.proposed_terms.clear();
    }
    request.scene_summary = metadata
        .and_then(|analysis| analysis.scene_summary.as_deref())
        .or(request.scene_summary);
    let dialogue = page_dialogue(page, metadata);
    request
        .regions
        .retain(|region| expected.contains(&region.id));
    for region in &mut request.regions {
        region.source = dialogue
            .iter()
            .find(|dialogue| dialogue.id == region.id)
            .expect("validated page region")
            .source;
    }
    request.translation_memory = memory_hints(context, &request.regions);
    // Fresh pages already supply every source in `regions`; avoid duplicating
    // that text unless reviewed dialogue or speaker context must be carried.
    if dialogue
        .iter()
        .any(|region| region.translation.is_some() || region.speaker.is_some())
    {
        request.page_context = dialogue;
    }
    if !include_context {
        request.clear_history();
    }
    add_memory_instructions(&mut system, !request.translation_memory.is_empty());
    if !request.page_context.is_empty() {
        system.push_str(PAGE_CONTEXT_INSTRUCTIONS);
    }
    if !crops.is_empty() {
        system.push_str("\n\nAdditional labeled images are close-ups of the original page for the specified region IDs. Use them to read small lettering; the first image and original_size still describe the whole page.");
    }
    add_requested_ids(&mut system, &expected, translator.prompt_template());
    let input = serde_json::to_string(&request)?;
    let raw = match jpeg {
        Some(jpeg) => {
            translator
                .complete_with_crops(&system, &input, jpeg, crops)
                .await?
        }
        None => translator.complete(&system, &input).await?,
    };
    let mut response = validate_response(&raw, &expected, context, jpeg.is_some(), !include_terms)?;
    // All response IDs, annotations and terminology validate before mutation.
    for region in &mut page.regions {
        let Some(mut item) = response.translations.remove(&region.block.id) else {
            continue;
        };
        if use_style && simplified_chinese(target_language) {
            let reviewed_source = analysis.as_deref().and_then(|analysis| {
                analysis
                    .regions
                    .iter()
                    .find(|geometry| geometry.region_id == region.block.id)
                    .and_then(|geometry| geometry.corrected_source.as_deref())
            });
            let source = reviewed_source
                .or(item.source.as_deref())
                .unwrap_or(&region.block.text);
            format_simplified_dialogue(source, &mut item.text);
        }
        region.translation = Some(item.text);
        if let Some(analysis) = &mut analysis {
            let geometry = analysis
                .regions
                .iter_mut()
                .find(|geometry| geometry.region_id == region.block.id)
                .expect("validated analysis region");
            let added_annotation = (geometry.corrected_source.is_none() && item.source.is_some())
                || (geometry.speaker.is_none() && item.speaker.is_some());
            if geometry.corrected_source.is_none() {
                geometry.corrected_source = item.source;
            }
            if geometry.speaker.is_none() {
                geometry.speaker = item.speaker;
            }
            if geometry.semantic_source.is_none() && added_annotation {
                geometry.semantic_source = Some(SemanticSource::Model);
            }
        }
    }
    context.proposed_terms = response.proposed_terms;
    if let Some(analysis) = &mut analysis
        && analysis.scene_summary.is_none()
        && response.scene_summary.is_some()
    {
        analysis.scene_summary = response.scene_summary;
        analysis.scene_summary_source = Some(SemanticSource::Model);
    }
    remember_page(page, analysis.as_deref(), context);
    Ok(response.conflicts)
}

fn page_dialogue<'a>(
    page: &'a Page,
    analysis: Option<&'a AnalysisMetadata>,
) -> Vec<PageDialogue<'a>> {
    page.regions
        .iter()
        .map(|region| {
            let geometry = analysis.and_then(|analysis| {
                analysis
                    .regions
                    .iter()
                    .find(|geometry| geometry.region_id == region.block.id)
            });
            PageDialogue {
                id: region.block.id,
                source: geometry
                    .and_then(|geometry| geometry.corrected_source.as_deref())
                    .unwrap_or(&region.block.text),
                translation: region
                    .translation
                    .as_deref()
                    .filter(|text| !text.trim().is_empty()),
                speaker: geometry.and_then(|geometry| geometry.speaker.as_deref()),
            }
        })
        .collect()
}

/// Replays current reviewed dialogue once in page reading order. Stored context
/// snapshots are deliberately not replayed, since their wording may be stale.
pub fn remember_page(page: &Page, analysis: Option<&AnalysisMetadata>, context: &mut Context) {
    if let Some(summary) = analysis.and_then(|analysis| analysis.scene_summary.as_ref()) {
        context.scene_summary = Some(summary.clone());
    }
    for dialogue in page_dialogue(page, analysis) {
        if let Some(target) = dialogue.translation {
            context.remember_with_speaker(
                dialogue.source.to_owned(),
                target.to_owned(),
                dialogue.speaker.map(str::to_owned),
            );
        }
    }
}

/// The text-matching key shared by translation memory and terminology checks:
/// whitespace runs collapse to one space and ASCII letters are lowercased.
#[must_use]
pub fn match_text(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Whether `text` contains `term` without the term's ASCII word edges
/// continuing into a neighboring word; both are expected as [`match_text`] keys.
#[must_use]
pub fn mentions(text: &str, term: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(term).any(|(start, _)| {
        (!term.starts_with(word) || !text[..start].ends_with(word))
            && (!term.ends_with(word) || !text[start + term.len()..].starts_with(word))
    })
}

type Terms<'a> = BTreeMap<&'a str, &'a str>;

fn select_terms<'a>(
    context: &'a Context,
    current: &[String],
    upcoming: &[String],
) -> (Terms<'a>, Terms<'a>) {
    let upcoming: Vec<_> = upcoming.iter().map(|s| match_text(s)).collect();
    let previous: Vec<_> = context.recent[recent_start(&context.recent)..]
        .iter()
        .flat_map(|exchange| [&exchange.source, &exchange.target])
        .chain(context.scene_summary.iter())
        .map(|s| match_text(s))
        .collect();
    let mut ranked = Vec::new();
    for (confirmed, terms) in [(true, &context.glossary), (false, &context.proposed_terms)] {
        for (source, target) in terms {
            let key = match_text(source);
            let translated = match_text(target);
            let relevance = [current, &upcoming, &previous]
                .into_iter()
                .position(|texts| {
                    texts
                        .iter()
                        .any(|s| mentions(s, &key) || mentions(s, &translated))
                })
                .map_or(0, |index| 3 - index);
            if relevance > 0 {
                ranked.push((relevance, confirmed, source.as_str(), target.as_str()));
            }
        }
    }
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(b.2))
    });
    let (mut glossary, mut proposed) = (Terms::new(), Terms::new());
    let mut remaining = TERM_CONTEXT_CHARS;
    for (relevance, confirmed, source, target) in ranked {
        let size = source.chars().count() + target.chars().count();
        // Directly relevant confirmed choices are never silently omitted. The
        // extra terminology window stays bounded as the book vocabulary grows.
        if size > remaining && !(confirmed && relevance == 3) {
            continue;
        }
        remaining = remaining.saturating_sub(size);
        if confirmed {
            &mut glossary
        } else {
            &mut proposed
        }
        .insert(source, target);
    }
    (glossary, proposed)
}

fn request<'a>(
    page: &'a Page,
    upcoming: Option<&Page>,
    context: &'a Context,
    language: &'a str,
    analysis: Option<&AnalysisMetadata>,
) -> Result<Request<'a>, TranslationError> {
    let expected: BTreeSet<_> = page.regions.iter().map(|region| region.block.id).collect();
    if expected.len() != page.regions.len() {
        return Err(TranslationError::Invalid(
            "duplicate input region ids".into(),
        ));
    }
    term_index(
        context
            .glossary
            .iter()
            .map(|(s, t)| (s.as_str(), t.as_str())),
    )?;
    term_index(
        context
            .proposed_terms
            .iter()
            .map(|(s, t)| (s.as_str(), t.as_str())),
    )?;
    if let Some(summary) = &context.scene_summary {
        validate_text(summary, MAX_SUMMARY_CHARS, "scene summary")?;
    }
    let mut panels = BTreeMap::new();
    if let Some(analysis) = analysis {
        for region in &analysis.regions {
            if !expected.contains(&region.region_id)
                || panels.insert(region.region_id, region.panel_id).is_some()
            {
                return Err(TranslationError::Invalid(
                    "analysis has unexpected or duplicate region ids".into(),
                ));
            }
        }
        if panels.len() != expected.len() {
            return Err(TranslationError::Invalid(
                "analysis is missing regions".into(),
            ));
        }
    }
    let mut remaining = MAX_UPCOMING_CHARS;
    let upcoming: Vec<String> = upcoming
        .into_iter()
        .flat_map(|page| &page.regions)
        .take(8)
        .filter_map(|region| {
            if remaining == 0 {
                return None;
            }
            let text: String = region.block.text.chars().take(remaining).collect();
            remaining -= text.chars().count();
            Some(text)
        })
        .collect();
    let current: Vec<_> = page
        .regions
        .iter()
        .flat_map(|region| {
            std::iter::once(region.block.text.as_str()).chain(region.translation.as_deref())
        })
        .chain(
            analysis
                .into_iter()
                .flat_map(|metadata| metadata.regions.iter())
                .flat_map(|region| {
                    region
                        .corrected_source
                        .as_deref()
                        .into_iter()
                        .chain(region.speaker.as_deref())
                }),
        )
        .chain(analysis.and_then(|metadata| metadata.scene_summary.as_deref()))
        .map(match_text)
        .collect();
    let (glossary, proposed_terms) = select_terms(context, &current, &upcoming);
    let regions: Vec<_> = page
        .regions
        .iter()
        .map(|region| InputRegion {
            id: region.block.id,
            source: &region.block.text,
            area: region
                .bubble
                .interior
                .iter()
                .map(|span| u64::from(span.end.saturating_sub(span.start)))
                .sum(),
            bounds: analysis.map(|_| region.block.bounds),
            panel_id: panels.get(&region.block.id).copied().flatten(),
        })
        .collect();
    let translation_memory = memory_hints(context, &regions);
    Ok(Request {
        target_language: language,
        glossary,
        proposed_terms,
        previous: &context.recent[recent_start(&context.recent)..],
        translation_memory,
        scene_summary: context.scene_summary.as_deref(),
        regions,
        page_context: Vec::new(),
        upcoming,
        original_size: analysis.map(|_| ImageSize {
            width: page.width,
            height: page.height,
        }),
        coordinate_system: analysis.map(|_| CoordinateSystem::ImagePixelsTopLeft),
    })
}

fn memory_hints<'a>(context: &'a Context, regions: &[InputRegion<'_>]) -> Vec<MemoryHint<'a>> {
    let mut remaining = MAX_MEMORY_CHARS;
    let mut hints = Vec::new();
    for region in regions {
        let source = match_text(region.source);
        let Some(variants) = context.translation_memory.get(&source) else {
            continue;
        };
        let mut candidates = Vec::new();
        for target in variants.iter().rev() {
            if context.glossary.iter().any(|(term, confirmed)| {
                mentions(&source, &match_text(term)) && !target.contains(confirmed.trim())
            }) {
                continue;
            }
            let length = target.chars().count();
            if length <= remaining {
                remaining -= length;
                candidates.push(target.as_str());
            }
        }
        if !candidates.is_empty() {
            hints.push(MemoryHint {
                id: region.id,
                candidates,
            });
            if hints.len() == MAX_MEMORY_HINTS {
                break;
            }
        }
    }
    hints
}

fn recent_start(recent: &[Exchange]) -> usize {
    let mut chars = 0;
    let keep = recent
        .iter()
        .rev()
        .take(12)
        .take_while(|pair| {
            chars += pair.source.chars().count()
                + pair.target.chars().count()
                + pair
                    .speaker
                    .as_deref()
                    .map_or(0, |speaker| speaker.chars().count());
            chars <= MAX_HISTORY_CHARS
        })
        .count();
    recent.len() - keep
}

fn validate_text(text: &str, maximum: usize, name: &str) -> Result<(), TranslationError> {
    if text.trim().is_empty() || text.chars().count() > maximum {
        return Err(TranslationError::Invalid(format!(
            "{name} must contain 1–{maximum} characters"
        )));
    }
    Ok(())
}
