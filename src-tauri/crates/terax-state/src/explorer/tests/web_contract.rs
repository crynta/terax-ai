use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn web_probe(input: Value) -> Value {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let probe = manifest.join("src/explorer/tests/web_probe.mjs");
    let mut child = Command::new("node")
        .arg(probe)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start Node.js with the locally installed frontend dependencies");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .expect("send Explorer inputs to the frontend probe");
    let output = child.wait_with_output().expect("wait for Explorer probe");
    assert!(
        output.status.success(),
        "Explorer probe failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("read Explorer probe results")
}

#[test]
#[ignore = "requires Node.js and installed frontend dependencies"]
fn explorer_web_presentation_contract() {
    let raw_path = "/work/it's a $file.txt";
    let output = web_probe(json!({
        "files": [
            "file-with-no-known-extension",
            "a.ts",
            "b.ts",
            "component.test.tsx",
            "component.tsx",
            "Dockerfile",
            "mystery.qzxwv"
        ],
        "folders": [
            ["src", false],
            ["src", true],
            ["qzxwv-dir", false],
            ["qzxwv-dir", true]
        ],
        "statuses": ["M", "A", "U", "R", "D"],
        "shortcuts": [
            [true, {"metaKey": true}],
            [true, {"ctrlKey": true}],
            [false, {"ctrlKey": true}],
            [false, {"metaKey": true}],
            [true, {"key": "c", "metaKey": true}],
            [true, {"metaKey": true, "shiftKey": true}],
            [true, {"key": "V", "metaKey": true}]
        ],
        "visibility": [[false, false, true], [true, true, true], [true, false, true], [true, true, false]],
        "paths": [["/work", raw_path], ["/unrelated", raw_path]]
    }));

    let files = output["files"].as_array().unwrap();
    assert_eq!(files[1]["svg"], true, "file URL has inline SVG");
    assert_eq!(
        files[1]["id"], files[2]["id"],
        "same extensions share an icon"
    );
    assert_ne!(files[1]["id"], files[0]["id"], "known extension");
    assert_ne!(files[3]["id"], files[4]["id"], "compound extension");
    assert_ne!(files[5]["id"], files[0]["id"], "known exact filename");
    assert_eq!(files[6]["id"], files[0]["id"], "unknown file fallback");

    let folders = output["folders"].as_array().unwrap();
    assert_eq!(folders[0]["svg"], true, "folder URL has inline SVG");
    assert_eq!(
        folders[1]["svg"], true,
        "expanded folder URL has inline SVG"
    );
    assert_ne!(
        folders[0]["id"], folders[1]["id"],
        "mapped open and closed icons"
    );
    assert_eq!(folders[2]["svg"], true, "unknown folder fallback");
    assert_eq!(folders[3]["svg"], true, "unknown expanded folder fallback");
    assert_ne!(
        folders[2]["id"], folders[3]["id"],
        "fallback open and closed icons"
    );
    assert_ne!(
        folders[0]["id"], folders[2]["id"],
        "mapped folder differs from fallback"
    );

    assert_eq!(
        output["colors"],
        json!([
            "text-amber-200/85",
            "text-[#73C991]/90",
            "text-[#73C991]/90",
            "text-sky-300/85",
            "text-rose-200/80"
        ])
    );
    assert_eq!(
        output["colors"][1], output["colors"][2],
        "add and untracked tint"
    );

    assert_eq!(
        output["shortcuts"],
        json!([true, false, true, false, false, false, true])
    );
    assert_eq!(
        output["visibility"],
        json!([
            {"arm": false, "resync": false, "stale": true},
            {"arm": true, "resync": true, "stale": false},
            {"arm": true, "resync": false, "stale": false},
            {"arm": true, "resync": false, "stale": false}
        ])
    );
    assert_eq!(output["paths"], json!(["it's a $file.txt", raw_path]));
}
