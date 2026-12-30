mod client;

use std::sync::atomic::{AtomicBool, Ordering};

use super::workspace::WorkspaceRegistry;
use client::Destination;
use portable_pty::CommandBuilder;

pub(crate) struct Workspace {
    destination: Destination,
    root: String,
    disconnected: AtomicBool,
}

impl Workspace {
    pub(crate) fn new(host: String, root: String) -> Result<Self, String> {
        if !valid_root(&root) || terax_ai::tools::security::check_readable(&root).is_err() {
            return Err("Choose an absolute project folder on the SSH host".into());
        }
        Ok(Self {
            destination: Destination::new(host)?,
            root,
            disconnected: AtomicBool::new(false),
        })
    }

    pub(crate) fn terminal(&self, registry: &WorkspaceRegistry) -> Result<CommandBuilder, String> {
        self.ensure_live()?;
        self.destination.terminal(registry, &self.root)
    }

    pub(crate) fn disconnect(&self) {
        self.disconnected.store(true, Ordering::Release);
    }

    pub(crate) fn ensure_live(&self) -> Result<(), String> {
        if self.disconnected.load(Ordering::Acquire) {
            return Err("SSH session ended".into());
        }
        Ok(())
    }
}

fn valid_root(path: &str) -> bool {
    let Some(relative) = path.strip_prefix('/') else {
        return false;
    };
    path.len() < 4096
        && relative.split('/').count() <= 64
        && relative.split('/').all(|part| {
            !part.is_empty()
                && part.len() <= 255
                && !part.ends_with(['.', ' '])
                && !part.contains(['\\', ':'])
                && !part.chars().any(|c| {
                    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_selected_remote_project_can_be_a_root() {
        for root in [
            "",
            "/",
            "~",
            "src",
            "./src",
            "/./src",
            "/a/..",
            "/a//b",
            "//host/src",
            "/C:/src",
            "/a\\b",
            "/a\r",
            "/a\0",
            "/.ssh",
            "/.git/objects",
            "/etc/.env",
        ] {
            assert!(Workspace::new("dev".into(), root.into()).is_err());
        }
        assert!(Workspace::new("dev".into(), "/project/漢 字".into()).is_ok());
    }

    #[test]
    fn a_new_connection_never_revives_the_old_workspace() {
        let open = || Workspace::new("dev".into(), "/project".into()).unwrap();
        let old = open();
        old.disconnect();
        let current = open();
        assert!(old.ensure_live().is_err());
        assert!(current.ensure_live().is_ok());
    }
}
