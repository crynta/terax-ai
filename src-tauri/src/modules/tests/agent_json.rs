use super::*;
use serde_json::json;

fn ours(value: &Value) -> bool {
    value["id"] == "ours"
}

fn element(version: u32) -> Value {
    json!({ "id": "ours", "version": version })
}

fn upsert_ours(text: &str, version: u32) -> String {
    upsert(text, &["hooks", "Stop"], &element(version), &ours).unwrap()
}

fn assert_valid(text: &str) -> Value {
    parse(text).unwrap().value(text)
}

#[test]
fn parsing_keeps_spans_and_tolerates_jsonc() {
    let text = "// head\n{\n  /* c */ \"a\": [1, 2,], \"b\": {\"c\": \"d\\n\"},\n}\n";
    let value = assert_valid(text);
    assert_eq!(value, json!({ "a": [1, 2], "b": { "c": "d\n" } }));
    assert!(parse("\u{feff}{}").is_ok());
    for bad in [
        "{",
        "{\"a\"}",
        "{\"a\": }",
        "[1 2]",
        "{} x",
        "{\"a\": tru}",
        "/ {}",
        "{\"a\": \"x}",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
    assert!(parse(&"[".repeat(100)).is_err());
}

#[test]
fn an_empty_document_gets_a_complete_pretty_file() {
    let out = upsert_ours("{}", 1);
    assert_eq!(
        out,
        "{\n  \"hooks\": {\n    \"Stop\": [\n      {\n        \"id\": \"ours\",\n        \"version\": 1\n      }\n    ]\n  }\n}"
    );
    assert_eq!(assert_valid(&out)["hooks"]["Stop"][0]["version"], 1);
}

#[test]
fn unrelated_content_is_preserved_byte_for_byte() {
    let text = "{\n    // keep me\n    \"model\": \"opus\",\n    \"permissions\": { \"allow\": [\"Bash\"] },\n    \"hooks\": {\n        \"Notification\": [ { \"id\": \"theirs\" } ]\n    }\n}\n";
    let out = upsert_ours(text, 1);
    assert!(out.contains("    // keep me\n    \"model\": \"opus\",\n    \"permissions\": { \"allow\": [\"Bash\"] },\n"));
    assert!(out.contains("\"Notification\": [ { \"id\": \"theirs\" } ]"));
    assert!(out.ends_with("}\n"));
    let value = assert_valid(&out);
    assert_eq!(value["hooks"]["Stop"][0]["id"], "ours");
    assert_eq!(value["hooks"]["Notification"][0]["id"], "theirs");
    // The detected four-space indentation is reused for the new member.
    assert!(out.contains("\n        \"Stop\": [\n"));
}

#[test]
fn install_is_idempotent_and_updates_in_place() {
    let first = upsert_ours("{\"hooks\":{\"Stop\":[{\"id\":\"theirs\"}]}}", 1);
    assert_eq!(upsert_ours(&first, 1), first);
    let updated = upsert_ours(&first, 2);
    assert_ne!(updated, first);
    let value = assert_valid(&updated);
    assert_eq!(value["hooks"]["Stop"].as_array().unwrap().len(), 2);
    assert_eq!(value["hooks"]["Stop"][0]["id"], "theirs");
    assert_eq!(value["hooks"]["Stop"][1]["version"], 2);
    assert_eq!(upsert_ours(&updated, 2), updated);
}

#[test]
fn duplicates_collapse_into_one_in_place() {
    let text = "{\n  \"hooks\": {\n    \"Stop\": [\n      { \"id\": \"ours\", \"version\": 0 },\n      { \"id\": \"theirs\" },\n      { \"id\": \"ours\", \"version\": 0 }\n    ]\n  }\n}\n";
    let out = upsert_ours(text, 1);
    let value = assert_valid(&out);
    let stop = value["hooks"]["Stop"].as_array().unwrap();
    assert_eq!(stop.len(), 2);
    assert_eq!(stop[0]["version"], 1);
    assert_eq!(stop[1]["id"], "theirs");
}

#[test]
fn inline_and_empty_containers_stay_valid() {
    for text in [
        "{\"hooks\":{\"Stop\":[]}}",
        "{\"hooks\":{\"Stop\":[ ]}}",
        "{ \"hooks\": {} }",
        "{ \"hooks\": { \"Stop\": [ { \"id\": \"theirs\" } ] } }",
        "{\"other\":1}",
        "{\n}\n",
        "{ // only a comment\n}",
        "{\"hooks\":{\"Stop\":[ /* none */ ]}}",
    ] {
        let out = upsert_ours(text, 1);
        let value = assert_valid(&out);
        assert_eq!(
            value["hooks"]["Stop"].as_array().unwrap().last().unwrap()["id"],
            "ours",
            "{text}"
        );
    }
}

#[test]
fn crlf_files_stay_crlf() {
    let out = upsert_ours("{\r\n  \"a\": 1\r\n}\r\n", 1);
    assert!(!out.replace("\r\n", "").contains('\n'));
    assert_valid(&out);
}

#[test]
fn tab_indentation_is_followed() {
    let out = upsert_ours("{\n\t\"a\": 1\n}\n", 1);
    assert!(out.contains("\n\t\"hooks\": {\n\t\t\"Stop\": ["));
    assert_valid(&out);
}

#[test]
fn wrong_shapes_are_refused_not_replaced() {
    assert!(upsert("[]", &["hooks", "Stop"], &element(1), &ours).is_err());
    assert!(upsert("{\"hooks\":[]}", &["hooks", "Stop"], &element(1), &ours).is_err());
    assert!(upsert(
        "{\"hooks\":{\"Stop\":{}}}",
        &["hooks", "Stop"],
        &element(1),
        &ours
    )
    .is_err());
    assert!(upsert("{ nope", &["hooks", "Stop"], &element(1), &ours).is_err());
    assert!(validate("[]").is_err());
    assert!(validate("{}").is_ok());
}

#[test]
fn removal_handles_every_position() {
    let both = |first: &str, last: &str| {
        format!("{{\n  \"hooks\": {{\n    \"Stop\": [\n      {first},\n      {{ \"id\": \"mid\" }},\n      {last}\n    ]\n  }}\n}}\n")
    };
    let ours_json = "{ \"id\": \"ours\" }";
    let theirs_json = "{ \"id\": \"theirs\" }";
    for text in [both(ours_json, theirs_json), both(theirs_json, ours_json)] {
        let out = remove_matching(&text, &["hooks", "Stop"], &ours).unwrap();
        let stop = assert_valid(&out)["hooks"]["Stop"].clone();
        assert_eq!(stop.as_array().unwrap().len(), 2, "{out}");
        assert!(!out.contains("ours"));
        assert!(out.contains("\"mid\""));
    }
    let middle = "{\"hooks\":{\"Stop\":[{\"id\":\"a\"},{\"id\":\"ours\"},{\"id\":\"b\"}]}}";
    let out = remove_matching(middle, &["hooks", "Stop"], &ours).unwrap();
    assert_eq!(
        out,
        "{\"hooks\":{\"Stop\":[{\"id\":\"a\"},{\"id\":\"b\"}]}}"
    );
}

#[test]
fn removing_the_only_element_prunes_empty_parents() {
    let installed = upsert_ours("{\n  \"model\": \"x\"\n}\n", 1);
    let out = remove_matching(&installed, &["hooks", "Stop"], &ours).unwrap();
    assert_eq!(assert_valid(&out), json!({ "model": "x" }));

    let kept = "{\"hooks\":{\"Stop\":[{\"id\":\"ours\"}],\"Notification\":[{\"id\":\"theirs\"}]}}";
    let out = remove_matching(kept, &["hooks", "Stop"], &ours).unwrap();
    assert_eq!(
        assert_valid(&out),
        json!({ "hooks": { "Notification": [{ "id": "theirs" }] } })
    );
}

#[test]
fn install_then_uninstall_restores_the_original_bytes() {
    for original in [
        "{\n  \"model\": \"opus\",\n  \"hooks\": {\n    \"Notification\": [\n      { \"id\": \"theirs\" }\n    ]\n  }\n}\n",
        "{\n  // note\n  \"a\": 1\n}\n",
        "{\"a\":1}",
    ] {
        let installed = upsert_ours(original, 1);
        let restored = remove_matching(&installed, &["hooks", "Stop"], &ours).unwrap();
        assert_eq!(assert_valid(&restored), assert_valid(original), "{original}");
    }
    let original = "{\n  \"model\": \"opus\",\n  \"hooks\": {\n    \"Notification\": [\n      { \"id\": \"theirs\" }\n    ]\n  }\n}\n";
    let restored = remove_matching(&upsert_ours(original, 1), &["hooks", "Stop"], &ours).unwrap();
    assert_eq!(restored, original);
}

#[test]
fn removing_the_last_element_keeps_comments_around_it() {
    let text = "{\n  \"hooks\": {\n    \"Stop\": [\n      { \"id\": \"theirs\" }, // keep me\n      /* and me */\n      { \"id\": \"ours\" }\n    ]\n  }\n}\n";
    let out = remove_matching(text, &["hooks", "Stop"], &ours).unwrap();
    assert!(out.contains("// keep me"), "{out}");
    assert!(out.contains("/* and me */"), "{out}");
    assert!(!out.contains("ours"));
    assert_eq!(
        assert_valid(&out)["hooks"]["Stop"],
        json!([{ "id": "theirs" }])
    );

    let members =
        "{\n  \"a\": 1, // about a\n  \"hooks\": { \"Stop\": [ { \"id\": \"ours\" } ] }\n}\n";
    let out = remove_matching(members, &["hooks", "Stop"], &ours).unwrap();
    assert!(out.contains("// about a"), "{out}");
    assert_eq!(assert_valid(&out), json!({ "a": 1 }));
}

#[test]
fn empty_containers_the_user_wrote_survive_a_removal_elsewhere() {
    let text = "{\n  \"hooks\": {\n    \"PreToolUse\": [],\n    \"Stop\": [ { \"id\": \"ours\" } ]\n  }\n}\n";
    let out = remove_matching(text, &["hooks", "Stop"], &ours).unwrap();
    assert_eq!(assert_valid(&out), json!({ "hooks": { "PreToolUse": [] } }));
    // Nothing of ours under the empty array: not touched at all.
    assert_eq!(
        remove_matching(text, &["hooks", "PreToolUse"], &ours).unwrap(),
        text
    );
    assert_eq!(
        remove_matching("{\"hooks\":{}}", &["hooks", "Stop"], &ours).unwrap(),
        "{\"hooks\":{}}"
    );
}

#[test]
fn removal_without_a_match_changes_nothing() {
    let text = "{\n  \"hooks\": {\n    \"Stop\": [ { \"id\": \"theirs\" } ]\n  }\n}\n";
    assert_eq!(
        remove_matching(text, &["hooks", "Stop"], &ours).unwrap(),
        text
    );
    assert_eq!(
        remove_matching("{}", &["hooks", "Stop"], &ours).unwrap(),
        "{}"
    );
}

#[test]
fn comments_inside_elements_do_not_hide_them() {
    let text = "{\"hooks\":{\"Stop\":[{ /* ours */ \"id\": \"ours\" // x\n}]}}";
    assert_eq!(
        array_at(text, &["hooks", "Stop"]).unwrap(),
        vec![json!({ "id": "ours" })]
    );
    let out = remove_matching(text, &["hooks", "Stop"], &ours).unwrap();
    assert_eq!(assert_valid(&out), json!({}));
}

#[test]
fn array_lookup_reports_absence() {
    assert_eq!(array_at("{}", &["hooks", "Stop"]), None);
    assert_eq!(
        array_at("{\"hooks\":{\"Stop\":3}}", &["hooks", "Stop"]),
        None
    );
    assert_eq!(array_at("not json", &["hooks"]), None);
}

#[test]
fn review_of_equal_length_replacement_never_discloses_foreign_array_values() {
    let before = r#"{"hooks":{"Stop":[{"id":"ours","version":0},{"token":"PRIVATE"}]}}"#;
    let after = upsert_ours(before, 1);
    let review = additions(before, &after).unwrap().join("\n");
    assert!(review.contains("version"));
    assert!(!review.contains("PRIVATE"));
    assert!(!review.contains("token"));
}
