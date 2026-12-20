use std::collections::HashMap;
use std::sync::Mutex;

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::{mpsc, oneshot};

use crate::grants::Lifetime;

pub enum PromptKind {
    Unlock,
    NewPassphrase,
    Grant(GrantRequest),
}

/// What an outside client asks for, as shown to the user.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantRequest {
    /// The name the client gave itself.
    pub client: String,
    pub program: Option<String>,
    pub parent: Option<String>,
    pub pid: Option<u32>,
    pub path: String,
    pub slice: String,
    pub write: bool,
    /// The document is encrypted and locked; the passphrase is part of the approval.
    pub locked: bool,
}

/// What the user entered; which fields are set depends on the prompt kind.
pub struct Submission {
    pub passphrase: Option<String>,
    pub lifetime: Option<Lifetime>,
}

/// One submission; `reply` tells the prompt whether it worked.
pub struct Attempt {
    pub submission: Submission,
    pub reply: oneshot::Sender<Result<(), String>>,
}

impl Attempt {
    pub fn passphrase(&self) -> String {
        self.submission.passphrase.clone().unwrap_or_default()
    }
}

/// Open prompt windows by label. A prompt runs in a trusted player window, never inside a document page.
#[derive(Default)]
pub struct Prompts(Mutex<HashMap<String, mpsc::Sender<Attempt>>>);

impl Prompts {
    pub fn sender(&self, label: &str) -> Option<mpsc::Sender<Attempt>> {
        self.0.lock().expect("prompt lock poisoned").get(label).cloned()
    }

    pub fn remove(&self, label: &str) {
        self.0.lock().expect("prompt lock poisoned").remove(label);
    }

    pub fn len(&self) -> usize {
        self.0.lock().expect("prompt lock poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.lock().expect("prompt lock poisoned").is_empty()
    }
}

pub struct Prompt<R: Runtime> {
    window: WebviewWindow<R>,
    attempts: mpsc::Receiver<Attempt>,
}

impl<R: Runtime> Prompt<R> {
    pub fn open(app: &AppHandle<R>, kind: PromptKind, document: &str) -> tauri::Result<Self> {
        let label = format!("prompt-{}", crate::short_id());
        let (tx, attempts) = mpsc::channel(4);
        app.state::<Prompts>().0.lock().expect("prompt lock poisoned").insert(label.clone(), tx);
        let (params, title, height) = match &kind {
            PromptKind::Unlock => (json!({ "kind": "unlock", "document": document }), "Unlock document", 260.0),
            PromptKind::NewPassphrase => (json!({ "kind": "new", "document": document }), "Set passphrase", 260.0),
            PromptKind::Grant(request) => {
                (json!({ "kind": "grant", "document": document, "request": request }), "Outside access", if request.locked { 470.0 } else { 410.0 })
            }
        };
        let built = crate::offline(app, WebviewWindowBuilder::new(app, &label, WebviewUrl::App("prompt.html".into())))
            .title(title)
            .inner_size(460.0, height)
            .resizable(false)
            .center()
            .always_on_top(true)
            .focused(true)
            .initialization_script(format!("window.__blokPrompt = {params};"))
            .build();
        match built {
            Ok(window) => Ok(Self { window, attempts }),
            Err(err) => {
                app.state::<Prompts>().remove(&label);
                Err(err)
            }
        }
    }

    /// Next submission; `None` once the user cancelled, denied or closed the prompt.
    pub async fn next(&mut self) -> Option<Attempt> {
        self.attempts.recv().await
    }
}

impl<R: Runtime> Drop for Prompt<R> {
    fn drop(&mut self) {
        self.window.state::<Prompts>().remove(self.window.label());
        let _ = self.window.destroy();
    }
}
