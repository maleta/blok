//! The only way to the network for a document the user allowed network for: a local HTTP proxy that tunnels
//! to the allowed origins and refuses everything else. Name lookups and connection hints for other hosts,
//! which a content policy does not stop, end here.

use std::io;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const MAX_REQUEST_HEAD: usize = 8 * 1024;

/// Keeps a document's proxy running; dropping it stops the proxy.
pub struct Running {
    pub port: u16,
    _stop: oneshot::Sender<()>,
}

/// Starts a proxy on a free loopback port for `origins`, each `https://host` or `https://host:port`.
///
/// # Errors
/// No loopback port can be bound.
pub fn start(origins: &[String]) -> io::Result<Running> {
    let allowed: Vec<(String, u16)> = origins.iter().filter_map(|o| target_of(o)).collect();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let (stop, mut stopped) = oneshot::channel::<()>();
    tauri::async_runtime::spawn(async move {
        let Ok(listener) = TcpListener::from_std(listener) else { return };
        loop {
            let client = tokio::select! {
                biased;
                _ = &mut stopped => return,
                accepted = listener.accept() => accepted,
            };
            if let Ok((client, _)) = client {
                let allowed = allowed.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = tunnel(client, &allowed).await;
                });
            }
        }
    });
    Ok(Running { port, _stop: stop })
}

/// Host and port of an `https` origin.
fn target_of(origin: &str) -> Option<(String, u16)> {
    let authority = origin.strip_prefix("https://")?;
    match authority.rsplit_once(':') {
        Some((host, port)) => Some((host.to_string(), port.parse().ok()?)),
        None => Some((authority.to_string(), 443)),
    }
}

/// Serves one `CONNECT host:port` request: a tunnel to an allowed origin, 403 for anything else.
async fn tunnel(mut client: TcpStream, allowed: &[(String, u16)]) -> io::Result<()> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= MAX_REQUEST_HEAD || client.read(&mut byte).await? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let mut request = head.lines().next().unwrap_or_default().split(' ');
    let target = match (request.next(), request.next()) {
        (Some("CONNECT"), Some(target)) => target.rsplit_once(':').and_then(|(host, port)| Some((host.to_ascii_lowercase(), port.parse::<u16>().ok()?))),
        _ => None,
    };
    let Some(target) = target.filter(|target| allowed.contains(target)) else {
        return client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n").await;
    };
    let Ok(mut origin) = TcpStream::connect((target.0.as_str(), target.1)).await else {
        return client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n").await;
    };
    client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await?;
    tokio::io::copy_bidirectional(&mut client, &mut origin).await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn ask(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.expect("proxy is listening");
        stream.write_all(request.as_bytes()).await.expect("proxy reads");
        let mut reply = vec![0u8; 256];
        let read = tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut reply)).await.expect("proxy answers").expect("proxy writes");
        if !reply[..read].starts_with(b"HTTP/1.1 200") {
            return String::from_utf8_lossy(&reply[..read]).into_owned();
        }
        stream.write_all(b"ping").await.expect("tunnel is open");
        let read = stream.read(&mut reply).await.expect("origin answers");
        format!("tunnel: {}", String::from_utf8_lossy(&reply[..read]))
    }

    #[test]
    fn tunnels_to_allowed_origins_only() {
        tauri::async_runtime::block_on(async {
            let origin = TcpListener::bind(("127.0.0.1", 0)).await.expect("loopback is free");
            let origin_port = origin.local_addr().expect("bound").port();
            tauri::async_runtime::spawn(async move {
                while let Ok((mut stream, _)) = origin.accept().await {
                    let mut buf = [0u8; 4];
                    if stream.read_exact(&mut buf).await.is_ok() {
                        let _ = stream.write_all(b"pong").await;
                    }
                }
            });
            let proxy = start(&[format!("https://localhost:{origin_port}"), "https://api.example.com".into()]).expect("loopback is free");

            assert_eq!(ask(proxy.port, &format!("CONNECT LocalHost:{origin_port} HTTP/1.1\r\nHost: x\r\n\r\n")).await, "tunnel: pong");
            assert!(ask(proxy.port, "CONNECT evil.example:443 HTTP/1.1\r\n\r\n").await.starts_with("HTTP/1.1 403"));
            assert!(ask(proxy.port, &format!("CONNECT localhost:{} HTTP/1.1\r\n\r\n", origin_port.wrapping_add(1))).await.starts_with("HTTP/1.1 403"));
            assert!(ask(proxy.port, &format!("CONNECT 127.0.0.1:{origin_port} HTTP/1.1\r\n\r\n")).await.starts_with("HTTP/1.1 403"));
            assert!(ask(proxy.port, "GET http://api.example.com/ HTTP/1.1\r\nHost: api.example.com\r\n\r\n").await.starts_with("HTTP/1.1 403"));

            let port = proxy.port;
            drop(proxy);
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err(), "a dropped proxy stops listening");
        });
    }

    #[test]
    fn origins_become_host_and_port() {
        assert_eq!(target_of("https://api.example.com"), Some(("api.example.com".into(), 443)));
        assert_eq!(target_of("https://api.example.com:8443"), Some(("api.example.com".into(), 8443)));
        assert_eq!(target_of("http://api.example.com"), None);
    }
}
