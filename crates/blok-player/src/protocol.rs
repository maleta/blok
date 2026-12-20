use std::borrow::Cow;

use tauri::http::{Request, Response, StatusCode};
use tauri::{Manager, Runtime, UriSchemeContext};

use crate::documents::{OpenDoc, Player, STORAGE_SLICE};

pub const SCHEME: &str = "blok";

/// Document origins are `blok://<key>.localhost` (`http://blok.<key>.localhost` on Windows), one per open window.
/// Path, on the document's origin, where the page API reads the storage that backs `localStorage`.
const STORAGE_PATH: &str = "__blok/storage";

pub fn host_for(key: &str) -> String {
    format!("{key}.localhost")
}

/// Address a document opens at. An `index.html` opens at its folder, `/` by default, because that is where
/// history routers start.
pub fn entry_url(key: &str, entry: &str) -> String {
    let path = entry.strip_prefix("app/").unwrap_or(entry);
    let path = path.strip_suffix("index.html").filter(|folder| folder.is_empty() || folder.ends_with('/')).unwrap_or(path);
    format!("{SCHEME}://{}/{path}", host_for(key))
}

/// True for URLs inside the document's own origin. The `http://blok.<key>.localhost` form exists only on
/// Windows; elsewhere it is a real loopback address, which a document must not reach.
pub fn is_own_url(url: &tauri::Url, key: &str) -> bool {
    let host = host_for(key);
    match url.scheme() {
        SCHEME => url.host_str() == Some(host.as_str()),
        "http" if cfg!(windows) => url.port().is_none() && url.host_str() == Some(format!("{SCHEME}.{host}").as_str()),
        _ => false,
    }
}

/// Serves files under `app/` of the document that owns the requesting window, and its storage. Nothing else
/// is reachable.
pub fn handle<R: Runtime>(ctx: UriSchemeContext<'_, R>, request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let player = ctx.app_handle().state::<Player>();
    let Some(open) = player.get(ctx.webview_label()) else {
        return status(StatusCode::FORBIDDEN);
    };
    let open = open.lock().expect("document lock poisoned");
    let host = request.uri().host().unwrap_or_default();
    if host != host_for(&open.key) && host != format!("{SCHEME}.{}", host_for(&open.key)) {
        return status(StatusCode::FORBIDDEN);
    }
    let path = percent_decode(request.uri().path().trim_start_matches('/'));
    if path == STORAGE_PATH {
        return storage(&open);
    }
    let path = if path.is_empty() || path.ends_with('/') { format!("{path}index.html") } else { path };
    let Some(bytes) = open.doc.app_file(&path) else {
        return status(StatusCode::NOT_FOUND);
    };
    let mime = mime_guess::from_path(&path).first_or_octet_stream();
    Response::builder()
        .header("Content-Type", mime.essence_str())
        .header("Content-Security-Policy", csp(&open.network))
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .header("Referrer-Policy", "no-referrer")
        .body(Cow::Owned(bytes.to_vec()))
        .expect("static headers are valid")
}

/// The storage slice as `{ version, items }`. 404 for a document without one, 500 when it cannot be read.
fn storage(open: &OpenDoc) -> Response<Cow<'static, [u8]>> {
    if !open.doc.slices().iter().any(|slice| slice == STORAGE_SLICE) {
        return status(StatusCode::NOT_FOUND);
    }
    let Ok(value) = open.doc.read(STORAGE_SLICE) else {
        return status(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let items = value.filter(|value| value.is_object()).unwrap_or_else(|| serde_json::json!({}));
    let body = serde_json::json!({ "version": open.storage_version, "items": items }).to_string();
    Response::builder()
        .header("Content-Type", "application/json")
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .body(Cow::Owned(body.into_bytes()))
        .expect("static headers are valid")
}

/// Same-origin content only; `ipc:` and `http://ipc.localhost` carry the Tauri bridge. Allowed network origins are appended.
fn csp(network: &[String]) -> String {
    let extra = network.join(" ");
    format!(
        "default-src 'self' {extra}; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: blob: {extra}; font-src 'self' data:; media-src 'self' blob: {extra}; \
         connect-src 'self' ipc: http://ipc.localhost {extra}; object-src 'none'; frame-src 'none'; \
         worker-src 'self' blob:; base-uri 'none'; form-action 'none'"
    )
}

fn status(code: StatusCode) -> Response<Cow<'static, [u8]>> {
    Response::builder().status(code).body(Cow::Borrowed(&[][..])).expect("status-only response is valid")
}

fn percent_decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_url_is_the_document_origin_only() {
        let key = "abc123";
        assert!(is_own_url(&"blok://abc123.localhost/index.html".parse().unwrap(), key));
        assert_eq!(is_own_url(&"http://blok.abc123.localhost/x".parse().unwrap(), key), cfg!(windows));
        assert!(!is_own_url(&"http://blok.abc123.localhost:8080/x".parse().unwrap(), key));
        assert!(!is_own_url(&"https://blok.abc123.localhost/x".parse().unwrap(), key));
        assert!(!is_own_url(&"blok://other.localhost/".parse().unwrap(), key));
        assert!(!is_own_url(&"https://evil.example/".parse().unwrap(), key));
    }

    #[test]
    fn an_index_page_opens_at_its_folder() {
        assert_eq!(entry_url("abc123", "app/index.html"), "blok://abc123.localhost/");
        assert_eq!(entry_url("abc123", "app/tour/index.html"), "blok://abc123.localhost/tour/");
        assert_eq!(entry_url("abc123", "app/start.html"), "blok://abc123.localhost/start.html");
        assert_eq!(entry_url("abc123", "app/myindex.html"), "blok://abc123.localhost/myindex.html");
    }

    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(percent_decode("a%20b.html"), "a b.html");
        assert_eq!(percent_decode("bad%2"), "bad%2");
        assert_eq!(percent_decode("x%zz"), "x%zz");
    }
}
