use tauri::{AppHandle, Emitter, EventTarget, Manager};
use tauri_plugin_notification::NotificationExt;
use terax_state::agents::policy::{NotificationDelivery, NotificationEffect, NotificationSettings};
use terax_state::settings_store::SettingsStore;

const EFFECT_EVENT: &str = "terax:agent-notification-effect";

pub(super) fn settings<R: tauri::Runtime>(app: &AppHandle<R>) -> NotificationSettings {
    app.state::<SettingsStore>()
        .read_settings(|settings| NotificationSettings {
            enabled: settings.agent_notifications,
            sound: settings.agent_notification_sound,
        })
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
