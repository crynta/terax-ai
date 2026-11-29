use super::*;

#[test]
fn detached_window_cleanup_cannot_take_reloaded_or_other_windows_jobs() {
    let resources = NativeToolResources::default();
    let key = |owner: &str| ("session".to_owned(), owner.to_owned(), "local".to_owned());
    {
        let mut jobs = resources.jobs.lock().unwrap();
        jobs.insert(key("main"), Jobs::new());
        jobs.insert(key("other"), Jobs::new());
    }
    let detached = resources.detach(|(_, owner, _)| owner == "main");
    assert_eq!(detached.len(), 1);
    assert!(!resources.jobs.lock().unwrap().contains_key(&key("main")));
    resources
        .jobs
        .lock()
        .unwrap()
        .insert(key("main"), Jobs::new());
    NativeToolResources::stop_jobs(detached);
    assert_eq!(resources.jobs.lock().unwrap().len(), 2);
}

#[derive(Default)]
struct Surface(Mutex<Vec<u64>>);

impl LiveTools for Surface {
    fn close_agent_tab(&self, owner: &str, session: &str, tab: u64) {
        assert_eq!((owner, session), ("main", "s"));
        self.0.lock().unwrap().push(tab);
    }
    fn call<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: LiveRequest,
        _: Cancellation,
    ) -> BoxFuture<'a, Result<Value, String>> {
        unreachable!()
    }
}

#[test]
fn only_unregistered_tabs_close_when_spawn_ends() {
    let surface = Surface::default();
    let resources = NativeToolResources::default();
    let key = ("s".into(), "main".into(), "local".into());
    let agent = ManagedAgent {
        leaf: 3,
        pty: 1,
        rounds: 0,
    };
    let tab = |id| ProvisionalTab {
        live: &surface,
        owner: "main",
        session: "s",
        tab: Some(id),
    };
    drop(tab(1)); // setup failed before registration
    let (stop, cancel) = tokio::sync::watch::channel(false);
    tab(2)
        .register(&resources, key.clone(), agent, &cancel)
        .unwrap();
    stop.send_replace(true);
    let outcome = tab(3).register(&resources, key.clone(), agent, &cancel);
    assert!(outcome.unwrap_err().contains("prompt was delivered"));
    assert!(resources.agents.lock().unwrap().contains_key(&key));
    assert_eq!(*surface.0.lock().unwrap(), vec![1, 3]);
}

#[test]
fn background_stop_distinguishes_local_jobs_from_unconfirmed_wsl_workloads() {
    assert_eq!(
        background_stop_result(7, &WorkspaceEnv::Local).unwrap(),
        json!({"handle":7,"ok":true})
    );
    let workspace = WorkspaceEnv::Wsl {
        distro: "Ubuntu".into(),
    };
    assert!(background_stop_result(7, &workspace)
        .unwrap_err()
        .contains("WSL workload may still be running"));
}
