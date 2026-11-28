//! `camel inspect`: per-page progress and issue counts as JSON.

use std::{io, path::Path};

use anyhow::Result;
use serde_json::{Value, json};

use camel_project::{
    Record,
    plan::{self, Plan, PlanError, PlanKey},
    status::{PageStatus, TranslationState},
};

use super::project_inputs::read_index;
use crate::files::read_json as read;

pub fn inspect(project: &Path) -> Result<Value> {
    let index = read_index(project)?;
    let (mut complete, mut partial, mut pending, mut empty, mut preserved) = (0, 0, 0, 0, 0);
    let (mut with_issues, mut filter_affected) = (0, 0);
    let pages = index
        .iter()
        .map(|name| {
            let record: Record = read(&project.join(name))?;
            let status = PageStatus::of(&record);
            if status.issues > 0 {
                with_issues += 1;
            }
            if status.content_filter_affected {
                filter_affected += 1;
            }
            match status.translation {
                TranslationState::Preserved => preserved += 1,
                TranslationState::Empty => empty += 1,
                TranslationState::Pending => pending += 1,
                TranslationState::Partial => partial += 1,
                TranslationState::Complete => complete += 1,
            }
            Ok(json!({
                "file": name,
                "content_filter_affected": status.content_filter_affected,
                "regions": record.page.regions.len(),
                "translated": status.translated,
                "preserve_original": record.preserve_original,
                "preserved_regions": record.preserved_regions,
                "unresolved": record.analysis.as_ref().map(|_| status.unresolved),
                "issues": record.issues,
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(
        json!({"summary":{"total_pages": index.len(), "complete_pages":complete,
        "partial_pages":partial, "pending_pages":pending, "no_translatable_regions_pages":empty,
        "preserved_pages":preserved, "pages_with_issues":with_issues,
        "content_filter_affected_pages":filter_affected}, "pages":pages}),
    )
}

/// Structured status for callers that need stable page states and actionable reasons.
pub fn inspect_status(project: &Path) -> Result<Value> {
    let index = read_index(project)?;
    let records = index
        .iter()
        .map(|name| read::<Record>(&project.join(name)))
        .collect::<Result<Vec<_>>>()?;
    let keys: Vec<_> = records.iter().map(PlanKey::of).collect();
    let plan = match std::fs::read(project.join("translation-plan.json")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => json!({"state":"missing"}),
        Err(error) => return Err(error.into()),
        Ok(bytes) => match serde_json::from_slice::<Plan>(&bytes) {
            Err(error) => {
                json!({"state":"invalid", "reason":error.to_string(), "actions":["prepare_scenes"]})
            }
            Ok(plan) => match plan::validate(&plan, &index, &plan::fingerprint(&index, &keys)) {
                Ok(()) => json!({"state":"valid", "scenes":plan.scenes.len()}),
                Err(PlanError::Stale) => json!({"state":"stale", "actions":["prepare_scenes"]}),
                Err(error) => {
                    json!({"state":"invalid", "reason":error.to_string(), "actions":["prepare_scenes"]})
                }
            },
        },
    };
    let pages: Vec<_> = index
        .iter()
        .zip(&records)
        .map(|(name, record)| {
            let status = PageStatus::of(record);
            let mut actions = Vec::new();
            if status.missing > 0 && !status.content_filter_affected {
                actions.push("translate_missing");
            }
            if status.unresolved > 0 && !record.preserve_original {
                actions.push("review_unresolved");
            }
            if status.issues > 0 {
                actions.push("review_issues");
            }
            if status.translated > 0 {
                actions.push("check_layout");
            }
            json!({"file":name, "status":status, "issues":record.issues, "actions":actions})
        })
        .collect();
    Ok(json!({"schema_version":1, "project":project, "plan":plan, "pages":pages}))
}
