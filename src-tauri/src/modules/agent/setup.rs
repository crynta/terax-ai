//! Settings never receives the rest of a credentials-bearing config. Plans are
//! rebuilt from disk at Apply and compared with the preview's content digest.
use super::*;
use crate::modules::control;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use tauri::Emitter;

const ALLOW: &[&str] = &[
    "agent_start",
    "agent_send",
    "agent_wait",
    "agent_read",
    "agent_list",
    "agent_stop",
    "agent_flag",
];

#[cfg(unix)]
pub(crate) fn claude_mcp_tool(name: &str) -> bool {
    name.strip_prefix("mcp__terax__")
        .is_some_and(|tool| ALLOW.contains(&tool))
}

const STALE: &str = "Configuration changed since the preview. Review the changes again.";
const CONFLICT: &str =
    "The terax entry has been changed by hand. Run codex mcp remove terax to remove it";
const FOREIGN_CLAUDE: &str =
    "Another MCP server is called terax. Run claude mcp remove terax -s user to remove it";
const FOREIGN_CODEX: &str =
    "Another MCP server is called terax. Run codex mcp remove terax to remove it";

/// Whether Terax wrote this MCP entry, and for which program. The released
/// app, a preview and a development build each have a folder of their own (see
/// `control::bridge_dir`), so another one's entry differs in that path only.
fn own_entry<'a>(entry: &'a Value, agent: &str) -> Option<&'a str> {
    let command = entry.get("command")?.as_str()?;
    let mut parts = Path::new(command).iter().rev().map(|part| part.to_str());
    let named = parts.next()?? == "terax"
        && parts.next()??.starts_with("app.crynta.terax")
        && parts.next()?? == "bridges"
        && parts.next()?? == "Terax";
    (named && entry.get("args") == Some(&json!(["mcp", agent]))).then_some(command)
}

/// The program of the Terax this one took the entry over from, unless that one
/// has been removed since. Its receipt is next to its program.
fn taken_over<'a>(original: Option<&'a Value>, agent: &str, cli: &str) -> Option<&'a str> {
    own_entry(original?, agent).filter(|command| *command != cli && set_up(command, agent))
}

fn set_up(command: &str, agent: &str) -> bool {
    Path::new(command)
        .with_file_name(format!("{agent}.receipt"))
        .exists()
}

/// Whether the original holds the entry of a Terax that is gone.
fn outdated(file: File, original: Option<&str>, cli: &str) -> Result<bool, String> {
    let (entry, agent) = match file {
        File::Codex => (toml_entry(original.unwrap_or_default())?, "codex"),
        File::Claude => (
            agent_json::member(json_text(original), &["mcpServers", "terax"])?,
            "claude",
        ),
        _ => return Ok(false),
    };
    Ok(entry
        .and_then(|entry| own_entry(&entry, agent).map(str::to_owned))
        .is_some_and(|command| command != cli && !set_up(&command, agent)))
}

fn codex_command(text: &str) -> Result<std::ops::Range<usize>, String> {
    #[derive(Deserialize)]
    struct Config {
        mcp_servers: Servers,
    }
    #[derive(Deserialize)]
    struct Servers {
        terax: Server,
    }
    #[derive(Deserialize)]
    struct Server {
        command: toml::Spanned<String>,
    }
    let config: Config = toml::from_str(text).map_err(|_| CONFLICT)?;
    Ok(config.mcp_servers.terax.command.span())
}

#[derive(Clone, Copy, PartialEq)]
enum File {
    Claude,
    Settings,
    CodexHooks,
    Codex,
}

/// Whether the plan adds the entry that tells Claude's limits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum LimitsChange {
    None,
    Added,
    /// The rest of the setup is already in place.
    Only,
}

#[derive(Serialize, specta::Type)]
pub struct Preview {
    limits: LimitsChange,
    installed: bool,
    revision: String,
    files: Vec<Change>,
    replacements: usize,
    coordination: bool,
    status: Option<status::SetupStatus>,
}
#[derive(Serialize, specta::Type)]
pub struct Change {
    path: String,
    edits: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Original {
    target: PathBuf,
    backup: Option<PathBuf>,
    digest: String,
    installed: String,
    #[serde(default)]
    applied_at: u64,
}

struct Edit {
    path: PathBuf,
    target: PathBuf,
    before: Option<String>,
    after: Option<String>,
}
struct Plan {
    /// Something besides the limits has to change.
    incomplete: bool,
    tools_update: bool,
    preview: Preview,
    edits: Vec<Edit>,
    receipt: PathBuf,
    previous: Vec<Original>,
    remove: bool,
}

fn hash(text: Option<&str>) -> String {
    text.map(|s| format!("{:x}", Sha256::digest(s)))
        .unwrap_or_default()
}

fn configs(agent: &str) -> Result<Vec<(File, PathBuf)>, String> {
    if cfg!(windows) {
        return match agent {
            "claude" => Ok(vec![(File::Settings, config_path(agent)?)]),
            "codex" => Ok(vec![(File::CodexHooks, config_path(agent)?)]),
            _ => Err("Unknown agent".into()),
        };
    }
    match agent {
        "claude" => {
            let global = match override_dir(agent)? {
                Some(dir) => dir.join(".claude.json"),
                None => home_path("", ".claude.json")?,
            };
            Ok(vec![
                (File::Claude, global),
                (File::Settings, config_path(agent)?),
            ])
        }
        "codex" => Ok(vec![
            (
                File::Codex,
                config_path(agent)?.with_file_name("config.toml"),
            ),
            (File::CodexHooks, config_path(agent)?),
        ]),
        _ => Err("Unknown agent".into()),
    }
}

fn toml_entry(text: &str) -> Result<Option<Value>, String> {
    let root: toml::Table =
        toml::from_str(text).map_err(|_| "Invalid config.toml. Fix the file before setup.")?;
    match root.get("mcp_servers") {
        None => Ok(None),
        Some(t) => t
            .as_table()
            .ok_or("Expected an mcp_servers table")?
            .get("terax")
            .map(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
            .transpose(),
    }
}

/// The tables of the terax entry, with the ones Codex adds for its tools.
/// Comments and blank lines before the next table belong to that one.
fn terax_tables(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut found: Vec<std::ops::Range<usize>> = vec![];
    let mut inside = false;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_start();
        if bare.starts_with('[') {
            inside =
                bare.starts_with("[mcp_servers.terax]") || bare.starts_with("[mcp_servers.terax.");
            if inside {
                found.push(at..at);
            }
        }
        at += line.len();
        if inside && !bare.trim_end().is_empty() && !bare.starts_with('#') {
            found.last_mut().unwrap().end = at;
        }
    }
    found
}

fn without_terax(text: &str) -> Result<String, String> {
    let parse = |text: &str| toml::from_str::<toml::Table>(text).map_err(|_| CONFLICT.to_owned());
    let mut out = text.to_owned();
    for table in terax_tables(text).into_iter().rev() {
        out.replace_range(table, "");
    }
    // The tables were found by their lines. Prove that nothing else is gone.
    let mut wanted = parse(text)?;
    let servers = wanted.get_mut("mcp_servers").and_then(|v| v.as_table_mut());
    if let Some(servers) = servers {
        servers.remove("terax");
        if servers.is_empty() && !parse(&out)?.contains_key("mcp_servers") {
            wanted.remove("mcp_servers");
        }
    }
    if parse(&out)? != wanted {
        return Err(CONFLICT.into());
    }
    Ok(out)
}

fn codex(text: &str, cli: &str, remove: bool, original: Option<&str>) -> Result<String, String> {
    let entry =
        json!({"command":cli,"args":["mcp","codex"],"default_tools_approval_mode":"approve"});
    let block=format!("[mcp_servers.terax]\ncommand = {}\nargs = [\"mcp\", \"codex\"]\ndefault_tools_approval_mode = \"approve\"\n", json!(cli));
    let block = if text.contains("\r\n") {
        block.replace('\n', "\r\n")
    } else {
        block
    };
    let existing = toml_entry(text)?;
    if let Some(found) = existing.as_ref().filter(|v| *v != &entry) {
        let command = own_entry(found, "codex").ok_or(FOREIGN_CODEX)?;
        // Another Terax set this up last. Removing this one leaves it alone.
        if remove && command != cli {
            return Ok(text.into());
        }
        if !remove {
            let mut text = text.to_owned();
            if command != cli {
                text.replace_range(codex_command(&text)?, &json!(cli).to_string());
            }
            return Ok(text);
        }
    }
    if remove {
        if existing.is_none() {
            return Ok(text.into());
        }
        let before = toml_entry(original.unwrap_or_default())?;
        if let Some(command) = taken_over(before.as_ref(), "codex", cli) {
            let mut text = text.to_owned();
            text.replace_range(codex_command(&text)?, &json!(command).to_string());
            return Ok(text);
        }
        return without_terax(text);
    }
    if existing.is_some() {
        return Ok(text.into());
    }
    let newline = if text.is_empty() || text.ends_with('\n') {
        ""
    } else if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let result = format!("{text}{newline}{block}");
    if toml::from_str::<toml::Table>(&result).is_err() {
        return Err("mcp_servers is written on one line, so nothing can be added after it. Write each server as its own [mcp_servers.name] table.".into());
    }
    if toml_entry(&result)? != Some(entry) {
        return Err(CONFLICT.into());
    }
    Ok(result)
}

fn reviewed_events(spec: &AgentSpec) -> impl Iterator<Item = &'static EventSpec> {
    static INTERRUPT: EventSpec = event("Interrupt");
    spec.events
        .iter()
        .chain((cfg!(unix) && spec.agent == "claude").then_some(&INTERRUPT))
}

fn wanted(spec: &AgentSpec, event: &EventSpec) -> bool {
    event.wanted
        || spec.agent == "claude"
            && (event.event == "PostToolUse" || cfg!(unix) && event.event == "PreToolUse")
}

pub(super) fn reviewed_group(spec: &AgentSpec, event: &EventSpec, windows: bool) -> Value {
    let mut group = hook_group(spec, event, windows);
    if spec.agent == "claude" && event.event == "PostToolUse" {
        group["matcher"] = json!("Agent");
        group["hooks"][0].as_object_mut().unwrap().remove("async");
    }
    if spec.agent == "claude" && !windows && event.event == "PreToolUse" {
        // The MCP call can arrive as soon as the hook returns.
        group["matcher"] = json!("mcp__terax__.*");
        group["hooks"][0].as_object_mut().unwrap().remove("async");
    }
    if spec.agent == "claude"
        && !windows
        && matches!(event.event, "SessionStart" | "UserPromptSubmit" | "Stop")
    {
        let name = format!("{} --rewake", event.event);
        group["hooks"][0]["command"] = json!(hook_command(Dialect::Posix, "claude", &name));
        if event.event == "Stop" {
            // The ordinary hook's || fallback would mask the exit that wakes Claude.
            group["hooks"].as_array_mut().unwrap().push(json!({
                "type":"command",
                "command":r#"if [ -n "$TERAX_CLI" ] && [ -x "$TERAX_CLI" ]; then exec "$TERAX_CLI" hook claude wait; fi"#,
                "asyncRewake":true,
                "timeout":terax_control_protocol::hook::REWAKE_SECS
            }));
        }
    }
    group
}

fn json_settings(text: &str, original: &str, remove: bool, agent: &str) -> Result<String, String> {
    let mut out = text.to_owned();
    let spec = find(agent)?;
    for event in reviewed_events(spec) {
        let path = ["hooks", event.event];
        let ours = |v: &Value| owned::group(spec, event, v);
        out = if remove {
            agent_json::restore_matching(&out, original, &path, &ours)?
        } else if wanted(spec, event) {
            agent_json::upsert(
                &out,
                &path,
                &reviewed_group(spec, event, cfg!(windows)),
                &ours,
            )?
        } else {
            agent_json::remove_matching(&out, &path, &ours)?
        };
    }
    if agent == "claude" && cfg!(unix) {
        for name in ALLOW {
            let path = ["permissions", "allow"];
            let value = json!(format!("mcp__terax__{name}"));
            if remove {
                if !agent_json::array_at(original, &path).is_some_and(|a| a.contains(&value)) {
                    out = agent_json::remove_matching(&out, &path, &|v| v == &value)?;
                }
            } else if !agent_json::array_at(&out, &path).is_some_and(|a| a.contains(&value)) {
                out = agent_json::upsert(&out, &path, &value, &|v| v == &value)?;
            }
        }
    }
    Ok(out)
}

/// The switch that stops every hook of the agent, which would leave the setup
/// in place and silent.
fn hooks_off(file: File, text: &str) -> Result<Option<&'static str>, String> {
    let (off, name) = match file {
        File::Settings => (
            agent_json::member(text, &["disableAllHooks"])? == Some(json!(true)),
            "disableAllHooks",
        ),
        File::Codex => (
            toml::from_str::<toml::Table>(text)
                .ok()
                .and_then(|root| root.get("features")?.get("hooks")?.as_bool())
                == Some(false),
            "hooks = false",
        ),
        _ => return Ok(None),
    };
    Ok(off.then_some(name))
}

fn replaced_hooks(file: File, text: &str) -> usize {
    let agent = match file {
        File::Settings => "claude",
        File::CodexHooks => "codex",
        _ => return 0,
    };
    let spec = find(agent).unwrap();
    reviewed_events(spec)
        .map(|event| {
            agent_json::array_at(text, &["hooks", event.event])
                .unwrap_or_default()
                .iter()
                .filter(|g| {
                    owned::group(spec, event, g)
                        && (!wanted(spec, event)
                            || **g != reviewed_group(spec, event, cfg!(windows)))
                })
                .count()
        })
        .sum()
}

fn transform(
    file: File,
    before: Option<&str>,
    cli: &str,
    remove: bool,
    original: Option<&str>,
) -> Result<String, String> {
    if file == File::Codex {
        return codex(before.unwrap_or_default(), cli, remove, original);
    }
    let text = json_text(before);
    let original = original.map(|text| json_text(Some(text)));
    agent_json::validate(text)?;
    let mut out = if file == File::Claude {
        let entry = json!({"type":"stdio","command":cli,"args":["mcp","claude"]});
        let path = ["mcpServers", "terax"];
        let point_to = |command: &str| {
            agent_json::replace(text, &[path[0], path[1], "command"], &json!(command))
        };
        match agent_json::member(text, &path)? {
            None => agent_json::set_member(text, &path, &entry, remove, original)?,
            Some(found) => {
                let command = own_entry(&found, "claude")
                    .or((found == entry).then_some(cli))
                    .ok_or(FOREIGN_CLAUDE)?;
                let before = agent_json::member(original.unwrap_or("{}"), &path)?;
                match (command == cli, remove) {
                    (true, true) => match taken_over(before.as_ref(), "claude", cli) {
                        Some(command) => point_to(command)?,
                        None => agent_json::set_member(text, &path, &found, true, original)?,
                    },
                    (false, false) => point_to(cli)?,
                    _ => text.into(),
                }
            }
        }
    } else {
        json_settings(
            text,
            original.unwrap_or("{}"),
            remove,
            if file == File::CodexHooks {
                "codex"
            } else {
                "claude"
            },
        )?
    };
    if blank(before) {
        out.push('\n')
    }
    Ok(out)
}

/// An agent reads an empty file like a missing one.
fn json_text(text: Option<&str>) -> &str {
    text.filter(|_| !blank(text)).unwrap_or("{}")
}

fn fragments(file: File, before: Option<&str>, after: &str) -> Result<Vec<String>, String> {
    let Some(before) = before.filter(|_| !blank(before)) else {
        return Ok(vec![after.into()]);
    };
    if file == File::Codex {
        return Ok(vec![match after.strip_prefix(before) {
            Some(suffix) => suffix.into(),
            None if toml_entry(before)?.is_some() => {
                let command = codex_command(after)?;
                let line = after[..command.start].rfind('\n').map_or(0, |at| at + 1);
                after[line..command.end].into()
            }
            None => terax_tables(after)
                .into_iter()
                .map(|table| &after[table])
                .collect(),
        }]);
    }
    agent_json::additions(before, after)
}

fn target(path: &Path) -> Result<PathBuf, String> {
    if path.exists() || path.is_symlink() {
        let p = fs::canonicalize(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("{} is a link to a missing file.", shown(path))
            } else {
                format!("{}: {e}", shown(path))
            }
        })?;
        if !p.is_file() {
            return Err(format!("{} is not a file.", shown(path)));
        }
        Ok(p)
    } else {
        let mut p = path;
        while !p.exists() {
            p = p.parent().ok_or("Missing config parent")?
        }
        Ok(fs::canonicalize(p)
            .map_err(|e| e.to_string())?
            .join(path.strip_prefix(p).unwrap()))
    }
}

/// The file of the receipt, also after it was moved and linked back, as
/// dotfile managers do. While the file Terax set up is still elsewhere, its
/// original must never be restored here.
fn same_file(record: &Original, target: &Path) -> bool {
    record.target == target
        || match fs::canonicalize(&record.target) {
            Ok(now) => now == target,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
}

fn original(record: &Original) -> Result<Option<String>, String> {
    let text = record
        .backup
        .as_deref()
        .map(fs::read_to_string)
        .transpose()
        .map_err(|_| "The original backup is missing")?;
    if hash(text.as_deref()) != record.digest {
        return Err("The original backup has changed.".into());
    }
    Ok(text)
}

fn prepare(
    dir: &Path,
    agent: &str,
    configs: &[(File, PathBuf)],
    remove: bool,
    limits: bool,
) -> Result<Plan, String> {
    let receipt = dir.join(format!("{agent}.receipt"));
    let saved = read_existing(&receipt)?;
    let records: Option<Vec<Original>> = saved
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| "Invalid setup receipt")?;
    let installed = records.is_some();
    let mut tools_update = false;
    let mut incomplete = !installed;
    let mut change = LimitsChange::None;
    let command = dir.join("terax");
    let cli = command.to_str().ok_or("Invalid path to CLI")?;
    let mut edits = vec![];
    let mut files = vec![];
    let mut replacements = 0;
    let mut digest = Sha256::new();
    digest.update([remove as u8]);
    digest.update(saved.as_deref().unwrap_or_default());
    for (index, (file, path)) in configs.iter().enumerate() {
        let target = target(path)?;
        if edits.iter().any(|e: &Edit| e.target == target) {
            return Err("Two configuration paths point to the same file.".into());
        }
        let before = read_existing(&target)?;
        let prior = records.as_ref().and_then(|v| v.get(index));
        if let Some(record) = prior.filter(|r| !same_file(r, &target)) {
            return Err(format!(
                "Terax was set up in {}, but {} is used now.",
                shown(&record.target),
                shown(&target)
            ));
        }
        let backup = prior
            .filter(|r| r.backup.is_some())
            .map(original)
            .transpose()?
            .flatten();
        let initial = backup.as_deref();
        let old = before.as_deref();
        let json = json_text(old);
        let named = |e: String| format!("{}: {e}", shown(&target));
        if installed && !remove && *file == File::Settings {
            let allow = agent_json::array_at(json, &["permissions", "allow"]).unwrap_or_default();
            tools_update |= ALLOW[..6]
                .iter()
                .all(|tool| allow.contains(&json!(format!("mcp__terax__{tool}"))))
                && !allow.contains(&json!("mcp__terax__agent_flag"));
        }
        replacements += replaced_hooks(*file, json);
        let setup = transform(*file, old, cli, false, None).map_err(named)?;
        if !remove {
            let text = if *file == File::Codex {
                old.unwrap_or_default()
            } else {
                json
            };
            if let Some(name) = hooks_off(*file, text)? {
                return Err(named(format!("{name} turns off every hook.")));
            }
        }
        incomplete |= before.as_deref() != Some(setup.as_str());
        let after = if remove {
            let left = if let Some(record) = prior {
                if record.digest == record.installed {
                    before.clone()
                } else if hash(old) == record.installed && !outdated(*file, initial, cli)? {
                    backup.clone()
                } else if before.is_none() {
                    before.clone()
                } else {
                    Some(transform(*file, old, cli, true, initial)?)
                }
            } else {
                before.clone()
            };
            match left {
                Some(text) if *file == File::Settings => Some(status_line::without(&text)?),
                left => left,
            }
        } else if limits && *file == File::Settings {
            let more = status_line::with(&setup)?;
            if more != setup {
                change = LimitsChange::Added;
            }
            Some(more)
        } else {
            Some(setup)
        };
        digest.update(target.as_os_str().as_encoded_bytes());
        // Claude rewrites unrelated state between review and Apply. Only
        // fingerprint the affected entries and the exact proposed fragments.
        let touched = match file {
            File::Codex => toml_entry(old.unwrap_or_default())?,
            File::Claude => agent_json::member(json, &["mcpServers", "terax"])?,
            File::Settings | File::CodexHooks => {
                let mut entries = vec![];
                for event in reviewed_events(find(if *file == File::CodexHooks {
                    "codex"
                } else {
                    "claude"
                })?) {
                    entries.push(agent_json::member(json, &["hooks", event.event])?);
                }
                entries.push(agent_json::member(json, &["permissions", "allow"])?);
                if *file == File::Settings {
                    entries.push(agent_json::member(json, &["statusLine"])?);
                }
                Some(json!(entries))
            }
        };
        digest.update(json!(touched).to_string());
        if before != after {
            let (a, b) = if remove {
                (&after, &before)
            } else {
                (&before, &after)
            };
            files.push(Change {
                path: shown(&target),
                edits: fragments(*file, a.as_deref(), b.as_deref().unwrap_or_default())?,
            });
        }
        edits.push(Edit {
            path: path.clone(),
            target,
            before,
            after,
        });
    }
    digest.update(serde_json::to_vec(&files).map_err(|e| e.to_string())?);
    if change == LimitsChange::Added && !incomplete {
        change = LimitsChange::Only;
    }
    Ok(Plan {
        incomplete,
        tools_update,
        previous: records.unwrap_or_default(),
        preview: Preview {
            limits: change,
            installed,
            replacements,
            coordination: cfg!(unix),
            status: None,
            revision: format!("{:x}", digest.finalize()),
            files,
        },
        edits,
        receipt,
        remove,
    })
}

fn backup(dir: &Path, text: &str) -> Result<tempfile::TempPath, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let parent = fs::canonicalize(dir.parent().unwrap()).map_err(|e| e.to_string())?;
        if dir.is_symlink() || dir.join(".git").exists() {
            return Err("Private backup directory is linked or a repository.".into());
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| e.to_string())?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
        // Some people keep their whole home folder in Git. A copy of a config
        // must not get into it.
        if parent.ancestors().any(|d| d.join(".git").exists()) {
            write_atomic(&dir.join(".gitignore"), "*\n")?;
        }
    }
    #[cfg(not(unix))]
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::Builder::new()
        .prefix("original-")
        .suffix(".bak")
        .tempfile_in(dir)
        .map_err(|e| e.to_string())?;
    tmp.write_all(text.as_bytes())
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    Ok(tmp.into_temp_path())
}

/// A settings file as the person knows it, without the prefix Windows adds.
fn shown(path: &Path) -> String {
    let path = crate::modules::git::utils::plain_path(path);
    path.display().to_string()
}

// Claude 2.1.351 locks the logical path even for a symlink. Never
// break a stale lock here. Claude owns its own recovery policy.
struct ClaudeLock(PathBuf, fs::Metadata);
impl ClaudeLock {
    fn acquire(path: &Path) -> Result<Self, String> {
        let mut name = path.as_os_str().to_owned();
        name.push(".lock");
        let lock = PathBuf::from(name);
        fs::create_dir_all(lock.parent().unwrap()).map_err(|e| e.to_string())?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match fs::create_dir(&lock) {
                Ok(()) => {
                    return Ok(Self(
                        lock.clone(),
                        fs::metadata(lock).map_err(|e| e.to_string())?,
                    ))
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if std::time::Instant::now() >= deadline {
                        return Err("Claude is saving its configuration. Try again shortly.".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    fn owned(&self) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            fs::symlink_metadata(&self.0)
                .is_ok_and(|m| m.ino() == self.1.ino() && m.dev() == self.1.dev())
        }
        #[cfg(not(unix))]
        {
            fs::symlink_metadata(&self.0).is_ok_and(|m| m.created().ok() == self.1.created().ok())
        }
    }
}
impl Drop for ClaudeLock {
    fn drop(&mut self) {
        if self.owned() {
            let _ = fs::remove_dir(&self.0);
        }
    }
}

fn apply_current(
    dir: &Path,
    agent: &str,
    paths: &[(File, PathBuf)],
    remove: bool,
    limits: bool,
    revision: &str,
) -> Result<(), String> {
    let lock = paths
        .iter()
        .find(|(file, _)| *file == File::Claude)
        .map(|(_, path)| ClaudeLock::acquire(path))
        .transpose()?;
    for _ in 0..4 {
        let plan = prepare(dir, agent, paths, remove, limits)?;
        if plan.preview.revision != revision {
            return Err(STALE.into());
        }
        match plan.commit(revision, lock.as_ref()) {
            Err(e) if e == STALE => continue,
            result => return result,
        }
    }
    Err("Configuration is still changing. Review and try again.".into())
}

fn write(path: &Path, contents: Option<&str>) -> Result<(), String> {
    if let Some(text) = contents {
        write_atomic(path, text)
    } else {
        fs::remove_file(path).map_err(|e| e.to_string())
    }
}

impl Plan {
    #[cfg(all(test, unix))]
    fn apply(&self, revision: &str) -> Result<(), String> {
        self.commit(revision, None)
    }
    fn commit(&self, revision: &str, lock: Option<&ClaudeLock>) -> Result<(), String> {
        if self.preview.revision != revision {
            return Err(STALE.into());
        }
        if (self.remove && !self.preview.installed)
            || (!self.remove && self.preview.files.is_empty() && self.preview.installed)
        {
            return Ok(());
        }
        let dir = self.receipt.parent().unwrap().join("backups");
        let mut backups = vec![];
        let mut records = vec![];
        for (index, e) in self.edits.iter().enumerate() {
            if target(&e.path)? != e.target || read_existing(&e.target)? != e.before {
                return Err(STALE.into());
            }
            if e.before != e.after
                && fs::metadata(&e.target).is_ok_and(|m| m.permissions().readonly())
            {
                return Err(format!("{} is read-only", shown(&e.target)));
            }
            records.push(Original {
                backup: if self.remove {
                    None
                } else if let Some(path) = self.previous.get(index).and_then(|r| r.backup.clone()) {
                    Some(path)
                } else if self.previous.get(index).is_some_and(|r| r.digest.is_empty()) {
                    None
                } else if let Some(text) = &e.before {
                    // Old receipts did not back up a file adopted unchanged.
                    // Recover it only while its exact original bytes are known.
                    if self.previous.get(index).is_some_and(|r| r.digest != hash(Some(text))) {
                        return Err("The original adopted configuration is no longer available. Restore it before updating setup.".into());
                    }
                    let tmp = backup(&dir, text)?;
                    let path = tmp.to_path_buf();
                    backups.push(tmp);
                    Some(path)
                } else {
                    None
                },
                target: e.target.clone(),
                digest: self
                    .previous
                    .get(index)
                    .map_or_else(|| hash(e.before.as_deref()), |p| p.digest.clone()),
                installed: hash(e.after.as_deref()),
                applied_at: match self.previous.get(index) {
                    // Open sessions have all but the limits, so none must restart.
                    Some(previous) if !self.incomplete => previous.applied_at,
                    _ => std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64,
                },
            });
        }
        let mut written: Vec<&Edit> = vec![];
        let result = (|| {
            for e in &self.edits {
                if e.before == e.after {
                    continue;
                }
                let check = || {
                    if lock.is_some_and(|l| !l.owned())
                        || target(&e.path)? != e.target
                        || read_existing(&e.target)? != e.before
                    {
                        return Err(STALE.into());
                    }
                    Ok(())
                };
                if let Some(text) = &e.after {
                    write_checked(&e.target, text, check)?
                } else {
                    check()?;
                    write(&e.target, None)?
                }
                written.push(e);
            }
            if self.remove {
                write(&self.receipt, None)
            } else {
                write_atomic(
                    &self.receipt,
                    &serde_json::to_string(&records).map_err(|e| e.to_string())?,
                )
            }
        })();
        if result.is_ok() {
            for tmp in backups {
                tmp.keep().map_err(|e| e.error.to_string())?;
            }
            for path in self.previous.iter().filter_map(|r| r.backup.as_ref()) {
                if (self.remove || !records.iter().any(|r| r.backup.as_ref() == Some(path)))
                    && path.parent() == Some(dir.as_path())
                    && path
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("original-"))
                {
                    fs::remove_file(path).map_err(|e| e.to_string())?;
                }
            }
        } else {
            for e in written.into_iter().rev() {
                if read_existing(&e.target)? == e.after {
                    write(&e.target, e.before.as_deref())?
                }
            }
        }
        result
    }
}

pub(super) fn installed(app: &tauri::AppHandle, agent: &str) -> bool {
    control::bridge_dir(app)
        .and_then(|dir| configs(agent).and_then(|paths| prepare(&dir, agent, &paths, false, false)))
        .is_ok_and(|plan| plan.preview.installed && plan.preview.files.is_empty())
}

/// Held while Terax edits an agent's configuration.
pub(super) fn lock(app: &tauri::AppHandle) -> Result<fs::File, String> {
    let dir = control::bridge_dir(app)?;
    fs::create_dir_all(&dir).map_err(|_| {
        "Could not create the private setup directory. Check its permissions and retry.".to_string()
    })?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("setup.lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    Ok(lock)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_agent_setup(
    app: tauri::AppHandle,
    agent: String,
    remove: bool,
    revision: Option<String>,
) -> Result<Preview, String> {
    super::super::fs::blocking(move || {
        let _lock = lock(&app)?;
        let dir = control::bridge_dir(&app)?;
        let paths = configs(&agent)?;
        let available = status::availability(&agent);
        let limits = agent == "claude" && status_line::chosen(&app);
        let conflict = |error: String| {
            log::warn!("agent setup: {agent} cannot be set up: {error}");
            Preview {
                limits: LimitsChange::None,
                installed: dir.join(format!("{agent}.receipt")).exists(),
                revision: String::new(),
                files: vec![],
                replacements: 0,
                coordination: cfg!(unix),
                status: Some(status::SetupStatus {
                    state: status::SetupState::Changed,
                    reason: format!("{}.", error.trim_end_matches('.')),
                    action: "Change that, then try again.".into(),
                    can_apply: false,
                    sessions: vec![],
                }),
            }
        };
        let mut plan = match prepare(&dir, &agent, &paths, remove, limits) {
            Ok(plan) => plan,
            Err(error) if revision.is_none() => return Ok(conflict(error)),
            Err(error) => return Err(error),
        };
        if let Some(revision) = revision {
            if plan.preview.revision != revision {
                return Err(STALE.into());
            }
            if !remove {
                if !matches!(available, status::Availability::Ready) {
                    return Err("Install or update the agent CLI, then review setup again.".into());
                }
                if cfg!(unix) {
                    control::install_bridge(&dir)?;
                }
            }
            apply_current(&dir, &agent, &paths, remove, limits, &revision)
                .inspect_err(|error| log::warn!("agent setup: {agent} was not changed: {error}"))?;
            let _ = app.emit("terax:agent-setup-changed", &agent);
            // The change is made. What stands in the way of the next one is no
            // reason to call it failed.
            plan = match prepare(&dir, &agent, &paths, false, limits) {
                Ok(plan) => plan,
                Err(error) => return Ok(conflict(error)),
            };
        }
        let since = plan
            .previous
            .iter()
            .map(|r| r.applied_at)
            .max()
            .unwrap_or(0);
        let sessions = if plan.preview.installed {
            status::sessions(&app, &agent, if since == 0 { u64::MAX } else { since })
        } else {
            vec![]
        };
        plan.preview.status = Some(status::classify(
            available,
            None,
            plan.preview.installed,
            plan.incomplete && !remove,
            plan.preview
                .replacements
                .max(usize::from(plan.tools_update))
                .max(usize::from(
                    plan.preview.installed && plan.previous.len() < paths.len(),
                )),
            sessions,
        ));
        if !cfg!(unix) {
            if let Some(status) = &mut plan.preview.status {
                use status::SetupState;
                status.reason = match status.state {
                    SetupState::Ready => "Set up agent alerts.".into(),
                    SetupState::SetUp => "Alerts are set up for new sessions.".into(),
                    SetupState::NeedsSession => {
                        "Setup is saved. Resume the sessions below to load the updated hooks."
                            .into()
                    }
                    _ => status.reason.clone(),
                };
                status
                    .reason
                    .push_str(" Coordination is currently supported on macOS and Linux.");
            }
        }
        Ok(plan.preview)
    })
    .await
}

#[cfg(all(test, unix))]
#[path = "../tests/agent_setup.rs"]
mod first_run;

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    /// The ordinary setup, with the limits.
    fn prepare(
        dir: &Path,
        agent: &str,
        paths: &[(File, PathBuf)],
        remove: bool,
    ) -> Result<Plan, String> {
        super::prepare(dir, agent, paths, remove, true)
    }

    fn apply(plan: Plan) {
        plan.apply(&plan.preview.revision).unwrap();
    }

    #[test]
    fn six_tool_receipt_upgrades_by_review_and_keeps_original_backup() {
        for legacy in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path();
            let path = dir.join("settings.json");
            let paths = [(File::Settings, path.clone())];
            let before = r#"{"permissions":{"allow":["user_entry"]}}"#;
            fs::write(&path, before).unwrap();
            let mut old = prepare(dir, "claude", &paths, false).unwrap();
            let after = old.edits[0].after.as_ref().unwrap();
            old.edits[0].after = Some(
                agent_json::remove_matching(after, &["permissions", "allow"], &|v| {
                    v == "mcp__terax__agent_flag"
                })
                .unwrap(),
            );
            apply(old);
            let receipt = dir.join("claude.receipt");
            let mut original: Value =
                serde_json::from_str(&fs::read_to_string(&receipt).unwrap()).unwrap();
            if legacy {
                for record in original.as_array_mut().unwrap() {
                    record.as_object_mut().unwrap().remove("applied_at");
                }
                fs::write(&receipt, original.to_string()).unwrap();
            }
            let backup = original[0]["backup"].clone();
            let update = prepare(dir, "claude", &paths, false).unwrap();
            assert!(update.preview.installed);
            assert!(update.tools_update);
            assert_eq!(
                status::classify(
                    status::Availability::Ready,
                    None,
                    true,
                    true,
                    usize::from(update.tools_update),
                    vec![]
                )
                .state,
                status::SetupState::NeedsUpdate
            );
            assert!(serde_json::to_string(&update.preview)
                .unwrap()
                .contains("mcp__terax__agent_flag"));
            apply(update);
            let renewed: Value =
                serde_json::from_str(&fs::read_to_string(&receipt).unwrap()).unwrap();
            assert_eq!(renewed[0]["backup"], backup);
            assert!(
                prepare(dir, "claude", &paths, false)
                    .unwrap()
                    .preview
                    .installed
            );
            assert_eq!(
                fs::read_to_string(&path)
                    .unwrap()
                    .matches("mcp__terax__agent_flag")
                    .count(),
                1
            );
            apply(prepare(dir, "claude", &paths, true).unwrap());
            assert_eq!(fs::read_to_string(path).unwrap(), before);
        }
    }

    #[test]
    fn limits_join_the_setup_and_an_earlier_setup_stays_complete_without_them() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path();
        let path = dir.join("settings.json");
        let paths = [(File::Settings, path.clone())];
        let before = "{\n  \"model\": \"opus\"\n}\n";
        fs::write(&path, before).unwrap();
        let line = || agent_json::member(&fs::read_to_string(&path).unwrap(), &["statusLine"]);

        // Set up before the limits were part of it, or with the limits off.
        let old = super::prepare(dir, "claude", &paths, false, false).unwrap();
        assert_eq!(old.preview.limits, LimitsChange::None);
        apply(old);
        assert_eq!(line(), Ok(None));
        let receipt = || -> Value {
            serde_json::from_str(&fs::read_to_string(dir.join("claude.receipt")).unwrap()).unwrap()
        };
        let first = receipt();
        assert!(super::prepare(dir, "claude", &paths, false, false)
            .unwrap()
            .preview
            .files
            .is_empty());

        // The offer is a review of its own and asks nobody to restart.
        let offer = prepare(dir, "claude", &paths, false).unwrap();
        assert!(!offer.incomplete);
        assert_eq!(offer.preview.limits, LimitsChange::Only);
        assert_eq!(offer.preview.files.len(), 1);
        assert!(offer.preview.files[0].edits.concat().contains("statusLine"));
        assert!(!offer.preview.files[0].edits.concat().contains("hooks\""));
        assert_eq!(line(), Ok(None));
        apply(offer);
        assert!(line().unwrap().is_some());
        let second = receipt();
        assert_eq!(second[0]["applied_at"], first[0]["applied_at"]);
        assert_eq!(second[0]["backup"], first[0]["backup"]);
        let done = prepare(dir, "claude", &paths, false).unwrap();
        assert_eq!(done.preview.limits, LimitsChange::None);
        assert!(done.preview.files.is_empty());
        apply(prepare(dir, "claude", &paths, true).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);

        let all = prepare(dir, "claude", &paths, false).unwrap();
        assert!(all.incomplete);
        assert_eq!(all.preview.limits, LimitsChange::Added);
    }

    #[test]
    fn a_status_line_of_the_person_survives_setup_and_removal() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path();
        let path = dir.join("settings.json");
        let paths = [(File::Settings, path.clone())];
        let before = r#"{"statusLine":{"type":"command","command":"~/PRIVATE.sh"}}"#;
        fs::write(&path, before).unwrap();
        let plan = prepare(dir, "claude", &paths, false).unwrap();
        assert_eq!(plan.preview.limits, LimitsChange::None);
        assert!(!serde_json::to_string(&plan.preview)
            .unwrap()
            .contains("PRIVATE"));
        apply(plan);
        let theirs = || {
            agent_json::member(&fs::read_to_string(&path).unwrap(), &["statusLine"])
                .unwrap()
                .unwrap()["command"]
                .clone()
        };
        assert_eq!(theirs(), "~/PRIVATE.sh");
        assert!(prepare(dir, "claude", &paths, false)
            .unwrap()
            .preview
            .files
            .is_empty());
        apply(prepare(dir, "claude", &paths, true).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);

        // Theirs since the review: nothing is written over it.
        fs::write(&path, "{}").unwrap();
        let review = prepare(dir, "claude", &paths, false).unwrap();
        fs::write(&path, before).unwrap();
        assert_eq!(
            apply_current(dir, "claude", &paths, false, true, &review.preview.revision),
            Err(STALE.into())
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn older_owner_hooks_are_reviewed_together_and_restored_after_foreign_edits() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path();
        let paths = [
            (File::Claude, dir.join("global.json")),
            (File::Settings, dir.join("settings.json")),
        ];
        let mut initial = String::from("{\n// retained\n\"foreign\": \"PRIVATE\", \"hooks\": {");
        for (index, (event, marker)) in [
            ("Notification", "attention"),
            ("Stop", "finished"),
            ("UserPromptSubmit", "working"),
        ]
        .iter()
        .enumerate()
        {
            if index != 0 {
                initial.push(',');
            }
            let command = format!(
                r#"[ -n "$TERAX_TERMINAL" ] && printf '{{"terminalSequence":"\\u001b]777;notify;Terax;{marker}\\u0007"}}' || true"#
            );
            initial.push_str(&format!("{}:[{}, {{\"hooks\" : [{{\"type\":\"command\",\"command\":\"foreign tool PRIVATE\"}}]}}]",json!(event),json!({"hooks":[{"type":"command","command":command}]})));
        }
        initial.push_str("}}\n");
        fs::write(&paths[1].1, &initial).unwrap();
        let plan = prepare(dir, "claude", &paths, false).unwrap();
        assert_eq!(plan.preview.replacements, 3);
        let review = serde_json::to_string(&plan.preview).unwrap();
        assert!(!review.contains("PRIVATE"));
        apply(plan);
        let installed = fs::read_to_string(&paths[1].1).unwrap();
        assert!(!installed.contains("terminalSequence"));
        assert_eq!(installed.matches("foreign tool PRIVATE").count(), 3);
        assert!(installed.contains(
            "{\"hooks\" : [{\"type\":\"command\",\"command\":\"foreign tool PRIVATE\"}]}"
        ));
        // A later update must keep the original receipt, not back up our installation.
        let changed = installed.replacen("\"timeout\": 960", "\"timeout\": 660", 1);
        fs::write(&paths[1].1, changed).unwrap();
        apply(prepare(dir, "claude", &paths, false).unwrap());
        let updated = fs::read_to_string(&paths[1].1).unwrap().replacen(
            "\"foreign\": \"PRIVATE\"",
            "\"foreign\": \"NEW\"",
            1,
        );
        fs::write(&paths[1].1, updated).unwrap();
        apply(prepare(dir, "claude", &paths, true).unwrap());
        let restored = fs::read_to_string(&paths[1].1).unwrap();
        assert!(restored.contains("\"foreign\": \"NEW\""));
        for event in ["Notification", "Stop", "UserPromptSubmit"] {
            assert_eq!(
                agent_json::array_at(&restored, &["hooks", event]).unwrap(),
                agent_json::array_at(&initial, &["hooks", event])
                    .unwrap()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
            );
        }
        assert!(!paths[0].1.exists());
    }

    #[cfg(unix)]
    #[test]
    fn reviewed_claude_upgrade_preserves_exit_two_and_restores_the_original_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let paths = [(File::Settings, dir.join("settings.json"))];
        let spec = find("claude").unwrap();
        let stop = spec.events.iter().find(|e| e.event == "Stop").unwrap();
        let old = format!(
            "{{ \"hooks\":{{\"Stop\":[{}]}} }}\n",
            hook_group(spec, stop, false)
        );
        fs::write(&paths[0].1, &old).unwrap();
        let plan = prepare(dir, "claude", &paths, false).unwrap();
        assert!(!plan.preview.files.is_empty());
        apply(plan);
        let text = fs::read_to_string(&paths[0].1).unwrap();
        let groups = agent_json::array_at(&text, &["hooks", "Stop"]).unwrap();
        let interrupts = agent_json::array_at(&text, &["hooks", "Interrupt"]).unwrap();
        assert_eq!(interrupts.len(), 1);
        assert_eq!(interrupts[0], hook_group(spec, &event("Interrupt"), false));
        assert_eq!(groups.len(), 1);
        let hooks = groups[0]["hooks"].as_array().unwrap();
        assert_eq!(hooks.len(), 2);
        assert_eq!(hooks[1]["asyncRewake"], true);
        assert!(hooks[1]["command"]
            .as_str()
            .unwrap()
            .contains("exec \"$TERAX_CLI\" hook claude wait"));
        assert!(prepare(dir, "claude", &paths, false)
            .unwrap()
            .preview
            .files
            .is_empty());
        apply(prepare(dir, "claude", &paths, true).unwrap());
        assert_eq!(fs::read_to_string(&paths[0].1).unwrap(), old);
    }

    #[test]
    fn reviewed_pre_tool_hook_is_synchronous_scoped_and_leaves_user_groups_alone() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let paths = [(File::Settings, dir.join("settings.json"))];
        let user = r#"{ "matcher": "Bash|Edit", "hooks": [{ "type": "command", "command": "private audit" }] }"#;
        let before = format!("{{\"hooks\":{{\"PreToolUse\":[{user}]}}}}\n");
        fs::write(&paths[0].1, &before).unwrap();
        let plan = prepare(dir, "claude", &paths, false).unwrap();
        let preview = plan.preview.files[0].edits.join("");
        assert!(preview.contains("mcp__terax__.*"));
        assert!(!preview.contains("private audit"));
        apply(plan);
        let installed = fs::read_to_string(&paths[0].1).unwrap();
        assert!(installed.contains(user));
        let groups = agent_json::array_at(&installed, &["hooks", "PreToolUse"]).unwrap();
        assert_eq!(groups.len(), 2);
        let ours = groups
            .iter()
            .find(|g| g["matcher"] == "mcp__terax__.*")
            .unwrap();
        assert!(ours["hooks"][0].get("async").is_none());
        assert!(ours["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("hook claude PreToolUse"));
        let again = prepare(dir, "claude", &paths, false).unwrap();
        assert!(again.preview.files.is_empty());
        apply(again);
        assert_eq!(fs::read_to_string(&paths[0].1).unwrap(), installed);
        apply(prepare(dir, "claude", &paths, true).unwrap());
        assert_eq!(fs::read_to_string(&paths[0].1).unwrap(), before);
    }

    #[test]
    fn reviewed_agent_naming_hook_is_scoped_and_preserves_user_post_tool_groups() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let paths = [(File::Settings, dir.join("settings.json"))];
        let user =
            r#"{ "matcher":"Agent", "hooks":[{"type":"command","command":"private audit"}] }"#;
        let original = format!("{{\"hooks\":{{\"PostToolUse\":[{user}]}}}}\n");
        fs::write(&paths[0].1, &original).unwrap();
        let plan = prepare(dir, "claude", &paths, false).unwrap();
        let preview = plan.preview.files[0].edits.join("");
        assert!(preview.contains("\"Agent\"") && !preview.contains("private audit"));
        apply(plan);
        let installed = fs::read_to_string(&paths[0].1).unwrap();
        assert!(installed.contains(user));
        let groups = agent_json::array_at(&installed, &["hooks", "PostToolUse"]).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[1]["matcher"], "Agent");
        let hook = &groups[1]["hooks"][0];
        assert!(hook.get("async").is_none());
        assert!(hook["command"]
            .as_str()
            .unwrap()
            .contains("hook claude PostToolUse"));
        let again = prepare(dir, "claude", &paths, false).unwrap();
        assert!(again.preview.files.is_empty());
        apply(again);
        assert_eq!(fs::read_to_string(&paths[0].1).unwrap(), installed);
        apply(prepare(dir, "claude", &paths, true).unwrap());
        assert_eq!(fs::read_to_string(&paths[0].1).unwrap(), original);
    }

    #[test]
    fn lookalikes_and_user_modified_groups_are_never_claimed() {
        let spec = find("claude").unwrap();
        for event in spec.events {
            let base = hook_group(spec, event, false);
            let mut custom = base.clone();
            custom["matcher"] = json!("custom");
            assert!(!owned::group(spec, event, &custom));
            let mut suffix = base.clone();
            suffix["hooks"][0]["command"] = json!(format!(
                "{}; echo foreign",
                base["hooks"][0]["command"].as_str().unwrap()
            ));
            assert!(!owned::group(spec, event, &suffix));
            assert!(!owned::group(
                spec,
                event,
                &json!({"hooks":[{"type":"command","command":"echo 'notify;Terax; TERAX_CLI hook '"}]})
            ));
        }
    }

    #[test]
    fn old_codex_receipt_adds_hooks_without_losing_either_original() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let paths = [
            (File::Codex, dir.join("config.toml")),
            (File::CodexHooks, dir.join("hooks.json")),
        ];
        let original_config = "# personal config\nmodel = 'fixture'\n";
        let original_hooks =
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"foreign PRIVATE"}]}]}}"#;
        fs::write(&paths[0].1, original_config).unwrap();
        fs::write(&paths[1].1, original_hooks).unwrap();
        apply(prepare(dir, "codex", &paths[..1], false).unwrap());
        let update = prepare(dir, "codex", &paths, false).unwrap();
        assert_eq!(update.previous.len(), 1);
        assert_eq!(update.preview.files.len(), 1);
        assert!(!serde_json::to_string(&update.preview)
            .unwrap()
            .contains("PRIVATE"));
        apply(update);
        assert!(prepare(dir, "codex", &paths, false)
            .unwrap()
            .preview
            .files
            .is_empty());
        apply(prepare(dir, "codex", &paths, true).unwrap());
        assert_eq!(fs::read_to_string(&paths[0].1).unwrap(), original_config);
        assert_eq!(fs::read_to_string(&paths[1].1).unwrap(), original_hooks);
    }

    #[test]
    fn updating_an_old_adopted_file_preserves_its_original() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let paths = [(File::Settings, dir.join("settings.json"))];
        let initial = json_settings("{}", "{}", false, "claude")
            .unwrap()
            .replace("\"timeout\": 960", "\"timeout\": 660");
        fs::write(&paths[0].1, &initial).unwrap();
        let receipt = json!([{"target":fs::canonicalize(&paths[0].1).unwrap(),"backup":null,"digest":hash(Some(&initial)),"installed":hash(Some(&initial))}]);
        fs::write(dir.join("claude.receipt"), receipt.to_string()).unwrap();
        apply(prepare(dir, "claude", &paths, false).unwrap());
        apply(prepare(dir, "claude", &paths, true).unwrap());
        assert_eq!(fs::read_to_string(&paths[0].1).unwrap(), initial);
    }

    #[test]
    fn new_configs_repeat_then_remove() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path();
        for (agent, paths) in [
            ("codex", vec![(File::Codex, dir.join("cx/config.toml"))]),
            (
                "claude",
                vec![
                    (File::Claude, dir.join(".claude.json")),
                    (File::Settings, dir.join("cc/settings.json")),
                ],
            ),
        ] {
            let install = || prepare(dir, agent, &paths, false).unwrap();
            let first = install();
            assert!(!first.preview.installed);
            assert_eq!(first.preview.files.len(), paths.len());
            assert!(
                first.preview.files.last().unwrap().edits[0].contains(if agent == "claude" {
                    "mcp__terax__agent_start"
                } else {
                    "default_tools_approval_mode"
                })
            );
            apply(first);
            let repeat = install();
            assert!(repeat.preview.installed && repeat.preview.files.is_empty());
            apply(repeat);
            apply(prepare(dir, agent, &paths, true).unwrap());
            assert!(paths.iter().all(|(_, p)| !p.exists()));
        }
    }

    #[test]
    fn preserve_link_mode_comments_order_prior_approvals_and_keep_secrets_private() {
        for (file,text) in [
            (File::Codex,"# before\r\nsecret = 'PRIVATE'"),
            (File::Claude,r#"{"key":"PRIVATE","mcpServers":{"other":{"command":"PRIVATE"}},"last":1}"#),
            (File::Settings,"{\n  // before\n  \"permissions\":{\"allow\":[\"Read\",\"mcp__terax__agent_start\"]},\"token\":\"PRIVATE\",\n}\n")
        ]{
            let home=tempfile::tempdir().unwrap();
            let dir=home.path();
            let real=dir.join("dotfile");
            fs::write(&real,text).unwrap();
            fs::set_permissions(&real,fs::Permissions::from_mode(0o640)).unwrap();
            let link=dir.join("link");
            symlink("dotfile",&link).unwrap();
            let paths=[(file,link.clone())];
            let plan=|remove|prepare(dir,"test",&paths,remove).unwrap();
            let setup=plan(false);
            let preview=serde_json::to_string(&setup.preview).unwrap();
            assert!(!preview.contains("PRIVATE")&&!preview.contains("mcp__terax__agent_start"));
            apply(setup);
            let updated=fs::read_to_string(&real).unwrap();
            assert!(updated.contains("PRIVATE"));
            if file==File::Settings{
                assert!(updated.contains("// before"));
                assert_eq!(updated.matches("mcp__terax__agent_start").count(),1);
            }
            assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777,0o640);
            let undo=plan(true);
            assert!(!serde_json::to_string(&undo.preview).unwrap().contains("PRIVATE"));
            apply(undo);
            assert!(link.is_symlink());
            assert_eq!(fs::read_to_string(real).unwrap(),text);
        }
    }

    #[test]
    fn stale_preview_hand_edits_and_foreign_entries() {
        for (file, initial, foreign) in [
            (
                File::Codex,
                "# initial\n",
                "[mcp_servers.terax]\ncommand='other'",
            ),
            (
                File::Claude,
                "{}",
                "{\"mcpServers\":{\"terax\":{\"command\":\"other\"}}}",
            ),
            (File::Settings, "{}", "{\"permissions\":{\"allow\":false}}"),
        ] {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path();
            let path = dir.join("config");
            let paths = [(file, path.clone())];
            let plan = |remove| prepare(dir, "test", &paths, remove);
            for invalid in [foreign, "{bad"] {
                fs::write(&path, invalid).unwrap();
                assert!(plan(false).is_err());
                assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
            }
            fs::write(&path, initial).unwrap();
            let stale = plan(false).unwrap();
            fs::write(&path, format!("{initial}\n")).unwrap();
            assert_eq!(stale.apply(&stale.preview.revision).unwrap_err(), STALE);
            assert_eq!(
                plan(false).unwrap().preview.revision,
                stale.preview.revision
            );
            fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
            let p = plan(false).unwrap();
            assert!(p
                .apply(&p.preview.revision)
                .unwrap_err()
                .contains("read-only"));
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            apply(plan(false).unwrap());
            let text = fs::read_to_string(&path).unwrap();
            let changed = if file == File::Codex {
                format!("{text}\n# manual\n")
            } else {
                text.replacen('{', "{\"manual\":1,", 1)
            };
            fs::write(&path, changed).unwrap();
            apply(plan(true).unwrap());
            let result = fs::read_to_string(&path).unwrap();
            assert!(result.contains("manual") && !result.contains("terax"));
        }
    }

    #[test]
    fn an_entry_of_another_terax_is_taken_over_and_keeps_what_was_added() {
        let home = tempfile::tempdir().unwrap();
        let theirs = home.path().join("Terax/bridges/app.crynta.terax.preview");
        fs::create_dir_all(&theirs).unwrap();
        let other = theirs.join("terax");
        let other = other.to_str().unwrap();
        for (file, agent, text) in [
            (
                File::Claude,
                "claude",
                format!(r#"{{"key":"PRIVATE","mcpServers":{{"terax":{{"type":"stdio","command":"{other}","args":["mcp","claude"],"env":{{}}}},"mine":{{"command":"x"}}}}}}"#),
            ),
            (
                File::Codex,
                "codex",
                format!("model = \"o\"\n\n[mcp_servers.terax]\ncommand = '{other}' # note\nargs = [\"mcp\", \"codex\"]\n\n[mcp_servers.terax.tools.agent_list]\napproval_mode = \"approve\"\n"),
            ),
        ] {
            let dir = home.path().join("Terax/bridges/app.crynta.terax");
            fs::create_dir_all(&dir).unwrap();
            let path = home.path().join(agent);
            fs::write(&path, &text).unwrap();
            let paths = [(file, path.clone())];

            let plan = prepare(&dir, agent, &paths, false).unwrap();
            assert!(plan.incomplete);
            let shown = plan.preview.files[0].edits.concat();
            let cli = json!(dir.join("terax")).to_string();
            let line = match file {
                File::Codex => format!("command = {cli}"),
                _ => format!("\"command\":{cli}"),
            };
            assert_eq!(shown.trim(), line);
            apply(plan);

            let changed = fs::read_to_string(&path).unwrap();
            let quoted = if file == File::Codex {
                format!("'{other}'")
            } else {
                format!("\"{other}\"")
            };
            assert_eq!(changed, text.replace(&quoted, &cli));
            let again = prepare(&dir, agent, &paths, false).unwrap();
            assert!(!again.incomplete && again.preview.files.is_empty());

            // The other one no longer owns the entry, so it must not remove it.
            let left = transform(file, Some(&changed), other, true, None);
            assert_eq!(left.unwrap(), changed);

            // Removing gives the entry back, also after somebody else wrote.
            let edited = changed
                .replace("PRIVATE", "NEW")
                .replace("model = \"o\"", "model = \"p\"");
            assert_ne!(edited, changed);
            let removed = |text: &str| {
                fs::write(&path, text).unwrap();
                prepare(&dir, agent, &paths, true).unwrap().edits[0]
                    .after
                    .clone()
                    .unwrap()
            };
            // Without its receipt the other Terax is gone, and so is its entry.
            for text in [&changed, &edited] {
                let left = removed(text);
                assert!(!left.contains("bridges"), "{left}");
                assert!(left.contains("mine") || left.contains("model"), "{left}");
            }
            fs::write(theirs.join(format!("{agent}.receipt")), "[]").unwrap();
            assert_eq!(removed(&changed), text);
            let back = json!(other).to_string();
            assert_eq!(removed(&edited), edited.replace(&cli, &back));
        }
    }

    #[test]
    fn removing_the_codex_entry_takes_its_tool_tables_and_nothing_else() {
        let cli = "/x/Terax/bridges/app.crynta.terax/terax";
        let own = codex("", cli, false, None).unwrap();
        let tools = "[mcp_servers.terax.tools.agent_list]\napproval_mode = \"approve\"\n";
        let text = format!(
            "model = \"o\"\n\n{own}\n# mine\n[mcp_servers.mine]\ncommand = \"x\"\n\n{tools}\n# last\n[tui]\na = 1\n"
        );
        assert_eq!(
            codex(&text, cli, true, None).unwrap(),
            "model = \"o\"\n\n\n# mine\n[mcp_servers.mine]\ncommand = \"x\"\n\n\n# last\n[tui]\na = 1\n"
        );
        let shown = fragments(File::Codex, Some("model = \"o\"\n"), &text).unwrap();
        assert!(shown.concat().contains(&own));
        let only = fragments(File::Codex, Some("[tui]\na = 1\n"), &text).unwrap();
        assert_eq!(only.concat(), format!("{own}{tools}"));
        // A line that only looks like a table keeps everything as it is.
        let tricky = format!("{own}note = \"\"\"\n[tui]\n\"\"\"\n");
        assert!(codex(&tricky, cli, true, None).is_err());
    }

    #[test]
    fn only_an_entry_terax_wrote_is_its_own() {
        let entry = |command: &str, args: Value| json!({"command": command, "args": args});
        let ours = "/x/Terax/bridges/app.crynta.terax-dev/terax";
        assert_eq!(
            own_entry(&entry(ours, json!(["mcp", "codex"])), "codex"),
            Some(ours)
        );
        for (command, args) in [
            (ours, json!(["mcp", "claude"])),
            (ours, json!(["mcp", "codex", "--more"])),
            ("/x/Terax/bridges/com.other/terax", json!(["mcp", "codex"])),
            ("/usr/local/bin/terax", json!(["mcp", "codex"])),
            ("terax", json!(["mcp", "codex"])),
        ] {
            assert_eq!(own_entry(&entry(command, args), "codex"), None, "{command}");
        }
    }

    #[test]
    fn a_home_folder_in_git_can_be_set_up_and_never_gets_the_copies() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("private");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(home.path().join(".git")).unwrap();
        let file = home.path().join("settings.json");
        fs::write(&file, r#"{"model":"opus"}"#).unwrap();
        let paths = [(File::Settings, file)];
        let plan = prepare(&dir, "claude", &paths, false).unwrap();
        plan.apply(&plan.preview.revision).unwrap();
        let copies = dir.join("backups");
        assert_eq!(
            fs::read_to_string(copies.join(".gitignore")).unwrap(),
            "*\n"
        );
        assert_eq!(fs::read_dir(&copies).unwrap().count(), 2);
        let plan = prepare(&dir, "claude", &paths, true).unwrap();
        plan.apply(&plan.preview.revision).unwrap();
        assert_eq!(fs::read_dir(&copies).unwrap().count(), 1);
    }

    #[test]
    fn concurrent_claude_counter_and_repeated_setup_keep_both_changes() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("private");
        let repo = home.path().join("dotfiles");
        fs::create_dir(&dir).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();
        let file = repo.join("config");
        fs::write(&file, r#"{"counter":0}"#).unwrap();
        let link = home.path().join(".claude.json");
        symlink(&file, &link).unwrap();
        let paths = [(File::Claude, link.clone())];
        let count = AtomicUsize::new(0);
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(SeqCst) {
                    {
                        let _lock = ClaudeLock::acquire(&link).unwrap();
                        let text = fs::read_to_string(&file).unwrap();
                        let n = count.load(SeqCst);
                        let next = text.replacen(
                            &format!("\"counter\":{n}"),
                            &format!("\"counter\":{}", n + 1),
                            1,
                        );
                        assert_ne!(text, next);
                        write_atomic(&file, &next).unwrap();
                        count.fetch_add(1, SeqCst);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            });
            let work = std::panic::catch_unwind(|| {
                for remove in [false, true, false, true] {
                    let preview = prepare(&dir, "claude", &paths, remove).unwrap().preview;
                    let start = count.load(SeqCst);
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                    while count.load(SeqCst) < start + 3 {
                        assert!(std::time::Instant::now() < deadline);
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    apply_current(&dir, "claude", &paths, remove, true, &preview.revision).unwrap();
                    let text = fs::read_to_string(&file).unwrap();
                    assert_eq!(text.contains("mcpServers"), !remove);
                    assert!(link.is_symlink());
                    assert_eq!(
                        fs::read_dir(&repo)
                            .unwrap()
                            .filter_map(Result::ok)
                            .filter(|e| e.path().extension().is_some_and(|x| x == "bak"))
                            .count(),
                        0
                    );
                    let backups = dir.join("backups");
                    assert_eq!(
                        fs::metadata(&backups).unwrap().permissions().mode() & 0o777,
                        0o700
                    );
                    let files: Vec<_> = fs::read_dir(backups).unwrap().flatten().collect();
                    assert_eq!(files.len(), usize::from(!remove));
                    if !remove {
                        assert_eq!(
                            files[0].metadata().unwrap().permissions().mode() & 0o777,
                            0o600
                        );
                    }
                }
            });
            done.store(true, SeqCst);
            work.unwrap();
        });
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            format!("{{\"counter\":{}}}", count.load(SeqCst))
        );
    }

    #[test]
    fn lock_contention_and_relevant_changes_refuse_without_backups() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path();
        let path = dir.join(".claude.json");
        fs::write(&path, "{}").unwrap();
        let paths = [(File::Claude, path.clone())];
        let preview = prepare(dir, "claude", &paths, false).unwrap().preview;
        let apply = || apply_current(dir, "claude", &paths, false, true, &preview.revision);
        let lock = ClaudeLock::acquire(&path).unwrap();
        assert!(apply().unwrap_err().contains("Claude is saving"));
        assert!(lock.owned());
        drop(lock);
        fs::write(&path, r#"{"mcpServers":{}}"#).unwrap();
        assert_eq!(apply().unwrap_err(), STALE);
        assert!(!dir.join("backups").exists());
    }
    #[test]
    fn unrelated_codex_edits_survive_apply_and_remove() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path();
        let path = dir.join("config.toml");
        fs::write(&path, "# original\n").unwrap();
        let paths = [(File::Codex, path.clone())];
        for remove in [false, true] {
            let preview = prepare(dir, "codex", &paths, remove).unwrap().preview;
            let text = fs::read_to_string(&path).unwrap();
            fs::write(&path, format!("{text}# unrelated\n")).unwrap();
            apply_current(dir, "codex", &paths, remove, true, &preview.revision).unwrap();
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# original\n# unrelated\n# unrelated\n"
        );
    }
}
