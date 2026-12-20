//! Outside access: serves the local socket, asks the user before a client reads or changes a slice,
//! and applies writes to the open document.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use blok_core::{BlokDocument, BlokError};
use blok_ipc::api::{self, codes};
use blok_ipc::{Lines, Listener, Peer, Request, Response, RpcError, ServerStream};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime};
use tokio::sync::watch;

use crate::documents::{self, blocking, Player, Shared};
use crate::grants::{Caller, Grants};
use crate::prompt::{GrantRequest, Prompt, PromptKind, Prompts};

/// Background documents close after this long without a request.
const IDLE_CLOSE: Duration = Duration::from_secs(15 * 60);
/// Clients beyond this are refused, and approval requests beyond this are denied, so no program can bury the user in prompts.
const MAX_CONNECTIONS: usize = 64;
const MAX_PROMPTS: usize = 4;

/// Open client connections; the player stays up while there are any.
#[derive(Default)]
pub struct Connections {
    open: AtomicUsize,
    next_id: AtomicU64,
    /// Present from turning outside access on until turning it off; dropping it ends the listener and every connection.
    serving: Mutex<Option<watch::Sender<()>>>,
}

impl Connections {
    pub fn active(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }
}

struct Connection {
    id: u64,
    peer: Peer,
    label: String,
}

impl Connection {
    fn caller<'a>(&'a self, token: Option<&'a str>) -> Caller<'a> {
        Caller { connection: self.id, exe: self.peer.exe.as_deref(), token }
    }
}

/// Serves the socket when the user has outside access on, and closes idle background documents.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    if blok_ipc::settings::outside_access() {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(err) = enable(&app).await {
                eprintln!("blok-player: outside access unavailable: {err}");
            }
        });
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            close_idle(&app);
        }
    });
}

/// Whether outside access is on in this player.
pub fn enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.state::<Connections>().serving.lock().expect("connections lock poisoned").is_some()
}

/// Binds the socket and serves clients until `disable`.
///
/// # Errors
/// The socket cannot be bound; outside access then stays off.
pub async fn enable<R: Runtime>(app: &AppHandle<R>) -> std::io::Result<()> {
    let mut stopped = {
        let connections = app.state::<Connections>();
        let mut serving = connections.serving.lock().expect("connections lock poisoned");
        if serving.is_some() {
            return Ok(());
        }
        let (stop, stopped) = watch::channel(());
        *serving = Some(stop);
        stopped
    };
    let mut listener = match Listener::bind().await {
        Ok(listener) => listener,
        Err(err) => {
            app.state::<Connections>().serving.lock().expect("connections lock poisoned").take();
            return Err(err);
        }
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let accepted = tokio::select! {
                biased;
                _ = stopped.changed() => return,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((stream, peer)) => {
                    if app.state::<Connections>().active() >= MAX_CONNECTIONS {
                        continue;
                    }
                    let app = app.clone();
                    let mut stopped = stopped.clone();
                    tauri::async_runtime::spawn(async move {
                        // Dropping the connection also closes a prompt it is waiting on.
                        tokio::select! {
                            biased;
                            _ = stopped.changed() => {}
                            () = serve(app.clone(), stream, peer) => {}
                        }
                    });
                }
                Err(err) => {
                    eprintln!("blok-player: accept failed: {err}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    });
    Ok(())
}

/// Stops serving the socket, drops every connection and grant, and closes documents opened only for outside clients.
pub fn disable<R: Runtime>(app: &AppHandle<R>) {
    app.state::<Connections>().serving.lock().expect("connections lock poisoned").take();
    app.state::<Grants>().revoke_all();
    for (label, _) in app.state::<Player>().all() {
        if !documents::is_window(&label) {
            documents::close(app, &label);
        }
    }
}

fn close_idle<R: Runtime>(app: &AppHandle<R>) {
    for (label, shared) in app.state::<Player>().all() {
        let idle = shared.lock().expect("document lock poisoned").last_access.elapsed() > IDLE_CLOSE;
        if idle && !documents::is_window(&label) {
            documents::close(app, &label);
        }
    }
}

async fn serve<R: Runtime>(app: AppHandle<R>, stream: ServerStream, peer: Peer) {
    let connections = app.state::<Connections>();
    let _open = OpenConnection::count(&connections);
    let id = connections.next_id.fetch_add(1, Ordering::SeqCst);
    let mut conn = Connection { id, peer, label: "Unnamed client".into() };
    let (read, write) = tokio::io::split(stream);
    let mut lines = Lines::new(read, write);
    loop {
        let request = match lines.recv::<Request>().await {
            Ok(Some(request)) => request,
            Ok(None) => break,
            Err(err) => {
                let _ = lines.send(&Response::err(0, RpcError::app(codes::BAD_REQUEST, err.to_string(), vec![]))).await;
                break;
            }
        };
        let response = match dispatch(&app, &mut conn, &request).await {
            Ok(result) => Response::ok(request.id, result),
            Err(error) => Response::err(request.id, error),
        };
        if lines.send(&response).await.is_err() {
            break;
        }
    }
}

/// Counts a connection as open until dropped, also when its task is cancelled.
struct OpenConnection<'a>(&'a Connections);

impl<'a> OpenConnection<'a> {
    fn count(connections: &'a Connections) -> Self {
        connections.open.fetch_add(1, Ordering::SeqCst);
        Self(connections)
    }
}

impl Drop for OpenConnection<'_> {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn dispatch<R: Runtime>(app: &AppHandle<R>, conn: &mut Connection, request: &Request) -> Result<Value, RpcError> {
    match request.method.as_str() {
        api::HELLO => {
            let hello: api::Hello = params(request)?;
            conn.label = clean_label(&hello.client);
            Ok(json!(api::HelloResult { player: env!("CARGO_PKG_VERSION").into() }))
        }
        api::LIST_DOCUMENTS => Ok(json!(list(app))),
        api::DESCRIBE => {
            let p: api::PathParams = params(request)?;
            Ok(json!(describe(app, &canonical(&p.path)?).await?))
        }
        api::READ_SLICE => {
            let p: api::ReadParams = params(request)?;
            Ok(json!(read(app, conn, &canonical(&p.path)?, &p.slice, p.token.as_deref()).await?))
        }
        api::WRITE_SLICE => {
            let p: api::WriteParams = params(request)?;
            let patch: blok_core::Patch = serde_json::from_value(p.patch.clone()).map_err(|e| RpcError::invalid_params(format!("patch: {e}")))?;
            Ok(json!(write(app, conn, &canonical(&p.path)?, &p.slice, &patch, p.token.as_deref()).await?))
        }
        api::UNLOCK => {
            let p: api::PathParams = params(request)?;
            let path = canonical(&p.path)?;
            let (label, shared) = documents::open_background(app, &path).await.map_err(blok_error)?;
            touch(&shared);
            match documents::unlock_in_place(app, &shared).await {
                Ok(true) => Ok(json!({ "unlocked": true })),
                Ok(false) => Err(denied()),
                Err(err) => {
                    show_refusal(app, &shared, &err);
                    close_unused(app, &label, &path);
                    Err(blok_error(err))
                }
            }
        }
        api::LOCK => {
            let p: api::PathParams = params(request)?;
            let path = canonical(&p.path)?;
            let open = app.state::<Player>().find(&path);
            // A window is the user's own; only a client they gave access to that document may close it.
            if open.as_ref().is_some_and(|(label, _)| documents::is_window(label)) && !app.state::<Grants>().held_by(conn.id, &path) {
                return Err(RpcError::app(codes::DENIED, "the document is open in a window; close it there", vec![]));
            }
            app.state::<Grants>().revoke_path(&path);
            if let Some((label, _)) = open {
                documents::close(app, &label);
            }
            Ok(json!({ "locked": true }))
        }
        other => Err(RpcError::method_not_found(other)),
    }
}

fn list<R: Runtime>(app: &AppHandle<R>) -> Vec<api::DocumentInfo> {
    let mut docs: Vec<api::DocumentInfo> = app
        .state::<Player>()
        .all()
        .into_iter()
        .map(|(label, shared)| {
            let o = shared.lock().expect("document lock poisoned");
            let m = o.doc.manifest();
            api::DocumentInfo {
                path: o.path.clone(),
                name: m.name.clone(),
                id: m.id.clone(),
                window: documents::is_window(&label),
                encrypted: o.doc.encrypted(),
                locked: o.doc.locked(),
                read: m.external.read.clone(),
                write: m.external.write.clone(),
            }
        })
        .collect();
    docs.sort_by(|a, b| a.path.cmp(&b.path));
    docs
}

/// Manifest and exposed schemas are plaintext, so describing needs no approval and does not keep the file open.
async fn describe<R: Runtime>(app: &AppHandle<R>, path: &Path) -> Result<api::Description, RpcError> {
    let describe = |doc: &BlokDocument| -> Result<api::Description, BlokError> {
        let m = doc.manifest();
        let slices = m
            .external
            .read
            .iter()
            .map(|name| Ok(api::SliceInfo { name: name.clone(), writable: m.external.write.contains(name), schema: doc.schema(name)?.clone() }))
            .collect::<Result<_, BlokError>>()?;
        Ok(api::Description { path: path.to_path_buf(), name: m.name.clone(), id: m.id.clone(), encrypted: doc.encrypted(), slices })
    };
    if let Some((_, shared)) = app.state::<Player>().find(path) {
        return describe(&shared.lock().expect("document lock poisoned").doc).map_err(blok_error);
    }
    let file = path.to_path_buf();
    let doc = blocking(move || BlokDocument::open(&file)).await.map_err(blok_error)?;
    describe(&doc).map_err(blok_error)
}

async fn read<R: Runtime>(app: &AppHandle<R>, conn: &Connection, path: &Path, slice: &str, token: Option<&str>) -> Result<api::SliceValue, RpcError> {
    let (label, shared) = documents::open_background(app, path).await.map_err(blok_error)?;
    let token = authorize(app, conn, &shared, path, slice, false, token).await.inspect_err(|_| close_unused(app, &label, path))?;
    let value = shared.lock().expect("document lock poisoned").doc.read(slice).map_err(blok_error)?;
    Ok(api::SliceValue { value: value.unwrap_or(Value::Null), token })
}

async fn write<R: Runtime>(
    app: &AppHandle<R>,
    conn: &Connection,
    path: &Path,
    slice: &str,
    patch: &blok_core::Patch,
    token: Option<&str>,
) -> Result<api::SliceValue, RpcError> {
    let (label, shared) = documents::open_background(app, path).await.map_err(blok_error)?;
    let token = authorize(app, conn, &shared, path, slice, true, token).await.inspect_err(|_| close_unused(app, &label, path))?;
    let storage = slice == documents::STORAGE_SLICE;
    let value = {
        let mut o = shared.lock().expect("document lock poisoned");
        let unsaved = if storage && o.storage_unsaved { o.doc.read(slice).ok().flatten() } else { None };
        let value = o.doc.patch(slice, patch).map_err(blok_error)?;
        let file = o.path.clone();
        if let Err(err) = o.doc.save(&file) {
            o.doc.discard(slice);
            // What the page wrote and the file does not hold yet stays.
            if let Some(unsaved) = unsaved {
                let _ = o.doc.write(slice, unsaved);
            }
            return Err(blok_error(err));
        }
        if storage {
            o.storage_version += 1;
        }
        value
    };
    // A page keeps its own copy of storage and has no way to take a change to it, so it starts again.
    if storage && documents::is_window(&label) {
        documents::reload(app, &label);
    }
    Ok(api::SliceValue { value, token })
}

/// Closes a document that was opened in the background only for a request that was then refused.
fn close_unused<R: Runtime>(app: &AppHandle<R>, label: &str, path: &Path) {
    if !documents::is_window(label) && !app.state::<Grants>().any_on(path) {
        documents::close(app, label);
    }
}

/// Returns the token of a grant covering the request, asking the user when there is none.
/// Asking also unlocks a locked document: the passphrase is part of the approval.
async fn authorize<R: Runtime>(
    app: &AppHandle<R>,
    conn: &Connection,
    shared: &Shared,
    path: &Path,
    slice: &str,
    write: bool,
    token: Option<&str>,
) -> Result<String, RpcError> {
    let (name, locked) = {
        let mut o = shared.lock().expect("document lock poisoned");
        o.last_access = Instant::now();
        let external = &o.doc.manifest().external;
        let allowed = if write { external.write.iter().any(|s| s == slice) } else { external.read.iter().any(|s| s == slice) };
        if !allowed {
            let what = if write { "changes" } else { "reads" };
            return Err(RpcError::app(codes::NOT_EXTERNAL, format!("the document does not allow outside {what} of slice \"{slice}\""), vec![]));
        }
        (o.doc.manifest().name.clone(), o.doc.locked())
    };
    let grants = app.state::<Grants>();
    if let Some(token) = grants.find(&conn.caller(token), path, slice, write) {
        if !locked || documents::unlock_in_place(app, shared).await.map_err(|err| refused(app, shared, err))? {
            return Ok(token);
        }
        return Err(denied());
    }

    if app.state::<Prompts>().len() >= MAX_PROMPTS {
        return Err(RpcError::app(codes::DENIED, "too many requests are waiting for the user", vec![]));
    }
    let request = GrantRequest {
        client: conn.label.clone(),
        program: conn.peer.exe.as_ref().map(|p| p.display().to_string()),
        parent: conn.peer.parent.as_ref().map(|p| p.display().to_string()),
        pid: conn.peer.pid,
        path: path.display().to_string(),
        slice: slice.to_string(),
        write,
        locked,
    };
    let mut prompt = Prompt::open(app, PromptKind::Grant(request), &name).map_err(|e| RpcError::app("IO", e.to_string(), vec![]))?;
    while let Some(attempt) = prompt.next().await {
        let Some(lifetime) = attempt.submission.lifetime else {
            let _ = attempt.reply.send(Err("Choose how long to allow access.".into()));
            continue;
        };
        if locked {
            let passphrase = attempt.passphrase();
            let target = shared.clone();
            if let Err(err) = blocking(move || target.lock().expect("document lock poisoned").doc.unlock(&passphrase)).await {
                let _ = attempt.reply.send(Err(err.to_string()));
                if documents::refuses(&err) {
                    return Err(refused(app, shared, err));
                }
                continue;
            }
        }
        let token = grants.add(&conn.caller(None), &conn.label, path, slice, write, lifetime);
        let _ = attempt.reply.send(Ok(()));
        return Ok(token);
    }
    Err(denied())
}

/// The user typed the right passphrase for a client's request and the file was refused: the prompt closes, so
/// the reason goes into a dialog of its own.
fn show_refusal<R: Runtime>(app: &AppHandle<R>, shared: &Shared, err: &BlokError) {
    let name = shared.lock().expect("document lock poisoned").doc.manifest().name.clone();
    documents::show_refusal(app, &name, err);
}

fn refused<R: Runtime>(app: &AppHandle<R>, shared: &Shared, err: BlokError) -> RpcError {
    show_refusal(app, shared, &err);
    blok_error(err)
}

fn touch(shared: &Shared) {
    shared.lock().expect("document lock poisoned").last_access = Instant::now();
}

fn params<T: DeserializeOwned>(request: &Request) -> Result<T, RpcError> {
    serde_json::from_value(request.params.clone()).map_err(|e| RpcError::invalid_params(e.to_string()))
}

fn canonical(path: &Path) -> Result<PathBuf, RpcError> {
    if !path.is_absolute() {
        return Err(RpcError::invalid_params("path must be absolute"));
    }
    dunce::canonicalize(path).map_err(|e| RpcError::app(codes::NOT_FOUND, format!("{}: {e}", path.display()), vec![]))
}

fn blok_error(err: BlokError) -> RpcError {
    RpcError::app(err.code(), err.to_string(), err.details().to_vec())
}

fn denied() -> RpcError {
    RpcError::app(codes::DENIED, "the user did not allow access", vec![])
}

/// One line, at most 80 characters, without control characters: it is shown in a trusted prompt.
fn clean_label(label: &str) -> String {
    let cleaned: String = label.chars().filter(|c| !c.is_control()).take(80).collect();
    if cleaned.trim().is_empty() { "Unnamed client".into() } else { cleaned }
}

#[cfg(test)]
mod tests {
    use super::clean_label;

    #[test]
    fn labels_are_one_short_line() {
        assert_eq!(clean_label("Claude\nCode\u{7}"), "ClaudeCode");
        assert_eq!(clean_label("   "), "Unnamed client");
        assert_eq!(clean_label(&"x".repeat(200)).len(), 80);
    }
}
