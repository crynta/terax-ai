use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::checkpoint::{self, Skipped};
use super::errors::{GitError, Result};
use super::plumbing::{
    check_branch_name, common_dir, lock_for_repo, open_worktree, os_args, resolve_commit, run_ok,
    stdout_text,
};
use super::process::{ensure_success, run_git};
use super::project_config::{self, worktree_key, Ports};
use super::task_state::{lock_operation, Store};
pub use super::task_state::{TaskRecord, TaskSnapshot, TaskStatus};
use super::utils::ResolvedGitDirectory;
use super::worktree::{self, WorktreeAddRequest, WorktreeBranch, WorktreeRemoveReport};
use crate::modules::fs::to_canon;
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

#[derive(Debug, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TaskBase {
    Current,
    Branch { name: String },
    Origin { branch: String },
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskCreateRequest {
    pub name: String,
    pub base: Option<TaskBase>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskCreated {
    pub task: TaskRecord,
    pub env: BTreeMap<String, String>,
    pub setup_script: String,
    pub copied: Vec<String>,
    pub shared: Vec<String>,
    pub skipped: Vec<Skipped>,
    pub include_truncated: bool,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskArchive {
    pub task: TaskRecord,
    pub snapshot: TaskSnapshot,
    pub removal: WorktreeRemoveReport,
    pub archive_script: String,
    pub shared_restore_failures: Vec<Skipped>,
}

fn open(
    registry: &WorkspaceRegistry,
    root: &str,
    workspace: &WorkspaceEnv,
) -> Result<ResolvedGitDirectory> {
    let repo = open_worktree(registry, root, workspace)?;
    if workspace.is_wsl() {
        return Err(GitError::Unsupported(
            "task worktrees are not supported in WSL workspaces yet",
        ));
    }
    Ok(repo)
}

pub fn list(
    registry: &WorkspaceRegistry,
    root: &str,
    workspace: &WorkspaceEnv,
    home: &Path,
) -> Result<Vec<TaskRecord>> {
    let repo = open(registry, root, workspace)?;
    let root = to_canon(&repo.local_path);
    Ok(Store::open(home)?
        .tasks()
        .iter()
        .filter(|t| t.root == root)
        .cloned()
        .collect())
}

fn new_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| GitError::command("task id", e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn environment(task: &TaskRecord) -> BTreeMap<String, String> {
    let mut env = BTreeMap::from([
        ("TERAX_TASK".into(), task.name.clone()),
        ("TERAX_WORKSPACE_PATH".into(), task.path.clone()),
        ("TERAX_ROOT_PATH".into(), task.root.clone()),
        ("TERAX_PORT".into(), task.port.to_string()),
    ]);
    for n in 1..=9 {
        env.insert(format!("TERAX_PORT_{n}"), (task.port + n).to_string());
    }
    env
}

fn exact_head(repo: &ResolvedGitDirectory) -> Result<String> {
    let output = run_ok(
        repo,
        os_args(["show-ref", "--verify", "--hash", "HEAD"]),
        "task HEAD lookup failed",
    )?;
    let id = stdout_text(&output);
    if output.truncated
        || !matches!(id.len(), 40 | 64)
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(GitError::InvalidRef("HEAD".into()));
    }
    Ok(id)
}

// Git matches both the named ref and descendants that would prevent its creation.
fn ref_or_descendant(repo: &ResolvedGitDirectory, reference: &str) -> Result<String> {
    let output = run_ok(
        repo,
        os_args([
            "for-each-ref",
            "--count=1",
            "--format=%(refname) %(objectname)",
            reference,
        ]),
        "task reference lookup failed",
    )?;
    if output.truncated {
        return Err(GitError::InvalidRef(reference.into()));
    }
    Ok(stdout_text(&output))
}

// Read the single update from this fetch. Both the tracking ref and FETCH_HEAD
// may already describe a different fetch by the time the command returns.
pub(super) fn fetched_tip<'a>(
    output: &'a super::types::GitOutput,
    reference: &str,
) -> Option<&'a str> {
    if output.truncated || output.timed_out || output.exit_code != Some(0) {
        return None;
    }
    let line = std::str::from_utf8(&output.stdout)
        .ok()?
        .strip_suffix('\n')?;
    // The fast-forward flag is itself a space. Do not trim the record.
    let (flag, fields) = line.split_at_checked(2)?;
    let (old, rest) = fields.split_once(' ')?;
    let (new, name) = rest.split_once(' ')?;
    (matches!(flag, "* " | "= " | "  " | "+ ")
        && name == reference
        && matches!(new.len(), 40 | 64)
        && old.len() == new.len()
        && old
            .bytes()
            .chain(new.bytes())
            .all(|b| b.is_ascii_hexdigit())
        && new.bytes().any(|b| b != b'0'))
    .then_some(new)
}

fn select_base(repo: &ResolvedGitDirectory, base: Option<&TaskBase>) -> Result<String> {
    let reference = match base {
        Some(TaskBase::Branch { name }) => {
            check_branch_name(repo, name)?;
            format!("refs/heads/{name}")
        }
        Some(TaskBase::Origin { branch }) => {
            check_branch_name(repo, branch)?;
            let reference = format!("refs/remotes/origin/{branch}");
            let refspec = format!("+refs/heads/{branch}:{reference}");
            let output = run_git(
                &repo.workspace,
                Some(&repo.git_path),
                os_args([
                    "fetch",
                    "--porcelain",
                    "--verbose",
                    "--no-tags",
                    "--no-recurse-submodules",
                    "--refmap=",
                    "--",
                    "origin",
                    &refspec,
                ]),
                super::types::NETWORK_TIMEOUT_SECS,
            )?;
            if output.exit_code == Some(129) && !output.timed_out {
                return Err(GitError::Unsupported(
                    "Selecting an origin task base requires Git with fetch --porcelain support.",
                ));
            }
            ensure_success(&output, "task base fetch failed")?;
            let id = fetched_tip(&output, &reference).ok_or(GitError::Unsupported(
                "Git did not confirm the requested origin branch and commit.",
            ))?;
            let commit = resolve_commit(repo, id)?;
            if commit != id {
                return Err(GitError::InvalidRef(reference));
            }
            return Ok(commit);
        }
        _ => return exact_head(repo),
    };
    // Revision lookup can fall back to a tag even for a fully qualified
    // branch. Match the exact spelling before pinning the commit.
    let found = ref_or_descendant(repo, &reference)?;
    let (_, id) = found
        .split_once(' ')
        .filter(|(name, _)| *name == reference)
        .ok_or(GitError::InvalidRef(reference))?;
    resolve_commit(repo, id)
}

fn choose_branch(repo: &ResolvedGitDirectory, wanted: &str) -> Result<String> {
    if !super::refs::is_plausible_ref_name(wanted) {
        return Err(GitError::InvalidRef(wanted.into()));
    }
    let reference = format!("refs/heads/{wanted}");
    let mut args = os_args(["for-each-ref", "--format=%(refname)"]);
    if cfg!(any(windows, target_os = "macos")) {
        args.push("--ignore-case".into());
    }
    args.extend(os_args([
        reference.as_str(),
        &format!("{reference}-*"),
        &format!("{reference}-*/**"),
    ]));
    for (end, _) in wanted.match_indices('/') {
        args.push(format!("refs/head[s]/{}", &wanted[..end]).into());
    }
    let output = run_ok(repo, args, "task branch lookup failed")?;
    if output.truncated {
        return Err(GitError::Unsupported("The task branch list is incomplete."));
    }
    let mut occupied = std::collections::HashSet::new();
    for line in output
        .stdout
        .split(|&b| b == b'\n')
        .filter(|line| !line.is_empty())
    {
        let Some(suffix) = line.get(reference.len()..) else {
            return Err(GitError::Unsupported(
                "A branch occupies the task branch prefix. Choose a different prefix.",
            ));
        };
        occupied.insert(suffix.split(|&b| b == b'/').next().unwrap_or_default());
    }
    for attempt in 1..=1000 {
        let suffix = if attempt == 1 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        if !occupied.contains(suffix.as_bytes()) {
            let name = format!("{wanted}{suffix}");
            check_branch_name(repo, &name)?;
            return Ok(name);
        }
    }
    Err(GitError::command("task branch", "no free branch name"))
}

fn claim(
    config: &project_config::WorktreeConfig,
    task: &str,
    repo: &Path,
    home: &Path,
    store: &Store,
    registered: &[worktree::WorktreeEntry],
) -> Result<PathBuf> {
    // The generic worktree command can remove a checkout without retiring its task.
    let reserved: std::collections::BTreeSet<_> = store
        .tasks()
        .iter()
        .filter(|t| t.status != TaskStatus::Archived)
        .map(|t| worktree_key(Path::new(&t.path)))
        .chain(
            registered
                .iter()
                .map(|entry| worktree_key(Path::new(&entry.path))),
        )
        .collect();
    let path = project_config::location(config, repo, home, task, &reserved)?;
    let claimed = worktree::claim_directory_if(
        path.parent()
            .ok_or_else(|| GitError::InvalidPath(to_canon(&path)))?,
        &path.file_name().unwrap_or_default().to_string_lossy(),
        |candidate| {
            let key = worktree_key(candidate);
            !reserved
                .range::<PathBuf, _>(&key..)
                .next()
                .is_some_and(|entry| entry.starts_with(&key))
        },
    )?;
    if let Err(error) = project_config::validate_location(&claimed, repo, home) {
        let _ = std::fs::remove_dir(&claimed);
        return Err(error);
    }
    Ok(claimed)
}

pub fn create(
    registry: &WorkspaceRegistry,
    root: &str,
    request: &TaskCreateRequest,
    workspace: &WorkspaceEnv,
    home: &Path,
) -> Result<TaskCreated> {
    let repo = open(registry, root, workspace)?;
    let _operation = lock_operation(&repo)?;
    let base = select_base(&repo, request.base.as_ref())?;
    create_locked(registry, repo, &request.name, home, base)
}

#[cfg(unix)]
pub(crate) struct AgentTree {
    pub path: String,
    pub branch: String,
    pub id: Option<String>,
    pub dirty: bool,
    pub existing: bool,
}
#[cfg(unix)]
pub(crate) fn for_agent(
    registry: &WorkspaceRegistry,
    root: &str,
    cwd: &str,
    home: &Path,
    name: &str,
) -> Result<AgentTree> {
    if name.is_empty()
        || super::refs::slugify(name, 48) != name
        || name.starts_with('.')
        || name.contains("..")
    {
        return Err(GitError::InvalidPath(
            "Use a short lowercase task name, letters, digits, dot, dash or underscore.".into(),
        ));
    }
    let workspace = &WorkspaceEnv::Local;
    let lead = open(registry, cwd, workspace)?;
    let repo = open(registry, root, workspace)?;
    if super::plumbing::common_dir(&lead)? != super::plumbing::common_dir(&repo)? {
        return Err(GitError::InvalidPath(
            "Lead is outside the task project".into(),
        ));
    }
    let _operation = lock_operation(&repo)?;
    let dirty = !run_ok(
        &lead,
        os_args(["status", "--porcelain", "--untracked-files=normal"]),
        "check lead changes",
    )?
    .stdout
    .is_empty();
    let tasks = list(registry, root, workspace, home)?;
    let mut matching = tasks.iter().filter(|t| t.name == name);
    let task = matching.next();
    if matching.next().is_some() || task.is_some_and(|t| t.status != TaskStatus::Active) {
        return Err(GitError::InvalidPath(
            "Choose a unique, active task.".into(),
        ));
    }
    let entries = worktree::list(registry, root, workspace)?;
    let mut found = entries.iter().filter(|e| {
        !e.is_main
            && task.map_or_else(
                || {
                    e.branch.as_deref() == Some(name)
                        || Path::new(&e.path).file_name() == Some(name.as_ref())
                },
                |t| t.path == e.path,
            )
    });
    if let Some(entry) = found.next() {
        if found.next().is_some()
            || entry.locked
            || entry.prunable
            || !entry.exists
            || entry.bare
            || entry.detached
            || entry.branch.is_none()
            || task.is_some_and(|t| Some(&t.branch) != entry.branch.as_ref())
        {
            return Err(GitError::InvalidPath(
                "Choose an unambiguous active worktree with its original branch.".into(),
            ));
        }
        let existing = open(registry, &entry.path, workspace)?;
        if super::plumbing::common_dir(&existing)? != super::plumbing::common_dir(&repo)? {
            return Err(GitError::InvalidPath(
                "Worktree is outside the project.".into(),
            ));
        }
        return Ok(AgentTree {
            path: entry.path.clone(),
            branch: entry.branch.clone().unwrap(),
            id: task.map(|t| t.id.clone()),
            dirty,
            existing: true,
        });
    }
    if task.is_some() {
        return Err(GitError::InvalidPath("Task worktree is missing.".into()));
    }
    let base = resolve_commit(&lead, "HEAD")?;
    let t = create_locked(registry, repo, name, home, base)?.task;
    Ok(AgentTree {
        path: t.path,
        branch: t.branch,
        id: Some(t.id),
        dirty,
        existing: false,
    })
}

fn create_locked(
    registry: &WorkspaceRegistry,
    repo: ResolvedGitDirectory,
    wanted: &str,
    home: &Path,
    base: String,
) -> Result<TaskCreated> {
    let config = project_config::read(registry, &to_canon(&repo.local_path), &repo.workspace)?;
    let name = super::refs::slugify(wanted, 48);
    let branch_slug = super::refs::slugify(&wanted.replace('.', "-"), 48);
    let branch = choose_branch(
        &repo,
        &format!("{}{branch_slug}", config.worktree.branch_prefix),
    )?;
    let id = new_id()?;
    let registered = worktree::registered_entries(&repo)?;
    let mut store = Store::open(home)?;
    let port = store.allocate(&config.ports, None)?;
    let path = claim(
        &config.worktree,
        &name,
        &repo.local_path,
        home,
        &store,
        &registered,
    )?;
    let task = TaskRecord {
        id,
        name,
        root: to_canon(&repo.local_path),
        path: to_canon(&path),
        branch,
        status: TaskStatus::Creating,
        port,
        port_count: config.ports.per_task,
        snapshot: None,
        archive_script: config.scripts.archive,
        include: config.worktree.include,
        shared: config.worktree.shared,
        shared_links: BTreeMap::new(),
    };
    if let Err(e) = store.put(task.clone()) {
        let _ = std::fs::remove_dir(&path);
        return Err(e);
    }
    drop(store);
    let add = WorktreeAddRequest {
        path: None,
        task_slug: None,
        branch: WorktreeBranch::NewBranch {
            name: task.branch.clone(),
        },
        base: Some(base),
        include: vec![],
    };
    materialize(
        registry,
        &repo,
        home,
        task,
        add,
        None,
        &config.scripts.setup,
    )
}

pub(super) fn checkout_matches(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    task: &TaskRecord,
    base: &str,
) -> Result<bool> {
    let checkout = open_worktree(registry, &task.path, &repo.workspace)?;
    Ok(to_canon(&checkout.local_path) == task.path
        && common_dir(&checkout)? == common_dir(repo)?
        && super::branch::current_branch(&checkout)?.as_deref() == Some(task.branch.as_str())
        && exact_head(&checkout)? == base)
}

fn verify_checkout(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    task: &TaskRecord,
    creation_base: Option<&str>,
) -> Result<()> {
    let (context, base) = match &task.snapshot {
        Some(snapshot) => ("task restore", snapshot.parent.as_str()),
        None => ("task create", creation_base.unwrap_or_default()),
    };
    if !matches!(checkout_matches(registry, repo, task, base), Ok(true)) {
        return Err(GitError::command(
            context,
            format!(
                "could not verify the checkout at {}. Inspect the incomplete task before retrying.",
                task.path
            ),
        ));
    }
    Ok(())
}

fn materialize(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    home: &Path,
    mut task: TaskRecord,
    request: WorktreeAddRequest,
    snapshot: Option<&TaskSnapshot>,
    setup: &str,
) -> Result<TaskCreated> {
    if let Err(err) = worktree::add_claimed(
        registry,
        &task.root,
        &request,
        PathBuf::from(&task.path),
        &repo.workspace,
    ) {
        let _ = std::fs::remove_dir(&task.path);
        // A process interrupted after git succeeded remains visible and keeps its ports.
        if !Path::new(&task.path).join(".git").exists() {
            if snapshot.is_some() {
                task.status = TaskStatus::Archived;
                Store::open(home)?.put(task)?;
            } else {
                Store::open(home)?.forget(&task.id)?;
            }
        }
        return Err(err);
    }
    let creation_base = request.base.as_deref();
    verify_checkout(registry, repo, &task, creation_base)?;
    let result = (|| {
        let target = std::fs::canonicalize(&task.path)?;
        if let Some(snapshot) = snapshot {
            let restored = open_worktree(registry, &task.path, &repo.workspace)?;
            let hooks = super::plumbing::git_dir(&restored)?.join("terax-empty-hooks");
            std::fs::create_dir_all(&hooks)?;
            let mut args = checkpoint::plumbing_config(&hooks);
            args.extend(os_args([
                "restore",
                "--source",
                &snapshot.commit,
                "--worktree",
                "--",
                ".",
            ]));
            run_ok(&restored, args, "task snapshot restore failed")?;
        }
        let copy = worktree::copy_ignored_included(repo, &target, &task.include)?;
        let (shared, mut skipped) = share(&repo.local_path, &target, &task.shared)?;
        skipped.extend(copy.skipped);
        task.shared_links = shared
            .iter()
            .map(|entry| {
                let relative = entry.trim_end_matches('/').to_string();
                std::fs::read_link(target.join(&relative))
                    .map(|target| (relative, to_canon(target)))
            })
            .collect::<std::io::Result<_>>()?;
        Ok(TaskCreated {
            env: environment(&task),
            task: task.clone(),
            setup_script: setup.into(),
            copied: copy.copied,
            shared,
            skipped,
            include_truncated: copy.truncated,
        })
    })();
    finish_materialization(registry, repo, home, task, creation_base, result)
}

pub(super) fn finish_materialization(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    home: &Path,
    mut task: TaskRecord,
    creation_base: Option<&str>,
    prepared: Result<TaskCreated>,
) -> Result<TaskCreated> {
    // Preparation can race a branch switch. An unverified checkout must
    // reach neither activation nor the existing preparation cleanup.
    verify_checkout(registry, repo, &task, creation_base)?;
    let result = prepared.and_then(|mut created| {
        created.task.status = TaskStatus::Active;
        Store::open(home)?.put(created.task.clone())?;
        Ok(created)
    });
    if result.is_err() {
        // Keep the recorded task and port reservation if cleanup cannot complete.
        if worktree::remove(registry, &task.root, &task.path, true, &repo.workspace)
            .is_ok_and(|r| r.removed)
        {
            if task.snapshot.is_some() {
                task.status = TaskStatus::Archived;
                Store::open(home)?.put(task)?;
            } else {
                Store::open(home)?.forget(&task.id)?;
            }
        }
    }
    result
}

pub(crate) fn link_privilege_missing(error: &std::io::Error, windows: bool) -> bool {
    windows && error.raw_os_error() == Some(1314)
}

fn symlink(source: &Path, destination: &Path, directory: bool) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        if directory {
            std::os::windows::fs::symlink_dir(source, destination)
        } else {
            std::os::windows::fs::symlink_file(source, destination)
        }
    }
    #[cfg(unix)]
    {
        let _ = directory;
        std::os::unix::fs::symlink(source, destination)
    }
}

fn share(root: &Path, target: &Path, entries: &[String]) -> Result<(Vec<String>, Vec<Skipped>)> {
    let mut shared = Vec::new();
    let mut skipped = Vec::new();
    for entry in entries {
        worktree::validate_include_pattern(entry).map_err(GitError::InvalidPath)?;
        let relative = entry.trim_end_matches('/');
        let src = root.join(relative);
        let canonical = match std::fs::canonicalize(&src) {
            Ok(path) => path,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if !canonical.starts_with(root) || canonical.starts_with(root.join(".git")) {
            return Err(GitError::PathOutsideWorkspace(canonical));
        }
        let dst = target.join(relative);
        if std::fs::symlink_metadata(&dst).is_ok() {
            skipped.push(Skipped {
                path: entry.clone(),
                reason: "already-exists".into(),
            });
            continue;
        }
        worktree::create_dirs_confined(target, relative)
            .map_err(|e| GitError::InvalidPath(e.into()))?;
        let linked = symlink(&canonical, &dst, canonical.is_dir());
        if let Err(error) = linked {
            if link_privilege_missing(&error, cfg!(windows)) {
                skipped.push(Skipped {
                    path: entry.clone(),
                    reason: "symlink-privilege-required".into(),
                });
                continue;
            }
            return Err(error.into());
        }
        shared.push(entry.clone());
    }
    Ok((shared, skipped))
}

fn active_repo(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    task: &TaskRecord,
) -> Result<ResolvedGitDirectory> {
    let entries = worktree::list(registry, &task.root, &repo.workspace)?;
    let expected = std::fs::canonicalize(&task.path)?;
    if !entries
        .iter()
        .any(|e| !e.is_main && std::fs::canonicalize(&e.path).is_ok_and(|p| p == expected))
    {
        return Err(GitError::command(
            "task",
            "task path is not a linked worktree of this repository",
        ));
    }
    let active = open_worktree(registry, &task.path, &repo.workspace)?;
    if to_canon(&active.local_path) != task.path
        || super::branch::current_branch(&active)?.as_deref() != Some(task.branch.as_str())
    {
        return Err(GitError::command(
            "task",
            "the task checkout or branch has changed",
        ));
    }
    if super::plumbing::common_dir(&active)? != super::plumbing::common_dir(repo)? {
        return Err(GitError::command(
            "task",
            "worktree belongs to a different repository",
        ));
    }
    Ok(active)
}

fn managed_links(repo: &ResolvedGitDirectory, task: &TaskRecord) -> Result<Vec<String>> {
    let mut links: Vec<String> = task
        .shared_links
        .iter()
        .filter_map(|(relative, target)| {
            let mut parent = repo.local_path.clone();
            let parts: Vec<_> = Path::new(relative).components().collect();
            for part in parts.iter().take(parts.len().saturating_sub(1)) {
                parent.push(part);
                if !std::fs::symlink_metadata(&parent)
                    .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
                {
                    return None;
                }
            }
            let path = repo.local_path.join(relative);
            (std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink())
                && std::fs::read_link(&path).is_ok_and(|p| to_canon(p) == *target))
            .then(|| relative.clone())
        })
        .collect();
    if !links.is_empty() {
        let mut args = os_args(["--literal-pathspecs", "ls-files", "-z", "--"]);
        args.extend(links.iter().map(Into::into));
        let output = run_ok(repo, args, "task shared links index check failed")?;
        if output.truncated {
            return Err(GitError::command(
                "task shared links",
                "index check was truncated",
            ));
        }
        links.retain(|p| !output.stdout.split(|b| *b == 0).any(|b| b == p.as_bytes()));
    }
    Ok(links)
}

pub(crate) fn remove_with_shared(
    task: &TaskRecord,
    links: &[String],
    remove: impl FnOnce() -> Result<WorktreeRemoveReport>,
) -> (Result<WorktreeRemoveReport>, Vec<Skipped>) {
    let mut detached = Vec::new();
    let result = (|| {
        for relative in links {
            let path = Path::new(&task.path).join(relative);
            if !std::fs::read_link(&path)
                .is_ok_and(|p| task.shared_links.get(relative) == Some(&to_canon(p)))
            {
                return Err(GitError::command(
                    "task archive",
                    "a shared link changed; retry",
                ));
            }
            #[cfg(windows)]
            let directory = {
                use std::os::windows::fs::FileTypeExt;
                std::fs::symlink_metadata(&path)?
                    .file_type()
                    .is_symlink_dir()
            };
            #[cfg(not(windows))]
            let directory = false;
            if directory {
                std::fs::remove_dir(&path)?;
            } else {
                std::fs::remove_file(&path)?;
            }
            detached.push((relative.clone(), directory));
        }
        remove()
    })();
    let mut failures = Vec::new();
    if !result.as_ref().is_ok_and(|r| r.removed) {
        // Restore only links removed by this attempt, never replace a user-created path.
        for (relative, directory) in detached {
            let path = Path::new(&task.path).join(&relative);
            let restored = match std::fs::symlink_metadata(&path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    symlink(Path::new(&task.shared_links[&relative]), &path, directory)
                }
                Err(error) => Err(error),
                Ok(_) => Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "path was replaced; left unchanged",
                )),
            };
            if let Err(error) = restored {
                failures.push(Skipped {
                    path: relative,
                    reason: error.to_string(),
                });
            }
        }
    }
    (result, failures)
}

fn inspect_archive(
    registry: &WorkspaceRegistry,
    active: &ResolvedGitDirectory,
    task: &TaskRecord,
    snapshot: &TaskSnapshot,
    excluded: &[String],
) -> Result<WorktreeRemoveReport> {
    let mut report = worktree::inspect_removal(
        registry,
        &task.root,
        &task.path,
        &active.workspace,
        excluded,
    )?;
    if !report.blockers.contains(&worktree::RemoveBlocker::Dirty) {
        let output = run_ok(
            active,
            os_args([
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--raw",
                "--numstat",
                "-z",
                &snapshot.parent,
                &snapshot.commit,
                "--",
            ]),
            "task snapshot diff failed",
        )?;
        if output.truncated {
            return Err(GitError::command(
                "task archive",
                "snapshot diff was truncated",
            ));
        }
        let changed = super::diff::parse_raw_numstat_z(&output.stdout);
        if !changed.is_empty() {
            report.blockers.push(worktree::RemoveBlocker::Dirty);
            report.dirty_total = changed.len() as u32;
            report.dirty_files = changed
                .into_iter()
                .take(50)
                .map(|file| checkpoint::ChangedPath {
                    path: file.path,
                    status: file.status,
                })
                .collect();
        }
    }
    Ok(report)
}

pub fn prepare_archive(
    registry: &WorkspaceRegistry,
    root: &str,
    id: &str,
    workspace: &WorkspaceEnv,
    home: &Path,
) -> Result<TaskArchive> {
    let repo = open(registry, root, workspace)?;
    let _operation = lock_operation(&repo)?;
    let mut task = Store::open(home)?.task(&to_canon(&repo.local_path), id)?;
    if task.status == TaskStatus::Archived {
        return Err(GitError::command("task archive", "already archived"));
    }
    let active = active_repo(registry, &repo, &task)?;
    let lock = lock_for_repo(&active);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let links = managed_links(&active, &task)?;
    let snapshot = checkpoint::task_snapshot(&active, id, &links)?;
    task.snapshot = Some(snapshot.clone());
    Store::open(home)?.put(task.clone())?;
    let removal = inspect_archive(registry, &active, &task, &snapshot, &links)?;
    Ok(TaskArchive {
        archive_script: task.archive_script.clone(),
        task,
        snapshot,
        removal,
        shared_restore_failures: vec![],
    })
}

pub fn archive(
    registry: &WorkspaceRegistry,
    root: &str,
    id: &str,
    force: bool,
    workspace: &WorkspaceEnv,
    home: &Path,
) -> Result<TaskArchive> {
    let repo = open(registry, root, workspace)?;
    let _operation = lock_operation(&repo)?;
    let mut task = Store::open(home)?.task(&to_canon(&repo.local_path), id)?;
    if task.status == TaskStatus::Archived {
        return Err(GitError::command("task archive", "already archived"));
    }
    let active = active_repo(registry, &repo, &task)?;
    let lock = lock_for_repo(&active);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let links = managed_links(&active, &task)?;
    let snapshot = checkpoint::task_snapshot(&active, id, &links)?;
    task.snapshot = Some(snapshot.clone());
    if !force {
        let removal = inspect_archive(registry, &active, &task, &snapshot, &links)?;
        if !removal.blockers.is_empty() {
            if task.status == TaskStatus::Archiving {
                task.status = TaskStatus::Active;
            }
            Store::open(home)?.put(task.clone())?;
            return Ok(TaskArchive {
                archive_script: task.archive_script.clone(),
                task,
                snapshot,
                removal,
                shared_restore_failures: vec![],
            });
        }
    }
    if task.status == TaskStatus::Active {
        task.status = TaskStatus::Archiving;
    }
    Store::open(home)?.put(task.clone())?;
    let attempt = remove_with_shared(&task, &links, || {
        worktree::remove(registry, &task.root, &task.path, force, workspace)
    });
    complete_archive(registry, &repo, task, snapshot, attempt, home)
}

pub(crate) fn complete_archive(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    mut task: TaskRecord,
    snapshot: TaskSnapshot,
    attempt: (Result<WorktreeRemoveReport>, Vec<Skipped>),
    home: &Path,
) -> Result<TaskArchive> {
    let (removal, failures) = attempt;
    match removal {
        Ok(removal) => {
            if removal.removed {
                task.status = TaskStatus::Archived;
            } else if task.status == TaskStatus::Archiving {
                task.status = TaskStatus::Active;
            }
            recover_removed(registry, repo, &mut task, home)?;
            Store::open(home)?.put(task.clone())?;
            Ok(TaskArchive {
                archive_script: task.archive_script.clone(),
                task,
                snapshot,
                removal,
                shared_restore_failures: failures,
            })
        }
        Err(error) => {
            // A failed git remove can be partial. Keep the saved status unless the directory is gone.
            let recovery = recover_removed(registry, repo, &mut task, home);
            let mut detail = format!("removal failed: {error}");
            for failure in failures {
                detail.push_str(&format!("; restoring {}: {}", failure.path, failure.reason));
            }
            if let Err(error) = recovery {
                detail.push_str(&format!("; recovery failed: {error}"));
            }
            Err(GitError::command("task archive", detail))
        }
    }
}

fn recover_removed(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    task: &mut TaskRecord,
    home: &Path,
) -> Result<()> {
    if task.status == TaskStatus::Archived || task.snapshot.is_none() {
        return Ok(());
    }
    match std::fs::symlink_metadata(&task.path) {
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let key = |path: &str| {
        let path = super::plumbing::forward_slashes(&to_canon(Path::new(path)));
        if cfg!(windows) {
            path.to_lowercase()
        } else {
            path
        }
    };
    if worktree::list(registry, &task.root, &repo.workspace)?
        .iter()
        .any(|e| !e.is_main && key(&e.path) == key(&task.path))
    {
        let removal = worktree::remove(registry, &task.root, &task.path, true, &repo.workspace)?;
        if !removal.removed {
            return Err(GitError::command(
                "task recovery",
                "missing worktree registration could not be removed",
            ));
        }
    }
    task.status = TaskStatus::Archived;
    Store::open(home)?.put(task.clone())
}

pub fn restore(
    registry: &WorkspaceRegistry,
    root: &str,
    id: &str,
    reference: Option<&str>,
    workspace: &WorkspaceEnv,
    home: &Path,
) -> Result<TaskCreated> {
    let repo = open(registry, root, workspace)?;
    let _operation = lock_operation(&repo)?;
    let mut task = Store::open(home)?.task(&to_canon(&repo.local_path), id)?;
    recover_removed(registry, &repo, &mut task, home)?;
    if task.status != TaskStatus::Archived {
        return Err(GitError::command("task restore", "task is not archived"));
    }
    let mut snapshot = task
        .snapshot
        .clone()
        .ok_or_else(|| GitError::command("task restore", "no archive snapshot"))?;
    if resolve_commit(&repo, &snapshot.reference)? != snapshot.commit {
        return Err(GitError::command(
            "task restore",
            "snapshot ref has changed",
        ));
    }
    if let Some(reference) = reference {
        let prefix = format!("refs/terax/tasks/{id}/archive/");
        let suffix = reference
            .strip_prefix(&prefix)
            .ok_or_else(|| GitError::InvalidRef(reference.into()))?;
        if suffix.len() != 32 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(GitError::InvalidRef(reference.into()));
        }
        let commit = resolve_commit(&repo, reference)?;
        let parent = resolve_commit(&repo, &format!("{commit}^"))?;
        snapshot = TaskSnapshot {
            reference: reference.into(),
            commit,
            parent,
            captures_ignored_files: false,
        };
        task.snapshot = Some(snapshot.clone());
    }
    let config = project_config::read(registry, root, workspace)?;
    let registered = worktree::registered_entries(&repo)?;
    let reusable =
        super::plumbing::resolve_commit_opt(&repo, &format!("refs/heads/{}", task.branch))?
            .as_deref()
            == Some(snapshot.parent.as_str())
            && !registered
                .iter()
                .any(|e| e.branch.as_deref() == Some(task.branch.as_str()));
    let branch = if reusable {
        WorktreeBranch::ExistingBranch {
            name: task.branch.clone(),
        }
    } else {
        task.branch = choose_branch(&repo, &task.branch)?;
        WorktreeBranch::NewBranch {
            name: task.branch.clone(),
        }
    };
    let mut store = Store::open(home)?;
    task.port = store.allocate(
        &Ports {
            base: config.ports.base,
            per_task: task.port_count,
        },
        Some(task.port),
    )?;
    task.path = to_canon(claim(
        &config.worktree,
        &task.name,
        &repo.local_path,
        home,
        &store,
        &registered,
    )?);
    task.status = TaskStatus::Creating;
    if let Err(error) = store.put(task.clone()) {
        let _ = std::fs::remove_dir(&task.path);
        return Err(error);
    }
    drop(store);
    let add = WorktreeAddRequest {
        path: None,
        task_slug: None,
        branch,
        base: Some(snapshot.parent.clone()),
        include: vec![],
    };
    materialize(
        registry,
        &repo,
        home,
        task,
        add,
        Some(&snapshot),
        &config.scripts.setup,
    )
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiskUsage {
    pub bytes: u64,
    pub entries: u64,
    pub truncated: bool,
}

pub fn disk_usage(
    registry: &WorkspaceRegistry,
    root: &str,
    id: &str,
    workspace: &WorkspaceEnv,
    home: &Path,
) -> Result<DiskUsage> {
    let repo = open(registry, root, workspace)?;
    let store = Store::open(home)?;
    let task = store.task(&to_canon(&repo.local_path), id)?;
    drop(store);
    if task.status == TaskStatus::Archived {
        return Ok(DiskUsage {
            bytes: 0,
            entries: 0,
            truncated: false,
        });
    }
    let active = active_repo(registry, &repo, &task)?;
    Ok(measure(
        &active.local_path,
        100_000,
        Duration::from_millis(250),
    ))
}

pub(crate) fn measure(root: &Path, max_entries: u64, budget: Duration) -> DiskUsage {
    let start = Instant::now();
    let mut usage = DiskUsage {
        bytes: 0,
        entries: 0,
        truncated: false,
    };
    let walker = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .follow_links(false)
        .max_depth(Some(128))
        .build();
    for entry in walker {
        if usage.entries >= max_entries || start.elapsed() >= budget {
            usage.truncated = true;
            break;
        }
        usage.entries += 1;
        if entry
            .as_ref()
            .is_ok_and(|e| e.depth() == 128 && e.file_type().is_some_and(|t| t.is_dir()))
        {
            usage.truncated = true;
        }
        match entry.and_then(|entry| entry.metadata()) {
            Ok(meta) if meta.is_file() => usage.bytes = usage.bytes.saturating_add(meta.len()),
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {}
            Err(_) => usage.truncated = true,
        }
    }
    usage
}
