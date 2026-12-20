//! The local channel between Blok Player and outside clients (the `blok` CLI, `blok mcp`):
//! newline-delimited JSON-RPC 2.0 over a per-user socket, a Unix domain socket or a named pipe on Windows.

pub mod api;
mod client;
mod peer;
#[cfg(windows)]
mod pipe_security;
pub mod settings;
mod transport;
mod wire;

pub use client::{find_player, Client, ClientError};
pub use peer::Peer;
pub use transport::{endpoint, Listener, ServerStream};
pub use wire::{ErrorData, Lines, Request, Response, RpcError};
