mod instance;
pub mod modules;

#[cfg(target_os = "macos")]
use modules::app_menu;
use modules::{
    agent, control, fs, git, history, lsp, net, pty, secrets, shell, vibrancy, workspace,
};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
#[cfg(target_os = "macos")]
use tauri::{PhysicalPosition, WindowEvent};
use tauri_plugin_window_state::{StateFlags, WindowExt};
use terax_state::settings_store::SettingsStore;

#[derive(Default)]
struct LaunchInbox {
    pending: LaunchTarget,
    forwarded: std::collections::VecDeque<LaunchTarget>,
    owner: LaunchOwner,
}

#[derive(Default, PartialEq, Eq)]
enum LaunchOwner {
    #[default]
    Pending,
    Legacy,
    Native,
}

impl LaunchInbox {
    fn opened(&mut self, target: &LaunchTarget) {
        self.pending.dir.clone_from(&target.dir);
        if self.owner == LaunchOwner::Legacy {
            self.pending.files.clone_from(&target.files);
        } else {
            self.pending.files.extend_from_slice(&target.files);
        }
    }
}

#[tauri::command]
#[specta::specta]
fn get_launch_dir(state: State<'_, Mutex<LaunchInbox>>) -> Option<String> {
    let mut inbox = state.lock().unwrap();
    if inbox.owner == LaunchOwner::Native {
        return None;
    }
    inbox.owner = LaunchOwner::Legacy;
    inbox.pending.dir.take()
}

#[tauri::command]
#[specta::specta]
fn get_launch_files(state: State<'_, Mutex<LaunchInbox>>) -> Vec<String> {
    let mut inbox = state.lock().unwrap();
    if inbox.owner == LaunchOwner::Native {
        return Vec::new();
    }
    inbox.owner = LaunchOwner::Legacy;
    std::mem::take(&mut inbox.pending.files)
}

enum LaunchEntry {
    Dir(PathBuf),
    File(PathBuf),
}

#[derive(Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LaunchTarget {
    dir: Option<String>,
    files: Vec<String>,
    #[cfg(any(test, target_os = "macos"))]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    focus_ttys: Vec<String>,
}

/// First dir arg (else the first file's parent) becomes the workspace; every
/// file arg is opened. Kept free of fs/env access so it stays unit-testable.
fn resolve_launch_target(entries: Vec<LaunchEntry>) -> LaunchTarget {
    let mut dir = None;
    let mut files = Vec::new();
    for entry in entries {
        let (LaunchEntry::Dir(path) | LaunchEntry::File(path)) = &entry;
        if path.to_str().is_none() {
            continue;
        }
        match entry {
            LaunchEntry::Dir(path) => {
                if dir.is_none() {
                    dir = Some(fs::to_canon(&path));
                }
            }
            LaunchEntry::File(path) => {
                if dir.is_none() {
                    dir = path.parent().map(fs::to_canon);
                }
                files.push(fs::to_canon(&path));
            }
        }
    }
    LaunchTarget {
        dir,
        files,
        #[cfg(any(test, target_os = "macos"))]
        focus_ttys: Vec::new(),
    }
}

fn parse_launch_target() -> LaunchTarget {
    resolve_launch_target(launch_entries(std::env::args_os().skip(1)))
}

#[cfg(any(test, target_os = "macos"))]
fn opened_targets(urls: Vec<tauri::Url>) -> LaunchTarget {
    // Forward only the validated device name, never an arbitrary URL or its other fields.
    let focus_ttys = urls.iter().filter_map(parse_focus_link).collect();
    let mut target = resolve_launch_target(
        urls.into_iter()
            .filter_map(|u| u.to_file_path().ok())
            .filter_map(|p| std::fs::canonicalize(p).ok())
            .filter(|p| p.is_file())
            .map(LaunchEntry::File)
            .collect(),
    );
    target.focus_ttys = focus_ttys;
    target
}

fn launch_entries(args: impl Iterator<Item = std::ffi::OsString>) -> Vec<LaunchEntry> {
    args.filter(|arg| !arg.as_encoded_bytes().starts_with(b"-"))
        .filter_map(|arg| std::fs::canonicalize(arg).ok())
        .filter_map(|path| {
            let meta = std::fs::metadata(&path).ok()?;
            Some(if meta.is_dir() {
                LaunchEntry::Dir(path)
            } else {
                LaunchEntry::File(path)
            })
        })
        .collect()
}

#[cfg(any(test, target_os = "macos"))]
const FOCUS_LINK_MAX_LEN: usize = 2048;

#[cfg(any(test, target_os = "macos"))]
fn normalize_tty(raw: &str) -> Option<String> {
    let name = raw.strip_prefix("/dev/").unwrap_or(raw);
    if name.is_empty() || name.len() > 32 {
        return None;
    }
    let valid = match name.strip_prefix("pts/") {
        Some(number) => !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()),
        None => name.starts_with("tty") && name.bytes().all(|b| b.is_ascii_alphanumeric()),
    };
    valid.then(|| format!("/dev/{name}"))
}

#[cfg(any(test, target_os = "macos"))]
fn parse_focus_link(url: &tauri::Url) -> Option<String> {
    if url.as_str().len() > FOCUS_LINK_MAX_LEN
        || url.scheme() != "terax"
        || url.host_str() != Some("focus")
        || !url.path().is_empty()
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.query_pairs()
        .find(|(key, _)| key.as_ref() == "tty")
        .and_then(|(_, value)| normalize_tty(value.as_ref()))
}

#[cfg(target_os = "macos")]
fn focus_tty(app: &tauri::AppHandle, tty: &str) {
    let Some(state) = app.try_state::<pty::PtyState>() else {
        return;
    };
    let Some(pane_id) = state.pane_for_tty(tty.as_ref()) else {
        return;
    };
    if let Err(error) = modules::workspace_state::focus_terminal_pane(app, pane_id) {
        log::warn!("Could not focus the requested pane: {error}");
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = app.show();
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.emit("terax:focus-pane", pane_id);
    }
}

#[tauri::command]
#[specta::specta]
async fn open_settings_window(app: tauri::AppHandle, tab: Option<String>) -> Result<(), String> {
    let url_path = match tab.as_deref() {
        Some(t) if !t.is_empty() => format!("settings.html?tab={}", t),
        _ => "settings.html".to_string(),
    };

    if let Some(window) = app.get_webview_window("settings") {
        #[cfg(windows)]
        if window.is_minimized().map_err(|e| e.to_string())? {
            window.unminimize().map_err(|e| e.to_string())?;
        }
        #[cfg(windows)]
        let _ = modules::settings::window::fit_to_work_area(&window);
        window.show().map_err(|e| e.to_string())?;
        window.set_focus().map_err(|e| e.to_string())?;
        if let Some(t) = tab.as_deref().filter(|s| !s.is_empty()) {
            // emit() serializes via JSON — no string-escape footgun, unlike
            // eval() with format!(). Frontend listens via Tauri event API.
            let _ = window.emit("terax:settings-tab", t);
        }
        return Ok(());
    }

    let minimum = modules::settings::MIN_WINDOW_SIZE;
    let builder = WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App(url_path.into()))
        .title("Settings")
        .inner_size(900.0, 700.0)
        .min_inner_size(minimum.width, minimum.height)
        .resizable(true)
        .visible(false);

    // The owner keeps Settings above Terax at the normal window level.
    let main = app
        .get_webview_window("main")
        .ok_or("Terax window closed")?;
    let builder = builder.parent(&main).map_err(|e| e.to_string())?;

    #[cfg(windows)]
    let builder = builder.prevent_overflow();

    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);

    // On Linux/Windows we render our own titlebar, so drop native chrome
    // and make the window transparent.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let builder = builder.decorations(false).transparent(true);

    let window = builder.build().map_err(|e| e.to_string())?;

    #[cfg(windows)]
    let _ = modules::settings::window::fit_to_work_area(&window);

    // Some Linux compositors (GNOME/Mutter with CSD-by-default) ignore the
    // builder-time decorations flag — re-assert it after realize.
    #[cfg(target_os = "linux")]
    {
        let _ = window.set_decorations(false);
    }

    #[cfg(target_os = "macos")]
    {
        if let (Ok(main_pos), Ok(main_size), Ok(settings_size)) = (
            main.outer_position(),
            main.outer_size(),
            window.outer_size(),
        ) {
            let x = main_pos.x
                + ((main_size.width as i32).saturating_sub(settings_size.width as i32)) / 2;
            let y = main_pos.y
                + ((main_size.height as i32).saturating_sub(settings_size.height as i32)) / 2;
            let _ = window.set_position(PhysicalPosition::new(x, y));
        } else {
            let _ = window.center();
        }
    }

    Ok(())
}

// Share command paths between Tauri dispatch and the test-only TypeScript exporter.
// Only Specta needs the explicit runtime on generic commands.
macro_rules! command_group {
    ($handler:ident, $metadata:ident, [
        $($head:ident $(:: $($part:ident)? $(<$runtime:path>)? )*),+ $(,)?
    ]) => {
        fn $handler(invoke: tauri::ipc::Invoke<tauri::Wry>) -> bool {
            let handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool =
                tauri::generate_handler![$($head $($(::$part)?)*),+];
            handler(invoke)
        }

        #[cfg(test)]
        fn $metadata() -> tauri_specta::Commands<tauri::Wry> {
            tauri_specta::collect_commands![$($head $($(::$part)? $(::<$runtime>)?)*),+]
        }
    };
}

command_group!(
    main_handler,
    main_commands,
    [
        pty::pty_open,
        pty::pty_native_tick,
        pty::pty_native_intent,
        pty::pty_native_input,
        pty::pty_stream_open,
        modules::settings::settings_update::<tauri::Wry>,
        modules::settings::settings_reset,
        modules::settings::settings_set_lsp_activation,
        modules::settings::themes_custom_save,
        modules::settings::themes_custom_get,
        modules::settings::themes_custom_delete,
        modules::workspace_state::workspace_boot,
        modules::workspace_state::workspace_command,
        modules::workspace_state::workspace_switch_environment,
        modules::workspace_state::workspace_pane,
        modules::workspace_state::workspace_close_plan,
        modules::workspace_state::workspace_close,
        modules::workspace_state::workspace_flush,
        modules::attention::attention_seen,
        modules::attention::attention_skip,
        modules::attention::attention_undo,
        modules::attention::attention_dismiss,
        modules::attention::attention_mute,
        modules::orchestration::background::background_decide,
        modules::orchestration::background::background_revoke,
        modules::orchestration::orch_start,
        modules::orchestration::orch_send,
        modules::orchestration::orch_stop,
        modules::orchestration::orch_read,
        modules::orchestration::orch_remove,
        modules::orchestration::orch_answer_prompt,
        modules::orchestration::orch_open_terminal,
        modules::found::workspace_project_icon,
        modules::found::agent_sessions_watch,
        modules::found::agent_sessions_more,
        modules::found::asked::agent_usage_ask,
        modules::found::agent_sessions_search,
        modules::found::agent_sessions_more_for,
        modules::found::agent_session_open,
        modules::found::returned::agent_returned,
        modules::found::returned::agent_returned_open,
        modules::found::returned::agent_returned_forget,
        modules::notices::notice_dismiss,
        modules::orchestration::orch_continue,
        modules::agent_state::agent_focus,
        modules::explorer::explorer_open,
        modules::explorer::explorer_set_expanded,
        modules::explorer::explorer_refresh,
        modules::explorer::explorer_set_preferences,
        modules::explorer::explorer_create,
        modules::explorer::explorer_rename,
        modules::explorer::explorer_plan_move,
        modules::explorer::explorer_relative_path,
        modules::explorer::explorer_move,
        modules::explorer::explorer_delete,
        modules::explorer::explorer_copy,
        modules::explorer::explorer_clipboard_set,
        modules::explorer::explorer_paste,
        modules::scm::scm_open,
        modules::scm::scm_plan_context,
        modules::scm::scm_refresh,
        modules::scm::scm_get_target,
        modules::scm::scm_set_target,
        modules::palette::palette_query,
        modules::palette::palette_record_use,
        modules::palette::palette_record_recent_file,
        modules::palette::palette_migrate_legacy,
        modules::updater::updater_check_now,
        modules::updater::updater_download_and_install,
        modules::updater::updater_restart_now,
        modules::updater::updater_dismiss,
        modules::state_stream::state_subscribe,
        modules::state_stream::state_unsubscribe,
        pty::pty_set_presentation,
        pty::pty_set_colors,
        pty::pty_diagnostics,
        pty::pty_resize,
        pty::pty_close,
        pty::pty_close_all,
        pty::pty_has_foreground_process,
        pty::pty_has_foreground_job,
        pty::voice_key::voice_key_start,
        pty::voice_key::voice_key_stop,
        pty::voice_key::voice_key_ended,
        pty::pty_shell_name,
        pty::pty_session_shell,
        pty::pty_list_shells,
        fs::tree::list_subdirs,
        fs::tree::fs_read_dir,
        fs::file::fs_read_file,
        fs::ai::ai_read_file,
        fs::ai::ai_read_dir,
        fs::ai::ai_grep,
        fs::ai::ai_glob,
        fs::assets::asset_grant,
        fs::assets::asset_revoke,
        fs::project_memory::fs_read_project_memory,
        fs::file::fs_write_file,
        fs::file::fs_stat,
        fs::file::fs_canonicalize,
        fs::mutate::fs_create_file,
        fs::mutate::fs_create_dir,
        fs::mutate::fs_rename,
        fs::mutate::fs_move,
        fs::mutate::fs_delete,
        fs::mutate::fs_delete_batch,
        fs::copy::fs_copy,
        fs::clipboard::fs_clipboard_paths,
        fs::dropped::terminal_drop_paths,
        fs::watch::fs_watch_add,
        fs::watch::fs_watch_remove,
        lsp::lsp_detect,
        lsp::lsp_host_pid,
        lsp::lsp_resolve_root,
        lsp::lsp_send,
        lsp::lsp_kill,
        fs::search::fs_search,
        fs::search::fs_warm_index,
        fs::search::fs_list_files,
        fs::grep::fs_grep,
        fs::grep::fs_grep_interactive,
        fs::grep::fs_glob,
        git::commands::git_resolve_repo,
        git::commands::git_panel_snapshot,
        git::commands::git_status,
        git::commands::git_diff,
        git::commands::git_diff_content,
        git::commands::git_stage,
        git::commands::git_unstage,
        git::commands::git_discard,
        git::commands::git_commit,
        git::commands::git_fetch,
        git::commands::git_pull_ff_only,
        git::commands::git_push,
        git::commands::git_history_page,
        git::commands::git_history_remote_web,
        git::commands::git_log,
        git::commands::git_show_commit,
        git::commands::git_commit_files,
        git::commands::git_commit_file_diff,
        git::commands::git_remote_url,
        git::commands::git_list_branches,
        git::commands::git_checkout_branch,
        git::commands_review::git_merge_base,
        git::commands_review::git_diff_summary,
        git::commands_review::git_diff_file,
        git::commands_review::git_apply_hunks,
        git::commands_review::git_worktree_list,
        git::commands_review::git_worktree_add,
        git::commands_tasks::task_project_config,
        git::commands_tasks::task_worktree_list,
        git::commands_tasks::task_worktree_create,
        git::commands_tasks::task_worktree_prepare_archive,
        git::commands_tasks::task_worktree_archive,
        git::commands_tasks::task_worktree_restore,
        git::commands_tasks::task_worktree_disk_usage,
        git::commands_review::git_worktree_remove,
        git::commands_review::git_worktree_prune,
        git::commands_review::git_checkpoint_create,
        git::commands_review::git_checkpoint_list,
        git::commands_review::git_checkpoint_restore,
        git::commands_review::git_checkpoint_prune,
        git::commands_review::git_branch_create,
        git::commands_review::git_branch_rename,
        git::commands_review::git_upstream_info,
        modules::github::commands::github_repository,
        modules::github::commands::github_item,
        modules::github::commands::github_files,
        modules::github::commands::github_mine,
        modules::github::commands::github_search,
        modules::github::commands::github_merge,
        modules::turns::commands::review_page,
        modules::turns::commands::review_files,
        modules::turns::commands::review_lines,
        modules::turns::commands::review_picture,
        modules::turns::commands::review_mark_reviewed,
        modules::turns::commands::review_undo,
        modules::turns::commands::review_restore_preview,
        modules::turns::commands::review_restore,
        git::commands_review::git_watch,
        git::commands_review::git_unwatch,
        shell::shell_run_command,
        shell::shell_session_open,
        shell::shell_session_run,
        shell::shell_session_close,
        shell::shell_bg_spawn,
        shell::shell_bg_logs,
        shell::shell_bg_kill,
        shell::shell_bg_list,
        workspace::wsl_list_distros,
        workspace::wsl_default_distro,
        workspace::ipc::wsl_home,
        workspace::workspace_authorize,
        workspace::workspace_current_dir,
        control::control_frontend_ready,
        control::control_respond,
        modules::agent_events::agent_decisions_ready,
        modules::agent_events::agent_decision_respond,
        get_launch_dir,
        get_launch_files,
        open_settings_window,
        agent::agent_enable_hooks,
        agent::agent_disable_hooks,
        agent::agent_hooks_plan,
        agent::agent_hooks_apply,
        agent::agent_hooks_status,
        secrets::secrets_get::<tauri::Wry>,
        secrets::secrets_set::<tauri::Wry>,
        secrets::secrets_delete::<tauri::Wry>,
        secrets::secrets_get_all::<tauri::Wry>,
        net::lm_ping,
        net::ai_http_cancel,
        net::ai_http_ack,
        modules::ai::ai_approval_decision,
        modules::ai::ai_cancel_turn,
        modules::ai::ai_pending_plan,
        modules::ai::ai_plan_decision,
        modules::ai::ai_session_delete_conversation,
        modules::ai_sessions::ai_session_list,
        modules::ai_sessions::ai_session_load_conversation,
        modules::ai_sessions::ai_session_rename,
        modules::ai_sessions::ai_session_set_active,
        modules::ai::storage::ai_todos_load,
        modules::ai::storage::ai_todos_save,
        modules::ai::storage::ai_snippets_load,
        modules::ai::storage::ai_snippets_save,
        modules::ai::storage::ai_profiles_load,
        modules::ai::storage::ai_profiles_save,
        modules::ai_sessions::ai_session_delete,
        modules::ai_sessions::ai_session_finish_migration,
        modules::ai_sessions::ai_session_prune_backup,
        history::history_suggest,
        history::history_commands,
        history::history_record,
        history::history_list,
        vibrancy::window_backdrop_kind,
        vibrancy::window_set_backdrop,
        modules::window_presentation::window_presentation_state,
    ]
);

command_group!(
    chat_handler,
    chat_commands,
    [
        modules::ai::voice::ai_voice_status,
        modules::ai::voice::ai_transcribe_voice,
        modules::ai::integrations::ai_generate_commit_message,
        modules::ai::integrations::ai_complete_inline,
        modules::ai::integrations::ai_cancel_inline,
        modules::ai_sessions::ai_session_create,
    ]
);

command_group!(
    settings_handler,
    settings_commands,
    [
        agent::setup::settings_agent_setup,
        agent::status_line::settings_claude_status_line,
        modules::settings::library::settings_assistant_library,
        modules::settings::settings_edit_endpoint,
        modules::secrets::settings_key_masks::<tauri::Wry>,
    ]
);

command_group!(
    editor_handler,
    editor_commands,
    [
        fs::file::fs_read_editor_file,
        fs::file::fs_save_editor_file,
        fs::file::fs_save_file_as,
        lsp::lsp_probe,
    ]
);

#[cfg(test)]
#[path = "tests/bindings.rs"]
mod bindings_tests;

fn app_context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    {
        let mut args = std::env::args_os().skip(1);
        if args.next().as_deref() == Some(std::ffi::OsStr::new("__terax_notify")) {
            if let (Some(agent), Some(event)) = (args.next(), args.next()) {
                if let (Some(agent), Some(event)) = (agent.to_str(), event.to_str()) {
                    agent::emit_conout_marker(agent, event);
                }
            }
            use std::io::Write;
            let mut out = std::io::stdout();
            let _ = out.write_all(b"{}");
            let _ = out.flush();
            std::process::exit(0);
        }
    }

    let context = app_context();
    #[cfg(feature = "bench")]
    modules::bench::guard_identifier(&context.config().identifier).expect("isolated app lab");
    let launch = parse_launch_target();
    let Some((_data_lock, context)) = instance::enter(context, &launch) else {
        return;
    };
    #[cfg(target_os = "macos")]
    {
        // Disable press-and-hold so key repeat works in the terminal.
        use objc2_foundation::{ns_string, NSUserDefaults};
        unsafe {
            let defaults = NSUserDefaults::standardUserDefaults();
            let _: () = objc2::msg_send![&defaults, setBool: false, forKey: ns_string!("ApplePressAndHoldEnabled")];
        }
    }
    modules::runtime::install();
    let cli_dir = launch.dir.clone();
    workspace::init_launch_cwd(cli_dir.as_deref());
    let control_state = control::ControlState::default();
    let control_for_setup = control_state.clone();

    #[cfg(feature = "bench")]
    let bench_handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
        modules::bench::bench_config,
        modules::bench::bench_window,
        modules::bench::bench_exit,
    ];
    // Keep raw IPC bodies, headers, responses and channels on their existing handlers.
    let raw_handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
        pty::pty_write,
        lsp::lsp_spawn,
        net::ai_http_stream,
        modules::ai_sessions::ai_session_load,
        modules::ai_sessions::ai_session_save,
    ];

    let secrets_state = secrets::SecretsState::new(&context.config().identifier);
    let window_state_flags = StateFlags::all() & !StateFlags::VISIBLE;
    let builder = tauri::Builder::default();
    #[cfg(feature = "native-vt")]
    let builder = builder.plugin(
        tauri::plugin::Builder::<tauri::Wry>::new("terminal-clipboard")
            .on_event(|_, event| {
                if matches!(event, tauri::RunEvent::Exit) {
                    pty::stop_clipboard_writes();
                }
            })
            .build(),
    );
    // The terminal clipboard guard runs before this plugin drops its handle.
    let builder = builder.plugin(tauri_plugin_clipboard_manager::init());
    #[cfg(target_os = "macos")]
    let builder = builder
        .menu(app_menu::build)
        .on_menu_event(app_menu::handle_event);
    builder
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        // Skip restoring VISIBLE — frontend calls window.show() after first
        // paint so the user never sees a transparent window-shadow flash on
        // Windows/Linux.
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(window_state_flags)
                .skip_initial_state("main")
                .build(),
        )
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(modules::legacy_store::LegacyStore::default())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(tauri_plugin_log::log::LevelFilter::Info)
                .build(),
        )
        .plugin(tauri_plugin_opener::init())
        // One async scheme multiplexes every terminal's output; see pty/hub.rs.
        .register_asynchronous_uri_scheme_protocol("terax-pty", pty::stream_protocol)
        .register_asynchronous_uri_scheme_protocol("terax-state", modules::state_stream::protocol)
        .register_asynchronous_uri_scheme_protocol("asset", fs::assets::serve)
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                if let Some(state) = webview.try_state::<modules::state_stream::StateStream>() {
                    state.page_started(webview.label(), webview.app_handle());
                    modules::agent_state::reset_focus(webview.app_handle(), webview.label());
                }
                if let Some(grants) = webview.try_state::<fs::assets::AssetGrants>() {
                    grants.revoke_owner(webview.label());
                }
                if let Some(resources) =
                    webview.try_state::<modules::ai::tool_host::NativeToolResources>()
                {
                    resources.close_window(webview.label());
                }
                if let Some(state) = webview.try_state::<net::AiStreamState>() {
                    state.cancel_window(webview.window().label());
                }
                if let Some(state) = webview.try_state::<lsp::LspState>() {
                    state.close_window(webview.label());
                }
                if let Some(state) = webview.try_state::<pty::PtyState>() {
                    state.reset_webview(webview.label());
                }
                webview
                    .state::<modules::palette::PaletteState>()
                    .close(webview.label());
                // The reloaded page has no decision UI until it announces one.
                if let Some(state) = webview.try_state::<control::ControlState>() {
                    state
                        .hooks()
                        .broker
                        .set_window_ready(webview.label(), false);
                }
            }
        })
        .setup(move |_app| {
            #[cfg(feature = "bench")]
            modules::bench::guard(_app.handle())?;
            let publish = _app
                .state::<modules::state_stream::StateStream>()
                .publisher();
            _app.manage(SettingsStore::load(&_app.path().app_data_dir()?, publish)?);
            if _app
                .state::<SettingsStore>()
                .read_settings(|settings| settings.restore_window_state)
            {
                if let Some(main) = _app.get_webview_window("main") {
                    let _ = main.restore_state(window_state_flags);
                }
            }
            #[cfg(target_os = "macos")]
            modules::window_presentation::macos::install(_app.handle());
            modules::updater::initialize(_app.handle());
            modules::notices::install(
                _app.state::<modules::state_stream::StateStream>()
                    .publisher(),
            );
            _app.state::<modules::state_stream::StateStream>()
                .attention
                .open(_app.path().app_data_dir()?);
            _app.state::<modules::state_stream::StateStream>()
                .found
                .open_reports(&_app.path().app_data_dir()?);
            fs::dropped::sweep(_app.handle());
            // Windows has no number on its taskbar, and Linux only some desktops.
            #[cfg(target_os = "macos")]
            {
                let handle = _app.handle().clone();
                _app.state::<modules::state_stream::StateStream>()
                    .attention
                    .badge(move |count| {
                        if let Some(main) = handle.get_webview_window("main") {
                            let _ = main.set_badge_count((count > 0).then_some(count as i64));
                        }
                    });
            }
            _app.state::<modules::state_stream::StateStream>()
                .turns
                .start(_app.handle().clone());
            modules::agent_state::initialize(&_app.state::<modules::state_stream::StateStream>());
            if let Err(error) = control::start(_app.handle().clone(), control_for_setup.clone()) {
                log::warn!("could not start Terax control server: {error}");
            }
            #[cfg(target_os = "macos")]
            if let Some(main) = _app.get_webview_window("main") {
                let handle = _app.handle().clone();
                main.on_window_event(move |event| {
                    // CloseRequested can be cancelled by the frontend guard.
                    if matches!(event, WindowEvent::Destroyed) {
                        if let Some(settings) = handle.get_webview_window("settings") {
                            let _ = settings.destroy();
                        }
                    }
                });
            }
            Ok(())
        })
        .manage(modules::updater::Updater::default())
        .manage(modules::palette::PaletteState::default())
        .manage(modules::agent_state::AgentService::default())
        .manage(modules::orchestration::Service::default())
        .manage(pty::PtyState::default())
        .manage(modules::explorer::ExplorerState::default())
        .manage(modules::scm::ScmState::default())
        .manage(modules::github::Github::default())
        .manage(modules::state_stream::StateStream::default())
        .manage(net::AiStreamState::default())
        .manage(modules::ai::RuntimeState::default())
        .manage(modules::ai::tool_host::NativeToolResources::default())
        .manage(modules::ai_sessions::SessionFilesState::default())
        .manage(modules::window_presentation::WindowPresentationState::default())
        .manage(control_state)
        .manage(shell::ShellState::default())
        .manage(secrets_state)
        .manage(fs::watch::FsWatchState::default())
        .manage(fs::assets::AssetGrants::default())
        .manage(git::watch::GitWatchState::default())
        .manage(history::HistoryState::default())
        .manage(lsp::LspState::default())
        .manage(fs::supersede::Supersede::default())
        .manage(fs::index::FileIndexState::default())
        .manage({
            let registry = workspace::WorkspaceRegistry::default();
            workspace::bootstrap_registry(&registry);
            if let Some(ref launch_dir) = cli_dir {
                let _ = registry.authorize(launch_dir);
            }
            registry
        })
        .manage(Mutex::new(LaunchInbox {
            pending: launch,
            ..Default::default()
        }))
        .manage(modules::workspace_state::WorkspaceService::default())
        .invoke_handler(move |invoke: tauri::ipc::Invoke<tauri::Wry>| {
            #[cfg(feature = "bench")]
            if matches!(
                invoke.message.command(),
                "bench_config" | "bench_window" | "bench_exit"
            ) {
                return bench_handler(invoke);
            }
            match invoke.message.command() {
                "ai_session_load" | "ai_session_save" | "ai_http_stream" | "lsp_spawn"
                | "pty_write" => raw_handler(invoke),
                "ai_session_create"
                | "ai_generate_commit_message"
                | "ai_cancel_inline"
                | "ai_complete_inline"
                | "ai_voice_status"
                | "ai_transcribe_voice" => chat_handler(invoke),
                "settings_agent_setup"
                | "settings_claude_status_line"
                | "settings_assistant_library"
                | "settings_edit_endpoint"
                | "settings_key_masks" => settings_handler(invoke),
                "fs_read_editor_file" | "fs_save_editor_file" | "fs_save_file_as" | "lsp_probe" => {
                    editor_handler(invoke)
                }
                "state_stream_open" => modules::state_stream::invoke_open(invoke),
                "ai_start_turn" => modules::ai::invoke_start_turn(invoke),
                _ => main_handler(invoke),
            }
        })
        .build(context)
        .expect("error while building tauri application")
        .run(|app, event| {
            match event {
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Focused(true),
                    ..
                } => modules::scm::window_focused(app, &label),
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Destroyed,
                    ..
                } => {
                    // A CloseRequested can still be cancelled. Destruction of
                    // main commits the quit, before any PTY teardown callback.
                    app.state::<modules::orchestration::Service>()
                        .destroyed(&label);
                    app.state::<modules::palette::PaletteState>().close(&label);
                    if let Some(state) = app.try_state::<modules::state_stream::StateStream>() {
                        state.close(&label, app);
                        modules::agent_state::close_window(app, &label);
                    }
                    if let Some(grants) = app.try_state::<fs::assets::AssetGrants>() {
                        grants.revoke_owner(&label);
                    }
                    if let Some(resources) =
                        app.try_state::<modules::ai::tool_host::NativeToolResources>()
                    {
                        resources.close_window(&label);
                    }
                    if let Some(state) = app.try_state::<net::AiStreamState>() {
                        state.cancel_window(&label);
                    }
                    if let Some(state) = app.try_state::<lsp::LspState>() {
                        state.close_window(&label);
                    }
                    if let Some(state) = app.try_state::<pty::PtyState>() {
                        state.destroy_webview(&label);
                    }
                }
                // Servers exit on stdin EOF, but destructors are not guaranteed
                // on process exit; kill explicitly.
                tauri::RunEvent::ExitRequested { .. } => {
                    app.state::<modules::orchestration::Service>().leaving()
                }
                tauri::RunEvent::Exit => {
                    app.state::<modules::orchestration::Service>().leaving();
                    save_everything(app);
                    if let Some(store) = app.try_state::<SettingsStore>() {
                        if let Err(error) = store.close() {
                            log::error!("Could not close settings on exit: {error}");
                        }
                    }
                    #[cfg(target_os = "macos")]
                    modules::window_presentation::macos::uninstall();
                    if let Some(state) = app.try_state::<lsp::LspState>() {
                        state.kill_all();
                    }
                    if let Some(state) = app.try_state::<control::ControlState>() {
                        state.shutdown();
                    }
                }
                // macOS delivers "Open With" files here, not as argv (cold and
                // warm start, several at once). Seed the drain-once state and
                // emit; canonicalize so the /tmp -> /private/tmp symlink can't
                // defeat openFileTab's path dedupe against a CLI launch.
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Opened { urls } => {
                    let target = opened_targets(urls);
                    for tty in &target.focus_ttys {
                        focus_tty(app, tty);
                    }
                    if target.files.is_empty() {
                        return;
                    }
                    if let Some(dir) = &target.dir {
                        if let Some(registry) = app.try_state::<workspace::WorkspaceRegistry>() {
                            let _ = registry.authorize(dir);
                        }
                    }
                    let native_owner = {
                        let state = app.state::<Mutex<LaunchInbox>>();
                        let mut inbox = state.lock().unwrap();
                        inbox.opened(&target);
                        inbox.owner == LaunchOwner::Native
                    };
                    if native_owner {
                        let app = app.clone();
                        tauri::async_runtime::spawn_blocking(move || {
                            if let Err(e) = modules::workspace_state::open_pending(&app) {
                                log::warn!("Could not open requested files: {e}");
                            }
                        });
                    }
                    let _ = app.emit("terax:open-file", target.files);
                }
                _ => {}
            }
        });
}

/// Write what is still waiting for its next save. The app may go on after it.
pub(crate) fn save_everything(app: &tauri::AppHandle) {
    let attention = &app.state::<modules::state_stream::StateStream>().attention;
    if let Err(e) = attention.flush() {
        log::error!("{e}");
    }
    let workspace = app.state::<modules::workspace_state::WorkspaceService>();
    if let Err(e) = workspace.flush() {
        log::error!("Could not save the workspace: {e}");
    }
    if let Some(store) = app.try_state::<SettingsStore>() {
        if let Err(e) = store.flush() {
            log::error!("Could not save settings: {e}");
        }
    }
}

#[cfg(all(test, windows))]
#[path = "tests/settings_window.rs"]
mod settings_window_tests;

#[cfg(test)]
mod launch_target_tests {
    use super::{resolve_launch_target, LaunchEntry, LaunchTarget};
    use std::path::PathBuf;

    #[test]
    fn no_entries_resolves_to_empty() {
        assert_eq!(resolve_launch_target(vec![]), LaunchTarget::default());
    }

    #[test]
    fn dir_arg_sets_workspace_and_opens_nothing() {
        let out = resolve_launch_target(vec![LaunchEntry::Dir(PathBuf::from("/home/u/proj"))]);
        assert_eq!(out.dir.as_deref(), Some("/home/u/proj"));
        assert!(out.files.is_empty());
    }

    #[test]
    fn file_arg_opens_file_and_uses_parent_as_workspace() {
        let out = resolve_launch_target(vec![LaunchEntry::File(PathBuf::from(
            "/home/u/proj/main.rs",
        ))]);
        assert_eq!(out.dir.as_deref(), Some("/home/u/proj"));
        assert_eq!(out.files, vec!["/home/u/proj/main.rs".to_string()]);
    }

    #[test]
    fn multiple_files_all_open_and_first_parent_wins() {
        let out = resolve_launch_target(vec![
            LaunchEntry::File(PathBuf::from("/a/one.txt")),
            LaunchEntry::File(PathBuf::from("/b/two.txt")),
        ]);
        assert_eq!(out.dir.as_deref(), Some("/a"));
        assert_eq!(
            out.files,
            vec!["/a/one.txt".to_string(), "/b/two.txt".to_string()]
        );
    }

    #[test]
    fn explicit_dir_takes_precedence_over_file_parent() {
        let out = resolve_launch_target(vec![
            LaunchEntry::Dir(PathBuf::from("/workspace")),
            LaunchEntry::File(PathBuf::from("/other/x.rs")),
        ]);
        assert_eq!(out.dir.as_deref(), Some("/workspace"));
        assert_eq!(out.files, vec!["/other/x.rs".to_string()]);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn unrepresentable_paths_do_not_open_a_different_file() {
        #[cfg(unix)]
        let invalid = {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(vec![0xff])
        };
        #[cfg(windows)]
        let invalid = {
            use std::os::windows::ffi::OsStringExt;
            std::ffi::OsString::from_wide(&[0xd800])
        };
        let path = PathBuf::from("workspace").join(invalid);
        let target = resolve_launch_target(vec![
            LaunchEntry::Dir(path.clone()),
            LaunchEntry::File(path),
            LaunchEntry::File(PathBuf::from("other/valid.txt")),
        ]);
        assert_eq!(target.dir.as_deref(), Some("other"));
        assert_eq!(target.files, ["other/valid.txt"]);
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn non_unicode_arguments_reach_the_resolver_without_panicking() {
        use super::launch_entries;
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(OsStr::from_bytes(b"notes-\xff.txt"));
        std::fs::write(&path, b"x").expect("write file");
        let canonical = std::fs::canonicalize(&path).expect("canonical path");

        let entries = launch_entries(std::iter::once(path.into_os_string()));
        assert_eq!(entries.len(), 1);
        assert!(matches!(&entries[0], LaunchEntry::File(entry) if *entry == canonical));
        assert_eq!(resolve_launch_target(entries), LaunchTarget::default());
    }
}

#[cfg(test)]
mod focus_link_tests {
    use super::{normalize_tty, parse_focus_link};
    use tauri::Url;

    fn focus(raw: &str) -> Option<String> {
        parse_focus_link(&Url::parse(raw).expect("test url parses"))
    }

    #[test]
    fn accepts_absolute_bare_and_encoded_tty_names() {
        assert_eq!(
            focus("terax://focus?tty=/dev/ttys004").as_deref(),
            Some("/dev/ttys004")
        );
        assert_eq!(
            focus("terax://focus?tty=ttys004").as_deref(),
            Some("/dev/ttys004")
        );
        assert_eq!(
            focus("terax://focus?tty=%2Fdev%2Fpts%2F3").as_deref(),
            Some("/dev/pts/3")
        );
    }

    #[test]
    fn ignores_unknown_parameters() {
        assert_eq!(
            focus("terax://focus?pid=42&tty=ttys001&cmd=rm").as_deref(),
            Some("/dev/ttys001")
        );
        assert_eq!(focus("terax://focus?pid=42"), None);
    }

    #[test]
    fn rejects_other_actions_and_shapes() {
        for raw in [
            "terax://run?tty=ttys001",
            "terax://open?tty=ttys001",
            "terax://focus/extra?tty=ttys001",
            "terax://focus/?tty=ttys001",
            "terax://focus/.?tty=ttys001",
            "terax://focus/..?tty=ttys001",
            "terax://focus/%2e?tty=ttys001",
            "terax://focus/a/..?tty=ttys001",
            "terax://user@focus?tty=ttys001",
            "terax://focus:99?tty=ttys001",
            "terax:focus?tty=ttys001",
            "https://focus?tty=ttys001",
        ] {
            assert_eq!(focus(raw), None, "{raw}");
        }
    }

    #[test]
    fn rejects_malformed_or_missing_tty() {
        for raw in [
            "terax://focus",
            "terax://focus?tty=",
            "terax://focus?tty=../etc/passwd",
            "terax://focus?tty=/dev/../etc/ttys1",
            "terax://focus?tty=/dev/disk0",
            "terax://focus?tty=ttys004%00",
        ] {
            assert_eq!(focus(raw), None, "{raw}");
        }
    }

    #[test]
    fn rejects_oversized_links() {
        let raw = format!("terax://focus?tty=ttys001&pad={}", "a".repeat(2048));
        assert_eq!(focus(&raw), None);
    }

    #[test]
    fn normalizes_tty_names() {
        assert_eq!(normalize_tty("ttys012"), Some("/dev/ttys012".into()));
        assert_eq!(normalize_tty("/dev/ttys012"), Some("/dev/ttys012".into()));
        assert_eq!(normalize_tty("/dev/pts/3"), Some("/dev/pts/3".into()));
        assert_eq!(normalize_tty("pts/"), None);
        assert_eq!(normalize_tty("/dev/tty/../x"), None);
        assert_eq!(normalize_tty("/dev/"), None);
        assert_eq!(normalize_tty(&format!("tty{}", "1".repeat(40))), None);
    }
}
