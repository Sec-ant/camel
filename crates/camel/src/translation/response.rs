//! Parsing and whole-response validation before translations are applied.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{
    context::{Context, term_index, term_key},
    protocol::{
        MAX_RETURNED_TERMS, MAX_SPEAKER_CHARS, MAX_SUMMARY_CHARS, MAX_TERM_CHARS, MAX_TEXT_CHARS,
        TranslationError, validate_text,
    },
};

#[derive(Debug, Deserialize)]
struct Response {
    translations: Vec<Item>,
    #[serde(default)]
    terms: Vec<Term>,
    #[serde(default)]
    scene_summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    #[serde(deserialize_with = "deserialize_region_id")]
    id: u32,
    pub(super) text: String,
    #[serde(default)]
    pub(super) source: Option<String>,
    #[serde(default)]
    pub(super) speaker: Option<String>,
}

fn deserialize_region_id<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum RegionId {
        Number(u32),
        Text(String),
    }
    match RegionId::deserialize(deserializer)? {
        RegionId::Number(id) => Ok(id),
        RegionId::Text(value) => {
            let value = value.trim();
            let value = value.strip_suffix(',').unwrap_or(value);
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(serde::de::Error::custom("invalid region ID"));
            }
            value.parse().map_err(serde::de::Error::custom)
        }
    }
}

#[derive(Debug, Deserialize)]
struct Term {
    source: String,
    target: String,
}

/// A model suggestion that disagrees with a caller-confirmed term.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TermConflict {
    /// Term as written in the source.
    pub source: String,
    /// Caller-confirmed translation.
    pub confirmed_target: String,
    /// Translation the model proposed instead.
    pub proposed_target: String,
}

pub(super) struct ValidatedResponse {
    pub(super) conflicts: Vec<TermConflict>,
    pub(super) translations: BTreeMap<u32, Item>,
    pub(super) proposed_terms: BTreeMap<String, String>,
    pub(super) scene_summary: Option<String>,
}

pub(super) fn validate_response(
    raw: &str,
    expected: &BTreeSet<u32>,
    context: &Context,
    visual: bool,
    ignore_terms: bool,
) -> Result<ValidatedResponse, TranslationError> {
    let mut response: Response = serde_json::from_str(raw)?;
    if ignore_terms {
        response.terms.clear();
    }
    if response.terms.len() > MAX_RETURNED_TERMS {
        return Err(TranslationError::Invalid(format!(
            "response terms exceed {MAX_RETURNED_TERMS} entries"
        )));
    }
    if !visual
        && (response.scene_summary.is_some()
            || response
                .translations
                .iter()
                .any(|item| item.source.is_some() || item.speaker.is_some()))
    {
        return Err(TranslationError::Invalid(
            "semantic annotations require visual translation".into(),
        ));
    }
    if let Some(summary) = &response.scene_summary {
        validate_text(summary, MAX_SUMMARY_CHARS, "scene summary")?;
    }
    let mut translations = BTreeMap::new();
    for item in response.translations {
        validate_text(&item.text, MAX_TEXT_CHARS, "translation")?;
        if let Some(source) = &item.source {
            validate_text(source, MAX_TEXT_CHARS, "corrected source")?;
        }
        if let Some(speaker) = &item.speaker {
            validate_text(speaker, MAX_SPEAKER_CHARS, "speaker")?;
        }
        if !expected.contains(&item.id) {
            return Err(TranslationError::Invalid(format!(
                "unexpected region ID {}",
                item.id
            )));
        }
        let id = item.id;
        if translations.insert(id, item).is_some() {
            return Err(TranslationError::Invalid(format!(
                "duplicate region ID {id}"
            )));
        }
    }
    let missing: Vec<_> = expected
        .iter()
        .filter(|id| !translations.contains_key(id))
        .map(u32::to_string)
        .collect();
    if !missing.is_empty() {
        return Err(TranslationError::Invalid(format!(
            "missing region IDs: {}",
            missing.join(", ")
        )));
    }
    let glossary = term_index(
        context
            .glossary
            .iter()
            .map(|(s, t)| (s.as_str(), t.as_str())),
    )?;
    let mut proposed = term_index(
        context
            .proposed_terms
            .iter()
            .map(|(s, t)| (s.as_str(), t.as_str())),
    )?;
    let mut conflicts = Vec::new();
    for term in &response.terms {
        validate_text(&term.source, MAX_TERM_CHARS, "term source")?;
        validate_text(&term.target, MAX_TERM_CHARS, "term target")?;
        if let Some((source, confirmed_target)) = glossary.get(&term_key(&term.source))
            && confirmed_target != term.target.trim()
        {
            conflicts.push(TermConflict {
                source: source.clone(),
                confirmed_target: confirmed_target.clone(),
                proposed_target: term.target.trim().to_owned(),
            });
        }
    }
    let returned = term_index(
        response
            .terms
            .iter()
            .filter(|term| !glossary.contains_key(&term_key(&term.source)))
            .map(|term| (term.source.as_str(), term.target.as_str())),
    )?;
    proposed.retain(|key, _| !glossary.contains_key(key));
    for (key, (source, target)) in returned {
        proposed.insert(key, (source, target));
    }
    Ok(ValidatedResponse {
        conflicts,
        translations,
        proposed_terms: proposed.into_values().collect(),
        scene_summary: response.scene_summary,
    })
}

#[cfg(test)]
mod tests {
    use super::Item;

    #[test]
    fn response_ids_accept_unambiguous_numeric_strings_only() {
        for raw in [
            r#"{"id":4,"text":"好"}"#,
            r#"{"id":"4","text":"好"}"#,
            r#"{"id":"4,","text":"好"}"#,
        ] {
            assert_eq!(serde_json::from_str::<Item>(raw).unwrap().id, 4);
        }
        for raw in [
            r#"{"id":"4,5","text":"好"}"#,
            r#"{"id":"-4","text":"好"}"#,
            r#"{"id":"4,,","text":"好"}"#,
        ] {
            serde_json::from_str::<Item>(raw).unwrap_err();
        }
    }
}
