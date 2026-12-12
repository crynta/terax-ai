use super::*;

#[test]
fn active_selection_is_resolved_against_the_resulting_profiles() {
    let builtin = builtin_profiles();
    let custom = vec![json!({"id": "custom1"})];
    assert_eq!(
        selected_profile(Some("custom1"), &builtin, &custom),
        "custom1"
    );
    assert_eq!(
        selected_profile(Some("custom1"), &builtin, &[]),
        DEFAULT_PROFILE
    );
    assert_eq!(
        selected_profile(Some("missing"), &builtin, &custom),
        DEFAULT_PROFILE
    );
    assert_eq!(
        selected_profile(Some("builtin:architect"), &builtin, &[]),
        "builtin:architect"
    );
}
