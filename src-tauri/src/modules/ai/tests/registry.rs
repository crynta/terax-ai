use super::RuntimeState;

#[test]
fn native_turns_and_legacy_transactions_exclude_one_another_per_session() {
    let registry = RuntimeState::default();
    let save = registry.reserve_legacy("s1", false).unwrap();
    assert!(registry.reserve("main", "s1").is_err());
    let independent = registry.reserve("main", "s2").unwrap();
    assert!(registry.reserve_legacy("s2", false).is_err());
    assert!(registry.reserve_legacy("s2", true).is_err());
    let second_save = registry.reserve_legacy("s1", false).unwrap();
    drop(save);
    assert!(registry.reserve("main", "s1").is_err());
    drop(second_save);
    assert!(registry.reserve("main", "s1").is_ok());
    drop(independent);
}

#[test]
fn a_delete_invalidates_only_overlapping_legacy_writes() {
    let registry = RuntimeState::default();
    let queued_save = registry.reserve_legacy("s1", false).unwrap();
    let delete = registry.reserve_legacy("s1", true).unwrap();
    assert!(registry.reserve_legacy("s1", false).is_err());
    assert!(queued_save.check_write().is_ok());
    delete.mark_deleted();
    drop(delete);
    assert!(queued_save.check_write().is_err());
    assert!(registry.reserve("main", "s1").is_err());
    drop(queued_save);
    assert!(registry.0.lock().unwrap().legacy.is_empty());
}

#[test]
fn closing_a_window_keeps_its_write_lease_and_prevents_recreating_tools() {
    let registry = RuntimeState::default();
    let active = registry.reserve("main", "s1").unwrap();
    assert!(registry.tools("main", "s1").is_ok());
    registry.close_window("main");
    assert!(*active.control.cancellation().borrow());
    assert!(registry.existing_tools("main", "s1").is_none());
    assert!(registry.tools("main", "s1").is_err());
    assert!(registry.reserve_legacy("s1", true).is_err());
    drop(active);
    assert!(registry.reserve_legacy("s1", true).is_ok());
}
