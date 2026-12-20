//! `blok mcp`: an MCP server on stdio that reaches documents through the running Blok Player.

use std::path::PathBuf;
use std::sync::Arc;

use blok_ipc::api::{self, DocumentInfo, PathParams, ReadParams, SliceValue, WriteParams};
use blok_ipc::{Client, ClientError};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, InitializeResult, ServerCapabilities};
use rmcp::{schemars, tool, tool_handler, tool_router, ErrorData, ServerHandler, ServiceExt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

const CLIENT_LABEL: &str = "Assistant (blok mcp)";

const INSTRUCTIONS: &str = "A .blok file is a document that carries its own app and its data. The data is split into slices; \
each exposed slice has a JSON Schema. Use describe_document to learn the shape before writing. Every read or write needs the \
user's approval in Blok Player, which may take a moment. Writes are RFC 6902 JSON Patch operations; add a `test` operation \
when the change depends on the current value. Paths are file paths of .blok documents.";

#[derive(Clone)]
pub struct BlokMcp {
    client: Arc<Mutex<Option<Client>>>,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct PathArgs {
    /// Path of the .blok file.
    path: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SliceArgs {
    /// Path of the .blok file.
    path: String,
    /// Slice name, as listed by describe_document.
    slice: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct WriteArgs {
    /// Path of the .blok file.
    path: String,
    /// Slice name, as listed by describe_document.
    slice: String,
    /// RFC 6902 operations, e.g. [{"op": "replace", "path": "/items/0/done", "value": true}].
    patch: Vec<Value>,
}

#[tool_router]
impl BlokMcp {
    pub fn new() -> Self {
        Self { client: Arc::new(Mutex::new(None)), tool_router: Self::tool_router() }
    }

    #[tool(description = "List the .blok documents open in Blok Player, with the slices each one lets outside programs read and write.")]
    async fn list_documents(&self) -> Result<CallToolResult, ErrorData> {
        reply(self.call::<_, Vec<DocumentInfo>>(api::LIST_DOCUMENTS, &serde_json::json!({})).await)
    }

    #[tool(description = "Show a .blok document's name and, for each slice it exposes, whether it can be written and its JSON Schema. No approval needed.")]
    async fn describe_document(&self, Parameters(args): Parameters<PathArgs>) -> Result<CallToolResult, ErrorData> {
        reply(self.call::<_, api::Description>(api::DESCRIBE, &PathParams { path: absolute(&args.path) }).await)
    }

    #[tool(description = "Read one slice of a .blok document as JSON. The user approves access in Blok Player.")]
    async fn read_slice(&self, Parameters(args): Parameters<SliceArgs>) -> Result<CallToolResult, ErrorData> {
        let params = ReadParams { path: absolute(&args.path), slice: args.slice, token: None };
        reply(self.call::<_, SliceValue>(api::READ_SLICE, &params).await.map(|v| v.value))
    }

    #[tool(description = "Change one slice of a .blok document with RFC 6902 JSON Patch operations. The result is validated against \
                          the slice's schema and saved; a document that is open with this slice as its storage loads again. The user approves access in Blok Player. \
                          Returns the new value.")]
    async fn write_slice(&self, Parameters(args): Parameters<WriteArgs>) -> Result<CallToolResult, ErrorData> {
        let params = WriteParams { path: absolute(&args.path), slice: args.slice, patch: Value::Array(args.patch), token: None };
        reply(self.call::<_, SliceValue>(api::WRITE_SLICE, &params).await.map(|v| v.value))
    }

    /// Keeps one connection, so grants last for the session; reconnects (starting the player if needed) after a break.
    async fn call<P: Serialize, R: DeserializeOwned>(&self, method: &str, params: &P) -> Result<R, ClientError> {
        let mut client = self.client.lock().await;
        for attempt in 0..2 {
            if client.is_none() {
                *client = Some(Client::connect_or_start(CLIENT_LABEL, None).await?);
            }
            match client.as_mut().expect("connected above").call(method, params).await {
                Err(ClientError::Io(_)) if attempt == 0 => *client = None,
                other => return other,
            }
        }
        unreachable!("the second attempt returns")
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for BlokMcp {
    fn get_info(&self) -> InitializeResult {
        let mut info = InitializeResult::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(INSTRUCTIONS);
        info.server_info = Implementation::new("blok", env!("CARGO_PKG_VERSION"));
        info
    }
}

/// Errors go back as tool results, so the assistant can read why and act on it.
fn reply<T: Serialize>(result: Result<T, ClientError>) -> Result<CallToolResult, ErrorData> {
    match result {
        Ok(value) => Ok(CallToolResult::success(vec![ContentBlock::json(value)?])),
        Err(err) => {
            let mut text = format!("{}: {err}", err.code());
            if let ClientError::Rpc { details, .. } = &err {
                for detail in details {
                    text.push_str(&format!("\n- {detail}"));
                }
            }
            Ok(CallToolResult::error(vec![ContentBlock::text(text)]))
        }
    }
}

fn absolute(path: &str) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path))
}

/// Serves MCP on stdin and stdout until the client disconnects.
pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let service = BlokMcp::new().serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}
