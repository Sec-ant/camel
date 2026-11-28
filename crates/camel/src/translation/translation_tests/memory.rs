use super::*;

#[test]
fn exact_source_memory_keeps_recent_distinct_candidates_without_serializing_snapshots() {
    let mut context = Context::default();
    context.remember("Priority alert!".into(), "紧急警报！".into());
    context.remember("PRIORITY   ALERT!".into(), "优先警报！".into());
    context.remember("Priority alert!".into(), "紧急警报！".into());
    context.remember("Priority alert?".into(), "这是警报吗？".into());
    let regions = [InputRegion {
        id: 7,
        source: "priority alert!",
        area: 1,
        bounds: None,
        panel_id: None,
    }];
    let hints = memory_hints(&context, &regions);
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].id, 7);
    assert_eq!(hints[0].candidates, ["紧急警报！", "优先警报！"]);
    assert!(
        serde_json::to_value(&context)
            .unwrap()
            .get("translation_memory")
            .is_none()
    );
    let restored: Context = serde_json::from_value(serde_json::to_value(context).unwrap()).unwrap();
    assert!(restored.translation_memory.is_empty());
}

#[test]
fn memory_does_not_suggest_a_translation_conflicting_with_confirmed_terms() {
    let mut context = Context::default();
    context.remember("Where is Omni-Man?".into(), "奥姆尼曼在哪儿？".into());
    context
        .confirm_terms(&BTreeMap::from([("Omni-Man".into(), "全能侠".into())]))
        .unwrap();
    let regions = [InputRegion {
        id: 1,
        source: "WHERE IS OMNI-MAN?",
        area: 1,
        bounds: None,
        panel_id: None,
    }];
    assert!(memory_hints(&context, &regions).is_empty());
    context.remember("Where is Omni-Man?".into(), "全能侠在哪儿？".into());
    assert_eq!(
        memory_hints(&context, &regions)[0].candidates,
        ["全能侠在哪儿？"]
    );
}
