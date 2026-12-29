//! The agent that ran in a pane when Terax closed. Only that exact session is
//! looked up, so this works with other sessions hidden.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ReturnedState {
    /// It ended and can go on.
    Ended,
    /// It runs without a terminal and can be shown here.
    Running,
    /// Another terminal, window or service has it.
    Elsewhere,
    FolderGone,
    Missing,
    NotVerified,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Returned {
    provider: String,
    name: Option<String>,
    state: ReturnedState,
    /// Empty when it cannot open now.
    argv: Vec<String>,
    cwd: String,
}

/// None when there is nothing to offer: a worker belongs to its lead, and in
/// an unanswered session nothing was said.
fn describe(
    key: &str,
    row: Option<FoundSession>,
    worker: Option<bool>,
    folder: Option<String>,
) -> Option<Returned> {
    if worker == Some(true) {
        return None;
    }
    let provider = key.split_once(':')?.0.to_owned();
    let Some(row) = row else {
        let gone = folder.as_ref().is_some_and(|f| !Path::new(f).is_dir());
        return Some(Returned {
            provider,
            name: None,
            state: if gone {
                ReturnedState::FolderGone
            } else {
                ReturnedState::Missing
            },
            argv: vec![],
            cwd: folder.unwrap_or_default(),
        });
    };
    if !row.eligible() {
        return None;
    }
    let (name, cwd) = (row.name.clone(), row.cwd.clone());
    let closed = match row.unavailable {
        Some(FoundUnavailable::FolderGone) => ReturnedState::FolderGone,
        Some(FoundUnavailable::NotVerified) => ReturnedState::NotVerified,
        _ => ReturnedState::Elsewhere,
    };
    let running = row.action == FoundAction::Attach;
    let (state, argv) = match command(row) {
        _ if worker.is_none() => (ReturnedState::NotVerified, vec![]),
        Ok((argv, _)) if running => (ReturnedState::Running, argv),
        Ok((argv, _)) => (ReturnedState::Ended, argv),
        Err(_) => (closed, vec![]),
    };
    Some(Returned {
        provider,
        name,
        state,
        argv,
        cwd,
    })
}

enum Look {
    Offer(Returned),
    Nothing,
    /// It already runs in this pane and has not reported yet.
    Here,
}

fn look(
    app: &AppHandle,
    key: &str,
    folder: Option<String>,
    leaf: Option<u32>,
) -> Result<Look, String> {
    let worker = orchestration::is_worker(app, key);
    if worker == Some(true) {
        return Ok(Look::Nothing);
    }
    let root = folder
        .as_ref()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(dirs::home_dir)
        .ok_or(UNAVAILABLE)?;
    let mut project = Project::new(&root).ok_or(UNAVAILABLE)?;
    let mut scan = runtime()?.block_on(Sources::default().scan(&mut project, true));
    scan.match_panes(app);
    scan.link(app, Some(&project));
    let row = scan.rows.remove(key).or_else(|| scan.behind.remove(key));
    let open = row
        .as_ref()
        .is_some_and(|r| r.presence != FoundPresence::Saved);
    if open && leaf.is_some() && scan.panes.iter().any(|p| p.leaf_id == leaf) {
        return Ok(Look::Here);
    }
    Ok(describe(key, row, worker, folder).map_or(Look::Nothing, Look::Offer))
}

pub(crate) fn launch(app: &AppHandle, key: &str) -> Result<(Vec<String>, String), String> {
    match look(app, key, None, None)? {
        Look::Offer(r) if !r.argv.is_empty() => Ok((r.argv, r.cwd)),
        _ => Err(UNAVAILABLE.into()),
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn agent_returned(
    webview: Webview,
    leaf: u32,
) -> Result<Option<Returned>, String> {
    let app = main_window(&webview)?.clone();
    super::super::fs::blocking(move || {
        let Some((key, folder)) = workspace_state::ended_pane(&app, leaf) else {
            return Ok(None);
        };
        workspace_state::take_wanted(&app, leaf);
        match look(&app, &key, folder, Some(leaf))? {
            Look::Offer(found) => return Ok(Some(found)),
            Look::Nothing => workspace_state::forget_ended(&app, leaf),
            Look::Here => {}
        }
        Ok(None)
    })
    .await
}

/// For a terminal that is busy with something else. The new tab checks again
/// before it starts anything.
#[tauri::command]
#[specta::specta]
pub(crate) async fn agent_returned_open(webview: Webview, leaf: u32) -> Result<u32, String> {
    let app = main_window(&webview)?.clone();
    super::super::fs::blocking(move || {
        let (key, _) = workspace_state::ended_pane(&app, leaf).ok_or(UNAVAILABLE)?;
        let (_, cwd) = launch(&app, &key)?;
        workspace_state::open_agent_tab(&app, format!("found:own:{key}"), cwd)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn agent_returned_forget(webview: Webview, leaf: u32) -> Result<(), String> {
    workspace_state::forget_ended(main_window(&webview)?, leaf);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "01a282fb-034e-7d33-a2e1-2f67e48f5bea";

    fn row(provider: &str) -> (String, FoundSession) {
        let cwd = std::env::temp_dir();
        let project = Project::new(&cwd).unwrap();
        let mut row = project
            .candidate(provider, ID, cwd.to_str().unwrap())
            .unwrap();
        row.name = Some("Fix the login".into());
        (row.key.clone(), row)
    }

    #[test]
    fn an_ended_session_continues_as_exactly_itself() {
        for (provider, argv) in [
            ("claude", ["claude", "--resume", ID]),
            ("codex", ["codex", "resume", ID]),
        ] {
            let (key, row) = row(provider);
            let r = describe(&key, Some(row), Some(false), None).unwrap();
            assert_eq!(r.state, ReturnedState::Ended);
            assert_eq!(r.argv, argv);
            assert_eq!(r.name.as_deref(), Some("Fix the login"));
        }
    }

    #[test]
    fn a_background_session_is_shown_and_never_started_twice() {
        let (key, mut row) = row("claude");
        row.presence = FoundPresence::Working;
        row.place = FoundPlace::Background;
        row.action = FoundAction::Attach;
        let r = describe(&key, Some(row.clone()), Some(false), None).unwrap();
        assert_eq!(r.state, ReturnedState::Running);
        assert_eq!(r.argv, ["claude", "attach", &ID[..8]]);
        row.place = FoundPlace::Terminal;
        row.block(FoundUnavailable::InUseElsewhere);
        let r = describe(&key, Some(row), Some(false), None).unwrap();
        assert_eq!((r.state, r.argv.len()), (ReturnedState::Elsewhere, 0));
    }

    #[test]
    fn a_worker_is_never_offered_without_its_limits() {
        let (key, row) = row("claude");
        assert!(describe(&key, Some(row.clone()), Some(true), None).is_none());
        let unknown = describe(&key, Some(row), None, None).unwrap();
        assert_eq!(unknown.state, ReturnedState::NotVerified);
        assert!(unknown.argv.is_empty());
    }

    #[test]
    fn what_cannot_continue_says_why() {
        let (key, mut row) = row("claude");
        let gone = Some("/no/such/folder".to_owned());
        let state = |row, folder| describe(&key, row, Some(false), folder).unwrap().state;
        assert_eq!(state(None, gone), ReturnedState::FolderGone);
        assert_eq!(state(None, None), ReturnedState::Missing);
        row.block(FoundUnavailable::FolderGone);
        assert_eq!(state(Some(row.clone()), None), ReturnedState::FolderGone);
        // Nothing was said in it, so nothing is offered.
        row.unanswered = true;
        assert!(describe(&key, Some(row), Some(false), None).is_none());
    }
}
