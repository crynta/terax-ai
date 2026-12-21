use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use super::{
    history, paths, GitError, Job, ResolvedGitDirectory, Result, WorkspaceEnv, WorkspaceRegistry,
};
use crate::modules::git::utils::{authorized_repo_root, display_path, plain_path};
use crate::modules::git::worktree::{parse_worktrees, WorktreeEntry};

pub(super) const CHANGED: &str =
    "The checkout changed during inspection. Refresh the worktree list.";
const INVALID: &str = "Git returned an incomplete worktree list.";
const MAX_ROWS: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum WorktreeAccess {
    Available,
    Missing,
    Restricted,
    Inaccessible,
    MetadataOnly,
    UnknownMain,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeIdentity {
    pub path: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub is_main: bool,
    pub locked: bool,
    pub prunable: bool,
    pub access: WorktreeAccess,
}

pub(super) struct Catalog {
    pub repo: ResolvedGitDirectory,
    pub rows: Vec<WorktreeIdentity>,
    pub shallow: bool,
    common: Option<PathBuf>,
}

pub(super) fn valid_guest(path: &str) -> bool {
    path.starts_with('/')
        && (path == "/" || !path.ends_with('/'))
        && !path.contains("//")
        && !path.contains(['\\', '\0'])
        && !path.split('/').any(|part| matches!(part, "." | ".."))
}

fn root(
    registry: &WorkspaceRegistry,
    path: &str,
    workspace: &WorkspaceEnv,
) -> Result<ResolvedGitDirectory> {
    if workspace.is_wsl() {
        if !cfg!(windows) || !valid_guest(path) {
            return Err(GitError::Unsupported(
                "Select an absolute WSL checkout on Windows.",
            ));
        }
        #[cfg(windows)]
        if crate::modules::workspace::wsl_drvfs_to_windows(path).is_some() {
            return Err(GitError::Unsupported(
                "Open the Windows checkout locally to inspect this drive.",
            ));
        }
    } else if !Path::new(path).is_absolute() {
        return Err(GitError::InvalidPath(path.into()));
    }
    let repo = authorized_repo_root(registry, path, workspace)?;
    if fs::canonicalize(crate::modules::workspace::resolve_path(path, workspace))?
        != repo.local_path
    {
        return Err(GitError::Unsupported(CHANGED));
    }
    Ok(repo)
}

fn location(job: &Job, repo: &ResolvedGitDirectory) -> Result<(String, bool, bool)> {
    let output = job.git(
        repo,
        &[
            "rev-parse",
            "--git-common-dir",
            "--is-shallow-repository",
            "--is-bare-repository",
            "--is-inside-work-tree",
            "--show-prefix",
        ],
    )?;
    let invalid = || GitError::Unsupported("Choose a checkout root or a bare repository.");
    let text = std::str::from_utf8(&output).map_err(|_| invalid())?;
    let mut fields = text
        .strip_suffix("\n\n")
        .ok_or_else(invalid)?
        .rsplitn(4, '\n');
    let bare = match (fields.next(), fields.next()) {
        (Some("false"), Some("true")) => true,
        (Some("true"), Some("false")) => false,
        _ => return Err(invalid()),
    };
    let shallow = fields
        .next()
        .and_then(|field| field.parse().ok())
        .ok_or_else(invalid)?;
    let dir = fields
        .next()
        .filter(|dir| !dir.is_empty())
        .ok_or_else(invalid)?;
    Ok((dir.to_owned(), bare, shallow))
}

fn entries(job: &Job, repo: &ResolvedGitDirectory) -> Result<Vec<WorktreeEntry>> {
    let bytes = job.git(repo, &["worktree", "list", "--porcelain", "-z"])?;
    let invalid = || GitError::Unsupported(INVALID);
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    if !text.ends_with("\0\0") || !text.starts_with("worktree ") {
        return Err(invalid());
    }
    let rows = parse_worktrees(text.split('\0'));
    if rows.len() > MAX_ROWS {
        return Err(GitError::Unsupported(
            "Too many worktrees to inspect in one request.",
        ));
    }
    let mut seen = HashSet::new();
    for row in &rows {
        let path = Path::new(&row.path);
        let valid = if repo.workspace.is_wsl() {
            valid_guest(&row.path)
        } else {
            path.is_absolute() && !path.components().any(|c| c == Component::ParentDir)
        };
        if !valid
            || !seen.insert(&row.path)
            || row
                .head
                .as_deref()
                .is_some_and(|id| !history::oid(id) && !id.bytes().all(|b| b == b'0'))
        {
            return Err(invalid());
        }
    }
    Ok(rows)
}

fn checkout_dir(root: &Path, common: &Path, is_main: bool) -> Result<PathBuf> {
    if is_main {
        paths::main_checkout(root, common)?;
        Ok(common.to_owned())
    } else {
        paths::linked_dir(root, common)
    }
}

fn local_access(
    registry: &WorkspaceRegistry,
    roots: &[PathBuf],
    path: &Path,
    common: &Path,
    is_main: bool,
) -> WorktreeAccess {
    use WorktreeAccess::*;
    if !roots.iter().any(|root| path.starts_with(plain_path(root))) {
        return Restricted;
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !paths::is_link(&meta) => match fs::canonicalize(path) {
            Ok(real) if !registry.is_authorized(&real) || !paths::same(path, &real) => Restricted,
            Ok(real) if checkout_dir(&real, common, is_main).is_ok() => Available,
            _ => Inaccessible,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Missing,
        _ => Inaccessible,
    }
}

impl Catalog {
    pub fn read(
        job: &Job,
        registry: &WorkspaceRegistry,
        path: &str,
        workspace: &WorkspaceEnv,
    ) -> Result<Self> {
        let repo = root(registry, path, workspace)?;
        let (git_dir, bare, shallow) = location(job, &repo)?;
        let entries = entries(job, &repo)?;
        let on_main = !entries.iter().skip(1).any(|entry| {
            if workspace.is_wsl() {
                entry.path == repo.git_path
            } else {
                paths::same(Path::new(&entry.path), &repo.local_path)
            }
        });
        let (common, roots) = if workspace.is_wsl() {
            (None, Vec::new())
        } else {
            let common = fs::canonicalize(repo.local_path.join(&git_dir))?;
            if bare {
                if repo.local_path != common {
                    return Err(GitError::Unsupported(CHANGED));
                }
            } else {
                checkout_dir(&repo.local_path, &common, on_main)?;
            }
            (Some(common), registry.inspection_roots())
        };
        let mut rows = Vec::with_capacity(entries.len());
        for entry in entries {
            job.check()?;
            let mut path = Some(entry.path);
            if entry.is_main && !entry.bare {
                if on_main {
                    path = Some(repo.git_path.clone());
                } else if let Some(common) = &common {
                    if path
                        .as_deref()
                        .is_some_and(|p| paths::same(Path::new(p), common))
                    {
                        let mut matches = roots.iter().filter(|root| {
                            root.to_str().is_some() && paths::main_checkout(root, common).is_ok()
                        });
                        path = matches.next().map(|root| display_path(root));
                        if matches.next().is_some() {
                            path = None;
                        }
                    }
                } else if path.as_deref() == Some(git_dir.as_str()) {
                    path = None;
                }
            }
            let access = match (&path, &common) {
                (None, _) => WorktreeAccess::UnknownMain,
                (Some(path), Some(common)) if !entry.bare => {
                    local_access(registry, &roots, Path::new(path), common, entry.is_main)
                }
                _ => WorktreeAccess::MetadataOnly,
            };
            rows.push(WorktreeIdentity {
                path,
                head: entry.head.filter(|id| history::oid(id)),
                branch: entry.branch,
                detached: entry.detached,
                bare: entry.bare,
                locked: entry.locked,
                prunable: entry.prunable,
                is_main: entry.is_main,
                access,
            });
        }
        if !rows
            .iter()
            .any(|row| row.path.as_deref() == Some(repo.git_path.as_str()))
        {
            return Err(GitError::Unsupported(CHANGED));
        }
        Ok(Self {
            repo,
            common,
            rows,
            shallow,
        })
    }

    pub fn find(&self, path: &str) -> Result<&WorktreeIdentity> {
        let mut found = self
            .rows
            .iter()
            .filter(|row| row.path.as_deref() == Some(path));
        let row = found.next().ok_or(GitError::Unsupported(CHANGED))?;
        if found.next().is_some() {
            return Err(GitError::Unsupported(CHANGED));
        }
        Ok(row)
    }

    pub fn common_dir(&self) -> Result<&Path> {
        self.common.as_deref().ok_or(GitError::Unsupported(CHANGED))
    }

    pub fn checkout(
        &self,
        registry: &WorkspaceRegistry,
        row: &WorktreeIdentity,
    ) -> Result<(ResolvedGitDirectory, PathBuf)> {
        if row.access != WorktreeAccess::Available || row.bare {
            return Err(GitError::Unsupported(
                "Open the checkout in an authorized local workspace.",
            ));
        }
        let path = row.path.as_deref().ok_or(GitError::Unsupported(CHANGED))?;
        let repo = root(registry, path, &self.repo.workspace)?;
        let dir = checkout_dir(&repo.local_path, self.common_dir()?, row.is_main)?;
        Ok((repo, dir))
    }
}
