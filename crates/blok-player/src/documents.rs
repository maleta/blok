use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use blok_core::{BlokDocument, BlokError, EncryptionPolicy, SCRYPT_DEFAULTS};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::grants::Grants;
use crate::prompt::{Prompt, PromptKind};
use crate::protocol;

const BRIDGE: &str = include_str!("../bridge/bridge.js");
/// Second line behind `without_webrtc`. Runs in every frame, because a frame without `src` has a window of its
/// own with its own constructors. A frame whose load the CSP blocked keeps an empty document that no script
/// reaches, so this alone does not close WebRTC.
const NO_WEBRTC: &str = "for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', 'RTCDataChannel']) Object.defineProperty(window, name, { value: undefined })";
/// The slice that backs `window.localStorage` of the page, in a document that declares it.
pub const STORAGE_SLICE: &str = "storage";
/// A page write is in the file after this time; writes that come meanwhile go in with it.
pub const STORAGE_SAVE_DELAY: Duration = Duration::from_millis(150);
const WINDOW_PREFIX: &str = "doc-";
const BACKGROUND_PREFIX: &str = "bg-";
/// How long a user's open waits for a background open of the same file.
const OPEN_PATIENCE: Duration = Duration::from_secs(2);
/// How long an outside request waits for the user to finish opening the same file, with its prompts.
const BACKGROUND_PATIENCE: Duration = Duration::from_secs(30);

/// An open document. Shown in a window labelled `doc-<key>` (origin `<key>.localhost`),
/// or opened for outside clients only, under `bg-<key>`.
pub struct OpenDoc {
    pub key: String,
    pub path: PathBuf,
    pub doc: BlokDocument,
    /// Network origins the user allowed for this session.
    pub network: Vec<String>,
    /// The proxy that lets the window reach those origins and nothing else.
    proxy: Option<crate::proxy::Running>,
    /// Last request from an outside client; background documents close when idle.
    pub last_access: Instant,
    /// Counts outside writes to the storage slice. A page write that started from an older count is refused.
    pub storage_version: u64,
    /// A save of the storage slice is on its way, so a new page write needs none of its own.
    pub storage_save_due: bool,
    /// The storage slice holds page writes that are not in the file.
    pub storage_unsaved: bool,
    /// The document refused the page's last write (its schema, or a lock), so that write is nowhere.
    pub storage_refused: bool,
    /// The user was told that storage is not in the file.
    storage_failed: bool,
}

impl OpenDoc {
    fn new(path: PathBuf, doc: BlokDocument) -> Self {
        Self {
            key: crate::short_id(),
            path,
            doc,
            network: Vec::new(),
            proxy: None,
            last_access: Instant::now(),
            storage_version: 0,
            storage_save_due: false,
            storage_unsaved: false,
            storage_refused: false,
            storage_failed: false,
        }
    }

    /// The file holds other content than this window shows and the page has nothing unsaved to lose,
    /// so opening the file again shows the new content instead of this window.
    pub fn replaced_on_disk(&self) -> bool {
        !self.storage_unsaved && self.doc.changed_on_disk().unwrap_or(false)
    }

    /// Writes storage the page changed into the file.
    ///
    /// # Errors
    /// The save error, or `InvalidData` when the document refused the page's last write.
    pub fn flush_storage(&mut self) -> Result<(), BlokError> {
        if self.storage_unsaved {
            let path = self.path.clone();
            self.doc.save(&path)?;
            self.storage_unsaved = false;
        }
        if self.storage_refused {
            return Err(BlokError::InvalidData { message: "the document did not accept the last changes of the page".into(), details: vec![] });
        }
        Ok(())
    }
}

pub type Shared = Arc<Mutex<OpenDoc>>;

pub fn is_window(label: &str) -> bool {
    label.starts_with(WINDOW_PREFIX)
}

/// Every open document, by label. The player is the only writer of these files.
#[derive(Default)]
pub struct Player {
    docs: Mutex<HashMap<String, Shared>>,
    opening: Mutex<HashSet<PathBuf>>,
    #[cfg(target_os = "macos")]
    storage_cleared: AtomicBool,
}

impl Player {
    pub fn get(&self, label: &str) -> Option<Shared> {
        self.docs.lock().expect("player lock poisoned").get(label).cloned()
    }

    pub fn remove(&self, label: &str) -> Option<Shared> {
        self.docs.lock().expect("player lock poisoned").remove(label)
    }

    /// True while a document is open or being opened; the player must not exit then.
    pub fn busy(&self) -> bool {
        !self.docs.lock().expect("player lock poisoned").is_empty() || !self.opening.lock().expect("player lock poisoned").is_empty()
    }

    pub fn all(&self) -> Vec<(String, Shared)> {
        self.docs.lock().expect("player lock poisoned").iter().map(|(l, d)| (l.clone(), d.clone())).collect()
    }

    pub fn find(&self, path: &Path) -> Option<(String, Shared)> {
        let docs = self.docs.lock().expect("player lock poisoned");
        docs.iter().find(|(_, d)| d.lock().expect("document lock poisoned").path == path).map(|(l, d)| (l.clone(), d.clone()))
    }

    /// Holds `path` for one opener, waiting up to `patience` for another one to finish; `None` when that one
    /// is still at it. `open` and `open_background` both read a file under this, so the two cannot give one
    /// file two copies in memory, whose saves would refuse each other.
    async fn begin_opening(&self, path: &Path, patience: Duration) -> Option<Opening<'_>> {
        let deadline = Instant::now() + patience;
        while !self.opening.lock().expect("player lock poisoned").insert(path.to_path_buf()) {
            if Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Some(Opening { player: self, path: path.to_path_buf() })
    }

    fn insert(&self, label: String, shared: Shared) {
        self.docs.lock().expect("player lock poisoned").insert(label, shared);
    }
}

/// A path held while it is opened; dropping it lets the next opener in.
struct Opening<'a> {
    player: &'a Player,
    path: PathBuf,
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        self.player.opening.lock().expect("player lock poisoned").remove(&self.path);
    }
}

/// Opens each path in its own task; a path that is already shown focuses its window, or shows the file again
/// when another program replaced it.
pub fn open_paths<R: Runtime>(app: &AppHandle<R>, paths: Vec<PathBuf>) {
    for path in paths {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(message) = open(&app, &path).await {
                show_error(&app, &message);
            }
        });
    }
}

/// Command-line arguments that name files, resolved against `cwd` when relative.
pub fn file_args(args: impl IntoIterator<Item = String>, cwd: Option<&Path>) -> Vec<PathBuf> {
    args.into_iter()
        .filter(|a| !a.starts_with('-'))
        .map(|a| match cwd {
            Some(dir) if Path::new(&a).is_relative() => dir.join(a),
            _ => PathBuf::from(a),
        })
        .collect()
}

async fn open<R: Runtime>(app: &AppHandle<R>, path: &Path) -> Result<(), String> {
    let path = dunce::canonicalize(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    let player = app.state::<Player>();
    // A background open is over in a moment. A window open can wait on the user; a second request for the
    // same file then adds nothing.
    let Some(_opening) = player.begin_opening(&path, OPEN_PATIENCE).await else { return Ok(()) };
    let mut replaced = None;
    if let Some((label, shared)) = player.find(&path) {
        if !is_window(&label) {
            return show_background(app, &label, shared).await;
        }
        let window = app.get_webview_window(&label);
        if !shared.lock().expect("document lock poisoned").replaced_on_disk() {
            if let Some(window) = window {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            return Ok(());
        }
        replaced = Some((label, window));
    }
    let result = open_new(app, &path).await;
    // The window over the old content goes only once the new content is shown.
    if let (Ok(true), Some((label, window))) = (&result, replaced) {
        player.remove(&label);
        app.state::<Grants>().revoke_path(&path);
        if let Some(window) = window {
            let _ = window.destroy();
        }
    }
    result.map(drop)
}

/// Reads the file and shows it in a new window. False when the user cancelled a passphrase prompt.
async fn open_new<R: Runtime>(app: &AppHandle<R>, path: &Path) -> Result<bool, String> {
    let file = path.to_path_buf();
    let mut doc = blocking(move || BlokDocument::open(&file)).await.map_err(|e| describe(path, &e))?;
    let name = doc.manifest().name.clone();
    let asks = doc.encrypted() || doc.manifest().encryption == EncryptionPolicy::Required || !doc.manifest().permissions.network.is_empty();

    if doc.encrypted() {
        match unlock(app, doc, &name).await? {
            Some(unlocked) => doc = unlocked,
            None => return Ok(false),
        }
    } else if doc.manifest().encryption == EncryptionPolicy::Required {
        match new_passphrase(app, doc, &name).await? {
            Some(encrypted) => doc = encrypted,
            None => return Ok(false),
        }
        // Encrypt the initial plaintext at rest right away; a read-only file stays encrypted in memory until Save As.
        if let Err(err) = doc.save(path) {
            if !matches!(err, BlokError::ReadOnly(_)) {
                return Err(describe(path, &err));
            }
        }
    }

    let mut open = OpenDoc::new(path.to_path_buf(), doc);
    open.network = confirm_network(app, &name, open.doc.manifest().permissions.network.clone()).await;
    let key = open.key.clone();
    show(app, Arc::new(Mutex::new(open))).map_err(|e| format!("Cannot show {name}: {e}"))?;
    // Without a question the window does not take the focus: `blok dev` opens the document again while the
    // author types in an editor.
    if asks {
        focus(app, &key);
    }
    Ok(true)
}

/// Gives a document that outside clients opened in the background a window of its own.
async fn show_background<R: Runtime>(app: &AppHandle<R>, label: &str, shared: Shared) -> Result<(), String> {
    match unlock_in_place(app, &shared).await {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(err) => {
            let name = shared.lock().expect("document lock poisoned").doc.manifest().name.clone();
            close(app, label);
            return Err(format!("\"{}\" cannot be opened: {err}.", shown_name(&name)));
        }
    }
    let (name, origins) = {
        let o = shared.lock().expect("document lock poisoned");
        (o.doc.manifest().name.clone(), o.doc.manifest().permissions.network.clone())
    };
    let network = confirm_network(app, &name, origins).await;
    shared.lock().expect("document lock poisoned").network = network;
    app.state::<Player>().remove(label);
    let key = shared.lock().expect("document lock poisoned").key.clone();
    show(app, shared).map_err(|e| format!("Cannot show {name}: {e}"))?;
    focus(app, &key);
    Ok(())
}

/// Brings a document window to the front after the player asked the user something. macOS gives the focus to
/// another app when the question closes.
fn focus<R: Runtime>(app: &AppHandle<R>, key: &str) {
    if let Some(window) = app.get_webview_window(&format!("{WINDOW_PREFIX}{key}")) {
        let _ = window.set_focus();
    }
}

/// Opens a document for outside clients without a window, or returns the open one.
///
/// # Errors
/// The errors of reading the file.
pub async fn open_background<R: Runtime>(app: &AppHandle<R>, path: &Path) -> Result<(String, Shared), BlokError> {
    let player = app.state::<Player>();
    if let Some(found) = player.find(path) {
        return Ok(found);
    }
    let Some(_opening) = player.begin_opening(path, BACKGROUND_PATIENCE).await else {
        return Err(BlokError::Io(std::io::Error::other("the document is being opened in Blok Player; try again when it is open")));
    };
    if let Some(found) = player.find(path) {
        return Ok(found);
    }
    let file = path.to_path_buf();
    let doc = blocking(move || BlokDocument::open(&file)).await?;
    let open = OpenDoc::new(path.to_path_buf(), doc);
    let label = format!("{BACKGROUND_PREFIX}{}", open.key);
    let shared = Arc::new(Mutex::new(open));
    player.insert(label.clone(), shared.clone());
    Ok((label, shared))
}

/// A document name as trusted windows and dialogs show it before the document is verified: one short line.
pub fn shown_name(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// Tells the user that the right passphrase was typed and the file is still refused.
pub fn show_refusal<R: Runtime>(app: &AppHandle<R>, name: &str, err: &BlokError) {
    show_error(app, &format!("\"{}\" cannot be opened: {err}.", shown_name(name)));
}

/// True for an unlock failure that no other passphrase can fix: the right one was typed and the file is refused.
pub fn refuses(err: &BlokError) -> bool {
    matches!(err, BlokError::Tampered | BlokError::Unsealed)
}

/// Asks for the passphrase of a locked, already open document. True when it is unlocked afterwards, false
/// when the user gave up.
///
/// # Errors
/// `Tampered` or `Unsealed`: the passphrase was right and the file is refused.
pub async fn unlock_in_place<R: Runtime>(app: &AppHandle<R>, shared: &Shared) -> Result<bool, BlokError> {
    let name = {
        let o = shared.lock().expect("document lock poisoned");
        if !o.doc.locked() {
            return Ok(true);
        }
        o.doc.manifest().name.clone()
    };
    let Ok(mut prompt) = Prompt::open(app, PromptKind::Unlock, &name) else { return Ok(false) };
    while let Some(attempt) = prompt.next().await {
        let passphrase = attempt.passphrase();
        let target = shared.clone();
        match blocking(move || target.lock().expect("document lock poisoned").doc.unlock(&passphrase)).await {
            Ok(()) => {
                let _ = attempt.reply.send(Ok(()));
                return Ok(true);
            }
            Err(err) if refuses(&err) => {
                let _ = attempt.reply.send(Err(err.to_string()));
                return Err(err);
            }
            Err(err) => {
                let _ = attempt.reply.send(Err(err.to_string()));
            }
        }
    }
    Ok(false)
}

async fn unlock<R: Runtime>(app: &AppHandle<R>, mut doc: BlokDocument, name: &str) -> Result<Option<BlokDocument>, String> {
    let mut prompt = Prompt::open(app, PromptKind::Unlock, name).map_err(|e| e.to_string())?;
    while let Some(attempt) = prompt.next().await {
        let passphrase = attempt.passphrase();
        let (result, back) = blocking(move || {
            let result = doc.unlock(&passphrase);
            (result, doc)
        })
        .await;
        doc = back;
        match result {
            Ok(()) => {
                let _ = attempt.reply.send(Ok(()));
                return Ok(Some(doc));
            }
            Err(err) if refuses(&err) => {
                let _ = attempt.reply.send(Err(err.to_string()));
                return Err(format!("\"{}\" cannot be opened: {err}.", shown_name(name)));
            }
            Err(err) => {
                let _ = attempt.reply.send(Err(err.to_string()));
            }
        }
    }
    Ok(None)
}

async fn new_passphrase<R: Runtime>(app: &AppHandle<R>, mut doc: BlokDocument, name: &str) -> Result<Option<BlokDocument>, String> {
    let mut prompt = Prompt::open(app, PromptKind::NewPassphrase, name).map_err(|e| e.to_string())?;
    while let Some(attempt) = prompt.next().await {
        let passphrase = attempt.passphrase();
        let (result, back) = blocking(move || {
            let result = doc.set_passphrase(&passphrase, SCRYPT_DEFAULTS);
            (result, doc)
        })
        .await;
        doc = back;
        match result {
            Ok(()) => {
                let _ = attempt.reply.send(Ok(()));
                return Ok(Some(doc));
            }
            Err(err) => {
                let _ = attempt.reply.send(Err(err.to_string()));
            }
        }
    }
    Ok(None)
}

/// The `permissions.network` origins the user allows for this session; empty when declined.
async fn confirm_network<R: Runtime>(app: &AppHandle<R>, name: &str, origins: Vec<String>) -> Vec<String> {
    if origins.is_empty() {
        return origins;
    }
    let dialog = app
        .dialog()
        .message(format!("\"{name}\" wants to connect to:\n\n{}\n\nDocument code can send its data to these sites.", origins.join("\n")))
        .title("Network access")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom("Allow".into(), "Block".into()));
    let allowed = blocking(move || dialog.blocking_show()).await;
    if allowed { origins } else { Vec::new() }
}

fn show<R: Runtime>(app: &AppHandle<R>, shared: Shared) -> tauri::Result<()> {
    let (key, url, title, proxy) = {
        let mut o = shared.lock().expect("document lock poisoned");
        if !o.network.is_empty() {
            o.proxy = Some(crate::proxy::start(&o.network)?);
        }
        let proxy = o.proxy.as_ref().map(|proxy| format!("http://127.0.0.1:{}", proxy.port));
        (o.key.clone(), protocol::entry_url(&o.key, &o.doc.manifest().entry), window_title(&o.doc.manifest().name, &o.path), proxy)
    };
    let online = proxy.is_some();
    let label = format!("{WINDOW_PREFIX}{key}");
    #[cfg(not(target_os = "macos"))]
    let profile = app.state::<crate::profile::Profiles>().of_document(app, &key).filter(|_| online);
    #[cfg(target_os = "macos")]
    let store = data_store_of(&key);
    let player = app.state::<Player>();
    player.insert(label.clone(), shared);

    let builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::CustomProtocol(url.parse().expect("entry URL is valid")))
        .title(title)
        .inner_size(1024.0, 760.0)
        .initialization_script(BRIDGE)
        .initialization_script_for_all_frames(NO_WEBRTC)
        .on_navigation(move |url| {
            let allowed = protocol::is_own_url(url, &key);
            if !allowed {
                eprintln!("blok-player: blocked navigation to {url}");
            }
            allowed
        })
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false);
    // A document the user allowed network for needs a browser profile of its own, because the proxy belongs
    // to the profile and the shared one has no network. Without a profile it stays without network.
    #[cfg(not(target_os = "macos"))]
    let builder = match (profile, proxy) {
        (Some(profile), Some(proxy)) => crate::behind_proxy(builder.data_directory(profile), &proxy),
        _ => crate::offline(app, builder),
    };
    // macOS keeps a profile as a data store with a name, not as a folder.
    #[cfg(target_os = "macos")]
    let builder = match proxy {
        Some(proxy) => crate::behind_proxy(builder.data_store_identifier(store), &proxy),
        None => crate::offline(app, builder),
    };
    #[cfg(not(target_os = "macos"))]
    let builder = builder
        .menu(crate::menu::document_menu(app)?)
        .on_menu_event(|window, event| crate::menu::handle(window.app_handle(), Some(window.label()), event.id().as_ref()));
    let window = match builder.build() {
        Ok(window) => window,
        Err(err) => {
            player.remove(&label);
            return Err(err);
        }
    };
    crate::without_webrtc(&window);
    // macOS has no profile folder to remove at exit: windows without network share the default data store,
    // which is emptied once per run instead. Origins are new on every open, so nothing in it is reachable.
    #[cfg(target_os = "macos")]
    if !online && !player.storage_cleared.swap(true, Ordering::SeqCst) {
        let _ = window.clear_all_browsing_data();
    }
    if let Some(start) = app.get_webview_window(crate::START_WINDOW) {
        let _ = start.destroy();
    }
    Ok(())
}

/// Name of the data store macOS keeps for one document window with network access, in place of a folder.
#[cfg(target_os = "macos")]
fn data_store_of(key: &str) -> [u8; 16] {
    let mut id = [0u8; 16];
    id.copy_from_slice(key.as_bytes());
    id
}

/// Removes the macOS data store of one network-allowed document, or, once the first window is up, every
/// store a killed player left.
pub fn remove_data_stores<R: Runtime>(app: &AppHandle<R>, key: Option<&str>) {
    #[cfg(target_os = "macos")]
    {
        let app = app.clone();
        let only = key.map(data_store_of);
        tauri::async_runtime::spawn(async move {
            let stores = match only {
                Some(store) => vec![store],
                None => {
                    // WebKit starts with the first web view. Asked for its data stores before that, it
                    // crashes the player.
                    while app.webview_windows().is_empty() {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                    let open: Vec<[u8; 16]> =
                        app.state::<Player>().all().iter().filter_map(|(label, _)| label.strip_prefix(WINDOW_PREFIX).map(data_store_of)).collect();
                    let all = app.fetch_data_store_identifiers().await.unwrap_or_default();
                    all.into_iter().filter(|store| !open.contains(store)).collect()
                }
            };
            for store in stores {
                // WebKit refuses while the window that used the store is still going away.
                for _ in 0..20 {
                    if app.remove_data_store(store).await.is_ok() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, key);
}

/// Closes a document: its window saves first and asks when it cannot; a background document closes at once.
/// Ends its grants.
pub fn close<R: Runtime>(app: &AppHandle<R>, label: &str) {
    if is_window(label) {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.close();
        }
        return;
    }
    if let Some(shared) = app.state::<Player>().remove(label) {
        let path = shared.lock().expect("document lock poisoned").path.clone();
        app.state::<Grants>().revoke_path(&path);
    }
}

/// Saves the page's storage writes.
///
/// # Errors
/// The save error, after [`storage_not_saved`] told the user.
pub fn save_storage<R: Runtime>(app: &AppHandle<R>, open: &Shared) -> Result<(), BlokError> {
    let mut o = open.lock().expect("document lock poisoned");
    o.storage_save_due = false;
    o.flush_storage().inspect_err(|err| storage_not_saved(app, &mut o, err))
}

/// Tells the user that the page's storage is not in the file. Once for a document, until Save As puts it
/// there: the page decides how often a save fails.
pub fn storage_not_saved<R: Runtime>(app: &AppHandle<R>, open: &mut OpenDoc, err: &BlokError) {
    if std::mem::replace(&mut open.storage_failed, true) {
        return;
    }
    let name = shown_name(&open.doc.manifest().name);
    let hint = if open.storage_refused { "" } else { "\n\nFile > Save As keeps them in another file." };
    show_error(app, &format!("Changes to \"{name}\" are not saved:\n{err}{hint}"));
}

/// Loads the page again, so it starts from the storage an outside client changed. The page script does it on this
/// event, because it knows the address of the page's file.
pub fn reload<R: Runtime>(app: &AppHandle<R>, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.eval("window.dispatchEvent(new Event('blok:reload'))");
    }
}

/// Lets the user pick a new location, writes the current state there and makes it the document's path.
///
/// # Errors
/// `READ_ONLY` when the user cancels, or the save error.
pub async fn save_as<R: Runtime>(app: &AppHandle<R>, label: &str) -> Result<(), BlokError> {
    let open = app.state::<Player>().get(label).ok_or(BlokError::Locked)?;
    let (name, current) = {
        let o = open.lock().expect("document lock poisoned");
        (o.doc.manifest().name.clone(), o.path.clone())
    };
    let file_name = current.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| format!("{name}.blok"));
    let mut dialog = app.dialog().file().add_filter("Blok document", &["blok"]).set_file_name(file_name).set_title("Save As");
    if let Some(dir) = current.parent() {
        dialog = dialog.set_directory(dir);
    }
    let Some(chosen) = blocking(move || dialog.blocking_save_file()).await else {
        return Err(BlokError::ReadOnly(current));
    };
    let target = chosen.into_path().map_err(|e| BlokError::Io(std::io::Error::other(e.to_string())))?;
    let target = dunce::canonicalize(&target).unwrap_or(target);
    if app.state::<Player>().find(&target).is_some_and(|(l, _)| l != label) {
        return Err(BlokError::Io(std::io::Error::other("that file is open in another window")));
    }
    let mut o = open.lock().expect("document lock poisoned");
    o.doc.save_replacing(&target)?;
    o.storage_unsaved = false;
    o.storage_failed = false;
    app.state::<Grants>().revoke_path(&o.path);
    o.path = dunce::canonicalize(&target).unwrap_or(target);
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.set_title(&window_title(&name, &o.path));
    }
    Ok(())
}

/// Sets or changes the passphrase of an open document and saves it.
pub async fn change_passphrase<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let Some(open) = app.state::<Player>().get(label) else { return };
    let (name, policy) = {
        let o = open.lock().expect("document lock poisoned");
        (o.doc.manifest().name.clone(), o.doc.manifest().encryption)
    };
    if policy == EncryptionPolicy::Off {
        show_error(app, &format!("\"{name}\" does not allow encryption."));
        return;
    }
    let Ok(mut prompt) = Prompt::open(app, PromptKind::NewPassphrase, &name) else { return };
    while let Some(attempt) = prompt.next().await {
        let passphrase = attempt.passphrase();
        let target = open.clone();
        let result = blocking(move || {
            let mut o = target.lock().expect("document lock poisoned");
            o.doc.set_passphrase(&passphrase, SCRYPT_DEFAULTS)?;
            let path = o.path.clone();
            o.doc.save(&path)
        })
        .await;
        let done = result.is_ok();
        let _ = attempt.reply.send(result.map_err(|e| e.to_string()));
        if done {
            return;
        }
    }
}

pub fn show_error<R: Runtime>(app: &AppHandle<R>, message: &str) {
    app.dialog().message(message).title("Blok Player").kind(MessageDialogKind::Error).show(|_| {});
}

fn describe(path: &Path, err: &BlokError) -> String {
    let mut text = format!("Cannot open {}:\n{err}", path.display());
    for detail in err.details() {
        text.push_str(&format!("\n  - {detail}"));
    }
    text
}

fn window_title(name: &str, path: &Path) -> String {
    match path.file_name() {
        Some(file) => format!("{name} - {}", file.to_string_lossy()),
        None => name.to_string(),
    }
}

pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tauri::async_runtime::spawn_blocking(f).await.expect("blocking task panicked")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use blok_core::{BlokDocument, Entries};

    use super::OpenDoc;

    fn open_doc() -> OpenDoc {
        let mut entries = Entries::new();
        let manifest = r#"{"formatVersion":0,"id":"0b5f5e4c-6a43-4c2e-9d55-1a2b3c4d5e6f","name":"Notes","entry":"app/index.html"}"#;
        entries.insert("META-INF/manifest.json".into(), manifest.as_bytes().to_vec());
        entries.insert("META-INF/schema/notes.json".into(), br#"{"type":"object"}"#.to_vec());
        entries.insert("app/index.html".into(), b"<!doctype html>".to_vec());
        OpenDoc::new(PathBuf::from("notes.blok"), BlokDocument::from_entries(entries).expect("valid document"))
    }

    #[test]
    fn a_replaced_file_is_shown_again_unless_the_page_has_unsaved_changes() {
        let path = std::env::temp_dir().join(format!("blok-replaced-{}.blok", crate::short_id()));
        let mut doc = open_doc().doc;
        doc.save(&path).expect("temp folder is writable");
        let mut o = OpenDoc::new(path.clone(), BlokDocument::open(&path).expect("just written"));
        assert!(!o.replaced_on_disk());

        doc.write("notes", serde_json::json!({ "text": "from another program" })).expect("valid value");
        doc.save(&path).expect("temp folder is writable");
        assert!(o.replaced_on_disk());
        o.storage_unsaved = true;
        assert!(!o.replaced_on_disk());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn one_path_is_opened_by_one_task_at_a_time() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        tauri::async_runtime::block_on(async {
            let player = Arc::new(super::Player::default());
            let path = PathBuf::from("/docs/notes.blok");
            let long = std::time::Duration::from_secs(10);
            let first = player.begin_opening(&path, long).await;
            let _other = player.begin_opening(&PathBuf::from("/docs/other.blok"), long).await.expect("another path is free");
            assert!(player.busy());
            assert!(player.begin_opening(&path, std::time::Duration::from_millis(100)).await.is_none(), "patience runs out");

            let entered = Arc::new(AtomicBool::new(false));
            let waiter = {
                let (player, path, entered) = (player.clone(), path.clone(), entered.clone());
                tauri::async_runtime::spawn(async move {
                    let _second = player.begin_opening(&path, long).await.expect("the first opener lets go");
                    entered.store(true, Ordering::SeqCst);
                })
            };
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            assert!(!entered.load(Ordering::SeqCst), "the second opener waits");
            drop(first);
            waiter.await.expect("waiter finishes");
            assert!(entered.load(Ordering::SeqCst));
        });
    }
}
