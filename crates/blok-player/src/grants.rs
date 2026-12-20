use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long an approval lasts. There is no "forever".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifetime {
    Once,
    UntilClose,
    For(Duration),
}

impl Lifetime {
    /// The values the approval prompt sends: `once`, `close`, `15m`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "once" => Some(Self::Once),
            "close" => Some(Self::UntilClose),
            "15m" => Some(Self::For(Duration::from_secs(15 * 60))),
            _ => None,
        }
    }
}

/// Permission for one outside client to read, or read and change, one slice of one document.
#[derive(Debug, Clone)]
pub struct Grant {
    pub token: String,
    pub connection: u64,
    pub exe: Option<PathBuf>,
    pub client: String,
    pub path: PathBuf,
    pub slice: String,
    pub write: bool,
    /// `None` until the document closes.
    pub expires: Option<Instant>,
}

/// Who asks: grants follow the connection, or a token presented by the same program on a new connection.
pub struct Caller<'a> {
    pub connection: u64,
    pub exe: Option<&'a Path>,
    pub token: Option<&'a str>,
}

impl Grant {
    fn covers(&self, caller: &Caller<'_>, path: &Path, slice: &str, write: bool) -> bool {
        let same_caller = self.connection == caller.connection
            || (caller.token == Some(self.token.as_str()) && caller.exe.is_some() && caller.exe == self.exe.as_deref());
        same_caller && self.path == path && self.slice == slice && (self.write || !write)
    }
}

#[derive(Default)]
pub struct Grants(Mutex<Vec<Grant>>);

impl Grants {
    /// Token of a live grant that covers the request.
    pub fn find(&self, caller: &Caller<'_>, path: &Path, slice: &str, write: bool) -> Option<String> {
        self.live().iter().find(|g| g.covers(caller, path, slice, write)).map(|g| g.token.clone())
    }

    /// Records an approval and returns its token. A `Once` approval covers only the request that asked for it.
    pub fn add(&self, caller: &Caller<'_>, client: &str, path: &Path, slice: &str, write: bool, lifetime: Lifetime) -> String {
        let token = uuid::Uuid::new_v4().simple().to_string();
        let expires = match lifetime {
            Lifetime::Once => return token,
            Lifetime::UntilClose => None,
            Lifetime::For(duration) => Some(Instant::now() + duration),
        };
        self.live().push(Grant {
            token: token.clone(),
            connection: caller.connection,
            exe: caller.exe.map(Path::to_path_buf),
            client: client.to_string(),
            path: path.to_path_buf(),
            slice: slice.to_string(),
            write,
            expires,
        });
        token
    }

    /// True when this connection was given access to any slice of the document.
    pub fn held_by(&self, connection: u64, path: &Path) -> bool {
        self.live().iter().any(|g| g.connection == connection && g.path == path)
    }

    pub fn any_on(&self, path: &Path) -> bool {
        self.live().iter().any(|g| g.path == path)
    }

    pub fn revoke(&self, token: &str) -> bool {
        let mut grants = self.live();
        let before = grants.len();
        grants.retain(|g| g.token != token);
        grants.len() != before
    }

    /// Ends every grant on a document, when it closes or is locked.
    pub fn revoke_path(&self, path: &Path) {
        self.live().retain(|g| g.path != path);
    }

    pub fn revoke_all(&self) {
        self.live().clear();
    }

    pub fn list(&self) -> Vec<Grant> {
        self.live().clone()
    }

    fn live(&self) -> std::sync::MutexGuard<'_, Vec<Grant>> {
        let mut grants = self.0.lock().expect("grants lock poisoned");
        let now = Instant::now();
        grants.retain(|g| g.expires.is_none_or(|t| t > now));
        grants
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "/docs/todos.blok";

    fn caller<'a>(connection: u64, exe: &'a str, token: Option<&'a str>) -> Caller<'a> {
        Caller { connection, exe: Some(Path::new(exe)), token }
    }

    #[test]
    fn a_grant_covers_its_connection_and_scope_only() {
        let grants = Grants::default();
        let me = caller(1, "/usr/bin/blok", None);
        grants.add(&me, "Claude", Path::new(DOC), "todos", false, Lifetime::UntilClose);
        assert!(grants.find(&me, Path::new(DOC), "todos", false).is_some());
        assert!(grants.find(&me, Path::new(DOC), "todos", true).is_none(), "read does not allow write");
        assert!(grants.find(&me, Path::new(DOC), "notes", false).is_none());
        assert!(grants.find(&me, Path::new("/docs/other.blok"), "todos", false).is_none());
        assert!(grants.find(&caller(2, "/usr/bin/blok", None), Path::new(DOC), "todos", false).is_none());
    }

    #[test]
    fn write_implies_read_and_tokens_work_only_for_the_same_program() {
        let grants = Grants::default();
        let token = grants.add(&caller(1, "/usr/bin/blok", None), "Claude", Path::new(DOC), "todos", true, Lifetime::UntilClose);
        assert!(grants.find(&caller(1, "/usr/bin/blok", None), Path::new(DOC), "todos", false).is_some());
        assert!(grants.find(&caller(2, "/usr/bin/blok", Some(&token)), Path::new(DOC), "todos", true).is_some());
        assert!(grants.find(&caller(3, "/tmp/evil", Some(&token)), Path::new(DOC), "todos", false).is_none());
        assert!(grants.find(&caller(4, "/usr/bin/blok", Some("guess")), Path::new(DOC), "todos", false).is_none());
    }

    #[test]
    fn once_is_not_kept_and_timed_grants_expire() {
        let grants = Grants::default();
        let me = caller(1, "/usr/bin/blok", None);
        grants.add(&me, "Claude", Path::new(DOC), "todos", false, Lifetime::Once);
        assert!(grants.find(&me, Path::new(DOC), "todos", false).is_none());

        grants.add(&me, "Claude", Path::new(DOC), "todos", false, Lifetime::For(Duration::from_millis(20)));
        assert!(grants.find(&me, Path::new(DOC), "todos", false).is_some());
        std::thread::sleep(Duration::from_millis(40));
        assert!(grants.find(&me, Path::new(DOC), "todos", false).is_none());
        assert!(grants.list().is_empty());
    }

    #[test]
    fn revoking() {
        let grants = Grants::default();
        let me = caller(1, "/usr/bin/blok", None);
        let token = grants.add(&me, "Claude", Path::new(DOC), "todos", false, Lifetime::UntilClose);
        grants.add(&me, "Claude", Path::new("/docs/b.blok"), "todos", false, Lifetime::UntilClose);
        assert!(grants.revoke(&token));
        assert!(!grants.revoke(&token));
        grants.revoke_path(Path::new("/docs/b.blok"));
        assert!(grants.list().is_empty());
        assert_eq!(Lifetime::parse("15m"), Some(Lifetime::For(Duration::from_secs(900))));
        assert_eq!(Lifetime::parse("forever"), None);
    }
}
