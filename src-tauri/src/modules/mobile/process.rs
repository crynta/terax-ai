//! Finds the terminal pane an agent runs in: MenuTools reports the agent's
//! pid, and its parents lead to the shell of one of Terax's terminals.

/// Agents run a few levels below the shell (wrappers, `npx`, `env`).
pub(super) const MAX_DEPTH: usize = 16;

/// The pane whose shell is `pid` or one of its ancestors. `shells` pairs a
/// shell pid with its pane.
pub fn pane_of(
    pid: u32,
    shells: &[(u32, u32)],
    parent: impl Fn(u32) -> Option<u32>,
) -> Option<u32> {
    let mut current = pid;
    for _ in 0..MAX_DEPTH {
        if let Some((_, pane)) = shells.iter().find(|(shell, _)| *shell == current) {
            return Some(*pane);
        }
        current = parent(current).filter(|next| *next > 1 && *next != current)?;
    }
    None
}

/// Where a process's parents lead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ancestry {
    /// The shell of a Terax pane, with no multiplexer in between.
    Pane(u32),
    /// The chain reaches launchd through an app: launchd's child on it, a
    /// strict ancestor of the process, lives in this bundle.
    App(String),
    /// The chain passes a tmux server; `root` is the process of the tmux pane.
    Tmux { server: u32, root: u32 },
    /// Another multiplexer (whose other clients cannot be listed), a daemon
    /// such as sshd, or a chain that breaks or runs too deep.
    Unknown,
}

/// Where a session is shown, as far as the phone may learn it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Pane(u32),
    App(String),
    /// In a multiplexer no client shows now, last seen only outside private panes.
    Detached,
    Private,
    /// In tmux, and nothing shows that no private pane showed it: dropped
    /// whether or not a private tab is open now.
    Withheld,
    /// Not placed outside a multiplexer: dropped while a private tab is open.
    Unknown,
}

/// Walks `pid`'s parents. A multiplexer server stops the walk before any app
/// above it can name the session: a binary inside some `.app` on the chain says
/// nothing about where the multiplexer is shown. Only a chain that reaches
/// launchd through an app's own process names that app.
pub fn ancestry(
    pid: u32,
    shells: &[(u32, u32)],
    parent: impl Fn(u32) -> Option<u32>,
    path: impl Fn(u32) -> Option<String>,
) -> Ancestry {
    let mut current = pid;
    let mut below = None;
    for _ in 0..MAX_DEPTH {
        if let Some((_, pane)) = shells.iter().find(|(shell, _)| *shell == current) {
            return Ancestry::Pane(*pane);
        }
        let Some(next) = parent(current).filter(|next| *next != 0 && *next != current) else {
            return Ancestry::Unknown;
        };
        let Some(path) = path(current) else {
            return Ancestry::Unknown;
        };
        // The process itself may be a tmux client being placed.
        if let Some(root) = below {
            match multiplexer(&path) {
                Some(Multiplexer::Tmux) if next == 1 => {
                    return Ancestry::Tmux {
                        server: current,
                        root,
                    };
                }
                Some(_) => return Ancestry::Unknown,
                None => {}
            }
        }
        if next == 1 {
            return match (below, bundle_name(&path)) {
                (Some(_), Some(name)) => Ancestry::App(name),
                _ => Ancestry::Unknown,
            };
        }
        below = Some(current);
        current = next;
    }
    Ancestry::Unknown
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Multiplexer {
    Tmux,
    Other,
}

/// GNU screen keeps its server under the first client until that client
/// detaches, so a screen process can sit between an agent and a terminal.
fn multiplexer(path: &str) -> Option<Multiplexer> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let versioned = |base: &str| {
        name == base
            || name
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with('-'))
    };
    if versioned("tmux") {
        Some(Multiplexer::Tmux)
    } else if versioned("screen")
        || name == "SCREEN"
        || ["zellij", "dtach", "abduco"].contains(&name)
    {
        Some(Multiplexer::Other)
    } else {
        None
    }
}

/// The outermost `.app` in a path, so a helper inside an app names the app.
/// This Terax finds its own agents by pane first, so a Terax named here is
/// another copy, such as the installed app beside a development build.
fn bundle_name(path: &str) -> Option<String> {
    let name = path
        .split('/')
        .find_map(|part| part.strip_suffix(".app"))
        .filter(|name| !name.is_empty())?;
    Some(if name.starts_with("Terax") {
        format!("{name} (another copy)")
    } else {
        name.to_string()
    })
}

#[cfg(target_os = "macos")]
pub fn process_path(pid: u32) -> Option<String> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is PROC_PIDPATHINFO_MAXSIZE bytes, the size passed in.
    let written =
        unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    let length = usize::try_from(written).ok().filter(|length| *length > 0)?;
    String::from_utf8(buffer[..length].to_vec()).ok()
}

#[cfg(not(target_os = "macos"))]
pub fn process_path(_pid: u32) -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: proc_bsdinfo is plain data; proc_pidinfo writes at most `size` bytes into it.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (written == size).then_some(info)
}

#[cfg(target_os = "macos")]
pub fn parent_pid(pid: u32) -> Option<u32> {
    bsd_info(pid).map(|info| info.pbi_ppid)
}

/// Start time in microseconds, which tells a process from a later one that
/// reuses its pid.
#[cfg(target_os = "macos")]
pub fn start_time(pid: u32) -> Option<u64> {
    bsd_info(pid).map(|info| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

#[cfg(not(target_os = "macos"))]
pub fn start_time(_pid: u32) -> Option<u64> {
    None
}

/// Only MenuTools reports pids, and it runs on macOS only.
#[cfg(not(target_os = "macos"))]
pub fn parent_pid(_pid: u32) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn tree(pairs: &[(u32, u32)]) -> impl Fn(u32) -> Option<u32> {
        let parents: HashMap<u32, u32> = pairs.iter().copied().collect();
        move |pid| parents.get(&pid).copied()
    }

    #[test]
    fn walks_up_to_the_shell_of_a_pane() {
        let parents = tree(&[(500, 400), (400, 300), (300, 1)]);
        assert_eq!(pane_of(500, &[(300, 7), (900, 8)], &parents), Some(7));
        assert_eq!(pane_of(300, &[(300, 7)], &parents), Some(7));
    }

    #[test]
    fn a_process_outside_terax_has_no_pane() {
        let parents = tree(&[(500, 400), (400, 1)]);
        assert_eq!(pane_of(500, &[(300, 7)], &parents), None);
        assert_eq!(pane_of(42, &[(300, 7)], |_| None), None);
    }

    #[test]
    fn cycles_and_deep_chains_stop() {
        assert_eq!(pane_of(10, &[(1, 7)], tree(&[(10, 11), (11, 10)])), None);
        let deep: Vec<(u32, u32)> = (100..200).map(|pid| (pid, pid + 1)).collect();
        assert_eq!(pane_of(100, &[(199, 7)], tree(&deep)), None);
    }

    fn paths(pairs: &[(u32, &str)]) -> impl Fn(u32) -> Option<String> {
        let paths: HashMap<u32, String> = pairs
            .iter()
            .map(|(pid, path)| (*pid, path.to_string()))
            .collect();
        move |pid| paths.get(&pid).cloned()
    }

    const ITERM: &str = "/Applications/iTerm.app/Contents/MacOS/iTerm2";
    const TMUX: &str = "/opt/homebrew/bin/tmux";
    const CURSOR_AGENT: &str = "/Applications/Cursor.app/Contents/Resources/bin/agent";

    #[test]
    fn names_the_app_an_agent_runs_in() {
        let parents = tree(&[(500, 400), (400, 300), (300, 1)]);
        let path = paths(&[
            (500, "/Users/me/.local/bin/claude"),
            (400, "/bin/zsh"),
            (300, ITERM),
        ]);
        assert_eq!(
            ancestry(500, &[], &parents, &path),
            Ancestry::App("iTerm".into())
        );
        assert_eq!(
            ancestry(500, &[(400, 7)], &parents, &path),
            Ancestry::Pane(7)
        );
        assert_eq!(
            bundle_name("/Applications/Cursor.app/Contents/Frameworks/Cursor Helper.app/x")
                .as_deref(),
            Some("Cursor")
        );
        assert_eq!(bundle_name("/usr/bin/tmux"), None);
        assert_eq!(
            bundle_name("/Applications/Terax.app/Contents/MacOS/terax").as_deref(),
            Some("Terax (another copy)")
        );
        assert_eq!(ancestry(500, &[], &parents, |_| None), Ancestry::Unknown);
        assert_eq!(
            ancestry(300, &[], &parents, &path),
            Ancestry::Unknown,
            "an app's own process is not placed by its bundle"
        );
    }

    #[test]
    fn a_multiplexer_server_hides_any_app_on_the_chain() {
        let parents = tree(&[(500, 400), (400, 300), (300, 1)]);
        let in_tmux = paths(&[(500, CURSOR_AGENT), (400, "/bin/zsh"), (300, TMUX)]);
        assert_eq!(
            ancestry(500, &[], &parents, &in_tmux),
            Ancestry::Tmux {
                server: 300,
                root: 400
            },
            "an agent binary inside an app bundle does not name where tmux is shown"
        );
        for server in [
            "/usr/bin/screen",
            "/opt/homebrew/Cellar/screen/5.0/bin/screen-5.0",
            "/x/zellij",
        ] {
            let path = paths(&[(500, CURSOR_AGENT), (400, "/bin/zsh"), (300, server)]);
            assert_eq!(
                ancestry(500, &[], &parents, &path),
                Ancestry::Unknown,
                "{server}"
            );
        }

        let attached = tree(&[
            (500, 400),
            (400, 300),
            (300, 250),
            (250, 200),
            (200, 100),
            (100, 1),
        ]);
        let screen = paths(&[
            (500, "/bin/claude"),
            (400, "/bin/zsh"),
            (300, "/usr/bin/screen"),
            (250, "/usr/bin/screen"),
            (200, "/bin/zsh"),
            (100, ITERM),
        ]);
        assert_eq!(
            ancestry(500, &[(200, 7)], &attached, &screen),
            Ancestry::Unknown,
            "a screen server under its first client is not placed by that client"
        );
        let nested = tree(&[(500, 400), (400, 300), (300, 200), (200, 1)]);
        let path = paths(&[
            (500, "/bin/claude"),
            (400, "/bin/zsh"),
            (300, TMUX),
            (200, ITERM),
        ]);
        assert_eq!(
            ancestry(500, &[], &nested, &path),
            Ancestry::Unknown,
            "tmux that is not launchd's child is no server"
        );
        assert_eq!(
            multiplexer("/usr/local/bin/tmux-3.4"),
            Some(Multiplexer::Tmux)
        );
        assert_eq!(multiplexer("/usr/bin/tmuxinator"), None);
        assert_eq!(multiplexer("/bin/zsh"), None);
    }

    #[test]
    fn daemons_and_broken_chains_are_unknown() {
        let parents = tree(&[(500, 400), (400, 300), (300, 200), (200, 1)]);
        let ssh = paths(&[
            (500, CURSOR_AGENT),
            (400, "/bin/zsh"),
            (300, "/usr/libexec/sshd-session"),
            (200, "/usr/sbin/sshd"),
        ]);
        assert_eq!(ancestry(500, &[], &parents, &ssh), Ancestry::Unknown);
        let gap = paths(&[(500, "/bin/claude"), (400, "/bin/zsh"), (200, ITERM)]);
        assert_eq!(
            ancestry(500, &[], &parents, &gap),
            Ancestry::Unknown,
            "an unreadable link could be a multiplexer"
        );
        let orphan = tree(&[(500, 400)]);
        assert_eq!(
            ancestry(
                500,
                &[],
                &orphan,
                paths(&[(500, CURSOR_AGENT), (400, "/bin/zsh")])
            ),
            Ancestry::Unknown
        );
        let deep: Vec<(u32, u32)> = (100..200).map(|pid| (pid, pid + 1)).collect();
        assert_eq!(
            ancestry(100, &[], tree(&deep), |_| Some("/bin/sh".into())),
            Ancestry::Unknown
        );
        assert_eq!(
            ancestry(10, &[], tree(&[(10, 11), (11, 10)]), |_| Some(
                "/bin/sh".into()
            )),
            Ancestry::Unknown
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reads_the_real_parent() {
        let me = std::process::id();
        let parent = parent_pid(me).expect("own parent");
        assert_eq!(parent, std::os::unix::process::parent_id());
        assert_eq!(pane_of(me, &[(parent, 3)], parent_pid), Some(3));
        assert!(process_path(me).is_some_and(|path| path.starts_with('/')));
        let started = start_time(me).expect("own start time");
        assert_eq!(start_time(me), Some(started));
        assert!(start_time(parent).is_some_and(|parent| parent <= started));
    }
}
