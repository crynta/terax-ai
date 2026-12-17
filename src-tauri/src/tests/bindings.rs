use std::{fs, path::Path};

use specta_typescript::Typescript;

#[test]
fn typescript_bindings_match() {
    check_export(super::command_bindings(), "bindings.ts");
    check_export(super::settings_window_bindings(), "settingsBindings.ts");
    check_export(super::chat_bindings(), "chatBindings.ts");
    check_export(super::editor_bindings(), "editorBindings.ts");
}

fn check_export(builder: tauri_specta::Builder<tauri::Wry>, filename: &str) {
    let committed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../web/src/core")
        .join(filename);
    let check_dir = tempfile::tempdir().expect("create binding export directory");
    let generated = check_dir.path().join("bindings.ts");
    builder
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

#[test]
fn webviews_can_close_windows_but_cannot_replace_native_menus() {
    let mut context = super::app_context();
    let authority = context.runtime_authority_mut();
    for window in ["main", "settings"] {
        let allows = |command| {
            authority
                .resolve_access(command, window, window, &tauri::ipc::Origin::Local)
                .is_some()
        };
        assert!(allows("plugin:window|close"));
        assert!(!allows("plugin:menu|set_as_app_menu"));
        assert!(!allows("plugin:menu|set_as_window_menu"));
    }
}
