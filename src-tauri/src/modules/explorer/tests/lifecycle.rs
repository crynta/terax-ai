use super::*;
use terax_state::explorer::Preferences;

fn create(registry: &mut Registry, owner: &str, space_id: &str, id: &str) -> Arc<Root> {
    let path = "/repo";
    let root = Arc::new(Root::new(
        id.into(),
        owner.into(),
        path.into(),
        PathBuf::from(path),
        WorkspaceEnv::Local,
        Explorer::new(path.into(), Preferences::default()),
    ));
    registry.roots.insert(
        id.into(),
        Registration {
            root: root.clone(),
            space_id: space_id.into(),
        },
    );
    registry.touch(id);
    root
}

#[test]
fn expansion_survives_hidden_panel_and_isolated_by_page_and_space() {
    let mut registry = Registry::default();
    let left = create(&mut registry, "main", "left", "1");
    let right = create(&mut registry, "main", "right", "2");
    let detached = create(&mut registry, "detached", "left", "3");

    assert!(lock(&left.session).tree.set_expanded("/repo/src", true));
    assert!(!lock(&right.session)
        .tree
        .meta
        .expanded
        .contains("/repo/src"));
    assert!(!lock(&detached.session)
        .tree
        .meta
        .expanded
        .contains("/repo/src"));

    let find = |owner, space| {
        registry.find(
            owner,
            space,
            "/repo",
            Path::new("/repo"),
            &WorkspaceEnv::Local,
        )
    };
    assert_eq!(find("main", "left").as_deref(), Some("1"));
    assert_eq!(find("main", "right").as_deref(), Some("2"));
    assert_eq!(find("detached", "left").as_deref(), Some("3"));

    left.demand.store(1, std::sync::atomic::Ordering::Release);
    left.demand.store(0, std::sync::atomic::Ordering::Release);
    assert_eq!(find("main", "left").as_deref(), Some("1"));
    assert!(lock(&left.session).tree.meta.expanded.contains("/repo/src"));

    registry.roots.retain(|_, item| item.root.owner != "main");
    let reopened = create(&mut registry, "main", "left", "4");
    assert!(lock(&reopened.session).tree.meta.expanded.is_empty());
}

#[test]
fn inactive_expansion_cache_evicts_oldest_root_per_window() {
    let mut registry = Registry::default();
    for i in 0..10 {
        create(&mut registry, "main", &format!("space-{i}"), &i.to_string());
    }
    let other = create(&mut registry, "other", "space-1", "11");
    registry.roots["0"]
        .root
        .demand
        .store(1, std::sync::atomic::Ordering::Release);
    assert_eq!(registry.expired("main"), ["1"]);
    assert!(registry.expired("other").is_empty());
    assert_eq!(other.id, "11");
}

#[test]
fn native_listing_tap_only_tracks_live_explorer_roots() {
    let mut registry = Registry::default();
    assert_eq!(registry.active_edge(true), Some(true));
    assert_eq!(registry.active_edge(true), None);
    assert_eq!(registry.active_edge(false), None);
    assert_eq!(registry.active_edge(false), Some(false));
    assert_eq!(registry.active_roots, 0);
}

#[test]
fn reopening_a_dormant_root_applies_preferences_without_clearing_expansion() {
    let mut registry = Registry::default();
    let root = create(&mut registry, "main", "space", "1");
    lock(&root.session).tree.set_expanded("/repo/folder", true);
    let id = registry
        .find(
            "main",
            "space",
            "/repo",
            Path::new("/repo"),
            &WorkspaceEnv::Local,
        )
        .unwrap();
    let mut session = lock(&registry.roots[&id].root.session);
    let updated = Preferences {
        show_hidden: true,
        git_decorations: true,
    };
    let mut delta = Entities::default();
    assert!(session.tree.set_preferences(updated, &mut delta));
    assert_eq!(session.tree.meta.preferences, updated);
    assert!(session.tree.meta.expanded.contains("/repo/folder"));
    assert!(delta.upsert.is_empty());
}

#[test]
fn ignore_rules_invalidate_loaded_descendants_without_affecting_siblings() {
    let rules = BTreeSet::from(["/repo/sub".into()]);
    assert!(ignore_affects("/repo/sub", &rules));
    assert!(ignore_affects("/repo/sub/build/src", &rules));
    assert!(!ignore_affects("/repo", &rules));
    assert!(!ignore_affects("/repo/submarine", &rules));
}

#[test]
fn discarded_repository_discovery_can_run_again_on_reenable() {
    let mut registry = Registry::default();
    let root = create(&mut registry, "main", "space", "1");
    let mut session = lock(&root.session);
    for discovered in [None, Some("repo".to_owned())] {
        session.tried_repo = true;
        assert_eq!(
            session.finish_repo_discovery(false, discovered.clone()),
            discovered
        );
        assert!(!session.tried_repo);
        assert!(session.repo.is_none());
    }
}
