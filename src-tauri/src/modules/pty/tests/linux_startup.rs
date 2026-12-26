use super::*;
use crate::modules::{
    fs::{
        index::{FileIndexState, IndexKey},
        tree::read_dir_entries,
    },
    git::operations,
    workspace::WorkspaceRegistry,
};
use std::fs;
use std::path::Path;
use terax_state::workspace::{
    persistence::{self, BootOptions},
    Workspace,
};

fn seed(parent: &Path, repos: usize, files: usize) -> Vec<String> {
    (0..repos)
        .map(|i| {
            let path = parent.join(format!("project {i}"));
            fs::create_dir(&path).unwrap();
            assert!(std::process::Command::new("/usr/bin/git")
                .env_clear()
                .env("HOME", parent)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(["init", "-q", "--template=", "-b", "main"])
                .current_dir(&path)
                .status()
                .unwrap()
                .success());
            for j in 0..files {
                fs::write(path.join(format!("file-{j}.rs")), b"fixture\n").unwrap();
            }
            path.to_str().unwrap().to_owned()
        })
        .collect()
}

fn process_ticks() -> u64 {
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    // utime and stime are fields 14 and 15, after the parenthesized name.
    let mut fields = stat.rsplit_once(')').unwrap().1.split_whitespace().skip(11);
    let user: u64 = fields.next().unwrap().parse().unwrap();
    user + fields.next().unwrap().parse::<u64>().unwrap()
}

fn poll(frontend: &mut Frontend) {
    let bytes = frontend.received.len() as u64;
    frontend.poll_once(1, vec![Ack { id: 1, bytes }]);
}

fn receive(frontend: &mut Frontend, expected: &[u8]) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while frontend.received.len() < expected.len() {
        assert!(Instant::now() < deadline && frontend.exit.is_none());
        poll(frontend);
    }
    assert_eq!(frontend.received, expected);
    let (tx, rx) = std_mpsc::channel();
    frontend.hub.submit(Command::Request {
        label: frontend.label.clone(),
        endpoint: Endpoint::Ack,
        request: StreamRequest {
            token: frontend.token,
            acks: vec![Ack {
                id: 1,
                bytes: expected.len() as u64,
            }],
        },
        reply: Box::new(ChannelReply(tx)),
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap().0, 200);
}

#[derive(Debug)]
struct NoSignals;

impl ChildKiller for NoSignals {
    fn kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }
    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(Self)
    }
}

struct Shell {
    session: Arc<Session>,
    reaped: std_mpsc::Receiver<()>,
}

impl Shell {
    fn open(hub: &Hub, home: &Path, root: &Path) -> Self {
        let (host, reaped) = host(1, hub);
        let mut cmd = CommandBuilder::new("/bin/bash");
        cmd.env_clear();
        cmd.env("HOME", home);
        cmd.cwd(root);
        cmd.args(["--noprofile", "--norc", "-ec",
            "/usr/bin/stty raw -echo; printf ready; read -r -t 30 -N 1 key; printf %s \"$key\"; read -r -t 30 -N 1 key; test \"$key\" = q"]);
        let session = spawn_with(host, PtySize::default(), || Ok(cmd)).unwrap();
        *session.killer.lock().unwrap() = Box::new(NoSignals);
        Self { session, reaped }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        if self.session.output.exit_deadline().is_none() {
            // Either or both reads can still be waiting.
            queue_reply(&self.session.input, b"qq".to_vec());
            self.session.close_output();
        }
        let result = self.reaped.recv_timeout(Duration::from_secs(5));
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

#[test]
#[ignore = "headless Linux, disposable profile only"]
fn restored_root_keeps_a_usable_shell() {
    assert_eq!(std::env::var("GIT_CONFIG_NOSYSTEM").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var("GIT_CONFIG_GLOBAL").as_deref(),
        Ok("/dev/null")
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    for (repos, files) in [(1, 8), (13, 256)] {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("Projects");
        fs::create_dir(&parent).unwrap();
        let paths = seed(&parent, repos, files);
        let cwd = if repos == 1 {
            paths[0].clone()
        } else {
            parent.to_str().unwrap().to_owned()
        };
        let mut model = Workspace::new();
        persistence::boot_workspace(
            &mut model,
            BootOptions {
                explicit_launch_dir: Some(cwd.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let store = temp.path().join("workspace.json");
        fs::write(&store, persistence::save_workspace(&model).unwrap()).unwrap();
        drop(model);

        let start = Instant::now();
        let bytes = fs::read(store).unwrap();
        let read = start.elapsed();
        let start = Instant::now();
        let mut restored = persistence::load_workspace(&bytes).unwrap();
        persistence::boot_workspace(&mut restored, BootOptions::default()).unwrap();
        let locations = persistence::restored_cwds(&restored);
        assert_eq!(locations, [(WorkspaceEnv::Local, cwd.clone())]);
        let registry = WorkspaceRegistry::default();
        let root = registry.authorize(&locations[0].1).unwrap();
        let hydrate = start.elapsed();

        let hub = Hub::new();
        let mut frontend = Frontend::open(&hub, "main");
        let start = Instant::now();
        let shell = Shell::open(&hub, temp.path(), &root);
        let session = &shell.session;
        receive(&mut frontend, b"ready");
        let ready = start.elapsed();
        let start = Instant::now();
        runtime.block_on(session.write(vec![b'x'])).unwrap();
        receive(&mut frontend, b"readyx");
        let echo = start.elapsed();

        let start = Instant::now();
        let listing = read_dir_entries(cwd, false, None, None).unwrap();
        let list = start.elapsed();
        assert_eq!(listing.len(), if repos == 1 { files } else { repos });
        let index = FileIndexState::default();
        let key = IndexKey {
            root,
            show_hidden: false,
            max_depth: Some(8),
        };
        let start = Instant::now();
        let cold = index.get_or_build(&key);
        let scan = start.elapsed();
        assert!(!cold.truncated);
        assert_eq!(
            cold.entries.iter().filter(|(_, dir)| !dir).count(),
            repos * files
        );
        let start = Instant::now();
        let hit = index.get_or_build(&key);
        let cached = start.elapsed();
        assert!(Arc::ptr_eq(&cold, &hit));
        let start = Instant::now();
        for path in &paths {
            let status = operations::status(&registry, path, &WorkspaceEnv::Local).unwrap();
            assert!(!status.truncated);
            assert_eq!(status.changed_files.len(), files);
        }
        let status = start.elapsed();

        let before = process_ticks();
        let start = Instant::now();
        thread::sleep(Duration::from_secs(1));
        let idle = start.elapsed();
        let ticks = process_ticks() - before;
        let start = Instant::now();
        runtime.block_on(session.write(vec![b'q'])).unwrap();
        let deadline = start + Duration::from_secs(10);
        while frontend.exit.is_none() {
            assert!(Instant::now() < deadline);
            poll(&mut frontend);
        }
        assert_eq!(frontend.received, b"readyx");
        assert_eq!(frontend.exit, Some(0));
        drop((shell, frontend, hub));
        let close = start.elapsed();
        temp.close().unwrap();
        eprintln!("repos={repos} files_per_repo={files} read={read:?} hydrate={hydrate:?} ready_ack={ready:?} echo_ack={echo:?} list={list:?} scan={scan:?} cached={cached:?} git_status={status:?} idle={idle:?} process_ticks={ticks} close={close:?}");
    }

    let temp = tempfile::tempdir().unwrap();
    let hub = Hub::new();
    let mut frontend = Frontend::open(&hub, "main");
    let shell = Shell::open(&hub, temp.path(), temp.path());
    receive(&mut frontend, b"ready");
    let probe = shell.session.clone();
    drop(shell);
    assert!(
        probe.finished.load(Ordering::Acquire),
        "returning early left the fixture shell running"
    );
    assert_eq!(probe.output.summary().exit_code, Some(0));
}
