//! Shared translation limits and the model transport contract.

use std::collections::BTreeMap;

/// Longest accepted scene summary, in characters.
pub const MAX_SUMMARY_CHARS: usize = 600;
/// Longest accepted speaker description, in characters.
pub(super) const MAX_SPEAKER_CHARS: usize = 120;
/// Longest accepted translated or corrected region text, in characters.
pub(super) const MAX_TEXT_CHARS: usize = 4096;
/// Longest accepted glossary source or target, in characters.
pub(super) const MAX_TERM_CHARS: usize = 128;
/// Most proposed terms accepted from one response.
pub(super) const MAX_RETURNED_TERMS: usize = 256;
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

pub(super) fn validate_text(
    text: &str,
    maximum: usize,
    name: &str,
) -> Result<(), TranslationError> {
    if text.trim().is_empty() || text.chars().count() > maximum {
        return Err(TranslationError::Invalid(format!(
            "{name} must contain 1–{maximum} characters"
        )));
    }
    Ok(())
}
