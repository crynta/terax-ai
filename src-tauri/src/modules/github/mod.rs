//! Pull requests and issues through the person's own `gh`. Terax keeps no
//! token and never talks to GitHub itself. Everything that comes back is
//! untrusted text, and nothing of a pull request is checked out or run.

pub mod commands;
mod diff;
mod gh;
mod item;
mod list;
mod merge;
mod repository;
#[cfg(test)]
mod tests;
mod types;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use super::fs::supersede::Supersede;
pub use types::*;

#[derive(Default)]
pub struct Github {
    /// What each folder belongs to, with the remotes it had at that time.
    folders: Mutex<HashMap<PathBuf, (String, Option<GithubRepo>)>>,
    /// Hosts of the person's own folders. `gh` may send its Enterprise token
    /// to any host it is given, so a link alone never adds one.
    hosts: Mutex<HashSet<String>>,
    asked: Supersede,
    #[cfg(test)]
    program: Option<PathBuf>,
}
