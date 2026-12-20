use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Manager, Runtime};

use crate::documents;

/// File and Edit menus. macOS needs the Edit menu for copy and paste in the webview to work at all.
pub fn document_menu<R: Runtime, M: Manager<R>>(app: &M) -> tauri::Result<Menu<R>> {
    let file = SubmenuBuilder::new(app, "File")
        .item(&MenuItemBuilder::with_id("open", "Open…").accelerator("CmdOrCtrl+O").build(app)?)
        .item(&MenuItemBuilder::with_id("save_as", "Save As…").accelerator("CmdOrCtrl+Shift+S").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("set_passphrase", "Set Passphrase…").build(app)?)
        .item(&MenuItemBuilder::with_id("access", "Outside Access…").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("close", "Close").accelerator("CmdOrCtrl+W").build(app)?)
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?;
    let mut menu = MenuBuilder::new(app);
    #[cfg(target_os = "macos")]
    {
        // The system's own Quit item ends the app at once, also when a document has changes that are not saved.
        let quit = MenuItemBuilder::with_id("quit", "Quit Blok Player").accelerator("Cmd+Q").build(app)?;
        let app_menu = SubmenuBuilder::new(app, "Blok Player").about(None).separator().hide().hide_others().show_all().separator().item(&quit).build()?;
        menu = menu.item(&app_menu);
    }
    menu = menu.item(&file).item(&edit);
    menu.build()
}

/// Runs a menu action. `label` is the window that owns the menu; macOS has one app menu, so it acts on the focused document.
pub fn handle<R: Runtime>(app: &AppHandle<R>, label: Option<&str>, id: &str) {
    if id == "access" {
        crate::show_access_window(app);
        return;
    }
    if id == "quit" {
        quit(app);
        return;
    }
    if id == "open" {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = crate::commands::player_open_dialog(app).await;
        });
        return;
    }
    let window = match label {
        Some(label) => app.get_webview_window(label),
        None => app.webview_windows().into_values().find(|w| w.label().starts_with("doc-") && w.is_focused().unwrap_or(false)),
    };
    let Some(window) = window else { return };
    let label = window.label().to_string();
    match id {
        "save_as" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                match documents::save_as(&app, &label).await {
                    Ok(()) | Err(blok_core::BlokError::ReadOnly(_)) => {}
                    Err(err) => documents::show_error(&app, &format!("Save As failed: {err}")),
                }
            });
        }
        "set_passphrase" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { documents::change_passphrase(&app, &label).await });
        }
        "close" => {
            let _ = window.close();
        }
        _ => {}
    }
}

/// Quits when every document is in its file. A window whose changes cannot be saved asks about them
/// instead, and the player stays.
fn quit<R: Runtime>(app: &AppHandle<R>) {
    let unsaved: Vec<String> = app
        .state::<documents::Player>()
        .all()
        .into_iter()
        .filter(|(_, open)| open.lock().expect("document lock poisoned").flush_storage().is_err())
        .map(|(label, _)| label)
        .collect();
    if unsaved.is_empty() {
        app.exit(0);
    }
    for label in unsaved {
        documents::close(app, &label);
    }
}
