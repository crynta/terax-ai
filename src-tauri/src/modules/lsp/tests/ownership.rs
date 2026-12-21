use super::*;

#[test]
fn the_first_editor_probe_can_miss_while_settings_is_checking() {
    let state = LspState::default();
    let installed = || Some("bin/fixture".to_owned());
    assert!(state.probe("other", false, || None).is_none());
    let detected = state.detect("fixture", || {
        assert!(state.probe("fixture", false, || None).is_none());
        installed()
    });

    assert_eq!(detected, installed());
    assert_eq!(state.probe("fixture", false, installed), detected);
    assert!(state
        .probe("other", false, || panic!("unrelated probe"))
        .is_none());
}

#[test]
fn managed_slots_reserve_unique_roots_and_close_by_window() {
    let state = LspState::default();
    let reserve = |id, window: &str, root: u32| {
        state.reserve(
            id,
            window.to_owned(),
            Some(Identity {
                preset: "typescript".to_owned(),
                root: format!("/project-{root}").into(),
            }),
        )
    };

    for id in 1..=4 {
        assert!(reserve(id, "main", id).is_ok());
    }
    assert!(reserve(5, "main", 1).is_err());
    assert!(reserve(5, "main", 5).is_err());
    assert!(reserve(6, "secondary", 1).is_ok());
    assert!(state.reserve(8, "main".to_owned(), None).is_ok());
    assert!(state.session("secondary", 8).is_err());
    assert!(state.session("main", 6).is_err());
    state.close_window("main");
    assert!(state.session("secondary", 8).unwrap().is_none());
    assert!(reserve(5, "main", 5).is_ok());
    assert!(reserve(7, "secondary", 1).is_err());
}
