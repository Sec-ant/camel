//! Pipeline operations for the browser: the `camel-project` steps run against
//! JavaScript hosts whose methods return promises. Compiled only for `wasm32`.
//!
//! Every operation resolves to `{"message", "output"}` JSON and reports
//! [`camel_project::host::Event`]s as JSON through `JsHost.report`; failures reject with the same
//! message the command line prints.

mod browser_host;

use std::{collections::BTreeMap, rc::Rc};

use browser_host::{
    BrowserHost, ContextProjects, ExportOutput, JsHost, OnePage, OutputSink, PageReader,
    ReaderPages,
};
use camel_project::{
    ApiKey, Service,
    analyze::{AnalysisSource, AnalysisState},
    chain,
    export::{ExportFormat, RenderOptions},
    host::{Host, WriteMode},
    source::SourceManifest,
    to_json_bytes,
    translate::TranslateOptions,
};
use js_sys::Promise;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

fn js_error(error: &(dyn std::error::Error + 'static)) -> JsError {
    JsError::new(&chain(error))
}

fn pipeline_error(error: &camel_project::Error) -> JsValue {
    let value = js_sys::Error::new(&chain(error));
    if error.is_cancelled() {
        value.set_name("CamelCancelled");
    }
    value.into()
}

fn parse<T: for<'de> Deserialize<'de>>(options: &str) -> Result<T, JsError> {
    serde_json::from_str(options)
        .map_err(|error| JsError::new(&format!("Invalid options: {error}")))
}

/// What every operation resolves to.
#[derive(Debug, Serialize)]
struct Outcome {
    /// One-line summary for the job panel.
    message: String,
    /// Project-relative path of the report written, if any.
    output: Option<String>,
}

fn outcome(message: String, output: Option<String>) -> Result<String, JsError> {
    serde_json::to_string(&Outcome { message, output }).map_err(|error| js_error(&error))
}

/// Writes a report into the project, refusing to replace an existing one.
async fn save_report(host: &BrowserHost, path: &str, bytes: &[u8]) -> Result<(), JsError> {
    host.write(path, bytes, WriteMode::CreateNew)
        .await
        .map_err(|error| js_error(&error))
}

/// `options.service`: the translation service and its API key.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceOptions {
    base_url: String,
    model: String,
    fallback_model: Option<String>,
    api_key: ApiKey,
    target_language: String,
    text_only: bool,
    prompt: Option<String>,
    variables: BTreeMap<String, String>,
    request_options: BTreeMap<String, Value>,
}

impl From<ServiceOptions> for Service {
    fn from(options: ServiceOptions) -> Self {
        let key = options.api_key.expose().trim();
        Self {
            base_url: options.base_url,
            model: options.model,
            fallback_model: options.fallback_model,
            target_language: options.target_language,
            text_only: options.text_only,
            prompt: options.prompt,
            request_options: options.request_options,
            variables: options.variables,
            api_key: if key.is_empty() {
                Err("set the API key in Settings".into())
            } else {
                Ok(ApiKey::new(key))
            },
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceOptions {
    name: String,
    size: u64,
    modified_ms: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BeginOptions {
    source: SourceOptions,
    pages: usize,
    detector_sha256: String,
    recognizer_sha256: String,
    build: String,
}

/// Starts a new analysis or checks that an unfinished one can resume.
///
/// Resolves to a JSON array telling which pages are already analyzed.
///
/// # Errors
///
/// Rejects when the unfinished analysis used another source, models or build,
/// or an existing record does not match its page.
#[wasm_bindgen(js_name = beginAnalysis)]
pub async fn begin_analysis(
    host: JsHost,
    options: String,
    pages: PageReader,
) -> Result<String, JsError> {
    let options: BeginOptions = parse(&options)?;
    let host = BrowserHost::new(host);
    let resuming = host
        .revision("analysis-state.json")
        .await
        .map_err(|error| js_error(&error))?
        .is_some();
    let extension = options
        .source
        .name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_owned())
        .unwrap_or_default();
    let state = AnalysisState::new(
        vec![AnalysisSource {
            path: options.source.name.clone(),
            extension,
            size: options.source.size,
            modified_ns: u128::from(options.source.modified_ms) * 1_000_000,
        }],
        options.detector_sha256,
        options.recognizer_sha256,
        options.build,
    );
    let completed = camel_project::analyze::begin_analysis(
        &host,
        &mut ReaderPages(Some(pages)),
        options.pages,
        &state,
        &SourceManifest {
            path: options.source.name.into(),
        },
        resuming,
    )
    .await
    .map_err(|error| js_error(&error))?;
    serde_json::to_string(&completed).map_err(|error| js_error(&error))
}

/// Completes an analysis of `pages` pages by writing `index.json`.
///
/// # Errors
///
/// Rejects when `index.json` exists or cannot be written.
#[wasm_bindgen(js_name = finishAnalysis)]
pub async fn finish_analysis(host: JsHost, pages: usize) -> Result<String, JsError> {
    let host = BrowserHost::new(host);
    camel_project::analyze::finish_analysis(&host, pages)
        .await
        .map_err(|error| js_error(&error))?;
    outcome(format!("Analyzed {pages} pages"), None)
}

/// One text-recognition engine; each analyzer worker holds one.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Analyzer {
    engine: Rc<camel_vision::Engine>,
}

#[wasm_bindgen]
impl Analyzer {
    /// Loads `detector.onnx` and `recognizer.onnx` from their bytes.
    ///
    /// # Errors
    ///
    /// Throws when either model is invalid.
    #[wasm_bindgen(constructor)]
    pub fn new(detector: Vec<u8>, recognizer: Vec<u8>) -> Result<Self, JsError> {
        let engine = camel_vision::Engine::from_bytes(detector, recognizer, 1)
            .map_err(|error| js_error(&error))?;
        Ok(Self {
            engine: Rc::new(engine),
        })
    }

    /// Recognizes one-based page `number` of `total` from its bytes and
    /// writes its record.
    #[wasm_bindgen(js_name = analyzePage, unchecked_return_type = "Promise<void>")]
    pub fn analyze_page(
        &self,
        host: JsHost,
        number: usize,
        total: usize,
        bytes: Vec<u8>,
    ) -> Promise {
        let engine = Rc::clone(&self.engine);
        future_to_promise(async move {
            let mut page = OnePage {
                index: number.saturating_sub(1),
                bytes: Some(bytes),
            };
            camel_project::analyze::analyze_page(
                &BrowserHost::new(host),
                &engine,
                &mut page,
                number,
                total,
            )
            .await
            .map(|()| JsValue::UNDEFINED)
            .map_err(|error| js_error(&error).into())
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PrepareOptions {
    service: ServiceOptions,
    jobs: usize,
}

/// Prepares source-based scene boundaries and context (`camel prepare`).
///
/// # Errors
///
/// Rejects with the command line's message.
#[wasm_bindgen]
pub async fn prepare(host: JsHost, options: String) -> Result<String, JsValue> {
    let options: PrepareOptions = parse(&options)?;
    let service: Service = options.service.into();
    service.validate().map_err(|error| pipeline_error(&error))?;
    let host = BrowserHost::new(host);
    camel_project::prepare::prepare(&host, &service, options.jobs.max(1))
        .await
        .map_err(|error| pipeline_error(&error))?;
    Ok(outcome(
        format!("Prepared {}", camel_project::prepare::PLAN_FILE),
        Some(camel_project::prepare::PLAN_FILE.to_owned()),
    )?)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TranslateRunOptions {
    service: ServiceOptions,
    jobs: usize,
    continue_on_error: bool,
    cache: bool,
    glossary: Option<String>,
}

/// Translates missing dialogue (`camel translate`). `pages` may be `null` for
/// text-only translation; `context` is the preceding volume, if any.
///
/// # Errors
///
/// Rejects with the command line's message.
#[wasm_bindgen]
pub async fn translate(
    host: JsHost,
    options: String,
    pages: Option<PageReader>,
    context: Option<JsHost>,
) -> Result<String, JsValue> {
    let options: TranslateRunOptions = parse(&options)?;
    let service: Service = options.service.into();
    service.validate().map_err(|error| pipeline_error(&error))?;
    let glossary = options
        .glossary
        .map(|text| {
            serde_json::from_str::<BTreeMap<String, String>>(&text)
                .map_err(|error| JsError::new(&format!("Invalid glossary: {error}")))
        })
        .transpose()?;
    let context_from = context.as_ref().map(JsHost::name);
    let host = BrowserHost::new(host);
    camel_project::translate::translate(
        &host,
        &ContextProjects(context),
        &mut ReaderPages(pages),
        &service,
        &TranslateOptions {
            glossary,
            context_from,
            continue_on_error: options.continue_on_error,
            cache: options.cache,
            jobs: options.jobs.max(1),
        },
    )
    .await
    .map_err(|error| pipeline_error(&error))?;
    Ok(outcome("Translation finished".into(), None)?)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AuditOptions {
    service: ServiceOptions,
    jobs: usize,
    output: String,
    skip_pages: Vec<String>,
}

/// Audits translations (`camel audit`) and saves the review at
/// `options.output`.
///
/// # Errors
///
/// Rejects with the command line's message; when groups failed, the partial
/// report is saved first.
#[wasm_bindgen]
pub async fn audit(host: JsHost, options: String) -> Result<String, JsValue> {
    let options: AuditOptions = parse(&options)?;
    let service: Service = options.service.into();
    service.validate().map_err(|error| pipeline_error(&error))?;
    let host = BrowserHost::new(host);
    let review =
        camel_project::audit::audit(&host, &service, options.jobs.max(1), &options.skip_pages)
            .await
            .map_err(|error| pipeline_error(&error))?;
    let bytes = to_json_bytes(&review).map_err(|error| js_error(&error))?;
    save_report(&host, &options.output, &bytes).await?;
    if !review.audit_failures.is_empty() {
        return Err(JsError::new(&format!(
            "{} audit groups were not completed:\n{}\nPartial report: {}. Run the audit again to retry them.",
            review.audit_failures.len(),
            camel_project::audit::failure_details(&review.audit_failures),
            options.output
        )).into());
    }
    Ok(outcome(
        format!("{} audit issues", review.audit_issues.len()),
        Some(options.output),
    )?)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportOptions {
    output: String,
}

/// Reports dialogue that may miss confirmed glossary terms (`camel
/// check-terms`) at `options.output`.
///
/// # Errors
///
/// Rejects when project files are unreadable or the report exists.
#[wasm_bindgen(js_name = checkTerms)]
pub async fn check_terms(host: JsHost, options: String) -> Result<String, JsError> {
    let options: ReportOptions = parse(&options)?;
    let host = BrowserHost::new(host);
    let report = camel_project::terms::check_terms(&host)
        .await
        .map_err(|error| js_error(&error))?;
    let bytes = to_json_bytes(&report).map_err(|error| js_error(&error))?;
    save_report(&host, &options.output, &bytes).await?;
    let count = report["issues"].as_array().map_or(0, Vec::len);
    outcome(format!("{count} term candidates"), Some(options.output))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutOptions {
    output: String,
    font_name: String,
}

/// Typesets every page with the export font (`camel check-layout`) and saves
/// the report at `options.output`.
///
/// # Errors
///
/// Rejects when the font or project is unusable, or pages could not be
/// checked (after saving the report).
#[wasm_bindgen(js_name = checkLayout)]
pub async fn check_layout(
    host: JsHost,
    options: String,
    pages: PageReader,
    font: Vec<u8>,
) -> Result<String, JsValue> {
    let options: LayoutOptions = parse(&options)?;
    let host = BrowserHost::new(host);
    let report = camel_project::check_layout::check_layout(
        &host,
        &mut ReaderPages(Some(pages)),
        &font,
        &options.font_name,
    )
    .await
    .map_err(|error| pipeline_error(&error))?;
    let bytes = to_json_bytes(&report).map_err(|error| js_error(&error))?;
    save_report(&host, &options.output, &bytes).await?;
    let failed = report.failed_pages();
    if failed > 0 {
        return Err(JsError::new(&format!(
            "{failed} pages could not be checked; see {}",
            options.output
        ))
        .into());
    }
    let issues: usize = report.pages.iter().map(|page| page.issues.len()).sum();
    Ok(outcome(
        format!("{issues} layout issues"),
        Some(options.output),
    )?)
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExportMode {
    Rendered,
    Clean,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExportShape {
    Archive,
    Directory,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportOptions {
    mode: ExportMode,
    format: ExportShape,
    masks: bool,
    allow_partial: bool,
    report: bool,
    report_path: String,
}

/// Exports rendered or cleaned pages (`camel export`) to `output`; a render
/// report is saved in the project at `options.report_path`.
///
/// # Errors
///
/// Rejects with the command line's message.
#[wasm_bindgen(js_name = exportPages)]
pub async fn export_pages(
    host: JsHost,
    options: String,
    pages: PageReader,
    font: Option<Vec<u8>>,
    output: ExportOutput,
) -> Result<String, JsValue> {
    let options: ExportOptions = parse(&options)?;
    let host = BrowserHost::new(host);
    let format = match options.format {
        ExportShape::Archive => ExportFormat::Archive,
        ExportShape::Directory => ExportFormat::Directory,
    };
    let mut pages = ReaderPages(Some(pages));
    let mut sink = OutputSink {
        output,
        report: None,
    };
    match options.mode {
        ExportMode::Rendered => {
            let font = font.ok_or_else(|| JsError::new("choose a font to render translations"))?;
            camel_project::export::render(
                &host,
                &mut pages,
                &mut sink,
                &font,
                RenderOptions {
                    format,
                    allow_partial: options.allow_partial,
                    report: options.report,
                },
            )
            .await
        }
        ExportMode::Clean => {
            camel_project::export::erase(&host, &mut pages, &mut sink, format, options.masks).await
        }
    }
    .map_err(|error| pipeline_error(&error))?;
    let output = match sink.report {
        Some(report) => {
            save_report(&host, &options.report_path, &report).await?;
            Some(options.report_path)
        }
        None => None,
    };
    Ok(outcome("Export finished".into(), output)?)
}
