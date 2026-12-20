use super::{guard_environment, AppHandle, Value, WebviewWindow, WindowAction};
use serde_json::json;
use std::io::Read;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::{env, fs};
use tauri::utils::config::{AppDirectoriesOverride, Config, FrontendDist};
use tauri::{Context, LogicalSize, Wry};
use webview2_com::take_pwstr;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment7;
use windows_core::Interface;
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT};
use windows_sys::Win32::System::WindowsProgramming::{GetUserNameW, DRIVE_FIXED};

const IDENTIFIER: &str = "app.crynta.terax.app-lab";

fn local_dir(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
    path.is_absolute()
        && unsafe { GetDriveTypeW(drive.as_ptr()) } == DRIVE_FIXED
        && path.ancestors().all(|dir| {
            fs::symlink_metadata(dir).is_ok_and(|metadata| {
                metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            })
        })
}

fn account() -> Option<String> {
    let mut buffer = [0u16; 257];
    let mut len = buffer.len() as u32;
    if unsafe { GetUserNameW(buffer.as_mut_ptr(), &mut len) } == 0 || len < 2 {
        return None;
    }
    String::from_utf16(buffer.get(..len as usize - 1)?).ok()
}

fn dedicated(home: &Path, name: &str, root: &Path) -> bool {
    matches!(name, "TeraxLab" | "WDAGUtilityAccount")
        && home.is_absolute()
        && home.file_name().is_some_and(|user| user == name)
        && root
            .parent()
            .is_some_and(|parent| parent == home.join("TeraxAppLab"))
        && root
            .file_name()
            .and_then(|id| id.to_str())
            .is_some_and(|id| {
                id.len() == 32
                    && id
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            })
}

fn path(key: &str) -> Option<PathBuf> {
    env::var_os(key).map(PathBuf::from)
}

fn profile() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let root = path("TERAX_BENCH_ROOT")?;
    if !dedicated(&home, &account()?, &root)
        || !local_dir(&root)
        || dirs::cache_dir()? != home.join("AppData/Local")
        || dirs::data_dir()? != home.join("AppData/Roaming")
        || dirs::document_dir()? != home.join("Documents")
        || env::current_dir().ok()? != root.join("project")
        || env::args_os().len() != 1
        || env::var_os("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").is_some()
        || env::var_os("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER").is_some()
    {
        return None;
    }
    for (key, dir) in [
        ("HOME", home.clone()),
        ("USERPROFILE", home.clone()),
        ("LOCALAPPDATA", dirs::cache_dir()?),
        ("APPDATA", dirs::data_dir()?),
        ("TEMP", root.join("tmp")),
        ("TMP", root.join("tmp")),
        ("WEBVIEW2_USER_DATA_FOLDER", root.join("webview2")),
    ] {
        if path(key)? != dir || !local_dir(&dir) {
            return None;
        }
    }
    for name in ["app", "webview2"] {
        let dir = root.join(name);
        if !local_dir(&dir) || fs::read_dir(dir).ok()?.next().is_some() {
            return None;
        }
    }
    for folder in [dirs::cache_dir()?, dirs::data_dir()?] {
        if folder.join(super::PRODUCT_IDENTIFIER).try_exists().ok()? {
            return None;
        }
    }
    if !local_dir(&root.join("project")) || !local_dir(&home.join("Documents")) {
        return None;
    }
    Some(root)
}

fn isolated_build(config: &Config) -> bool {
    config.identifier == IDENTIFIER
        && config.build.dev_url.is_none()
        && matches!(config.build.frontend_dist, Some(FrontendDist::Directory(_)))
        && config.app.windows.len() == 1
        && config.app.windows[0].label == "main"
        && config.app.windows[0].data_directory.is_none()
}

pub(crate) fn isolate(mut context: Context<Wry>) -> Result<Context<Wry>, String> {
    guard_environment(
        &context.config().identifier,
        env::var("TERAX_BENCH_ISOLATED").ok().as_deref(),
    )?;
    if cfg!(debug_assertions) || tauri::is_dev() || !isolated_build(context.config()) {
        return Err("Use the Windows lab release build with embedded assets".into());
    }
    let root = profile().ok_or("Use a fresh lab profile in a disposable Windows VM")?;
    let mut gate = [0];
    if std::io::stdin().read_exact(&mut gate).is_err() || gate != *b"G" {
        return Err("Launch the lab through scripts/app-lab/windows.py".into());
    }
    context.config_mut().app.app_directories_override =
        Some(AppDirectoriesOverride::Root(root.join("app")));
    Ok(context)
}

fn browser(view: tauri::webview::PlatformWebview) -> Option<(u32, String)> {
    let environment = view.environment();
    let profile: ICoreWebView2Environment7 = environment.cast().ok()?;
    let mut folder = Default::default();
    let mut version = Default::default();
    let mut pid = 0;
    unsafe {
        view.controller()
            .CoreWebView2()
            .ok()?
            .BrowserProcessId(&mut pid)
            .ok()?;
        profile.UserDataFolder(&mut folder).ok()?;
    }
    let actual = PathBuf::from(take_pwstr(folder));
    if actual.canonicalize().ok()?
        != path("TERAX_BENCH_ROOT")?
            .join("webview2")
            .canonicalize()
            .ok()?
    {
        return None;
    }
    unsafe { environment.BrowserVersionString(&mut version).ok()? };
    let version = take_pwstr(version);
    (pid > 0 && !version.is_empty()).then_some((pid, version))
}

async fn snapshot(window: &WebviewWindow) -> Result<Value, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    window
        .with_webview(move |webview| {
            let _ = tx.send(browser(webview));
        })
        .map_err(|_| "Cannot inspect the lab webview")?;
    let (pid, version) = rx
        .await
        .ok()
        .flatten()
        .ok_or("Cannot verify the WebView2 profile")?;
    let size = window
        .inner_size()
        .map_err(|_| "Cannot query window dimensions")?;
    let scale = window
        .scale_factor()
        .map_err(|_| "Cannot query window scale")?;
    let focused = window
        .is_focused()
        .map_err(|_| "Cannot query window focus")?;
    let visible = window
        .is_visible()
        .map_err(|_| "Cannot query window visibility")?;
    let minimized = window
        .is_minimized()
        .map_err(|_| "Cannot query window state")?;
    Ok(json!({
        "hostPid": std::process::id(),
        "browserPid": pid,
        "webview2": version,
        "key": focused,
        "visible": visible,
        "minimized": minimized,
        "scale": scale,
        "width": size.width,
        "height": size.height,
    }))
}

pub(super) async fn run(
    _app: AppHandle,
    window: WebviewWindow,
    action: WindowAction,
) -> Result<Value, String> {
    match action {
        WindowAction::Snapshot => snapshot(&window).await,
        WindowAction::SetSize { width, height } if (width, height) == (1200.0, 800.0) => {
            window
                .set_size(LogicalSize::new(width, height))
                .map_err(|_| "Cannot size the lab window")?;
            Ok(json!({ "ok": true }))
        }
        _ => Err("Unsupported Windows lab action".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_product_builds_development_urls_and_custom_webview_storage() {
        let mut config = Config::default();
        config.app.windows.push(Default::default());
        config.build.frontend_dist = Some(FrontendDist::Directory("dist".into()));
        config.identifier = super::super::PRODUCT_IDENTIFIER.to_string();
        assert!(!isolated_build(&config));
        config.identifier = IDENTIFIER.into();
        assert!(isolated_build(&config));
        config.build.dev_url = Some("http://127.0.0.1/".parse().unwrap());
        assert!(!isolated_build(&config));
        config.build.dev_url = None;
        config.app.windows[0].data_directory = Some("shared".into());
        assert!(!isolated_build(&config));
    }

    #[test]
    fn home_alone_does_not_authorize_the_lab() {
        let home = Path::new(r"C:\Users\TeraxLab");
        let root = home.join("TeraxAppLab/0123456789abcdef0123456789abcdef");
        assert!(dedicated(home, "TeraxLab", &root));
        assert!(!dedicated(home, "Personal", &root));
        assert!(!dedicated(
            Path::new(r"C:\Users\Personal"),
            "TeraxLab",
            &root
        ));
        assert!(!dedicated(home, "TeraxLab", &home.join("TeraxAppLab")));
        assert!(!dedicated(home, "TeraxLab", &root.join("extra")));
    }
}
