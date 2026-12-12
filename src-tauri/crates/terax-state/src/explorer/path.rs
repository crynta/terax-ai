pub fn join_path(parent: &str, name: &str) -> String {
    if parent.ends_with('/') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

pub fn relative_to<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    let suffix = path.strip_prefix(root)?;
    if suffix.is_empty() || root.ends_with('/') {
        Some(suffix)
    } else {
        suffix.strip_prefix('/')
    }
}

fn last_separator(path: &str, windows: bool) -> Option<usize> {
    path.rfind(|ch| ch == '/' || (windows && ch == '\\'))
}

pub fn basename(path: &str, windows: bool) -> &str {
    &path[last_separator(path, windows).map_or(0, |i| i + 1)..]
}

pub fn parent_dir<'a>(path: &'a str, windows: bool, fallback: &'a str) -> &'a str {
    let Some(separator) = last_separator(path, windows) else {
        return fallback;
    };
    let prefix = &path[..separator];
    let drive = prefix
        .strip_prefix(r"\\?\")
        .or_else(|| prefix.strip_prefix("//?/"))
        .unwrap_or(prefix);
    if separator == 0
        || (windows
            && drive.len() == 2
            && drive.as_bytes()[0].is_ascii_alphabetic()
            && drive.as_bytes()[1] == b':')
    {
        &path[..=separator]
    } else {
        prefix
    }
}

pub fn plan_rename(path: &str, name: &str, windows: bool) -> Option<String> {
    let name = name.trim();
    let old = basename(path, windows);
    if name.is_empty() || name == old {
        return None;
    }
    if let Some(i) = last_separator(path, windows) {
        Some(format!("{}{name}", &path[..=i]))
    } else {
        Some(join_path("/", name))
    }
}

pub fn exclude_nested_sources(sources: Vec<String>, windows: bool) -> Vec<String> {
    let sources: Vec<_> = sources
        .into_iter()
        .map(|path| {
            if windows {
                path.replace('\\', "/")
            } else {
                path
            }
        })
        .collect();
    sources
        .iter()
        .filter(|path| {
            !sources
                .iter()
                .any(|other| other != *path && relative_to(path, other).is_some())
        })
        .cloned()
        .collect()
}
