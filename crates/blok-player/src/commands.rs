use blok_core::BlokError;
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Runtime, State, Webview, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::oneshot;

use crate::documents::{self, Player};
use crate::grants::{Grants, Lifetime};
use crate::prompt::{Attempt, Prompts, Submission};

/// Error shape the page receives from the player's commands.
#[derive(Debug, Serialize)]
pub struct PageError {
    code: &'static str,
    message: String,
    details: Vec<String>,
}

impl From<BlokError> for PageError {
    fn from(err: BlokError) -> Self {
        Self { code: err.code(), message: err.to_string(), details: err.details().to_vec() }
    }
}

fn not_open() -> PageError {
    PageError { code: "NOT_OPEN", message: "this window has no open document".into(), details: vec![] }
}

/// Replaces the document's storage with what `localStorage` of the page holds; the file follows shortly.
/// `version` is the storage version the page loaded: a page behind an outside write is refused with `STALE`.
#[tauri::command]
pub fn blok_storage_write<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    player: State<'_, Player>,
    items: serde_json::Map<String, Value>,
    version: u64,
) -> Result<(), PageError> {
    let open = player.get(webview.label()).ok_or_else(not_open)?;
    let mut o = open.lock().expect("document lock poisoned");
    if version != o.storage_version {
        return Err(PageError { code: "STALE", message: "the document's storage changed outside this page".into(), details: vec![] });
    }
    if let Err(err) = o.doc.write(documents::STORAGE_SLICE, Value::Object(items)) {
        o.storage_refused = true;
        documents::storage_not_saved(&app, &mut o, &err);
        return Err(err.into());
    }
    o.storage_refused = false;
    o.storage_unsaved = true;
    if std::mem::replace(&mut o.storage_save_due, true) {
        return Ok(());
    }
    drop(o);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(documents::STORAGE_SAVE_DELAY).await;
        let _ = documents::save_storage(&app, &open);
    });
    Ok(())
}

#[tauri::command]
pub async fn player_open_dialog<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    let dialog = app.dialog().file().add_filter("Blok document", &["blok"]).set_title("Open document");
    let picked = tauri::async_runtime::spawn_blocking(move || dialog.blocking_pick_files()).await.map_err(|e| e.to_string())?;
    let paths = picked.unwrap_or_default().into_iter().filter_map(|p| p.into_path().ok()).collect();
    documents::open_paths(&app, paths);
    Ok(())
}

/// Hands a passphrase to the flow waiting on this prompt and returns its verdict.
#[tauri::command]
pub async fn player_prompt_submit<R: Runtime>(window: WebviewWindow<R>, prompts: State<'_, Prompts>, passphrase: String) -> Result<(), String> {
    submit(&window, &prompts, Submission { passphrase: Some(passphrase), lifetime: None }).await
}

/// Approves an outside access request for `lifetime` (`once`, `close`, `15m`); `passphrase` when the document is locked.
#[tauri::command]
pub async fn player_grant_submit<R: Runtime>(
    window: WebviewWindow<R>,
    prompts: State<'_, Prompts>,
    lifetime: String,
    passphrase: Option<String>,
) -> Result<(), String> {
    let lifetime = Lifetime::parse(&lifetime).ok_or("unknown lifetime")?;
    submit(&window, &prompts, Submission { passphrase, lifetime: Some(lifetime) }).await
}

async fn submit<R: Runtime>(window: &WebviewWindow<R>, prompts: &Prompts, submission: Submission) -> Result<(), String> {
    let sender = prompts.sender(window.label()).ok_or("prompt is closed")?;
    let (reply, verdict) = oneshot::channel();
    sender.send(Attempt { submission, reply }).await.map_err(|_| "prompt is closed")?;
    verdict.await.map_err(|_| "prompt is closed".to_string())?
}

#[tauri::command]
pub fn player_prompt_cancel<R: Runtime>(window: WebviewWindow<R>, prompts: State<'_, Prompts>) {
    prompts.remove(window.label());
    let _ = window.destroy();
}

/// One active grant, for the Outside Access window.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantView {
    token: String,
    client: String,
    program: Option<String>,
    document: String,
    path: String,
    slice: String,
    write: bool,
    /// Minutes left, `None` until the document closes.
    minutes_left: Option<u64>,
}

#[tauri::command]
pub fn player_access_list(player: State<'_, Player>, grants: State<'_, Grants>) -> Vec<GrantView> {
    grants
        .list()
        .into_iter()
        .map(|g| {
            let document = player
                .find(&g.path)
                .map(|(_, d)| d.lock().expect("document lock poisoned").doc.manifest().name.clone())
                .unwrap_or_else(|| g.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            GrantView {
                token: g.token,
                client: g.client,
                program: g.exe.map(|p| p.display().to_string()),
                document,
                path: g.path.display().to_string(),
                slice: g.slice,
                write: g.write,
                minutes_left: g.expires.map(|t| t.saturating_duration_since(std::time::Instant::now()).as_secs().div_ceil(60)),
            }
        })
        .collect()
}

#[tauri::command]
pub fn player_access_revoke(grants: State<'_, Grants>, token: String) -> bool {
    grants.revoke(&token)
}

/// Whether this player serves outside clients.
#[tauri::command]
pub fn player_access_state<R: Runtime>(app: AppHandle<R>) -> bool {
    crate::external::enabled(&app)
}

/// Turns outside access on or off, now and for later runs of the player. The running player follows the
/// choice even when it cannot be stored.
#[tauri::command]
pub async fn player_access_set<R: Runtime>(app: AppHandle<R>, enabled: bool) -> Result<(), String> {
    if enabled {
        crate::external::enable(&app).await.map_err(|e| format!("Cannot turn outside access on: {e}"))?;
    } else {
        crate::external::disable(&app);
    }
    blok_ipc::settings::set_outside_access(enabled).map_err(|e| format!("This holds until the player closes; the setting could not be saved: {e}"))
}

// Async: a window built inside a synchronous command never appears on Windows.
#[tauri::command]
pub async fn player_access_show<R: Runtime>(app: AppHandle<R>) {
    crate::show_access_window(&app);
}
