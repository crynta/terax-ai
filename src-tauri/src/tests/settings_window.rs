use tauri::{test, Manager, PhysicalPosition, PhysicalSize, WebviewWindowBuilder};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindow, GetWindowLongW, GWL_EXSTYLE, GW_OWNER, WS_EX_TOPMOST,
};

#[test]
#[ignore = "requires a Windows desktop and WebView2"]
fn settings_stays_above_its_owner_only_on_open_and_reopen() {
    let profile = tempfile::tempdir().unwrap();
    let mut context = test::mock_context(test::noop_assets());
    context.config_mut().identifier = "app.crynta.terax.settings-test".into();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(profile.path().into()),
    );
    let app = tauri::Builder::<tauri::Wry>::default()
        .any_thread()
        .build(context)
        .unwrap();
    let main = WebviewWindowBuilder::new(&app, "main", Default::default())
        .visible(false)
        .build()
        .unwrap();
    let open = || {
        tauri::async_runtime::block_on(super::open_settings_window(
            app.handle().clone(),
            Some("general".into()),
        ))
        .unwrap();
        let window = app.get_webview_window("settings").unwrap();
        let hwnd = window.hwnd().unwrap().0;
        // SAFETY: both native windows belong to the live test application.
        unsafe {
            assert_eq!(GetWindow(hwnd, GW_OWNER), main.hwnd().unwrap().0);
            assert_eq!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST, 0);
        }
        window
    };
    let first = open();
    let monitor = first.current_monitor().unwrap().unwrap();
    let area = monitor.work_area();
    let size = first.outer_size().unwrap();
    let bottom = area.position.y + area.size.height as i32;
    let last_y = bottom - size.height as i32;
    first
        .set_position(PhysicalPosition::new(area.position.x, last_y + 24))
        .unwrap();
    assert!(first.outer_position().unwrap().y > last_y);
    first.minimize().unwrap();
    assert!(first.is_minimized().unwrap());
    let reopened = open();
    assert_eq!(first.hwnd().unwrap(), reopened.hwnd().unwrap());
    assert!(reopened.is_visible().unwrap());
    assert!(!reopened.is_minimized().unwrap());
    assert!(reopened.outer_position().unwrap().y <= last_y);
    let moved = PhysicalPosition::new(area.position.x + 12, area.position.y + 12);
    if size.width + 12 <= area.size.width && size.height + 12 <= area.size.height {
        reopened.set_position(moved).unwrap();
        assert_eq!(open().outer_position().unwrap(), moved);
    }

    // Resizing one axis must not add another shadow to the other.
    let width = reopened.inner_size().unwrap().width;
    reopened
        .set_size(PhysicalSize::new(width, area.size.height + 80))
        .unwrap();
    assert!(reopened.outer_size().unwrap().height > area.size.height);
    let fitted = open();
    let position = fitted.outer_position().unwrap();
    let resized = fitted.outer_size().unwrap();
    assert_eq!(resized.width, size.width);
    assert!(position.x >= area.position.x && position.y >= area.position.y);
    assert!(position.x + resized.width as i32 <= area.position.x + area.size.width as i32);
    assert!(position.y + resized.height as i32 <= bottom);
    assert_eq!(open().outer_size().unwrap(), resized);

    // Simulate less space than the configured minimum without changing the display.
    let small = tauri::PhysicalRect {
        position: area.position,
        size: PhysicalSize::new(700, 500),
    };
    crate::modules::settings::window::fit_in_area(&fitted, &small).unwrap();
    assert_eq!(fitted.outer_size().unwrap(), small.size);
    assert_eq!(fitted.outer_position().unwrap(), small.position);
    reopened.destroy().unwrap();
    main.destroy().unwrap();
}
