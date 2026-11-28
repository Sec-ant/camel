//! Configuration and state shared by serial and concurrent translation.

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::BTreeMap,
};

use crate::{
    TranslationConfig,
    remote::{Client, Service},
};

/// What a translation run does besides the service it uses.
#[derive(Clone, Debug, Default)]
pub struct TranslateOptions {
    /// Confirmed source-to-translation terms; saved as `glossary.json`.
    pub glossary: Option<BTreeMap<String, String>>,
    /// Location of a preceding translated project supplying terminology and
    /// story context, resolved through [`crate::host::Projects`].
    pub context_from: Option<String>,
    /// Mark failed pages and continue instead of stopping.
    pub continue_on_error: bool,
    /// Reuse validated responses from the project cache.
    pub cache: bool,
    /// Concurrent story scenes; more than one prepares and uses a scene plan.
    pub jobs: usize,
}

/// Settings shared by every page range translated in one run.
pub(super) struct Run<'a, H, S> {
    pub(super) host: &'a H,
    pub(super) pages: &'a RefCell<&'a mut S>,
    pub(super) service: &'a Service,
    pub(super) client: OnceCell<Client>,
    pub(super) index: &'a [String],
    pub(super) config: &'a TranslationConfig,
    pub(super) prompt: Option<&'a str>,
    pub(super) confirmed: &'a BTreeMap<String, String>,
    pub(super) options: &'a TranslateOptions,
    pub(super) last_filtered: Option<usize>,
    pub(super) inherited_summary_invalidated: bool,
}

/// Coordination between scenes translated concurrently.
#[derive(Clone, Copy)]
pub(super) struct SceneSync<'a> {
    pub(super) stopped: &'a Cell<bool>,
    pub(super) write_lock: &'a futures::lock::Mutex<()>,
}
