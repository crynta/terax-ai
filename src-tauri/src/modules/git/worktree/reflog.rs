//! Git's reflog walk displays the destination of each update. The source of
//! the first retained entry can be the last reference to a different commit.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use shared_child::SharedChild;

use super::{paths, recovery, refs, GitError, Result};
use crate::modules::git::overview::history;

const BAD_LOG: &str = "incomplete worktree reflog";
const MAX_BRANCH_LOG: u64 = 8 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct BranchLog([u8; 32]);

impl BranchLog {
    pub fn read(common: &Path, branch: &str) -> Result<(Self, Vec<u8>)> {
        if !refs::is_plausible_ref_name(branch) {
            return Err(GitError::InvalidRef(branch.into()));
        }
        let path = paths::child(common, &format!("logs/refs/heads/{branch}"))?;
        let bytes = match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() && !paths::is_link(&m) && m.len() <= MAX_BRANCH_LOG => {
                recovery::read_file(&path, m.len())?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
            _ => return Err(GitError::Unsupported(BAD_LOG)),
        };
        Ok((Self(Sha256::digest(&bytes).into()), bytes))
    }
}

pub(super) fn collect(bytes: &[u8], tips: &mut BTreeSet<String>) -> Result<()> {
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        return Err(GitError::Unsupported(BAD_LOG));
    }
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        // Reflog messages and names need not be UTF-8. Only parse the two IDs.
        let mut fields = line[..line.len() - 1].splitn(3, |b| *b == b' ');
        for _ in 0..2 {
            let oid = fields
                .next()
                .and_then(|b| std::str::from_utf8(b).ok())
                .ok_or(GitError::Unsupported(BAD_LOG))?;
            if history::oid(oid) {
                tips.insert(oid.to_owned());
            } else if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b == b'0') {
                return Err(GitError::Unsupported(BAD_LOG));
            }
        }
        if fields.next().is_none_or(|f| f.is_empty()) {
            return Err(GitError::Unsupported(BAD_LOG));
        }
    }
    Ok(())
}

pub(super) fn delete_reviewed_branch(
    main: &super::ResolvedGitDirectory,
    branch: &str,
    head: &str,
    reviewed: &BranchLog,
) -> Result<()> {
    // Deleting a ref also deletes its reflog. An old-OID comparison alone
    // misses an intervening update that returned to the original tip.
    let common = super::common_dir(main)?;
    let args = super::os_args(["update-ref", "--stdin", "--no-deref"]);
    let mut cmd = crate::modules::git::process::local_command(main, args)?;
    let request = format!("start\ndelete refs/heads/{branch} {head}\nprepare\n");
    prepared_delete(&mut cmd, &request, || {
        let (current, _) = BranchLog::read(&common, branch)?;
        if &current != reviewed {
            return Err(GitError::command(
                "delete branch",
                "the branch reflog changed. Review it before deleting the branch.",
            ));
        }
        if super::reservations::reserved(&common, branch)?
            || super::list_entries(main)?
                .iter()
                .any(|e| e.branch.as_deref() == Some(branch))
        {
            return Err(GitError::command(
                "delete branch",
                "the local branch is in use",
            ));
        }
        Ok(())
    })
}

// Git holds the ref lock from prepare to commit. Closing stdin on any error
// aborts this explicit transaction. Older Git without prepare fails closed.
fn prepared_delete(
    cmd: &mut Command,
    request: &str,
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let timeout = Duration::from_secs(super::DEFAULT_TIMEOUT_SECS);
    let child = SharedChild::spawn(
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    let result = (|| {
        let mut input = child
            .take_stdin()
            .ok_or_else(|| io::Error::other("no Git stdin"))?;
        let mut output = child
            .take_stdout()
            .ok_or_else(|| io::Error::other("no Git stdout"))?;
        let (send, receive) = mpsc::channel();
        // Only two fixed-size acknowledgements are expected. Never block
        // removal on a stalled prepare, hook, or an inherited output pipe.
        std::thread::Builder::new()
            .name("terax-ref-delete".into())
            .spawn(move || {
                for expected in [b"start: ok\nprepare: ok\n".as_slice(), b"commit: ok\n"] {
                    let mut reply = vec![0; expected.len()];
                    if output.read_exact(&mut reply).is_err()
                        || reply != expected
                        || send.send(()).is_err()
                    {
                        break;
                    }
                }
            })?;
        let ack = || {
            receive.recv_timeout(timeout).map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => GitError::TimedOut("git update-ref"),
                _ => GitError::command(
                    "delete branch",
                    "Git could not confirm the requested update",
                ),
            })
        };
        input.write_all(request.as_bytes())?;
        ack()?;
        check()?;
        input.write_all(b"commit\n")?;
        ack()
    })();
    let status = match child.wait_timeout(timeout) {
        Ok(Some(status)) => status,
        other => {
            let _ = child.kill();
            let _ = child.wait();
            other?;
            return Err(GitError::TimedOut("git update-ref"));
        }
    };
    result?;
    if !status.success() {
        return Err(GitError::command(
            "delete branch",
            "Git could not delete the branch",
        ));
    }
    Ok(())
}

#[test]
fn the_reflog_is_checked_while_git_holds_the_branch_lock() {
    use crate::modules::git::testutil::{git_command, TestRepo};

    let repo = TestRepo::new();
    repo.git(&["branch", "topic"]);
    repo.git(&["pack-refs", "--all"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let next = repo.git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "late"]);
    let branch = "refs/heads/topic";
    let mut cmd = git_command(&repo.root, &["update-ref", "--stdin", "--no-deref"]);
    let request = format!("start\ndelete {branch} {}\nprepare\n", head.trim());
    prepared_delete(&mut cmd, &request, || {
        let other = git_command(
            &repo.root,
            &[
                "-c",
                "core.filesRefLockTimeout=0",
                "update-ref",
                branch,
                next.trim(),
            ],
        )
        .output()?;
        assert!(!other.status.success());
        assert_eq!(repo.git(&["rev-parse", branch]), head);
        Ok(())
    })
    .unwrap();
    assert!(!repo.root.join(".git/logs/refs/heads/topic").exists());
    assert!(!repo.root.join(".git/refs/heads/topic.lock").exists());
    repo.git(&["branch", "topic"]);
}
