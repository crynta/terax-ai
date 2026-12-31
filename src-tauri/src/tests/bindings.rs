use std::{fs, path::Path};

use specta_typescript::Typescript;

#[test]
fn typescript_bindings_match() {
    let tauri_specta::Commands(handle, collect) = super::main_commands();
    let commands = tauri_specta::Commands(
        handle,
        std::sync::Arc::new(move |types| {
            let mut commands = collect(types);
            commands
                .functions
                .extend(specta::function::collect_functions![
                    crate::modules::state_stream::state_stream_open,
                    crate::modules::git::commands_review::git_watch,
                    crate::modules::ai::ai_start_turn
                ](types));
            commands
        }),
    );
    let main = tauri_specta::Builder::new()
        .typ::<terax_state::settings_store::SettingsSnapshot<'static>>()
        .commands(commands)
        .typ::<terax_state::workspace::WorkspaceView>()
        .typ::<terax_state::workspace::SpaceView<'static>>()
        .typ::<crate::modules::found::FoundSessions>()
        .typ::<crate::modules::attention::Attention>()
        .typ::<crate::modules::turns::TurnsTopic>()
        .typ::<terax_state::agents::AgentEntity>()
        .typ::<terax_state::agents::AgentsSummary>()
        .typ::<terax_control_protocol::orchestration::OrchSummary>()
        .typ::<terax_control_protocol::orchestration::OrchPrompt>()
        .typ::<terax_control_protocol::orchestration::OrchRequest>()
        .typ::<terax_control_protocol::orchestration::OrchResponse>()
        .typ::<terax_control_protocol::orchestration::Caller>()
        .typ::<terax_state::agents::policy::NotificationEffect>()
        .typ::<terax_state::explorer::Node>()
        .typ::<terax_state::explorer::Meta>()
        .typ::<terax_state::scm::ScmSummary>()
        .typ::<terax_state::scm::ScmFile>()
        .typ::<crate::modules::notices::Notice>()
        .typ::<terax_state::updater::UpdaterSnapshot>();
    let settings = tauri_specta::Builder::new()
        .typ::<crate::modules::settings::library::AssistantLibrarySnapshot>()
        .commands(super::settings_commands());
    check_export(main, "bindings.ts");
    check_export(settings, "settingsBindings.ts");
    check_export(
        tauri_specta::Builder::new().commands(super::chat_commands()),
        "chatBindings.ts",
    );
    check_export(
        tauri_specta::Builder::new().commands(super::editor_commands()),
        "editorBindings.ts",
    );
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
