use tauri::{AppHandle, Emitter, EventTarget};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_store::StoreExt;
use terax_state::agents::policy::{NotificationDelivery, NotificationEffect, NotificationSettings};

const EFFECT_EVENT: &str = "terax:agent-notification-effect";

pub(super) async fn load_settings<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if app.get_store("terax-settings.json").is_some() {
        return Ok(());
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app.store_builder("terax-settings.json")
            .auto_save(std::time::Duration::from_millis(200))
            .build()
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(super) fn settings(app: &AppHandle) -> NotificationSettings {
    let Some(store) = app.get_store("terax-settings.json") else {
        return NotificationSettings::default();
    };
    let read = |key| {
        store
            .get(key)
            .and_then(|value| value.as_bool())
            .unwrap_or(true)
    };
    NotificationSettings {
        enabled: read("agentNotifications"),
        sound: read("agentNotificationSound"),
    }
}

pub(super) fn deliver(app: &AppHandle, owner: &str, effect: NotificationEffect) {
    match effect.delivery {
        NotificationDelivery::Bell => return,
        NotificationDelivery::Toast => {}
        NotificationDelivery::Native => {
            // Desktop returns after preparing a request, before the OS displays it.
            let requested = app
                .notification()
                .builder()
                .title(&effect.notification.title)
                .body(effect.native_body())
                .show();
            if let Err(error) = requested {
                log::warn!("Agent notification request failed: {error}");
                return;
            }
            if !effect.play_sound(true) {
                return;
            }
        }
    }
    let _ = app.emit_to(EventTarget::webview_window(owner), EFFECT_EVENT, effect);
}
