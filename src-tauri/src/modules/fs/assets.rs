use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tauri::http::{Request, Response};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

use super::file::{read_editor_snapshot, EditorFileVersion};
use crate::modules::workspace::{resolve_path, WorkspaceEnv, WorkspaceRegistry};

const MAX_PINNED_PDF_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
struct Grant {
    owner: String,
    root: PathBuf,
    directory: bool,
    workspace: WorkspaceEnv,
    icon: Option<Arc<Mutex<File>>>,
    pdf: Option<Arc<[u8]>>,
}

#[derive(Default)]
pub struct AssetGrants(Mutex<GrantState>);

#[derive(Default)]
struct GrantState {
    grants: HashMap<String, Grant>,
    generations: HashMap<String, u64>,
}

impl AssetGrants {
    pub fn revoke_owner(&self, owner: &str) {
        let mut state = self.0.lock().unwrap();
        *state.generations.entry(owner.into()).or_default() += 1;
        state.grants.retain(|_, grant| grant.owner != owner);
    }

    pub(in crate::modules) fn generation(&self, owner: &str) -> u64 {
        *self.0.lock().unwrap().generations.get(owner).unwrap_or(&0)
    }

    fn grant(
        &self,
        owner: String,
        path: &str,
        workspace: WorkspaceEnv,
        generation: u64,
        pdf_version: Option<EditorFileVersion>,
    ) -> Result<String, String> {
        let root =
            std::fs::canonicalize(resolve_path(path, &workspace)).map_err(|e| e.to_string())?;
        let directory = root.is_dir();
        if directory {
            super::read_policy::readable(&root)?;
        }
        if !directory && media_type(&root).is_none() {
            return Err("only media files can be granted".into());
        }
        let mut grant = Grant {
            owner,
            root,
            directory,
            workspace,
            icon: None,
            pdf: None,
        };
        if let Some(version) = pdf_version {
            if directory || media_type(&grant.root) != Some("application/pdf") {
                return Err("a PDF version requires a PDF file".into());
            }
            let (file, _, _) = open_asset(&grant.root, &grant)?;
            grant.pdf = Some(read_editor_snapshot(file, version)?.into());
        }
        self.insert(grant, generation)
    }

    pub(in crate::modules) fn grant_icon(
        &self,
        registry: &WorkspaceRegistry,
        root: PathBuf,
        generation: u64,
    ) -> Option<(String, String)> {
        if !registry.is_authorized(&root) || !media_type(&root)?.starts_with("image/") {
            return None;
        }
        super::read_policy::readable(&root).ok()?;
        let file = open_icon(&root)?;
        check_icon(&file, &root, registry).ok()?;
        let path = super::to_canon(&root);
        let token = self
            .insert(
                Grant {
                    owner: "main".into(),
                    root,
                    directory: false,
                    workspace: WorkspaceEnv::Local,
                    icon: Some(Arc::new(Mutex::new(file))),
                    pdf: None,
                },
                generation,
            )
            .ok()?;
        Some((path, token))
    }

    fn insert(&self, grant: Grant, generation: u64) -> Result<String, String> {
        let mut state = self.0.lock().unwrap();
        if *state.generations.get(&grant.owner).unwrap_or(&0) != generation {
            return Err("media view was unloaded".into());
        }
        let grants = &mut state.grants;
        if grants.len() >= 1024
            || (grant.icon.is_some() && grants.values().filter(|g| g.icon.is_some()).count() >= 64)
        {
            return Err("too many active media grants".into());
        }
        if let Some(pdf) = &grant.pdf {
            let pinned: usize = grants
                .values()
                .filter_map(|g| g.pdf.as_ref())
                .map(|p| p.len())
                .sum();
            if pinned + pdf.len() > MAX_PINNED_PDF_BYTES {
                return Err("too many open PDF previews".into());
            }
        }
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
        let token = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        grants.insert(token.clone(), grant);
        Ok(token)
    }
}

#[tauri::command]
#[specta::specta]
pub async fn asset_grant(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    path: String,
    workspace: Option<WorkspaceEnv>,
    pdf_version: Option<EditorFileVersion>,
) -> Result<String, String> {
    let owner = webview.label().to_owned();
    let generation = app.state::<AssetGrants>().generation(&owner);
    super::blocking(move || {
        app.state::<AssetGrants>().grant(
            owner,
            &path,
            WorkspaceEnv::from_option(workspace),
            generation,
            pdf_version,
        )
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub fn asset_revoke(state: tauri::State<AssetGrants>, webview: tauri::Webview, token: String) {
    let mut state = state.0.lock().unwrap();
    let grants = &mut state.grants;
    if grants
        .get(&token)
        .is_some_and(|grant| grant.owner == webview.label())
    {
        grants.remove(&token);
    }
}

pub fn serve<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    let owner = context.webview_label().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let response = respond_for_workspace(
            &app.state::<AssetGrants>(),
            &app.state::<WorkspaceRegistry>(),
            &owner,
            &request,
        )
        .unwrap_or_else(|_| response(403, "text/plain", Vec::new()));
        responder.respond(response);
    });
}

fn response(status: u16, mime: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    let mut response = Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .header("Referrer-Policy", "no-referrer");
    // WebKit shows a sandboxed PDF as an empty page. Its type is fixed above,
    // so a PDF is never read as a page that could run a script.
    if mime != "application/pdf" {
        response = response.header(
            "Content-Security-Policy",
            "sandbox; default-src 'none'; style-src 'unsafe-inline'",
        );
    }
    response.body(body).expect("static asset response")
}

fn respond_for_workspace(
    grants: &AssetGrants,
    registry: &WorkspaceRegistry,
    owner: &str,
    request: &Request<Vec<u8>>,
) -> Result<Response<Vec<u8>>, String> {
    if request.method() != "GET" && request.method() != "HEAD" {
        return Err("unsupported method".into());
    }
    let token = request
        .uri()
        .query()
        .and_then(|query| query.strip_prefix("token="))
        .ok_or("missing grant")?;
    let grant = grants
        .0
        .lock()
        .unwrap()
        .grants
        .get(token)
        .filter(|grant| grant.owner == owner)
        .cloned()
        .ok_or("invalid grant")?;
    let path = percent_encoding::percent_decode_str(
        request
            .uri()
            .path()
            .strip_prefix('/')
            .ok_or("invalid path")?,
    )
    .decode_utf8()
    .map_err(|e| e.to_string())?;
    if let Some(icon) = &grant.icon {
        // Never resolve an automatic image request again. A rename or a
        // replacement cannot transfer this grant to another object.
        if path != super::to_canon(&grant.root) {
            return Err("outside icon grant".into());
        }
        let mut file = icon.lock().map_err(|_| "icon unavailable")?;
        let size = check_icon(&file, &grant.root, registry)?;
        return serve_file(&mut *file, &grant.root, request, size);
    }
    let path =
        std::fs::canonicalize(resolve_path(&path, &grant.workspace)).map_err(|e| e.to_string())?;
    if grant.directory {
        super::read_policy::readable(&path)?;
    }
    if !within(&path, &grant) {
        return Err("outside media grant".into());
    }
    let (mut file, actual, size) = open_asset(&path, &grant)?;
    if let Some(pdf) = &grant.pdf {
        // Every range must come from the same verified bytes.
        return serve_file(
            &mut Cursor::new(pdf.as_ref()),
            &actual,
            request,
            pdf.len() as u64,
        );
    }
    serve_file(&mut file, &actual, request, size)
}

fn open_asset(path: &Path, grant: &Grant) -> Result<(File, PathBuf, u64), String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let actual = opened_path(&file)?;
    if grant.directory {
        super::read_policy::readable(&actual)?;
    }
    if !within(&actual, grant) {
        return Err("opened asset escaped its grant".into());
    }
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("asset is not a regular file".into());
    }
    Ok((file, actual, meta.len()))
}

fn open_icon(path: &Path) -> Option<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path)
            .ok()
    }
    #[cfg(windows)]
    {
        super::local_file::open_icon(&super::to_canon(path)).ok()
    }
}

#[cfg(windows)]
pub(in crate::modules) fn local_icon_metadata(path: &Path) -> Option<std::fs::Metadata> {
    // Inspect only this handle. A second path lookup could follow a new junction.
    let path = super::to_canon(path);
    let file = super::local_file::open(&path, &WorkspaceEnv::Local).ok()?;
    if super::local_file::canonicalize(&file).ok()? != path {
        return None;
    }
    file.metadata().ok()
}

pub(in crate::modules) fn valid_icon(meta: &std::fs::Metadata) -> bool {
    meta.is_file() && (1..=1024 * 1024).contains(&meta.len())
}

fn check_icon(file: &File, expected: &Path, registry: &WorkspaceRegistry) -> Result<u64, String> {
    let actual = opened_path(file)?;
    super::read_policy::readable(&actual)?;
    if super::to_canon(actual) != super::to_canon(expected) || !registry.is_authorized(expected) {
        return Err("opened icon escaped its grant".into());
    }
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !valid_icon(&meta) {
        return Err("invalid icon file".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err("linked icon".into());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the file outlives the call and info is writable.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
            || info.nNumberOfLinks != 1
        {
            return Err("linked icon".into());
        }
    }
    Ok(meta.len())
}

fn serve_file(
    file: &mut (impl Read + Seek),
    actual: &Path,
    request: &Request<Vec<u8>>,
    size: u64,
) -> Result<Response<Vec<u8>>, String> {
    let mime = media_type(actual).ok_or("script-capable documents are not media")?;
    let range = request
        .headers()
        .get("Range")
        .map(|value| {
            let ranges =
                http_range::HttpRange::parse(value.to_str().map_err(|e| e.to_string())?, size)
                    .map_err(|_| "invalid media range".to_string())?;
            if ranges.len() != 1 {
                return Err("one media range is required".into());
            }
            Ok::<_, String>((ranges[0].start, ranges[0].length.min(1024 * 1024)))
        })
        .transpose()?;
    let (start, length) = range.unwrap_or((0, size));
    let mut body = Vec::new();
    if request.method() != "HEAD" {
        file.seek(SeekFrom::Start(start))
            .map_err(|e| e.to_string())?;
        file.take(length)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
    }
    let mut result = response(if range.is_some() { 206 } else { 200 }, mime, body);
    result
        .headers_mut()
        .insert("Accept-Ranges", "bytes".parse().unwrap());
    result
        .headers_mut()
        .insert("Content-Length", length.to_string().parse().unwrap());
    if range.is_some() {
        result.headers_mut().insert(
            "Content-Range",
            format!("bytes {start}-{}/{size}", start + length - 1)
                .parse()
                .unwrap(),
        );
    }
    Ok(result)
}

fn within(path: &Path, grant: &Grant) -> bool {
    #[cfg(unix)]
    {
        path == grant.root || (grant.directory && path.starts_with(&grant.root))
    }
    #[cfg(windows)]
    {
        if path.to_str().is_none() || grant.root.to_str().is_none() {
            return false;
        }
        let path = super::to_canon(path);
        let root = super::to_canon(&grant.root);
        path == root || (grant.directory && Path::new(&path).starts_with(root))
    }
}

fn media_type(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "bmp" => "image/bmp",
            "ico" => "image/x-icon",
            "svg" => "image/svg+xml",
            "mp4" => "video/mp4",
            "webm" => "video/webm",
            "mov" => "video/quicktime",
            "ogg" => "video/ogg",
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "flac" => "audio/flac",
            "aac" => "audio/aac",
            "m4a" => "audio/mp4",
            "pdf" => "application/pdf",
            _ => return None,
        },
    )
}

fn opened_path(file: &File) -> Result<PathBuf, String> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;
        let mut buffer = [0u8; libc::PATH_MAX as usize];
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) } == -1 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let end = buffer
            .iter()
            .position(|&byte| byte == 0)
            .ok_or("invalid path")?;
        Ok(PathBuf::from(std::ffi::OsStr::from_bytes(&buffer[..end])))
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(|e| e.to_string())
    }
    #[cfg(windows)]
    {
        super::local_file::canonicalize(file).map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(path: &Path, token: &str) -> Request<Vec<u8>> {
        let encoded = percent_encoding::utf8_percent_encode(
            &super::super::to_canon(path),
            percent_encoding::NON_ALPHANUMERIC,
        )
        .to_string();
        Request::builder()
            .uri(format!("https://asset.localhost/{encoded}?token={token}"))
            .body(Vec::new())
            .unwrap()
    }

    fn respond(
        grants: &AssetGrants,
        owner: &str,
        request: &Request<Vec<u8>>,
    ) -> Result<Response<Vec<u8>>, String> {
        respond_for_workspace(grants, &WorkspaceRegistry::default(), owner, request)
    }

    #[test]
    fn icon_grants_pin_one_file_and_recheck_size_owner_and_workspace() {
        let temp = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let registry = WorkspaceRegistry::default();
        let parent = registry.authorize(other.path()).unwrap();
        let root = registry.authorize_derived(temp.path(), &parent).unwrap();
        let image = root.join("icon.png");
        let sibling = root.join("logo.png");
        std::fs::write(&image, b"initial").unwrap();
        std::fs::write(&sibling, b"sibling").unwrap();
        let grants = AssetGrants::default();
        let (path, token) = grants.grant_icon(&registry, image.clone(), 0).unwrap();
        assert_eq!(path, super::super::to_canon(&image));
        let read = |owner: &str, path: &Path| {
            respond_for_workspace(&grants, &registry, owner, &request(path, &token))
        };
        assert!(read("other", &image).is_err());
        assert!(read("main", &sibling).is_err());
        std::thread::scope(|scope| {
            let other = scope.spawn(|| read("main", &image).unwrap());
            assert_eq!(read("main", &image).unwrap().body(), b"initial");
            assert_eq!(other.join().unwrap().body(), b"initial");
        });
        std::fs::File::create(&image)
            .unwrap()
            .set_len(1024 * 1024 + 1)
            .unwrap();
        assert!(read("main", &image).is_err());
        std::fs::write(&image, b"initial").unwrap();
        std::fs::rename(&image, root.join("moved.png")).unwrap();
        std::fs::write(&image, b"replacement").unwrap();
        assert!(read("main", &image).is_err());
        let (_, new) = grants.grant_icon(&registry, image.clone(), 0).unwrap();
        assert!(registry.revoke_derived(&root));
        assert!(respond_for_workspace(&grants, &registry, "main", &request(&image, &new)).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn icon_read_handle_refuses_a_junction_inserted_after_discovery() {
        use std::os::windows::process::CommandExt;
        let temp = tempfile::tempdir().unwrap();
        // The folder for temporary files can have a shortened name.
        let root = crate::modules::git::utils::plain_path(&temp.path().canonicalize().unwrap());
        let public = root.join("public");
        let target = root.join("moved");
        let icon = public.join("favicon.ico");
        std::fs::create_dir(&public).unwrap();
        std::fs::write(&icon, b"fixture").unwrap();
        assert!(local_icon_metadata(&icon).unwrap().is_file());
        let mut data = Vec::new();
        open_icon(&icon).unwrap().read_to_end(&mut data).unwrap();
        assert_eq!(data, b"fixture");
        std::fs::rename(&public, &target).unwrap();
        for path in [&public, &target] {
            assert!(!path.to_str().unwrap().contains(['%', '"', '\r', '\n']));
        }
        let status = std::process::Command::new("cmd.exe")
            .args(["/D", "/V:OFF", "/C"])
            .raw_arg(format!(
                "mklink /J \"{}\" \"{}\"",
                public.display(),
                target.display()
            ))
            .status()
            .unwrap();
        assert!(status.success());
        // The open itself must refuse traversal, before any post-open checks.
        assert!(open_icon(&icon).is_none());
        assert!(local_icon_metadata(&icon).is_none());
        std::fs::remove_dir(public).unwrap();
    }

    #[test]
    fn icon_grants_reject_protected_paths_links_and_expired_pages() {
        let temp = tempfile::tempdir().unwrap();
        let registry = WorkspaceRegistry::default();
        let root = registry.authorize(temp.path()).unwrap();
        let grants = AssetGrants::default();
        let private = root.join(".ssh");
        std::fs::create_dir(&private).unwrap();
        let secret = private.join("icon.png");
        std::fs::write(&secret, b"fixture").unwrap();
        assert!(grants.grant_icon(&registry, secret.clone(), 0).is_none());
        let alias = root.join("logo.png");
        std::fs::hard_link(&secret, &alias).unwrap();
        assert!(grants.grant_icon(&registry, alias, 0).is_none());
        #[cfg(unix)]
        {
            let link = root.join("public");
            std::os::unix::fs::symlink(&private, &link).unwrap();
            assert!(grants
                .grant_icon(&registry, link.join("icon.png"), 0)
                .is_none());
        }
        let image = root.join("icon.png");
        std::fs::write(&image, b"ok").unwrap();
        grants.revoke_owner("main");
        assert!(grants.grant_icon(&registry, image, 0).is_none());
        assert!(grants.0.lock().unwrap().grants.is_empty());
    }

    #[test]
    fn revocation_invalidates_queued_grants_but_allows_the_new_page() {
        let dir = tempfile::tempdir().unwrap();
        let grants = AssetGrants::default();
        let path = super::super::to_canon(dir.path());
        let queued = grants.generation("main");
        grants.revoke_owner("main");
        assert!(grants
            .grant("main".into(), &path, WorkspaceEnv::Local, queued, None)
            .is_err());
        assert!(grants.0.lock().unwrap().grants.is_empty());
        assert!(grants
            .grant(
                "main".into(),
                &path,
                WorkspaceEnv::Local,
                grants.generation("main"),
                None,
            )
            .is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn byte_distinct_siblings_are_not_inside_a_media_grant() {
        use std::os::unix::ffi::OsStrExt;
        let grant = Grant {
            owner: "main".into(),
            root: PathBuf::from("/repo�"),
            directory: true,
            workspace: WorkspaceEnv::Local,
            icon: None,
            pdf: None,
        };
        assert!(!within(
            Path::new(std::ffi::OsStr::from_bytes(b"/repo\xff/private.png")),
            &grant
        ));
        assert!(within(Path::new("/repo�/safe.png"), &grant));
    }

    #[test]
    fn automatic_images_cannot_read_protected_canonical_paths() {
        let dir = tempfile::tempdir().unwrap();
        let protected = dir.path().join(".git");
        std::fs::create_dir(&protected).unwrap();
        let image = protected.join("secret.svg");
        std::fs::write(&image, "SYNTHETIC_PRIVATE_MEDIA").unwrap();
        let grants = AssetGrants::default();
        let token = grants
            .grant(
                "main".into(),
                &super::super::to_canon(dir.path()),
                WorkspaceEnv::Local,
                0,
                None,
            )
            .unwrap();
        assert!(respond(&grants, "main", &request(&image, &token)).is_err());
        #[cfg(unix)]
        {
            let link = dir.path().join("innocent.svg");
            std::os::unix::fs::symlink(&image, &link).unwrap();
            assert!(respond(&grants, "main", &request(&link, &token)).is_err());
        }
        // Explicitly selected media retains the user's direct file grant.
        let direct = grants
            .grant(
                "main".into(),
                &super::super::to_canon(&image),
                WorkspaceEnv::Local,
                0,
                None,
            )
            .unwrap();
        assert!(respond(&grants, "main", &request(&image, &direct)).is_ok());
    }

    #[test]
    fn asset_documents_and_ungranted_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let image = dir.path().join("safe.png");
        let html = dir.path().join("demo.html");
        let secret = outside.path().join("private.png");
        for path in [&image, &html, &secret] {
            std::fs::write(path, "SYNTHETIC_FIXTURE").unwrap();
        }
        let grants = AssetGrants::default();
        let token = grants
            .grant(
                "main".into(),
                &super::super::to_canon(dir.path()),
                WorkspaceEnv::Local,
                0,
                None,
            )
            .unwrap();
        assert!(respond(&grants, "main", &request(&html, &token)).is_err());
        assert!(respond(&grants, "main", &request(&secret, &token)).is_err());
        assert!(respond(&grants, "main", &request(&image, "unknown")).is_err());
        assert!(respond(&grants, "other", &request(&image, &token)).is_err());
        let result = respond(&grants, "main", &request(&image, &token)).unwrap();
        assert_eq!(result.body(), b"SYNTHETIC_FIXTURE");
        assert_eq!(result.headers()["Content-Type"], "image/png");
        assert!(result.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap()
            .contains("sandbox"));
        grants.revoke_owner("main");
        assert!(respond(&grants, "main", &request(&image, &token)).is_err());
    }

    #[test]
    fn versioned_pdf_ranges_serve_only_the_snapshot_the_editor_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.pdf");
        let grants = AssetGrants::default();
        let original = b"%PDF-1.7\n1 0 obj << >> endobj\n%%EOF\n";
        let replacement = b"%PDF-1.4\n1 0 obj << >> endobj\n%%EOF\n";
        let grant = || {
            grants.grant(
                "main".into(),
                &super::super::to_canon(&path),
                WorkspaceEnv::Local,
                0,
                Some(super::super::file::content_version(original)),
            )
        };
        std::fs::write(&path, replacement).unwrap();
        assert!(grant().is_err());
        std::fs::write(&path, original).unwrap();
        let token = grant().unwrap();
        std::fs::write(&path, replacement).unwrap();
        let mut req = request(&path, &token);
        assert!(respond(&grants, "other", &req).is_err());
        assert_eq!(respond(&grants, "main", &req).unwrap().body(), original);
        req.headers_mut()
            .insert("Range", "bytes=5-7".parse().unwrap());
        let range = respond(&grants, "main", &req).unwrap();
        assert_eq!(range.status(), 206);
        assert_eq!(range.body(), b"1.7");
        grants.revoke_owner("main");
        assert!(respond(&grants, "main", &req).is_err());
    }

    #[test]
    fn a_pdf_is_not_sandboxed_and_never_read_as_a_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.PDF");
        std::fs::write(&path, "<html><script>test()</script></html>").unwrap();
        let grants = AssetGrants::default();
        let token = grants
            .grant(
                "main".into(),
                &super::super::to_canon(&path),
                WorkspaceEnv::Local,
                0,
                None,
            )
            .unwrap();
        let response = respond(&grants, "main", &request(&path, &token)).unwrap();
        assert!(!response.headers().contains_key("Content-Security-Policy"));
        assert_eq!(response.headers()["Content-Type"], "application/pdf");
        assert_eq!(response.headers()["X-Content-Type-Options"], "nosniff");
    }

    #[test]
    fn media_ranges_and_script_disabled_svg_remain_available() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graphic.svg");
        std::fs::write(&path, "<svg><script>test()</script></svg>").unwrap();
        let grants = AssetGrants::default();
        let token = grants
            .grant(
                "main".into(),
                &super::super::to_canon(&path),
                WorkspaceEnv::Local,
                0,
                None,
            )
            .unwrap();
        let mut request = request(&path, &token);
        request
            .headers_mut()
            .insert("Range", "bytes=0-4".parse().unwrap());
        let response = respond(&grants, "main", &request).unwrap();
        assert_eq!(response.status(), 206);
        assert_eq!(response.body(), b"<svg>");
        assert_eq!(
            response.headers()["Content-Security-Policy"],
            "sandbox; default-src 'none'; style-src 'unsafe-inline'"
        );
    }
}
