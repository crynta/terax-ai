use regex::{RegexSet, RegexSetBuilder};
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PathPolicy {
    secret_basenames: Vec<String>,
    protected_dirs: Vec<String>,
}

const SYSTEM_DIRECTORIES: &[&str] = &[
    "/etc",
    "/var/db",
    "/var/root",
    "/system",
    "/library/keychains",
    "/library/launchagents",
    "/library/launchdaemons",
    "/private/etc",
    "/private/var/db",
    "/usr/bin",
    "/usr/sbin",
    "/usr/local/bin",
    "/bin",
    "/sbin",
    "/boot",
    "/windows",
    "/program files",
    "/program files (x86)",
    "/programdata",
];

fn comparison_form(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let normalized = normalized.strip_prefix("//?/").unwrap_or(&normalized);
    let normalized = if normalized
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && normalized.as_bytes().get(1) == Some(&b':')
    {
        &normalized[2..]
    } else {
        normalized
    };
    let parts: Vec<_> = normalized
        .split('/')
        .filter_map(|part| {
            let part = part
                .split(':')
                .next()
                .unwrap_or_default()
                .trim_end_matches(|c: char| c == '.' || c == '\u{feff}' || c.is_whitespace());
            (!part.is_empty()).then_some(part)
        })
        .collect();
    format!("/{}/", parts.join("/").to_lowercase())
}

pub fn check_readable(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("Refused: empty path.".into());
    }
    if path.chars().any(|c| c < ' ') {
        return Err("Refused: path contains control bytes.".into());
    }
    static POLICY: OnceLock<(RegexSet, Vec<String>)> = OnceLock::new();
    let (patterns, directories) = POLICY.get_or_init(|| {
        let policy: PathPolicy =
            serde_json::from_str(include_str!("../../../../../web/src/core/pathPolicy.json"))
                .expect("valid path policy");
        let patterns = RegexSetBuilder::new(policy.secret_basenames)
            .case_insensitive(true)
            .build()
            .expect("valid secret patterns");
        (patterns, policy.protected_dirs)
    });
    let basename = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    if patterns.is_match(basename.replace('\u{feff}', " ").as_str()) {
        return Err(format!(
            "Refused: \"{basename}\" matches a sensitive-file pattern."
        ));
    }
    let comparison = comparison_form(path);
    if let Some(directory) = directories
        .iter()
        .find(|dir| comparison.contains(&format!("{dir}/")))
    {
        return Err(format!(
            "Refused: path is inside a protected directory ({}).",
            directory.trim_start_matches('/')
        ));
    }
    Ok(())
}

pub fn check_writable(path: &str) -> Result<(), String> {
    check_readable(path)?;
    let comparison = comparison_form(path);
    if let Some(directory) = SYSTEM_DIRECTORIES
        .iter()
        .find(|dir| comparison.starts_with(&format!("{dir}/")))
    {
        return Err(format!(
            "Refused: writes under \"{directory}\" are not allowed."
        ));
    }
    Ok(())
}

fn root_target_input(command: &str) -> std::borrow::Cow<'_, str> {
    let literal = command.trim_start_matches(' ');
    if !literal.contains(['\'', '"'])
        || !(literal.starts_with("rm ")
            || literal.starts_with("echo ")
            || literal.starts_with("printf "))
        || !literal
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" -_./*'\"".contains(&b))
    {
        return command.into();
    }

    let mut quote = None;
    let mut words = String::with_capacity(literal.len());
    for c in literal.chars() {
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            (Some(_), ' ') => words.push('_'),
            _ => words.push(c),
        }
    }
    if quote.is_some() {
        return command.into();
    }
    words.into()
}

fn removes_root(command: &str) -> bool {
    if !command.contains("rm") {
        return false;
    }
    static ROOT: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = ROOT.get_or_init(|| {
        let boundary = if cfg!(windows) { r"[\s;&|<>]" } else { "[ ;&|<>]" };
        let flags = r"\brm\s+(-[a-zA-Z]*r[a-zA-Z]*f[a-zA-Z]*|-[a-zA-Z]*f[a-zA-Z]*r[a-zA-Z]*|--recursive\s+--force|--force\s+--recursive)\s+";
        let target = r#"['"]?/+(?:(?:['"]?\.{1,2})?['"]?/+)*['"]?(?:\*/*|\.{1,2})?['"]?"#;
        regex::Regex::new(&format!("{flags}{target}(?:{boundary}|$)")).expect("valid root rule")
    });
    pattern.is_match(&root_target_input(command))
}

const SHELL_RULES: &[(&str, &str)] = &[
    (
        r#"\brm\s+-[a-zA-Z]*r[a-zA-Z]*f[a-zA-Z]*\s+(['"]?(~(/[^\s'"]*)?|\$\{?HOME\}?(/[^\s'"]*)?)['"]?)(\s|$|;|&|\|)"#,
        "command attempts to recursively delete the home directory.",
    ),
    (r"--no-preserve-root", "--no-preserve-root is not allowed."),
    (
        r"(?i)\bdd\b[^|]*\bof=/dev/(disk|sd|nvme|hd)",
        "dd to a block device is not allowed.",
    ),
    (
        r"\b(mkfs(\.[a-z0-9]+)?|fdisk|parted)\b|(?i:\bdiskutil\s+erase)",
        "disk-formatting commands are not allowed.",
    ),
    (
        r":\s*\(\s*\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;",
        "fork-bomb pattern detected.",
    ),
    (
        r"\b(curl|wget)\b[^|;&]*\|\s*(ba|z|k|d|fi|c)?sh\b",
        "piping a network download directly into a shell is blocked. Download first, inspect, then run.",
    ),
];

pub fn check_shell_command(command: &str) -> Result<(), String> {
    if command.trim().is_empty() {
        return Err("Refused: empty command.".into());
    }
    if command.chars().any(|c| c < ' ') {
        return Err("Refused: command contains control characters (including CR/LF). Commands must be single-line.".into());
    }
    if command.chars().any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}')) {
        return Err("Refused: command contains Unicode bidirectional override characters.".into());
    }
    if removes_root(command) {
        return Err("Refused: command attempts to recursively delete the filesystem root.".into());
    }
    static RULES: OnceLock<RegexSet> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        RegexSet::new(SHELL_RULES.iter().map(|rule| rule.0)).expect("valid shell rules")
    });
    if let Some(rule) = rules.matches(command).iter().next() {
        return Err(format!("Refused: {}", SHELL_RULES[rule].1));
    }
    Ok(())
}
