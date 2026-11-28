//! Camel project file formats, pure page operations and the pipeline engine.
//!
//! A Camel project is a directory of JSON files: `index.json` lists the page
//! records (`00001.json`, …), `source.json` names the original comic, and an
//! optional `translation-plan.json` groups pages into scenes. This crate holds
//! the record types, every operation on them, and the pipeline steps —
//! analysis, scene planning, translation, audits, checks and export — so the
//! command-line tool and the browser workbench run exactly the same code.
//! Page edits and plan repairs write byte-identical files in both; text
//! recognition may differ slightly between native and WebAssembly builds, so
//! analysis output is not guaranteed to match. Pipeline steps reach files, the
//! network and the clock only through a [`host::Host`].

#![warn(missing_docs)]

mod codec;
pub mod edit;
mod error;
mod glossary;
pub mod host;
pub mod plan;
mod record;
mod remote;
pub mod render;
mod scene_planning;
mod scene_store;
pub mod source;
pub mod status;
mod store;
mod workflows;

pub use codec::{hex, sha256_hex, to_json_bytes};
pub use error::{Error, chain};
pub use record::{Issue, PageContext, Record, TermVariants, TranslationConfig};
pub use remote::{ApiKey, Service};

pub use workflows::{analyze, audit, check_layout, export, prepare, terms, translate};
