//! WebAssembly bindings for the Camel proofreading workbench.
//!
//! The browser workbench runs this crate in Web Workers. The workbench
//! functions take and return JSON strings or bytes, so they run natively in
//! tests and in the browser; `wasm` adds their JavaScript glue, and `jobs`
//! runs the `camel-project` pipeline operations against JavaScript hosts.

#![warn(missing_docs)]

mod document;
#[cfg(target_arch = "wasm32")]
mod jobs;
mod preview;
#[cfg(target_arch = "wasm32")]
mod wasm;
mod workbench;

pub use preview::Preview;
pub use workbench::{Workbench, apply_edits, repair_plan, summarize, verify_page};
