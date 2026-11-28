use std::collections::BTreeSet;

use camel_project::{
    Record,
    plan::{INVALIDATED_SUMMARY, Plan, PlanError, PlanKey, Scene, fingerprint, repair, validate},
};

fn key(text: &str) -> PlanKey {
    PlanKey {
        preserve_original: false,
        preserved_regions: BTreeSet::new(),
        regions: vec![(1, text.into())],
    }
}

fn single_page_plans(index: &[String], keys: &[PlanKey]) -> Plan {
    Plan {
        version: 1,
        fingerprint: fingerprint(index, keys),
        scenes: index
            .iter()
            .map(|name| Scene {
                pages: vec![name.clone()],
                summary: "old summary".into(),
            })
            .collect(),
    }
}

#[test]
fn fingerprint_matches_the_page_list_format_of_existing_plans() {
    let index = vec!["00001.json".to_owned()];
    let mut page = key("Hello");
    page.preserved_regions.insert(1);
    let expected = camel_project::sha256_hex(
        br#"[{"page":"00001.json","preserve_original":false,"preserved_regions":[1],"regions":[[1,"Hello"]]}]"#,
    );
    assert_eq!(fingerprint(&index, &[page]), expected);
}

#[test]
fn repair_invalidates_affected_batches_and_rejects_stale_plans() {
    let index: Vec<String> = (0..24).map(|i| format!("{i:05}.json")).collect();
    let old: Vec<_> = index.iter().map(|_| key("old")).collect();
    let plan = single_page_plans(&index, &old);
    let mut changed = old.clone();
    changed[9] = key("new");
    let middle = repair(single_page_plans(&index, &old), &index, &old, &changed, 9).unwrap();
    for (i, scene) in middle.scenes.iter().enumerate() {
        assert_eq!(scene.summary == INVALIDATED_SUMMARY, (8..16).contains(&i));
    }
    let mut boundary_keys = old.clone();
    boundary_keys[7] = key("new");
    let boundary = repair(
        single_page_plans(&index, &old),
        &index,
        &old,
        &boundary_keys,
        7,
    )
    .unwrap();
    for (i, scene) in boundary.scenes.iter().enumerate() {
        assert_eq!(scene.summary == INVALIDATED_SUMMARY, i < 16);
    }
    assert_ne!(boundary.fingerprint, plan.fingerprint);
    validate(&boundary, &index, &fingerprint(&index, &boundary_keys)).unwrap();
    assert!(matches!(
        repair(plan, &index, &changed, &changed, 9),
        Err(PlanError::Stale)
    ));
}

#[test]
fn plan_key_ignores_translations_and_tracks_preservation() {
    let mut record: Record = serde_json::from_str(
        r#"{"source":"@0:x","page":{"width":10,"height":10,"regions":[{
            "block":{"id":1,"bounds":{"x":0,"y":0,"width":1,"height":1},"words":[],"text":"Hello"},
            "bubble":{"bounds":{"x":0,"y":0,"width":1,"height":1},"interior":[],"erase":[],"background":[255,255,255]},
            "translation":null}]}}"#,
    )
    .unwrap();
    let original = PlanKey::of(&record);
    record.page.regions[0].translation = Some("你好".into());
    assert_eq!(PlanKey::of(&record), original);
    record.preserved_regions.insert(1);
    assert_ne!(PlanKey::of(&record), original);
}

#[test]
fn plan_requires_exact_order() {
    let index = vec!["a.json".to_owned(), "b.json".to_owned()];
    let keys = vec![key("Hello"), key("Goodbye")];
    let hash = fingerprint(&index, &keys);
    let plan = Plan {
        version: 1,
        fingerprint: hash.clone(),
        scenes: vec![Scene {
            pages: index.clone(),
            summary: "A conversation".into(),
        }],
    };
    validate(&plan, &index, &hash).unwrap();
    validate(&plan, &[index[1].clone(), index[0].clone()], &hash).unwrap_err();
    validate(&plan, &index[..1], &hash).unwrap_err();
    let changed = fingerprint(&index, &[key("Changed"), key("Goodbye")]);
    assert!(matches!(
        validate(&plan, &index, &changed),
        Err(PlanError::Stale)
    ));
}
