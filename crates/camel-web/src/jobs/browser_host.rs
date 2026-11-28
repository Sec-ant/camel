//! Adapts JavaScript workers to the pipeline's asynchronous host interfaces.

use std::time::Duration;

use camel_project::{
    export::{ExportFile, ExportFileKind, ExportSink},
    host::{Event, Host, HostError, HttpRequest, HttpResponse, PageSource, Projects, WriteMode},
};
use js_sys::{Array, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = r#"
/** How `JsHost.write` treats an existing file. */
export type WriteMode =
  | { kind: "create_new" }
  | { kind: "replace" }
  | { kind: "replace_if_revision"; revision: string };

/** A POST request with a JSON body; `timeout_ms` limits the whole exchange. */
export interface HttpRequest {
  url: string;
  headers: [string, string][];
  body: Uint8Array;
  timeout_ms: number;
}

/** The response to an `HttpRequest`, with any status. */
export interface HttpResponse {
  status: number;
  headers: [string, string][];
  body: Uint8Array;
}

/**
 * A project as a pipeline operation sees it. Paths are project-relative and
 * '/'-separated. Failures reject with an Error whose `kind` is "not_found",
 * "conflict", "network" (transient), "cancelled" or "io".
 */
export interface JsHost {
  /** The project's name in messages. */
  readonly name: string;
  read(path: string): Promise<Uint8Array | null>;
  revision(path: string): Promise<string | null>;
  /** Writes atomically, creating parent directories. */
  write(path: string, bytes: Uint8Array, mode: WriteMode): Promise<void>;
  append(path: string, bytes: Uint8Array): Promise<void>;
  /** A missing file is not an error. */
  remove(path: string): Promise<void>;
  http(request: HttpRequest): Promise<HttpResponse>;
  /** Resolves after `ms`, or early when the run is cancelled. */
  sleep(ms: number): Promise<void>;
  /** One pipeline event as JSON. */
  report(event: string): void;
  cancelled(): boolean;
}

/** Synchronous access to the original comic pages (zero-based index). */
export interface PageReader {
  read(index: number): Uint8Array;
}

/** Where an export writes: loose files (masks under masks/), or one CBZ stream. */
export interface ExportOutput {
  writeFile(path: string, bytes: Uint8Array): Promise<void>;
  writeArchive(bytes: Uint8Array): Promise<void>;
}
"#;

#[wasm_bindgen]
extern "C" {
    /// A project implemented by the worker.
    #[wasm_bindgen(typescript_type = "JsHost")]
    #[derive(Clone, Debug)]
    pub type JsHost;

    #[wasm_bindgen(method, getter)]
    pub(super) fn name(this: &JsHost) -> String;
    #[wasm_bindgen(method, catch, js_name = read)]
    fn read_file(this: &JsHost, path: &str) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, catch, js_name = revision)]
    fn file_revision(this: &JsHost, path: &str) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, catch, js_name = write)]
    fn write_file(
        this: &JsHost,
        path: &str,
        bytes: &Uint8Array,
        mode: &Object,
    ) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, catch, js_name = append)]
    fn append_file(this: &JsHost, path: &str, bytes: &Uint8Array) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, catch, js_name = remove)]
    fn remove_file(this: &JsHost, path: &str) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, catch, js_name = http)]
    fn send(this: &JsHost, request: &Object) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, js_name = sleep)]
    fn wait(this: &JsHost, ms: f64) -> Promise;
    #[wasm_bindgen(method, js_name = report)]
    fn report_event(this: &JsHost, event: &str);
    #[wasm_bindgen(method, js_name = cancelled)]
    fn is_cancelled(this: &JsHost) -> bool;

    /// The comic's pages, read synchronously by the worker.
    #[wasm_bindgen(typescript_type = "PageReader")]
    #[derive(Debug)]
    pub type PageReader;

    #[wasm_bindgen(method, catch, js_name = read)]
    fn read_page(this: &PageReader, index: u32) -> Result<Vec<u8>, JsValue>;

    /// The destination of an export.
    #[wasm_bindgen(typescript_type = "ExportOutput")]
    #[derive(Debug)]
    pub type ExportOutput;

    #[wasm_bindgen(method, catch, js_name = writeFile)]
    fn write_output(
        this: &ExportOutput,
        path: &str,
        bytes: &Uint8Array,
    ) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, catch, js_name = writeArchive)]
    fn write_archive(this: &ExportOutput, bytes: &Uint8Array) -> Result<Promise, JsValue>;
}

/// A string property of a JavaScript value.
fn property(value: &JsValue, name: &str) -> Option<String> {
    Reflect::get(value, &JsValue::from_str(name))
        .ok()
        .and_then(|field| field.as_string())
}

/// The message of a thrown JavaScript value.
fn message(error: &JsValue) -> String {
    property(error, "message")
        .or_else(|| error.as_string())
        .unwrap_or_else(|| format!("{error:?}"))
}

/// Maps a rejection to a [`HostError`] by its `kind`; `path` names the file.
fn host_error(path: &str, error: &JsValue) -> HostError {
    match property(error, "kind").as_deref() {
        Some("not_found") => HostError::NotFound(path.to_owned()),
        Some("conflict") => HostError::Conflict(path.to_owned()),
        Some("network") => HostError::Network(message(error)),
        Some("cancelled") => HostError::Cancelled,
        _ => HostError::Io(message(error)),
    }
}

/// Awaits a promise-returning JavaScript call.
async fn settle(path: &str, call: Result<Promise, JsValue>) -> Result<JsValue, HostError> {
    let promise = call.map_err(|error| host_error(path, &error))?;
    JsFuture::from(promise)
        .await
        .map_err(|error| host_error(path, &error))
}

fn set(object: &Object, key: &str, value: &JsValue) -> Result<(), HostError> {
    Reflect::set(object, &JsValue::from_str(key), value)
        .map(drop)
        .map_err(|error| HostError::Io(message(&error)))
}

fn header_pairs(headers: &[(String, String)]) -> Array {
    headers
        .iter()
        .map(|(name, value)| Array::of2(&JsValue::from_str(name), &JsValue::from_str(value)))
        .collect()
}

/// A project behind a [`JsHost`]; `js` is `None` for a project that is not
/// available in this browser, whose reads find no files.
#[derive(Debug)]
pub(super) struct BrowserHost {
    js: Option<JsHost>,
    name: String,
}

impl BrowserHost {
    pub(super) fn new(js: JsHost) -> Self {
        let name = js.name();
        Self { js: Some(js), name }
    }

    fn available(&self, path: &str) -> Result<&JsHost, HostError> {
        self.js
            .as_ref()
            .ok_or_else(|| HostError::Io(format!("{path}: the project {} is not open", self.name)))
    }
}

fn bytes_from_js(value: JsValue) -> Vec<u8> {
    value
        .dyn_into::<Uint8Array>()
        .unwrap_or_else(|other| Uint8Array::new(&other))
        .to_vec()
}

impl Host for BrowserHost {
    async fn read(&self, path: &str) -> Result<Option<Vec<u8>>, HostError> {
        let Some(js) = &self.js else { return Ok(None) };
        let value = settle(path, js.read_file(path)).await?;
        Ok((!value.is_null() && !value.is_undefined()).then(|| bytes_from_js(value)))
    }

    async fn revision(&self, path: &str) -> Result<Option<String>, HostError> {
        let Some(js) = &self.js else { return Ok(None) };
        Ok(settle(path, js.file_revision(path)).await?.as_string())
    }

    async fn write(&self, path: &str, bytes: &[u8], mode: WriteMode) -> Result<(), HostError> {
        let js = self.available(path)?;
        let object = Object::new();
        let kind = match mode {
            WriteMode::CreateNew => "create_new",
            WriteMode::Replace => "replace",
            WriteMode::ReplaceIfRevision(revision) => {
                set(&object, "revision", &JsValue::from_str(&revision))?;
                "replace_if_revision"
            }
        };
        set(&object, "kind", &JsValue::from_str(kind))?;
        settle(path, js.write_file(path, &Uint8Array::from(bytes), &object))
            .await
            .map(drop)
    }

    async fn append(&self, path: &str, bytes: &[u8]) -> Result<(), HostError> {
        let js = self.available(path)?;
        settle(path, js.append_file(path, &Uint8Array::from(bytes)))
            .await
            .map(drop)
    }

    async fn remove(&self, path: &str) -> Result<(), HostError> {
        let js = self.available(path)?;
        settle(path, js.remove_file(path)).await.map(drop)
    }

    async fn http(&self, request: HttpRequest) -> Result<HttpResponse, HostError> {
        let js = self.available(&request.url)?;
        let object = Object::new();
        set(&object, "url", &JsValue::from_str(&request.url))?;
        set(&object, "headers", &header_pairs(&request.headers))?;
        set(&object, "body", &Uint8Array::from(request.body.as_slice()))?;
        set(
            &object,
            "timeout_ms",
            &JsValue::from_f64(request.timeout.as_millis() as f64),
        )?;
        let response = settle(&request.url, js.send(&object)).await?;
        let field = |name: &str| {
            Reflect::get(&response, &JsValue::from_str(name))
                .map_err(|error| HostError::Io(message(&error)))
        };
        let status = field("status")?
            .as_f64()
            .filter(|&code| code.is_finite() && (0.0..=f64::from(u16::MAX)).contains(&code))
            .ok_or_else(|| HostError::Io("the response has no valid status".into()))?;
        let headers = Array::from(&field("headers")?)
            .iter()
            .filter_map(|pair| {
                let pair = Array::from(&pair);
                Some((pair.get(0).as_string()?, pair.get(1).as_string()?))
            })
            .collect();
        Ok(HttpResponse {
            status: status as u16,
            headers,
            body: bytes_from_js(field("body")?),
        })
    }

    async fn sleep(&self, duration: Duration) {
        if let Some(js) = &self.js {
            // The worker's timer never rejects; a cancelled run wakes it early.
            drop(JsFuture::from(js.wait(duration.as_millis() as f64)).await);
        }
    }

    fn now_ms(&self) -> u64 {
        js_sys::Date::now() as u64
    }

    fn report(&self, event: Event) {
        if let (Some(js), Ok(json)) = (&self.js, serde_json::to_string(&event)) {
            js.report_event(&json);
        }
    }

    fn cancelled(&self) -> bool {
        self.js.as_ref().is_some_and(JsHost::is_cancelled)
    }

    fn locate(&self, path: &str) -> String {
        if path.is_empty() {
            self.name.clone()
        } else {
            path.to_owned()
        }
    }
}

/// The preceding volume chosen for `--context-from`, identified by its name.
#[derive(Debug)]
pub(super) struct ContextProjects(pub(super) Option<JsHost>);

impl Projects for ContextProjects {
    type Project = BrowserHost;

    fn identify(&self, location: &str) -> Result<String, HostError> {
        Ok(location.to_owned())
    }

    fn open(&self, location: &str) -> BrowserHost {
        match &self.0 {
            Some(js) if js.name() == location => BrowserHost::new(js.clone()),
            _ => BrowserHost {
                js: None,
                name: location.to_owned(),
            },
        }
    }
}

/// The comic through a [`PageReader`], or no comic at all.
#[derive(Debug)]
pub(super) struct ReaderPages(pub(super) Option<PageReader>);

impl PageSource for ReaderPages {
    fn page(&mut self, index: usize) -> Result<Vec<u8>, HostError> {
        let reader = self.0.as_ref().ok_or_else(|| {
            HostError::Io("the comic is not open; open the project with its comic".into())
        })?;
        let index = u32::try_from(index)
            .map_err(|error| HostError::Io(format!("page {index}: {error}")))?;
        reader
            .read_page(index)
            .map_err(|error| HostError::Io(message(&error)))
    }
}

/// The bytes of the one page an analyzer worker was handed.
#[derive(Debug)]
pub(super) struct OnePage {
    pub(super) index: usize,
    pub(super) bytes: Option<Vec<u8>>,
}

impl PageSource for OnePage {
    fn page(&mut self, index: usize) -> Result<Vec<u8>, HostError> {
        match self.bytes.take() {
            Some(bytes) if index == self.index => Ok(bytes),
            _ => Err(HostError::Io(format!(
                "page {} was not handed to this analyzer",
                index + 1
            ))),
        }
    }
}

/// An [`ExportOutput`] that keeps the render report for the project.
#[derive(Debug)]
pub(super) struct OutputSink {
    pub(super) output: ExportOutput,
    pub(super) report: Option<Vec<u8>>,
}

impl ExportSink for OutputSink {
    fn start(&mut self, _report: bool) -> impl Future<Output = Result<(), HostError>> {
        std::future::ready(Ok(()))
    }

    async fn page(&mut self, files: Vec<ExportFile>) -> Result<(), HostError> {
        for file in files {
            let path = match file.kind {
                ExportFileKind::Mask => format!("masks/{}", file.name),
                ExportFileKind::Image | ExportFileKind::Metadata => file.name,
            };
            settle(
                &path,
                self.output
                    .write_output(&path, &Uint8Array::from(file.bytes.as_slice())),
            )
            .await?;
        }
        Ok(())
    }

    async fn archive(&mut self, bytes: &[u8]) -> Result<(), HostError> {
        settle(
            "archive",
            self.output.write_archive(&Uint8Array::from(bytes)),
        )
        .await
        .map(drop)
    }

    fn finish(&mut self, report: Option<Vec<u8>>) -> impl Future<Output = Result<(), HostError>> {
        self.report = report;
        std::future::ready(Ok(()))
    }
}
