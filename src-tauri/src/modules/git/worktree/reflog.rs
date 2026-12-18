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
    let mut committing = false;
    let result = prepared_delete(&mut cmd, &request, || {
        let (current, _) = BranchLog::read(&common, branch)?;
        if &current != reviewed {
            return Err(GitError::command(
                "delete branch",
                "the branch reflog changed. Review it before deleting the branch.",
            ));
        }
        check_unused(main, &common, branch)?;
        committing = true;
        Ok(())
    });
    if !committing {
        return result;
    }
    confirm_delete(main, &common, branch, head, result)
}

fn check_unused(main: &super::ResolvedGitDirectory, common: &Path, branch: &str) -> Result<()> {
    if super::reservations::reserved(common, branch)?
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
}

pub(super) fn branch_present(main: &super::ResolvedGitDirectory, branch: &str) -> Result<bool> {
    if !refs::is_plausible_ref_name(branch) {
        return Err(GitError::InvalidRef(branch.into()));
    }
    let full = format!("refs/heads/{branch}");
    let status = super::inspect_local(
        main,
        super::os_args(["show-ref", "--exists", &full]),
        None,
        16 * 1024,
    )?;
    if !status.timed_out && !status.truncated {
        match status.exit_code {
            Some(0) => return Ok(true),
            Some(2) => return Ok(false),
            Some(129) => return legacy_branch_present(main, &full),
            _ => {}
        }
    }
    Err(GitError::Unsupported(UNKNOWN_BRANCH))
}

const UNKNOWN_BRANCH: &str = "cannot verify the local branch. Refresh Git status.";

// Older Git has no --exists. --verify alone can report a broken loose
// ref as missing, so check the pathname too. Removal requires file-backed refs.
fn legacy_branch_present(main: &super::ResolvedGitDirectory, full: &str) -> Result<bool> {
    let check = super::inspect_local(
        main,
        super::os_args(["show-ref", "--verify", "--quiet", full]),
        None,
        1024,
    )?;
    if check.timed_out || check.truncated || !check.stderr.is_empty() {
        return Err(GitError::Unsupported(UNKNOWN_BRANCH));
    }
    match check.exit_code {
        Some(0) => Ok(true),
        Some(1) => {
            let file = paths::child(&super::common_dir(main)?, full)?;
            match fs::symlink_metadata(file) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
                _ => Err(GitError::Unsupported(UNKNOWN_BRANCH)),
            }
        }
        _ => Err(GitError::Unsupported(UNKNOWN_BRANCH)),
    }
}

fn confirm_delete(
    main: &super::ResolvedGitDirectory,
    common: &Path,
    branch: &str,
    head: &str,
    result: Result<()>,
) -> Result<()> {
    // The branch lock does not lock another checkout's HEAD. A concurrent
    // switch can finish after prepare. Never replace a ref someone recreated.
    if let Err(reason) = check_unused(main, common, branch) {
        if matches!(branch_present(main, branch), Ok(true)) {
            return Err(reason);
        }
        let create = format!("create refs/heads/{branch} {head}\n");
        let restore = super::inspect_local(
            main,
            super::os_args(["update-ref", "--stdin", "--no-deref"]),
            Some(create.into_bytes()),
            1024,
        );
        if restore.as_ref().is_ok_and(super::probe_conclusive) {
            return Err(GitError::command(
                "recover branch",
                format!("{reason}. Restored {branch} at {head}."),
            ));
        }
        if matches!(branch_present(main, branch), Ok(true)) {
            return Err(reason);
        }
        return Err(GitError::command(
            "check branch",
            format!(
                "could not restore {branch}. Check the checkout and the reviewed commit {head}."
            ),
        ));
    }
    // A reference-transaction hook can delay the commit acknowledgement
    // even after the ref has gone. The exact ref is authoritative.
    if !branch_present(main, branch)? {
        return Ok(());
    }
    result?;
    Err(GitError::command(
        "delete branch",
        "the branch was recreated. Review its current tip.",
    ))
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

#[test]
fn a_switch_after_prepare_never_leaves_a_checkout_without_its_branch() {
    use crate::modules::git::testutil::{git_command, TestRepo};

    let repo = TestRepo::new();
    repo.git(&["branch", "topic"]);
    let main = super::repository(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let common = super::common_dir(&main).unwrap();
    let head = repo.git(&["rev-parse", "HEAD"]);
    let head = head.trim();
    let mut cmd = git_command(&repo.root, &["update-ref", "--stdin", "--no-deref"]);
    let request = format!("start\ndelete refs/heads/topic {head}\nprepare\n");
    prepared_delete(&mut cmd, &request, || {
        check_unused(&main, &common, "topic")?;
        // Closing the window between the scan and commit requires a second
        // check. Git can switch by updating HEAD while topic.lock exists.
        repo.git(&["-c", "core.packedRefsTimeout=0", "switch", "-q", "topic"]);
        Ok(())
    })
    .unwrap();
    assert!(!branch_present(&main, "topic").unwrap());
    assert!(confirm_delete(&main, &common, "topic", head, Ok(())).is_err());
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), head);
    assert!(repo.git(&["status", "--porcelain"]).is_empty());

    let newer = repo.git(&["commit-tree", "HEAD^{tree}", "-p", head, "-m", "newer"]);
    repo.git(&["update-ref", "refs/heads/topic", newer.trim(), head]);
    assert!(confirm_delete(&main, &common, "topic", head, Ok(())).is_err());
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), newer);
}

#[test]
fn a_missing_commit_reply_is_reconciled_against_the_exact_local_ref() {
    use crate::modules::git::testutil::TestRepo;

    let repo = TestRepo::new();
    let main = super::repository(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let common = super::common_dir(&main).unwrap();
    let head = repo.git(&["rev-parse", "HEAD"]);
    let timeout = || Err(GitError::TimedOut("git update-ref"));
    repo.git(&["branch", "topic"]);
    repo.git(&["tag", "topic"]);
    assert!(legacy_branch_present(&main, "refs/heads/topic").unwrap());
    assert!(confirm_delete(&main, &common, "topic", head.trim(), timeout()).is_err());
    repo.git(&["update-ref", "-d", "refs/heads/topic", head.trim()]);
    confirm_delete(&main, &common, "topic", head.trim(), timeout()).unwrap();
    assert_eq!(repo.git(&["rev-parse", "refs/tags/topic"]), head);
    assert!(!legacy_branch_present(&main, "refs/heads/topic").unwrap());
    fs::write(common.join("refs/heads/topic"), b"broken\n").unwrap();
    assert!(branch_present(&main, "topic").is_err());
    assert!(legacy_branch_present(&main, "refs/heads/topic").is_err());
    assert!(confirm_delete(&main, &common, "topic", head.trim(), timeout()).is_err());
}
