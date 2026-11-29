use super::install_on_blocking_pool;

#[tokio::test]
async fn native_installer_runs_off_the_async_worker_and_reports_errors() {
    let caller = std::thread::current().id();
    let result = install_on_blocking_pool(move || {
        assert_ne!(std::thread::current().id(), caller);
        Err("installation failed".into())
    })
    .await;
    assert_eq!(
        result.as_ref().map_err(String::as_str),
        Err("installation failed")
    );

    let error = install_on_blocking_pool(|| panic!("installer panic"))
        .await
        .unwrap_err();
    assert!(error.starts_with("Installer task failed:"));
}
