use std::{
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
};

use crate::files::{read_json as read, save};

use anyhow::{Context as _, Result};
use camel_project::{Record, hex};
use sha2::Digest as _;

mod recognize;
pub use recognize::analyze;
mod dialogue_audit;
pub use dialogue_audit::audit;
mod output_archive;
pub use output_archive::{erase, render};
mod inspect;
pub use inspect::{inspect, inspect_status};
mod scene_plan;
pub use scene_plan::prepare;
mod preflight;
pub use preflight::check_layout;
mod refresh;
pub use refresh::refresh;
mod repair;
pub use repair::{remove_region, repair_region};
mod review;
pub use review::{apply_review, export_review};

mod terminology;
pub use terminology::check_terms;
mod translation_run;
pub use translation_run::{TranslateOptions, translate};

/// Runs a pipeline operation to completion on this thread.
fn run<T>(operation: impl Future<Output = Result<T, camel_project::Error>>) -> Result<T> {
    Ok(futures::executor::block_on(operation)?)
}

fn file_digest(path: &Path) -> Result<String> {
    let mut reader =
        BufReader::new(File::open(path).with_context(|| format!("open {}", path.display()))?);
    let mut hash = sha2::Sha256::new();
    let mut buffer = vec![0; 65536];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(hex(&hash.finalize()))
}

/// Loads the project page index and validates every path before a workflow uses it.
fn read_index(project: &Path) -> Result<Vec<String>> {
    let index: Vec<String> = read(&project.join("index.json"))?;
    for name in &index {
        crate::files::project_path(project, name)?;
    }
    Ok(index)
}

pub(crate) fn default_font() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let data =
        std::env::var_os("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from);
    [
        data.join("camel/fonts/LXGWWenKai-Medium.ttf"),
        home.join("Library/Fonts/LXGWWenKai-Medium.ttf"),
        home.join("Library/Fonts/LXGWZhenKaiSlabGB-Regular.ttf"),
        home.join("Library/Fonts/NotoSerifCJKsc-Bold.otf"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Songti.ttc"),
        PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// The export font: `font`, else an installed Chinese font, read into memory.
fn load_font(font: Option<&Path>) -> Result<(PathBuf, Vec<u8>)> {
    let font = font
        .map(Path::to_owned)
        .or_else(default_font)
        .context("provide a Chinese font with --font or CAMEL_FONT")?;
    let bytes = std::fs::read(&font).with_context(|| format!("read font {}", font.display()))?;
    Ok((font, bytes))
}
