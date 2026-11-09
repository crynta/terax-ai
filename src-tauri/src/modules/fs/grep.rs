use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use globset::{Glob, GlobSet, GlobSetBuilder};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::sinks::UTF8;
use grep_searcher::{BinaryDetection, SearcherBuilder};
use ignore::{WalkBuilder, WalkState};
use serde::Serialize;
use tauri::{AppHandle, State};

use super::supersede::Supersede;
use super::{blocking, display_path, to_canon};
#[cfg(unix)]
use crate::modules::remote::search::{self as remote_search, CaseMode, Tool};
use crate::modules::remote::RemoteState;
use crate::modules::workspace::{local_path, WorkspaceEnv};

const FILE_SIZE_CAP: u64 = 5 * 1024 * 1024;
const DEFAULT_MAX_RESULTS: usize = 200;
const HARD_MAX_RESULTS: usize = 2000;
const GLOB_DEFAULT_RESULTS: usize = 500;

/// Supersession key for the command palette's live content search: each new
/// query cancels the previous walk on its worker threads.
const INTERACTIVE_KEY: &str = "grep-interactive";
/// Walker threads per search. The default is one per core, which for a burst of
/// keystrokes spawned a dozen threads per query.
const WALK_THREADS: usize = 4;

#[derive(Serialize)]
pub struct GrepHit {
    pub path: String,
    pub rel: String,
    pub line: u64,
    pub text: String,
}

#[derive(Serialize)]
pub struct GrepResponse {
    pub hits: Vec<GrepHit>,
    pub truncated: bool,
    pub files_scanned: usize,
    /// Stopped early because a newer query replaced this one.
    pub cancelled: bool,
}

fn build_globset(patterns: &[String]) -> Result<Option<GlobSet>, String> {
    if patterns.is_empty() {
        return Ok(None);
    }
    let mut b = GlobSetBuilder::new();
    for p in patterns {
        let g = Glob::new(p).map_err(|e| format!("bad glob {p:?}: {e}"))?;
        b.add(g);
    }
    let set = b.build().map_err(|e| format!("globset build: {e}"))?;
    Ok(Some(set))
}

fn escape_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn search_tree(
    root_path: &Path,
    root_display: &str,
    workspace: &WorkspaceEnv,
    matcher: &RegexMatcher,
    globs: &Option<GlobSet>,
    cap: usize,
    cancel: &(dyn Fn() -> bool + Sync),
) -> GrepResponse {
    let walker = WalkBuilder::new(root_path)
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .ignore(true)
        .parents(true)
        .follow_links(false)
        .threads(WALK_THREADS)
        .build_parallel();

    let hits: Arc<Mutex<Vec<GrepHit>>> = Arc::new(Mutex::new(Vec::new()));
    let scanned = Arc::new(AtomicUsize::new(0));
    let truncated = Arc::new(AtomicBool::new(false));

    walker.run(|| {
        let matcher = matcher.clone();
        let globs = globs.clone();
        let hits = hits.clone();
        let scanned = scanned.clone();
        let truncated = truncated.clone();
        let root_path = root_path.to_path_buf();
        let root_display = root_display.to_string();
        let workspace = workspace.clone();

        Box::new(move |dent_res| {
            if truncated.load(Ordering::Relaxed) || cancel() {
                return WalkState::Quit;
            }
            let dent = match dent_res {
                Ok(d) => d,
                Err(_) => return WalkState::Continue,
            };
            if !dent.file_type().map(|t| t.is_file()).unwrap_or(false) {
                return WalkState::Continue;
            }
            let path = dent.path();
            let rel = match path.strip_prefix(&root_path) {
                Ok(r) => to_canon(r),
                Err(_) => return WalkState::Continue,
            };
            if let Some(set) = globs.as_ref() {
                if !set.is_match(&rel) {
                    return WalkState::Continue;
                }
            }
            if let Ok(meta) = std::fs::metadata(path) {
                if meta.len() > FILE_SIZE_CAP {
                    return WalkState::Continue;
                }
            }

            scanned.fetch_add(1, Ordering::Relaxed);

            let abs = display_path(path, &root_path, &root_display, &workspace);
            let rel_clone = rel.clone();
            let mut searcher = SearcherBuilder::new()
                .binary_detection(BinaryDetection::quit(b'\x00'))
                .line_number(true)
                .build();

            let _ = searcher.search_path(
                &matcher,
                path,
                UTF8(|line_num, text| {
                    let line_text = text.trim_end_matches('\n').to_string();
                    let mut guard = hits.lock().unwrap();
                    if guard.len() >= cap {
                        truncated.store(true, Ordering::Relaxed);
                        return Ok(false);
                    }
                    guard.push(GrepHit {
                        path: abs.clone(),
                        rel: rel_clone.clone(),
                        line: line_num,
                        text: line_text,
                    });
                    Ok(true)
                }),
            );

            WalkState::Continue
        })
    });

    let final_hits = Arc::try_unwrap(hits)
        .map(|m| m.into_inner().unwrap())
        .unwrap_or_default();

    GrepResponse {
        hits: final_hits,
        truncated: truncated.load(Ordering::Relaxed),
        files_scanned: scanned.load(Ordering::Relaxed),
        cancelled: cancel(),
    }
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn grep_remote(
    dir: &Path,
    host: &str,
    root: &str,
    pattern: &str,
    literal: bool,
    case: CaseMode,
    globs: &[String],
    cap: usize,
) -> Result<GrepResponse, String> {
    let set = build_globset(globs)?;
    let out = remote_search::grep(dir, host, root, pattern, literal, case, globs)?;
    let mut truncated = out.truncated;
    let mut files = std::collections::HashSet::new();
    let mut hits = Vec::new();
    for h in out.hits {
        if out.tool == Tool::Find {
            if let Some(set) = set.as_ref() {
                if !set.is_match(&h.rel) {
                    continue;
                }
            }
        }
        if hits.len() >= cap {
            truncated = true;
            break;
        }
        files.insert(h.rel.clone());
        hits.push(GrepHit {
            path: remote_search::join_display(root, &h.rel),
            rel: h.rel,
            line: h.line,
            text: h.text,
        });
    }
    Ok(GrepResponse {
        hits,
        truncated,
        files_scanned: out.searched.unwrap_or(files.len()),
        cancelled: false,
    })
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn fs_grep(
    app: AppHandle,
    remote: State<'_, RemoteState>,
    pattern: String,
    root: String,
    glob: Option<Vec<String>>,
    case_insensitive: Option<bool>,
    max_results: Option<usize>,
    workspace: Option<WorkspaceEnv>,
) -> Result<GrepResponse, String> {
    #[cfg(unix)]
    if let Some(WorkspaceEnv::Ssh { host }) = &workspace {
        if pattern.is_empty() {
            return Err("empty pattern".into());
        }
        let dir = remote_search::socket_dir_for(&app.config().identifier, &remote, host)?;
        let cap = max_results
            .unwrap_or(DEFAULT_MAX_RESULTS)
            .clamp(1, HARD_MAX_RESULTS);
        let case = if case_insensitive.unwrap_or(false) {
            CaseMode::Insensitive
        } else {
            CaseMode::Sensitive
        };
        let globs = glob.unwrap_or_default();
        let host = host.clone();
        return blocking(move || {
            grep_remote(&dir, &host, &root, &pattern, false, case, &globs, cap)
        })
        .await;
    }
    let _ = (&app, &remote);
    blocking(move || {
        run_grep(
            pattern,
            root,
            glob,
            case_insensitive,
            max_results,
            workspace,
        )
    })
    .await
}

pub fn run_grep(
    pattern: String,
    root: String,
    glob: Option<Vec<String>>,
    case_insensitive: Option<bool>,
    max_results: Option<usize>,
    workspace: Option<WorkspaceEnv>,
) -> Result<GrepResponse, String> {
    if pattern.is_empty() {
        return Err("empty pattern".into());
    }
    let workspace = WorkspaceEnv::from_option(workspace);
    let root_path = local_path(&root, &workspace)?;
    if !root_path.is_dir() {
        return Err(format!("not a directory: {root}"));
    }
    let cap = max_results
        .unwrap_or(DEFAULT_MAX_RESULTS)
        .clamp(1, HARD_MAX_RESULTS);

    let matcher = RegexMatcherBuilder::new()
        .case_insensitive(case_insensitive.unwrap_or(false))
        .line_terminator(Some(b'\n'))
        .build(&pattern)
        .map_err(|e| format!("bad regex: {e}"))?;

    let globs = build_globset(glob.as_deref().unwrap_or(&[]))?;

    Ok(search_tree(
        &root_path,
        &root,
        &workspace,
        &matcher,
        &globs,
        cap,
        &|| false,
    ))
}

/// Interactive content search for the command palette. Treats the query as a
/// literal (smart-case), and self-cancels when a newer query arrives. The
/// generation is bumped when the command is dispatched, so the previous walk
/// stops even though it is still occupying a blocking thread.
#[tauri::command]
pub async fn fs_grep_interactive(
    app: AppHandle,
    remote: State<'_, RemoteState>,
    supersede: State<'_, Supersede>,
    pattern: String,
    root: String,
    max_results: Option<usize>,
    workspace: Option<WorkspaceEnv>,
) -> Result<GrepResponse, String> {
    let ticket = supersede.begin(INTERACTIVE_KEY);
    #[cfg(unix)]
    if let Some(WorkspaceEnv::Ssh { host }) = &workspace {
        if pattern.trim().is_empty() {
            return Err("empty pattern".into());
        }
        let dir = remote_search::socket_dir_for(&app.config().identifier, &remote, host)?;
        let cap = max_results
            .unwrap_or(DEFAULT_MAX_RESULTS)
            .clamp(1, HARD_MAX_RESULTS);
        let host = host.clone();
        return blocking(move || {
            let res = grep_remote(
                &dir,
                &host,
                &root,
                &pattern,
                true,
                CaseMode::Smart,
                &[],
                cap,
            )?;
            if ticket.is_superseded() {
                return Ok(GrepResponse {
                    hits: Vec::new(),
                    truncated: false,
                    files_scanned: 0,
                    cancelled: true,
                });
            }
            Ok(res)
        })
        .await;
    }
    let _ = (&app, &remote);
    blocking(move || {
        run_grep_interactive(pattern, root, max_results, workspace, &|| {
            ticket.is_superseded()
        })
    })
    .await
}

pub fn run_grep_interactive(
    pattern: String,
    root: String,
    max_results: Option<usize>,
    workspace: Option<WorkspaceEnv>,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<GrepResponse, String> {
    if pattern.trim().is_empty() {
        return Err("empty pattern".into());
    }
    let workspace = WorkspaceEnv::from_option(workspace);
    let root_path = local_path(&root, &workspace)?;
    if !root_path.is_dir() {
        return Err(format!("not a directory: {root}"));
    }
    let cap = max_results
        .unwrap_or(DEFAULT_MAX_RESULTS)
        .clamp(1, HARD_MAX_RESULTS);

    let matcher = RegexMatcherBuilder::new()
        .case_smart(true)
        .line_terminator(Some(b'\n'))
        .build(&escape_literal(&pattern))
        .map_err(|e| format!("bad pattern: {e}"))?;

    Ok(search_tree(
        &root_path, &root, &workspace, &matcher, &None, cap, cancel,
    ))
}

#[derive(Serialize)]
pub struct GlobHit {
    pub path: String,
    pub rel: String,
}

#[derive(Serialize)]
pub struct GlobResponse {
    pub hits: Vec<GlobHit>,
    pub truncated: bool,
}

#[tauri::command]
pub async fn fs_glob(
    app: AppHandle,
    remote: State<'_, RemoteState>,
    pattern: String,
    root: String,
    max_results: Option<usize>,
    workspace: Option<WorkspaceEnv>,
) -> Result<GlobResponse, String> {
    #[cfg(unix)]
    if let Some(WorkspaceEnv::Ssh { host }) = &workspace {
        if pattern.is_empty() {
            return Err("empty pattern".into());
        }
        let cap = max_results
            .unwrap_or(GLOB_DEFAULT_RESULTS)
            .clamp(1, HARD_MAX_RESULTS);
        let set = Glob::new(&pattern)
            .map_err(|e| format!("bad glob: {e}"))?
            .compile_matcher();
        let dir = remote_search::socket_dir_for(&app.config().identifier, &remote, host)?;
        let host = host.clone();
        return blocking(move || {
            let listing = remote_search::list_files(&dir, &host, &root, false, None)?;
            let mut truncated = listing.truncated;
            let mut hits = Vec::new();
            for rel in listing.files.into_iter().filter(|r| set.is_match(r)) {
                if hits.len() >= cap {
                    truncated = true;
                    break;
                }
                hits.push(GlobHit {
                    path: remote_search::join_display(&root, &rel),
                    rel,
                });
            }
            Ok(GlobResponse { hits, truncated })
        })
        .await;
    }
    let _ = (&app, &remote);
    blocking(move || run_glob(pattern, root, max_results, workspace)).await
}

pub fn run_glob(
    pattern: String,
    root: String,
    max_results: Option<usize>,
    workspace: Option<WorkspaceEnv>,
) -> Result<GlobResponse, String> {
    if pattern.is_empty() {
        return Err("empty pattern".into());
    }
    let workspace = WorkspaceEnv::from_option(workspace);
    let cap = max_results
        .unwrap_or(GLOB_DEFAULT_RESULTS)
        .clamp(1, HARD_MAX_RESULTS);

    let glob = Glob::new(&pattern).map_err(|e| format!("bad glob: {e}"))?;
    let mut gb = GlobSetBuilder::new();
    gb.add(glob);
    let set = gb.build().map_err(|e| format!("globset build: {e}"))?;

    let root_path = local_path(&root, &workspace)?;
    if !root_path.is_dir() {
        return Err(format!("not a directory: {root}"));
    }

    let walker = WalkBuilder::new(&root_path)
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .ignore(true)
        .parents(true)
        .follow_links(false)
        .build();

    let mut hits: Vec<GlobHit> = Vec::new();
    let mut truncated = false;
    for dent in walker.flatten() {
        if hits.len() >= cap {
            truncated = true;
            break;
        }
        if !dent.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let path = dent.path();
        let rel = match path.strip_prefix(&root_path) {
            Ok(r) => to_canon(r),
            Err(_) => continue,
        };
        if !set.is_match(&rel) {
            continue;
        }
        hits.push(GlobHit {
            path: display_path(path, &root_path, &root, &workspace),
            rel,
        });
    }

    Ok(GlobResponse { hits, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_literal_escapes_regex_meta() {
        assert_eq!(escape_literal("a.b(c)"), "a\\.b\\(c\\)");
        assert_eq!(escape_literal("plain text"), "plain text");
    }

    #[test]
    fn search_tree_respects_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "hello\nfind me here\n").unwrap();
        let matcher = RegexMatcherBuilder::new().build("find").unwrap();
        let ws = WorkspaceEnv::from_option(None);
        let root_display = dir.path().to_string_lossy().to_string();

        let live = search_tree(
            dir.path(),
            &root_display,
            &ws,
            &matcher,
            &None,
            100,
            &|| false,
        );
        assert_eq!(live.hits.len(), 1, "uncancelled search finds the match");

        let stopped = search_tree(
            dir.path(),
            &root_display,
            &ws,
            &matcher,
            &None,
            100,
            &|| true,
        );
        assert!(stopped.hits.is_empty(), "cancelled search yields nothing");
    }

    #[test]
    fn a_walk_stops_soon_after_it_is_superseded_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..400 {
            std::fs::write(dir.path().join(format!("f{i}.txt")), "needle\n").unwrap();
        }
        let matcher = RegexMatcherBuilder::new().build("needle").unwrap();
        let ws = WorkspaceEnv::from_option(None);
        let root_display = dir.path().to_string_lossy().to_string();
        let polls = AtomicUsize::new(0);
        let cancel = || polls.fetch_add(1, Ordering::SeqCst) >= 20;

        let out = search_tree(
            dir.path(),
            &root_display,
            &ws,
            &matcher,
            &None,
            2000,
            &cancel,
        );
        assert!(out.cancelled);
        assert!(
            out.files_scanned < 100,
            "kept scanning after cancellation: {}",
            out.files_scanned
        );
    }

    #[test]
    fn interactive_search_reports_not_cancelled_when_it_runs_to_completion() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "Find Me\n").unwrap();
        let out = run_grep_interactive(
            "find me".into(),
            dir.path().to_string_lossy().into_owned(),
            None,
            None,
            &|| false,
        )
        .unwrap();
        assert!(!out.cancelled);
        assert_eq!(
            out.hits.len(),
            1,
            "smart-case: lowercase query matches any case"
        );
    }
}
