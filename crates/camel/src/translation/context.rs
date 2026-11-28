//! Reviewed dialogue, terminology, and exact-source translation memory.

use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};

use super::protocol::{MAX_TERM_CHARS, TranslationError, validate_text};

/// Character budget of earlier dialogue kept in the context window.
const MAX_HISTORY_CHARS: usize = 2400;
/// Most distinct earlier translations remembered per source text.
const MAX_MEMORY_VARIANTS: usize = 2;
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

pub(super) fn term_key(source: &str) -> String {
    source.trim().to_ascii_lowercase()
}

/// The lookup key is normalized; the value retains a trimmed display spelling.
pub(super) fn term_index<'a>(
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

pub(super) fn recent_start(recent: &[Exchange]) -> usize {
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
