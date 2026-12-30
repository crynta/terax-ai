//! "Does the shell have child processes?" without forking `pgrep`.
//!
//! The close-tab guard asks this on the main thread, so it must be a cheap
//! kernel query: `proc_listchildpids` on macOS, `/proc/<pid>/task/*/children`
//! on Linux (with a `/proc/*/stat` parent scan for kernels built without
//! `CONFIG_PROC_CHILDREN`), and the existing ToolHelp snapshot on Windows.

use crate::modules::workspace_state::losses::Shell;

/// `front` leads the foreground group of the terminal, when that is known.
#[cfg(not(windows))]
pub(super) fn describe(shell: u32, front: Option<u32>) -> Shell {
    let children = if shell == 0 {
        None
    } else if cfg!(target_os = "linux") {
        // Without task children files this needs a full parent scan. Use
        // one snapshot for the busy flag and the names of the children.
        let pids = children(shell);
        (!pids.is_empty()).then_some(pids)
    } else {
        shell_has_children(shell).then(|| children(shell))
    };
    let Some(children) = children else {
        return Shell {
            busy: false,
            others: false,
            program: None,
        };
    };
    // A pane can run an agent without a shell. Then its children are its own.
    let direct = front == Some(shell);
    let others = match front {
        Some(front) if !direct => children.iter().any(|pid| group(*pid) != Some(front)),
        Some(_) => false,
        None => children.len() > 1,
    };
    let named = front.filter(|_| !direct).or(children.first().copied());
    Shell {
        busy: true,
        others,
        program: named.and_then(program),
    }
}

#[cfg(unix)]
fn group(pid: u32) -> Option<u32> {
    // SAFETY: getpgid only reads kernel process metadata.
    let group = unsafe { libc::getpgid(pid as i32) };
    group.try_into().ok().filter(|group| *group > 0)
}

#[cfg(target_os = "macos")]
fn children(shell: u32) -> Vec<u32> {
    let mut pids = [0 as libc::pid_t; 64];
    // SAFETY: the kernel writes at most the given number of bytes.
    let count = unsafe {
        libc::proc_listchildpids(
            shell as libc::pid_t,
            pids.as_mut_ptr().cast(),
            std::mem::size_of_val(&pids) as libc::c_int,
        )
    };
    let count = usize::try_from(count).unwrap_or(0).min(pids.len());
    pids[..count]
        .iter()
        .filter_map(|pid| u32::try_from(*pid).ok().filter(|pid| *pid > 0))
        .collect()
}

#[cfg(target_os = "linux")]
fn children(shell: u32) -> Vec<u32> {
    children_in(std::path::Path::new("/proc"), shell)
}

#[cfg(target_os = "linux")]
fn children_in(root: &std::path::Path, shell: u32) -> Vec<u32> {
    let mut lists = child_lists(root, shell).peekable();
    if lists.peek().is_none() {
        return children_by_parent(root, shell).collect();
    }
    let mut pids = Vec::new();
    for list in lists {
        pids.extend(
            list.split_whitespace()
                .filter_map(|pid| pid.parse::<u32>().ok()),
        );
    }
    pids
}

#[cfg(target_os = "linux")]
fn child_lists(root: &std::path::Path, shell: u32) -> impl Iterator<Item = String> {
    std::fs::read_dir(root.join(format!("{shell}/task")))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|task| std::fs::read_to_string(task.path().join("children")).ok())
}

/// No readable task lists (CONFIG_PROC_CHILDREN off). Keep the scan lazy
/// so the close-tab guard can stop after the first matching process.
#[cfg(target_os = "linux")]
fn children_by_parent(root: &std::path::Path, shell: u32) -> impl Iterator<Item = u32> {
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(move |entry| {
            let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
            (stat_parent(&stat)? == shell).then_some(pid)
        })
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn children(_: u32) -> Vec<u32> {
    vec![]
}

#[cfg(target_os = "macos")]
pub(super) fn program(pid: u32) -> Option<String> {
    let mut name = [0u8; 64];
    // SAFETY: libproc writes at most the given number of bytes.
    let len = unsafe {
        libc::proc_name(
            pid as libc::c_int,
            name.as_mut_ptr().cast(),
            name.len() as u32,
        )
    };
    let len = usize::try_from(len).ok()?.min(name.len());
    String::from_utf8(name[..len].to_vec())
        .ok()
        .filter(|name| !name.is_empty())
}

#[cfg(target_os = "linux")]
pub(super) fn program(pid: u32) -> Option<String> {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    Some(name.trim_end().to_owned()).filter(|name| !name.is_empty())
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
pub(super) fn program(_: u32) -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
pub(super) fn shell_has_children(shell_pid: u32) -> bool {
    // One slot is enough: only existence matters, and the kernel fills what
    // fits and reports the count it wrote.
    let mut child: libc::pid_t = 0;
    let listed = unsafe {
        libc::proc_listchildpids(
            shell_pid as libc::pid_t,
            (&mut child as *mut libc::pid_t).cast(),
            std::mem::size_of::<libc::pid_t>() as libc::c_int,
        )
    };
    listed > 0
}

#[cfg(target_os = "linux")]
pub(super) fn shell_has_children(shell_pid: u32) -> bool {
    let root = std::path::Path::new("/proc");
    let mut lists = child_lists(root, shell_pid).peekable();
    if lists.peek().is_none() {
        return children_by_parent(root, shell_pid).next().is_some();
    }
    lists.any(|list| children_listed(&list))
}

/// A `children` file lists space-separated pids; empty means none.
#[cfg(any(target_os = "linux", test))]
fn children_listed(contents: &str) -> bool {
    contents.split_whitespace().next().is_some()
}

/// Parent pid from `/proc/<pid>/stat`: `pid (comm) state ppid ...` where
/// `comm` may itself contain spaces and parentheses, so anchor on the last `)`.
#[cfg(any(target_os = "linux", test))]
fn stat_parent(stat: &str) -> Option<u32> {
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
pub(super) fn shell_has_children(shell_pid: u32) -> bool {
    // pgrep -P exits 0 when shell_pid has at least one child, 1 when none.
    std::process::Command::new("pgrep")
        .args(["-P", &shell_pid.to_string()])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(any(windows, test))]
struct Process {
    pid: u32,
    parent: u32,
    file: String,
}

/// Windows has no foreground group, so everything the shell started counts,
/// except the console host that Windows may put beside it.
#[cfg(any(windows, test))]
fn beside(all: &[Process], shell: u32) -> Shell {
    let mut children = all.iter().filter(|p| {
        p.parent == shell && p.pid != shell && !p.file.eq_ignore_ascii_case("conhost.exe")
    });
    let first = children.next();
    Shell {
        busy: first.is_some(),
        others: children.next().is_some(),
        program: first.map(|p| {
            let end = p.file.len().saturating_sub(4);
            match p.file.get(end..) {
                Some(ext) if ext.eq_ignore_ascii_case(".exe") => p.file[..end].to_owned(),
                _ => p.file.clone(),
            }
        }),
    }
}

#[cfg(windows)]
pub(super) fn describe(shell: u32, _: Option<u32>) -> Shell {
    let all = if shell == 0 { vec![] } else { processes() };
    beside(&all, shell)
}

#[cfg(windows)]
pub(super) fn shell_has_children(shell_pid: u32) -> bool {
    describe(shell_pid, None).busy
}

#[cfg(windows)]
fn processes() -> Vec<Process> {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut all = vec![];
    // SAFETY: the entry carries its size, and the snapshot is closed once.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return all;
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let name = &entry.szExeFile;
            let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            all.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                file: String::from_utf16_lossy(&name[..end]),
            });
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_windows_a_server_beside_the_agent_is_seen_and_named() {
        let process = |pid, parent, file: &str| Process {
            pid,
            parent,
            file: file.into(),
        };
        let mut all = vec![
            process(10, 1, "pwsh.exe"),
            process(11, 10, "conhost.exe"),
            process(20, 1, "Node.EXE"),
        ];
        let idle = beside(&all, 10);
        assert!(!idle.busy && !idle.others && idle.program.is_none());
        all.push(process(12, 10, "Claude.EXE"));
        let agent = beside(&all, 10);
        assert!(agent.busy && !agent.others);
        assert_eq!(agent.program.as_deref(), Some("Claude"));
        all.push(process(13, 10, "node.exe"));
        assert!(beside(&all, 10).others);
    }

    #[test]
    fn children_files_list_pids_or_nothing() {
        assert!(!children_listed(""));
        assert!(!children_listed("  \n"));
        assert!(children_listed("1234 "));
        assert!(children_listed("1 2 3\n"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_missing_task_lists_fall_back_to_direct_children_by_parent() {
        use std::fs;
        let proc = tempfile::tempdir().unwrap();
        let root = proc.path();
        for (pid, stat) in [
            (10, "10 (sh) S 1"),
            (11, "11 (a b) c) S 10"),
            (12, "12 (sleep) S 10"),
            (13, "13 (grandchild) S 11"),
            (14, "14 (exiting)"),
        ] {
            let dir = root.join(pid.to_string());
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("stat"), stat).unwrap();
        }
        let task = root.join("10/task/10");
        fs::create_dir_all(&task).unwrap();
        let mut pids = children_in(root, 10);
        pids.sort_unstable();
        assert_eq!(pids, [11, 12]);

        // A readable but empty list is authoritative, even if a stat
        // sampled at another instant would still show a child.
        fs::write(task.join("children"), "").unwrap();
        assert!(children_in(root, 10).is_empty());
        fs::create_dir(root.join("10/task/15")).unwrap();
        fs::write(root.join("10/task/15/children"), "16 17 ").unwrap();
        assert_eq!(children_in(root, 10), [16, 17]);
    }

    #[test]
    fn stat_parent_survives_awkward_command_names() {
        assert_eq!(stat_parent("42 (zsh) S 7 42 42 0 -1"), Some(7));
        assert_eq!(stat_parent("42 (a b) c) S 9 42"), Some(9));
        assert_eq!(stat_parent("42 (x) S"), None);
        assert_eq!(stat_parent("garbage"), None);
    }

    #[cfg(unix)]
    #[test]
    fn detects_real_children_without_forking_a_helper() {
        let me = std::process::id();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        assert!(shell_has_children(me), "the sleeping child is visible");
        let _ = child.kill();
        let _ = child.wait();
        // A leaf process (the child itself) has none.
        let leaf = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn leaf");
        assert!(!shell_has_children(leaf.id()));
        let mut leaf = leaf;
        let _ = leaf.kill();
        let _ = leaf.wait();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn names_the_program_in_front_and_sees_what_runs_behind_it() {
        use std::os::unix::process::CommandExt;
        let start = |command: &str| {
            std::process::Command::new("sh")
                .args(["-c", command])
                .process_group(0)
                .spawn()
                .unwrap()
        };
        // Wait until both the shell and its children are there. A child is
        // still called like the shell until it has become its own program.
        let look = |shell: u32, front, others| {
            for _ in 0..100 {
                let seen = describe(shell, front);
                if seen.busy && seen.others == others && seen.program.as_deref() == Some("sleep") {
                    return seen;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            panic!("the children never appeared")
        };
        let mut shell = start("sleep 30 & sleep 30; true");
        let id = shell.id();
        let seen = look(id, None, true);
        assert_eq!(seen.program.as_deref(), Some("sleep"));
        // In one group with the program in front, so nothing else is behind it.
        assert!(!describe(id, Some(id)).others);
        let child = children(id)[0];
        assert!(describe(id, Some(child)).others);
        assert!(!describe(child, None).busy);
        // SAFETY: the group belongs to the shell this test started.
        unsafe { libc::killpg(id as i32, libc::SIGKILL) };
        let _ = shell.wait();
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_process_has_no_children() {
        // PID 0x7fff_fff0 is far above any real pid on supported systems.
        assert!(!shell_has_children(0x7fff_fff0));
    }
}
