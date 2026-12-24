#[derive(Default)]
pub(super) struct Titles {
    folder: String,
    last: String,
    modes: u8,
    require_ui: bool,
}

impl Titles {
    pub fn preexec(&mut self) {
        self.modes = 0;
        self.require_ui = true;
    }

    pub fn clear(&mut self) {
        self.last.clear();
        self.modes = 0;
        self.require_ui = false;
    }

    // Shell preexec titles can follow 133;C and prompt titles can precede
    // 133;D. Look for the intervening TUI taking over the terminal. Sampling
    // the foreground PID at read time would misattribute buffered shell bytes.
    pub fn mode(&mut self, number: u16, enabled: bool) {
        let bit = match number {
            2004 => 1, // bracketed paste
            1004 => 2, // focus reporting
            1049 => 4, // alternate screen
            _ => return,
        };
        if enabled {
            self.modes |= bit;
            self.require_ui = true;
        } else {
            self.modes &= !bit;
        }
    }

    pub fn set_cwd(&mut self, cwd: &str) {
        let folder = cwd
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default();
        folder.clone_into(&mut self.folder);
    }

    pub fn osc7(&mut self, bytes: &[u8]) {
        let Some(path) = bytes.strip_prefix(b"file://") else {
            return;
        };
        if let Ok(decoded) = percent_encoding::percent_decode(path).decode_utf8() {
            self.set_cwd(&decoded);
        }
    }

    pub fn in_ui(&self) -> bool {
        self.modes != 0
    }

    // Codex emits "name | folder" and shortens long names to 45 + "...".
    // Never use the lossy spinner/control stripping in changed() for matching.
    pub fn codex_name<'a>(&self, bytes: &'a [u8]) -> Option<&'a str> {
        if !self.in_ui() {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        let text = text
            .strip_prefix("[ ! ] Action Required | ")
            .or_else(|| text.strip_prefix("[ . ] Action Required | "))
            .unwrap_or_else(|| {
                let mut chars = text.chars();
                match (chars.next(), chars.next()) {
                    (
                        Some('⠋' | '⠙' | '⠹' | '⠸' | '⠼' | '⠴' | '⠦' | '⠧' | '⠇' | '⠏'),
                        Some(' '),
                    ) => chars.as_str(),
                    _ => text,
                }
            });
        let name = match text.rsplit_once(" | ") {
            Some((name, folder)) if !self.folder.is_empty() && folder == self.folder => name,
            Some(_) => return None,
            None => text,
        };
        if name.trim() != name
            || name.starts_with(prefix)
            || name.chars().any(control)
            || name.contains(" | ")
            || name.ends_with("...")
            || name.ends_with('…')
            || name.chars().count() > 48
            || name.eq_ignore_ascii_case(&self.folder)
            || generic(name)
        {
            return None;
        }
        Some(name)
    }

    pub fn reset_to_folder(&mut self, bytes: &[u8]) -> bool {
        if self.last.is_empty() || self.folder.is_empty() {
            return false;
        }
        let text = std::str::from_utf8(bytes)
            .unwrap_or_default()
            .trim_start_matches(prefix)
            .trim_end();
        if !text.eq_ignore_ascii_case(&self.folder) {
            return false;
        }
        self.last.clear();
        true
    }

    pub fn changed(&mut self, bytes: &[u8], hooked: bool) -> Option<String> {
        if self.modes == 0 && (self.require_ui || !hooked) {
            return None;
        }
        let text = std::str::from_utf8(bytes)
            .ok()?
            .trim_start_matches(prefix)
            .trim_end();
        let text = match text.rsplit_once(" | ") {
            Some((task, folder)) if folder.eq_ignore_ascii_case(&self.folder) => task.trim_end(),
            _ => text,
        };
        // Spinner frames normally differ only in the prefix.
        if text == self.last || text.eq_ignore_ascii_case(&self.folder) {
            return None;
        }
        let mut title: String = text.chars().filter(|&ch| !control(ch)).take(120).collect();
        title.truncate(title.trim_end().len());
        if title == self.last || title.eq_ignore_ascii_case(&self.folder) || generic(&title) {
            return None;
        }
        self.last.clone_from(&title);
        Some(title)
    }
}

fn control(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

fn prefix(ch: char) -> bool {
    ch.is_whitespace()
        || control(ch)
        || matches!(ch,
        '*' | '✳' | '✻' | '✽' | '✶' | '✢' | '✦' | '✧' | '·' | '•' | '⏺' | '⏵' |
        '✓' | '✔' | '✗' | '⚠' | '●'..='◓' | '○' | '\u{2800}'..='\u{28ff}' |
        '\u{fe0f}' | '\u{2705}' | '\u{274c}' | '\u{23f3}' | '\u{1f534}' | '\u{1f535}' |
        '\u{1f7e0}'..='\u{1f7eb}')
}

fn generic(text: &str) -> bool {
    if text.is_empty() || matches!(text, "." | ".." | "~") || text.starts_with("file://") {
        return true;
    }
    if text.contains(['/', '\\']) {
        return text.starts_with(['/', '\\', '~', '.'])
            || text.as_bytes().get(1) == Some(&b':')
            || !text.contains(char::is_whitespace);
    }
    let lower = text.trim_start_matches('-').to_ascii_lowercase();
    let name = lower.strip_suffix(".exe").unwrap_or(&lower);
    super::DEFAULT_AGENTS.contains(&name)
        || matches!(
            name,
            "claude code"
                | "openai codex"
                | "sh"
                | "bash"
                | "zsh"
                | "fish"
                | "dash"
                | "ksh"
                | "csh"
                | "tcsh"
                | "nu"
                | "pwsh"
                | "powershell"
                | "cmd"
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codex_turn_decorations_preserve_the_exact_name() {
        let mut titles = Titles::default();
        titles.set_cwd("/fixture/project");
        titles.mode(2004, true);
        for prefix in [
            "",
            "⠋ ",
            "⠙ ",
            "⠹ ",
            "⠸ ",
            "⠼ ",
            "⠴ ",
            "⠦ ",
            "⠧ ",
            "⠇ ",
            "⠏ ",
            "[ ! ] Action Required | ",
            "[ . ] Action Required | ",
        ] {
            let title = format!("{prefix}Fixture name | project");
            assert_eq!(
                titles.codex_name(title.as_bytes()),
                Some("Fixture name"),
                "{title}"
            );
        }
    }
}
