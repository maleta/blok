use std::collections::BTreeSet;
use std::io::{Cursor, Read};

use blok_core::{
    has_blok_signature, read_container, write_container, BlokDocument, BlokError, Entries, ScryptParams, KEYS_ENTRY,
};
use serde_json::{json, Value};

const DOC_ID: &str = "0b5f5e4c-6a43-4c2e-9d55-1a2b3c4d5e6f";
const FAST: ScryptParams = ScryptParams { log_n: 14, r: 8, p: 1 };

fn manifest(overrides: Value) -> Value {
    let mut m = json!({
        "formatVersion": 0,
        "id": DOC_ID,
        "name": "Todos",
        "entry": "app/index.html",
        "encryption": "optional",
        "external": { "read": ["todos"], "write": ["todos"] }
    });
    m.as_object_mut().unwrap().extend(overrides.as_object().unwrap().clone());
    m
}

fn todo_schema() -> Value {
    json!({
        "type": "object",
        "required": ["items"],
        "additionalProperties": false,
        "properties": {
            "items": { "type": "array", "items": {
                "type": "object",
                "required": ["id", "title", "done"],
                "properties": { "id": { "type": "string" }, "title": { "type": "string" }, "done": { "type": "boolean" } }
            } }
        }
    })
}

fn entries(manifest_overrides: Value) -> Entries {
    let mut e = Entries::new();
    e.insert("META-INF/manifest.json".into(), manifest(manifest_overrides).to_string().into_bytes());
    e.insert("META-INF/schema/todos.json".into(), todo_schema().to_string().into_bytes());
    e.insert("META-INF/schema/ui.json".into(), br#"{"type":"object"}"#.to_vec());
    e.insert("app/index.html".into(), b"<!doctype html><title>Todos</title>".to_vec());
    e.insert("data/todos.json".into(), json!({ "items": [{ "id": "1", "title": "Write spec", "done": false }] }).to_string().into_bytes());
    e
}

fn doc() -> BlokDocument {
    BlokDocument::from_entries(entries(json!({}))).unwrap()
}

fn code(err: BlokError) -> &'static str {
    err.code()
}

fn reopen(doc: &BlokDocument) -> BlokDocument {
    BlokDocument::from_bytes(&doc.to_bytes(true).unwrap()).unwrap()
}

/// Rewrites every occurrence of `from` in the archive bytes. Names are not covered by the CRC, so this yields
/// archives the zip writer refuses to produce (duplicates, traversal).
fn rename_in_archive(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut out = bytes.to_vec();
    let mut i = 0;
    while let Some(pos) = out[i..].windows(from.len()).position(|w| w == from.as_bytes()) {
        out[i + pos..i + pos + to.len()].copy_from_slice(to.as_bytes());
        i += pos + to.len();
    }
    out
}

#[test]
fn roundtrip_keeps_app_and_data() {
    let d = reopen(&doc());
    assert_eq!(d.manifest().name, "Todos");
    assert_eq!(d.slices(), vec!["todos", "ui"]);
    assert_eq!(d.app_file("index.html").unwrap(), b"<!doctype html><title>Todos</title>");
    assert_eq!(d.read("todos").unwrap().unwrap()["items"][0]["title"], "Write spec");
    assert_eq!(d.read("ui").unwrap(), None);
    assert!(!d.encrypted() && !d.locked());
}

#[test]
fn first_entry_is_stored_mimetype_without_extra_field() {
    let bytes = doc().to_bytes(true).unwrap();
    assert!(has_blok_signature(&bytes));
    assert_eq!(&bytes[30..38], b"mimetype");
    assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]), 0, "extra field length");
    assert_eq!(&bytes[38..60], b"application/x-blok+zip");
}

#[test]
fn rejects_plain_zip_and_unsafe_archives() {
    let mut plain = zip::ZipWriter::new(Cursor::new(Vec::new()));
    plain.start_file("hello.txt", zip::write::SimpleFileOptions::default()).unwrap();
    let plain = plain.finish().unwrap().into_inner();
    assert_eq!(code(BlokDocument::from_bytes(&plain).err().unwrap()), "INVALID_CONTAINER");

    let mut e = entries(json!({}));
    e.insert("app/aa.txt".into(), b"a".to_vec());
    e.insert("app/bb.txt".into(), b"b".to_vec());
    let bytes = write_container(&e, &BTreeSet::new()).unwrap();

    let dup = rename_in_archive(&bytes, "app/bb.txt", "app/aa.txt");
    let err = read_container(&dup).unwrap_err();
    assert!(err.to_string().contains("duplicate file names"), "{err}");

    let traversal = rename_in_archive(&bytes, "app/bb.txt", "../bbb.txt");
    let err = read_container(&traversal).unwrap_err();
    assert!(err.to_string().contains("unsafe"), "{err}");
}

#[test]
fn manifest_problems_are_reported() {
    let err = BlokDocument::from_entries(entries(json!({ "formatVersion": 7 }))).err().unwrap();
    assert_eq!(code(err), "UNSUPPORTED_FORMAT");

    let err = BlokDocument::from_entries(entries(json!({ "id": "NOT-A-UUID", "external": { "read": [], "write": ["todos"] } }))).err().unwrap();
    assert_eq!(err.code(), "INVALID_MANIFEST");
    assert_eq!(err.details().len(), 2, "{:?}", err.details());

    let err = BlokDocument::from_entries(entries(json!({ "entry": "app/missing.html" }))).err().unwrap();
    assert_eq!(code(err), "INVALID_MANIFEST");
}

#[test]
fn data_needs_a_schema_and_must_match_it() {
    let mut e = entries(json!({}));
    e.insert("data/orphan.json".into(), b"{}".to_vec());
    assert_eq!(code(BlokDocument::from_entries(e).err().unwrap()), "INVALID_CONTAINER");

    let mut e = entries(json!({}));
    e.insert("data/todos.json".into(), br#"{"items":"nope"}"#.to_vec());
    assert_eq!(code(BlokDocument::from_entries(e).err().unwrap()), "INVALID_DATA");

    let mut d = doc();
    let err = d.write("todos", json!({ "items": [{ "id": 1 }] })).unwrap_err();
    assert_eq!(err.code(), "INVALID_DATA");
    assert!(err.details().len() >= 2, "{:?}", err.details());
    assert_eq!(code(d.write("nope", json!({})).unwrap_err()), "UNKNOWN_SLICE");
}

#[test]
fn patch_applies_atomically() {
    let mut d = doc();
    let ops: blok_core::Patch = serde_json::from_value(json!([
        { "op": "test", "path": "/items/0/done", "value": false },
        { "op": "replace", "path": "/items/0/done", "value": true },
        { "op": "add", "path": "/items/-", "value": { "id": "2", "title": "Ship", "done": false } }
    ]))
    .unwrap();
    let next = d.patch("todos", &ops).unwrap();
    assert_eq!(next["items"][1]["title"], "Ship");
    assert!(d.has_unsaved_changes());

    let failing: blok_core::Patch = serde_json::from_value(json!([
        { "op": "remove", "path": "/items/0" },
        { "op": "test", "path": "/items/0/title", "value": "nope" }
    ]))
    .unwrap();
    assert_eq!(code(d.patch("todos", &failing).unwrap_err()), "PATCH_FAILED");
    assert_eq!(d.read("todos").unwrap().unwrap(), next);

    let breaks_schema: blok_core::Patch = serde_json::from_value(json!([{ "op": "add", "path": "/extra", "value": 1 }])).unwrap();
    assert_eq!(code(d.patch("todos", &breaks_schema).unwrap_err()), "INVALID_DATA");

    d.discard("todos");
    assert_eq!(d.read("todos").unwrap().unwrap()["items"].as_array().unwrap().len(), 1);
    assert!(!d.has_unsaved_changes());
}

#[test]
fn encryption_lock_unlock_and_rewrap() {
    let mut d = doc();
    d.set_passphrase("correct horse", FAST).unwrap();
    let bytes = d.to_bytes(false).unwrap();

    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut entry = archive.by_name("data/todos.json").unwrap();
    assert_eq!(entry.compression(), zip::CompressionMethod::Stored);
    let mut raw = Vec::new();
    entry.read_to_end(&mut raw).unwrap();
    drop(entry);
    assert!(!raw.windows(10).any(|w| w == b"Write spec"), "plaintext leaked");
    assert!(archive.by_name(KEYS_ENTRY).is_ok());

    let mut e = BlokDocument::from_bytes(&bytes).unwrap();
    assert!(e.encrypted() && e.locked());
    assert_eq!(e.schema("todos").unwrap()["type"], "object");
    assert_eq!(code(e.read("todos").unwrap_err()), "LOCKED");
    assert_eq!(code(e.write("todos", json!({ "items": [] })).unwrap_err()), "LOCKED");
    assert_eq!(code(e.unlock("wrong").unwrap_err()), "BAD_PASSPHRASE");
    e.unlock("correct horse").unwrap();
    assert_eq!(e.read("todos").unwrap().unwrap()["items"][0]["title"], "Write spec");

    e.set_passphrase("new secret", FAST).unwrap();
    let mut f = BlokDocument::from_bytes(&e.to_bytes(false).unwrap()).unwrap();
    assert_eq!(code(f.unlock("correct horse").unwrap_err()), "BAD_PASSPHRASE");
    f.unlock("new secret").unwrap();
    assert_eq!(f.read("todos").unwrap().unwrap()["items"].as_array().unwrap().len(), 1);

    f.lock();
    assert_eq!(code(f.read("todos").unwrap_err()), "LOCKED");
}

#[test]
fn moved_or_altered_ciphertext_fails_authentication() {
    let mut d = doc();
    d.write("ui", json!({ "theme": "dark" })).unwrap();
    d.set_passphrase("pw", FAST).unwrap();
    let mut e = read_container(&d.to_bytes(false).unwrap()).unwrap();

    let todos = e["data/todos.json"].clone();
    e.insert("data/ui.json".into(), todos);
    let mut swapped = BlokDocument::from_entries(e.clone()).unwrap();
    assert_eq!(code(swapped.unlock("pw").unwrap_err()), "TAMPERED");
    assert_eq!(code(swapped.read("ui").unwrap_err()), "LOCKED");

    let last = e["data/todos.json"].len() - 1;
    e.get_mut("data/todos.json").unwrap()[last] ^= 1;
    let mut flipped = BlokDocument::from_entries(e).unwrap();
    assert_eq!(code(flipped.unlock("pw").unwrap_err()), "TAMPERED");
}

#[test]
fn the_seal_covers_every_entry_and_cannot_be_taken_off() {
    let mut d = doc();
    d.set_passphrase("pw", FAST).unwrap();
    let sealed = read_container(&d.to_bytes(false).unwrap()).unwrap();
    assert!(sealed.contains_key("META-INF/seal.json"));
    let unlock = |entries: &Entries| BlokDocument::from_entries(entries.clone()).and_then(|mut doc| doc.unlock("pw")).map_err(code);
    assert_eq!(unlock(&sealed), Ok(()));

    let changed = |name: &str, bytes: &[u8]| {
        let mut entries = sealed.clone();
        entries.insert(name.into(), bytes.to_vec());
        entries
    };
    assert_eq!(unlock(&changed("app/index.html", b"<!doctype html><script>steal()</script>")), Err("TAMPERED"));
    assert_eq!(unlock(&changed("app/added.js", b"steal()")), Err("TAMPERED"));
    assert_eq!(unlock(&changed("META-INF/schema/todos.json", b"{}")), Err("TAMPERED"));
    let mut widened: Value = serde_json::from_slice(&sealed["META-INF/manifest.json"]).unwrap();
    widened["permissions"] = json!({ "network": ["https://evil.example"] });
    assert_eq!(unlock(&changed("META-INF/manifest.json", widened.to_string().as_bytes())), Err("TAMPERED"));

    let mut without_data = sealed.clone();
    without_data.remove("data/todos.json");
    assert_eq!(unlock(&without_data), Err("TAMPERED"));
    let mut without_seal = sealed.clone();
    without_seal.remove("META-INF/seal.json");
    assert_eq!(unlock(&without_seal), Err("TAMPERED"));

    // Saying "this document has no seal" needs the passphrase: the wrap authenticates the claim.
    let mut keys: Value = serde_json::from_slice(&sealed["META-INF/keys.json"]).unwrap();
    assert_eq!(keys["wraps"][0]["sealed"], true);
    keys["wraps"][0].as_object_mut().unwrap().remove("sealed");
    let mut unclaimed = without_seal;
    unclaimed.insert("META-INF/keys.json".into(), keys.to_string().into_bytes());
    assert_eq!(unlock(&unclaimed), Err("BAD_PASSPHRASE"));

    let mut reopened = BlokDocument::from_entries(sealed).unwrap();
    reopened.unlock("pw").unwrap();
    reopened.write("todos", json!({ "items": [] })).unwrap();
    reopened.set_passphrase("new", FAST).unwrap();
    assert_eq!(BlokDocument::from_bytes(&reopened.to_bytes(false).unwrap()).and_then(|mut doc| doc.unlock("new")).map_err(code), Ok(()));
    reopened.remove_encryption().unwrap();
    assert!(!read_container(&reopened.to_bytes(false).unwrap()).unwrap().contains_key("META-INF/seal.json"));
}

#[test]
fn encryption_policies() {
    let mut off = BlokDocument::from_entries(entries(json!({ "encryption": "off" }))).unwrap();
    assert_eq!(code(off.set_passphrase("pw", FAST).unwrap_err()), "ENCRYPTION_OFF");

    let required = BlokDocument::from_entries(entries(json!({ "encryption": "required" }))).unwrap();
    assert_eq!(code(required.to_bytes(false).unwrap_err()), "ENCRYPTION_REQUIRED");
    let mut required = BlokDocument::from_bytes(&required.to_bytes(true).unwrap()).unwrap();
    required.set_passphrase("pw", FAST).unwrap();
    assert_eq!(code(required.remove_encryption().unwrap_err()), "ENCRYPTION_REQUIRED");

    let mut optional = doc();
    optional.set_passphrase("pw", FAST).unwrap();
    let mut optional = BlokDocument::from_bytes(&optional.to_bytes(false).unwrap()).unwrap();
    optional.unlock("pw").unwrap();
    optional.remove_encryption().unwrap();
    let plain = BlokDocument::from_bytes(&optional.to_bytes(false).unwrap()).unwrap();
    assert!(!plain.encrypted());
    assert_eq!(plain.read("todos").unwrap().unwrap()["items"][0]["id"], "1");

    let mut keys_with_off = read_container(&BlokDocument::from_bytes(&doc().to_bytes(true).unwrap()).map(|mut d| {
        d.set_passphrase("pw", FAST).unwrap();
        d.to_bytes(false).unwrap()
    }).unwrap()).unwrap();
    keys_with_off.insert("META-INF/manifest.json".into(), manifest(json!({ "encryption": "off" })).to_string().into_bytes());
    assert_eq!(code(BlokDocument::from_entries(keys_with_off).err().unwrap()), "INVALID_CONTAINER");
}

#[test]
fn hostile_kdf_parameters_are_refused() {
    let mut d = doc();
    d.set_passphrase("pw", FAST).unwrap();
    let e = read_container(&d.to_bytes(false).unwrap()).unwrap();
    let keys: Value = serde_json::from_slice(&e[KEYS_ENTRY]).unwrap();
    let refused = |change: &dyn Fn(&mut Value)| {
        let mut keys = keys.clone();
        change(&mut keys);
        let mut e = e.clone();
        e.insert(KEYS_ENTRY.into(), keys.to_string().into_bytes());
        code(BlokDocument::from_entries(e).err().expect("refused")) == "INVALID_CONTAINER"
    };
    assert!(refused(&|k| k["wraps"][0]["kdf"]["N"] = json!(1u64 << 30)));
    assert!(refused(&|k| k["wraps"][0]["kdf"]["N"] = json!(2)), "a weak N");
    assert!(refused(&|k| k["wraps"][0]["kdf"]["r"] = json!(256)), "N * r above 256 MiB");
    assert!(refused(&|k| k["wraps"][0]["kdf"]["salt"] = json!("")), "no salt");
    assert!(refused(&|k| {
        let wrap = k["wraps"][0].clone();
        k["wraps"] = Value::Array(vec![wrap; 9]);
    }));
}

#[test]
fn copy_amplification_and_oversized_saves_are_refused() {
    let mut e = entries(json!({}));
    e.insert("META-INF/schema/blob.json".into(), br#"{"type":"array"}"#.to_vec());
    e.insert("data/blob.json".into(), serde_json::to_vec(&json!(["x".repeat(1 << 20)])).unwrap());
    let mut d = BlokDocument::from_entries(e).unwrap();
    let doubling: blok_core::Patch = serde_json::from_value(Value::Array(vec![json!({ "op": "copy", "from": "", "path": "/-" }); 30])).unwrap();
    assert_eq!(code(d.patch("blob", &doubling).unwrap_err()), "TOO_LARGE");
    assert_eq!(d.read("blob").unwrap().unwrap().as_array().unwrap().len(), 1);

    d.write("blob", json!(["x".repeat(65 << 20)])).unwrap();
    assert_eq!(code(d.to_bytes(true).unwrap_err()), "TOO_LARGE");
}

#[test]
fn network_origins_are_plain_https_hosts() {
    let ok = |origin: &str| BlokDocument::from_entries(entries(json!({ "permissions": { "network": [origin] } }))).is_ok();
    assert!(ok("https://api.example.com"));
    assert!(ok("https://example.com:8443"));
    for bad in ["https://*", "https://*.example.com", "http://example.com", "https://a.com;\tconnect-src\t*", "https://a.com\nX: y", "https://a.com/path", "https://u@a.com", "https://A.com", "https://a..com", "https://a.com:"] {
        assert!(!ok(bad), "{bad:?}");
    }
}

#[test]
fn unknown_key_file_content_survives_saves_and_a_passphrase_change() {
    let mut d = doc();
    d.set_passphrase("pw", FAST).unwrap();
    let mut e = read_container(&d.to_bytes(false).unwrap()).unwrap();
    let mut keys: Value = serde_json::from_slice(&e[KEYS_ENTRY]).unwrap();
    keys["hint"] = json!("from a newer writer");
    keys["wraps"].as_array_mut().unwrap().push(json!({ "kind": "recovery-key", "wrapped": "AAAA" }));
    e.insert(KEYS_ENTRY.into(), keys.to_string().into_bytes());

    let stored_keys = |d: &BlokDocument| -> Value {
        serde_json::from_slice(&read_container(&d.to_bytes(false).unwrap()).unwrap()[KEYS_ENTRY]).unwrap()
    };
    let recovery = |keys: &Value| keys["wraps"].as_array().unwrap().iter().filter(|w| w["kind"] == "recovery-key").count();

    let mut d = BlokDocument::from_entries(e).unwrap();
    d.unlock("pw").unwrap();
    d.write("ui", json!({ "theme": "dark" })).unwrap();
    let saved = stored_keys(&d);
    assert_eq!(saved["hint"], "from a newer writer");
    assert_eq!(recovery(&saved), 1);

    d.set_passphrase("new", FAST).unwrap();
    let saved = stored_keys(&d);
    assert_eq!(saved["hint"], "from a newer writer");
    assert_eq!(recovery(&saved), 1);
    assert_eq!(saved["wraps"].as_array().unwrap().len(), 2);
    let mut reopened = reopen_encrypted(&d);
    assert_eq!(code(reopened.unlock("pw").unwrap_err()), "BAD_PASSPHRASE");
    reopened.unlock("new").unwrap();
}

fn reopen_encrypted(doc: &BlokDocument) -> BlokDocument {
    BlokDocument::from_bytes(&doc.to_bytes(false).unwrap()).unwrap()
}

#[test]
fn save_is_atomic_and_reports_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("todos.blok");
    let mut d = doc();
    d.write("ui", json!({ "theme": "dark" })).unwrap();
    d.save(&path).unwrap();
    assert!(!d.has_unsaved_changes());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no temporary file stays behind");
    assert_eq!(BlokDocument::open(&path).unwrap().read("ui").unwrap().unwrap()["theme"], "dark");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro = tempfile::tempdir().unwrap();
        std::fs::set_permissions(ro.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let err = d.save(&ro.path().join("x.blok")).unwrap_err();
        std::fs::set_permissions(ro.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(code(err), "READ_ONLY");
    }
}

#[test]
fn save_refuses_to_overwrite_another_programs_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("todos.blok");
    doc().save(&path).unwrap();

    let mut ours = BlokDocument::open(&path).unwrap();
    let mut theirs = BlokDocument::open(&path).unwrap();
    theirs.write("ui", json!({ "theme": "light" })).unwrap();
    theirs.save(&path).unwrap();

    ours.write("ui", json!({ "theme": "dark" })).unwrap();
    assert_eq!(code(ours.save(&path).unwrap_err()), "CHANGED_ON_DISK");
    assert!(ours.has_unsaved_changes());
    assert_eq!(BlokDocument::open(&path).unwrap().read("ui").unwrap().unwrap()["theme"], "light");

    ours.save(&dir.path().join("copy.blok")).unwrap();
    ours.write("ui", json!({ "theme": "dark" })).unwrap();
    ours.save_replacing(&path).unwrap();
    ours.write("ui", json!({ "theme": "sepia" })).unwrap();
    ours.save(&path).unwrap();

    std::fs::write(&path, std::fs::read(&path).unwrap()).unwrap();
    ours.write("ui", json!({ "theme": "dark" })).unwrap();
    ours.save(&path).expect("a touched file with the same content is not a change");
}

#[cfg(unix)]
#[test]
fn save_does_not_write_through_a_planted_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("todos.blok");
    let victim = dir.path().join("victim.txt");
    std::fs::write(&victim, "keep").unwrap();
    std::os::unix::fs::symlink(&victim, dir.path().join("todos.blok.tmp")).unwrap();
    doc().save(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    assert!(!std::fs::symlink_metadata(&path).unwrap().file_type().is_symlink());
}
