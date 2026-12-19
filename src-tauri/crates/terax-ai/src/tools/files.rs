use super::{
    Cancellation, HostRequest, ToolContext, ToolHost, integer, optional_string, security, string,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const READ_UTF16_CAP: usize = 25 * 1024;
const READ_LINE_CAP: u64 = 2000;
const MISSING_FILE: &str = "AI file not found";

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QueuedEdit {
    pub id: String,
    pub kind: String,
    pub path: String,
    pub original_content: String,
    pub proposed_content: String,
    pub is_new_file: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip)]
    scope: String,
}

pub fn resolve_path(path: &str, cwd: Option<&str>) -> Result<String, String> {
    if path.starts_with(['/', '\\'])
        || (path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && path.as_bytes().get(1) == Some(&b':')
            && matches!(path.as_bytes().get(2), Some(b'/' | b'\\')))
    {
        return Ok(path.to_owned());
    }
    let cwd = cwd.filter(|cwd| !cwd.is_empty()).ok_or_else(|| format!(
        "cannot resolve relative path \"{path}\": no active terminal cwd. Pass an absolute path."
    ))?;
    let separator = if cwd.contains('\\') && !cwd.contains('/') {
        '\\'
    } else {
        '/'
    };
    Ok(format!(
        "{}{separator}{path}",
        cwd.trim_end_matches(separator)
    ))
}

async fn canonical(
    host: &dyn ToolHost,
    ctx: &ToolContext,
    path: &str,
    write: bool,
    cancel: Cancellation,
) -> Result<String, String> {
    let check = if write {
        security::check_writable
    } else {
        security::check_readable
    };
    check(path)?;
    let mut current = path;
    let mut suffix = "";
    loop {
        match host
            .call(
                ctx,
                HostRequest::Canonicalize {
                    path: current.to_owned(),
                },
                cancel.clone(),
            )
            .await
        {
            Ok(resolved) => {
                let resolved = resolved.as_str().ok_or("invalid canonical path response")?;
                let resolved = if suffix.is_empty() {
                    resolved.to_owned()
                } else {
                    format!("{}{}", resolved.trim_end_matches(['/', '\\']), suffix)
                };
                check(&resolved)?;
                return Ok(resolved);
            }
            Err(error) if error == MISSING_FILE => {
                if !write {
                    return Ok(path.to_owned());
                }
                let trimmed = current.trim_end_matches(['/', '\\']);
                let Some(last_sep) = trimmed.rfind(['/', '\\']) else {
                    return Ok(path.to_owned());
                };
                if last_sep == 0 {
                    if current == "/" || current == "\\" {
                        return Ok(path.to_owned());
                    }
                    current = &path[..1];
                } else if last_sep == 2 && trimmed.as_bytes()[1] == b':' {
                    current = &path[..3];
                } else {
                    current = &path[..last_sep];
                }
                if current.len() == trimmed.len() || current == path {
                    return Ok(path.to_owned());
                }
                let suffix_start = if current.ends_with(['/', '\\']) {
                    current.len() - 1
                } else {
                    current.len()
                };
                suffix = &path[suffix_start..];
            }
            Err(error) => return Err(error),
        }
    }
}

pub async fn apply_plan(
    host: &dyn ToolHost,
    ctx: &ToolContext,
    id: &str,
    accept: bool,
    cancel: Cancellation,
) -> Result<QueuedEdit, String> {
    if ctx.read_only {
        return Err("plan decisions unavailable in read-only mode".into());
    }
    let state = &mut *ctx.state.inner.lock().await;
    let scope = host.scope_id();
    let i = state
        .plan
        .iter()
        .position(|edit| edit.id == id && edit.scope == scope)
        .ok_or("queued edit not found")?;
    let edit = &state.plan[i];
    if accept {
        if *cancel.borrow() {
            return Err("turn cancelled".into());
        }
        let path = canonical(host, ctx, &edit.path, true, cancel.clone()).await?;
        if path != edit.path {
            return Err("queued path changed since review".into());
        }
        let request = if edit.kind == "create_directory" {
            HostRequest::CreateDirectory { path }
        } else {
            HostRequest::WriteFile {
                path,
                content: edit.proposed_content.clone(),
                expected: (!edit.is_new_file).then(|| edit.original_content.clone()),
                new_file: edit.is_new_file,
            }
        };
        host.call(ctx, request, cancel).await?;
        if let Some(digest) = state.reads.get_mut(&format!("{scope}\x00{}", edit.path)) {
            *digest = None;
        }
    }
    Ok(state.plan.remove(i))
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum ReadResult {
    Text { content: String, size: u64 },
    Binary { size: u64 },
    TooLarge { size: u64, limit: u64 },
}

async fn read(
    host: &dyn ToolHost,
    ctx: &ToolContext,
    path: &str,
    cancel: Cancellation,
) -> Result<ReadResult, String> {
    let result = host
        .call(
            ctx,
            HostRequest::ReadFile {
                path: path.to_owned(),
            },
            cancel,
        )
        .await?;
    serde_json::from_value(result).map_err(|e| e.to_string())
}

fn read_window(text: &str, start: u64, limit: u64) -> (&str, u64, u64) {
    let requested_end = start.saturating_add(limit);
    let mut total = 1;
    let mut begin = 0;
    let mut finish = text.len();
    for (boundary, _) in text.match_indices('\n') {
        if total == start {
            begin = boundary + 1;
        }
        if total == requested_end {
            finish = boundary;
        }
        total += 1;
    }
    let end = requested_end.min(total);
    let selected = if start < end {
        &text[begin..finish]
    } else {
        ""
    };
    (selected, total, end)
}

#[derive(Deserialize)]
struct Replacement {
    old_string: String,
    new_string: String,
    #[serde(default)]
    replace_all: bool,
}

fn replace(content: String, edits: Vec<Replacement>) -> Result<(String, usize), String> {
    let mut content = content;
    let mut replacements = 0;
    for edit in edits {
        if edit.old_string == edit.new_string {
            return Err("old_string and new_string are identical".into());
        }
        if edit.old_string.is_empty() {
            return Err("old_string cannot be empty".into());
        }
        let mut matches = content.match_indices(&edit.old_string);
        let (first, _) = matches.next().ok_or_else(|| {
            format!(
                "old_string not found: {}",
                json!(edit.old_string.chars().take(80).collect::<String>())
            )
        })?;
        if edit.replace_all {
            // str::replace applies disjoint matches, so count them the same way:
            // match_indices also reports overlapping ones and would overcount.
            let occurrences = content.matches(&edit.old_string).count();
            content = content.replace(&edit.old_string, &edit.new_string);
            replacements += occurrences;
        } else {
            let after_first = first
                + edit
                    .old_string
                    .chars()
                    .next()
                    .expect("nonempty substring")
                    .len_utf8();
            if content[after_first..].contains(&edit.old_string) {
                return Err("old_string is not unique. Provide more surrounding context, or set replace_all=true.".into());
            }
            content.replace_range(first..first + edit.old_string.len(), &edit.new_string);
            replacements += 1;
        }
    }
    Ok((content, replacements))
}

pub async fn execute(
    host: &dyn ToolHost,
    ctx: &ToolContext,
    name: &str,
    input: Value,
    cancel: Cancellation,
) -> Result<Value, String> {
    if matches!(name, "grep" | "glob") {
        return search(host, ctx, name, input, cancel).await;
    }
    let raw = string(&input, "path")?;
    if let Err(error) = security::check_readable(&raw) {
        return Ok(json!({"error":error,"path":raw}));
    }
    let requested = resolve_path(&raw, ctx.cwd.as_deref())?;
    let writable = matches!(
        name,
        "write_file" | "create_directory" | "edit" | "multi_edit"
    );
    let path = match canonical(host, ctx, &requested, writable, cancel.clone()).await {
        Ok(path) => path,
        Err(error) => return Ok(json!({"error":error,"path":requested})),
    };
    let result = file_operation(host, ctx, name, input, path.clone(), cancel).await;
    Ok(result.unwrap_or_else(|error| json!({"error":error,"path":path})))
}

async fn file_operation(
    host: &dyn ToolHost,
    ctx: &ToolContext,
    name: &str,
    input: Value,
    path: String,
    cancel: Cancellation,
) -> Result<Value, String> {
    if name == "list_directory" {
        let entries = host
            .call(
                ctx,
                HostRequest::ListDirectory { path: path.clone() },
                cancel,
            )
            .await?;
        return Ok(json!({"path":path,"entries": entries}));
    }
    let state = &mut *ctx.state.inner.lock().await;
    if *cancel.borrow() {
        return Err("turn cancelled".into());
    }
    let key = format!("{}\x00{path}", host.scope_id());
    if name == "read_file" {
        let offset = integer(&input, "offset", 0, u64::MAX)?;
        let limit = integer(&input, "limit", 1, 10_000)?;
        let byte_offset = integer(&input, "byte_offset", 0, u64::MAX)?;
        return match read(host, ctx, &path, cancel).await? {
            ReadResult::Text { content, size } => {
                let full = offset.is_none() && limit.is_none() && byte_offset.is_none();
                let digest = full.then(|| Sha256::digest(content.as_bytes()).into());
                if digest.is_some() && state.reads.get(&key) == Some(&digest) {
                    return Ok(json!({"path":path,"unchanged":true,"size":size}));
                }
                let start = offset.unwrap_or(0);
                let (selected, total_lines, end) =
                    read_window(&content, start, limit.unwrap_or(READ_LINE_CAP));
                let first_line_len = selected.find('\n').unwrap_or(selected.len());
                let skip = usize::try_from(byte_offset.unwrap_or(0))
                    .ok()
                    .filter(|&skip| skip <= first_line_len && selected.is_char_boundary(skip))
                    .ok_or("byte_offset must be a UTF-8 boundary within the starting line")?;
                let selected = &selected[skip..];
                let mut units = 0;
                let mut clip = selected.len();
                for (boundary, ch) in selected.char_indices() {
                    units += ch.len_utf16();
                    if units > READ_UTF16_CAP {
                        clip = boundary;
                        break;
                    }
                }
                if full {
                    state.reads.insert(key, digest);
                } else {
                    state.reads.entry(key).or_default();
                }
                let shown = &selected[..clip];
                let mut result =
                    json!({"path":path,"content":shown,"size":size,"total_lines":total_lines});
                let (next_line, next_byte) = if clip < selected.len() {
                    if let Some((before, after)) = shown.rsplit_once('\n') {
                        (start + 1 + before.matches('\n').count() as u64, after.len())
                    } else {
                        (start, skip + clip)
                    }
                } else {
                    (end, 0)
                };
                if !full {
                    result["start_line"] = json!(start);
                    result["end_line"] = json!(if clip < selected.len() {
                        next_line + 1
                    } else {
                        end
                    });
                }
                if clip < selected.len() || end < total_lines {
                    result["truncated"] = json!(true);
                    result["next"] = json!({"offset":next_line,"byte_offset":next_byte});
                    result["hint"] =
                        json!("call read_file with the offset and byte_offset in next");
                }
                Ok(result)
            }
            ReadResult::Binary { size } => {
                Ok(json!({"error":"binary file refused","path":path,"size":size}))
            }
            ReadResult::TooLarge { size, limit } => {
                Err(format!("file too large ({size} bytes, limit {limit})"))
            }
        };
    }

    let is_edit = matches!(name, "edit" | "multi_edit");
    if is_edit && !state.reads.contains_key(&key) {
        return Err("must call read_file on this path first (read-before-edit invariant).".into());
    }
    let original = if is_edit || (ctx.plan_mode && name == "write_file") {
        match read(host, ctx, &path, cancel.clone()).await {
            Ok(ReadResult::Text { content, .. }) => Some(content),
            Ok(ReadResult::Binary { .. }) if is_edit => return Err("binary file refused".into()),
            Ok(ReadResult::TooLarge { size, .. }) if is_edit => {
                return Err(format!("file too large ({size} bytes)"));
            }
            Ok(_) => {
                return Err("Cannot snapshot a binary or oversized file for plan review".into());
            }
            Err(error) if error == MISSING_FILE && !is_edit => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let (content, replacements) = match name {
        "create_directory" => (String::new(), 0),
        "write_file" => (string(&input, "content")?, 0),
        "edit" | "multi_edit" => {
            let edits = if name == "edit" {
                vec![serde_json::from_value(input).map_err(|e| e.to_string())?]
            } else {
                let edits: Vec<Replacement> =
                    serde_json::from_value(input["edits"].clone()).map_err(|e| e.to_string())?;
                if edits.is_empty() {
                    return Err("edits cannot be empty".into());
                }
                edits
            };
            replace(original.clone().unwrap_or_default(), edits)?
        }
        _ => return Err(format!("unknown file tool {name}")),
    };
    let mut result = json!({"path":path,"ok":true});
    if !ctx.plan_mode && (is_edit || name == "write_file") {
        result["bytesWritten"] = json!(content.len());
    }
    if is_edit {
        result["replacements"] = json!(replacements);
    }
    if *cancel.borrow() {
        return Err("turn cancelled".into());
    }
    if ctx.plan_mode {
        state.next_edit += 1;
        state.plan.push(QueuedEdit {
            id: format!("q-{}", state.next_edit),
            kind: name.to_owned(),
            path,
            is_new_file: original.is_none(),
            original_content: original.unwrap_or_default(),
            proposed_content: content,
            description: (name == "create_directory").then(|| "Create directory".into()),
            scope: host.scope_id(),
        });
        result["queued_for_plan_review"] = json!(true);
    } else {
        let request = if name == "create_directory" {
            HostRequest::CreateDirectory { path }
        } else {
            HostRequest::WriteFile {
                path,
                content,
                expected: original,
                new_file: false,
            }
        };
        host.call(ctx, request, cancel).await?;
        if let Some(digest) = state.reads.get_mut(&key) {
            *digest = None;
        }
    }
    Ok(result)
}

async fn search(
    host: &dyn ToolHost,
    ctx: &ToolContext,
    name: &str,
    input: Value,
    cancel: Cancellation,
) -> Result<Value, String> {
    let root = if let Some(root) =
        optional_string(&input, "root")?.filter(|root| !root.trim().is_empty())
    {
        resolve_path(&root, ctx.cwd.as_deref())?
    } else {
        ctx.workspace_root
            .clone()
            .or_else(|| ctx.cwd.clone())
            .ok_or("no workspace root or active cwd; pass `root` explicitly.")?
    };
    let root = match canonical(host, ctx, &root, false, cancel.clone()).await {
        Ok(root) => root,
        Err(error) => return Ok(json!({"error":error,"root":root})),
    };
    let pattern = string(&input, "pattern")?;
    let request = if name == "grep" {
        let glob = input
            .get("glob")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|e| e.to_string())?;
        let case_insensitive = input
            .get("case_insensitive")
            .map(|v| v.as_bool().ok_or("case_insensitive must be boolean"))
            .transpose()?;
        let max_results = integer(&input, "max_results", 1, 500)?.unwrap_or(30) as usize;
        HostRequest::Grep {
            root: root.clone(),
            pattern,
            glob,
            case_insensitive,
            max_results,
        }
    } else {
        let max_results = integer(&input, "max_results", 1, 2000)?.unwrap_or(500) as usize;
        HostRequest::Glob {
            root: root.clone(),
            pattern,
            max_results,
        }
    };
    let mut result = match host.call(ctx, request, cancel).await {
        Ok(result) => result,
        Err(error) => return Ok(json!({"error":error,"root":root})),
    };
    let hits = result["hits"]
        .as_array_mut()
        .ok_or("invalid search response")?;
    hits.retain(|hit| {
        hit["path"]
            .as_str()
            .and_then(|path| resolve_path(path, Some(&root)).ok())
            .is_some_and(|path| security::check_readable(&path).is_ok())
    });
    if name == "grep" {
        for hit in hits {
            let text = hit["text"].as_str().unwrap_or_default();
            let mut chars = text.char_indices();
            if let Some((boundary, _)) = chars.nth(160) {
                let suffix = &text[boundary..];
                let clipped = suffix
                    .strip_prefix("…[+")
                    .and_then(|part| part.strip_suffix(']'))
                    .is_some_and(|count| {
                        !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit())
                    });
                if !clipped {
                    hit["text"] = json!(format!("{}…[+{}]", &text[..boundary], 1 + chars.count()));
                }
            }
        }
    }
    result["root"] = json!(root);
    Ok(result)
}
