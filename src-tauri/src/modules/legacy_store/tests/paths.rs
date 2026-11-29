use super::*;

#[test]
fn only_the_remaining_legacy_documents_can_be_opened_by_the_plugin() {
    for (path, allowed) in [
        ("terax-spaces.json", true),
        ("terax-ai-agents.json", true),
        ("terax-ai-snippets.json", true),
        ("terax-ai-sessions.json", true),
        ("terax-ai-todos.json", true),
        ("terax-settings.json", false),
        ("terax-custom-themes.json", false),
        ("./terax-settings.json", false),
        ("../terax-ai-agents.json", false),
    ] {
        let args = InvokeBody::Json(serde_json::json!({ "path": path }));
        assert_eq!(allowed_path(&args), allowed, "{path}");
    }
    assert!(!allowed_path(&InvokeBody::Raw(vec![])));
}

#[test]
fn ipc_load_and_get_store_check_the_path_before_delegation() {
    use tauri::ipc::CallbackFn;
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
    use tauri::utils::{acl::ExecutionContext, config::AppDirectoriesOverride};
    use tauri::webview::InvokeRequest;
    use tauri::WebviewWindowBuilder;

    let directory = tempfile::tempdir().unwrap();
    let mut ctx = mock_context(noop_assets());
    ctx.config_mut().app.app_directories_override =
        Some(AppDirectoriesOverride::Root(directory.path().into()));
    for command in ["load", "get_store"] {
        ctx.runtime_authority_mut()
            .__allow_command(format!("plugin:store|{command}"), ExecutionContext::Local);
    }
    let app = mock_builder()
        .plugin(LegacyStore::default())
        .build(ctx)
        .unwrap();
    let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();

    let invoke = |command: &str, path: &str| {
        get_ipc_response(
            &webview,
            InvokeRequest {
                cmd: format!("plugin:store|{command}"),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: if cfg!(target_os = "windows") {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: InvokeBody::Json(serde_json::json!({ "path": path })),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
    };

    for command in ["load", "get_store"] {
        for path in ["terax-settings.json", "terax-custom-themes.json"] {
            assert_eq!(
                invoke(command, path).unwrap_err(),
                "This store is not managed by the store plugin"
            );
        }
    }

    let legacy = "terax-spaces.json";
    let rid = invoke("load", legacy)
        .unwrap()
        .deserialize::<u32>()
        .unwrap();
    let found = invoke("get_store", legacy)
        .unwrap()
        .deserialize::<Option<u32>>()
        .unwrap();
    assert_eq!(found, Some(rid));
}
