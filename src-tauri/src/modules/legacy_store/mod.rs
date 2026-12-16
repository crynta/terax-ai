use serde_json::Value;
use tauri::ipc::{Invoke, InvokeBody};
use tauri::plugin::{Plugin, TauriPlugin};
use tauri::{AppHandle, RunEvent, Runtime};

/// Only stores still owned by the legacy UI may acquire a plugin resource.
pub struct LegacyStore<R: Runtime>(TauriPlugin<R>);

impl<R: Runtime> Default for LegacyStore<R> {
    fn default() -> Self {
        Self(tauri_plugin_store::Builder::new().build())
    }
}

fn allowed_path(payload: &InvokeBody) -> bool {
    let InvokeBody::Json(args) = payload else {
        return false;
    };
    matches!(
        args.get("path").and_then(Value::as_str),
        Some(
            "terax-spaces.json"
                | "terax-ai-agents.json"
                | "terax-ai-snippets.json"
                | "terax-ai-todos.json"
                | "terax-ai-sessions.json"
        )
    )
}

impl<R: Runtime> Plugin<R> for LegacyStore<R> {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn initialize(
        &mut self,
        app: &AppHandle<R>,
        config: Value,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.0.initialize(app, config)
    }

    fn on_event(&mut self, app: &AppHandle<R>, event: &RunEvent) {
        self.0.on_event(app, event);
    }

    fn extend_api(&mut self, invoke: Invoke<R>) -> bool {
        if matches!(invoke.message.command(), "load" | "get_store")
            && !allowed_path(invoke.message.payload())
        {
            invoke
                .resolver
                .reject("This store is not managed by the store plugin");
            return true;
        }
        self.0.extend_api(invoke)
    }
}

#[cfg(test)]
#[path = "tests/paths.rs"]
mod tests;
