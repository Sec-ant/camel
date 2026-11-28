//! Loading a scene plan against its source records and fingerprint.

use crate::{
    Record,
    error::Error,
    host::Host,
    plan::{Plan, PlanKey, fingerprint, validate},
    store::read_json,
};

/// The scene plan file.
pub const PLAN_FILE: &str = "translation-plan.json";
pub(super) async fn load_source(host: &impl Host) -> Result<(Vec<String>, Vec<Record>), Error> {
    let index: Vec<String> = read_json(host, "index.json").await?;
    let mut records = Vec::with_capacity(index.len());
    for name in &index {
        records.push(read_json(host, name).await?);
    }
    Ok((index, records))
}

pub(super) fn project_fingerprint(index: &[String], records: &[Record]) -> String {
    let keys: Vec<_> = records.iter().map(PlanKey::of).collect();
    fingerprint(index, &keys)
}

/// Reads the project's plan and checks it against the current pages.
///
/// # Errors
///
/// Fails when a project file is unreadable or the plan is stale or invalid.
pub async fn load_plan(host: &impl Host) -> Result<Plan, Error> {
    let (index, records) = load_source(host).await?;
    let plan: Plan = read_json(host, PLAN_FILE).await?;
    validate(&plan, &index, &project_fingerprint(&index, &records))?;
    Ok(plan)
}
