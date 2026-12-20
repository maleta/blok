//! Commands that talk to the running Blok Player over its local socket.

use std::future::Future;
use std::path::Path;

use blok_ipc::api::{self, DocumentInfo, PathParams};
use blok_ipc::{Client, ClientError};
use serde_json::Value;

const CLIENT_LABEL: &str = "blok command line";

pub fn block_on<F: Future<Output = Result<(), String>>>(future: F) -> Result<(), String> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?.block_on(future)
}

pub async fn status(json: bool) -> Result<(), String> {
    let mut client = match Client::connect(CLIENT_LABEL).await {
        Err(ClientError::Unavailable(_)) if !json => {
            println!("Blok Player is not running.");
            return Ok(());
        }
        other => other.map_err(|e| e.to_string())?,
    };
    let docs: Vec<DocumentInfo> = client.call(api::LIST_DOCUMENTS, &serde_json::json!({})).await.map_err(|e| e.to_string())?;
    if json {
        println!("{}", serde_json::to_string_pretty(&docs).expect("JSON values always serialize"));
        return Ok(());
    }
    if docs.is_empty() {
        println!("No documents are open.");
    }
    for doc in docs {
        let state = match (doc.window, doc.locked) {
            (_, true) => "locked",
            (true, false) => "open",
            (false, false) => "open in the background",
        };
        println!("{} ({state})\n  {}\n  outside read {:?}, write {:?}", doc.name, doc.path.display(), doc.read, doc.write);
    }
    Ok(())
}

pub async fn unlock(file: &Path) -> Result<(), String> {
    let mut client = Client::connect_or_start(CLIENT_LABEL, None).await.map_err(|e| e.to_string())?;
    eprintln!("Enter the passphrase in Blok Player.");
    let _: Value = client.call(api::UNLOCK, &PathParams { path: absolute(file)? }).await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn lock(file: &Path) -> Result<(), String> {
    let mut client = match Client::connect(CLIENT_LABEL).await {
        Err(ClientError::Unavailable(_)) => return Ok(()),
        other => other.map_err(|e| e.to_string())?,
    };
    let _: Value = client.call(api::LOCK, &PathParams { path: absolute(file)? }).await.map_err(|e| e.to_string())?;
    Ok(())
}

fn absolute(file: &Path) -> Result<std::path::PathBuf, String> {
    std::path::absolute(file).map_err(|e| format!("{}: {e}", file.display()))
}
