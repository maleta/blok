use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{ReadHalf, WriteHalf};

use crate::api::{self, codes, Hello, HelloResult};
use crate::transport::{self, ClientStream};
use crate::wire::{Lines, Request, Response};

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("Blok Player is not running ({0})")]
    Unavailable(std::io::Error),
    #[error("outside access is turned off; turn it on in Blok Player under File > Outside Access")]
    Off,
    #[error("{message}")]
    Rpc { code: String, message: String, details: Vec<String> },
    #[error("connection to Blok Player failed: {0}")]
    Io(#[from] std::io::Error),
}

impl ClientError {
    pub fn code(&self) -> &str {
        match self {
            Self::Unavailable(_) => codes::UNAVAILABLE,
            Self::Off => codes::OFF,
            Self::Rpc { code, .. } => code,
            Self::Io(_) => "IO",
        }
    }
}

/// A connection to the running player. Calls run one at a time.
pub struct Client {
    lines: Lines<ReadHalf<ClientStream>, WriteHalf<ClientStream>>,
    next_id: u64,
}

impl Client {
    /// Connects and introduces the client by `label`.
    ///
    /// # Errors
    /// `Unavailable` when no player serves the endpoint, `Off` when that is because the user keeps outside access off.
    pub async fn connect(label: &str) -> Result<Self, ClientError> {
        let stream = transport::connect().await.map_err(|err| if crate::settings::outside_access() { ClientError::Unavailable(err) } else { ClientError::Off })?;
        let (read, write) = tokio::io::split(stream);
        let mut client = Self { lines: Lines::new(read, write), next_id: 1 };
        let _: HelloResult = client.call(api::HELLO, &Hello { client: label.into() }).await?;
        Ok(client)
    }

    /// Like `connect`, but starts `player` in the background first when none is running.
    ///
    /// # Errors
    /// `Unavailable` when no player binary is known or it does not come up within 15 seconds, `Off` as for `connect`.
    pub async fn connect_or_start(label: &str, player: Option<&Path>) -> Result<Self, ClientError> {
        match Self::connect(label).await {
            Err(ClientError::Unavailable(_)) => {}
            other => return other,
        }
        let player = player.map(Path::to_path_buf).or_else(find_player).ok_or_else(|| {
            ClientError::Unavailable(std::io::Error::new(std::io::ErrorKind::NotFound, "Blok Player not found; set BLOK_PLAYER"))
        })?;
        spawn_detached(&player).map_err(ClientError::Unavailable)?;
        let mut last = None;
        for _ in 0..150 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            match Self::connect(label).await {
                Err(ClientError::Unavailable(err)) => last = Some(err),
                other => return other,
            }
        }
        Err(ClientError::Unavailable(last.unwrap_or_else(|| std::io::Error::other("player did not start"))))
    }

    /// # Errors
    /// `Rpc` with the player's error code, or `Io` when the connection breaks.
    pub async fn call<P: Serialize, R: DeserializeOwned>(&mut self, method: &str, params: &P) -> Result<R, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let params = serde_json::to_value(params).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        self.lines.send(&Request { jsonrpc: "2.0".into(), id, method: method.into(), params }).await?;
        let response: Response = self
            .lines
            .recv()
            .await?
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "player closed the connection"))?;
        if let Some(error) = response.error {
            let (code, details) = error.data.map(|d| (d.code, d.details)).unwrap_or_else(|| (error.code.to_string(), vec![]));
            return Err(ClientError::Rpc { code, message: error.message, details });
        }
        serde_json::from_value(response.result.unwrap_or_default()).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e).into())
    }
}

/// `BLOK_PLAYER`, then `blok-player` next to the current program, then the usual install location.
pub fn find_player() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "blok-player.exe" } else { "blok-player" };
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("BLOK_PLAYER") {
        candidates.push(path.into());
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        candidates.push(dir.join(exe));
    }
    if cfg!(target_os = "macos") {
        candidates.push("/Applications/Blok Player.app/Contents/MacOS/blok-player".into());
    } else if cfg!(windows) {
        for base in ["LOCALAPPDATA", "ProgramFiles"] {
            if let Some(dir) = std::env::var_os(base) {
                candidates.push(PathBuf::from(dir).join("Blok Player").join(exe));
            }
        }
    } else {
        candidates.push("/usr/bin/blok-player".into());
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Starts the player in background mode, outside this process group, so it outlives the client.
fn spawn_detached(player: &Path) -> std::io::Result<()> {
    let mut command = std::process::Command::new(player);
    command.arg("--background").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    command.spawn().map(drop)
}
