use super::*;
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri::utils::config::AppDirectoriesOverride;

#[tokio::test]
async fn commands_reject_nul_in_credential_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut context = mock_context(noop_assets());
    context.config_mut().app.app_directories_override =
        Some(AppDirectoriesOverride::Root(dir.path().into()));
    let app = mock_builder()
        .manage(SecretsState::new(&context.config().identifier))
        .build(context)
        .unwrap();
    let handle = app.handle();

    for (service, account, expected) in [
        (
            "test\0service",
            "account",
            "Service name must not contain NUL",
        ),
        (
            "test-service",
            "test\0account",
            "Account name must not contain NUL",
        ),
    ] {
        let accounts = || vec!["other-account".into(), account.into()];
        let results = [
            secrets_get(handle.clone(), service.into(), account.into())
                .await
                .map(drop),
            secrets_set(
                handle.clone(),
                service.into(),
                account.into(),
                "value".into(),
            )
            .await,
            secrets_delete(handle.clone(), service.into(), account.into()).await,
            secrets_get_all(handle.clone(), service.into(), accounts())
                .await
                .map(drop),
            settings_key_masks(handle.clone(), service.into(), accounts())
                .await
                .map(drop),
        ];
        for result in results {
            assert_eq!(result, Err(expected.into()));
        }
    }
}
