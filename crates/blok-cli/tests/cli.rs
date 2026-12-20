use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use blok_core::BlokDocument;
use serde_json::{json, Value};

fn source(dir: &Path, blok_json: Value) {
    fs::create_dir_all(dir.join("app/assets")).unwrap();
    fs::create_dir_all(dir.join("schema")).unwrap();
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::write(dir.join("blok.json"), blok_json.to_string()).unwrap();
    fs::write(dir.join("app/index.html"), "<!doctype html><title>t</title>").unwrap();
    fs::write(dir.join("app/assets/app.js"), "console.log(1)").unwrap();
    fs::write(dir.join("app/.DS_Store"), "junk").unwrap();
    fs::write(dir.join("schema/todos.json"), r#"{"type":"object","required":["items"]}"#).unwrap();
    fs::write(dir.join("data/todos.json"), r#"{"items":[]}"#).unwrap();
}

fn blok(args: &[&str], stdin: Option<&str>) -> (bool, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_blok"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = stdin {
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into(), String::from_utf8_lossy(&out.stderr).into())
}

#[test]
fn pack_then_info() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    source(&src, json!({ "name": "Todos", "external": { "read": ["todos"] } }));
    let out = tmp.path().join("todos.blok");

    let (ok, _, err) = blok(&["pack", src.to_str().unwrap(), "-o", out.to_str().unwrap()], None);
    assert!(ok, "{err}");
    let doc = BlokDocument::open(&out).unwrap();
    assert_eq!(doc.manifest().name, "Todos");
    assert!(doc.app_file("assets/app.js").is_some());
    assert!(doc.app_file(".DS_Store").is_none());
    assert_eq!(doc.read("todos").unwrap().unwrap(), json!({ "items": [] }));

    let (ok, stdout, err) = blok(&["info", out.to_str().unwrap(), "--json"], None);
    assert!(ok, "{err}");
    let info: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(info["slices"][0]["name"], "storage");
    assert_eq!(info["slices"][1]["name"], "todos");
    assert_eq!(info["encrypted"], false);
}

#[test]
fn pack_with_password_encrypts_initial_data() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    source(&src, json!({ "name": "Secret" }));
    let out = tmp.path().join("secret.blok");

    let (ok, _, err) = blok(&["pack", src.to_str().unwrap(), "-o", out.to_str().unwrap(), "--encrypt", "required", "--password-stdin"], Some("hunter22\n"));
    assert!(ok, "{err}");
    let mut doc = BlokDocument::open(&out).unwrap();
    assert!(doc.locked());
    doc.unlock("hunter22").unwrap();
    assert_eq!(doc.read("todos").unwrap().unwrap(), json!({ "items": [] }));

    let (ok, stdout, err) = blok(&["read", out.to_str().unwrap(), "todos", "--password-stdin"], Some("hunter22\n"));
    assert!(ok, "{err}");
    assert_eq!(serde_json::from_str::<Value>(&stdout).unwrap(), json!({ "items": [] }));
    let (ok, _, err) = blok(&["read", out.to_str().unwrap(), "todos", "--password-stdin"], Some("wrong\n"));
    assert!(!ok);
    assert!(err.contains("wrong passphrase"), "{err}");
}

#[test]
fn pack_rejects_bad_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    source(&src, json!({ "name": "Bad", "external": { "read": ["missing"] } }));
    let (ok, _, err) = blok(&["pack", src.to_str().unwrap(), "-o", tmp.path().join("x.blok").to_str().unwrap()], None);
    assert!(!ok);
    assert!(err.contains("without a schema"), "{err}");

    fs::write(src.join("blok.json"), r#"{"name":"Bad"}"#).unwrap();
    fs::write(src.join("README.md"), "stray").unwrap();
    let (ok, _, err) = blok(&["pack", src.to_str().unwrap(), "-o", tmp.path().join("x.blok").to_str().unwrap()], None);
    assert!(!ok);
    assert!(err.contains("unexpected file"), "{err}");

    fs::remove_file(src.join("README.md")).unwrap();
    let (ok, _, err) = blok(&["pack", src.to_str().unwrap(), "-o", tmp.path().join("x.blok").to_str().unwrap(), "--encrypt", "off", "--password-stdin"], Some("pw\n"));
    assert!(!ok);
    assert!(err.contains("does not allow encryption"), "{err}");
}

#[test]
fn pack_a_plain_page_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let site = tmp.path().join("site");
    fs::create_dir_all(site.join("assets")).unwrap();
    fs::write(site.join("index.html"), "<!doctype html><title>My Notes</title>").unwrap();
    fs::write(site.join("assets/app.js"), "console.log(1)").unwrap();
    let out = tmp.path().join("notes.blok");

    let (ok, _, err) = blok(&["pack", site.to_str().unwrap(), "-o", out.to_str().unwrap()], None);
    assert!(ok, "{err}");
    assert!(!err.contains("network"), "{err}");
    let mut doc = BlokDocument::open(&out).unwrap();
    assert_eq!(doc.manifest().name, "My Notes");
    assert!(doc.manifest().permissions.network.is_empty());
    assert!(doc.app_file("assets/app.js").is_some());
    assert_eq!(doc.read("storage").unwrap(), None);
    doc.write("storage", json!({ "any": "value" })).unwrap();

    let (ok, _, err) = blok(&["pack", tmp.path().join("empty").to_str().unwrap(), "-o", out.to_str().unwrap()], None);
    assert!(!ok);
    fs::create_dir_all(tmp.path().join("empty")).unwrap();
    let (ok, _, err2) = blok(&["pack", tmp.path().join("empty").to_str().unwrap(), "-o", out.to_str().unwrap()], None);
    assert!(!ok, "{err}");
    assert!(err2.contains("neither an app/ folder nor index.html"), "{err2}");

    fs::write(site.join("main.html"), "<!doctype html><title>R&amp;D</title>").unwrap();
    fs::write(site.join("blok.json"), r#"{"entry":"main.html"}"#).unwrap();
    fs::create_dir_all(site.join("app")).unwrap();
    let (ok, _, err) = blok(&["pack", site.to_str().unwrap(), "-o", out.to_str().unwrap()], None);
    assert!(ok, "{err}");
    let doc = BlokDocument::open(&out).unwrap();
    assert_eq!((doc.manifest().name.as_str(), doc.manifest().entry.as_str()), ("R&D", "app/main.html"));
}

#[test]
fn pack_refuses_what_the_next_pack_or_the_player_would_choke_on() {
    let tmp = tempfile::tempdir().unwrap();
    let site = tmp.path().join("site");
    fs::create_dir_all(&site).unwrap();
    fs::write(site.join("index.html"), "<!doctype html><title>Site</title>").unwrap();

    let inside = Command::new(env!("CARGO_BIN_EXE_blok")).args(["pack", "."]).current_dir(&site).output().unwrap();
    assert!(!inside.status.success());
    assert!(String::from_utf8_lossy(&inside.stderr).contains("inside the source folder"));
    assert!(!site.join("site.blok").exists());

    fs::create_dir_all(site.join("data")).unwrap();
    fs::write(site.join("data/Notes.json"), "{}").unwrap();
    fs::create_dir_all(site.join("many")).unwrap();
    for i in 0..10_000 {
        fs::write(site.join(format!("many/{i}.txt")), "").unwrap();
    }
    let (ok, _, err) = blok(&["pack", site.to_str().unwrap(), "-o", tmp.path().join("x.blok").to_str().unwrap()], None);
    assert!(!ok);
    assert!(err.contains("more than 10000 files"), "{err}");
    assert!(!tmp.path().join("x.blok").exists());
}

#[test]
fn pack_names_the_output_and_generates_schemas() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    source(&src, json!({ "name": "Todos (Vue)" }));
    fs::write(src.join("data/settings.json"), r#"{"theme":"dark"}"#).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_blok")).args(["pack", src.to_str().unwrap()]).current_dir(tmp.path()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let doc = BlokDocument::open(&tmp.path().join("todos-vue.blok")).unwrap();
    assert_eq!(doc.slices(), ["settings", "storage", "todos"]);
    assert_eq!(doc.schema("storage").unwrap(), &json!({}));
    assert_eq!(doc.schema("settings").unwrap(), &json!({}));
    assert_eq!(doc.schema("todos").unwrap()["required"], json!(["items"]));

    fs::write(src.join("blok.json"), r#"{"name":"T","external":{"read":["settings"]}}"#).unwrap();
    let (ok, _, err) = blok(&["pack", src.to_str().unwrap(), "-o", tmp.path().join("x.blok").to_str().unwrap()], None);
    assert!(!ok);
    assert!(err.contains("needs a schema in schema/settings.json"), "{err}");
}

#[test]
fn network_is_a_pack_time_choice() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    source(&src, json!({ "name": "Net", "permissions": { "network": ["https://a.example"] } }));
    let out = tmp.path().join("net.blok");
    let args = ["pack", src.to_str().unwrap(), "-o", out.to_str().unwrap(), "--allow-network", "https://api.example.com", "--allow-network", "https://a.example"];

    let (ok, _, err) = blok(&args, None);
    assert!(ok, "{err}");
    assert!(err.contains("network: the page may ask to contact https://a.example, https://api.example.com"), "{err}");
    assert_eq!(BlokDocument::open(&out).unwrap().manifest().permissions.network, ["https://a.example", "https://api.example.com"]);

    let (ok, _, err) = blok(&["pack", src.to_str().unwrap(), "-o", out.to_str().unwrap(), "--allow-network", "http://plain.example"], None);
    assert!(!ok);
    assert!(err.contains("not an https origin"), "{err}");
}

#[test]
fn init_makes_a_folder_that_packs() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("Trip & plan");
    let (ok, _, err) = blok(&["init", dir.to_str().unwrap()], None);
    assert!(ok, "{err}");
    assert!(fs::read_to_string(dir.join("app/index.html")).unwrap().contains("<title>Trip &amp; plan</title>"));

    let out = tmp.path().join("trip.blok");
    let (ok, _, err) = blok(&["pack", dir.to_str().unwrap(), "-o", out.to_str().unwrap()], None);
    assert!(ok, "{err}");
    let doc = BlokDocument::open(&out).unwrap();
    assert_eq!(doc.manifest().name, "Trip & plan");
    assert_eq!(doc.slices(), ["storage"]);
    assert!(std::str::from_utf8(doc.app_file("index.html").unwrap()).unwrap().contains("localStorage"));

    let (ok, _, err) = blok(&["init", dir.to_str().unwrap()], None);
    assert!(!ok);
    assert!(err.contains("is not empty"), "{err}");
}

/// A stand-in player records the files it is asked to open.
#[cfg(unix)]
#[test]
fn dev_packs_and_opens_again_after_a_change() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    source(&src, json!({ "name": "Dev" }));
    let log = tmp.path().join("opened.log");
    let player = tmp.path().join("player.sh");
    fs::write(&player, format!("#!/bin/sh\necho \"$1\" >> '{}'\n", log.display())).unwrap();
    fs::set_permissions(&player, fs::Permissions::from_mode(0o755)).unwrap();
    let out = tmp.path().join("dev.blok");

    let mut dev = Command::new(env!("CARGO_BIN_EXE_blok"))
        .args(["dev", src.to_str().unwrap(), "-o", out.to_str().unwrap()])
        .env("BLOK_PLAYER", &player)
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let opened = |times: usize| {
        for _ in 0..100 {
            if fs::read_to_string(&log).is_ok_and(|l| l.lines().count() >= times) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    };
    let first = opened(1);
    let id = first.then(|| BlokDocument::open(&out).unwrap().manifest().id.clone());
    fs::write(src.join("data/todos.json"), r#"{"items":[{"title":"changed"}]}"#).unwrap();
    let second = opened(2);
    dev.kill().unwrap();
    dev.wait().unwrap();

    assert!(first && second, "the player was not started for every pack");
    let doc = BlokDocument::open(&out).unwrap();
    assert_eq!(doc.read("todos").unwrap().unwrap()["items"][0]["title"], "changed");
    assert_eq!(Some(doc.manifest().id.clone()), id, "the id stays the same across packs");
    assert_eq!(fs::read_to_string(&log).unwrap().lines().next(), out.to_str());
}

#[test]
fn a_sealed_document_with_a_changed_page_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    source(&src, json!({ "name": "Sealed" }));
    let out = tmp.path().join("sealed.blok");
    let (ok, _, err) = blok(&["pack", src.to_str().unwrap(), "-o", out.to_str().unwrap(), "--encrypt", "required", "--password-stdin"], Some("hunter22\n"));
    assert!(ok, "{err}");

    let mut entries = blok_core::read_container(&fs::read(&out).unwrap()).unwrap();
    assert!(entries.contains_key(blok_core::SEAL_ENTRY));
    entries.insert("app/assets/app.js".into(), b"steal()".to_vec());
    let stored = entries.keys().filter(|name| name.starts_with("data/")).cloned().collect();
    fs::write(&out, blok_core::write_container(&entries, &stored).unwrap()).unwrap();

    let (ok, _, err) = blok(&["read", out.to_str().unwrap(), "todos", "--password-stdin"], Some("hunter22\n"));
    assert!(!ok);
    assert!(err.contains("was changed after Blok Player last saved it"), "{err}");
    let (ok, _, err) = blok(&["read", out.to_str().unwrap(), "todos", "--password-stdin"], Some("wrong\n"));
    assert!(!ok);
    assert!(err.contains("wrong passphrase"), "{err}");
}

/// The fixture was packed by blok 0.1.0, before seals.
#[test]
fn a_document_from_before_seals_is_refused_until_blok_seal() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("old.blok");
    fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/unsealed-0.1.0.blok"), &file).unwrap();
    let file = file.to_str().unwrap();

    let (ok, _, err) = blok(&["read", file, "notes", "--password-stdin"], Some("old passphrase\n"));
    assert!(!ok);
    assert!(err.contains("blok seal"), "{err}");

    let (ok, _, err) = blok(&["seal", file, "--password-stdin", "--yes"], Some("not it\n"));
    assert!(!ok);
    assert!(err.contains("wrong passphrase"), "{err}");
    let (ok, _, err) = blok(&["seal", file, "--password-stdin"], Some("old passphrase\n"));
    assert!(!ok, "sealing needs a confirmation");
    assert!(err.contains("If you sealed this document before, stop") && err.contains("not sealed"), "{err}");
    let (ok, _, err) = blok(&["seal", file, "--password-stdin", "--yes"], Some("old passphrase\n"));
    assert!(ok, "{err}");
    assert!(err.contains("sealed "), "{err}");

    let (ok, stdout, err) = blok(&["read", file, "notes", "--password-stdin"], Some("old passphrase\n"));
    assert!(ok, "{err}");
    assert_eq!(serde_json::from_str::<Value>(&stdout).unwrap(), json!({ "text": "kept" }));
    let (ok, _, err) = blok(&["seal", file, "--password-stdin"], Some("old passphrase\n"));
    assert!(ok, "{err}");
    assert!(err.contains("is sealed already"), "{err}");
}
