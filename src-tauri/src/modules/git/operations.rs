use std::ffi::{OsStr, OsString};
use std::path::Path;

use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::parser::parse_porcelain_v2;
use crate::modules::git::process::{
    ensure_git_available, ensure_success, git_show_text, git_stdout_line_opt, git_stdout_lines,
    read_text_file, run_git, run_git_capped,
};
use crate::modules::git::types::{
    DiscardEntry, GitBranchEntry, GitBranchListResult, GitCommitFileChange, GitCommitResult,
    GitDiffContentResult, GitDiffResult, GitHistoryCursor, GitHistoryPage, GitLogEntry, GitOutput,
    GitPanelSnapshot, GitPushResult, GitRepoInfo, GitStatusSnapshot, TextSource,
    DEFAULT_TIMEOUT_SECS, NETWORK_TIMEOUT_SECS,
};
use crate::modules::git::untracked;
use crate::modules::git::utils::{
    authorized_repo_root, canonical_dir, resolve_within_repo, split_upstream, ResolvedGitDirectory,
};
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

pub fn resolve_repo(
    registry: &WorkspaceRegistry,
    cwd: &str,
    workspace: &WorkspaceEnv,
) -> Result<Option<GitRepoInfo>> {
    let cwd = canonical_dir(registry, cwd, workspace)?;
    if !registry.is_authorized(&cwd.local_path) {
        return Err(GitError::PathOutsideWorkspace(cwd.local_path));
    }
    ensure_git_available(&cwd.workspace)?;
    resolve_repo_in_authorized(registry, &cwd)
}

fn resolve_repo_in_authorized(
    registry: &WorkspaceRegistry,
    cwd: &ResolvedGitDirectory,
) -> Result<Option<GitRepoInfo>> {
    let Some(root_line) = git_stdout_line_opt(
        &cwd.workspace,
        &cwd.git_path,
        ["rev-parse", "--show-toplevel"],
    )?
    else {
        return Ok(None);
    };
    let canonical_root = canonical_dir(registry, &root_line, &cwd.workspace)?;
    if !registry.is_authorized(&canonical_root.local_path) {
        return Err(GitError::PathOutsideWorkspace(canonical_root.local_path));
    }

    let head = match git_stdout_lines(
        &canonical_root.workspace,
        &canonical_root.git_path,
        ["rev-parse", "--abbrev-ref", "HEAD"],
    )?
    .into_iter()
    .next()
    {
        Some(h) => h,
        None => git_stdout_line_opt(
            &canonical_root.workspace,
            &canonical_root.git_path,
            ["symbolic-ref", "--short", "HEAD"],
        )?
        .ok_or(GitError::CommandFailed {
            context: "failed to resolve HEAD",
            detail: String::new(),
        })?,
    };

    let upstream = git_stdout_line_opt(
        &canonical_root.workspace,
        &canonical_root.git_path,
        ["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )?;

    Ok(Some(GitRepoInfo {
        repo_root: canonical_root.git_path,
        branch: head.clone(),
        upstream,
        is_detached: head == "HEAD",
    }))
}

pub fn panel_snapshot(
    registry: &WorkspaceRegistry,
    cwd: &str,
    workspace: &WorkspaceEnv,
) -> Result<GitPanelSnapshot> {
    let cwd = canonical_dir(registry, cwd, workspace)?;
    if !registry.is_authorized(&cwd.local_path) {
        return Err(GitError::PathOutsideWorkspace(cwd.local_path));
    }
    ensure_git_available(&cwd.workspace)?;
    let Some(root_line) = git_stdout_line_opt(
        &cwd.workspace,
        &cwd.git_path,
        ["rev-parse", "--show-toplevel"],
    )?
    else {
        return Ok(GitPanelSnapshot {
            repo: None,
            status: None,
        });
    };
    let canonical_root = canonical_dir(registry, &root_line, &cwd.workspace)?;
    if !registry.is_authorized(&canonical_root.local_path) {
        return Err(GitError::PathOutsideWorkspace(canonical_root.local_path));
    }

    let status = status_inner(&canonical_root)?;
    let repo = GitRepoInfo {
        repo_root: canonical_root.git_path.clone(),
        branch: status.branch.clone(),
        upstream: status.upstream.clone(),
        is_detached: status.is_detached,
    };
    Ok(GitPanelSnapshot {
        repo: Some(repo),
        status: Some(status),
    })
}

pub fn status(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
) -> Result<GitStatusSnapshot> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    status_inner(&repo_root)
}

fn status_inner(repo_root: &ResolvedGitDirectory) -> Result<GitStatusSnapshot> {
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        [
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=normal",
        ],
        DEFAULT_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git status failed")?;

    let stdout = std::str::from_utf8(&output.stdout).unwrap_or("");
    let parsed = parse_porcelain_v2(stdout);
    let files = untracked::expand_untracked_dirs(parsed.files, |dir, budget| {
        list_untracked_in(repo_root, dir, budget)
    });

    Ok(GitStatusSnapshot {
        repo_root: repo_root.git_path.clone(),
        branch: parsed.branch,
        upstream: parsed.upstream,
        ahead: parsed.ahead,
        behind: parsed.behind,
        is_detached: parsed.is_detached,
        truncated: output.truncated,
        changed_files: files,
    })
}

/// Files git reports as untracked (and not ignored) under `dir`, or `None` when
/// there are more than `budget` or the listing fails. The walk is abandoned as
/// soon as the output exceeds what `budget` entries could need.
fn list_untracked_in(
    repo_root: &ResolvedGitDirectory,
    dir: &str,
    budget: usize,
) -> Option<Vec<String>> {
    let output = run_git_capped(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        [
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--full-name",
            "--",
            dir,
        ],
        DEFAULT_TIMEOUT_SECS,
        untracked::LISTING_CAP_BYTES,
    )
    .ok()?;
    if output.truncated || output.timed_out {
        return None;
    }
    // A listing that was cut short by the cap above reports exit failure.
    if output.exit_code != Some(0) {
        return None;
    }
    untracked::parse_listing(&output.stdout, budget)
}

pub fn diff(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    path: Option<&str>,
    staged: bool,
    workspace: &WorkspaceEnv,
) -> Result<GitDiffResult> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    diff_inner(&repo_root, path, staged)
}

fn diff_inner(
    repo_root: &ResolvedGitDirectory,
    path: Option<&str>,
    staged: bool,
) -> Result<GitDiffResult> {
    let mut args: Vec<OsString> = vec!["diff".into(), "--no-ext-diff".into()];
    if staged {
        args.push("--cached".into());
    }
    let pathspec = match path.filter(|p| !p.is_empty()) {
        Some(p) => Some(pathspec_from_input(&repo_root.local_path, p)?),
        None => None,
    };
    if let Some(spec) = pathspec.as_ref() {
        args.push("--".into());
        args.push(spec.clone().into());
    }
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        args,
        DEFAULT_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git diff failed")?;

    let diff_text = match String::from_utf8(output.stdout) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(&e.into_bytes()).into_owned(),
    };
    Ok(GitDiffResult {
        diff_text,
        truncated: output.truncated,
    })
}

pub fn diff_content(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    path: &str,
    staged: bool,
    original_path: Option<&str>,
    workspace: &WorkspaceEnv,
) -> Result<GitDiffContentResult> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    let worktree_path = resolve_within_repo(&repo_root.local_path, path)?;
    let rel_path = pathspec(&repo_root.local_path, &worktree_path);

    let original_rel = match original_path {
        Some(orig) if !orig.is_empty() => {
            let resolved = resolve_within_repo(&repo_root.local_path, orig)?;
            Some(pathspec(&repo_root.local_path, &resolved))
        }
        _ => None,
    };

    let original = if staged {
        let spec = original_rel.as_deref().unwrap_or(&rel_path);
        git_show_text(
            &repo_root.workspace,
            &repo_root.git_path,
            &format!("HEAD:{spec}"),
        )?
    } else {
        git_show_text(
            &repo_root.workspace,
            &repo_root.git_path,
            &format!(":{rel_path}"),
        )?
    };
    let modified = if staged {
        git_show_text(
            &repo_root.workspace,
            &repo_root.git_path,
            &format!(":{rel_path}"),
        )?
    } else {
        read_text_file(&worktree_path)?
    };
    let patch = diff_inner(&repo_root, Some(&rel_path), staged)?;
    let is_binary =
        matches!(original, TextSource::Binary) || matches!(modified, TextSource::Binary);

    Ok(GitDiffContentResult {
        original_content: original.into_text(),
        modified_content: modified.into_text(),
        is_binary,
        fallback_patch: patch.diff_text,
        truncated: patch.truncated,
    })
}

pub fn stage(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    paths: &[String],
    workspace: &WorkspaceEnv,
) -> Result<()> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    if paths.is_empty() {
        return Ok(());
    }
    let mut selected = index_paths(&repo_root, paths)?;
    let mut replaced = replaced_files(&repo_root, paths, &selected)?;
    check_index_selection(&repo_root, &selected, false)?;
    if !replaced.is_empty() {
        let staged = run_git(
            &repo_root.workspace,
            Some(&repo_root.git_path),
            index_args(
                &[
                    "diff",
                    "--cached",
                    "--quiet",
                    "--no-renames",
                    "--ita-visible-in-index",
                ],
                &replaced,
            ),
            DEFAULT_TIMEOUT_SECS,
        )?;
        if staged.exit_code == Some(1) {
            return Err(GitError::command(
                "git add",
                "a selected file was staged before it became a directory",
            ));
        }
        ensure_success(&staged, "git diff --cached failed")?;
        let parents: std::collections::HashSet<_> = selected
            .iter()
            .flat_map(|p| p.match_indices('/').map(|(i, _)| &p[..i]))
            .collect();
        let implicit: std::collections::HashSet<_> = replaced
            .iter()
            .filter(|p| parents.contains(p.as_str()))
            .cloned()
            .collect();
        selected.retain(|p| !implicit.contains(p));
        replaced.retain(|p| !implicit.contains(p));
    }
    let args = if replaced.is_empty() {
        index_args(&["add"], &selected)
    } else {
        let mut args = vec!["--no-literal-pathspecs".into(), "add".into(), "--".into()];
        args.extend(selected.iter().map(|p| format!(":(literal){p}")));
        args.extend(replaced.iter().map(|p| format!(":(exclude,literal){p}/")));
        args
    };
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        args,
        DEFAULT_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git add failed")
}

pub fn unstage(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    paths: &[String],
    workspace: &WorkspaceEnv,
) -> Result<()> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    if paths.is_empty() {
        return Ok(());
    }
    let paths = index_paths(&repo_root, paths)?;
    check_index_selection(&repo_root, &paths, true)?;
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        index_args(&["reset", "HEAD"], &paths),
        DEFAULT_TIMEOUT_SECS,
    )?;
    if output.exit_code == Some(0) {
        return Ok(());
    }
    if !looks_like_no_head(&output) || !head_is_unborn(&repo_root)? {
        return ensure_success(&output, "git reset failed");
    }
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        index_args(&["rm", "--cached", "-r"], &paths),
        DEFAULT_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git rm --cached failed")
}

fn index_paths(repo: &ResolvedGitDirectory, paths: &[String]) -> Result<Vec<String>> {
    use crate::modules::git::plumbing::{forward_slashes, relative_spec};

    paths
        .iter()
        .map(|path| {
            let path = forward_slashes(path);
            if path.starts_with(['/', '\\']) || path.contains("//") {
                return Err(GitError::InvalidPath(path));
            }
            let name = path.trim_end_matches('/');
            relative_spec(repo, name)?;
            Ok(name.to_owned())
        })
        .collect()
}

fn replaced_files(
    repo: &ResolvedGitDirectory,
    requested: &[String],
    selected: &[String],
) -> Result<Vec<String>> {
    let mut directories = Vec::new();
    for (request, path) in requested.iter().zip(selected) {
        let is_dir = match std::fs::symlink_metadata(repo.local_path.join(path)) {
            Ok(meta) => meta.is_dir(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(GitError::Io(error)),
        };
        if request.ends_with('/') {
            if !is_dir {
                return Err(GitError::command(
                    "git add",
                    "the selected directory changed",
                ));
            }
        } else if is_dir {
            directories.push(path.clone());
        }
    }
    if directories.is_empty() {
        return Ok(directories);
    }
    let output = run_git(
        &repo.workspace,
        Some(&repo.git_path),
        index_args(&["ls-files", "--stage", "-z"], &directories),
        DEFAULT_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git ls-files failed")?;
    let mut pending: std::collections::HashSet<_> =
        directories.iter().map(String::as_str).collect();
    let mut replaced = Vec::new();
    for row in output.stdout.split(|b| *b == 0) {
        if let Some(tab) = row.iter().position(|b| *b == b'\t') {
            if let Ok(path) = std::str::from_utf8(&row[tab + 1..]) {
                if row[..tab].ends_with(b" 0")
                    && pending.remove(path)
                    && !row.starts_with(b"160000 ")
                {
                    replaced.push(path.to_owned());
                }
            }
        }
    }
    if output.truncated || !output.stdout.ends_with(&[0]) || !pending.is_empty() {
        return Err(GitError::command(
            "git add",
            "a selected file is now a directory. Refresh the file list and select its contents.",
        ));
    }
    Ok(replaced)
}

fn head_is_unborn(repo: &ResolvedGitDirectory) -> Result<bool> {
    let Some(name) = super::branch::current_branch(repo)? else {
        return Ok(false);
    };
    let output = run_git(
        &repo.workspace,
        Some(&repo.git_path),
        [
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{name}"),
        ],
        DEFAULT_TIMEOUT_SECS,
    )?;
    Ok(!output.timed_out && !output.truncated && output.exit_code == Some(1))
}

#[derive(Default)]
struct IndexNames<'a> {
    paths: std::collections::HashSet<&'a [u8]>,
    parents: std::collections::HashSet<&'a str>,
}

impl<'a> IndexNames<'a> {
    fn new(paths: &'a [String]) -> Self {
        let mut names = Self::default();
        for path in paths {
            names
                .parents
                .extend(path.match_indices('/').map(|(i, _)| &path[..i]));
            names.paths.insert(path.as_bytes());
        }
        names
    }

    fn overlaps(&self, name: &[u8]) -> bool {
        std::str::from_utf8(name).is_ok_and(|s| self.parents.contains(s))
            || name
                .iter()
                .enumerate()
                .any(|(i, &b)| b == b'/' && self.paths.contains(&name[..i]))
    }
}

fn check_index_selection(
    repo: &ResolvedGitDirectory,
    paths: &[String],
    include_head: bool,
) -> Result<()> {
    use std::collections::{BTreeMap, HashSet};
    let started = std::time::Instant::now();
    let run = |args: Vec<String>| {
        let remaining = DEFAULT_TIMEOUT_SECS.saturating_sub(started.elapsed().as_secs());
        if remaining == 0 {
            return Err(GitError::TimedOut("git ls-files"));
        }
        run_git_capped(
            &repo.workspace,
            Some(&repo.git_path),
            args,
            remaining,
            crate::modules::git::types::MAX_OUTPUT_BYTES,
        )
    };
    let conflict = || {
        GitError::command(
            "git index",
            "select all affected paths in the file/directory conflict",
        )
    };
    let selected = IndexNames::new(paths);
    let roots: HashSet<_> = paths
        .iter()
        .map(|path| path.split_once('/').map_or(path.as_str(), |(root, _)| root))
        .collect();

    // Add can reuse the index spelling of a directory even when ls-files
    // would not match it. Only the read uses a wider pathspec.
    let case_sensitive = || -> Result<bool> {
        let config = run(["config", "--type=bool", "--get", "core.ignorecase"]
            .map(str::to_owned)
            .into())?;
        if config.truncated || config.timed_out {
            return Err(conflict());
        }
        Ok(match config.exit_code {
            Some(0) => config.stdout.trim_ascii() == b"false",
            Some(1) => config.stderr.is_empty() && config.stdout.is_empty(),
            _ => false,
        })
    };
    let mut command = vec!["--no-literal-pathspecs", "ls-files", "--cached", "-z"];
    if include_head {
        command.push("--with-tree=HEAD");
    }
    let listing = |args: &[&str], names: &[&str], fold: bool| {
        let magic = if fold { "literal,icase" } else { "literal" };
        let mut result: Vec<_> = args.iter().map(|s| s.to_string()).collect();
        result.push("--".into());
        result.extend(names.iter().map(|p| format!(":({magic}){p}")));
        result
    };
    let roots: Vec<_> = roots.into_iter().collect();
    let mut fold = !include_head;
    let mut output = run(listing(&command, &roots, fold))?;
    if include_head
        && output.exit_code != Some(0)
        && !output.truncated
        && !output.timed_out
        && head_is_unborn(repo)?
    {
        command.pop();
        output = run(listing(&command, &roots, false))?;
    }
    if fold && output.truncated && !output.timed_out && case_sensitive()? {
        fold = false;
        if selected.parents.is_empty() {
            output = run(listing(&command, &roots, false))?;
        }
    }

    let mut case_collision = false;
    let lowercase = fold.then(|| {
        paths
            .iter()
            .map(|p| p.to_ascii_lowercase())
            .collect::<Vec<_>>()
    });
    let folded = lowercase.as_deref().map(IndexNames::new);
    let mut normalized: Vec<u8> = Vec::new();
    let mut inspect = |out: &GitOutput| {
        ensure_success(out, "git ls-files failed")?;
        if out.truncated || (!out.stdout.is_empty() && !out.stdout.ends_with(&[0])) {
            return Err(GitError::command(
                "git ls-files",
                "could not verify index paths",
            ));
        }
        for name in out.stdout.split(|&b| b == 0) {
            if name.is_empty() || selected.paths.contains(name) {
                continue;
            }
            if selected.overlaps(name) {
                return Err(conflict());
            }
            if case_collision {
                continue;
            }
            if let Some(keys) = &folded {
                normalized.clear();
                normalized.extend_from_slice(name);
                normalized.make_ascii_lowercase();
                case_collision =
                    keys.paths.contains(normalized.as_slice()) || keys.overlaps(&normalized);
            }
        }
        Ok(())
    };
    if output.truncated && !output.timed_out && !selected.parents.is_empty() {
        let names: Vec<_> = paths.iter().map(String::as_str).collect();
        output = run(listing(&command, &names, fold))?;
        let mut levels = BTreeMap::<_, Vec<&str>>::new();
        for parent in &selected.parents {
            if !selected.paths.contains(parent.as_bytes()) {
                levels
                    .entry(parent.matches('/').count())
                    .or_default()
                    .push(parent);
            }
        }
        for (depth, group) in levels {
            let mut args = listing(&command, &group, fold);
            args.push(format!(":(glob,exclude){}**", "*/".repeat(depth + 1)));
            inspect(&run(args)?)?;
        }
    }
    inspect(&output)?;
    if case_collision && !case_sensitive()? {
        return Err(conflict());
    }
    Ok(())
}

fn index_args(command: &[&str], paths: &[String]) -> Vec<String> {
    let mut args = vec!["--literal-pathspecs".to_owned()];
    args.extend(command.iter().copied().map(str::to_owned));
    args.push("--".into());
    args.extend_from_slice(paths);
    args
}

fn looks_like_no_head(output: &GitOutput) -> bool {
    let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    stderr.contains("ambiguous argument 'head'")
        || stderr.contains("unknown revision")
        || stderr.contains("does not have any commits yet")
        || stderr.contains("bad revision 'head'")
}

pub fn discard(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    entries: &[DiscardEntry],
    workspace: &WorkspaceEnv,
) -> Result<()> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    if entries.is_empty() {
        return Ok(());
    }

    let mut tracked: Vec<String> = Vec::with_capacity(entries.len());
    let mut untracked: Vec<String> = Vec::new();
    for entry in entries {
        let resolved = pathspec_from_input(&repo_root.local_path, &entry.path)?;
        if entry.untracked {
            untracked.push(resolved);
        } else {
            tracked.push(resolved);
        }
    }

    if !tracked.is_empty() {
        let mut args: Vec<OsString> = vec!["restore".into(), "--worktree".into(), "--".into()];
        for p in &tracked {
            args.push(p.clone().into());
        }
        let output = run_git(
            &repo_root.workspace,
            Some(&repo_root.git_path),
            args,
            DEFAULT_TIMEOUT_SECS,
        )?;
        ensure_success(&output, "git restore failed")?;
    }

    if !untracked.is_empty() {
        let mut args: Vec<OsString> = vec!["clean".into(), "-f".into(), "-d".into(), "--".into()];
        for p in &untracked {
            args.push(p.clone().into());
        }
        let output = run_git(
            &repo_root.workspace,
            Some(&repo_root.git_path),
            args,
            DEFAULT_TIMEOUT_SECS,
        )?;
        ensure_success(&output, "git clean failed")?;
    }

    Ok(())
}

pub fn commit(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    message: &str,
    amend: bool,
    workspace: &WorkspaceEnv,
) -> Result<GitCommitResult> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    let trimmed = message.trim();
    let mut args = vec!["commit"];
    if amend {
        args.push("--amend");
    }
    if !trimmed.is_empty() {
        args.extend(["-m", trimmed]);
    } else if amend {
        args.push("--no-edit");
    } else {
        return Err(GitError::EmptyCommitMessage);
    }

    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        args,
        DEFAULT_TIMEOUT_SECS,
    )?;
    if output.exit_code != Some(0) && nothing_to_commit(&output) {
        return Err(GitError::command("git commit", "nothing staged"));
    }
    ensure_success(&output, "git commit failed")?;

    let combined = git_stdout_lines(
        &repo_root.workspace,
        &repo_root.git_path,
        ["show", "-s", "--format=%H%n%s", "HEAD"],
    )?;
    let sha = combined.first().cloned().ok_or(GitError::CommandFailed {
        context: "failed to resolve commit sha",
        detail: String::new(),
    })?;
    let summary = combined.get(1).cloned().unwrap_or_default();

    Ok(GitCommitResult {
        commit_sha: sha,
        summary,
    })
}

pub fn push(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    set_upstream: bool,
    workspace: &WorkspaceEnv,
) -> Result<GitPushResult> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;

    let upstream = git_stdout_line_opt(
        &repo_root.workspace,
        &repo_root.git_path,
        ["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )?;
    if upstream.is_none() {
        if !set_upstream {
            return Err(GitError::NoUpstream);
        }
        return push_set_upstream(&repo_root);
    }

    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        ["push"],
        NETWORK_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git push failed")?;

    let upstream = upstream.unwrap();
    let (remote, branch) = split_upstream(&upstream);
    Ok(GitPushResult {
        remote,
        branch,
        pushed: true,
    })
}

/// First push of a branch that has no upstream: `git push -u <remote> <branch>`
/// to the remote git is configured to push the branch to (`pushRemote`, then
/// `remote.pushDefault`), else `origin`, else the only remote.
fn push_set_upstream(repo_root: &ResolvedGitDirectory) -> Result<GitPushResult> {
    let branch = crate::modules::git::branch::current_branch(repo_root)?.ok_or_else(|| {
        GitError::command("git push", "HEAD is detached; check out a branch first")
    })?;
    let remotes = crate::modules::git::branch::list_remotes(repo_root)?;
    let remote = crate::modules::git::branch::push_remote_for(repo_root, &branch, &remotes)?
        .ok_or_else(|| {
            GitError::command(
                "git push",
                if remotes.is_empty() {
                    "no remote is configured"
                } else {
                    "no usable push remote: check branch.<name>.pushRemote and remote.pushDefault, or push once from the terminal"
                },
            )
        })?;
    crate::modules::git::plumbing::check_branch_name(repo_root, &branch)?;
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        set_upstream_args(&remote, &branch),
        NETWORK_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git push failed")?;
    Ok(GitPushResult {
        remote: Some(remote),
        branch: Some(branch),
        pushed: true,
    })
}

/// `--` ends option parsing, so neither name can ever be read as a flag, and the
/// branch is a fully qualified refspec: a tag of the same name would otherwise
/// make a short `<branch>` ambiguous and the push fail.
fn set_upstream_args(remote: &str, branch: &str) -> Vec<String> {
    let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
    ["push", "--set-upstream", "--", remote, refspec.as_str()]
        .into_iter()
        .map(str::to_string)
        .collect()
}

const LOG_FORMAT: &str = "%H%x1f%an%x1f%ae%x1f%at%x1f%P%x1f%s";
const MAX_LOG_LIMIT: u32 = 200;

pub fn log(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    limit: u32,
    before_sha: Option<&str>,
    workspace: &WorkspaceEnv,
) -> Result<Vec<GitLogEntry>> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    let cursor = match before_sha {
        Some(sha) if !sha.is_empty() => {
            if !sha_is_safe(sha) {
                return Err(GitError::command("git log", "invalid cursor sha"));
            }
            Some(format!("{sha}^"))
        }
        _ => None,
    };
    read_log(
        &repo_root,
        limit.clamp(1, MAX_LOG_LIMIT),
        cursor.as_deref(),
        0,
        false,
    )
}

pub fn history_page(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    limit: u32,
    cursor: Option<GitHistoryCursor>,
    workspace: &WorkspaceEnv,
) -> Result<GitHistoryPage> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    let full_sha = |sha: &str| matches!(sha.len(), 40 | 64) && sha_is_safe(sha);
    let (head, offset, mut graph) = match cursor {
        Some(cursor) => {
            if cursor.offset == 0 || !full_sha(&cursor.head) || !cursor.graph.is_valid(full_sha) {
                return Err(GitError::command(
                    "git log",
                    "invalid history cursor or oversized graph",
                ));
            }
            (Some(cursor.head), cursor.offset, cursor.graph)
        }
        None => (None, 0, Default::default()),
    };

    // Keep the revision walk rooted at the original head. Walking from the
    // last commit's first parent loses other branches still pending at the cut.
    let limit = limit.clamp(1, MAX_LOG_LIMIT);
    let mut commits = read_log(&repo_root, limit + 1, head.as_deref(), offset, true)?;
    let rows = terax_state::history::layout_graph(
        commits
            .iter()
            .take(limit as usize)
            .map(|commit| (commit.sha.as_str(), commit.parents.as_slice())),
        &mut graph,
    )
    .map_err(|error| GitError::command("git log", error.to_string()))?;
    let page_len = rows.len();
    let has_more = commits.len() > page_len;
    commits.truncate(page_len);
    let rail_width = graph.rail_width();
    let next_cursor = if has_more {
        let head = head
            .or_else(|| commits.first().map(|commit| commit.sha.clone()))
            .filter(|head| full_sha(head))
            .ok_or_else(|| GitError::command("git log", "cannot continue history page"))?;
        if page_len == 0 || !graph.is_valid(full_sha) {
            return Err(GitError::command(
                "git log",
                "cannot continue history graph",
            ));
        }
        let offset = offset
            .checked_add(page_len as u32)
            .ok_or_else(|| GitError::command("git log", "history cursor overflow"))?;
        Some(GitHistoryCursor {
            head,
            offset,
            graph,
        })
    } else {
        None
    };
    Ok(GitHistoryPage {
        commits,
        rows,
        rail_width,
        next_cursor,
    })
}

fn read_log(
    repo_root: &ResolvedGitDirectory,
    count: u32,
    revision: Option<&str>,
    offset: u32,
    graph_order: bool,
) -> Result<Vec<GitLogEntry>> {
    let count_arg = format!("--max-count={count}");
    let format_arg = format!("--format={LOG_FORMAT}");
    let skip_arg = format!("--skip={offset}");
    let mut args: Vec<&OsStr> = vec![
        OsStr::new("log"),
        OsStr::new("--no-color"),
        OsStr::new("--shortstat"),
        OsStr::new(&count_arg),
        OsStr::new(&format_arg),
    ];
    if graph_order {
        args.push(OsStr::new("--date-order"));
    }
    if offset > 0 {
        args.push(OsStr::new(&skip_arg));
    }
    if let Some(spec) = revision {
        args.push(OsStr::new(spec));
    }
    args.push(OsStr::new("--"));
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        args,
        DEFAULT_TIMEOUT_SECS,
    )?;
    if output.timed_out {
        return Err(GitError::TimedOut("git log"));
    }
    if output.exit_code != Some(0) {
        let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
        if stderr.contains("does not have any commits yet")
            || stderr.contains("bad default revision")
            || stderr.contains("unknown revision")
            || stderr.contains("ambiguous argument 'head'")
        {
            return Ok(Vec::new());
        }
        return ensure_success(&output, "git log failed").map(|_| Vec::new());
    }
    let stdout = std::str::from_utf8(&output.stdout).unwrap_or("");
    let mut entries: Vec<GitLogEntry> = Vec::with_capacity(count as usize);
    // Lines we get back interleave:
    //   <sha>\x1f<author>\x1f<email>\x1f<ts>\x1f<parents>\x1f<subject>
    //   <blank>
    //    5 files changed, 12 insertions(+), 3 deletions(-)
    // Commits without diffstats (root commits, merges with no changes) just
    // skip the shortstat line. Detect commit headers by the presence of
    // the unit-separator we put in the format.
    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if line.contains('\x1f') {
            let mut fields = line.splitn(6, '\x1f');
            let sha = fields.next().unwrap_or("").to_string();
            if !sha_is_safe(&sha) {
                continue;
            }
            let author = fields.next().unwrap_or("").to_string();
            let author_email = fields.next().unwrap_or("").to_string();
            let timestamp = fields.next().unwrap_or("0").parse::<i64>().unwrap_or(0);
            let parents_raw = fields.next().unwrap_or("");
            let parents: Vec<String> = parents_raw
                .split_ascii_whitespace()
                .map(|s| s.to_string())
                .collect();
            let subject = fields.next().unwrap_or("").to_string();
            let short_sha = sha.chars().take(7).collect::<String>();
            entries.push(GitLogEntry {
                sha,
                short_sha,
                author,
                author_email,
                timestamp_secs: timestamp,
                parents,
                subject,
                files_changed: 0,
                insertions: 0,
                deletions: 0,
            });
            continue;
        }
        if let Some(current) = entries.last_mut() {
            if line.contains("file changed") || line.contains("files changed") {
                let (files, ins, del) = parse_shortstat(line);
                current.files_changed = files;
                current.insertions = ins;
                current.deletions = del;
            }
        }
    }
    Ok(entries)
}

pub fn show_commit_diff(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    sha: &str,
    workspace: &WorkspaceEnv,
) -> Result<GitDiffResult> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    if !sha_is_safe(sha) {
        return Err(GitError::command("git show", "invalid commit identifier"));
    }
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        [
            OsStr::new("show"),
            OsStr::new("--no-color"),
            OsStr::new("--no-ext-diff"),
            OsStr::new("--patch-with-stat"),
            OsStr::new(sha),
            OsStr::new("--"),
        ],
        DEFAULT_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git show failed")?;
    let diff_text = match String::from_utf8(output.stdout) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(&e.into_bytes()).into_owned(),
    };
    Ok(GitDiffResult {
        diff_text,
        truncated: output.truncated,
    })
}

fn parse_shortstat(tail: &str) -> (u32, u32, u32) {
    // Looks for a line like " 5 files changed, 12 insertions(+), 3 deletions(-)"
    for line in tail.lines() {
        let trimmed = line.trim();
        if !(trimmed.contains("file changed") || trimmed.contains("files changed")) {
            continue;
        }
        let mut files = 0u32;
        let mut ins = 0u32;
        let mut del = 0u32;
        for part in trimmed.split(',') {
            let part = part.trim();
            let num_str = part.split_ascii_whitespace().next().unwrap_or("0");
            let n: u32 = num_str.parse().unwrap_or(0);
            if part.contains("file") {
                files = n;
            } else if part.contains("insertion") {
                ins = n;
            } else if part.contains("deletion") {
                del = n;
            }
        }
        return (files, ins, del);
    }
    (0, 0, 0)
}

fn sha_is_safe(sha: &str) -> bool {
    !sha.is_empty() && sha.len() <= 64 && sha.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn commit_files(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    sha: &str,
    workspace: &WorkspaceEnv,
) -> Result<Vec<GitCommitFileChange>> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    if !sha_is_safe(sha) {
        return Err(GitError::command("git diff-tree", "invalid commit sha"));
    }

    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        [
            OsStr::new("diff-tree"),
            OsStr::new("--no-commit-id"),
            OsStr::new("-r"),
            OsStr::new("-z"),
            OsStr::new("--name-status"),
            OsStr::new("--numstat"),
            OsStr::new(sha),
        ],
        DEFAULT_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git diff-tree failed")?;

    let (name_status_bytes, numstat_bytes) = split_name_status_numstat(&output.stdout);
    let mut files = parse_diff_tree_name_status(name_status_bytes);
    apply_numstat(&mut files, numstat_bytes);
    Ok(files)
}

fn split_name_status_numstat(bytes: &[u8]) -> (&[u8], &[u8]) {
    let s = std::str::from_utf8(bytes).unwrap_or("");
    let tokens: Vec<(usize, &str)> = s
        .split('\0')
        .scan(0usize, |off, t| {
            let start = *off;
            *off += t.len() + 1;
            Some((start, t))
        })
        .collect();
    let mut split_at = bytes.len();
    for (idx, tok) in tokens.iter().enumerate() {
        if tok.1.contains('\t') {
            split_at = tok.0;
            // Walk back: numstat for R/C with -z emits "<a>\t<r>" then two
            // NUL-separated paths. The two trailing path tokens belong to the
            // numstat block, not name-status.
            let _ = idx;
            break;
        }
    }
    (&bytes[..split_at], &bytes[split_at..])
}

pub fn commit_file_diff(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    sha: &str,
    path: &str,
    original_path: Option<&str>,
    workspace: &WorkspaceEnv,
) -> Result<GitDiffContentResult> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    if !sha_is_safe(sha) {
        return Err(GitError::command("git show", "invalid commit sha"));
    }
    let resolved = resolve_within_repo(&repo_root.local_path, path)?;
    let rel = resolved
        .strip_prefix(&repo_root.local_path)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.replace('\\', "/"));

    let original_rel = match original_path {
        Some(orig) if !orig.is_empty() => {
            let resolved_orig = resolve_within_repo(&repo_root.local_path, orig)?;
            resolved_orig
                .strip_prefix(&repo_root.local_path)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| orig.replace('\\', "/"))
        }
        _ => rel.clone(),
    };

    let parent = git_stdout_line_opt(
        &repo_root.workspace,
        &repo_root.git_path,
        ["rev-parse", &format!("{sha}^")],
    )?;
    let original = match parent.as_deref() {
        Some(p) => git_show_text(
            &repo_root.workspace,
            &repo_root.git_path,
            &format!("{p}:{original_rel}"),
        )?,
        None => TextSource::Missing,
    };
    let modified = git_show_text(
        &repo_root.workspace,
        &repo_root.git_path,
        &format!("{sha}:{rel}"),
    )?;

    let mut diff_args: Vec<OsString> = vec![
        "show".into(),
        "--no-color".into(),
        "--no-ext-diff".into(),
        "--format=".into(),
        "-m".into(),
        "--first-parent".into(),
        sha.into(),
        "--".into(),
    ];
    diff_args.push(rel.clone().into());
    if original_rel != rel {
        diff_args.push(original_rel.clone().into());
    }
    let patch_output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        diff_args,
        DEFAULT_TIMEOUT_SECS,
    )?;
    ensure_success(&patch_output, "git show <commit> -- <path> failed")?;
    let patch_text = match String::from_utf8(patch_output.stdout) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(&e.into_bytes()).into_owned(),
    };

    let is_binary =
        matches!(original, TextSource::Binary) || matches!(modified, TextSource::Binary);

    Ok(GitDiffContentResult {
        original_content: original.into_text(),
        modified_content: modified.into_text(),
        is_binary,
        fallback_patch: patch_text,
        truncated: patch_output.truncated,
    })
}

pub fn remote_url(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    name: &str,
    workspace: &WorkspaceEnv,
) -> Result<Option<String>> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    if name.is_empty() || name.len() > 64 || !name.chars().all(is_remote_name_char) {
        return Ok(None);
    }
    git_stdout_line_opt(
        &repo_root.workspace,
        &repo_root.git_path,
        ["config", "--get", &format!("remote.{name}.url")],
    )
}

fn is_remote_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'
}

fn parse_diff_tree_name_status(bytes: &[u8]) -> Vec<GitCommitFileChange> {
    let s = std::str::from_utf8(bytes).unwrap_or("");
    let mut tokens = s.split('\0').filter(|t| !t.is_empty());
    let mut files: Vec<GitCommitFileChange> = Vec::new();
    while let Some(status_tok) = tokens.next() {
        let status_char = status_tok.chars().next().unwrap_or(' ');
        if status_char == 'R' || status_char == 'C' {
            let original = match tokens.next() {
                Some(v) => v.to_string(),
                None => break,
            };
            let new_path = match tokens.next() {
                Some(v) => v.to_string(),
                None => break,
            };
            files.push(GitCommitFileChange {
                path: new_path,
                original_path: Some(original),
                status: status_char.to_string(),
                status_label: status_label_for(status_char),
                added: 0,
                removed: 0,
                is_binary: false,
            });
        } else {
            let path = match tokens.next() {
                Some(v) => v.to_string(),
                None => break,
            };
            files.push(GitCommitFileChange {
                path,
                original_path: None,
                status: status_char.to_string(),
                status_label: status_label_for(status_char),
                added: 0,
                removed: 0,
                is_binary: false,
            });
        }
    }
    files
}

fn apply_numstat(files: &mut [GitCommitFileChange], bytes: &[u8]) {
    let s = std::str::from_utf8(bytes).unwrap_or("");
    let tokens: Vec<&str> = s.split('\0').filter(|t| !t.is_empty()).collect();
    let mut idx = 0;
    while idx < tokens.len() {
        let header = tokens[idx];
        idx += 1;
        let mut cols = header.splitn(3, '\t');
        let added_raw = cols.next().unwrap_or("0");
        let removed_raw = cols.next().unwrap_or("0");
        let inline_path = cols.next().unwrap_or("");
        let is_binary = added_raw == "-" && removed_raw == "-";
        let added: u32 = if is_binary {
            0
        } else {
            added_raw.parse().unwrap_or(0)
        };
        let removed: u32 = if is_binary {
            0
        } else {
            removed_raw.parse().unwrap_or(0)
        };

        let (path, original) = if inline_path.is_empty() {
            let original = tokens.get(idx).map(|s| s.to_string()).unwrap_or_default();
            idx += 1;
            let new_path = tokens.get(idx).map(|s| s.to_string()).unwrap_or_default();
            idx += 1;
            (new_path, Some(original))
        } else {
            (inline_path.to_string(), None)
        };

        if path.is_empty() {
            continue;
        }
        if let Some(file) = files.iter_mut().find(|f| f.path == path) {
            file.added = added;
            file.removed = removed;
            file.is_binary = is_binary;
            if file.original_path.is_none() {
                if let Some(orig) = original {
                    if !orig.is_empty() && orig != file.path {
                        file.original_path = Some(orig);
                    }
                }
            }
        }
    }
}

fn status_label_for(c: char) -> String {
    match c {
        'A' => "Added".into(),
        'M' => "Modified".into(),
        'D' => "Deleted".into(),
        'R' => "Renamed".into(),
        'C' => "Copied".into(),
        'T' => "Type changed".into(),
        'U' => "Unmerged".into(),
        _ => format!("Status {c}"),
    }
}

pub fn fetch(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
) -> Result<()> {
    fetch_if(registry, repo_root, workspace, || true)
}

pub(crate) fn fetch_if(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
    should_start: impl FnOnce() -> bool,
) -> Result<()> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    if !should_start() {
        return Ok(());
    }
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        ["fetch", "--prune"],
        NETWORK_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git fetch failed")
}

pub fn pull_ff_only(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
) -> Result<()> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        ["pull", "--ff-only"],
        NETWORK_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git pull --ff-only failed")
}

fn nothing_to_commit(output: &GitOutput) -> bool {
    let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    let stdout = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    stderr.contains("nothing to commit") || stdout.contains("nothing to commit")
}

fn pathspec_from_input(repo_root: &Path, rel: &str) -> Result<String> {
    let resolved = resolve_within_repo(repo_root, rel)?;
    Ok(pathspec(repo_root, &resolved))
}

fn pathspec(repo_root: &Path, absolute: &Path) -> String {
    absolute
        .strip_prefix(repo_root)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| absolute.to_string_lossy().replace('\\', "/"))
}

pub fn list_branches(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
) -> Result<GitBranchListResult> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;

    let mut branches: Vec<GitBranchEntry> = Vec::new();

    let current_branch = git_stdout_line_opt(
        &repo_root.workspace,
        &repo_root.git_path,
        ["rev-parse", "--abbrev-ref", "HEAD"],
    )
    .ok()
    .flatten();
    let is_detached_head = current_branch.as_deref() == Some("HEAD");

    if let Ok(lines) = git_stdout_lines(
        &repo_root.workspace,
        &repo_root.git_path,
        ["branch", "--format=%(refname:short)%00%(HEAD)"],
    ) {
        for line in &lines {
            let mut parts = line.split('\0');
            let name = parts.next().unwrap_or("").to_string();
            let head_marker = parts.next().unwrap_or("");
            let is_head = head_marker == "*";
            if !name.is_empty() {
                branches.push(GitBranchEntry {
                    name,
                    kind: "local".into(),
                    worktree_path: None,
                    is_head,
                    is_detached: is_head && is_detached_head,
                });
            }
        }
    }

    if let Ok(lines) = git_stdout_lines(
        &repo_root.workspace,
        &repo_root.git_path,
        ["worktree", "list", "--porcelain"],
    ) {
        let mut current_worktree: Option<String> = None;
        let mut worktree_branch: Option<String> = None;
        let mut worktree_bare = false;
        let mut head_sha: Option<String> = None;
        for line in &lines {
            if let Some(rest) = line.strip_prefix("worktree ") {
                if let Some(wt_path) = current_worktree.take() {
                    if !worktree_bare {
                        push_worktree(
                            &mut branches,
                            wt_path,
                            worktree_branch.take(),
                            head_sha.take(),
                        );
                    }
                }
                current_worktree = Some(rest.trim().to_string());
                worktree_branch = None;
                worktree_bare = false;
                head_sha = None;
            } else if let Some(rest) = line.strip_prefix("HEAD ") {
                head_sha = Some(rest.trim().to_string());
            } else if let Some(rest) = line.strip_prefix("branch ") {
                let raw = rest.trim();
                worktree_branch = Some(raw.strip_prefix("refs/heads/").unwrap_or(raw).to_string());
            } else if line.starts_with("bare") {
                worktree_bare = true;
            }
        }
        if let Some(wt_path) = current_worktree.take() {
            if !worktree_bare {
                push_worktree(
                    &mut branches,
                    wt_path,
                    worktree_branch.take(),
                    head_sha.take(),
                );
            }
        }
    }

    // Prefer a branch's worktree entry over its local one, except for the current
    // branch: the main worktree is always listed, so !is_head keeps it local.
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut deduped: Vec<GitBranchEntry> = Vec::with_capacity(branches.len());
    for b in branches {
        if let Some(&existing_idx) = seen.get(&b.name) {
            let existing = &deduped[existing_idx];
            let should_replace = b.kind == "worktree"
                && existing.kind == "local"
                && existing.worktree_path.is_none()
                && !existing.is_head;
            if should_replace {
                let is_head = existing.is_head || b.is_head;
                deduped[existing_idx] = GitBranchEntry { is_head, ..b };
            } else if b.is_head && !existing.is_head {
                let mut updated = deduped[existing_idx].clone();
                updated.is_head = true;
                deduped[existing_idx] = updated;
            }
        } else {
            seen.insert(b.name.clone(), deduped.len());
            deduped.push(b);
        }
    }

    deduped.sort_by(|a, b| {
        let kind_ord = |k: &str| if k == "local" { 0u8 } else { 1u8 };
        kind_ord(&a.kind)
            .cmp(&kind_ord(&b.kind))
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(GitBranchListResult { branches: deduped })
}

fn push_worktree(
    branches: &mut Vec<GitBranchEntry>,
    path: String,
    branch: Option<String>,
    head_sha: Option<String>,
) {
    let name = if let Some(ref b) = branch {
        b.clone()
    } else if let Some(ref sha) = head_sha {
        // if detached HEAD with no branch — show shortened SHA as name
        let short = if sha.len() >= 7 {
            &sha[..7]
        } else {
            sha.as_str()
        };
        format!("(detached @ {})", short)
    } else {
        return;
    };
    branches.push(GitBranchEntry {
        name,
        kind: "worktree".into(),
        worktree_path: Some(path),
        is_head: false,
        is_detached: branch.is_none(),
    });
}

pub fn checkout_branch(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    branch_name: &str,
    workspace: &WorkspaceEnv,
) -> Result<()> {
    let repo_root = authorized_repo_root(registry, repo_root, workspace)?;
    ensure_git_available(&repo_root.workspace)?;
    if branch_name.starts_with('-') || branch_name.is_empty() {
        return Err(GitError::InvalidPath(branch_name.into()));
    }
    let output = run_git(
        &repo_root.workspace,
        Some(&repo_root.git_path),
        ["checkout", branch_name],
        DEFAULT_TIMEOUT_SECS,
    )?;
    ensure_success(&output, "git checkout failed")
}

#[cfg(test)]
#[path = "tests/history.rs"]
mod history_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_keeps_changes_to_glob_matching_siblings_unstaged() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.write("report[1].txt", "base");
        repo.write("report1.txt", "base");
        repo.commit_all("reports");
        repo.write("report[1].txt", "selected");
        repo.write("report1.txt", "other");

        stage(
            &repo.registry,
            &repo.path(),
            &["report[1].txt".into()],
            &repo.ws,
        )
        .unwrap();

        assert_eq!(repo.staged("report[1].txt"), "selected");
        assert_eq!(repo.staged("report1.txt"), "base");
        assert_eq!(repo.read("report1.txt"), "other");
    }

    #[cfg(unix)]
    #[test]
    fn unstage_validates_the_parent_but_leaves_the_recreated_link_alone() {
        use crate::modules::git::testutil::{scratch, TestRepo};
        use std::os::unix::fs::symlink;

        let repo = TestRepo::new();
        let (_keep, outside) = scratch();
        let target = outside.join("target");
        std::fs::write(&target, "untouched").unwrap();
        repo.git(&["mv", "README.md", "renamed"]);
        symlink(&target, repo.root.join("README.md")).unwrap();
        symlink(&outside, repo.root.join("external")).unwrap();

        let reset = |paths: &[String]| unstage(&repo.registry, &repo.path(), paths, &repo.ws);
        let before = repo.git(&["ls-files", "-s", "-z"]);
        assert!(reset(&["renamed".into(), "external/target".into()]).is_err());
        assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);

        reset(&["renamed".into(), "README.md".into()]).unwrap();
        assert!(repo.git(&["diff", "--cached", "--name-only"]).is_empty());
        assert_eq!(
            std::fs::read_link(repo.root.join("README.md")).unwrap(),
            target
        );
        assert_eq!(std::fs::read_to_string(target).unwrap(), "untouched");
        assert_eq!(repo.read("renamed"), "# demo\n");
    }

    #[cfg(unix)]
    #[test]
    fn stage_records_the_link_instead_of_its_modified_target() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.write("README.md", "modified");
        std::os::unix::fs::symlink("README.md", repo.root.join("link")).unwrap();
        stage(&repo.registry, &repo.path(), &["link".into()], &repo.ws).unwrap();
        assert_eq!(repo.staged("link"), "README.md");
        assert_eq!(repo.staged("README.md"), "# demo\n");
    }

    #[test]
    fn staging_a_tracked_deletion_leaves_the_replacement_directory_untracked() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.write("entry", "tracked");
        repo.commit_all("file");
        std::fs::remove_file(repo.root.join("entry")).unwrap();
        repo.write("entry/child", "working");
        repo.write("other", "selected");
        stage(
            &repo.registry,
            &repo.path(),
            &["entry".into(), "other".into()],
            &repo.ws,
        )
        .unwrap();
        assert_eq!(
            repo.git(&["diff", "--cached", "--name-status"]),
            "D\tentry\nA\tother\n"
        );
        assert_eq!(repo.read("entry/child"), "working");
        assert_eq!(repo.git(&["ls-files", "--others"]), "entry/child\n");
    }

    #[test]
    fn staged_deletions_do_not_block_adding_the_replacement_path() {
        for (old, new) in [("entry", "entry/child"), ("entry/child", "entry")] {
            let repo = crate::modules::git::testutil::TestRepo::new();
            repo.write(old, "old");
            repo.commit_all("before");
            repo.git(&["rm", "--", old]);
            repo.write(new, "replacement");
            stage(&repo.registry, &repo.path(), &[new.into()], &repo.ws).unwrap();
            assert_eq!(repo.git(&["ls-files", "--", "entry"]), format!("{new}\n"));
            assert_eq!(repo.staged(new), "replacement");
        }
    }

    #[test]
    fn a_replacement_does_not_consume_unselected_index_entries_with_flags() {
        for flag in ["--assume-unchanged", "--skip-worktree", "--intent-to-add"] {
            let repo = crate::modules::git::testutil::TestRepo::new();
            repo.write("entry/child", "working");
            if flag == "--intent-to-add" {
                repo.git(&["add", "-N", "entry/child"]);
            } else {
                repo.commit_all("child");
                repo.git(&["update-index", flag, "entry/child"]);
            }
            let before = repo.git(&["ls-files", "-v", "-s", "-z"]);
            std::fs::remove_file(repo.root.join("entry/child")).unwrap();
            std::fs::remove_dir(repo.root.join("entry")).unwrap();
            repo.write("entry", "replacement");
            assert!(stage(&repo.registry, &repo.path(), &["entry".into()], &repo.ws).is_err());
            assert_eq!(repo.git(&["ls-files", "-v", "-s", "-z"]), before);
            assert_eq!(repo.read("entry"), "replacement");
        }
    }

    #[test]
    fn stage_cannot_lose_a_staged_child_when_its_parent_changes_case() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.git(&["config", "core.ignorecase", "true"]);
        repo.write("folder/child/grand", "base");
        repo.commit_all("child");
        repo.write("folder/child/grand", "staged only");
        repo.git(&["add", "folder/child/grand"]);
        let index = || std::fs::read(repo.root.join(".git/index")).unwrap();
        let before = index();
        std::fs::remove_file(repo.root.join("folder/child/grand")).unwrap();
        std::fs::remove_dir(repo.root.join("folder/child")).unwrap();
        std::fs::remove_dir(repo.root.join("folder")).unwrap();
        repo.write("Folder/child", "replacement");

        assert!(stage(
            &repo.registry,
            &repo.path(),
            &["Folder/child".into()],
            &repo.ws
        )
        .is_err());
        assert_eq!(index(), before);
        assert_eq!(repo.staged("folder/child/grand"), "staged only");
        assert_eq!(repo.read("Folder/child"), "replacement");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stage_keeps_distinct_case_sensitive_directories_separate() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.git(&["config", "core.ignorecase", "false"]);
        repo.write("folder/child/grand", "sibling");
        repo.git(&["add", "folder/child/grand"]);
        repo.write("Folder/child", "selected");
        stage(
            &repo.registry,
            &repo.path(),
            &["Folder/child".into()],
            &repo.ws,
        )
        .unwrap();
        assert_eq!(repo.staged("folder/child/grand"), "sibling");
        assert_eq!(repo.staged("Folder/child"), "selected");
    }

    #[test]
    fn a_tracked_deletion_must_not_silently_exclude_an_explicit_child() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.write("entry", "tracked");
        repo.commit_all("file");
        std::fs::remove_file(repo.root.join("entry")).unwrap();
        repo.write("entry/child", "selected");
        repo.write("entry/other", "unselected");
        stage(
            &repo.registry,
            &repo.path(),
            &["entry".into(), "entry/child".into()],
            &repo.ws,
        )
        .unwrap();
        assert_eq!(repo.staged("entry/child"), "selected");
        assert_eq!(repo.git(&["ls-files", "--others"]), "entry/other\n");
    }

    #[test]
    fn large_staged_siblings_do_not_block_a_single_index_action() {
        use crate::modules::git::testutil::{git_command, TestRepo};
        use crate::modules::git::types::MAX_OUTPUT_BYTES;
        use std::io::Write;
        use std::process::Stdio;

        let repo = TestRepo::new();
        let blob = repo.git(&["rev-parse", "HEAD:README.md"]);
        let prefix = "x".repeat(180);
        let mut update = git_command(&repo.root, &["update-index", "-z", "--index-info"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        {
            let mut input = std::io::BufWriter::new(update.stdin.take().unwrap());
            for i in 0..=MAX_OUTPUT_BYTES / prefix.len() {
                write!(
                    input,
                    "100644 {}\tbulk[1]/siblings/{prefix}{i}\0",
                    blob.trim()
                )
                .unwrap();
            }
            input.flush().unwrap();
        }
        assert!(update.wait().unwrap().success());
        let target = "bulk[1]/selected";
        repo.write(target, "only this file");
        let before = repo.git(&["ls-files", "-s", "-z"]);
        assert!(before.len() > MAX_OUTPUT_BYTES);
        stage(&repo.registry, &repo.path(), &[target.into()], &repo.ws).unwrap();
        assert_eq!(repo.staged(target), "only this file");
        unstage(&repo.registry, &repo.path(), &[target.into()], &repo.ws).unwrap();
        assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);
        assert_eq!(repo.read(target), "only this file");

        repo.git(&["config", "core.ignorecase", "false"]);
        let siblings = || {
            repo.git(&[
                "--literal-pathspecs",
                "ls-files",
                "-s",
                "-z",
                "--",
                "bulk[1]",
            ])
        };
        let prior = siblings();
        let distinct = "Bulk[1]/siblings";
        repo.write(distinct, "different directory");
        stage(&repo.registry, &repo.path(), &[distinct.into()], &repo.ws).unwrap();
        assert_eq!(repo.staged(distinct), "different directory");
        assert_eq!(siblings(), prior);
    }

    #[test]
    fn staging_a_renamed_file_cannot_add_a_replacement_directory() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.git(&["mv", "README.md", "renamed"]);
        std::fs::remove_file(repo.root.join("renamed")).unwrap();
        repo.write("renamed/other", "unselected");
        let before = repo.git(&["ls-files", "-s", "-z"]);
        assert!(stage(&repo.registry, &repo.path(), &["renamed".into()], &repo.ws).is_err());
        assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);
        assert_eq!(repo.read("renamed/other"), "unselected");
    }

    #[test]
    fn staging_cannot_replace_a_separately_staged_ancestor_or_descendant() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        let add = |path: &str| stage(&repo.registry, &repo.path(), &[path.into()], &repo.ws);
        repo.write("entry", "staged parent");
        repo.git(&["add", "entry"]);
        std::fs::remove_file(repo.root.join("entry")).unwrap();
        repo.write("entry/file", "staged child");
        assert!(add("entry/file").is_err());
        assert_eq!(repo.staged("entry"), "staged parent");
        repo.git(&["add", "entry/file"]);
        std::fs::remove_file(repo.root.join("entry/file")).unwrap();
        std::fs::remove_dir(repo.root.join("entry")).unwrap();
        repo.write("entry", "working");
        assert!(add("entry").is_err());
        assert_eq!(repo.staged("entry/file"), "staged child");
        assert_eq!(repo.read("entry"), "working");
    }

    #[test]
    fn staging_explicit_directories_and_tracked_submodules_still_works() {
        use crate::modules::git::testutil::{git_in, TestRepo};
        let repo = TestRepo::new();
        repo.write("folder/child", "content");
        stage(&repo.registry, &repo.path(), &["folder/".into()], &repo.ws).unwrap();
        assert_eq!(repo.staged("folder/child"), "content");

        let sub = TestRepo::new();
        repo.git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &sub.path(),
            "vendor",
        ]);
        repo.commit_all("track vendor");
        let root = repo.root.join("vendor");
        git_in(
            &root,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "update",
            ],
        );
        stage(&repo.registry, &repo.path(), &["vendor".into()], &repo.ws).unwrap();
        assert_eq!(
            repo.git(&["rev-parse", ":vendor"]),
            git_in(&root, &["rev-parse", "HEAD"])
        );
    }

    #[test]
    fn unstage_requires_all_staged_paths_at_a_file_directory_conflict() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.git(&["mv", "README.md", "renamed"]);
        repo.write("README.md/other", "separate");
        repo.git(&["add", "--", "README.md/other"]);
        let reset = |paths: &[String]| unstage(&repo.registry, &repo.path(), paths, &repo.ws);
        let before = repo.git(&["ls-files", "-s", "-z"]);
        assert!(reset(&["renamed".into(), "README.md".into()]).is_err());
        assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);

        reset(&[
            "renamed".into(),
            "README.md".into(),
            "README.md/other".into(),
        ])
        .unwrap();
        assert!(repo.git(&["diff", "--cached", "--name-only"]).is_empty());
        assert_eq!(repo.read("README.md/other"), "separate");
    }

    #[test]
    fn unstage_of_a_stale_name_cannot_remove_a_staged_child() {
        use crate::modules::git::testutil::TestRepo;
        for repo in [TestRepo::new(), TestRepo::unborn()] {
            repo.write("old/other", "separate");
            repo.git(&["add", "--", "old/other"]);
            let before = repo.git(&["ls-files", "-s", "-z"]);
            assert!(unstage(&repo.registry, &repo.path(), &["old".into()], &repo.ws).is_err());
            assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);
        }
    }

    #[test]
    fn unstage_of_a_deleted_child_cannot_remove_a_staged_parent() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.write("old/other", "child");
        repo.commit_all("directory");
        repo.git(&["rm", "old/other"]);
        repo.write("old", "file");
        repo.git(&["add", "old"]);
        let before = repo.git(&["ls-files", "-s", "-z"]);
        assert!(unstage(
            &repo.registry,
            &repo.path(),
            &["old/other".into()],
            &repo.ws
        )
        .is_err());
        assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);
    }

    #[test]
    fn unstage_rename_keeps_other_index_entries() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.git(&["mv", "README.md", "new[1].md"]);
        repo.write("new1.md", "other");
        repo.git(&["add", "new1.md"]);
        #[cfg(unix)]
        std::os::unix::fs::symlink("new1.md", repo.root.join("README.md")).unwrap();
        unstage(
            &repo.registry,
            &repo.path(),
            &["new[1].md".into(), "README.md".into()],
            &repo.ws,
        )
        .unwrap();
        assert_eq!(
            repo.git(&["diff", "--cached", "--name-only"]).trim(),
            "new1.md"
        );
    }

    #[test]
    fn unstage_handles_inherited_literal_pathspecs() {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.write("new[1].md", "target");
        repo.write("new1.md", "other");
        for command in [&["reset", "HEAD"][..], &["rm", "--cached", "-r"]] {
            repo.git(&["add", "--", "."]);
            let output = crate::modules::git::testutil::git_command(&repo.root, &[])
                .env("GIT_LITERAL_PATHSPECS", "1")
                .args(index_args(command, &["new[1].md".into()]))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                repo.git(&["diff", "--cached", "--name-only"]).trim(),
                "new1.md"
            );
        }
    }

    #[test]
    fn set_upstream_push_ends_option_parsing_before_the_names() {
        let args = set_upstream_args("origin", "feature/x");
        assert_eq!(
            args,
            [
                "push",
                "--set-upstream",
                "--",
                "origin",
                "refs/heads/feature/x:refs/heads/feature/x"
            ]
        );
        let dashes = args.iter().position(|a| a == "--").unwrap();
        assert!(args[..dashes]
            .iter()
            .all(|a| a == "push" || a.starts_with("--")));
        assert!(args[dashes + 1..].iter().all(|a| !a.starts_with("--")));
    }

    #[test]
    fn sha_is_safe_accepts_hex() {
        assert!(sha_is_safe("abc123"));
        assert!(sha_is_safe(&"a".repeat(40)));
        assert!(sha_is_safe(&"f".repeat(64)));
    }

    #[test]
    fn sha_is_safe_rejects_non_hex_or_oversize() {
        assert!(!sha_is_safe(""));
        assert!(!sha_is_safe("abcg"));
        assert!(!sha_is_safe("abc 123"));
        assert!(!sha_is_safe(&"a".repeat(65)));
        assert!(!sha_is_safe(";rm -rf /"));
    }

    #[test]
    fn is_remote_name_char_allows_word_and_punct() {
        for c in "abcXYZ012-_.".chars() {
            assert!(is_remote_name_char(c));
        }
        for c in " /:\\?\"'".chars() {
            assert!(!is_remote_name_char(c));
        }
    }

    #[test]
    fn parse_shortstat_pulls_three_counts() {
        let line = " 5 files changed, 12 insertions(+), 3 deletions(-)";
        assert_eq!(parse_shortstat(line), (5, 12, 3));
    }

    #[test]
    fn parse_shortstat_handles_singular_file() {
        let line = " 1 file changed, 1 insertion(+)";
        assert_eq!(parse_shortstat(line), (1, 1, 0));
    }

    #[test]
    fn parse_shortstat_returns_zeros_when_absent() {
        assert_eq!(parse_shortstat("no stat here"), (0, 0, 0));
    }

    #[test]
    fn status_label_for_known_chars() {
        assert_eq!(status_label_for('A'), "Added");
        assert_eq!(status_label_for('M'), "Modified");
        assert_eq!(status_label_for('D'), "Deleted");
        assert_eq!(status_label_for('R'), "Renamed");
        assert_eq!(status_label_for('C'), "Copied");
    }

    #[test]
    fn status_label_for_unknown_falls_back() {
        assert_eq!(status_label_for('X'), "Status X");
    }

    #[test]
    fn looks_like_no_head_recognizes_phrases() {
        let mk = |s: &str| GitOutput {
            stdout: Vec::new(),
            stderr: s.as_bytes().to_vec(),
            exit_code: Some(128),
            timed_out: false,
            truncated: false,
        };
        assert!(looks_like_no_head(&mk(
            "fatal: ambiguous argument 'HEAD': unknown revision"
        )));
        assert!(looks_like_no_head(&mk(
            "fatal: your current branch 'main' does not have any commits yet"
        )));
        assert!(!looks_like_no_head(&mk("fatal: pathspec did not match")));
    }
}
