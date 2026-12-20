use blok_ipc::api::{self, codes, HelloResult};
use blok_ipc::{settings, Client, ClientError, Lines, Listener, Request, Response, RpcError};
use serde_json::{json, Value};

/// One test: the endpoint and the settings file come from process-wide environment variables.
#[tokio::test]
async fn client_and_listener_talk_and_identify_the_peer() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("BLOK_SETTINGS", dir.path().join("nested").join("settings.json"));
    #[cfg(unix)]
    let endpoint = dir.path().join("player.sock").to_string_lossy().into_owned();
    #[cfg(windows)]
    let endpoint = format!(r"\\.\pipe\blok-test-{}", std::process::id());
    std::env::set_var("BLOK_SOCKET", &endpoint);

    assert!(!settings::outside_access());
    assert!(matches!(Client::connect("test").await, Err(ClientError::Off)));
    std::fs::create_dir_all(dir.path().join("nested")).unwrap();
    std::fs::write(settings::settings_path(), r#"{"theme":"dark"}"#).unwrap();
    settings::set_outside_access(true).unwrap();
    assert!(settings::outside_access());
    assert!(std::fs::read_to_string(settings::settings_path()).unwrap().contains("theme"));
    assert!(matches!(Client::connect("test").await, Err(ClientError::Unavailable(_))));

    let mut listener = Listener::bind().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&endpoint).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(Listener::bind().await.err().unwrap().kind(), std::io::ErrorKind::AddrInUse);
    }

    // Serves connections until one that sent requests ends; the AddrInUse probe above is an empty connection.
    let server = tokio::spawn(async move {
        loop {
            let (stream, peer) = listener.accept().await.unwrap();
            let (read, write) = tokio::io::split(stream);
            let mut lines = Lines::new(read, write);
            let mut seen = Vec::new();
            while let Some(request) = lines.recv::<Request>().await.unwrap() {
                seen.push(request.method.clone());
                let response = match request.method.as_str() {
                    api::HELLO => Response::ok(request.id, json!({ "player": "test" })),
                    api::READ_SLICE => Response::err(request.id, RpcError::app(codes::DENIED, "the user denied access", vec![])),
                    other => Response::err(request.id, RpcError::method_not_found(other)),
                };
                lines.send(&response).await.unwrap();
            }
            if !seen.is_empty() {
                return (peer, seen);
            }
        }
    });

    let mut client = Client::connect("test").await.unwrap();
    let err = client.call::<_, Value>(api::READ_SLICE, &json!({ "path": "/x.blok", "slice": "todos" })).await.unwrap_err();
    assert_eq!(err.code(), codes::DENIED);
    let err = client.call::<_, HelloResult>("nope", &json!({})).await.unwrap_err();
    assert_eq!(err.code(), "-32601");
    drop(client);

    let (peer, seen) = server.await.unwrap();
    assert_eq!(seen, vec![api::HELLO, api::READ_SLICE, "nope"]);
    assert_eq!(peer.pid, Some(std::process::id()));
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    assert_eq!(peer.exe.unwrap().canonicalize().unwrap(), std::env::current_exe().unwrap().canonicalize().unwrap());
}
