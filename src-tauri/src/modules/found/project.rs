use super::*;
use std::cell::{OnceCell, RefCell};
use std::io::Read;

pub(super) fn small(path: &Path, max: u64) -> Option<Vec<u8>> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(max)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

fn line(p: &Path) -> Option<String> {
    Some(
        String::from_utf8(small(p, 4096)?)
            .ok()?
            .trim_end()
            .to_owned(),
    )
}

fn checkout(path: &Path) -> Option<(PathBuf, PathBuf, PathBuf)> {
    let root = path.ancestors().find(|p| p.join(".git").exists())?;
    let marker = root.join(".git");
    let meta = marker.symlink_metadata().ok()?;
    let git = if meta.is_dir() {
        marker
    } else {
        root.join(line(&marker)?.strip_prefix("gitdir: ")?)
            .canonicalize()
            .ok()?
    };
    let common = match line(&git.join("commondir")) {
        Some(relative) => git.join(relative).canonicalize().ok()?,
        None => git.canonicalize().ok()?,
    };
    Some((root.to_owned(), git, common))
}

/// The main checkout of the repository around a folder, also for a linked worktree.
pub(crate) fn repository(cwd: &str) -> Option<String> {
    let path = Path::new(cwd).canonicalize().ok()?;
    let (root, _, common) = checkout(&path)?;
    let main = common.parent().filter(|_| common.ends_with(".git"));
    Some(super::super::fs::to_canon(main.unwrap_or(&root)))
}

#[derive(Serialize, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
pub(super) struct Checkout {
    path: String,
    branch: Option<String>,
    is_main: bool,
}

#[derive(Clone)]
pub(super) struct Location {
    pub root: String,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    cwd: String,
}

pub(super) fn icon(root: &Path) -> Option<PathBuf> {
    const CANDIDATES: &[&str] = &[
        "favicon.ico",
        "public/favicon.ico",
        "app/favicon.ico",
        "src/app/favicon.ico",
        "public/favicon.png",
        "public/favicon.svg",
        "src-tauri/icons/icon.png",
        "assets/icon.png",
        "icon.png",
        "logo.png",
        "logo.svg",
        "public/logo.svg",
    ];
    CANDIDATES.iter().find_map(|file| {
        let mut path = root.to_path_buf();
        let mut parts = file.split('/');
        let leaf = parts.next_back()?;
        for part in parts {
            path.push(part);
            #[cfg(unix)]
            if !path.symlink_metadata().ok()?.is_dir() {
                return None;
            }
        }
        path.push(leaf);
        #[cfg(unix)]
        let meta = path.symlink_metadata().ok()?;
        #[cfg(windows)]
        let meta = super::super::fs::assets::local_icon_metadata(&path)?;
        if !super::super::fs::assets::valid_icon(&meta) {
            return None;
        }
        #[cfg(unix)]
        if path.canonicalize().ok()? != path {
            return None;
        }
        Some(path)
    })
}

pub(super) struct Project {
    pub checkouts: Vec<Checkout>,
    pub watch: BTreeSet<PathBuf>,
    locations: RefCell<BTreeMap<String, Location>>,
    icons: RefCell<BTreeMap<String, OnceCell<Option<String>>>>,
    git_dirs: RefCell<BTreeSet<PathBuf>>,
    registrations: RefCell<BTreeMap<String, Option<String>>>,
    pub roots: Vec<PathBuf>,
}

impl Project {
    pub fn new(path: &Path) -> Option<Self> {
        let path = path.canonicalize().ok()?;
        if !path.is_dir() {
            return None;
        }
        let mut roots = vec![path.clone()];
        let mut watch = BTreeSet::new();
        let mut common = None;
        if let Some((base, _, dir)) = checkout(&path) {
            roots = vec![base];
            if dir.ends_with(".git") {
                if let Some(main) = dir.parent() {
                    roots.push(main.to_owned());
                }
            }
            let links = dir.join("worktrees");
            watch.insert(dir.clone());
            watch.insert(links.clone());
            for item in entries(&links) {
                if let Some(link) = line(&item.join("gitdir")) {
                    if let Some(tree) = item.join(link).parent().and_then(|p| p.canonicalize().ok())
                    {
                        if checkout(&tree).is_some_and(|(_, _, d)| d == dir) {
                            roots.push(tree);
                        }
                    }
                }
            }
            common = Some(dir);
        }
        roots.sort();
        roots.dedup();
        let mut checkouts = Vec::new();
        if common.is_some() {
            for tree in &roots {
                let Some((_, git, shared)) = checkout(tree) else {
                    continue;
                };
                if common.as_ref() != Some(&shared) {
                    continue;
                }
                let branch = line(&git.join("HEAD"))
                    .and_then(|s| s.strip_prefix("ref: refs/heads/").map(str::to_owned));
                checkouts.push(Checkout {
                    path: super::super::fs::to_canon(tree),
                    branch,
                    is_main: git == shared,
                });
                watch.insert(git);
            }
        }
        let project = Self {
            checkouts,
            watch,
            locations: Default::default(),
            icons: Default::default(),
            git_dirs: Default::default(),
            roots,
            registrations: Default::default(),
        };
        if let Some(dir) = common.filter(|dir| dir.ends_with(".git")) {
            project.register(dir.parent()?);
        }
        Some(project)
    }

    fn register(&self, root: &Path) {
        let name = super::super::fs::to_canon(root);
        if self.icons.borrow().contains_key(&name) {
            return;
        }
        self.icons
            .borrow_mut()
            .insert(name.clone(), OnceCell::new());
        let common = root.join(".git");
        let links = common.join("worktrees");
        self.git_dirs.borrow_mut().insert(links.clone());
        for entry in entries(&links) {
            let Some(link) = line(&entry.join("gitdir")).map(PathBuf::from) else {
                continue;
            };
            if !link.is_absolute()
                || !link.ends_with(".git")
                || !line(&entry.join("commondir"))
                    .is_some_and(|s| entry.join(s).canonicalize().ok().as_ref() == Some(&common))
            {
                continue;
            }
            let Some(tree) = link.parent() else { continue };
            let path = super::super::fs::to_canon(tree);
            self.registrations
                .borrow_mut()
                .entry(path)
                .and_modify(|previous| {
                    if previous.as_ref() != Some(&name) {
                        *previous = None;
                    }
                })
                .or_insert_with(|| Some(name.clone()));
        }
    }

    // Only an exact, unambiguous Git backlink can recover a missing worktree.
    // Wait until all providers have contributed their repositories.
    pub fn resolve_missing(&self, scan: &mut Scan) {
        let registrations = self.registrations.borrow();
        scan.rows.retain(|_, row| {
            if row.project_root.is_some() || Path::new(&row.cwd).is_dir() {
                return true;
            }
            let Some(Some(root)) = registrations.get(&row.cwd) else {
                return false;
            };
            row.project_root = Some(root.clone());
            row.worktree = Path::new(&row.cwd)
                .file_name()
                .and_then(|v| v.to_str())
                .map(str::to_owned);
            row.block(FoundUnavailable::FolderGone);
            true
        });
    }

    pub fn location(&self, cwd: &str) -> Option<Location> {
        if let Some(hit) = self.locations.borrow().get(cwd) {
            return Some(hit.clone());
        }
        let path = Path::new(cwd);
        if !path.is_absolute() {
            return None;
        }
        #[cfg(windows)]
        if cwd.starts_with(['\\', '/']) {
            return None;
        }
        let dir = path.canonicalize().ok()?;
        if !dir.is_dir() {
            return None;
        }
        let (root, worktree, branch) = if let Some((base, git, common)) = checkout(&dir) {
            let (root, worktree) = if git == common {
                (base, None)
            } else {
                // Both directions must agree before associating an external
                // checkout with a repository (including nested tool worktrees).
                let backlink = git.join(line(&git.join("gitdir"))?).canonicalize().ok()?;
                if backlink != base.join(".git") || !common.ends_with(".git") {
                    return None;
                }
                (
                    common.parent()?.to_owned(),
                    Some(base.file_name()?.to_str()?.to_owned()),
                )
            };
            let branch = line(&git.join("HEAD"))
                .and_then(|s| s.strip_prefix("ref: refs/heads/").map(str::to_owned));
            self.git_dirs.borrow_mut().insert(git);
            let name = super::super::fs::to_canon(&root);
            self.register(&root);
            (name, worktree, branch)
        } else {
            // A broken gitfile is not evidence that the parent owns this session.
            if dir.ancestors().any(|d| d.join(".git").exists()) {
                return None;
            }
            (super::super::fs::to_canon(&dir), None, None)
        };
        let location = Location {
            root,
            worktree,
            branch,
            cwd: super::super::fs::to_canon(dir),
        };
        self.locations
            .borrow_mut()
            .insert(cwd.into(), location.clone());
        Some(location)
    }

    // This set only grows during an incremental scan. A full scan
    // replaces the project together with its watchers.
    pub fn git_watch_count(&self) -> usize {
        self.git_dirs.borrow().len()
    }

    pub fn watch_paths(&self) -> BTreeSet<PathBuf> {
        self.watch.union(&self.git_dirs.borrow()).cloned().collect()
    }

    pub fn icon(&self, registry: &WorkspaceRegistry, root: &str) -> Option<String> {
        self.icons
            .borrow()
            .get(root)?
            .get_or_init(|| {
                authorized_icon(registry, Path::new(root)).map(super::super::fs::to_canon)
            })
            .clone()
    }

    pub fn row(&self, provider: &str, id: &str, cwd: &str) -> Option<FoundSession> {
        self.candidate(provider, id, cwd)
            .filter(|r| Path::new(&r.cwd).is_dir())
    }

    pub fn candidate(&self, provider: &str, id: &str, cwd: &str) -> Option<FoundSession> {
        if !valid_thread_id(id) || !Path::new(cwd).is_absolute() {
            return None;
        }
        let Location {
            root,
            worktree,
            branch,
            cwd,
        } = self.location(cwd).or_else(|| {
            #[cfg(windows)]
            if cwd.starts_with(['\\', '/']) {
                return None;
            }
            (!Path::new(cwd).try_exists().ok()?).then(|| Location {
                cwd: super::super::fs::to_canon(cwd),
                root: String::new(),
                branch: None,
                worktree: None,
            })
        })?;
        Some(FoundSession {
            project_root: (!root.is_empty()).then_some(root),
            live_process_count: 0,
            possible_duplicate: false,
            server_loaded: false,
            key: format!("{provider}:{id}"),
            provider: provider.into(),
            session_id: id.into(),
            cwd,
            name: None,
            checkout_branch: branch,
            branch: None,
            unanswered: false,
            worktree,
            place: FoundPlace::Unknown,
            presence: FoundPresence::Saved,
            since: None,
            started_at: 0,
            last_active_at: 0,
            model: None,
            effort: None,
            context: None,
            joined: Vec::new(),
            rollout: None,
            parent: None,
            action: FoundAction::Resume,
            unavailable: None,
            #[cfg(target_os = "macos")]
            terminal: None,
            #[cfg(target_os = "macos")]
            writer_pid: None,
        })
    }
}

pub(super) fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}

impl FoundSession {
    pub(super) fn title(&self, value: Option<&str>) -> Option<String> {
        let value = value?.trim();
        let folder = Path::new(&self.cwd).file_name()?.to_str()?;
        if value.is_empty()
            || value.eq_ignore_ascii_case(folder)
            || value == self.cwd
            || valid_thread_id(value)
            || value == self.key
            || (value.len() >= 8 && self.session_id.starts_with(value))
            || value.chars().any(char::is_control)
        {
            return None;
        }
        Some(value.chars().take(256).collect())
    }
}

/// Component-aware rules; no session-count heuristic and no filesystem reads.
fn chat_folder(path: &str, home: &str, temp: &str, providers: &[String]) -> bool {
    let path = path.replace('\\', "/");
    let path = path.trim_end_matches('/');
    let under =
        |root: &str| path == root || path.strip_prefix(root).is_some_and(|s| s.starts_with('/'));
    if path.is_empty()
        || (path.len() == 2 && path.ends_with(':'))
        || path == home
        || [
            "/tmp",
            "/private/tmp",
            "/var/folders",
            "/private/var/folders",
        ]
        .iter()
        .any(|p| under(p))
        || (!temp.is_empty() && under(temp))
        || providers.iter().any(|p| under(p))
        || under(&format!("{home}/.codex"))
        || under(&format!("{home}/.claude"))
        || under(&format!("{home}/AppData/Local/Temp"))
    {
        return true;
    }
    let Some((date, folder)) = path
        .strip_prefix(&format!("{home}/Documents/Codex/"))
        .and_then(|tail| tail.split_once('/'))
    else {
        return false;
    };
    !folder.is_empty()
        && date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

impl Project {
    pub fn classify(&self, scan: &mut Scan) {
        let canonical = |p: PathBuf| super::super::fs::to_canon(p.canonicalize().unwrap_or(p));
        let home = dirs::home_dir().map(canonical).unwrap_or_default();
        let temp = canonical(std::env::temp_dir());
        let providers: Vec<_> = [
            super::home("CODEX_HOME", ".codex"),
            super::home("CLAUDE_CONFIG_DIR", ".claude"),
        ]
        .into_iter()
        .flatten()
        .map(canonical)
        .collect();
        let known: BTreeSet<_> = scan
            .rows
            .values()
            .filter_map(|r| r.project_root.clone())
            .chain(scan.projects.keys().cloned())
            .collect();
        let git = self.icons.borrow();
        let containers: BTreeSet<_> = known
            .iter()
            .filter(|root| git.contains_key(*root) || !chat_folder(root, &home, &temp, &providers))
            .filter_map(|root| Path::new(root).parent().map(super::super::fs::to_canon))
            .collect();
        let excluded = |root: &str| {
            !git.contains_key(root)
                && (chat_folder(root, &home, &temp, &providers) || containers.contains(root))
        };
        for row in scan.rows.values_mut() {
            if row.project_root.as_deref().is_some_and(excluded) {
                row.project_root = None;
            }
        }
        for pane in &mut scan.panes {
            if pane.project_root.as_deref().is_some_and(excluded)
                || pane
                    .key
                    .as_ref()
                    .and_then(|k| scan.rows.get(k))
                    .is_some_and(|r| r.project_root.is_none())
            {
                pane.project_root = None;
            }
        }
        let chat_roots: BTreeSet<_> = scan
            .rows
            .values()
            .filter(|r| r.project_root.is_none())
            .map(|r| r.cwd.clone())
            .collect();
        scan.projects
            .retain(|root, _| !excluded(root) && !chat_roots.contains(root));
        scan.agent_projects.retain(|_, root| !excluded(root));
    }
}

#[cfg(test)]
mod chat_tests {
    use super::*;
    #[test]
    fn folder_rules_are_specific_and_component_aware() {
        let providers = vec!["/custom/provider".into()];
        for path in [
            "/",
            "C:/",
            "/home/test",
            "/tmp/a",
            "/private/tmp/a",
            "/var/folders/a",
            "/private/var/folders/a",
            "/system/temp/a",
            "/home/test/.codex/a",
            "/home/test/.claude",
            "/custom/provider/a",
            "/home/test/AppData/Local/Temp/a",
            "/home/test/Documents/Codex/2026-01-02/chat",
        ] {
            assert!(
                chat_folder(path, "/home/test", "/system/temp", &providers),
                "{path}"
            );
        }
        for path in [
            "/home/test/Dev/Example",
            "/home/test/Videos",
            "/tmp-project",
            "/custom/provider-other",
            "/home/test/Documents/Codex/project",
            "/home/test/Documents/Codex/2026-01-02",
            "/home/test/Documents/Codex/2026-01-0x/notes",
            "/home/test/Studio/Tasks/release",
        ] {
            assert!(
                !chat_folder(path, "/home/test", "/system/temp", &providers),
                "{path}"
            );
        }
        assert!(chat_folder(
            "C:\\Users\\test\\AppData\\Local\\Temp\\a",
            "C:/Users/test",
            "",
            &[],
        ));
    }
    #[test]
    fn git_wins_even_inside_temporary_storage() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        let p = Project::new(dir.path()).unwrap();
        let row = p
            .row(
                "claude",
                "11111111-2222-4333-a444-555555555555",
                dir.path().to_str().unwrap(),
            )
            .unwrap();
        let mut scan = Scan::default();
        scan.rows.insert(row.key.clone(), row);
        p.classify(&mut scan);
        assert!(scan.rows.values().next().unwrap().project_root.is_some());
    }
}
