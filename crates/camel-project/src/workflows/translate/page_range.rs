//! Translation of a page range, including checkpoints and per-page failures.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use camel::{
    analysis::AnalysisMetadata,
    translation::{Context, TranslationError, VisualInput, match_text, translate_missing_page},
};

use super::{
    dialogue_context::{isolated_context, remember_page_safe},
    observation::{ObservedRemote, memory_sources, previous_sources},
    page_images::{page_jpeg, small_region_crops},
    preserved_regions::{restore_preserved, restore_preserved_geometry, take_preserved_geometry},
    record_updates::{save_unless_changed, update_record},
    run_state::{Run, SceneSync},
};
use crate::{
    Issue, Record,
    error::{Error, chain, fail},
    host::{Event, Host, PageOutcome, PageSource, PageTask},
    record::PageContext,
    remote::{Client, Remote},
    store::{load, page_image, parse, read_json},
};

async fn mark_filter_context(
    host: &impl Host,
    index: &[String],
    positions: &BTreeSet<usize>,
) -> Result<usize, Error> {
    let mut marked = 0;
    for &position in positions {
        let saved = update_record(host, &index[position], |record| {
            if record.preserve_original || record.has_content_filter() {
                return false;
            }
            record.issues.push(Issue::ContentFilterContext);
            true
        })
        .await?;
        marked += usize::from(saved);
    }
    Ok(marked)
}

/// Earlier pages of this scene whose dialogue appears in a request.
async fn context_pages(
    host: &impl Host,
    index: &[String],
    range: Range<usize>,
    previous: &BTreeSet<&str>,
    requested: &BTreeSet<String>,
) -> Result<Vec<usize>, Error> {
    let mut positions = Vec::new();
    for (position, name) in index.iter().enumerate().take(range.end).skip(range.start) {
        let prior: Record = read_json(host, name).await?;
        if prior.page.regions.iter().any(|region| {
            previous.contains(region.block.text.as_str())
                || requested.contains(&match_text(&region.block.text))
        }) || prior.analysis.as_ref().is_some_and(|analysis| {
            analysis.regions.iter().any(|region| {
                region.corrected_source.as_deref().is_some_and(|source| {
                    previous.contains(source) || requested.contains(&match_text(source))
                })
            })
        }) {
            positions.push(position);
        }
    }
    Ok(positions)
}

/// Translates `range` in order. Concurrent scenes pass their shared stop
/// flag and record write lock; a serial run passes `None`.
pub(super) async fn translate_range<H: Host, S: PageSource>(
    run: &Run<'_, H, S>,
    mut context: Context,
    range: Range<usize>,
    scene: Option<SceneSync<'_>>,
) -> Result<(Context, usize, usize), Error> {
    let Run {
        host,
        pages,
        service,
        ref client,
        index,
        config,
        prompt,
        confirmed,
        options,
        last_filtered,
        inherited_summary_invalidated,
    } = *run;
    let parallel = scene.is_some();
    let stop = scene.map(|scene| scene.stopped);
    let halted = || stop.is_some_and(Cell::get) || host.cancelled();
    let mut failed_pages = 0;
    let mut filtered_pages = 0;
    // Parallel tasks already start with scene-local context. A filter in an
    // unrelated scene must not discard this scene's completed dialogue.
    let mut isolate = !parallel && last_filtered.is_some();
    if isolate {
        context = isolated_context(&context);
    }
    let mut consecutive_service_failures = 0;
    let mut candidate_origins: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let scene_start = range.start;
    let scene_end = range.end;
    let mut clean_start = scene_start;
    let mut stale_summary = inherited_summary_invalidated || parallel;
    // Pages of this project whose edits made the carried summary stale; their
    // flags are cleared once a later page receives a fresh summary.
    let mut stale_pages = Vec::new();
    if stale_summary {
        context.scene_summary = None;
    }
    for i in range {
        if halted() {
            if host.cancelled() && failed_pages == 0 && filtered_pages == 0 {
                return Err(Error::Cancelled);
            }
            break;
        }
        let name = &index[i];
        let (revision, bytes) = load(host, name).await?;
        let mut record: Record = parse(host, name, &bytes)?;
        if record.summary_invalidated {
            stale_summary = true;
            stale_pages.push(i);
        }
        if stale_summary {
            context.scene_summary = None;
        }
        let mut fresh_summary = false;
        if record.has_content_filter() {
            if record.has_missing_translation() {
                filtered_pages += 1;
            }
            isolate = true;
            clean_start = i + 1;
            context = isolated_context(&context);
            candidate_origins.clear();
            host.report(Event::PageFinished {
                page: name.clone(),
                outcome: if record.has_missing_translation() {
                    PageOutcome::Failed
                } else {
                    PageOutcome::Skipped
                },
            });
            continue;
        }
        if record.preserve_original {
            host.report(Event::PageFinished {
                page: name.clone(),
                outcome: PageOutcome::Skipped,
            });
            continue;
        }
        let source: Vec<_> = record
            .page
            .regions
            .iter()
            .map(|r| (r.block.id, r.block.text.clone()))
            .collect();
        if let Some(prior) = &record.context {
            if record.translated_source.as_ref() != Some(&source) {
                return Err(Error::CheckpointSourceMismatch { page: name.clone() });
            }
            if record
                .service
                .as_ref()
                .is_none_or(|old| !config.compatible_checkpoint(old))
            {
                return Err(Error::IncompatibleCheckpoint {
                    page: host.locate(name),
                });
            }
            if isolate {
                // Previously generated context may include a filtered page.
            } else if !parallel {
                context.glossary = prior.glossary.clone();
                context.proposed_terms = prior.proposed_terms.clone();
                context.confirm_terms(confirmed)?;
                if !stale_summary {
                    context.scene_summary = record
                        .analysis
                        .as_ref()
                        .and_then(|analysis| analysis.scene_summary.clone())
                        .or_else(|| prior.scene_summary.clone())
                        .or(context.scene_summary);
                }
            }
        }
        let mut preserved = Vec::new();
        if !record.preserved_regions.is_empty() {
            for (position, region) in std::mem::take(&mut record.page.regions)
                .into_iter()
                .enumerate()
            {
                if record.preserved_regions.contains(&region.block.id) {
                    preserved.push((position, region));
                } else {
                    record.page.regions.push(region);
                }
            }
        }
        let mut preserved_geometry =
            take_preserved_geometry(&mut record.analysis, &record.preserved_regions);
        let missing: Vec<_> = record
            .page
            .regions
            .iter()
            .filter(|region| {
                region
                    .translation
                    .as_deref()
                    .is_none_or(|text| text.trim().is_empty())
            })
            .map(|region| region.block.id)
            .collect();
        if isolate
            && !missing.is_empty()
            && record.page.regions.iter().any(|region| {
                region
                    .translation
                    .as_deref()
                    .is_some_and(|text| !text.trim().is_empty())
            })
        {
            return fail(format!(
                "{name} has a partially translated page with unverified prior context; review it before continuing"
            ));
        }
        if missing.is_empty() {
            if isolate && !parallel {
                host.report(Event::PageFinished {
                    page: name.clone(),
                    outcome: PageOutcome::Skipped,
                });
                continue;
            }
            remember_page_safe(
                &record.page,
                record.analysis.as_ref(),
                &mut context,
                stale_summary,
            );
            if record.context.is_some() || !record.page.regions.is_empty() {
                host.report(Event::PageFinished {
                    page: name.clone(),
                    outcome: PageOutcome::Skipped,
                });
                continue;
            }
        } else {
            let mut next: Option<Record> =
                match index.get(i + 1).filter(|_| !parallel || i + 1 < scene_end) {
                    Some(name) => Some(read_json(host, name).await?),
                    None => None,
                };
            if let Some(record) = &mut next {
                record
                    .page
                    .regions
                    .retain(|region| !record.preserved_regions.contains(&region.block.id));
            }
            host.report(Event::PageStarted {
                task: PageTask::Translate,
                page: name.clone(),
                index: i + 1,
                total: index.len(),
            });
            let client = if let Some(client) = client.get() {
                client
            } else {
                let new_client = Client::new(service, options.cache, prompt)?;
                client.get_or_init(|| new_client)
            };
            let remote = Remote::new(host, client, stop);
            remote.set_task(name);
            let upcoming = next
                .as_ref()
                .filter(|r| !r.preserve_original && !r.has_content_filter())
                .map(|r| &r.page);
            let visual = if config.visual {
                let image = page_image(&mut **pages.borrow_mut(), &record.source)
                    .map_err(|error| error.context(format!("read page image {}", record.source)))?;
                if image.dimensions() != (record.page.width, record.page.height) {
                    return Err(Error::DimensionsChanged { page: name.clone() });
                }
                if record.analysis.is_none() && !preserved.is_empty() {
                    let mut complete_page = record.page.clone();
                    restore_preserved(&mut complete_page, preserved.clone());
                    record.analysis = Some(AnalysisMetadata::new(
                        &image,
                        complete_page
                            .regions
                            .iter()
                            .map(|r| r.block.clone())
                            .collect(),
                        &complete_page,
                    ));
                    preserved_geometry =
                        take_preserved_geometry(&mut record.analysis, &record.preserved_regions);
                }
                record.analysis.get_or_insert_with(|| {
                    AnalysisMetadata::new(
                        &image,
                        record
                            .page
                            .regions
                            .iter()
                            .map(|r| r.block.clone())
                            .collect(),
                        &record.page,
                    )
                });
                let crops = small_region_crops(&image, &record.page, &missing)?;
                let jpeg = page_jpeg(image)?;
                Some((jpeg, crops))
            } else {
                None
            };
            if halted() {
                break;
            }
            if parallel {
                // Summaries lack page-level provenance; candidate terms are
                // tracked separately within this scene.
                context.scene_summary = None;
            }
            let saved_summary = if isolate || stale_summary {
                record.analysis.as_mut().map(|analysis| {
                    (
                        analysis.scene_summary.take(),
                        analysis.scene_summary_source.take(),
                    )
                })
            } else {
                None
            };
            let mut invalid_attempts = 0;
            let observed = ObservedRemote {
                remote: &remote,
                observe: parallel,
                exchange: RefCell::new(None),
            };
            let result = loop {
                let result = translate_missing_page(
                    &observed,
                    &mut record.page,
                    upcoming,
                    &mut context,
                    &service.target_language,
                    record.analysis.as_mut(),
                    visual
                        .as_ref()
                        .map(|(jpeg, crops)| VisualInput { jpeg, crops }),
                )
                .await;
                if matches!(
                    result,
                    Err(TranslationError::Invalid(_) | TranslationError::Json(_))
                ) {
                    remote.discard_invalid_cache().await?;
                }
                if options.continue_on_error
                    && invalid_attempts == 0
                    && !halted()
                    && matches!(
                        result,
                        Err(TranslationError::Invalid(_) | TranslationError::Json(_))
                    )
                {
                    invalid_attempts += 1;
                    if let Err(error) = &result {
                        host.report(Event::Warning {
                            page: Some(name.clone()),
                            message: format!("invalid model reply ({error}); retrying this page"),
                        });
                    }
                    continue;
                }
                break result;
            };
            let exchange = observed.exchange.into_inner();
            // A summary written while the carried one was withheld as stale
            // derives only from current dialogue, so it ends the staleness.
            fresh_summary = stale_summary
                && !isolate
                && !parallel
                && result.is_ok()
                && record
                    .analysis
                    .as_ref()
                    .is_some_and(|analysis| analysis.scene_summary.is_some());
            if !fresh_summary
                && let Some((summary, source)) = saved_summary
                && let Some(analysis) = &mut record.analysis
            {
                analysis.scene_summary = summary;
                analysis.scene_summary_source = source;
            }
            let _write_guard = match scene {
                Some(scene) => Some(scene.write_lock.lock().await),
                None => None,
            };
            // A validated page is still saved and cached when the run stops.
            let result = match result {
                Err(error) if halted() && !matches!(error, TranslationError::ContentFilter(_)) => {
                    return Err(error.into());
                }
                result => result,
            };
            match result {
                Ok(conflicts) => {
                    consecutive_service_failures = 0;
                    for conflict in conflicts {
                        let issue = Issue::ConfirmedTermConflict {
                            source: conflict.source,
                            confirmed: conflict.confirmed_target,
                            proposed: conflict.proposed_target,
                        };
                        host.report(Event::Warning {
                            page: Some(name.clone()),
                            message: issue.to_string(),
                        });
                        if !record.issues.contains(&issue) {
                            record.issues.push(issue);
                        }
                    }
                    if parallel
                        && let Some((request, Some(response))) = &exchange
                        && let Some(returned_terms) = response["terms"].as_array()
                        && !returned_terms.is_empty()
                    {
                        let mut origins = BTreeSet::from([i]);
                        if request["upcoming"]
                            .as_array()
                            .is_some_and(|values| !values.is_empty())
                        {
                            origins.insert(i + 1);
                        }
                        if let Some(terms) = request["proposed_terms"].as_object() {
                            for source in terms.keys() {
                                if let Some(prior) =
                                    candidate_origins.get(&source.trim().to_ascii_lowercase())
                                {
                                    origins.extend(prior);
                                }
                            }
                        }
                        let previous = previous_sources(request);
                        let requested: BTreeSet<_> = memory_sources(&record, request).collect();
                        origins.extend(
                            context_pages(host, index, scene_start..i, &previous, &requested)
                                .await?,
                        );
                        for term in returned_terms {
                            if let Some(source) = term["source"].as_str() {
                                candidate_origins
                                    .insert(source.trim().to_ascii_lowercase(), origins.clone());
                            }
                        }
                    }
                    if let Err(error) = remote.commit_cache().await {
                        host.report(Event::Warning {
                            page: None,
                            message: format!("could not save translation cache: {}", chain(&error)),
                        });
                    }
                    record
                        .issues
                        .retain(|issue| !issue.is_translation_failure());
                }
                Err(error @ TranslationError::ContentFilter(_)) => {
                    let mut affected = BTreeSet::new();
                    if isolate && !parallel {
                        affected.extend(clean_start..i);
                    } else if !parallel {
                        affected.extend(0..i);
                    }
                    let sent_upcoming = !parallel
                        || exchange.as_ref().is_some_and(|(request, _)| {
                            request["upcoming"]
                                .as_array()
                                .is_some_and(|items| !items.is_empty())
                        });
                    if upcoming.is_some() && sent_upcoming && i + 1 < index.len() {
                        affected.insert(i + 1);
                    }
                    if parallel && let Some((request, _)) = &exchange {
                        if let Some(terms) = request["proposed_terms"].as_object() {
                            for source in terms.keys() {
                                if let Some(origins) =
                                    candidate_origins.get(&source.trim().to_ascii_lowercase())
                                {
                                    affected.extend(
                                        origins.iter().copied().filter(|position| *position < i),
                                    );
                                }
                            }
                        }
                        let previous = previous_sources(request);
                        let requested_memory: BTreeSet<_> = memory_sources(&record, request)
                            .filter(|source| context.translation_memory.contains_key(source))
                            .collect();
                        affected.extend(
                            context_pages(
                                host,
                                index,
                                scene_start..i,
                                &previous,
                                &requested_memory,
                            )
                            .await?,
                        );
                    }
                    affected.remove(&i);
                    let issue = Issue::ContentFilter {
                        error: error.to_string(),
                    };
                    host.report(Event::Warning {
                        page: Some(name.clone()),
                        message: issue.to_string(),
                    });
                    record
                        .issues
                        .retain(|issue| !issue.is_translation_failure());
                    record.issues.push(issue);
                    restore_preserved(&mut record.page, preserved);
                    restore_preserved_geometry(&mut record.analysis, preserved_geometry);
                    save_unless_changed(host, name, &record, &revision, FILL_LATER).await?;
                    host.report(Event::PageFinished {
                        page: name.clone(),
                        outcome: PageOutcome::Failed,
                    });
                    let affected_count = mark_filter_context(host, index, &affected).await?;
                    host.report(Event::Warning {
                        page: Some(name.clone()),
                        message: format!("content_filter affected {affected_count} context pages"),
                    });
                    filtered_pages += 1;
                    if parallel {
                        break;
                    }
                    isolate = true;
                    clean_start = i + 1;
                    context = isolated_context(&context);
                    consecutive_service_failures = 0;
                    continue;
                }
                Err(
                    error @ (TranslationError::Invalid(_)
                    | TranslationError::Json(_)
                    | TranslationError::TransientService(_)),
                ) if options.continue_on_error => {
                    if matches!(error, TranslationError::TransientService(_)) {
                        consecutive_service_failures += 1;
                    } else {
                        consecutive_service_failures = 0;
                    }
                    let issue = Issue::TranslationFailed {
                        error: error.to_string(),
                    };
                    host.report(Event::Warning {
                        page: Some(name.clone()),
                        message: issue.to_string(),
                    });
                    record
                        .issues
                        .retain(|issue| !issue.is_translation_failure());
                    record.issues.push(issue);
                    remember_page_safe(
                        &record.page,
                        if isolate {
                            None
                        } else {
                            record.analysis.as_ref()
                        },
                        &mut context,
                        stale_summary,
                    );
                    restore_preserved(&mut record.page, preserved);
                    restore_preserved_geometry(&mut record.analysis, preserved_geometry);
                    save_unless_changed(host, name, &record, &revision, FILL_LATER).await?;
                    host.report(Event::PageFinished {
                        page: name.clone(),
                        outcome: PageOutcome::Failed,
                    });
                    failed_pages += 1;
                    if consecutive_service_failures >= 3 {
                        return fail(
                            "translation service failed on three consecutive pages; rerun translate to resume",
                        );
                    }
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
            let model = remote.model_used();
            for id in missing {
                record.translation_models.insert(id, model.clone());
            }
        }
        record.context = Some(PageContext::from(&context));
        record.translated_source = Some(source);
        record.service = Some(config.clone());
        restore_preserved(&mut record.page, preserved);
        restore_preserved_geometry(&mut record.analysis, preserved_geometry);
        if fresh_summary {
            record.summary_invalidated = false;
        }
        let saved = save_unless_changed(host, name, &record, &revision, FILL_LATER).await?;
        if saved {
            host.report(Event::PageFinished {
                page: name.clone(),
                outcome: PageOutcome::Done,
            });
        } else {
            failed_pages += 1;
            host.report(Event::PageFinished {
                page: name.clone(),
                outcome: PageOutcome::Failed,
            });
        }
        if saved && fresh_summary {
            stale_summary = false;
            for position in std::mem::take(&mut stale_pages) {
                if position != i {
                    update_record(host, &index[position], |record| {
                        std::mem::take(&mut record.summary_invalidated)
                    })
                    .await?;
                }
            }
        }
    }
    Ok((context, failed_pages, filtered_pages))
}

const FILL_LATER: &str = "rerun translate to fill it";
