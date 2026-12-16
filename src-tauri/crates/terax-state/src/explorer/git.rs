use std::collections::BTreeMap;

use serde::Serialize;
use specta::Type;

use super::relative_to;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Type)]
pub enum GitCode {
    D,
    R,
    A,
    U,
    M,
}

pub fn status_code(index: &str, worktree: &str, unstaged: bool, untracked: bool) -> GitCode {
    if untracked || index == "U" || worktree == "U" {
        return GitCode::U;
    }
    let (primary, fallback) = if unstaged {
        (worktree, index)
    } else {
        (index, worktree)
    };
    let status = if primary == " " { fallback } else { primary };
    match status.trim().to_ascii_uppercase().as_str() {
        "?" | "U" => GitCode::U,
        "A" => GitCode::A,
        "D" => GitCode::D,
        "R" | "C" => GitCode::R,
        _ => GitCode::M,
    }
}

fn normalize(path: &str) -> String {
    #[cfg(windows)]
    let path = path.replace('\\', "/");
    path.trim_end_matches('/').to_owned()
}

pub fn repo_relative_path<'a>(
    path: &str,
    roots: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    let path = normalize(path);
    roots
        .into_iter()
        .filter(|root| !root.is_empty())
        .find_map(|root| relative_to(&path, &normalize(root)).map(str::to_owned))
}

pub fn build_status_map<'a>(
    files: impl IntoIterator<Item = (&'a str, GitCode)>,
) -> BTreeMap<String, GitCode> {
    let mut statuses: BTreeMap<_, _> = files
        .into_iter()
        .map(|(path, code)| (normalize(path), code))
        .collect();
    let direct = statuses.clone();
    for (path, code) in direct {
        for (index, _) in path.match_indices('/') {
            let prefix = &path[..index];
            statuses
                .entry(prefix.to_owned())
                .and_modify(|status| *status = (*status).max(code))
                .or_insert(code);
        }
    }
    statuses
}
