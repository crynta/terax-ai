use super::*;
use keyring::{mock::MockCredential, Entry};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::utils::config::AppDirectoriesOverride;

pub(super) type MockKeychain = Mutex<HashMap<(String, String), Arc<Entry>>>;

impl SecretsState {
    pub(super) fn entry(&self, service: &str, account: &str) -> Result<Arc<Entry>, String> {
        let mut entries = self.keychain.lock().map_err(|err| err.to_string())?;
        let entry = entries
            .entry((service.into(), account.into()))
            .or_insert_with(|| {
                Arc::new(Entry::new_with_credential(Box::new(
                    MockCredential::default(),
                )))
            });
        Ok(Arc::clone(entry))
    }
}

fn app(
    identifier: &str,
    keychain: &Arc<MockKeychain>,
    dir: &std::path::Path,
) -> tauri::App<MockRuntime> {
    let mut context = mock_context(noop_assets());
    context.config_mut().identifier = identifier.into();
    context.config_mut().app.app_directories_override =
        Some(AppDirectoriesOverride::Root(dir.into()));
    let mut state = SecretsState::new(&context.config().identifier);
    state.keychain = Arc::clone(keychain);
    mock_builder().manage(state).build(context).unwrap()
}

#[tokio::test]
async fn every_command_uses_the_configured_identity_and_service() {
    let shared = Arc::default();
    let dir = tempfile::tempdir().unwrap();
    let release = app("app.crynta.terax", &shared, dir.path());
    let preview = app("app.crynta.terax.preview", &shared, dir.path());
    let lab = app("app.crynta.terax.app-lab", &shared, dir.path());
    let preview = preview.handle();
    let raw = release.state::<SecretsState>();

    for service in ["terax-ai", "other-service"] {
        let account = "provider";
        let accounts = || vec!["missing".into(), account.into()];
        let legacy = raw.entry(service, account).unwrap();
        legacy.set_password("saved-release-key").unwrap();
        assert_eq!(
            secrets_get(release.handle().clone(), service.into(), account.into())
                .await
                .unwrap()
                .as_deref(),
            Some("saved-release-key")
        );

        let get = || secrets_get(preview.clone(), service.into(), account.into());
        let get_all = || secrets_get_all(preview.clone(), service.into(), accounts());
        let masks = || settings_key_masks(preview.clone(), service.into(), accounts());
        let delete = || secrets_delete(preview.clone(), service.into(), account.into());
        assert_eq!(get().await.unwrap(), None);
        assert_eq!(get_all().await.unwrap(), vec![None, None]);
        assert_eq!(masks().await.unwrap(), vec![None, None]);

        secrets_set(
            preview.clone(),
            service.into(),
            account.into(),
            "prvw-provider-test".into(),
        )
        .await
        .unwrap();
        let physical = raw
            .entry(&format!("{service}@app.crynta.terax.preview"), account)
            .unwrap();
        assert_eq!(physical.get_password().unwrap(), "prvw-provider-test");
        assert_eq!(get().await.unwrap().as_deref(), Some("prvw-provider-test"));
        assert_eq!(
            get_all().await.unwrap(),
            vec![None, Some("prvw-provider-test".into())]
        );
        assert_eq!(
            masks().await.unwrap(),
            vec![None, Some("prvw••••••••test".into())]
        );
        assert_eq!(
            secrets_get(lab.handle().clone(), service.into(), account.into())
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            lab.state::<SecretsState>().service_name(service.into()),
            format!("{service}@app.crynta.terax.app-lab")
        );

        delete().await.unwrap();
        delete().await.unwrap();
        assert!(matches!(
            physical.get_password(),
            Err(keyring::Error::NoEntry)
        ));
        assert_eq!(legacy.get_password().unwrap(), "saved-release-key");
    }
}
