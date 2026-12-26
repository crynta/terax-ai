pub mod branch;
pub mod checkpoint;
pub mod commands;
pub mod commands_review;
pub mod diff;
#[cfg(test)]
mod edge_tests;
pub mod errors;
#[cfg(test)]
mod feedback_tests;
#[cfg(test)]
mod followup_tests;
#[cfg(test)]
mod hardening_tests;
pub mod operations;
pub mod parser;
pub mod patch;
mod plumbing;
pub(crate) use plumbing::{common_dir, head_commit_opt, open_worktree, remote_config};
mod process;
pub(crate) use process::{inherited_git_env_to_strip, workspace_command};
pub mod refs;
pub mod review;
pub mod review_page;
#[cfg(test)]
pub(crate) mod review_tests;
#[cfg(test)]
mod tasks_tests;
#[cfg(test)]
pub(crate) mod testutil;
pub mod turn_marks;
pub mod turn_restore;
#[cfg(test)]
mod turn_tests;
pub mod types;
mod untracked;
pub mod utils;
pub mod watch;
pub mod worktree;

pub mod commands_tasks;
pub mod project_config;
mod task_state;
pub mod task_worktree;
#[cfg(test)]
mod task_worktree_tests;
