//! Service flags, configuration defaults, and API credentials.

use anyhow::{Context as _, Result};
use clap::Args;
use std::path::PathBuf;

use crate::config;

#[derive(Debug, Args)]
pub(super) struct ServiceArgs {
    /// Base URL of an OpenAI-compatible chat completions service.
    #[arg(long, env = "CAMEL_BASE_URL")]
    base_url: Option<String>,
    /// Translation model identifier.
    #[arg(long, env = "CAMEL_MODEL")]
    model: Option<String>,
    /// Use this model if the preferred model remains unavailable or cannot finish.
    #[arg(long, env = "CAMEL_FALLBACK_MODEL")]
    fallback_model: Option<String>,
    /// Read the API key from this file; defaults to the Camel configuration directory.
    #[arg(long, env = "CAMEL_API_KEY_FILE")]
    api_key_file: Option<PathBuf>,
    /// Target language code [default: zh-CN].
    #[arg(long)]
    target_language: Option<String>,
    /// Translate OCR alone, without the page image or visual corrections.
    #[arg(long)]
    text_only: bool,
    /// Read the translation prompt template from a UTF-8 file.
    #[arg(long)]
    prompt: Option<PathBuf>,
}

#[derive(Debug)]
pub(super) struct ServiceOptions {
    base_url: String,
    model: String,
    fallback_model: Option<String>,
    api_key_file: Option<PathBuf>,
    target_language: String,
    text_only: bool,
    prompt: Option<PathBuf>,
    request_options: std::collections::BTreeMap<String, serde_json::Value>,
    variables: std::collections::BTreeMap<String, String>,
}

impl ServiceOptions {
    pub(super) fn prompt(&self) -> Option<&std::path::Path> {
        self.prompt.as_deref()
    }

    /// The pipeline's service settings with a prompt template or audit
    /// policy. The API key is read now but reported missing only when a
    /// request is needed.
    pub(super) fn settings(&self, prompt: Option<String>) -> camel_project::Service {
        camel_project::Service {
            base_url: self.base_url.clone(),
            model: self.model.clone(),
            fallback_model: self.fallback_model.clone(),
            target_language: self.target_language.clone(),
            text_only: self.text_only,
            prompt,
            request_options: self.request_options.clone(),
            variables: self.variables.clone(),
            api_key: self.api_key(),
        }
    }

    fn api_key(&self) -> Result<camel_project::ApiKey, String> {
        if let Ok(value) = std::env::var("CAMEL_API_KEY") {
            return Ok(camel_project::ApiKey::new(value));
        }
        let path = self
            .api_key_file
            .clone()
            .or_else(|| config::config_dir().map(|path| path.join("api-key")))
            .ok_or("set CAMEL_API_KEY or --api-key-file")?;
        std::fs::read_to_string(&path)
            .map(camel_project::ApiKey::new)
            .map_err(|error| format!("read API key from {}: {error}", path.display()))
    }
}

impl ServiceArgs {
    pub(super) fn resolve(self, defaults: config::TranslationDefaults) -> Result<ServiceOptions> {
        camel_project::Service::validate_options(&defaults.request_options, &defaults.variables)?;
        Ok(ServiceOptions {
            base_url: self.base_url.or(defaults.base_url).context(
                "set --base-url, CAMEL_BASE_URL or translation.base_url in the configuration",
            )?,
            model: self
                .model
                .or(defaults.model)
                .context("set --model, CAMEL_MODEL or translation.model in the configuration")?,
            fallback_model: self.fallback_model.or(defaults.fallback_model),
            api_key_file: self.api_key_file.or(defaults.api_key_file),
            target_language: self
                .target_language
                .or(defaults.target_language)
                .unwrap_or_else(|| "zh-CN".into()),
            text_only: self.text_only,
            prompt: self.prompt.or(defaults.prompt),
            request_options: defaults.request_options,
            variables: defaults.variables,
        })
    }
}
