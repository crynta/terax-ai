use super::{agent_detect::AgentLink, session, PresentationClass, PtyState};
use portable_pty::{CommandBuilder, PtySize};
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::Duration;
use std::{env, fs};
use tauri::utils::config::{AppDirectoriesOverride, Config, FrontendDist};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT};
use windows_sys::Win32::System::Threading::{
    OpenProcess, WaitForMultipleObjects, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;

#[cfg(feature = "native-vt")]
#[path = "tests/windows_delivery.rs"]
mod delivery;

const OVERLAP_IDS: [u32; 10] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

const PROFILE: &[(&str, &str)] = &[
    ("HOME", "home"),
    ("USERPROFILE", "home"),
    ("APPDATA", "roaming"),
    ("LOCALAPPDATA", "local"),
    ("TEMP", "tmp"),
    ("TMP", "tmp"),
];

fn isolated_config(config: &Config, root: &Path) -> bool {
    let Some(id) = root.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    root.is_absolute()
        && id.len() == 32
        && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && config.identifier == format!("app.crynta.terax.pty-smoke-{id}")
        && config.app.windows.is_empty()
        && config.build.dev_url.is_none()
        && matches!(config.build.frontend_dist, Some(FrontendDist::Directory(_)))
        && config.app.app_directories_override
            == Some(AppDirectoriesOverride::Root(root.join("app")))
}

fn plain_path(path: &Path) -> bool {
    let mut current = PathBuf::new();
    path.is_absolute()
        && path.components().all(|part| {
            current.push(part.as_os_str());
            match part {
                Component::Prefix(prefix) => {
                    let Prefix::Disk(letter) = prefix.kind() else {
                        return false;
                    };
                    let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
                    unsafe { GetDriveTypeW(drive.as_ptr()) == DRIVE_FIXED }
                }
                Component::RootDir => true,
                Component::Normal(_) => fs::symlink_metadata(&current)
                    .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0),
                _ => false,
            }
        })
}

#[derive(Clone)]
struct Fixture {
    root: PathBuf,
    windows: PathBuf,
    node: PathBuf,
    script: PathBuf,
}

impl Fixture {
    fn load(config: &Config) -> Option<Self> {
        let path = |name: &str| env::var_os(name).map(PathBuf::from);
        let root = path("TERAX_SMOKE_ROOT")?;
        if !isolated_config(config, &root) || !plain_path(&root) || env::current_dir().ok()? != root
        {
            return None;
        }
        for dir in ["app", "home", "roaming", "local", "tmp", "webview2"] {
            let folder = root.join(dir);
            if !plain_path(&folder) || fs::read_dir(folder).ok()?.next().is_some() {
                return None;
            }
        }
        for &(name, dir) in PROFILE {
            if path(name)? != root.join(dir) {
                return None;
            }
        }
        if path("WEBVIEW2_USER_DATA_FOLDER")? != root.join("webview2")
            || env::var_os("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").is_some()
            || env::var_os("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER").is_some()
        {
            return None;
        }

        let windows = path("SystemRoot")?;
        let node = path("TERAX_SMOKE_NODE")?;
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?;
        let script = project.join("scripts/pty-smoke/windows-child.mjs");
        if !plain_path(&windows)
            || path("WINDIR")? != windows
            || !plain_path(&node)
            || !node.is_file()
            || !node.file_name()?.to_str()?.eq_ignore_ascii_case("node.exe")
            || !plain_path(&script)
            || !script.is_file()
        {
            return None;
        }
        let executable = node.canonicalize().ok()?;
        if executable.starts_with(project.canonicalize().ok()?)
            || executable.starts_with(root.canonicalize().ok()?)
        {
            return None;
        }
        Some(Self {
            root,
            windows,
            node,
            script,
        })
    }

    fn command(&self, leaf: u32) -> CommandBuilder {
        let mut cmd = CommandBuilder::new(&self.node);
        cmd.env_clear();
        cmd.cwd(&self.root);
        cmd.env("SystemRoot", &self.windows);
        cmd.env("WINDIR", &self.windows);
        for &(name, dir) in PROFILE {
            cmd.env(name, self.root.join(dir));
        }
        cmd.arg("--no-warnings");
        cmd.arg(&self.script);
        cmd.arg(leaf.to_string());
        cmd
    }
}

fn class_name(class: PresentationClass) -> &'static str {
    match class {
        PresentationClass::Focused => "focused",
        PresentationClass::Visible => "visible",
        PresentationClass::Hidden => "hidden",
        PresentationClass::Occluded => "occluded",
    }
}

#[derive(Default)]
struct FramePosts(AtomicUsize);

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SmokeDiagnostics {
    #[serde(flatten)]
    diagnostics: super::PtyDiagnostics,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    classes: HashMap<u32, &'static str>,
    foreign_requests: usize,
}

#[tauri::command(rename = "pty_diagnostics")]
async fn smoke_diagnostics(webview: tauri::Webview) -> Result<SmokeDiagnostics, String> {
    if webview.label() != "main" {
        return Err("Invalid smoke webview".into());
    }
    let diagnostics = super::pty_diagnostics(webview.state());
    let mut classes = HashMap::new();
    // Only the paused ten-child batch needs a trip to the hub thread.
    if diagnostics.sessions.len() == OVERLAP_IDS.len() {
        let (reply, snapshot) = tokio::sync::oneshot::channel();
        webview
            .state::<PtyState>()
            .hub
            .submit(super::Command::SmokePresentation {
                label: Arc::from(webview.label()),
                ids: OVERLAP_IDS,
                reply,
            });
        let snapshot = tokio::time::timeout(Duration::from_secs(2), snapshot)
            .await
            .map_err(|_| "Smoke presentation snapshot timed out")?
            .map_err(|_| "Smoke presentation snapshot unavailable")?;
        for row in &diagnostics.sessions {
            let &(current, delivered) = snapshot
                .get(&row.id)
                .ok_or("Missing attached smoke terminal")?;
            if delivered != Some(current) {
                return Err("Smoke delivery did not use the reported class".into());
            }
            classes.insert(row.id, class_name(current));
        }
    }
    Ok(SmokeDiagnostics {
        diagnostics,
        classes,
        foreign_requests: webview.state::<FramePosts>().0.load(Ordering::Relaxed),
    })
}

#[derive(serde::Serialize)]
struct Opened {
    id: u32,
    pane: u32,
    class: &'static str,
}

#[derive(Default)]
struct Children(Mutex<Vec<(OwnedHandle, Opened)>>);

fn child_handle(pid: u32) -> Result<OwnedHandle, String> {
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return Err("Could not observe the smoke child".into());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn wait_children(processes: Vec<OwnedHandle>, timeout: u32) -> Result<usize, String> {
    if processes.is_empty() {
        return Err("Missing smoke children".into());
    }
    let handles: Vec<_> = processes.iter().map(AsRawHandle::as_raw_handle).collect();
    let result =
        unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 1, timeout) };
    if result != WAIT_OBJECT_0 {
        return Err("Smoke children did not exit after close".into());
    }
    Ok(handles.len())
}

#[tauri::command]
async fn smoke_wait_children(children: tauri::State<'_, Children>) -> Result<Vec<Opened>, String> {
    let (processes, opened) = std::mem::take(&mut *children.0.lock().unwrap())
        .into_iter()
        .unzip();
    tauri::async_runtime::spawn_blocking(move || wait_children(processes, 5000))
        .await
        .map_err(|_| "Could not wait for smoke children".to_string())??;
    Ok(opened)
}

#[test]
fn distinguishes_a_live_process_from_a_reaped_child() {
    let live = child_handle(std::process::id()).unwrap();
    assert!(wait_children(vec![live], 0).is_err());
    let mut child = std::process::Command::new(env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let handle = child_handle(child.id()).unwrap();
    assert!(child.wait().unwrap().success());
    drop(child);
    assert_eq!(wait_children(vec![handle], 0), Ok(1));
}

#[tauri::command(rename = "pty_open")]
async fn smoke_open(
    webview: tauri::Webview,
    cols: u16,
    rows: u16,
    pane_id: u32,
    presentation: PresentationClass,
) -> Result<u32, String> {
    if webview.label() != "main" || (cols, rows) != (100, 30) || !(1..=15).contains(&pane_id) {
        return Err("Invalid smoke terminal".into());
    }
    let fixture = webview.state::<Fixture>().inner().clone();
    let state = webview.state::<PtyState>();
    let id = state.next_id.fetch_add(1, Ordering::Relaxed);
    if id > 15 {
        return Err("Too many smoke terminals".into());
    }
    let app = webview.app_handle().clone();
    let owner: Arc<str> = Arc::from(webview.label());
    state.begin_open(id, owner.clone(), Some(pane_id), || {
        app.get_webview_window(&owner).is_some()
    })?;
    let registrar = app.clone();
    let mut host = session::Host {
        id,
        owner,
        hub: state.hub.clone(),
        class: presentation,
        title: Box::new(|_| {}),
        signal: Arc::new(|_| {}),
        notify: Arc::new(|_| {}),
        pane_id: Some(pane_id),
        link: AgentLink::new(),
        close_agent: None,
        commit_open: None,
        reap: Box::new(move || {
            if let Some(session) = app.try_state::<PtyState>().and_then(|state| state.take(id)) {
                session::drop_session(session);
            }
        }),
        colors: None,
        #[cfg(feature = "native-vt")]
        native: None,
    };
    // This is the class submitted to Register. Later presentation reports can change it.
    let class = class_name(host.class);
    host.commit_open = Some(Box::new(move |session| {
        let process = child_handle(session.shell_pid)?;
        let pane = session.pane_id.ok_or("Missing smoke pane")?;
        let children = registrar.state::<Children>();
        registrar.state::<PtyState>().finish_open(id, session, || {
            children
                .0
                .lock()
                .unwrap()
                .push((process, Opened { id, pane, class }));
        })
    }));
    let size = PtySize {
        cols,
        rows,
        ..PtySize::default()
    };
    let opened = tauri::async_runtime::spawn_blocking(move || {
        session::spawn_with(host, size, || Ok(fixture.command(pane_id)))
    })
    .await;
    state.cancel_open(id);
    match opened {
        Ok(Ok(_)) => Ok(id),
        _ => Err("Could not start the smoke terminal".into()),
    }
}

#[test]
#[ignore = "requires the isolated Windows PTY smoke runner"]
fn webview_transport() {
    assert!(
        env::var_os("TERAX_SMOKE_ROOT").is_some() && !tauri::is_dev(),
        "Expected an isolated build with embedded assets"
    );
    let mut gate = [0];
    std::io::stdin()
        .read_exact(&mut gate)
        .expect("Missing runner signal");
    assert!(gate == *b"G", "Invalid runner signal");
    let context = crate::app_context();
    let fixture =
        Fixture::load(context.config()).expect("Expected an isolated Windows smoke profile");
    let data = fixture.root.join("webview2");
    let port: std::num::NonZeroU16 = env::var("TERAX_SMOKE_PORT").unwrap().parse().unwrap();
    let frame = format!("http://127.0.0.1:{port}");
    let app = tauri::Builder::default()
        .any_thread()
        .manage(fixture)
        .manage(Children::default())
        .manage(PtyState::default())
        .manage(FramePosts::default())
        .register_asynchronous_uri_scheme_protocol("terax-pty", move |ctx, request, responder| {
            if request.method() == tauri::http::Method::POST
                && request.uri().path() == "/ack"
                && request
                    .headers()
                    .get(tauri::http::header::ORIGIN)
                    .is_some_and(|origin| origin.as_bytes() == frame.as_bytes())
            {
                ctx.app_handle()
                    .state::<FramePosts>()
                    .0
                    .fetch_add(1, Ordering::Relaxed);
            }
            super::stream_protocol(ctx, request, responder);
        })
        .invoke_handler(tauri::generate_handler![
            smoke_open,
            smoke_wait_children,
            super::pty_stream_open,
            smoke_diagnostics,
            super::pty_close,
            super::pty_close_all,
            super::pty_set_presentation,
            super::pty_resize,
            super::pty_write,
        ])
        .on_page_load(|webview, page| {
            if matches!(page.event(), tauri::webview::PageLoadEvent::Started) {
                webview.state::<PtyState>().reset_webview(webview.label());
            }
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                window.state::<PtyState>().destroy_webview(window.label());
            }
        })
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Terax PTY Smoke")
                .inner_size(900.0, 600.0)
                .visible(true)
                .data_directory(data)
                .build()
                .map_err(|_| "Could not create the isolated webview")?;
            Ok(())
        })
        .build(context)
        .unwrap_or_else(|_| panic!("Could not build the smoke host"));
    assert_eq!(app.run_return(|_, _| {}), 0);
}

#[test]
fn rejects_default_and_mismatched_profiles() {
    let root = Path::new(r"C:\lab\0123456789abcdef0123456789abcdef");
    let mut config = Config::default();
    assert!(!isolated_config(&config, root));
    config.build.frontend_dist = Some(FrontendDist::Directory(root.join("dist")));
    config.app.app_directories_override = Some(AppDirectoriesOverride::Root(root.join("app")));
    config.identifier = "app.crynta.terax".into();
    assert!(!isolated_config(&config, root));
    config.identifier = "app.crynta.terax.pty-smoke-0123456789abcdef0123456789abcdef".into();
    assert!(isolated_config(&config, root));
    config.app.windows.push(Default::default());
    assert!(!isolated_config(&config, root));
    config.app.windows.clear();
    config.build.dev_url = Some("http://127.0.0.1/".parse().unwrap());
    assert!(!isolated_config(&config, root));
    config.build.dev_url = None;
    config.app.app_directories_override = Some(AppDirectoriesOverride::Root(root.join("home")));
    assert!(!isolated_config(&config, root));
}
