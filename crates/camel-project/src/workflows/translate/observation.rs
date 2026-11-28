//! Tracks source evidence for model-proposed terminology.

use camel::translation::{TranslationError, Translator, VisualCrop, match_text};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

use crate::{Record, host::Host, remote::Remote};

// Keep the actual request and response available to the scene scheduler so
// candidate terms can be traced back to the pages that supplied their context.
pub(super) struct ObservedRemote<'r, 'a, H> {
    pub(super) remote: &'r Remote<'a, H>,
    pub(super) observe: bool,
    pub(super) exchange: RefCell<Option<(Value, Option<Value>)>>,
}

impl<H: Host> ObservedRemote<'_, '_, H> {
    fn observe(&self, input: &str, result: &Result<String, TranslationError>) {
        if !self.observe {
            return;
        }
        let request = serde_json::from_str(input).expect("translation request is valid JSON");
        let response = result
            .as_ref()
            .ok()
            .and_then(|text| serde_json::from_str(text).ok());
        *self.exchange.borrow_mut() = Some((request, response));
    }
}

impl<H: Host> Translator for ObservedRemote<'_, '_, H> {
    fn prompt_template(&self) -> Option<&str> {
        self.remote.prompt_template()
    }
    fn prompt_variables(&self) -> Option<&BTreeMap<String, String>> {
        self.remote.prompt_variables()
    }
    async fn complete(&self, system: &str, input: &str) -> Result<String, TranslationError> {
        let result = self.remote.complete(system, input).await;
        self.observe(input, &result);
        result
    }

    async fn complete_with_image(
        &self,
        system: &str,
        input: &str,
        jpeg: &[u8],
    ) -> Result<String, TranslationError> {
        let result = self.remote.complete_with_image(system, input, jpeg).await;
        self.observe(input, &result);
        result
    }

    async fn complete_with_crops(
        &self,
        system: &str,
        input: &str,
        jpeg: &[u8],
        crops: &[VisualCrop],
    ) -> Result<String, TranslationError> {
        let result = self
            .remote
            .complete_with_crops(system, input, jpeg, crops)
            .await;
        self.observe(input, &result);
        result
    }
}

/// Source texts of `record` regions listed in a request's translation memory,
/// including reviewed corrections.
pub(super) fn memory_sources(record: &Record, request: &Value) -> impl Iterator<Item = String> {
    let memory_ids: BTreeSet<_> = request["translation_memory"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["id"].as_u64())
        .collect();
    record
        .page
        .regions
        .iter()
        .filter(move |region| memory_ids.contains(&u64::from(region.block.id)))
        .flat_map(|region| {
            let corrected = record
                .analysis
                .as_ref()
                .and_then(|analysis| {
                    analysis
                        .regions
                        .iter()
                        .find(|geometry| geometry.region_id == region.block.id)
                })
                .and_then(|geometry| geometry.corrected_source.as_deref());
            std::iter::once(region.block.text.as_str()).chain(corrected)
        })
        .map(match_text)
        .collect::<Vec<_>>()
        .into_iter()
}

pub(super) fn previous_sources(request: &Value) -> BTreeSet<&str> {
    request["previous"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["source"].as_str())
        .collect()
}
