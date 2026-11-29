use super::*;

#[test]
fn context_and_files_match_the_composer_order() {
    let file = Attachment::Text {
        name: "main.rs".into(),
        media_type: "text/plain".into(),
        text: "fn main() {}".into(),
    };
    let selection = Attachment::Selection {
        source: SelectionSource::Editor,
        text: "source".into(),
    };
    let user = user_message("u".into(), " why? ", vec![file, selection]).unwrap();
    assert_eq!(
        user["parts"][0]["text"],
        "<selection source=\"editor\">\nsource\n</selection>\n\n<file name=\"main.rs\" mediaType=\"text/plain\">\nfn main() {}\n</file>\n\nwhy?"
    );
    let mut outgoing = vec![user.clone()];
    Environment {
        cwd: Some("/repo".into()),
        terminal_private: true,
        ..Default::default()
    }
    .inject(&mut outgoing);
    assert!(
        outgoing[0]["parts"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with(
                "<env>\nactive_terminal_cwd: /repo\nactive_terminal_mode: private\n</env>\n\n"
            )
    );
    assert_ne!(outgoing[0], user);
}

#[test]
fn image_only_requests_prepend_environment_and_require_inline_data() {
    let image = |url: &str| Attachment::Image {
        name: "img.png".into(),
        media_type: "image/png".into(),
        url: url.into(),
    };
    assert!(user_message("u".into(), "", vec![image("file:///private/image")]).is_err());
    let mut messages =
        vec![user_message("u".into(), "", vec![image("data:image/png;base64,AQID")]).unwrap()];
    Environment {
        workspace_root: Some("/repo".into()),
        ..Default::default()
    }
    .inject(&mut messages);
    assert_eq!(messages[0]["parts"][0]["type"], "text");
    assert_eq!(messages[0]["parts"][1]["type"], "file");
}

#[test]
fn stable_system_order_and_model_specific_base_match() {
    let full = system(
        "gpt-5.4-mini",
        Some(" memory "),
        Some(("A", " persona ")),
        " style ",
    );
    assert!(full.starts_with("You are Terax, an AI agent embedded"));
    assert!(full.ends_with("## PROJECT — TERAX.md\nmemory\n\n## ACTIVE AGENT — A\npersona\n\n## USER CUSTOM INSTRUCTIONS — follow unless they conflict with safety rules above\nstyle"));
    assert!(
        system("gpt-5.4-nano", None, None, "")
            .starts_with("You are Terax, an AI agent in a developer terminal.")
    );
}

fn read(id: &str, path: &str) -> Value {
    json!({"role":"assistant","parts":[{"type":"tool-read_file","toolCallId":id,"input":{"path":path},"state":"output-available","output":{"content":"x".repeat(4000)}}]})
}

#[test]
fn compaction_elides_only_stale_results_and_preserves_tool_arguments() {
    let mut messages = vec![
        read("1", "a"),
        read("2", "a"),
        read("3", "b"),
        json!({"role":"assistant","parts":[{"type":"tool-edit","input":{"path":"b"},"state":"output-available","output":{"ok":true}}]}),
    ];
    assert_eq!(prepare_history(&mut messages, true, 100_000), 0);
    assert_eq!(prepare_history(&mut messages, true, 1_000), 1);
    assert_eq!(messages[0]["parts"][0]["output"]["__elided"], true);
    assert_ne!(messages[1]["parts"][0]["output"]["__elided"], true);
    assert_eq!(messages[2]["parts"][0]["output"]["__elided"], true);
    assert_eq!(messages[2]["parts"][0]["input"]["path"], "b");
    assert_eq!(prepare_history(&mut messages, true, 1_000), 0);
}

#[test]
fn old_outputs_elided_only_outside_tail_and_reasoning_respects_target() {
    let mut messages: Vec<_> = (0..30)
        .map(|i| read(&i.to_string(), &i.to_string()))
        .collect();
    assert!(prepare_history(&mut messages, true, 1_000) > 0);
    assert!(
        messages[..18]
            .iter()
            .all(|m| m["parts"][0]["output"]["__elided"] == true)
    );
    assert!(
        messages[18..]
            .iter()
            .all(|m| m["parts"][0]["output"]["__elided"] != true)
    );
    let signed = json!({"role":"assistant","parts":[{"type":"reasoning","text":"thinking","providerMetadata":{"anthropic":{"signature":"sig"}}}]});
    let mut history = vec![signed.clone(), signed.clone()];
    prepare_history(&mut history, true, 1000);
    assert_eq!(history.len(), 2);
    prepare_history(&mut history, false, 1000);
    assert_eq!(history, vec![signed]);
}

#[test]
fn migration_replays_completed_steps_in_order() {
    let mut messages = vec![json!({"role":"assistant","id":"a","parts":[
        {"type":"step-start"},{"type":"tool-read_file","toolCallId":"id","state":"output-available","input":{"path":"/a"},"output":"one"},
        {"type":"step-start"},{"type":"text","text":"read one"}
    ]})];
    prepare_history(&mut messages, true, 1000);
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["parts"][0]["type"], "tool-read_file");
    assert_eq!(messages[1]["parts"][0]["text"], "read one");
}

#[test]
fn compaction_preserves_the_read_after_a_mutation_in_the_same_step() {
    let mut message = read("before", "a");
    message["parts"].as_array_mut().unwrap().extend([
        json!({"type":"tool-edit","input":{"path":"a"},"state":"output-available","output":{"ok":true}}),
        read("after", "a")["parts"][0].clone(),
        json!({"type":"tool-read_file","input":{"path":"a"},"state":"output-available","output":{"unchanged":true}}),
    ]);
    let mut history = vec![message];
    prepare_history(&mut history, true, 1_000);
    assert_eq!(history[0]["parts"][0]["output"]["__elided"], true);
    assert!(history[0]["parts"][2]["output"]["content"].is_string());
}
