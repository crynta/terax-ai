use super::super::pty::{agent_detect::DisplayHints, PtyState};
use super::*;
use terax_orchestrator::Surface;
use terax_state::agents::WindowAgents;

struct Pane {
    view: FoundPane,
    provider: String,
    title: Option<String>,
    exact_codex: bool,
    cwd: Option<String>,
    at: i64,
    live: Option<(u32, FoundPresence, i64)>,
}

impl Scan {
    pub(super) fn match_panes(&mut self, app: &AppHandle) {
        self.foreground = app.state::<PtyState>().foreground_pids();
        #[cfg(target_os = "macos")]
        {
            self.owners
                .retain(|_, key| !key.is_empty() && !key.starts_with("codex:"));
            for row in self.rows.values() {
                let Some(pid) = row.writer_pid else { continue };
                // SAFETY: getpgid only reads kernel process metadata.
                let group = unsafe { libc::getpgid(pid as i32) };
                if group > 1 {
                    self.owners
                        .entry(group as u32)
                        .and_modify(|key| key.clear())
                        .or_insert_with(|| row.key.clone());
                }
            }
        }
    }

    fn panes(
        &self,
        model: &WindowAgents,
        hints: &std::collections::HashMap<u32, DisplayHints>,
    ) -> Vec<Pane> {
        model
            .session_panes()
            .map(|(agent, tab_id, title)| {
                let provider = agent.agent.to_ascii_lowercase();
                let hint = hints.get(&agent.pty_id);
                let owner = self
                    .foreground
                    .get(&agent.pty_id)
                    .and_then(|pid| self.owners.get(pid).or_else(|| self.parents.get(pid)))
                    .filter(|key| key.split_once(':').is_some_and(|(p, _)| p == provider));
                let key = agent
                    .session_id
                    .as_ref()
                    .map(|id| format!("{provider}:{id}"))
                    .or_else(|| owner.cloned())
                    .or_else(|| {
                        let key = hint?.key.as_ref()?;
                        let (p, _) = key.split_once(':')?;
                        if provider != p {
                            return None;
                        }
                        // A shared client can switch threads without a new
                        // preexec. A conflicting title can veto the old
                        // launch hint, never identify its replacement.
                        if p == "codex"
                            && title
                                .zip(self.rows.get(key).and_then(|r| r.name.as_deref()))
                                .is_some_and(|(shown, name)| {
                                    !shown.chars().eq(name.chars().take(120))
                                })
                        {
                            return None;
                        }
                        Some(key.clone())
                    });
                let row = key.as_ref().and_then(|k| self.rows.get(k));
                let live = key.as_ref().and_then(|_| {
                    use terax_state::agents::reducer::{AgentState, WaitingReason};
                    let pid = *self.foreground.get(&agent.pty_id)?;
                    // A registry child's parent can identify its pane, but is
                    // not another session process.
                    if self.parents.get(&pid) == key.as_ref()
                        && self.owners.get(&pid) != key.as_ref()
                    {
                        return None;
                    }
                    #[cfg(target_os = "macos")]
                    let pid = if self.owners.get(&pid) == key.as_ref() {
                        row.and_then(|r| r.writer_pid).unwrap_or(pid)
                    } else {
                        pid
                    };
                    let presence = match agent.state {
                        AgentState::NeedsApproval => FoundPresence::Waiting,
                        AgentState::NeedsInput
                            if agent.waiting_reason != Some(WaitingReason::Idle) =>
                        {
                            FoundPresence::Waiting
                        }
                        AgentState::Working => FoundPresence::Working,
                        AgentState::Exited => return None,
                        _ => FoundPresence::Idle,
                    };
                    Some((pid, presence, agent.state_since as i64))
                });
                Pane {
                    live,
                    view: FoundPane {
                        title_match: None,
                        model: None,
                        effort: None,
                        context: None,
                        active_at: 0,
                        rollout: None,
                        key,
                        pty_id: agent.pty_id,
                        tab_id,
                        leaf_id: agent.pane_id,
                        project_root: row.and_then(|r| r.project_root.clone()),
                        worktree: row.and_then(|r| r.worktree.clone()),
                        branch: row.and_then(|r| r.checkout_branch.clone()),
                    },
                    exact_codex: provider == "codex"
                        && hint.is_some_and(|h| {
                            h.key.is_none()
                                && h.codex_title
                                    .as_ref()
                                    .is_some_and(|(_, name)| Some(name.as_str()) == title)
                        }),
                    title: title.map(str::to_owned),
                    cwd: agent.cwd.clone(),
                    provider,
                    at: row
                        .map_or(0, |r| r.last_active_at)
                        .max(agent.updated_at as i64),
                }
            })
            .collect()
    }

    fn link_panes(
        &self,
        model: &mut WindowAgents,
        hints: &std::collections::HashMap<u32, DisplayHints>,
        known: &mut BTreeSet<String>,
    ) -> (terax_state::agents::Update, Vec<Pane>) {
        let panes = self.panes(model, hints);
        let keys: BTreeMap<_, _> = panes
            .iter()
            .filter_map(|p| Some((p.view.pty_id, p.view.key.as_ref()?)))
            .collect();
        let changes = model.session_titles(|agent| {
            let key = *keys.get(&agent.pty_id)?;
            known.insert(key.clone());
            Some((key.clone(), self.rows.get(key)?.name.clone()?))
        });
        (changes, panes)
    }

    fn add_panes(&mut self, panes: Vec<Pane>, project: &Project) {
        for mut pane in panes {
            let view = &mut pane.view;
            if let Some((pid, presence, since)) = pane.live {
                if let Some(mut row) = view
                    .key
                    .as_ref()
                    .and_then(|key| self.rows.get(key))
                    .cloned()
                {
                    // Registry evidence for this exact process has precedence.
                    if !self
                        .live
                        .get(&row.key)
                        .is_some_and(|p| p.contains_key(&pid))
                    {
                        row.presence = presence;
                        row.since = Some(since);
                        row.place = FoundPlace::Terminal;
                        row.action = FoundAction::None;
                        row.unavailable = Some(FoundUnavailable::InUseElsewhere);
                        self.live_row(pid, row);
                    }
                }
            }
            if view.project_root.is_none() {
                if let Some(place) = pane.cwd.as_deref().and_then(|cwd| project.location(cwd)) {
                    view.project_root = Some(place.root);
                    view.worktree = place.worktree;
                    view.branch = place.branch;
                }
            }
            if let Some(root) = &view.project_root {
                FoundProject::touch(&mut self.projects, root, pane.at, view.tab_id.is_some());
            }
            if view.key.is_none() {
                if pane.exact_codex && view.tab_id.is_some() && view.project_root.is_some() {
                    if let Some(name) = &pane.title {
                        self.pane_titles.insert(view.pty_id, name.clone());
                    }
                }
                for row in self
                    .rows
                    .values_mut()
                    .filter(|r| r.provider == pane.provider)
                {
                    let same_title = pane.title.is_some() && pane.title == row.name;
                    let nearby = view
                        .project_root
                        .as_ref()
                        .is_none_or(|root| Some(root) == row.project_root.as_ref());
                    if pane.provider == "codex" {
                        // An untitled pane is not evidence against every idle thread.
                        let shortened = pane
                            .title
                            .as_deref()
                            .and_then(|s| s.strip_suffix("...").or_else(|| s.strip_suffix('…')))
                            .filter(|s| !s.is_empty())
                            .is_some_and(|s| row.name.as_deref().is_some_and(|n| n.starts_with(s)));
                        row.possible_duplicate |= nearby && (same_title || shortened);
                    } else if same_title || nearby && row.presence != FoundPresence::Saved {
                        row.possible_duplicate = true;
                    }
                }
            }
            self.panes.push(pane.view);
        }
    }

    pub(super) fn reconcile(&mut self, app: &AppHandle, project: Option<&Project>) {
        let (known, workers) = self.link(app, project);
        self.exclude_managed(&known, workers.as_ref(), millis(SystemTime::now()) as u64);
    }

    /// Join rows with what Terax itself runs, without hiding any.
    pub(super) fn link(
        &mut self,
        app: &AppHandle,
        project: Option<&Project>,
    ) -> (BTreeSet<String>, Option<terax_orchestrator::WorkerSessions>) {
        // Snapshot PTYs before the registry. Never do filesystem work under
        // either the registry or the engine lock.
        let hints = app.state::<PtyState>().display_hints();
        let mut known = BTreeSet::new();
        let mut panes = agent_state::update_window(app, "main", |model| {
            self.link_panes(model, &hints, &mut known)
        });
        let mut agents = vec![];
        let workers = orchestration::session_titles(app, |agent, key| {
            agents.push((
                agent.id.clone(),
                agent.cwd.clone(),
                agent.phase_since as i64,
                agent.surface.clone(),
                key.clone(),
            ));
            let key = key?;
            // An ended lead does not speak for its session, which may go on
            // somewhere else. Workers are left out by their own list.
            if agent.parent.is_some() || !orchestration::ended(agent.phase) {
                known.insert(key.clone());
            }
            self.rows.get(&key)?.name.clone()
        });
        for view in panes.iter().map(|p| &p.view) {
            let now = millis(SystemTime::now()) as u64;
            let own = |key: &&String| workers.as_ref().is_some_and(|w| !w.contains(key, now));
            if let Some((leaf, key)) = view.leaf_id.zip(view.key.as_ref().filter(own)) {
                let running = workspace_state::PaneSession::Running(key.clone());
                workspace_state::pane_session(app, leaf, running);
            }
        }
        if let Some(project) = project {
            for pane in &mut panes {
                if pane.cwd.is_none() && pane.view.project_root.is_none() {
                    let view = &pane.view;
                    pane.cwd = view
                        .tab_id
                        .zip(view.leaf_id)
                        .and_then(|(tab, leaf)| workspace_state::local_leaf_cwd(app, tab, leaf))
                        .or_else(|| hints.get(&view.pty_id)?.cwd.clone());
                }
            }
            self.add_panes(panes, project);
            for (id, cwd, at, surface, key) in agents {
                let Some(place) = project.location(&cwd) else {
                    continue;
                };
                let open = matches!(surface, Surface::Pane { .. });
                FoundProject::touch(&mut self.projects, &place.root, at, open);
                if let Surface::Pane {
                    pty_id,
                    tab_id,
                    leaf_id,
                    ..
                } = surface
                {
                    self.pane_titles.remove(&pty_id);
                    self.panes.retain(|p| p.pty_id != pty_id);
                    self.panes.push(FoundPane {
                        title_match: None,
                        model: None,
                        effort: None,
                        context: None,
                        active_at: 0,
                        rollout: None,
                        pty_id,
                        tab_id: Some(tab_id),
                        leaf_id: Some(leaf_id),
                        key,
                        project_root: Some(place.root.clone()),
                        worktree: place.worktree,
                        branch: place.branch,
                    });
                }
                self.agent_projects.insert(id, place.root);
            }
        }
        if let Some(project) = project {
            project.classify(self);
        }
        (known, workers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use terax_state::agents::reducer::{ModelEvent, SignalKind};

    #[test]
    fn picker_match_is_disposable_and_the_unnamed_pane_does_not_flag_idle_neighbors() {
        let home = tempfile::tempdir().unwrap();
        let base = home.path().canonicalize().unwrap();
        let base = crate::modules::git::utils::plain_path(&base);
        let repo = base.join("Dev/repo");
        let other = base.join("Dev/other");
        for root in [&repo, &other] {
            fs::create_dir_all(root.join(".git")).unwrap();
        }
        let project = Project::new(&base).unwrap();
        let db = rusqlite::Connection::open(base.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT, cwd TEXT, name TEXT, archived INTEGER)")
            .unwrap();
        let mut scan = Scan::default();
        let name = "Read Terax project guidance";
        let mut picked = String::new();
        for n in 0..13 {
            let cwd = if n < 7 { &repo } else { &other }.to_str().unwrap();
            let id = format!("{n:08x}-2222-4333-a444-555555555555");
            let mut row = project.row("codex", &id, cwd).unwrap();
            row.name = Some(if n == 0 {
                name.into()
            } else {
                format!("Test {n}")
            });
            row.started_at = 10;
            row.last_active_at = 30;
            if n < 4 {
                row.presence = FoundPresence::Idle;
                row.server_loaded = true;
            }
            if n == 0 {
                picked = row.key.clone();
                row.model = Some("fixture-model".into());
            }
            db.execute(
                "INSERT INTO threads VALUES(?1,?2,?3,0)",
                rusqlite::params![id, cwd, row.name],
            )
            .unwrap();
            scan.rows.insert(row.key.clone(), row);
        }
        let mut model = WindowAgents::default();
        let mut hints = std::collections::HashMap::new();
        for n in 1..=4 {
            model.open(n, Some(n + 10), Some(n + 20));
            if n > 2 {
                continue;
            }
            model.apply(
                n,
                ModelEvent::Signal {
                    id: n,
                    kind: SignalKind::Started,
                    agent: Some("codex"),
                    at: 2,
                },
                2,
            );
            hints.insert(
                n,
                DisplayHints {
                    cwd: Some(repo.to_str().unwrap().into()),
                    key: None,
                    codex_title: (n == 1).then(|| (101, name.to_owned())),
                },
            );
        }
        model.set_title(1, name.into());
        let project_list =
            |scan: &Scan,
             model: &mut WindowAgents,
             hints: &std::collections::HashMap<u32, DisplayHints>| {
                let mut projection = scan.clone();
                let mut known = BTreeSet::new();
                let (_, mut panes) = projection.link_panes(model, hints, &mut known);
                for p in &mut panes {
                    p.cwd = hints[&p.view.pty_id].cwd.clone();
                }
                projection.add_panes(panes, &project);
                projection.exclude_managed(&known, Some(&Default::default()), 40);
                projection.display_titles(&base).unwrap();
                projection.snapshot(String::new(), PAGE, 40)
            };
        let matched = project_list(&scan, &mut model, &hints);
        assert_eq!(matched.sessions.len(), 12);
        assert_eq!(matched.panes.len(), 2);
        assert_eq!(
            matched
                .sessions
                .iter()
                .filter(|s| s.presence == FoundPresence::Idle)
                .count(),
            3
        );
        assert!(!matched.sessions.iter().any(|s| s.possible_duplicate));
        let pane = matched.panes.iter().find(|p| p.pty_id == 1).unwrap();
        assert_eq!(pane.model.as_deref(), Some("fixture-model"));
        assert_eq!(pane.key, None);
        assert_eq!(pane.tab_id, Some(21));
        assert_eq!(
            pane.project_root.as_ref(),
            scan.rows[&picked].project_root.as_ref()
        );
        let title = serde_json::to_value(pane.title_match.as_ref().unwrap()).unwrap();
        assert_eq!(
            title,
            serde_json::json!({"alsoIn":null,"key":picked,"name":name,"startedAt":10,"lastActiveAt":30})
        );
        assert_eq!(
            model
                .session_panes()
                .filter(|(a, _, _)| a.session_id.is_some())
                .count(),
            0
        );
        assert_eq!(scan.rows.len(), 13);
        assert_eq!(scan.rows[&picked].action, FoundAction::Resume);
        assert!(matched
            .panes
            .iter()
            .find(|p| p.pty_id == 2)
            .unwrap()
            .title_match
            .is_none());

        // Invisible, even to the provider list, and in another project.
        db.execute(
            "INSERT INTO threads VALUES('hidden',?1,?2,0)",
            rusqlite::params![other.to_str(), name],
        )
        .unwrap();
        let duplicate = project_list(&scan, &mut model, &hints);
        assert!(duplicate.panes.iter().all(|p| p.title_match.is_none()));
        assert_eq!(
            duplicate
                .sessions
                .iter()
                .filter(|s| s.possible_duplicate)
                .count(),
            1
        );
        db.execute("UPDATE threads SET archived=1 WHERE id='hidden'", [])
            .unwrap();
        assert_eq!(project_list(&scan, &mut model, &hints).sessions.len(), 12);

        scan.rows.get_mut(&picked).unwrap().server_loaded = false;
        assert_eq!(project_list(&scan, &mut model, &hints).sessions.len(), 13);
        scan.rows.get_mut(&picked).unwrap().server_loaded = true;
        hints.get_mut(&1).unwrap().cwd = Some(other.to_str().unwrap().into());
        assert_eq!(project_list(&scan, &mut model, &hints).sessions.len(), 13);
        hints.get_mut(&1).unwrap().cwd = Some(repo.to_str().unwrap().into());
        model.set_title(1, "Changed".into());
        assert_eq!(project_list(&scan, &mut model, &hints).sessions.len(), 13);
        model.set_title(1, String::new());
        assert_eq!(project_list(&scan, &mut model, &hints).sessions.len(), 13);
        model.set_title(1, name.into());
        model.set_title(2, name.into());
        hints.get_mut(&2).unwrap().codex_title = Some((102, name.to_owned()));
        let shared = project_list(&scan, &mut model, &hints);
        assert_eq!(shared.sessions.len(), 12);
        assert_eq!(
            shared
                .panes
                .iter()
                .filter(|p| p.title_match.is_some() && p.key.is_none())
                .count(),
            2
        );
        scan.foreground.insert(1, 101);
        scan.owners.insert(101, picked.clone());
        let mixed = project_list(&scan, &mut model, &hints);
        assert_eq!(mixed.sessions.len(), 12);
        let proved = mixed.panes.iter().find(|p| p.pty_id == 1).unwrap();
        assert_eq!(proved.key.as_ref(), Some(&picked));
        assert!(proved.title_match.is_none());
        let picker = mixed.panes.iter().find(|p| p.pty_id == 2).unwrap();
        assert!(picker.key.is_none());
        assert_eq!(picker.title_match.as_ref().unwrap().also_in, Some(1));
        model.close(2);
        scan.owners.insert(101, "codex:other".into());
        let proven = project_list(&scan, &mut model, &hints);
        assert_eq!(proven.panes[0].key.as_deref(), Some("codex:other"));
        assert!(proven.panes[0].title_match.is_none());
        assert_eq!(proven.sessions.len(), 13);
        scan.owners.insert(101, picked.clone());
        let proven = project_list(&scan, &mut model, &hints);
        assert_eq!(proven.panes[0].key.as_ref(), Some(&picked));
        assert!(proven.panes[0].title_match.is_none());
        assert_eq!(proven.sessions.len(), 12);
        model.close(1);
        let exited = project_list(&scan, &mut model, &hints);
        assert!(exited.panes.is_empty());
        assert_eq!(exited.sessions.len(), 13);
    }

    #[test]
    fn exact_resume_claims_one_thread_and_an_unproven_match_stays_explicit() {
        let home = tempfile::tempdir().unwrap();
        let cwd = home.path().join("Dev/repo");
        fs::create_dir_all(cwd.join(".git")).unwrap();
        let project = Project::new(home.path()).unwrap();
        let mut scan = Scan::default();
        let mut row = project
            .row(
                "codex",
                "11111111-2222-4333-a444-555555555555",
                cwd.to_str().unwrap(),
            )
            .unwrap();
        row.name = Some("Fixture".into());
        row.presence = FoundPresence::Idle;
        row.last_active_at = 1;
        let key = row.key.clone();
        let root = row.project_root.clone();
        scan.rows.insert(key.clone(), row);
        let mut model = WindowAgents::default();
        for n in 1..=4 {
            model.open(n, Some(n + 10), Some(n + 20));
        }
        model.apply(
            2,
            ModelEvent::Signal {
                id: 2,
                kind: SignalKind::Started,
                agent: Some("codex"),
                at: 2,
            },
            2,
        );
        let mut hints = [(
            2,
            DisplayHints {
                codex_title: None,
                key: None,
                cwd: Some(cwd.to_str().unwrap().into()),
            },
        )]
        .into();
        let mut known = BTreeSet::new();
        let mut ambiguous = scan.clone();
        model.set_title(2, "Fixture".into());
        let (_, panes) = ambiguous.link_panes(&mut model, &hints, &mut known);
        ambiguous.add_panes(panes, &project);
        assert!(known.is_empty());
        assert_eq!(ambiguous.panes[0].key, None);
        assert!(ambiguous.rows[&key].possible_duplicate);
        hints.get_mut(&2).unwrap().key = Some(key.clone());
        let (changes, panes) = scan.link_panes(&mut model, &hints, &mut known);
        assert_eq!(changes.entities.upsert["2"]["title"], "Fixture");
        let mut projection = scan.clone();
        projection.add_panes(panes, &project);
        projection.exclude_managed(&known, Some(&Default::default()), 3);
        let snap = projection.snapshot(String::new(), PAGE, 3);
        assert!(snap.sessions.is_empty());
        assert_eq!(snap.panes.len(), 1);
        assert_eq!(snap.panes[0].tab_id, Some(22));
        assert_eq!(snap.panes[0].key.as_ref(), Some(&key));
        assert_eq!(snap.projects.len(), 1);
        assert_eq!(Some(snap.projects[0].root.clone()), root);
        assert!(snap.projects[0].open);
        model.set_title(2, "Another thread".into());
        assert_eq!(scan.panes(&model, &hints)[0].view.key, None);
        scan.foreground.insert(2, 12);
        scan.owners.insert(12, "codex:other".into());
        assert_eq!(
            scan.panes(&model, &hints)[0].view.key.as_deref(),
            Some("codex:other")
        );
    }
    #[test]
    fn shared_verified_panes_keep_targets_and_the_strongest_process() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join(".git")).unwrap();
        let project = Project::new(temp.path()).unwrap();
        for provider in ["claude", "codex"] {
            let row = project
                .row(
                    provider,
                    "11111111-2222-4333-a444-555555555555",
                    temp.path().to_str().unwrap(),
                )
                .unwrap();
            let key = row.key.clone();
            let mut scan = Scan::default();
            let mut row = row;
            row.model = Some("fixture-model".into());
            row.context = Some(FoundContext::new(12_000, Some(200_000)));
            scan.rows.insert(key.clone(), row.clone());
            let panes = [FoundPresence::Working, FoundPresence::Idle]
                .into_iter()
                .enumerate()
                .map(|(i, presence)| Pane {
                    view: FoundPane {
                        pty_id: i as u32,
                        tab_id: Some(i as u32),
                        leaf_id: Some(i as u32),
                        project_root: row.project_root.clone(),
                        worktree: None,
                        branch: None,
                        key: Some(key.clone()),
                        title_match: None,
                        model: None,
                        effort: None,
                        context: None,
                        active_at: 0,
                        rollout: None,
                    },
                    provider: provider.into(),
                    title: None,
                    exact_codex: false,
                    cwd: Some(row.cwd.clone()),
                    at: 1,
                    live: Some((100 + i as u32, presence, 10 + i as i64)),
                })
                .collect();
            scan.add_panes(panes, &project);
            scan.exclude_managed(&BTreeSet::from([key.clone()]), Some(&Default::default()), 0);
            assert_eq!(scan.panes.len(), 2);
            for pane in &scan.panes {
                assert_eq!(pane.model, row.model);
                assert_eq!(pane.context, row.context);
            }
            assert!(scan.panes.iter().all(|p| p.key.as_ref() == Some(&key)));
            assert_eq!(scan.rows[&key].presence, FoundPresence::Working);
            assert_eq!(scan.rows[&key].since, Some(10));
            assert_eq!(scan.rows[&key].live_process_count, 2);
        }
    }
}
