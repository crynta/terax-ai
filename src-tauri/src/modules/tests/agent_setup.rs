//! The setup as a new person meets it: both files of an agent, in a folder of
//! their own, from the first press to the removal.
use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

struct Home {
    root: tempfile::TempDir,
    agent: &'static str,
}

impl Home {
    fn new(agent: &'static str) -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("private")).unwrap();
        Self { root, agent }
    }
    fn paths(&self) -> Vec<(File, PathBuf)> {
        let at = |file: &str| self.root.path().join(file);
        if self.agent == "claude" {
            vec![
                (File::Claude, at(".claude.json")),
                (File::Settings, at(".claude/settings.json")),
            ]
        } else {
            vec![
                (File::Codex, at(".codex/config.toml")),
                (File::CodexHooks, at(".codex/hooks.json")),
            ]
        }
    }
    fn path(&self, index: usize) -> PathBuf {
        self.paths()[index].1.clone()
    }
    fn write(&self, index: usize, text: &str) {
        let path = self.path(index);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn read(&self, index: usize) -> Option<String> {
        read_existing(&self.path(index)).unwrap()
    }
    fn both(&self) -> Vec<Option<String>> {
        vec![self.read(0), self.read(1)]
    }
    fn plan(&self, remove: bool) -> Result<Plan, String> {
        prepare(
            &self.root.path().join("private"),
            self.agent,
            &self.paths(),
            remove,
            self.agent == "claude",
        )
    }
    fn press(&self, remove: bool) -> Result<(), String> {
        let revision = self.plan(remove)?.preview.revision;
        self.press_reviewed(remove, &revision)
    }
    fn press_reviewed(&self, remove: bool, revision: &str) -> Result<(), String> {
        apply_current(
            &self.root.path().join("private"),
            self.agent,
            &self.paths(),
            remove,
            self.agent == "claude",
            revision,
        )
    }
    fn complete(&self) -> bool {
        self.plan(false)
            .is_ok_and(|plan| plan.preview.installed && plan.preview.files.is_empty())
    }
    /// Nothing of Terax but its private folder, and no half-written file.
    fn leftovers(&self) -> Vec<String> {
        let mut found = vec![];
        let mut folders = vec![self.root.path().to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.contains("terax-tmp") || name.ends_with(".lock") {
                    found.push(name);
                } else if entry.file_type().unwrap().is_dir() {
                    folders.push(entry.path());
                }
            }
        }
        found
    }
}

const AGENTS: [&str; 2] = ["claude", "codex"];

#[test]
fn an_empty_file_is_set_up_like_a_missing_one_and_comes_back_empty() {
    for agent in AGENTS {
        for empty in ["", "\n", "  \r\n\t\n"] {
            let home = Home::new(agent);
            home.write(0, empty);
            home.write(1, empty);
            home.press(false)
                .unwrap_or_else(|e| panic!("{agent} {empty:?}: {e}"));
            assert!(home.complete(), "{agent} {empty:?}");
            home.press(true).unwrap();
            assert_eq!(home.both(), [Some(empty.into()), Some(empty.into())]);
        }
    }
}

#[test]
fn a_file_with_a_byte_order_mark_keeps_it() {
    for agent in AGENTS {
        let home = Home::new(agent);
        let first = if agent == "claude" {
            "\u{feff}{\"numStartups\": 3}\r\n"
        } else {
            "\u{feff}model = \"fixture\"\r\n"
        };
        let second = "\u{feff}{\r\n  \"hooks\": {}\r\n}\r\n";
        home.write(0, first);
        home.write(1, second);
        home.press(false).unwrap_or_else(|e| panic!("{agent}: {e}"));
        assert!(home.complete(), "{agent}");
        assert!(home
            .both()
            .iter()
            .flatten()
            .all(|t| t.starts_with('\u{feff}')));
        home.press(true).unwrap();
        assert_eq!(home.both(), [Some(first.into()), Some(second.into())]);
    }
}

#[test]
fn a_damaged_file_is_named_and_neither_file_is_written() {
    for (agent, index, text) in [
        ("claude", 0, "{\"numStartups\": "),
        ("claude", 1, "{\"hooks\": {,}}"),
        ("claude", 1, "{\"hooks\": []}"),
        ("codex", 0, "model = \n"),
        ("codex", 1, "not json"),
    ] {
        let home = Home::new(agent);
        home.write(index, text);
        let error = home.plan(false).err().expect(text);
        let name = home
            .path(index)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(error.contains(&name), "{agent} {text}: {error}");
        assert_eq!(home.read(index).as_deref(), Some(text));
        assert_eq!(home.read(1 - index), None);
    }
}

#[test]
fn a_file_or_folder_that_cannot_be_written_leaves_both_files_alone() {
    for agent in AGENTS {
        let texts = if agent == "claude" {
            ["{}\n", "{}\n"]
        } else {
            ["# mine\n", "{}\n"]
        };
        for locked in 0..2 {
            let home = Home::new(agent);
            home.write(0, texts[0]);
            home.write(1, texts[1]);
            let path = home.path(locked);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
            let error = home.press(false).unwrap_err();
            assert!(error.contains("read-only"), "{error}");
            assert_eq!(home.both(), texts.map(|t| Some(t.to_string())), "{agent}");
            assert!(!home.plan(false).unwrap().preview.installed);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            home.press(false).unwrap();
            assert!(home.complete());
        }
        // The second file fails after the first one was written.
        let home = Home::new(agent);
        home.write(0, texts[0]);
        home.write(1, texts[1]);
        let folder = if agent == "claude" {
            home.path(1).parent().unwrap().to_path_buf()
        } else {
            let real = home.root.path().join("locked");
            fs::create_dir(&real).unwrap();
            fs::rename(home.path(1), real.join("hooks.json")).unwrap();
            symlink(real.join("hooks.json"), home.path(1)).unwrap();
            real
        };
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
        let error = home.press(false).unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(home.both(), texts.map(|t| Some(t.to_string())), "{agent}");
        assert!(home.leftovers().is_empty(), "{:?}", home.leftovers());
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        home.press(false).unwrap();
        assert!(home.complete());
    }
}

/// What 0.9.0 wrote: the whole file through serde, hooks and the person's own.
fn from_090(agent: &str) -> String {
    let events = if agent == "claude" {
        [
            ("UserPromptSubmit", "working"),
            ("Notification", "attention"),
            ("Stop", "finished"),
        ]
    } else {
        [
            ("UserPromptSubmit", "working"),
            ("PermissionRequest", "attention"),
            ("Stop", "finished"),
        ]
    };
    let mut root = json!({ "model": "own", "hooks": {
        "Stop": [{ "matcher": "", "hooks": [{ "type": "command", "command": "say own" }] }]
    }});
    for (event, state) in events {
        let command = if agent == "claude" {
            format!(
                r#"[ -n "$TERAX_TERMINAL" ] && printf '{{"terminalSequence":"\\u001b]777;notify;Terax;{state}\\u0007"}}' || true"#
            )
        } else {
            format!(
                r#"[ -n "$TERAX_TERMINAL" ] && printf '\033]777;notify;Terax;{agent};{state}\007' > /dev/tty; printf '{{}}'"#
            )
        };
        let hooks = root["hooks"].as_object_mut().unwrap();
        let groups = hooks.entry(event).or_insert_with(|| json!([]));
        groups
            .as_array_mut()
            .unwrap()
            .push(json!({ "hooks": [{ "type": "command", "command": command }] }));
    }
    serde_json::to_string_pretty(&root).unwrap()
}

#[test]
fn the_hooks_of_090_are_replaced_once_and_come_back_on_removal() {
    for agent in AGENTS {
        let home = Home::new(agent);
        let old = from_090(agent);
        home.write(1, &old);
        let plan = home.plan(false).unwrap();
        assert_eq!(plan.preview.replacements, 3, "{agent}");
        assert!(plan.incomplete && !plan.preview.installed);
        home.press(false).unwrap();
        let text = home.read(1).unwrap();
        assert!(!text.contains("777;notify"), "{text}");
        assert_eq!(text.matches("say own").count(), 1);
        assert!(text.contains("\"model\": \"own\""));
        assert!(home.complete());
        assert_eq!(home.plan(false).unwrap().preview.replacements, 0);
        home.press(true).unwrap();
        assert_eq!(home.both(), [None, Some(old)]);
    }
}

#[test]
fn a_second_press_changes_nothing_and_keeps_the_first_backup() {
    for agent in AGENTS {
        let home = Home::new(agent);
        home.write(1, "{ \"own\": 1 }\n");
        let reviewed = home.plan(false).unwrap().preview.revision;
        home.press_reviewed(false, &reviewed).unwrap();
        let first = home.both();
        // The other window still shows the review from before.
        assert_eq!(home.press_reviewed(false, &reviewed), Err(STALE.into()));
        home.press(false).unwrap();
        assert_eq!(home.both(), first);
        let backups = home.root.path().join("private/backups");
        assert_eq!(fs::read_dir(&backups).unwrap().count(), 1);
        home.press(true).unwrap();
        assert_eq!(home.both(), [None, Some("{ \"own\": 1 }\n".into())]);
        assert_eq!(fs::read_dir(&backups).unwrap().count(), 0);
        home.press(true).unwrap();
        assert!(home.leftovers().is_empty());
    }
}

#[test]
fn a_config_moved_into_a_dotfiles_folder_after_setup_can_still_be_changed() {
    for agent in AGENTS {
        for whole_folder in [false, true] {
            let home = Home::new(agent);
            let original = "{ \"own\": 1 }\n";
            home.write(1, original);
            home.press(false).unwrap();
            let dotfiles = home.root.path().join("dotfiles");
            let path = home.path(1);
            let moved = if whole_folder {
                path.parent().unwrap()
            } else {
                &path
            };
            fs::create_dir(&dotfiles).unwrap();
            let real = dotfiles.join(moved.file_name().unwrap());
            fs::rename(moved, &real).unwrap();
            symlink(&real, moved).unwrap();

            assert!(home.complete(), "{agent} {whole_folder}");
            let text = home.read(1).unwrap();
            let start = text.find("Stop").unwrap();
            fs::write(
                &path,
                format!("{}Halt{}", &text[..start], &text[start + 4..]),
            )
            .unwrap();
            assert!(!home.complete());
            home.press(false).unwrap();
            assert!(home.complete());
            fs::write(&path, &text).unwrap();
            home.press(true).unwrap();
            let left = home.read(1).unwrap();
            assert!(
                !left.contains("TERAX") && left.contains("\"own\": 1"),
                "{left}"
            );
            assert!(moved.is_symlink());
        }
    }
}

#[test]
fn another_config_folder_never_gets_the_original_of_the_first() {
    let home = Home::new("claude");
    home.write(1, "{ \"own\": 1 }\n");
    home.press(false).unwrap();
    let old = home.path(1);
    let other = home.root.path().join("other/settings.json");
    fs::create_dir(other.parent().unwrap()).unwrap();
    fs::write(&other, "{ \"other\": 2 }\n").unwrap();
    let paths = [
        (File::Claude, home.path(0)),
        (File::Settings, other.clone()),
    ];
    let private = home.root.path().join("private");
    for remove in [false, true] {
        let error = prepare(&private, "claude", &paths, remove, true)
            .err()
            .unwrap();
        assert!(
            error.contains(old.to_str().unwrap()) && error.contains(other.to_str().unwrap()),
            "{error}"
        );
    }
    assert_eq!(fs::read_to_string(&other).unwrap(), "{ \"other\": 2 }\n");
    home.press(true).unwrap();
    assert_eq!(home.read(1).as_deref(), Some("{ \"own\": 1 }\n"));
}

#[test]
fn a_link_to_nothing_is_explained_with_its_path() {
    for agent in AGENTS {
        let home = Home::new(agent);
        let path = home.path(1);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(home.root.path().join("gone/file"), &path).unwrap();
        let error = home.plan(false).err().unwrap();
        assert!(error.contains(path.to_str().unwrap()), "{error}");
        assert!(path.is_symlink());
    }
}

#[test]
fn servers_of_the_person_stay_and_a_table_on_one_line_is_not_called_damaged() {
    let home = Home::new("codex");
    let own = "[mcp_servers.docs]\ncommand = \"docs\"\n\n[tools]\nweb = true\n";
    home.write(0, own);
    home.press(false).unwrap();
    let text = home.read(0).unwrap();
    assert!(text.starts_with(own));
    assert!(toml::from_str::<toml::Table>(&text).unwrap()["mcp_servers"]
        .as_table()
        .unwrap()
        .contains_key("docs"));
    home.press(true).unwrap();
    assert_eq!(home.read(0).as_deref(), Some(own));

    let home = Home::new("codex");
    let inline = "mcp_servers = { docs = { command = \"docs\" } }\n";
    home.write(0, inline);
    let error = home.plan(false).err().unwrap();
    assert!(
        error.contains("one line") && !error.contains("Invalid"),
        "{error}"
    );
    assert_eq!(home.read(0).as_deref(), Some(inline));

    let home = Home::new("claude");
    home.write(0, "{\"mcpServers\": {\"docs\": {\"command\": \"docs\"}}}");
    home.press(false).unwrap();
    let text = home.read(0).unwrap();
    let servers = agent_json::member(&text, &["mcpServers"]).unwrap().unwrap();
    assert_eq!(servers.as_object().unwrap().len(), 2);
}

#[test]
fn hooks_that_are_turned_off_are_never_called_ready() {
    let home = Home::new("claude");
    home.write(1, "{ \"disableAllHooks\": true }\n");
    let error = home.plan(false).err().unwrap();
    assert!(error.contains("disableAllHooks"), "{error}");
    home.write(1, "{ \"disableAllHooks\": false }\n");
    home.press(false).unwrap();
    assert!(home.complete());
    let text = home
        .read(1)
        .unwrap()
        .replace("\"disableAllHooks\": false", "\"disableAllHooks\": true");
    fs::write(home.path(1), text).unwrap();
    assert!(!home.complete());
    home.press(true).unwrap();
    assert_eq!(
        home.read(1).as_deref(),
        Some("{ \"disableAllHooks\": true }\n")
    );

    for off in ["[features]\nhooks = false\n", "features.hooks = false\n"] {
        let home = Home::new("codex");
        home.write(0, off);
        let error = home.plan(false).err().unwrap();
        assert!(error.contains("hooks = false"), "{error}");
        home.write(0, "[features]\nhooks = true\n");
        home.press(false).unwrap();
        assert!(home.complete());
    }
}

#[test]
fn a_deleted_config_is_repaired_and_can_be_removed() {
    for agent in AGENTS {
        let home = Home::new(agent);
        home.write(1, "{ \"own\": 1 }\n");
        home.press(false).unwrap();
        for index in 0..2 {
            fs::remove_file(home.path(index)).unwrap();
        }
        let plan = home.plan(false).unwrap();
        assert!(plan.incomplete && plan.preview.installed);
        home.press(false).unwrap();
        assert!(home.complete());
        for index in 0..2 {
            fs::remove_file(home.path(index)).unwrap();
        }
        home.press(true).unwrap();
        assert_eq!(home.both(), [None, None]);
        assert!(!home.plan(false).unwrap().preview.installed);
    }
}
