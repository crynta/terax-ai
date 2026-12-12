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

#[test]
fn only_unregistered_tabs_close_when_spawn_ends() {
    let closed = Mutex::new(Vec::new());
    let tab = |id| ProvisionalTab {
        close: Some({
            let closed = &closed;
            move || closed.lock().unwrap().push(id)
        }),
    };
    drop(tab(1)); // setup failed before registration
    let mut registered = tab(2);
    registered.close = None;
    drop(registered);
    drop(tab(3)); // cancelled before registration
    assert_eq!(*closed.lock().unwrap(), vec![1, 3]);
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
