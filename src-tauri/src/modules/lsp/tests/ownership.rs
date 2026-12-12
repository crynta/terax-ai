use super::*;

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
