use std::path::Path;

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{chars, Config, Matcher, Utf32Str};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use unicode_segmentation::UnicodeSegmentation;

use super::index::{FileIndexState, IndexKey, Packed};
use super::supersede::Supersede;
use super::{blocking, display_path};
use crate::modules::workspace::{resolve_path, WorkspaceEnv};

#[derive(Serialize, Clone, specta::Type)]
pub struct SearchHit {
    /// Absolute path of the matched file.
    pub path: String,
    /// Path relative to the search root, for display.
    pub rel: String,
    /// File name only.
    pub name: String,
    pub is_dir: bool,
    /// Matcher score; only comparable within one result set.
    pub score: u32,
    /// Matched character positions in `rel` (char offsets), when requested.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub indices: Vec<u32>,
}

#[derive(Clone, Copy, Default)]
pub struct SearchOptions {
    /// Leave directories out so they do not take result slots.
    pub files_only: bool,
    /// Report which characters of `rel` matched, for highlighting.
    pub with_indices: bool,
}

#[derive(Serialize, specta::Type)]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    /// True if the scan stopped early (entry budget or hit cap reached).
    pub truncated: bool,
    /// A newer query from the same caller replaced this one; `hits` is empty.
    pub cancelled: bool,
}

impl SearchResult {
    fn empty() -> Self {
        Self {
            hits: Vec::new(),
            truncated: false,
            cancelled: false,
        }
    }

    fn cancelled() -> Self {
        Self {
            cancelled: true,
            ..Self::empty()
        }
    }
}

/// Ranking checks for supersession this often; a full pass over 50k entries is
/// a few milliseconds, so this only matters for pathological roots.
const CANCEL_CHECK_EVERY: usize = 2048;
const DEFAULT_SEARCH_LIMIT: usize = 200;
const MAX_SEARCH_LIMIT: usize = 1000;

/// Fuzzy file search over the cached file list of `root`.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn fs_search(
    app: AppHandle,
    root: String,
    query: String,
    limit: Option<usize>,
    workspace: Option<WorkspaceEnv>,
    show_hidden: Option<bool>,
    request_key: Option<String>,
    files_only: Option<bool>,
    with_indices: Option<bool>,
) -> Result<SearchResult, String> {
    let index = app
        .try_state::<FileIndexState>()
        .ok_or("file index state is unavailable")?;
    let supersede = app
        .try_state::<Supersede>()
        .ok_or("search state is unavailable")?;
    let options = SearchOptions {
        files_only: files_only.unwrap_or(false),
        with_indices: with_indices.unwrap_or(false),
    };
    let ticket = request_key.as_deref().map(|key| supersede.begin(key));
    let index = index.inner().clone();
    blocking(move || {
        let cancelled = || ticket.as_ref().is_some_and(|t| t.is_superseded());
        run_search(
            &index,
            root,
            query,
            limit,
            workspace,
            show_hidden,
            options,
            &cancelled,
        )
    })
    .await
}

#[allow(clippy::too_many_arguments)]
pub fn run_search(
    index: &FileIndexState,
    root: String,
    query: String,
    limit: Option<usize>,
    workspace: Option<WorkspaceEnv>,
    show_hidden: Option<bool>,
    options: SearchOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<SearchResult, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(SearchResult::empty());
    }
    let cap = limit.unwrap_or(DEFAULT_SEARCH_LIMIT).min(MAX_SEARCH_LIMIT);
    let workspace = WorkspaceEnv::from_option(workspace);
    let root_path = search_root(&root, &workspace)?;
    if cancelled() {
        return Ok(SearchResult::cancelled());
    }

    let Some(file_index) =
        index.get_or_build_cancelled(&search_key(&root_path, show_hidden), cancelled)
    else {
        return Ok(SearchResult::cancelled());
    };
    let Some(ranked) = rank_fuzzy(&file_index.entries, q, cap, options.files_only, cancelled)
    else {
        return Ok(SearchResult::cancelled());
    };

    let mut indices = options.with_indices.then(|| IndexFinder::new(q));
    let hits = ranked
        .into_iter()
        .map(|(score, i)| {
            let (rel, is_dir) = file_index.entries.get(i);
            SearchHit {
                path: abs_path(rel, &root_path, &root, &workspace),
                rel: rel.to_string(),
                name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
                is_dir,
                score,
                indices: indices
                    .as_mut()
                    .map(|finder| finder.indices(rel))
                    .unwrap_or_default(),
            }
        })
        .collect();
    Ok(SearchResult {
        hits,
        truncated: file_index.truncated,
        cancelled: false,
    })
}

/// Resolves and validates the root a search runs over; shared by every entry
/// point that reads the index so none of them can reach a different root.
fn search_root(root: &str, workspace: &WorkspaceEnv) -> Result<std::path::PathBuf, String> {
    let root_path = resolve_path(root, workspace);
    if !root_path.is_dir() {
        return Err(format!("not a directory: {root}"));
    }
    Ok(root_path)
}

fn search_key(root_path: &Path, show_hidden: Option<bool>) -> IndexKey {
    IndexKey {
        root: root_path.to_path_buf(),
        show_hidden: show_hidden.unwrap_or(false),
        max_depth: None,
    }
}

/// Builds (or reuses) the file index of `root` without ranking anything, so
/// the first real query does not pay for the walk.
#[tauri::command]
#[specta::specta]
pub async fn fs_warm_index(
    index: State<'_, FileIndexState>,
    supersede: State<'_, Supersede>,
    root: String,
    workspace: Option<WorkspaceEnv>,
    show_hidden: Option<bool>,
    request_key: Option<String>,
    cancel: Option<bool>,
) -> Result<(), String> {
    let ticket = request_key.as_deref().map(|key| supersede.begin(key));
    if cancel.unwrap_or(false) {
        return Ok(());
    }
    let index = index.inner().clone();
    blocking(move || {
        run_warm_index(&index, root, workspace, show_hidden, &|| {
            ticket.as_ref().is_some_and(|t| t.is_superseded())
        })
    })
    .await
}

pub fn run_warm_index(
    index: &FileIndexState,
    root: String,
    workspace: Option<WorkspaceEnv>,
    show_hidden: Option<bool>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let root_path = search_root(&root, &workspace)?;
    index.get_or_build_cancelled(&search_key(&root_path, show_hidden), cancelled);
    Ok(())
}

fn abs_path(rel: &str, root_path: &Path, root_display: &str, workspace: &WorkspaceEnv) -> String {
    display_path(&root_path.join(rel), root_path, root_display, workspace)
}

/// Recovers match positions for the few hits that are returned, with the same
/// matcher configuration the ranking used.
struct IndexFinder {
    pattern: Pattern,
    matcher: Matcher,
    buf: Vec<char>,
}

// Nucleo's constructor can classify decomposed Unicode as ASCII based on
// the first scalar of each grapheme. Keep offsets consistent with the path.
fn match_path<'a>(rel: &'a str, buf: &'a mut Vec<char>) -> Utf32Str<'a> {
    if rel.is_ascii() {
        Utf32Str::Ascii(rel.as_bytes())
    } else {
        buf.clear();
        buf.extend(chars::graphemes(rel));
        Utf32Str::Unicode(buf)
    }
}

impl IndexFinder {
    fn new(query: &str) -> Self {
        Self {
            pattern: Pattern::parse(query, CaseMatching::Smart, Normalization::Smart),
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
            buf: Vec::new(),
        }
    }

    fn indices(&mut self, rel: &str) -> Vec<u32> {
        let mut out = Vec::new();
        self.pattern
            .indices(match_path(rel, &mut self.buf), &mut self.matcher, &mut out);
        out.sort_unstable();
        out.dedup();
        if rel.is_ascii() || out.is_empty() {
            return out;
        }
        let mut matched = out.into_iter().peekable();
        let mut positions = Vec::new();
        let mut start = 0;
        for (index, grapheme) in rel.graphemes(true).enumerate() {
            let end = start + grapheme.chars().count() as u32;
            if matched.peek() == Some(&(index as u32)) {
                positions.extend(start..end);
                matched.next();
                if matched.peek().is_none() {
                    break;
                }
            }
            start = end;
        }
        positions
    }
}

/// Fuzzy-rank candidates against the query (path-aware, smart-case), returning
/// `(score, index)` of the top `cap`. Ties break toward shorter relative paths,
/// then walk order. `None` means the query was superseded while ranking.
fn rank_fuzzy(
    entries: &Packed,
    query: &str,
    cap: usize,
    files_only: bool,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<(u32, usize)>> {
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();

    let mut scored: Vec<(u32, usize, usize)> = Vec::new();
    for (i, (rel, is_dir)) in entries.iter().enumerate() {
        if i % CANCEL_CHECK_EVERY == 0 && cancelled() {
            return None;
        }
        if files_only && is_dir {
            continue;
        }
        if let Some(score) = pattern.score(match_path(rel, &mut buf), &mut matcher) {
            scored.push((score, rel.len(), i));
        }
    }
    let cmp = |a: &(u32, usize, usize), b: &(u32, usize, usize)| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    };
    if scored.len() > cap {
        scored.select_nth_unstable_by(cap, cmp);
        scored.truncate(cap);
    }
    scored.sort_unstable_by(cmp);
    Some(scored.into_iter().map(|(score, _, i)| (score, i)).collect())
}

#[derive(Serialize, specta::Type)]
pub struct ListFilesResult {
    pub files: Vec<String>,
    pub truncated: bool,
}

#[tauri::command]
#[specta::specta]
pub async fn fs_list_files(
    index: State<'_, FileIndexState>,
    root: String,
    limit: Option<usize>,
    max_depth: Option<usize>,
    workspace: Option<WorkspaceEnv>,
    show_hidden: Option<bool>,
) -> Result<ListFilesResult, String> {
    let index = index.inner().clone();
    blocking(move || run_list_files(&index, root, limit, max_depth, workspace, show_hidden)).await
}

pub fn run_list_files(
    index: &FileIndexState,
    root: String,
    limit: Option<usize>,
    max_depth: Option<usize>,
    workspace: Option<WorkspaceEnv>,
    show_hidden: Option<bool>,
) -> Result<ListFilesResult, String> {
    const DEFAULT_LIMIT: usize = 2_000;
    const HARD_LIMIT: usize = 10_000;
    const DEFAULT_DEPTH: usize = 8;
    const HARD_DEPTH: usize = 16;

    let cap = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, HARD_LIMIT);
    let depth = max_depth.unwrap_or(DEFAULT_DEPTH).clamp(1, HARD_DEPTH);
    let workspace = WorkspaceEnv::from_option(workspace);
    let root_path = resolve_path(&root, &workspace);
    if !root_path.is_dir() {
        return Err(format!("not a directory: {root}"));
    }

    let key = IndexKey {
        root: root_path,
        show_hidden: show_hidden.unwrap_or(false),
        max_depth: Some(depth),
    };
    let file_index = index.get_or_build(&key);
    let mut files = file_index.entries.iter().filter(|(_, is_dir)| !is_dir);
    let mut listed: Vec<String> = files
        .by_ref()
        .take(cap)
        .map(|(rel, _)| rel.to_string())
        .collect();
    let truncated = file_index.truncated || files.next().is_some();
    listed.sort_by_cached_key(|rel| rel.to_lowercase());
    Ok(ListFilesResult {
        files: listed,
        truncated,
    })
}

#[cfg(test)]
#[path = "tests/search.rs"]
mod tests;
