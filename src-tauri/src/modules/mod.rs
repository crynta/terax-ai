pub mod agent;
pub mod agent_events;
pub mod agent_json;
mod agent_notification;
pub mod agent_state;
pub mod ai;
pub mod ai_sessions;
#[cfg(target_os = "macos")]
pub mod app_menu;
#[cfg(feature = "bench")]
pub mod bench;
pub mod control;
pub mod explorer;
pub mod fs;
pub mod git;
pub mod history;
pub mod ipc_body;
pub mod legacy_store;
pub mod lsp;
pub mod net;
pub mod palette;
pub mod proc;
pub mod pty;
pub mod runtime;
pub mod scm;
pub mod secrets;
pub mod settings;
pub mod shell;
pub mod state_stream;
pub(crate) mod stream_admission;
pub mod updater;
pub mod vibrancy;
pub mod window_presentation;
pub mod workspace;
pub(crate) mod workspace_state;

#[cfg(test)]
mod claude_usage;
