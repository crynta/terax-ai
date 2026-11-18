//! Finds the terminal pane an agent runs in: MenuTools reports the agent's
//! pid, and its parents lead to the shell of one of Terax's terminals.

/// Agents run a few levels below the shell (wrappers, `npx`, `env`).
const MAX_DEPTH: usize = 16;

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

/// The app an agent outside Terax runs in, named after the nearest `.app`
/// bundle among its parents: "iTerm", "Terminal", "Visual Studio Code".
pub fn app_of(
    pid: u32,
    parent: impl Fn(u32) -> Option<u32>,
    path: impl Fn(u32) -> Option<String>,
) -> Option<String> {
    let mut current = pid;
    for _ in 0..MAX_DEPTH {
        if let Some(name) = path(current).as_deref().and_then(bundle_name) {
            return Some(name);
        }
        current = parent(current).filter(|next| *next > 1 && *next != current)?;
    }
    None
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
pub fn parent_pid(pid: u32) -> Option<u32> {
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
    (written == size).then_some(info.pbi_ppid)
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

    #[test]
    fn names_the_app_an_agent_runs_in() {
        let parents = tree(&[(500, 400), (400, 300), (300, 1)]);
        let paths = |pid: u32| match pid {
            500 => Some("/Users/me/.local/bin/claude".to_string()),
            400 => Some("/bin/zsh".to_string()),
            300 => Some("/Applications/iTerm.app/Contents/MacOS/iTerm2".to_string()),
            _ => None,
        };
        assert_eq!(app_of(500, &parents, paths).as_deref(), Some("iTerm"));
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
        assert_eq!(app_of(500, &parents, |_| None), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reads_the_real_parent() {
        let me = std::process::id();
        let parent = parent_pid(me).expect("own parent");
        assert_eq!(parent, std::os::unix::process::parent_id());
        assert_eq!(pane_of(me, &[(parent, 3)], parent_pid), Some(3));
        assert!(process_path(me).is_some_and(|path| path.starts_with('/')));
    }
}
