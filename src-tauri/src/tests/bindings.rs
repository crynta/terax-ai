use std::{fs, path::Path};

use specta_typescript::Typescript;

#[test]
fn typescript_bindings_match() {
    let committed = Path::new(env!("CARGO_MANIFEST_DIR")).join("../web/src/core/bindings.ts");
    let check_dir = tempfile::tempdir().expect("create binding export directory");
    let generated = check_dir.path().join("bindings.ts");
    super::command_bindings()
        // The existing IPC serializes Rust integers as JSON numbers.
        .dangerously_cast_bigints_to_number()
        .export(
            Typescript::default().header("// @generated. Do not edit."),
            &generated,
        )
        .expect("export TypeScript command bindings");

    let exported = fs::read_to_string(&generated).expect("read exported TypeScript bindings");
    let mut generated = String::with_capacity(exported.len());
    for line in exported.lines() {
        generated.push_str(line.trim_end());
        generated.push('\n');
    }
    // The exporter uses the wire key as a parameter name, but `class` is reserved in TypeScript.
    // Keep the existing IPC payload key and give the generated parameter a legal name.
    let generated = generated
        .replace(
            ", class: PresentationClass,",
            ", presentation: PresentationClass,",
        )
        .replace("{ ids, class, seq }", "{ ids, class: presentation, seq }");
    if std::env::var("TERAX_UPDATE_BINDINGS").as_deref() == Ok("1") {
        fs::write(&committed, generated).expect("update committed TypeScript bindings");
    } else {
        let committed = fs::read_to_string(&committed).expect("read committed TypeScript bindings");
        assert!(
            committed.replace("\r\n", "\n") == generated,
            r#"TypeScript bindings drifted. Regenerate from the repository root.
POSIX shells
  TERAX_UPDATE_BINDINGS=1 cargo test --manifest-path src-tauri/Cargo.toml -p terax --lib typescript_bindings_match
PowerShell
  $env:TERAX_UPDATE_BINDINGS = "1"
  cargo test --manifest-path src-tauri/Cargo.toml -p terax --lib typescript_bindings_match
  Remove-Item Env:TERAX_UPDATE_BINDINGS"#
        );
    }
}
