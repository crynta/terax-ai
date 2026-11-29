use super::*;
use terax_state::agents::managed::ManagedRegistration;
use terax_state::agents::policy::NotificationDelivery;

fn signal_for(
    owner: &mut Owner,
    hub: &StateHub,
    kind: SignalKind,
    at: u64,
) -> Option<NotificationEffect> {
    let update = owner.agents.apply(
        9,
        ModelEvent::Signal {
            id: 9,
            kind,
            agent: Some("codex"),
            at,
        },
        at,
    );
    owner.commit(hub, "main", update, at, NotificationSettings::default)
}

#[test]
fn routing_uses_facts_from_the_owning_shell_and_publishes_native_history_once() {
    let mut owner = Owner::default();
    let hub = StateHub::default();
    initialize(&hub);
    owner.agents.open(9, Some(3), None);
    signal_for(&mut owner, &hub, SignalKind::Started, 0);
    assert!(signal_for(&mut owner, &hub, SignalKind::Attention, 1).is_none());
    owner.focus = Some(AgentFocus {
        window_focused: true,
        visible_leaves: [3, 4].into(),
        focused_leaf: Some(4),
        assistant_visible: false,
    });
    assert!(signal_for(&mut owner, &hub, SignalKind::Attention, 2).is_none());
    owner.focus.as_mut().unwrap().window_focused = false;
    let notification = signal_for(&mut owner, &hub, SignalKind::Attention, 3).unwrap();
    assert_eq!(notification.delivery, NotificationDelivery::Native);
    assert!(signal_for(&mut owner, &hub, SignalKind::Attention, 4).is_none());
    hub.open_window("main");
    hub.set_subscribed("main", SUMMARY.into(), true).unwrap();
    let frame = hub
        .begin_poll("main", 0)
        .unwrap()
        .timeout()
        .unwrap()
        .frames
        .pop()
        .unwrap();
    let Change::Replace(summary) = frame.change else {
        panic!("missing summary")
    };
    assert_eq!(summary["unreadCount"], 1);
    assert_eq!(summary["badge"], 1);
    assert_eq!(summary["history"][0]["leafId"], 3);
}

#[test]
fn finished_wakes_native_supervisor_once_and_session_activation_can_claim_queued_review() {
    let hub = StateHub::default();
    let mut owner = Owner::default();
    owner.agents.open(9, Some(3), Some(5));
    let mut ready = owner.watch_reviews();
    owner.agents.register_managed(ManagedRegistration {
        leaf_id: 3,
        tab_id: 5,
        session_id: "supervisor".into(),
        task: "check".into(),
        cwd: None,
        max_rounds: None,
    });
    signal_for(&mut owner, &hub, SignalKind::Started, 1);
    signal_for(&mut owner, &hub, SignalKind::Finished, 2);
    assert!(ready.has_changed().unwrap());
    ready.borrow_and_update();
    signal_for(&mut owner, &hub, SignalKind::Finished, 3);
    assert!(!ready.has_changed().unwrap());
    assert!(owner.agents.take_reviews("other").1.is_empty());
    assert_eq!(owner.agents.take_reviews("supervisor").1.len(), 1);
    assert!(owner.agents.take_reviews("supervisor").1.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn a_cold_notification_store_loads_off_the_calling_thread() {
    use tauri::test::{mock_builder, mock_context, noop_assets};
    use tauri::utils::config::AppDirectoriesOverride;
    use tauri_plugin_store::{resolve_store_path, StoreExt};

    let temp = tempfile::tempdir().unwrap();
    let mut context = mock_context(noop_assets());
    context.config_mut().app.app_directories_override =
        Some(AppDirectoriesOverride::Root(temp.path().into()));

    let plugin = tauri_plugin_store::Builder::new()
        .default_deserialize_fn(|bytes| {
            let mut fields: std::collections::HashMap<_, _> = serde_json::from_slice(bytes)?;
            fields.insert(
                "readerThread".into(),
                serde_json::json!(format!("{:?}", std::thread::current().id())),
            );
            Ok(fields)
        })
        .build();
    let app = mock_builder().plugin(plugin).build(context).unwrap();
    let handle = app.handle();
    let file = "terax-settings.json";
    let path = resolve_store_path(handle, file).unwrap();
    assert!(path.starts_with(temp.path()));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, br#"{"agentNotifications":false}"#).unwrap();

    let caller = format!("{:?}", std::thread::current().id());
    agent_notification::load_settings(handle).await.unwrap();
    let store = handle.get_store(file).unwrap();
    assert_ne!(store.get("readerThread").unwrap().as_str().unwrap(), caller);
    assert_eq!(store.get("agentNotifications"), Some(false.into()));

    std::fs::write(path, br#"{"agentNotifications":true}"#).unwrap();
    agent_notification::load_settings(handle).await.unwrap();
    assert_eq!(
        handle.get_store(file).unwrap().get("agentNotifications"),
        Some(false.into())
    );
}
