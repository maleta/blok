mod commands;
mod documents;
mod external;
mod grants;
mod menu;
mod profile;
mod prompt;
mod protocol;
mod proxy;

use std::time::Duration;

use tauri::{AppHandle, Manager, RunEvent, Runtime, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use documents::Player;
use external::Connections;
use grants::Grants;
use prompt::Prompts;

pub(crate) const START_WINDOW: &str = "player";
pub(crate) const ACCESS_WINDOW: &str = "access";
/// A player started this way by an outside client shows no start window and exits when idle.
const BACKGROUND_FLAG: &str = "--background";
/// Without windows, documents or clients for this long, the player exits.
const IDLE_EXIT: Duration = Duration::from_secs(10);

/// A proxy that does not exist: what is sent there is neither resolved nor delivered.
pub(crate) const NO_NETWORK: &str = "socks5://127.0.0.1:1";

/// Sends every request of a window to `proxy`. Windows that share a browser profile must use the same one.
pub(crate) fn behind_proxy<'a, R: Runtime, M: Manager<R>>(builder: WebviewWindowBuilder<'a, R, M>, proxy: &str) -> WebviewWindowBuilder<'a, R, M> {
    // Giving switches drops the ones the webview library passes by default, so the first two repeat those;
    // the last one keeps WebRTC from sending UDP around the proxy.
    #[cfg(windows)]
    return builder.additional_browser_args(&format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required \
         --proxy-server={proxy} --force-webrtc-ip-handling-policy=disable_non_proxied_udp"
    ));
    #[cfg(not(windows))]
    builder.proxy_url(proxy.parse().expect("proxy URLs are made by the player"))
}

/// A window without network, in the profile such windows share for this run.
pub(crate) fn offline<'a, R: Runtime>(app: &AppHandle<R>, builder: WebviewWindowBuilder<'a, R, AppHandle<R>>) -> WebviewWindowBuilder<'a, R, AppHandle<R>> {
    let builder = behind_proxy(builder, NO_NETWORK);
    #[cfg(not(target_os = "macos"))]
    let builder = match app.state::<profile::Profiles>().shared(app) {
        Some(profile) => builder.data_directory(profile),
        None => builder,
    };
    #[cfg(target_os = "macos")]
    let _ = app;
    builder
}

/// Turns WebRTC off in the engine of a window, where the engine has a setting for it. WebRTC sends UDP
/// around a proxy, and page script cannot remove it from every frame.
pub(crate) fn without_webrtc<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    #[cfg(target_os = "linux")]
    let _ = window.with_webview(|webview| {
        use webkit2gtk::{SettingsExt, WebViewExt};
        if let Some(settings) = webview.inner().settings() {
            settings.set_enable_webrtc(false);
        }
    });
    #[cfg(target_os = "macos")]
    let _ = window.with_webview(|webview| {
        use objc2::runtime::AnyObject;
        use objc2::{msg_send, sel};
        // The switch is not in the public WebKit interface, so it is used only when the system has it.
        // SAFETY: `inner` is the live WKWebView, on its main thread; the messages are sent to objects it returns.
        unsafe {
            let view = webview.inner().cast::<AnyObject>();
            let configuration: *mut AnyObject = msg_send![view, configuration];
            let preferences: *mut AnyObject = msg_send![configuration, preferences];
            let has_switch: bool = msg_send![preferences, respondsToSelector: sel!(_setPeerConnectionEnabled:)];
            if has_switch {
                let _: () = msg_send![preferences, _setPeerConnectionEnabled: false];
            }
        }
    });
    #[cfg(windows)]
    let _ = window;
}

pub(crate) fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_string()
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            documents::open_paths(app, documents::file_args(argv.into_iter().skip(1), Some(cwd.as_ref())));
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(Player::default())
        .manage(profile::Profiles::default())
        .manage(Prompts::default())
        .manage(Grants::default())
        .manage(Connections::default())
        .register_uri_scheme_protocol(protocol::SCHEME, protocol::handle)
        .invoke_handler(tauri::generate_handler![
            commands::blok_storage_write,
            commands::player_open_dialog,
            commands::player_prompt_submit,
            commands::player_grant_submit,
            commands::player_prompt_cancel,
            commands::player_access_list,
            commands::player_access_revoke,
            commands::player_access_state,
            commands::player_access_set,
            commands::player_access_show,
        ])
        .on_window_event(|window, event| on_window_event(window.app_handle(), window.label(), event))
        .setup(|app| {
            #[cfg(target_os = "macos")]
            {
                app.set_menu(menu::document_menu(app)?)?;
                app.on_menu_event(|app, event| menu::handle(app, None, event.id().as_ref()));
            }
            documents::remove_data_stores(app.handle(), None);
            external::start(app.handle());
            documents::open_paths(app.handle(), documents::file_args(std::env::args().skip(1), None));
            let background = std::env::args().any(|a| a == BACKGROUND_FLAG);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                // macOS delivers files from Finder as an event shortly after launch.
                tokio::time::sleep(Duration::from_millis(500)).await;
                if !background && !busy(&handle) {
                    show_start_window(&handle);
                }
                exit_when_idle(handle).await;
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to start Blok Player");

    app.run(|app, event| match event {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        RunEvent::Opened { urls } => {
            let paths = urls.into_iter().filter_map(|u| u.to_file_path().ok()).collect();
            documents::open_paths(app, paths);
        }
        RunEvent::ExitRequested { code: None, api, .. } if busy(app) => api.prevent_exit(),
        RunEvent::Exit => {
            // Windows that are still open get no close event on the way out.
            for (_, open) in app.state::<Player>().all() {
                let _ = open.lock().expect("document lock poisoned").flush_storage();
            }
            app.state::<profile::Profiles>().remove_all();
        }
        _ => {}
    });
}

fn on_window_event<R: Runtime>(app: &AppHandle<R>, label: &str, event: &WindowEvent) {
    match event {
        WindowEvent::CloseRequested { api, .. } if label.starts_with("doc-") => {
            let Some(open) = app.state::<Player>().get(label) else { return };
            let mut o = open.lock().expect("document lock poisoned");
            if o.flush_storage().is_err() {
                api.prevent_close();
                ask_close_unsaved(app, label.to_string(), documents::shown_name(&o.doc.manifest().name));
            }
        }
        WindowEvent::Destroyed if label.starts_with("doc-") => {
            if let Some(key) = label.strip_prefix("doc-") {
                app.state::<profile::Profiles>().remove_document(app, key);
                documents::remove_data_stores(app, Some(key));
            }
            let player = app.state::<Player>();
            if let Some(open) = player.remove(label) {
                let mut open = open.lock().expect("document lock poisoned");
                // A page write from just before the close may still wait for its save.
                let _ = open.flush_storage();
                app.state::<Grants>().revoke_path(&open.path);
            }
        }
        WindowEvent::Destroyed if label.starts_with("prompt-") => app.state::<Prompts>().remove(label),
        _ => {}
    }
}

/// The page's changes cannot go into the file. Closes the window only when the user gives them up.
fn ask_close_unsaved<R: Runtime>(app: &AppHandle<R>, label: String, name: String) {
    let Some(window) = app.get_webview_window(&label) else { return };
    app.dialog()
        .message(format!("Changes to \"{name}\" are not saved. Close the document without them?"))
        .title("Unsaved changes")
        .kind(MessageDialogKind::Warning)
        .parent(&window)
        .buttons(MessageDialogButtons::OkCancelCustom("Close Without Saving".into(), "Cancel".into()))
        .show(move |close| {
            if close {
                let _ = window.destroy();
            }
        });
}

/// Documents, prompts or outside clients keep the player running after its last window closes.
fn busy<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.state::<Player>().busy() || !app.state::<Prompts>().is_empty() || app.state::<Connections>().active() > 0
}

async fn exit_when_idle<R: Runtime>(app: AppHandle<R>) {
    let mut idle_since = None;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if !app.webview_windows().is_empty() || busy(&app) {
            idle_since = None;
            continue;
        }
        let since = *idle_since.get_or_insert_with(std::time::Instant::now);
        if since.elapsed() >= IDLE_EXIT {
            app.exit(0);
            return;
        }
    }
}

/// Holds the outside access switch, lists active grants and lets the user revoke them.
pub(crate) fn show_access_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(ACCESS_WINDOW) {
        let _ = window.set_focus();
        return;
    }
    let _ = offline(app, WebviewWindowBuilder::new(app, ACCESS_WINDOW, WebviewUrl::App("access.html".into())))
        .title("Outside Access")
        .inner_size(640.0, 420.0)
        .center()
        .build();
}

fn show_start_window<R: Runtime>(app: &AppHandle<R>) {
    if app.get_webview_window(START_WINDOW).is_some() {
        return;
    }
    let _ = offline(app, WebviewWindowBuilder::new(app, START_WINDOW, WebviewUrl::App("index.html".into())))
        .title("Blok Player")
        .inner_size(520.0, 360.0)
        .center()
        .build();
}
