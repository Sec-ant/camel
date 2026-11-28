//! Resumable page translation with context, terminology and scenes.

mod dialogue_context;
mod observation;
mod page_images;
mod page_range;
mod parallel_scenes;
mod preserved_regions;
mod record_updates;
mod run_state;

use std::{
    cell::{OnceCell, RefCell},
    collections::BTreeMap,
};

use camel::translation::{Context, template_uses};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use crate::{
    Record, TranslationConfig,
    error::{Error, chain, fail},
    host::{Event, Host, HostError, PageSource, Projects, WriteMode},
    remote::Service,
    sha256_hex,
    store::{exists, read_json, read_optional_json, save},
};
use dialogue_context::remember_page_safe;
use page_range::translate_range;
use run_state::Run;
pub use run_state::TranslateOptions;

const SERIES_CONTEXT: &str = "series-context.json";
const GLOSSARY: &str = "glossary.json";

#[derive(Debug, Serialize, Deserialize)]
struct SeriesContext {
    source: String,
    source_digest: String,
    #[serde(flatten)]
    context: Context,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    translation_memory: BTreeMap<String, Vec<String>>,
}

async fn context_source_digest(host: &impl Host) -> Result<String, Error> {
    let index: Vec<String> = read_json(host, "index.json").await?;
    let mut hash = sha2::Sha256::new();
    for name in std::iter::once("index.json")
        .chain(index.iter().map(String::as_str))
        .chain(std::iter::once(GLOSSARY))
    {
        let Some(bytes) = host.read(name).await? else {
            if name == GLOSSARY {
                continue;
            }
            return Err(HostError::NotFound(host.locate(name)).into());
        };
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update(sha256_hex(&bytes).as_bytes());
    }
    Ok(crate::hex(&hash.finalize()))
}

/// Translates every page with missing dialogue; translated pages are resumed.
///
/// # Errors
///
/// Fails on unreadable or inconsistent project files and service errors;
/// with [`TranslateOptions::continue_on_error`] recoverable page failures are
/// marked and reported together. A server-requested wait beyond the run's
/// retry budget ends the run and leaves completed pages resumable.
///
/// # Panics
///
/// Never: requests are serialized JSON and resolved context sources are kept.
pub async fn translate<H: Host, P: Projects>(
    host: &H,
    projects: &P,
    pages: &mut impl PageSource,
    service: &Service,
    options: &TranslateOptions,
) -> Result<(), Error> {
    let index: Vec<String> = read_json(host, "index.json").await?;
    let prompt = service.prompt.as_deref();
    if prompt.is_some_and(|template| !template_uses(template, "terminology")) {
        host.report(Event::Warning {
            page: None,
            message: "custom translation prompt omits {{terminology}}; this translation will not send the glossary or collect candidate terms. Add {{terminology}} to the prompt to enable them.".into(),
        });
    }
    let config = TranslationConfig {
        base_url: service.base_url.clone(),
        model: service.model.clone(),
        language: service.target_language.clone(),
        visual: !service.text_only,
        prompt_hash: prompt.map(|data| {
            sha256_hex(&serde_json::to_vec(&(data, &service.variables)).expect("serialize prompt"))
        }),
    };
    let carried_exists = exists(host, SERIES_CONTEXT).await?;
    let requested_source = match &options.context_from {
        Some(location) => {
            let resolved = async {
                let identity = projects.identify(location)?;
                let digest = context_source_digest(&projects.open(&identity)).await?;
                Ok::<_, Error>((identity, digest))
            }
            .await;
            match resolved {
                Ok(source) => Some(source),
                Err(error) if carried_exists => {
                    host.report(Event::Warning {
                        page: None,
                        message: format!(
                            "cannot check previous project ({}); continuing with the saved translation context",
                            chain(&error)
                        ),
                    });
                    None
                }
                Err(error) => return Err(error),
            }
        }
        None => None,
    };
    let mut inherited_summary_invalidated = false;
    let mut context = if carried_exists {
        let stored: SeriesContext = read_json(host, SERIES_CONTEXT).await?;
        if let Some((identity, digest)) = &requested_source
            && (stored.source != *identity || stored.source_digest != *digest)
        {
            host.report(Event::Warning {
                page: None,
                message: "previous project differs from the frozen translation context; continuing with the saved context".into(),
            });
        }
        let prior_project = projects.open(&stored.source);
        let mut context = stored.context;
        if let Some(prior_index) =
            read_optional_json::<Vec<String>>(&prior_project, "index.json").await?
        {
            for name in prior_index {
                let prior: Record = read_json(&prior_project, &name).await?;
                if prior.summary_invalidated {
                    inherited_summary_invalidated = true;
                    context.scene_summary = None;
                    break;
                }
            }
        }
        context.translation_memory = std::sync::Arc::new(stored.translation_memory);
        context
    } else if let Some(location) = &options.context_from {
        let previous = projects.open(location);
        let previous_index: Vec<String> = read_json(&previous, "index.json").await?;
        let mut found = false;
        let mut carried = Context::default();
        let mut stale_summary = false;
        for name in &previous_index {
            let mut record: Record = read_json(&previous, name).await?;
            stale_summary |= record.summary_invalidated;
            if stale_summary {
                inherited_summary_invalidated = true;
                carried.scene_summary = None;
            }
            if record.preserve_original {
                continue;
            }
            if let Some(prior) = &record.context {
                if record
                    .service
                    .as_ref()
                    .is_none_or(|service_config| service_config.language != service.target_language)
                {
                    return fail(format!(
                        "{location} has a different or unknown target language"
                    ));
                }
                carried.glossary = prior.glossary.clone();
                carried.proposed_terms = prior.proposed_terms.clone();
                if !stale_summary {
                    carried.scene_summary = record
                        .analysis
                        .as_ref()
                        .and_then(|analysis| analysis.scene_summary.clone())
                        .or_else(|| prior.scene_summary.clone())
                        .or(carried.scene_summary);
                }
                found = true;
            }
            record
                .page
                .regions
                .retain(|region| !record.preserved_regions.contains(&region.block.id));
            found |= record.page.regions.iter().any(|region| {
                region
                    .translation
                    .as_deref()
                    .is_some_and(|text| !text.trim().is_empty())
            });
            remember_page_safe(
                &record.page,
                record.analysis.as_ref(),
                &mut carried,
                stale_summary,
            );
        }
        if !found {
            return fail(format!("{location} has no translation context"));
        }
        if let Some(confirmed) =
            read_optional_json::<BTreeMap<String, String>>(&previous, GLOSSARY).await?
        {
            carried.confirm_terms(&confirmed)?;
        }
        carried
    } else {
        Context::default()
    };
    let glossary_exists = exists(host, GLOSSARY).await?;
    let confirmed: BTreeMap<String, String> = match &options.glossary {
        Some(glossary) => glossary.clone(),
        None if glossary_exists => read_json(host, GLOSSARY).await?,
        None => BTreeMap::new(),
    };
    context.confirm_terms(&confirmed)?;
    if options.context_from.is_some() && !carried_exists {
        let (source, source_digest) = requested_source
            .clone()
            .expect("context source was resolved");
        save(
            host,
            SERIES_CONTEXT,
            &SeriesContext {
                source,
                source_digest,
                context: context.clone(),
                translation_memory: context.translation_memory.as_ref().clone(),
            },
            WriteMode::CreateNew,
        )
        .await?;
    }
    if options.glossary.is_some() || (options.context_from.is_some() && !glossary_exists) {
        save(host, GLOSSARY, &context.glossary, WriteMode::Replace).await?;
    }
    let mut last_filtered = None;
    for (position, name) in index.iter().enumerate() {
        if read_json::<Record>(host, name).await?.has_content_filter() {
            last_filtered = Some(position);
        }
    }
    if last_filtered.is_some() {
        host.report(Event::Notice {
            message:
                "content-filtered pages found; rebuilding context separately around marked pages"
                    .into(),
        });
    }
    let pages = RefCell::new(pages);
    let run = Run {
        host,
        pages: &pages,
        service,
        client: OnceCell::new(),
        index: &index,
        config: &config,
        prompt,
        confirmed: &confirmed,
        options,
        last_filtered,
        inherited_summary_invalidated,
    };
    if options.jobs > 1
        && (last_filtered.is_none() || exists(host, crate::scene_store::PLAN_FILE).await?)
    {
        parallel_scenes::parallel(&run, context).await
    } else {
        translate_range(&run, context, 0..index.len(), None)
            .await
            .and_then(|(_, failed_pages, filtered_pages)| {
                if filtered_pages > 0 {
                    return fail(format!("{filtered_pages} pages remain untranslated after content_filter; {failed_pages} other pages remain unresolved"));
                }
                if failed_pages > 0 {
                    return fail(format!("{failed_pages} pages have invalid model replies or temporary service errors; rerun translate to retry them"));
                }
                Ok(())
            })
    }
}
