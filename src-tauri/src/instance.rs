use crate::{LaunchInbox, LaunchOwner, LaunchTarget};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use terax_control_protocol::{
    ControlDescriptor, ControlRequest, ControlResponse, MAX_MESSAGE_BYTES, PROTOCOL_VERSION,
};

const RELEASE: &str = "app.crynta.terax";
const LOCK: &str = ".terax.lock";
pub(crate) const ENDPOINT: &str = "credentials.launch.json";
pub(crate) const METHOD: &str = "app_launch";
const BUSY: &str = "Terax is already open. Quit it first, then start this version.";

static OWNER: AtomicBool = AtomicBool::new(false);

/// Only the copy that holds the lock takes launches from others. A dev build
/// beside the installed app must not.
pub(crate) fn owns_folder() -> bool {
    OWNER.load(Ordering::Acquire)
}

enum Decision {
    // None where the folder cannot be locked, such as on some network homes.
    // The guard must never be the reason Terax does not start.
    Owner(Option<File>),
    Forwarded,
    Busy,
}

// Keep the inode stable across owners. Unlinking even after unlock can split
// contenders between the old and new files.
fn try_claim(dir: &Path) -> io::Result<Option<File>> {
    std::fs::create_dir_all(dir)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }
    let path = dir.join(LOCK);
    let file = match options.open(&path) {
        Ok(file) => file,
        // Reading is enough to lock it. The file may be read-only, or on
        // Windows another program may have it open without sharing writes.
        Err(_) => options.write(false).create(false).open(&path)?,
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn decide(dir: &Path, timeout: Duration, mut handoff: impl FnMut() -> bool) -> Decision {
    let deadline = Instant::now() + timeout;
    loop {
        match try_claim(dir) {
            Ok(None) => {}
            Ok(lock) => return Decision::Owner(lock),
            // Without a lock an answer is the only sign of another copy.
            Err(_) if handoff() => return Decision::Forwarded,
            Err(e) => {
                eprintln!("Terax could not lock its data folder: {e}");
                return Decision::Owner(None);
            }
        }
        if Instant::now() >= deadline {
            return Decision::Busy;
        }
        if handoff() {
            return Decision::Forwarded;
        }
        // A replacement may be spawned before the old process has exited.
        std::thread::sleep(Duration::from_millis(80));
    }
}

// Match Tauri's app_data_dir before any plugin or window initializes. An
// override it cannot resolve gives None, never the default profile by mistake.
fn data_dir(config: &tauri::Config) -> Option<PathBuf> {
    use tauri::utils::config::AppDirectoriesOverride;
    let path = match config.app.app_directories_override.as_ref() {
        Some(AppDirectoriesOverride::Root(path)) => Some(path),
        Some(AppDirectoriesOverride::Directories(paths)) => paths.data.as_ref(),
        None => None,
    };
    match path {
        Some(path) => match path.strip_prefix("$DATA") {
            Ok(rest) => Some(dirs::data_dir()?.join(rest)),
            Err(_) => path.is_absolute().then(|| path.clone()),
        },
        None => Some(dirs::data_dir()?.join(&config.identifier)),
    }
}

fn development(config: &mut tauri::Config) {
    if config.identifier == RELEASE {
        config.identifier.push_str(".dev");
    }
}

pub(crate) fn enter(
    mut context: tauri::Context<tauri::Wry>,
    target: &LaunchTarget,
) -> Option<(Option<File>, tauri::Context<tauri::Wry>)> {
    // `tauri dev` runs beside the installed app, so it keeps its own settings,
    // sessions, keys and control files.
    if cfg!(debug_assertions) {
        development(context.config_mut());
        return Some((None, context));
    }
    let Some(dir) = data_dir(context.config()) else {
        return Some((None, context));
    };
    match decide(&dir, Duration::from_secs(3), launch_attempts(&dir, target)) {
        Decision::Owner(lock) => {
            OWNER.store(lock.is_some(), Ordering::Release);
            return Some((lock, context));
        }
        Decision::Forwarded => {
            #[cfg(target_os = "macos")]
            forward_opened(dir, context);
        }
        Decision::Busy => message(BUSY),
    }
    None
}

fn launch_attempts<'a>(dir: &'a Path, target: &'a LaunchTarget) -> impl FnMut() -> bool + 'a {
    // A lost reply must not turn a retry into a second folder launch.
    let id = crate::control::generate_token().ok();
    move || {
        id.as_deref()
            .is_some_and(|id| send(dir, target, id).unwrap_or(false))
    }
}

fn send(dir: &Path, target: &LaunchTarget, id: &str) -> io::Result<bool> {
    let file = File::open(dir.join(ENDPOINT))?;
    let ticket: ControlDescriptor = serde_json::from_reader(file.take(4096))?;
    let Ok(SocketAddr::V4(address)) = ticket.address.parse() else {
        return Ok(false);
    };
    if *address.ip() != Ipv4Addr::LOCALHOST
        || ticket.protocol != PROTOCOL_VERSION
        || ticket.token.len() != 64
        || !ticket.token.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Ok(false);
    }
    let (client, server) = ticket.token.split_at(32);
    let mut hello = serde_json::to_vec(&ControlRequest {
        id: id.to_owned(),
        protocol: PROTOCOL_VERSION,
        method: METHOD.into(),
        token: client.into(),
        params: serde_json::Value::Null,
        caller: Default::default(),
    })?;
    hello.push(b'\n');
    let mut bytes = serde_json::to_vec(target)?;
    bytes.push(b'\n');
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Ok(false);
    }
    let mut stream = TcpStream::connect_timeout(&address.into(), Duration::from_millis(200))?;
    stream.set_write_timeout(Some(Duration::from_millis(300)))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    // A killed owner's port may have been reused. Require the other half of
    // the private ticket on this connection before sending any paths.
    stream.write_all(&hello)?;
    let mut proof = [0; 32];
    stream.read_exact(&mut proof)?;
    if !crate::control::constant_time_eq(&proof, server.as_bytes()) {
        return Ok(false);
    }
    #[cfg(windows)]
    if ticket.pid != 0 && ticket.pid != u32::MAX {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(ticket.pid);
        }
    }
    stream.write_all(&bytes)?;
    let mut reply = Vec::new();
    BufReader::new(stream)
        .take(4096)
        .read_until(b'\n', &mut reply)?;
    let response: ControlResponse = serde_json::from_slice(&reply)?;
    Ok(response.protocol == PROTOCOL_VERSION && response.id == id && response.ok)
}

pub(crate) fn receive(
    stream: &mut dyn terax_control_protocol::channel::Channel,
    proof: &[u8],
) -> io::Result<LaunchTarget> {
    stream.write_all(proof)?;
    let mut bytes = Vec::new();
    BufReader::new(stream)
        .take(MAX_MESSAGE_BYTES as u64)
        .read_until(b'\n', &mut bytes)?;
    if !bytes.ends_with(b"\n") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn checked_target(target: LaunchTarget) -> Option<LaunchTarget> {
    let paths = target.dir.iter().chain(&target.files);
    if !paths.clone().all(|p| Path::new(p).is_absolute()) {
        return None;
    }
    let checked = crate::resolve_launch_target(crate::launch_entries(paths.map(Into::into)));
    if checked.files != target.files || (target.dir.is_some() && checked.dir != target.dir) {
        return None;
    }
    #[cfg(any(test, target_os = "macos"))]
    let checked = {
        // The receiving process validates its own input, including a focus-only handoff.
        for tty in &target.focus_ttys {
            if crate::normalize_tty(tty).as_ref() != Some(tty) {
                return None;
            }
        }
        LaunchTarget {
            focus_ttys: target.focus_ttys,
            ..checked
        }
    };
    Some(checked)
}

#[cfg(any(test, target_os = "macos"))]
fn dispatch_activation(
    has_directory: bool,
    ttys: &[String],
    raise: impl FnOnce() -> bool,
    acknowledge: impl FnOnce() -> bool,
    mut focus: impl FnMut(&str),
) -> bool {
    // A focus link raises the window itself, only after it finds a pane.
    // A stale link is still a handled request, so acknowledge the sender.
    if (has_directory || ttys.is_empty()) && !raise() {
        return false;
    }
    // The workspace lock needed for focus must not delay a file handoff.
    if !acknowledge() {
        return false;
    }
    for tty in ttys {
        focus(tty);
    }
    true
}

pub(crate) fn activate(app: &tauri::AppHandle, target: LaunchTarget) -> bool {
    let documents = target.dir.is_none();
    let Some(target) = checked_target(target) else {
        return false;
    };
    // A live control thread does not imply the window event loop is responsive.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let handle = app.clone();
    #[cfg(target_os = "macos")]
    let (target, has_directory, focus_ttys) = {
        let mut target = target;
        let has_directory = target.dir.is_some();
        let ttys = std::mem::take(&mut target.focus_ttys);
        (target, has_directory, ttys)
    };
    let deadline = Instant::now() + Duration::from_secs(1);
    if app
        .run_on_main_thread(move || {
            if Instant::now() >= deadline {
                return;
            }
            let raise = || {
                let Some(main) = handle.get_webview_window("main") else {
                    return false;
                };
                #[cfg(target_os = "macos")]
                let _ = handle.show();
                let _ = main.unminimize();
                main.show().is_ok() && main.set_focus().is_ok()
            };
            #[cfg(target_os = "macos")]
            dispatch_activation(
                has_directory,
                &focus_ttys,
                raise,
                || tx.send(()).is_ok(),
                |tty| crate::focus_tty(&handle, tty),
            );
            #[cfg(not(target_os = "macos"))]
            if raise() {
                let _ = tx.send(());
            }
        })
        .is_err()
        || rx.recv_timeout(Duration::from_secs(1)).is_err()
    {
        return false;
    }
    let Some(dir) = &target.dir else { return true };
    if app
        .state::<crate::workspace::WorkspaceRegistry>()
        .authorize(dir)
        .is_err()
    {
        return false;
    }
    let state = app.state::<Mutex<LaunchInbox>>();
    let (native, legacy) = {
        let mut inbox = state.lock().unwrap();
        if documents || inbox.owner == LaunchOwner::Legacy {
            inbox.opened(&target);
        } else {
            inbox.forwarded.push_back(target);
        }
        (
            inbox.owner == LaunchOwner::Native,
            (inbox.owner == LaunchOwner::Legacy).then(|| inbox.pending.files.clone()),
        )
    };
    if native {
        if let Err(e) = crate::modules::workspace_state::open_pending(app) {
            log::warn!("Could not open forwarded launch: {e}");
            return false;
        }
    } else if let Some(files) = legacy {
        let _ = app.emit("terax:open-file", files);
    }
    true
}

#[cfg(target_os = "macos")]
fn forward_opened(dir: PathBuf, mut context: tauri::Context<tauri::Wry>) {
    // LaunchServices sends documents as Apple events during application launch.
    // Drain that first event cycle without creating a webview or loading plugins.
    context.config_mut().app.windows.clear();
    let Ok(mut app) = tauri::Builder::default()
        .enable_macos_default_menu(false)
        .activate_ignoring_other_apps(false)
        .build(context)
    else {
        message(BUSY);
        return;
    };
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    let mut opened = LaunchTarget::default();
    app.run_return(move |app, event| match event {
        tauri::RunEvent::Opened { urls } => {
            let target = crate::opened_targets(urls);
            opened.files.extend(target.files);
            opened.focus_ttys.extend(target.focus_ttys);
        }
        tauri::RunEvent::MainEventsCleared => {
            let target = std::mem::take(&mut opened);
            if (!target.files.is_empty() || !target.focus_ttys.is_empty())
                && !launch_attempts(&dir, &target)()
            {
                message(BUSY);
            }
            app.exit(0);
        }
        _ => {}
    });
}

#[cfg(target_os = "macos")]
fn message(text: &str) {
    use objc2_app_kit::{NSAlert, NSApplication};
    let main = objc2::MainThreadMarker::new().expect("launch on main thread");
    let _app = NSApplication::sharedApplication(main);
    let alert = NSAlert::new(main);
    alert.setMessageText(&objc2_foundation::NSString::from_str(text));
    alert.runModal();
}

#[cfg(windows)]
fn message(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_OK};
    let text: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            windows_sys::w!("Terax"),
            MB_OK,
        );
    }
}

#[cfg(target_os = "linux")]
fn message(text: &str) {
    use gtk::prelude::*;
    if gtk::init().is_ok() {
        let dialog = gtk::MessageDialog::new(
            None::<&gtk::Window>,
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Info,
            gtk::ButtonsType::Ok,
            text,
        );
        dialog.run();
        dialog.close();
    } else {
        eprintln!("{text}");
    }
}

#[cfg(test)]
mod tests;
