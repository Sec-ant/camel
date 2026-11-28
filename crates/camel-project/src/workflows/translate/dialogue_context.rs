//! Context shared by translation resumption and page ranges.

use camel::{
    Page,
    analysis::AnalysisMetadata,
    translation::{Context, remember_page},
};

pub(super) fn isolated_context(context: &Context) -> Context {
    Context {
        glossary: context.glossary.clone(),
        ..Context::default()
    }
}

pub(super) fn remember_page_safe(
    page: &Page,
    analysis: Option<&AnalysisMetadata>,
    context: &mut Context,
    stale: bool,
) {
    if stale {
        let clean = analysis.cloned().map(|mut a| {
            a.scene_summary = None;
            a.scene_summary_source = None;
            a
        });
        remember_page(page, clean.as_ref(), context);
        context.scene_summary = None;
    } else {
        remember_page(page, analysis, context);
    }
}
