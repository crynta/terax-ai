use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct IconUrls {
    files: [String; 7],
    folders: [String; 4],
}

fn web_probe(input: Value) -> IconUrls {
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
    let IconUrls { files, folders } = web_probe(json!({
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
        ]
    }));

    for url in files.iter().chain(&folders) {
        assert!(
            url.starts_with("/assets/file-icons-") && url.ends_with(".svg"),
            "expected an Explorer SVG asset, got {url}"
        );
    }

    let [file, ts_a, ts_b, test_tsx, tsx, dockerfile, unknown] = files;
    assert_eq!(ts_a, ts_b, "same extensions share an icon");
    assert_ne!(ts_a, file, "known extension");
    assert_ne!(test_tsx, tsx, "compound extension");
    assert_ne!(dockerfile, file, "known exact filename");
    assert_eq!(unknown, file, "unknown file fallback");

    let [src, src_open, folder, folder_open] = folders;
    assert_ne!(src, src_open, "mapped open and closed icons");
    assert_ne!(folder, folder_open, "fallback open and closed icons");
    assert_ne!(src, folder, "mapped folder differs from fallback");
}
