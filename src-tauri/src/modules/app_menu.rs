use std::io;

use tauri::{
    menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, WINDOW_SUBMENU_ID},
    AppHandle, Emitter, Manager, Runtime,
};

const GUARDED_QUIT_MENU_ID: &str = "terax.quit";
const QUIT_ACCELERATOR: &str = "Command+Q";
const CLOSE_SHORTCUT: &str = "terax.close-shortcut";
const CLOSE_WINDOW: &str = "terax.close-window";

fn invalid_default_menu(message: &'static str) -> tauri::Error {
    io::Error::new(io::ErrorKind::InvalidData, message).into()
}

fn is_guarded_quit(id: &MenuId) -> bool {
    id == GUARDED_QUIT_MENU_ID
}

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let menu = Menu::default(app)?;
    let app_menu = menu
        .items()?
        .into_iter()
        .next()
        .and_then(|item| item.as_submenu().cloned())
        .ok_or_else(|| invalid_default_menu("macOS default app menu is missing"))?;
    let items = app_menu.items()?;
    let quit_index = items
        .len()
        .checked_sub(1)
        .ok_or_else(|| invalid_default_menu("macOS default app menu is empty"))?;
    let native_quit = items[quit_index]
        .as_predefined_menuitem()
        .ok_or_else(|| invalid_default_menu("macOS default Quit item is not predefined"))?;
    let quit_text = native_quit.text()?;
    if quit_text != "Quit" && !quit_text.starts_with("Quit ") {
        return Err(invalid_default_menu(
            "macOS default app menu does not end with Quit",
        ));
    }

    let guarded_quit = MenuItem::with_id(
        app,
        GUARDED_QUIT_MENU_ID,
        quit_text,
        true,
        Some(QUIT_ACCELERATOR),
    )?;
    app_menu.remove_at(quit_index)?;
    app_menu.insert(&guarded_quit, quit_index)?;
    replace_close(app, &menu)?;

    Ok(menu)
}

// A focused preview can keep Command+W from the window. Keep one accelerator
// for the shortcut and leave the Window menu's close action independent.
fn replace_close<R: Runtime>(app: &AppHandle<R>, menu: &Menu<R>) -> tauri::Result<()> {
    let close_title = PredefinedMenuItem::close_window(app, None)?
        .text()?
        .replace('&', "");
    let mut shortcuts = 0;
    let mut windows = 0;
    for item in menu.items()? {
        let Some(submenu) = item.as_submenu() else {
            continue;
        };
        for (index, item) in submenu.items()?.iter().enumerate() {
            let Some(native) = item.as_predefined_menuitem() else {
                continue;
            };
            if close_title.is_empty() || native.text()?.replace('&', "") != close_title {
                continue;
            }
            let (id, label, accelerator) = if submenu.id() == WINDOW_SUBMENU_ID {
                windows += 1;
                (CLOSE_WINDOW, close_title.as_str(), None)
            } else {
                shortcuts += 1;
                (CLOSE_SHORTCUT, "Close Tab or Pane", Some("Command+W"))
            };
            let replacement = MenuItem::with_id(app, id, label, true, accelerator)?;
            submenu.remove_at(index)?;
            submenu.insert(&replacement, index)?;
        }
    }
    if (shortcuts, windows) != (1, 1) {
        log::warn!(
            "unexpected macOS close actions: {shortcuts} tab shortcuts, {windows} window items"
        );
    }
    Ok(())
}

fn routes_to_shortcuts(id: &MenuId, label: &str) -> bool {
    id == CLOSE_SHORTCUT && label == "main"
}

fn close_focused<R: Runtime>(app: &AppHandle<R>, id: &MenuId) {
    let windows = app.webview_windows();
    let Some(window) = windows.values().find(|w| w.is_focused().unwrap_or(false)) else {
        return;
    };
    let result = if routes_to_shortcuts(id, window.label()) {
        window.emit_to("main", "terax:close-tab", ())
    } else {
        window.close()
    };
    if let Err(error) = result {
        log::error!("could not close from the menu: {error}");
    }
}

pub fn handle_event<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    if event.id() == CLOSE_SHORTCUT || event.id() == CLOSE_WINDOW {
        close_focused(app, event.id());
        return;
    }
    if !is_guarded_quit(event.id()) {
        return;
    }

    let Some(main) = app.get_webview_window("main") else {
        app.exit(0);
        return;
    };

    let _ = main.unminimize();
    let _ = main.show();
    let _ = main.set_focus();
    if let Err(error) = main.close() {
        log::error!("could not request guarded app quit: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_guarded_quit, routes_to_shortcuts, CLOSE_SHORTCUT, CLOSE_WINDOW, GUARDED_QUIT_MENU_ID,
    };
    use tauri::menu::MenuId;

    #[test]
    fn only_the_main_windows_close_shortcut_targets_the_active_tab() {
        let shortcut = MenuId::new(CLOSE_SHORTCUT);
        assert!(routes_to_shortcuts(&shortcut, "main"));
        assert!(!routes_to_shortcuts(&shortcut, "settings"));
        assert!(!routes_to_shortcuts(&MenuId::new(CLOSE_WINDOW), "main"));
        assert!(!routes_to_shortcuts(
            &MenuId::new(GUARDED_QUIT_MENU_ID),
            "main"
        ));
    }

    #[test]
    fn only_guarded_quit_id_requests_app_quit() {
        assert!(is_guarded_quit(&MenuId::new(GUARDED_QUIT_MENU_ID)));
        assert!(!is_guarded_quit(&MenuId::new("unrelated")));
    }
}
