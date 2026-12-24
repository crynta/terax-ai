use super::*;

#[test]
fn workspace_icons_require_a_real_authorized_directory_and_bounded_regular_file() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let registry = WorkspaceRegistry::default();
    let file = root.join("icon.png");
    let display = PathBuf::from(crate::modules::fs::to_canon(&root));
    fs::write(&file, b"icon").unwrap();
    assert!(authorized_icon(&registry, &display).is_none());
    registry.authorize(&root).unwrap();
    assert_eq!(authorized_icon(&registry, &display), Some(file.clone()));
    for size in [0, 1024 * 1024 + 1] {
        fs::File::create(&file).unwrap().set_len(size).unwrap();
        assert!(authorized_icon(&registry, &display).is_none());
    }
    for dir in [".git", ".ssh", ".AWS", ".config/gh"] {
        let folder = root.join(dir);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("logo.png"), b"secret").unwrap();
        assert!(authorized_icon(&registry, &display.join(dir)).is_none());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join(".git"), root.join("public")).unwrap();
        fs::write(root.join(".git/favicon.ico"), b"secret").unwrap();
        assert!(authorized_icon(&registry, &display).is_none());
        std::os::unix::fs::symlink(root.join(".git"), root.join("other")).unwrap();
        assert!(authorized_icon(&registry, &display.join("other")).is_none());
    }
}

#[test]
#[ignore = "read-only metadata timing for an explicitly selected local project"]
fn measure_local_discovery() {
    let output = std::env::var_os("TERAX_DISCOVERY_JSON");
    let root = if output.is_some() {
        super::super::fs::to_canon(
            dirs::home_dir()
                .expect("home folder")
                .canonicalize()
                .unwrap(),
        )
    } else {
        std::env::var("TERAX_DISCOVERY_PROJECT").expect("select a project or a private export path")
    };
    let registry = WorkspaceRegistry::default();
    registry.authorize(&root).unwrap();
    let mut sources = Sources::default();
    let rt = runtime().unwrap();
    for pass in 0..6 {
        let timer = std::time::Instant::now();
        let mut project = Project::new(Path::new(&root)).unwrap();
        let mut scan = rt.block_on(sources.scan(&mut project, pass == 0));
        project.classify(&mut scan);
        let counts = (
            scan.listed,
            scan.owners.len(),
            scan.transcripts,
            scan.indexed,
            scan.protocol,
        );
        let total = scan.rows.len();
        let trees = project.roots.len();
        let codex_names = scan
            .rows
            .values()
            .filter(|r| r.provider == "codex" && r.name.is_some())
            .count();
        let claude_names = scan
            .rows
            .values()
            .filter(|r| r.provider == "claude" && r.name.is_some())
            .count();
        let mut snap = scan.snapshot(root.clone(), PAGE, millis(SystemTime::now()));
        for item in &mut snap.projects {
            item.icon = project.icon(&registry, &item.root);
        }
        let bytes = serde_json::to_vec(&snap).unwrap();
        if pass == 5 {
            if let Some(path) = &output {
                export(Path::new(&path), &bytes)
                    .expect("snapshot needs a new, absolute path outside any repository");
            }
        }
        let elapsed = timer.elapsed();
        let count =
            |test: fn(&FoundSession) -> bool| snap.sessions.iter().filter(|s| test(s)).count();
        println!("scan {pass} {elapsed:?} (cli,verified,transcripts,index,rpc)={counts:?} trees={trees} total={total} codex_names={codex_names} claude_names={claude_names} visible={} more={} live={} working={} named={} codex={} claude={} linked={} apps={} bg={} resume={}",snap.sessions.len(),snap.more,
            count(|r|r.presence!=FoundPresence::Saved),count(|r|r.presence==FoundPresence::Working),
            count(|r|r.name.is_some()),count(|r|r.provider=="codex"),count(|r|r.provider=="claude"),count(|r|r.worktree.is_some()),
            count(|r|matches!(r.place,FoundPlace::ClaudeApp|FoundPlace::CodexApp)),count(|r|r.place==FoundPlace::Background), count(|r|r.action==FoundAction::Resume));
    }
}

const ID: &str = "11111111-2222-4333-a444-555555555555";

#[test]
fn worktrees_share_a_root_while_nested_repositories_are_independent() {
    let temp = tempfile::tempdir().unwrap();
    let main = temp.path().join("one/repo");
    let other = temp.path().join(".codex/worktrees/tree");
    let git = main.join(".git/worktrees/tree");
    fs::create_dir_all(&git).unwrap();
    fs::create_dir_all(other.join("src")).unwrap();
    fs::write(other.join(".git"), format!("gitdir: {}", git.display())).unwrap();
    fs::write(git.join("commondir"), "../..").unwrap();
    fs::write(git.join("gitdir"), other.join(".git").to_str().unwrap()).unwrap();
    fs::write(git.join("HEAD"), "ref: refs/heads/feature\n").unwrap();
    let project = Project::new(&other.join("src")).unwrap();
    assert_eq!(project.roots.len(), 2);
    let checkouts = serde_json::to_value(&project.checkouts).unwrap();
    let entries = checkouts.as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|e| e["isMain"] == true));
    assert!(entries
        .iter()
        .any(|e| e["isMain"] == false && e["branch"] == "feature"));
    let linked = project.row("claude", ID, other.to_str().unwrap()).unwrap();
    assert_eq!(linked.worktree.as_deref(), Some("tree"));
    assert_eq!(linked.checkout_branch.as_deref(), Some("feature"));
    assert_eq!(
        project
            .row("codex", ID, main.to_str().unwrap())
            .unwrap()
            .worktree,
        None
    );
    fs::create_dir_all(main.join("nested/.git")).unwrap();
    assert_eq!(
        linked.project_root,
        Some(super::super::fs::to_canon(main.canonicalize().unwrap()))
    );
    assert_ne!(
        project
            .row("codex", ID, main.join("nested").to_str().unwrap())
            .unwrap()
            .project_root,
        linked.project_root
    );
    assert_ne!(
        project
            .row("codex", ID, temp.path().to_str().unwrap())
            .unwrap()
            .project_root,
        linked.project_root
    );
}

#[test]
fn managed_ids_never_enter_recent_or_more_even_when_live_or_renamed() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::new(dir.path()).unwrap();
    let mut scan = Scan::default();
    let mut ids = serde_json::Map::new();
    for (n, provider) in ["claude", "codex", "claude", "codex", "claude"]
        .into_iter()
        .enumerate()
    {
        let id = format!("{n:08x}-2222-4333-a444-555555555555");
        let mut row = project
            .row(provider, &id, dir.path().to_str().unwrap())
            .unwrap();
        row.name = Some("Personal".into());
        if n >= 2 {
            row.presence = FoundPresence::Open;
            row.place = FoundPlace::Background;
        }
        if n != 4 {
            ids.insert(row.key.clone(), 10.into());
        }
        scan.rows.insert(row.key.clone(), row);
    }
    let history = serde_json::from_value(serde_json::json!({"ids":ids})).unwrap();
    let mut pending = scan.clone();
    pending.exclude_managed(&BTreeSet::new(), None, 11);
    assert!(pending.rows.is_empty());
    scan.exclude_managed(&BTreeSet::new(), Some(&history), 11);
    let snap = scan.snapshot(String::new(), PAGE, 11);
    assert_eq!((snap.sessions.len(), snap.more), (1, 0));
    assert!(snap.sessions[0].session_id.starts_with("00000004"));
}

#[test]
fn pagination_keeps_live_and_limits_recent_saved_only() {
    let dir = tempfile::tempdir().unwrap();
    let p = Project::new(dir.path()).unwrap();
    let mut scan = Scan::default();
    let now = MONTH * 2;
    for n in 0..27 {
        let id = format!("{n:08x}-2222-4333-a444-555555555555");
        let mut row = p.row("codex", &id, dir.path().to_str().unwrap()).unwrap();
        if n == 0 {
            row.presence = FoundPresence::Open;
        }
        if n >= 2 {
            row.last_active_at = now - n;
        }
        scan.rows.insert(row.key.clone(), row);
    }
    let expanded = Scan {
        rows: scan.rows.clone(),
        ..Default::default()
    }
    .snapshot(String::new(), 40, now);
    assert_eq!((expanded.sessions.len(), expanded.more), (27, 0));
    let snap = scan.snapshot(String::new(), 20, now);
    assert_eq!((snap.sessions.len(), snap.more), (21, 6));
    assert_eq!(snap.sessions[1].last_active_at, now - 2);
    assert_eq!(snap.sessions[20].last_active_at, now - 21);
}

#[test]
fn only_validated_provider_commands_can_launch() {
    let dir = tempfile::tempdir().unwrap();
    let p = Project::new(dir.path()).unwrap();
    let mut row = p.row("claude", ID, dir.path().to_str().unwrap()).unwrap();
    assert!(row.title(Some(&row.cwd)).is_none());
    assert!(row.title(Some(ID)).is_none());
    row.name = Some("never an argument".into());
    assert_eq!(command(row.clone()).unwrap().0, ["claude", "--resume", ID]);
    row.provider = "codex".into();
    assert_eq!(command(row.clone()).unwrap().0, ["codex", "resume", ID]);
    row.presence = FoundPresence::Open;
    assert!(command(row.clone()).is_err());
    row.provider = "claude".into();
    row.action = FoundAction::Attach;
    row.place = FoundPlace::Background;
    assert_eq!(
        command(row.clone()).unwrap().0,
        ["claude", "attach", &ID[..8]]
    );
    row.session_id = "--version".into();
    assert!(command(row).is_err());
}

#[cfg(unix)]
fn export(path: &Path, bytes: &[u8]) -> Result<(), ()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    if !path.is_absolute() {
        return Err(());
    }
    let parent = path.parent().ok_or(())?.canonicalize().map_err(|_| ())?;
    for ancestor in parent.ancestors() {
        match ancestor.join(".git").try_exists() {
            Ok(false) => {}
            _ => return Err(()),
        }
        // Bare repositories and Git directories can have no .git child.
        if ancestor.join("HEAD").exists()
            && ancestor.join("objects").is_dir()
            && ancestor.join("refs").is_dir()
        {
            return Err(());
        }
    }
    let file = parent.join(path.file_name().ok_or(())?);
    let mut tmp = tempfile::NamedTempFile::new_in(&parent).map_err(|_| ())?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|_| ())?;
    tmp.write_all(bytes).map_err(|_| ())?;
    tmp.persist_noclobber(file).map_err(|_| ())?;
    Ok(())
}

#[cfg(not(unix))]
fn export(_: &Path, _: &[u8]) -> Result<(), ()> {
    Err(())
}

#[test]
#[cfg(unix)]
fn export_is_private_no_clobber_and_refuses_git_ancestors() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let path = temp.path().join("snapshot.json");
    export(&path, b"{}").unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(export(&path, b"[]").is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{}");
    let repo = temp.path().join("repo");
    fs::create_dir_all(repo.join("nested")).unwrap();
    fs::write(repo.join(".git"), "gitdir: elsewhere").unwrap();
    let alias = temp.path().join("alias");
    symlink(repo.join("nested"), &alias).unwrap();
    assert!(export(&alias.join("output"), b"{}").is_err());
    assert!(!alias.join("output").exists());
    assert!(export(Path::new("relative.json"), b"{}").is_err());
}

#[test]
fn idle_resume_targets_the_existing_server_and_never_a_standalone_writer() {
    let dir = tempfile::tempdir().unwrap();
    let mut row = Project::new(dir.path())
        .unwrap()
        .row("codex", ID, dir.path().to_str().unwrap())
        .unwrap();
    row.presence = FoundPresence::Idle;
    assert_eq!(
        command(row.clone()).unwrap().0,
        ["codex", "--remote", "unix://", "resume", ID]
    );
    row.presence = FoundPresence::Working;
    assert!(command(row).is_err());
}

#[test]
fn home_is_not_a_project_boundary_and_each_project_pages_independently() {
    let tmp = tempfile::tempdir().unwrap();
    // The agents write the folder without the prefix Windows adds here.
    let home = crate::modules::git::utils::plain_path(&tmp.path().canonicalize().unwrap());
    let project = Project::new(&home).unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(&home).unwrap();
    let mut scan = Scan::default();
    let now = MONTH * 3;
    let mut roots = vec![];
    for (i, name) in ["Dev/a", "Dev/b", "other", "plain"].into_iter().enumerate() {
        let base = home.join(name);
        let cwd = base.join("src");
        fs::create_dir_all(&cwd).unwrap();
        if i != 3 {
            fs::create_dir(base.join(".git")).unwrap();
            fs::write(base.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
        }
        if i == 0 {
            fs::write(base.join("logo.png"), b"fixture").unwrap();
        }
        #[cfg(unix)]
        if i == 1 {
            std::os::unix::fs::symlink(home.join("Dev/a/logo.png"), base.join("logo.png")).unwrap();
        }
        let expected = super::super::fs::to_canon(if i == 3 { &cwd } else { &base });
        for n in 0..43 {
            let id = format!("{i:04x}{n:04x}-2222-4333-a444-555555555555");
            let mut row = project.row("codex", &id, cwd.to_str().unwrap()).unwrap();
            assert_eq!(row.project_root, Some(expected.clone()));
            row.last_active_at = if n < 24 { now - n } else { now - MONTH - 1 };
            scan.rows.insert(row.key.clone(), row);
        }
        assert_eq!(project.icon(&registry, &expected).is_some(), i == 0);
        roots.push(expected);
    }
    assert!(project
        .row("claude", ID, home.join("gone").to_str().unwrap())
        .is_none());
    let first = scan.clone().snapshot(String::new(), PAGE, now);
    assert_eq!(
        (first.projects.len(), first.sessions.len(), first.more),
        (4, 80, 92)
    );
    assert!(first.projects.iter().all(|p| p.more == 23 && !p.open));
    let next = scan.page(
        String::new(),
        PAGE,
        &[(roots[0].clone(), PAGE)].into(),
        &[].into(),
        now,
    );
    assert_eq!((next.sessions.len(), next.more), (100, 72));
    for p in next.projects {
        assert_eq!(p.more, if p.root == roots[0] { 3 } else { 23 });
    }
}

#[test]
fn deleted_external_checkout_requires_a_surviving_git_registration() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let root = home.join("Dev/repo");
    let git = root.join(".git/worktrees/gone");
    fs::create_dir_all(&git).unwrap();
    let tree = home.join(".codex/worktrees/gone");
    fs::write(git.join("commondir"), "../..").unwrap();
    fs::write(git.join("gitdir"), tree.join(".git").to_str().unwrap()).unwrap();
    let project = Project::new(&home).unwrap();
    let mut scan = Scan::default();
    // The agents write the folder without the prefix Windows adds here.
    let said = |path: &Path| crate::modules::git::utils::plain_path(path);
    let row = project
        .candidate("codex", ID, said(&tree).to_str().unwrap())
        .unwrap();
    scan.rows.insert(row.key.clone(), row);
    let missing = said(&home.join("Dev/missing"));
    let unknown = project
        .candidate("claude", ID, missing.to_str().unwrap())
        .unwrap();
    scan.rows.insert(unknown.key.clone(), unknown);
    project.location(said(&root).to_str().unwrap()).unwrap();
    project.resolve_missing(&mut scan);
    assert_eq!(scan.rows.len(), 1);
    let row = scan.rows.values().next().unwrap();
    assert_eq!(row.project_root, Some(super::super::fs::to_canon(root)));
    assert_eq!(row.worktree.as_deref(), Some("gone"));
    assert_eq!(row.action, FoundAction::None);
    assert_eq!(row.unavailable, Some(FoundUnavailable::FolderGone));
}

#[test]
fn shared_processes_select_strongest_and_keep_its_action_and_time() {
    let temp = tempfile::tempdir().unwrap();
    let project = Project::new(temp.path()).unwrap();
    for provider in ["claude", "codex"] {
        let base = project
            .row(
                provider,
                "11111111-2222-4333-a444-555555555555",
                temp.path().to_str().unwrap(),
            )
            .unwrap();
        let mut idle = base.clone();
        idle.presence = FoundPresence::Idle;
        idle.since = Some(999);
        let mut busy = base.clone();
        busy.presence = FoundPresence::Working;
        busy.since = Some(10);
        busy.place = FoundPlace::Background;
        busy.action = FoundAction::Attach;
        let mut waiting = base.clone();
        waiting.presence = FoundPresence::Waiting;
        waiting.since = Some(20);
        waiting.place = FoundPlace::ClaudeApp;
        waiting.action = FoundAction::Reveal;
        for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2], [2, 0, 1]] {
            let rows = [idle.clone(), busy.clone(), waiting.clone()];
            let mut scan = Scan::default();
            for i in order {
                scan.live_row(100 + i as u32, rows[i].clone());
            }
            scan.live_row(100, idle.clone()); // same process cannot count twice
            let row = &scan.rows[&base.key];
            assert_eq!(row.live_process_count, 3);
            assert_eq!(row.presence, FoundPresence::Waiting);
            assert_eq!(row.since, Some(20));
            assert_eq!(row.action, FoundAction::Reveal);
            assert_eq!(row.place, FoundPlace::ClaudeApp);
        }
        let mut next = Scan::default(); // a registry refresh removes exited processes
        next.live_row(100, idle);
        next.live_row(101, busy);
        assert_eq!(next.rows[&base.key].presence, FoundPresence::Working);
        assert_eq!(next.rows[&base.key].since, Some(10));
        assert_eq!(next.rows[&base.key].live_process_count, 2);
    }
}

#[test]
fn chats_are_nullable_searchable_and_paged_independently() {
    let temp = tempfile::tempdir().unwrap();
    let project = Project::new(temp.path()).unwrap();
    let mut scan = Scan::default();
    for n in 0..45 {
        let mut row = project
            .row(
                "claude",
                &format!("{n:08x}-2222-4333-a444-555555555555"),
                temp.path().to_str().unwrap(),
            )
            .unwrap();
        row.name = Some("Synthetic chat".into());
        row.last_active_at = 100;
        scan.rows.insert(row.key.clone(), row);
    }
    project.classify(&mut scan);
    assert!(scan.rows.values().all(|r| r.project_root.is_none()));
    assert_eq!(
        search::Index::build(&scan)
            .find("synthetic chat", || false)
            .unwrap()
            .total,
        45
    );
    let first = scan.clone().snapshot("root".into(), PAGE, 100);
    assert!(first.projects.is_empty());
    assert_eq!(first.sessions.len(), PAGE);
    assert_eq!(first.chats_more, 25);
    assert!(serde_json::to_value(&first).unwrap()["sessions"][0]["projectRoot"].is_null());
    let second = scan.page(
        "root".into(),
        PAGE,
        &BTreeMap::from([(String::new(), PAGE)]),
        &BTreeMap::new(),
        100,
    );
    assert_eq!(second.sessions.len(), 40);
    assert_eq!(second.chats_more, 5);
}

#[test]
fn plain_single_session_folders_stay_projects_but_their_direct_container_does_not() {
    let temp = tempfile::tempdir().unwrap();
    let project = Project::new(temp.path()).unwrap();
    let mut scan = Scan::default();
    for (n, root) in ["/work/Dev", "/work/Dev/Game", "/work/Dev/Quantys"]
        .into_iter()
        .enumerate()
    {
        let mut row = project
            .row(
                "codex",
                &format!("{n:08x}-2222-4333-a444-555555555555"),
                temp.path().to_str().unwrap(),
            )
            .unwrap();
        row.cwd = root.into();
        row.project_root = Some(root.into());
        scan.rows.insert(row.key.clone(), row);
    }
    project.classify(&mut scan);
    let snap = scan.snapshot("/work".into(), PAGE, 0);
    assert_eq!(snap.projects.len(), 2);
    assert!(snap.projects.iter().all(|p| p.root != "/work/Dev"));
    assert!(snap
        .sessions
        .iter()
        .find(|r| r.cwd == "/work/Dev")
        .unwrap()
        .project_root
        .is_none());
}
