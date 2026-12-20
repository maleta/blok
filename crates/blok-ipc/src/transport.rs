use std::io;
#[cfg(unix)]
use std::path::PathBuf;

use crate::peer::Peer;

#[cfg(unix)]
pub type ServerStream = tokio::net::UnixStream;
#[cfg(windows)]
pub type ServerStream = tokio::net::windows::named_pipe::NamedPipeServer;

#[cfg(unix)]
pub(crate) type ClientStream = tokio::net::UnixStream;
#[cfg(windows)]
pub(crate) type ClientStream = tokio::net::windows::named_pipe::NamedPipeClient;

/// `BLOK_SOCKET` if set; otherwise `~/.blok/run/player.sock`, or `\\.\pipe\blok-player-<user>` on Windows.
pub fn endpoint() -> String {
    if let Ok(path) = std::env::var("BLOK_SOCKET") {
        return path;
    }
    #[cfg(unix)]
    {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        home.join(".blok").join("run").join("player.sock").to_string_lossy().into_owned()
    }
    #[cfg(windows)]
    {
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
        format!(r"\\.\pipe\blok-player-{user}")
    }
}

#[cfg(unix)]
pub(crate) async fn connect() -> io::Result<ClientStream> {
    tokio::net::UnixStream::connect(endpoint()).await
}

#[cfg(windows)]
pub(crate) async fn connect() -> io::Result<ClientStream> {
    use tokio::net::windows::named_pipe::ClientOptions;
    const ERROR_PIPE_BUSY: i32 = 231;
    let name = endpoint();
    for _ in 0..50 {
        match ClientOptions::new().open(&name) {
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
            Ok(pipe) => {
                use std::os::windows::io::AsRawHandle;
                crate::pipe_security::require_own_pipe(pipe.as_raw_handle())?;
                return Ok(pipe);
            }
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "player pipe stayed busy"))
}

/// The player's end of the channel. Only the current user can connect.
pub struct Listener {
    #[cfg(unix)]
    inner: tokio::net::UnixListener,
    #[cfg(windows)]
    next: tokio::net::windows::named_pipe::NamedPipeServer,
}

impl Listener {
    /// # Errors
    /// `AddrInUse` when another player already serves the endpoint.
    #[cfg(unix)]
    pub async fn bind() -> io::Result<Self> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let path = PathBuf::from(endpoint());
        if let Some(dir) = path.parent() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        if path.exists() {
            if tokio::net::UnixStream::connect(&path).await.is_ok() {
                return Err(io::Error::new(io::ErrorKind::AddrInUse, "another Blok Player is serving this socket"));
            }
            std::fs::remove_file(&path)?;
        }
        let inner = tokio::net::UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self { inner })
    }

    #[cfg(windows)]
    pub async fn bind() -> io::Result<Self> {
        Ok(Self { next: create_pipe(true)? })
    }

    /// Next client and who it is.
    #[cfg(unix)]
    pub async fn accept(&mut self) -> io::Result<(ServerStream, Peer)> {
        loop {
            let (stream, _) = self.inner.accept().await?;
            // A client that cannot be identified (another user, or gone before its credentials were read) is dropped.
            if let Ok(peer) = Peer::of_unix(&stream) {
                return Ok((stream, peer));
            }
        }
    }

    #[cfg(windows)]
    pub async fn accept(&mut self) -> io::Result<(ServerStream, Peer)> {
        self.next.connect().await?;
        let fresh = create_pipe(false)?;
        let stream = std::mem::replace(&mut self.next, fresh);
        let peer = Peer::of_pipe(&stream);
        Ok((stream, peer))
    }
}

/// A pipe instance only the current user can open; `first` fails when the name is already taken.
#[cfg(windows)]
fn create_pipe(first: bool) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    let security = crate::pipe_security::OwnerOnly::new()?;
    let mut attributes = security.attributes();
    let mut options = tokio::net::windows::named_pipe::ServerOptions::new();
    options.first_pipe_instance(first).reject_remote_clients(true);
    // SAFETY: `attributes` is a valid SECURITY_ATTRIBUTES whose descriptor lives until `security` drops, after the call.
    unsafe { options.create_with_security_attributes_raw(endpoint(), (&raw mut attributes).cast()) }
}
