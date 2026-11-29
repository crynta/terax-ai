use serde::Serialize;
use specta::Type;

use super::{basename, exclude_nested_sources, join_path, parent_dir, relative_to};

pub fn relative_path_for_copy<'a>(root: &str, path: &'a str) -> &'a str {
    if path == root {
        "."
    } else {
        path.strip_prefix(root)
            .and_then(|suffix| suffix.strip_prefix('/'))
            .unwrap_or(path)
    }
}

pub fn paste_target_dir<'a>(
    selected: Option<(&'a str, bool)>,
    root: &'a str,
    windows: bool,
) -> &'a str {
    match selected {
        Some((path, true)) => path,
        Some((path, false)) => parent_dir(path, windows, root),
        None => root,
    }
}

pub fn move_target<'a>(
    sources: &[String],
    root: &'a str,
    hovered: Option<(&'a str, bool)>,
    inside_explorer: bool,
    windows: bool,
) -> Option<&'a str> {
    if !inside_explorer {
        return None;
    }
    let target = match hovered {
        Some((path, true)) => path,
        Some((path, false)) => parent_dir(path, windows, path),
        None => root,
    };
    let all_already_in_target = sources
        .iter()
        .all(|source| parent_dir(source, windows, source) == target);
    if all_already_in_target
        || sources
            .iter()
            .any(|source| relative_to(target, source).is_some())
    {
        return None;
    }
    Some(target)
}

#[derive(Debug, PartialEq, Eq, Serialize, Type)]
pub struct MoveItem {
    pub from: String,
    pub to: String,
    pub name: String,
}

pub fn plan_batch_move(sources: Vec<String>, to_dir: &str, windows: bool) -> Vec<MoveItem> {
    let to_dir = if windows {
        std::borrow::Cow::Owned(to_dir.replace('\\', "/"))
    } else {
        std::borrow::Cow::Borrowed(to_dir)
    };
    exclude_nested_sources(sources, windows)
        .into_iter()
        .filter_map(|from| {
            let name = basename(&from, false).to_owned();
            let to = join_path(&to_dir, &name);
            (from != to).then_some(MoveItem { from, to, name })
        })
        .collect()
}

#[cfg(test)]
#[path = "tests/planner.rs"]
mod tests;
