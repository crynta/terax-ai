use super::*;
use serde_json::json;

#[test]
fn expands_known_handles_once_and_keeps_unknown_tokens() {
    let snippets = [json!({"handle":"readme", "content":"Update the docs"})];
    assert_eq!(
        expand_snippets("#README #readme and #other", &snippets),
        "<snippet name=\"readme\">\nUpdate the docs\n</snippet>\n\nand #other"
    );
    assert_eq!(expand_snippets("issue#readme", &snippets), "issue#readme");
}

#[test]
fn builtins_keep_command_markers_and_require_an_agent_task() {
    assert!(command("/init".into())
        .unwrap()
        .contains("<terax-command name=\"init\" />"));
    assert!(command("/claude-code".into()).is_err());
    assert!(command("#claude-code review".into())
        .unwrap()
        .contains("<request>\nreview\n</request>"));
}
