use super::install_on_blocking_pool;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn native_installer_runs_off_the_async_worker_and_reports_errors() {
    let caller = std::thread::current().id();
    let order = Arc::new(Mutex::new(vec![]));
    let (saving, after) = (order.clone(), order.clone());
    let result = install_on_blocking_pool(
        move || saving.lock().unwrap().push("saved"),
        move || {
            after.lock().unwrap().push("installed");
            assert_ne!(std::thread::current().id(), caller);
            Err("installation failed".into())
        },
    )
    .await;
    assert_eq!(
        result.as_ref().map_err(String::as_str),
        Err("installation failed")
    );

    assert_eq!(*order.lock().unwrap(), ["saved", "installed"]);

    let error = install_on_blocking_pool(|| {}, || panic!("installer panic"))
        .await
        .unwrap_err();
    assert!(error.starts_with("Installer task failed:"));
}

#[tokio::test]
async fn the_native_check_expires_and_the_returned_download_has_its_own_deadline() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;
    use tauri::test::{mock_builder, mock_context, noop_assets};
    use tauri_plugin_updater::UpdaterExt;

    let mut context = mock_context(noop_assets());
    context.config_mut().plugins.0.insert(
        "updater".into(),
        serde_json::json!({"pubkey":"fixture", "dangerousInsecureTransportProtocol": true}),
    );
    let app = mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)
        .unwrap();
    let endpoint = |listener: &TcpListener| {
        let url = format!("http://{}/release", listener.local_addr().unwrap());
        app.updater_builder()
            .no_proxy()
            .endpoints(vec![url.parse().unwrap()])
            .unwrap()
    };

    let stalled = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        super::check_native(endpoint(&stalled), Duration::from_millis(150)),
    )
    .await
    .expect("the updater must apply its metadata timeout");
    assert!(matches!(result, Err(tauri_plugin_updater::Error::Reqwest(ref e)) if e.is_timeout()));

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let builder = endpoint(&listener);
    let response = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = [0; 2048];
        assert!(socket.read(&mut request).unwrap() > 0);
        let body =
            r#"{"version":"99.0.0","url":"https://example.invalid/package","signature":"fixture"}"#;
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
    });
    let update = super::check_native(builder, Duration::from_secs(3))
        .await
        .unwrap()
        .unwrap();
    response.join().unwrap();
    assert_eq!(update.timeout, Some(Duration::from_secs(600)));
}
