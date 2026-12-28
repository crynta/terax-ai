use super::*;
use crate::modules::{
    fs::to_canon,
    git,
    workspace::{WorkspaceEnv, WorkspaceRegistry},
    workspace_state,
};

pub(super) fn resolve(app: &AppHandle, workspace: &Workspace) -> Result<Location> {
    let registry = app.state::<WorkspaceRegistry>();
    let unsupported = || {
        error(
            Code::UnsupportedWorkspace,
            "Select a local workspace or existing task",
        )
    };
    let active = || workspace_state::active_local_root(app).ok_or_else(unsupported);
    let mut task_id = None;
    let path = match workspace {
        Workspace::Cwd { path } => path.clone(),
        Workspace::Project => active()?,
        Workspace::Task { id } => {
            let home = dirs::home_dir().ok_or_else(unsupported)?;
            let tasks =
                git::task_worktree::list(&registry, &active()?, &WorkspaceEnv::Local, &home)
                    .map_err(|_| unsupported())?;
            task_id = Some(id.clone());
            tasks
                .into_iter()
                .find(|t| t.id == *id)
                .ok_or_else(|| error(Code::NotFound, "Unknown task"))?
                .path
        }
        Workspace::NewTask { .. } => return Err(unsupported()),
    };
    authorized(&registry, &path, task_id)
}

#[cfg(unix)]
pub(super) fn reader_root(cwd: &std::path::Path) -> Result<()> {
    let blocked = || {
        error(Code::OutOfProject,
        "Open a project folder in Terax and start Codex there. A file reader cannot work from Home, a protected folder or an agent profile.")
    };
    crate::modules::fs::check_ai_path(cwd).map_err(|_| blocked())?;
    let home = dirs::home_dir()
        .and_then(|path| path.canonicalize().ok())
        .ok_or_else(blocked)?;
    if home.starts_with(cwd) {
        return Err(blocked());
    }
    for agent in ["codex", "claude"] {
        let default = home.join(format!(".{agent}"));
        let config = crate::modules::agent::config_path(agent).map_err(|_| blocked())?;
        let profile = config.parent().ok_or_else(blocked)?;
        if overlaps_profile(cwd, &default) || (profile != default && overlaps_profile(cwd, profile))
        {
            return Err(blocked());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn overlaps_profile(cwd: &std::path::Path, profile: &std::path::Path) -> bool {
    let overlaps = |path: &std::path::Path| cwd.starts_with(path) || path.starts_with(cwd);
    overlaps(profile) || std::fs::canonicalize(profile).is_ok_and(|path| overlaps(&path))
}

#[cfg(unix)]
#[test]
fn readers_exclude_profile_roots_ancestors_and_descendants() {
    use std::path::Path;
    let profile = Path::new("/home/test/.codex");
    for path in [
        "/",
        "/home/test",
        "/home/test/.codex",
        "/home/test/.codex/sessions",
    ] {
        assert!(overlaps_profile(Path::new(path), profile));
    }
    for path in ["/home/test/project", "/home/test/.codex-project"] {
        assert!(!overlaps_profile(Path::new(path), profile));
    }
    assert!(reader_root(Path::new("/home/test/.ssh")).is_err());
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().canonicalize().unwrap();
    let target = real.join("relocated");
    let link = real.join(".codex");
    std::fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(overlaps_profile(&real, &link));
    assert!(overlaps_profile(&target.join("sessions"), &link));
    assert!(!overlaps_profile(&real.join("code"), &link));
}

#[cfg(unix)]
pub(super) fn task(
    registry: &WorkspaceRegistry,
    home: &std::path::Path,
    lead: &Location,
    name: &str,
) -> Result<(Location, String)> {
    let root = if registry.is_authorized(std::path::Path::new(&lead.project)) {
        &lead.project
    } else {
        &lead.cwd
    };
    let t = git::task_worktree::for_agent(registry, root, &lead.cwd, home, name)
        .map_err(|e| error(Code::InvalidRequest, e.to_string()))?;
    let loc = authorized(registry, &t.path, t.id)?;
    if loc.project != lead.project {
        return Err(error(
            Code::OutOfProject,
            "Worktree does not belong to this project.",
        ));
    }
    let mode = if t.existing { "Reused" } else { "Created" };
    let dirty = if t.dirty {
        " The lead has uncommitted changes. They are not included in the worker checkout."
    } else {
        ""
    };
    Ok((
        loc,
        format!(" {mode} {} on branch {}.{dirty}", t.path, t.branch),
    ))
}
pub(super) fn authorized(
    registry: &WorkspaceRegistry,
    path: &str,
    task_id: Option<String>,
) -> Result<Location> {
    let outside = || error(Code::OutOfProject, "Directory outside authorized workspace");
    if !std::path::Path::new(path).is_absolute()
        || path
            .replace('\\', "/")
            .to_ascii_lowercase()
            .starts_with("//wsl")
    {
        return Err(error(
            Code::UnsupportedWorkspace,
            "Expected absolute local directory",
        ));
    }
    let dir = std::fs::canonicalize(path).map_err(|_| outside())?;
    if !dir.is_dir() || !registry.is_authorized(&dir) {
        return Err(outside());
    }
    let root = registry.containing_root(&dir).ok_or_else(outside)?;
    let cwd = to_canon(&dir);
    let project = if dir
        .ancestors()
        .take_while(|p| p.starts_with(&root))
        .any(|p| p.join(".git").exists())
    {
        let repo = git::utils::authorized_repo_root(registry, &cwd, &WorkspaceEnv::Local)
            .map_err(|_| outside())?;
        let common = git::common_dir(&repo).map_err(|_| outside())?;
        to_canon(common.parent().ok_or_else(outside)?)
    } else {
        to_canon(root)
    };
    Ok(Location {
        project,
        cwd,
        task_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_authorized_directories_share_the_project() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("project");
        let child = root.join("sub");
        std::fs::create_dir_all(&child).unwrap();
        let registry = WorkspaceRegistry::default();
        let canonical = registry.authorize(&root).unwrap();
        assert_eq!(
            authorized(&registry, &to_canon(&child), None)
                .unwrap()
                .project,
            to_canon(canonical)
        );
        assert_eq!(
            authorized(&registry, &to_canon(root.join("..")), None)
                .unwrap_err()
                .code,
            Code::OutOfProject
        );
    }
}

#[cfg(test)]
#[test]
fn authorized_linked_worktree_has_the_main_project_identity() {
    use git::testutil::{scratch, TestRepo};
    let repo = TestRepo::new();
    repo.write("file", "contents");
    repo.commit_all("initial");
    let (_temp, base) = scratch();
    let linked = base.join("linked");
    repo.git(&["worktree", "add", "--detach", &to_canon(&linked), "HEAD"]);
    repo.registry
        .authorize_derived(&linked, &repo.root)
        .unwrap();
    let main = authorized(&repo.registry, &repo.path(), None).unwrap();
    let worker = authorized(&repo.registry, &to_canon(&linked), Some("task".into())).unwrap();
    assert_eq!(worker.project, main.project);
    assert_ne!(worker.cwd, main.cwd);
    repo.registry.revoke_derived(&linked);
    assert!(authorized(&repo.registry, &to_canon(&linked), None).is_err());
}

#[cfg(unix)]
#[test]
fn task_from_linked_lead_uses_its_commit_and_reopens_without_copying_dirty_files() {
    use git::testutil::{scratch, TestRepo};
    let r = TestRepo::new();
    r.write("tracked", "one");
    r.commit_all("one");
    let (_tmp, home) = scratch();
    let lead = home.join("lead");
    r.git(&["worktree", "add", "--detach", &to_canon(&lead), "HEAD"]);
    r.registry.authorize_derived(&lead, &r.root).unwrap();
    r.write("tracked", "two");
    r.commit_all("two");
    std::fs::write(lead.join("tracked"), "dirty").unwrap();
    let loc = authorized(&r.registry, &to_canon(&lead), None).unwrap();
    let (created, info) = task(&r.registry, &home, &loc, "parallel").unwrap();
    assert!(info.contains("uncommitted") && info.contains("terax/parallel"));
    assert_eq!(
        std::fs::read_to_string(std::path::Path::new(&created.cwd).join("tracked")).unwrap(),
        "one"
    );
    assert_eq!(
        task(&r.registry, &home, &loc, "parallel").unwrap().0.cwd,
        created.cwd
    );
    assert!(task(&r.registry, &home, &loc, "../bad").is_err());
}
