use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use crate::container::{read_container, write_container, Entries, MAX_ENTRY_BYTES, MAX_TOTAL_BYTES};
use crate::crypto::{decrypt_entry, encrypt_entry, parse_key_file, seal, seal_matches, unwrap_dek, wrap_dek, Dek, KeyFile, ScryptParams};
use crate::error::{BlokError, Result};
use crate::fs::{write_file_atomic, DiskState};
use crate::manifest::{is_slice_name, parse_manifest, EncryptionPolicy, Manifest};
use crate::schema::SliceSchema;

pub const MANIFEST_ENTRY: &str = "META-INF/manifest.json";
pub const KEYS_ENTRY: &str = "META-INF/keys.json";
pub const SEAL_ENTRY: &str = "META-INF/seal.json";
const SCHEMA_PREFIX: &str = "META-INF/schema/";
const DATA_PREFIX: &str = "data/";
const APP_PREFIX: &str = "app/";
const MAX_PATCH_OPS: usize = 10_000;

/// An opened `.blok` container held in memory.
///
/// Slices are decoded from the raw entries on every read; written values stay
/// pending until `save`. The DEK exists only between `unlock` and `lock`.
pub struct BlokDocument {
    entries: Entries,
    manifest: Manifest,
    schemas: BTreeMap<String, SliceSchema>,
    pending: BTreeMap<String, Value>,
    keys: Option<KeyFile>,
    keys_changed: bool,
    dek: Option<Dek>,
    reencode_all: bool,
    disk: Option<DiskState>,
}

impl BlokDocument {
    /// # Errors
    /// `InvalidContainer`, `InvalidManifest`, `UnsupportedFormat`, `TooLarge`, or `InvalidData` for plaintext data that breaks its schema.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Self::from_entries(read_container(bytes)?)
    }

    /// # Errors
    /// As [`BlokDocument::from_bytes`], plus `Io`.
    pub fn open(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let mut doc = Self::from_bytes(&bytes)?;
        doc.disk = Some(DiskState::of(path, &bytes));
        Ok(doc)
    }

    /// Builds a document from raw entries (without `mimetype`) with the same checks as reading a file.
    ///
    /// # Errors
    /// As [`BlokDocument::from_bytes`].
    pub fn from_entries(entries: Entries) -> Result<Self> {
        let manifest_bytes = entries
            .get(MANIFEST_ENTRY)
            .ok_or_else(|| BlokError::InvalidContainer(format!("missing {MANIFEST_ENTRY}")))?;
        let manifest = parse_manifest(manifest_bytes)?;
        if !entries.contains_key(&manifest.entry) {
            return Err(BlokError::InvalidManifest(vec![format!("entry point {} is missing", manifest.entry)]));
        }

        let mut schemas = BTreeMap::new();
        for (name, bytes) in entries.range(SCHEMA_PREFIX.to_string()..).take_while(|(n, _)| n.starts_with(SCHEMA_PREFIX)) {
            let slice = slice_of(name, SCHEMA_PREFIX)?;
            let json = serde_json::from_slice(bytes).map_err(|e| BlokError::InvalidContainer(format!("{name} is not valid JSON: {e}")))?;
            schemas.insert(slice.clone(), SliceSchema::new(&slice, json)?);
        }
        for name in entries.keys().filter(|n| n.starts_with(DATA_PREFIX)) {
            if !schemas.contains_key(&slice_of(name, DATA_PREFIX)?) {
                return Err(BlokError::InvalidContainer(format!("{name} has no schema in {SCHEMA_PREFIX}")));
            }
        }
        let undeclared: Vec<&String> = manifest.external.read.iter().filter(|s| !schemas.contains_key(*s)).collect();
        if !undeclared.is_empty() {
            return Err(BlokError::InvalidManifest(vec![format!("external lists slices without a schema: {undeclared:?}")]));
        }

        let keys = entries.get(KEYS_ENTRY).map(|b| parse_key_file(b)).transpose()?;
        if keys.is_some() && manifest.encryption == EncryptionPolicy::Off {
            return Err(BlokError::InvalidContainer("keys.json is present but encryption is off".into()));
        }

        let doc = Self { entries, manifest, schemas, pending: BTreeMap::new(), keys, keys_changed: false, dek: None, reencode_all: false, disk: None };
        if doc.keys.is_none() {
            for slice in doc.slices() {
                doc.read(&slice)?;
            }
        }
        Ok(doc)
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn slices(&self) -> Vec<String> {
        self.schemas.keys().cloned().collect()
    }

    pub fn encrypted(&self) -> bool {
        self.keys.is_some()
    }

    pub fn locked(&self) -> bool {
        self.keys.is_some() && self.dek.is_none()
    }

    pub fn has_unsaved_changes(&self) -> bool {
        !self.pending.is_empty() || self.keys_changed || self.reencode_all
    }

    /// True when another program changed the file this document was read from or last saved to.
    ///
    /// # Errors
    /// `Io` when the file cannot be read.
    pub fn changed_on_disk(&self) -> Result<bool> {
        Ok(match &self.disk {
            Some(disk) => disk.changed()?,
            None => false,
        })
    }

    /// # Errors
    /// `UnknownSlice`.
    pub fn schema(&self, slice: &str) -> Result<&Value> {
        Ok(self.require_schema(slice)?.json())
    }

    /// File under `app/`, e.g. `app_file("index.html")`.
    pub fn app_file(&self, path: &str) -> Option<&[u8]> {
        self.entries.get(&format!("{APP_PREFIX}{path}")).map(Vec::as_slice)
    }

    /// Recovers the DEK and checks the seal: nobody without the passphrase changed the app, the manifest, a
    /// schema or a data entry since the last save.
    ///
    /// # Errors
    /// `BadPassphrase`; `Tampered` when the seal is missing or does not match; `Unsealed` for a document from
    /// before seals, which nothing vouches for.
    pub fn unlock(&mut self, passphrase: &str) -> Result<()> {
        let Some(keys) = &self.keys else { return Ok(()) };
        let opened = unwrap_dek(keys, passphrase, &self.manifest.id)?;
        // Unlocked already: the entries were checked then, and unsaved key changes have no seal yet.
        if self.dek.is_some() {
            return Ok(());
        }
        if !opened.sealed {
            return Err(BlokError::Unsealed);
        }
        let mac = self.entries.get(SEAL_ENTRY).and_then(|bytes| parse_seal(bytes)).ok_or(BlokError::Tampered)?;
        if !seal_matches(&opened.dek, &self.manifest.id, sealed_entries(&self.entries), &mac) {
            return Err(BlokError::Tampered);
        }
        self.dek = Some(opened.dek);
        Ok(())
    }

    /// Unlocks a document from before seals and makes its next save a sealed one, with this passphrase as the
    /// only one. Whoever calls this vouches for the file as it is: the app in it was never checked.
    /// On a sealed or already unlocked document this is `unlock`.
    ///
    /// # Errors
    /// As [`BlokDocument::unlock`], without `Unsealed`.
    pub fn seal(&mut self, passphrase: &str) -> Result<()> {
        let Some(keys) = &self.keys else { return Ok(()) };
        let opened = unwrap_dek(keys, passphrase, &self.manifest.id)?;
        if opened.sealed || self.dek.is_some() {
            return self.unlock(passphrase);
        }
        let wrap = wrap_dek(&opened.dek, passphrase, &self.manifest.id, opened.params)?;
        self.keys.as_mut().expect("checked above").set_passphrase_wrap(wrap);
        self.keys_changed = true;
        self.dek = Some(opened.dek);
        Ok(())
    }

    /// Drops the DEK. Unsaved changes are discarded.
    pub fn lock(&mut self) {
        if self.keys.is_some() {
            // An unsaved change of the keys goes too: the entries hold the key file the data is written under.
            if self.keys_changed || self.reencode_all {
                self.keys = self.entries.get(KEYS_ENTRY).and_then(|bytes| parse_key_file(bytes).ok());
            }
            self.dek = None;
            self.pending.clear();
            self.keys_changed = false;
            self.reencode_all = false;
        }
    }

    /// Current value of a slice, `None` when the container holds no data for it.
    ///
    /// # Errors
    /// `UnknownSlice`, `Locked`, or `InvalidData` for an entry that fails decryption, parsing or its schema.
    pub fn read(&self, slice: &str) -> Result<Option<Value>> {
        let schema = self.require_schema(slice)?;
        if let Some(value) = self.pending.get(slice) {
            return Ok(Some(value.clone()));
        }
        let name = data_entry(slice);
        let Some(raw) = self.entries.get(&name) else { return Ok(None) };
        let plain = match &self.keys {
            Some(_) => decrypt_entry(self.require_dek()?, &self.manifest.id, &name, raw)?,
            None => raw.clone(),
        };
        let value: Value = serde_json::from_slice(&plain)
            .map_err(|e| BlokError::InvalidData { message: format!("{name} is not valid JSON"), details: vec![e.to_string()] })?;
        schema.check(&value)?;
        Ok(Some(value))
    }

    /// Every slice that holds data.
    ///
    /// # Errors
    /// As [`BlokDocument::read`].
    pub fn read_all(&self) -> Result<BTreeMap<String, Value>> {
        let mut out = BTreeMap::new();
        for slice in self.slices() {
            if let Some(value) = self.read(&slice)? {
                out.insert(slice, value);
            }
        }
        Ok(out)
    }

    /// Checks a value against the slice's schema without writing it.
    ///
    /// # Errors
    /// `UnknownSlice`, or `InvalidData` with the schema violations.
    pub fn validate(&self, slice: &str, value: &Value) -> Result<()> {
        self.require_schema(slice)?.check(value)
    }

    /// # Errors
    /// `UnknownSlice`, `Locked`, or `InvalidData` with the schema violations.
    pub fn write(&mut self, slice: &str, value: Value) -> Result<()> {
        self.require_schema(slice)?.check(&value)?;
        if self.keys.is_some() {
            self.require_dek()?;
        }
        self.pending.insert(slice.to_string(), value);
        Ok(())
    }

    /// Applies an RFC 6902 patch to a slice and returns the new value. Nothing changes when any operation fails.
    ///
    /// # Errors
    /// `PatchFailed`, plus the errors of `read` and `write`.
    pub fn patch(&mut self, slice: &str, ops: &json_patch::Patch) -> Result<Value> {
        if ops.len() > MAX_PATCH_OPS {
            return Err(BlokError::PatchFailed(format!("more than {MAX_PATCH_OPS} operations")));
        }
        let mut value = self.read(slice)?.unwrap_or(Value::Null);
        for (index, op) in ops.iter().enumerate() {
            json_patch::patch(&mut value, std::slice::from_ref(op)).map_err(|e| BlokError::PatchFailed(format!("operation {index} at \"{}\": {}", e.path, e.kind)))?;
            // Repeated copies double a value with a few bytes of patch each.
            if matches!(op, json_patch::PatchOperation::Copy(_)) && json_size(&value) > MAX_ENTRY_BYTES {
                return Err(BlokError::TooLarge(format!("slice {slice} would exceed the entry size limit")));
            }
        }
        self.write(slice, value.clone())?;
        Ok(value)
    }

    /// Drops an unsaved value of a slice, so reads return the saved one again.
    pub fn discard(&mut self, slice: &str) {
        self.pending.remove(slice);
    }

    /// Encrypts a plaintext document under a new DEK, or rewraps the DEK of an unlocked one.
    ///
    /// # Errors
    /// `EncryptionOff`, `Locked`, `BadPassphrase` for an empty passphrase.
    pub fn set_passphrase(&mut self, passphrase: &str, params: ScryptParams) -> Result<()> {
        if self.manifest.encryption == EncryptionPolicy::Off {
            return Err(BlokError::EncryptionOff);
        }
        if self.keys.is_none() {
            self.load_all_pending()?;
            let dek = Dek::generate();
            self.keys = Some(KeyFile::new(wrap_dek(&dek, passphrase, &self.manifest.id, params)?));
            self.dek = Some(dek);
            self.reencode_all = true;
            return Ok(());
        }
        let wrap = wrap_dek(self.require_dek()?, passphrase, &self.manifest.id, params)?;
        self.keys.as_mut().expect("checked above").set_passphrase_wrap(wrap);
        self.keys_changed = true;
        Ok(())
    }

    /// # Errors
    /// `EncryptionRequired`, `Locked`.
    pub fn remove_encryption(&mut self) -> Result<()> {
        if self.keys.is_none() {
            return Ok(());
        }
        if self.manifest.encryption == EncryptionPolicy::Required {
            return Err(BlokError::EncryptionRequired("this document must stay encrypted".into()));
        }
        self.require_dek()?;
        self.load_all_pending()?;
        self.keys = None;
        self.dek = None;
        self.reencode_all = true;
        Ok(())
    }

    /// Serializes the container. `allow_plaintext` lets `blok pack` write initial data into a `required` document.
    ///
    /// # Errors
    /// `EncryptionRequired`, `Locked`.
    pub fn to_bytes(&self, allow_plaintext: bool) -> Result<Vec<u8>> {
        Ok(self.encode(allow_plaintext)?.1)
    }

    /// Writes the container atomically to `path` and marks everything saved.
    ///
    /// # Errors
    /// `ReadOnly` for an unwritable location, `ChangedOnDisk` when `path` is the file this document was read
    /// from or last saved to and another program changed it since, plus the errors of `to_bytes`.
    pub fn save(&mut self, path: &Path) -> Result<()> {
        if let Some(disk) = self.disk.as_ref().filter(|disk| disk.path() == path) {
            if disk.changed()? {
                return Err(BlokError::ChangedOnDisk(path.to_path_buf()));
            }
        }
        self.save_replacing(path)
    }

    /// As [`BlokDocument::save`], but overwrites whatever `path` holds now.
    ///
    /// # Errors
    /// `ReadOnly` for an unwritable location, plus the errors of `to_bytes`.
    pub fn save_replacing(&mut self, path: &Path) -> Result<()> {
        let (entries, bytes) = self.encode(false)?;
        write_file_atomic(path, &bytes)?;
        self.disk = Some(DiskState::of(path, &bytes));
        self.entries = entries;
        self.pending.clear();
        self.keys_changed = false;
        self.reencode_all = false;
        Ok(())
    }

    fn encode(&self, allow_plaintext: bool) -> Result<(Entries, Vec<u8>)> {
        let has_data = !self.pending.is_empty() || self.entries.keys().any(|n| n.starts_with(DATA_PREFIX));
        if !allow_plaintext && self.keys.is_none() && has_data && self.manifest.encryption == EncryptionPolicy::Required {
            return Err(BlokError::EncryptionRequired("set a passphrase before saving this document".into()));
        }
        let mut out = self.entries.clone();
        let mut stored = BTreeSet::new();
        for (slice, value) in &self.pending {
            let name = data_entry(slice);
            let mut plain = serde_json::to_vec_pretty(value).expect("JSON values always serialize");
            plain.push(b'\n');
            if plain.len() as u64 > MAX_ENTRY_BYTES {
                return Err(BlokError::TooLarge(format!("slice {slice} is too large to save")));
            }
            let bytes = match &self.keys {
                Some(_) => encrypt_entry(self.require_dek()?, &self.manifest.id, &name, &plain),
                None => plain,
            };
            out.insert(name, bytes);
        }
        match &self.keys {
            Some(keys) => {
                out.insert(KEYS_ENTRY.into(), keys.to_json());
                stored.extend(out.keys().filter(|n| n.starts_with(DATA_PREFIX)).cloned());
            }
            None => {
                out.remove(KEYS_ENTRY);
                out.remove(SEAL_ENTRY);
            }
        }
        // Only with the DEK: a locked document is written as it was read, with the seal it carries.
        if let (Some(_), Some(dek)) = (&self.keys, &self.dek) {
            out.remove(SEAL_ENTRY);
            let mac = seal(dek, &self.manifest.id, sealed_entries(&out));
            out.insert(SEAL_ENTRY.into(), seal_json(&mac));
        }
        // A reader would refuse the file; refuse to write it.
        if out.values().map(|v| v.len() as u64).sum::<u64>() > MAX_TOTAL_BYTES {
            return Err(BlokError::TooLarge("document content is too large to save".into()));
        }
        let bytes = write_container(&out, &stored)?;
        Ok((out, bytes))
    }

    /// Moves every stored slice into `pending`, so a change of encryption state rewrites all of them.
    fn load_all_pending(&mut self) -> Result<()> {
        for (slice, value) in self.read_all()? {
            self.pending.insert(slice, value);
        }
        Ok(())
    }

    fn require_schema(&self, slice: &str) -> Result<&SliceSchema> {
        self.schemas.get(slice).ok_or_else(|| BlokError::UnknownSlice(slice.to_string()))
    }

    fn require_dek(&self) -> Result<&Dek> {
        self.dek.as_ref().ok_or(BlokError::Locked)
    }
}

/// Bytes of the compact JSON form of `value`.
fn json_size(value: &Value) -> u64 {
    struct Count(u64);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len() as u64;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, value).expect("JSON values always serialize");
    count.0
}

/// What the seal covers, in name order: every entry but the seal itself and the key file. Each wrap in the
/// key file authenticates itself, and a later version may add a wrap of a kind this one cannot seal for.
fn sealed_entries(entries: &Entries) -> impl Iterator<Item = (&String, &Vec<u8>)> {
    entries.iter().filter(|(name, _)| name.as_str() != SEAL_ENTRY && name.as_str() != KEYS_ENTRY)
}

fn seal_json(mac: &[u8]) -> Vec<u8> {
    use base64::Engine;
    let mac = base64::engine::general_purpose::STANDARD.encode(mac);
    format!("{{\n  \"version\": 1,\n  \"mac\": \"{mac}\"\n}}\n").into_bytes()
}

fn parse_seal(bytes: &[u8]) -> Option<Vec<u8>> {
    use base64::Engine;
    let seal: Value = serde_json::from_slice(bytes).ok()?;
    if seal.get("version").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(seal.get("mac")?.as_str()?).ok()
}

fn data_entry(slice: &str) -> String {
    format!("{DATA_PREFIX}{slice}.json")
}

fn slice_of(name: &str, prefix: &str) -> Result<String> {
    let slice = name.strip_prefix(prefix).and_then(|f| f.strip_suffix(".json")).unwrap_or_default();
    if !is_slice_name(slice) {
        return Err(BlokError::InvalidContainer(format!("invalid slice entry name: {name}")));
    }
    Ok(slice.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::wrap_dek_as;

    const FAST: ScryptParams = ScryptParams { log_n: 14, r: 8, p: 1 };

    fn encrypted() -> BlokDocument {
        let mut entries = Entries::new();
        let manifest = r#"{"formatVersion":0,"id":"0b5f5e4c-6a43-4c2e-9d55-1a2b3c4d5e6f","name":"Notes","encryption":"optional"}"#;
        entries.insert(MANIFEST_ENTRY.into(), manifest.as_bytes().to_vec());
        entries.insert("META-INF/schema/notes.json".into(), br#"{"type":"object"}"#.to_vec());
        entries.insert("app/index.html".into(), b"<!doctype html>".to_vec());
        entries.insert("data/notes.json".into(), br#"{"text":"secret"}"#.to_vec());
        let mut doc = BlokDocument::from_entries(entries).expect("valid document");
        doc.set_passphrase("pw", FAST).expect("encryption is allowed");
        doc
    }

    /// The same document as an earlier version wrote it: no seal, and a wrap that does not claim one.
    fn from_before_seals() -> Entries {
        let mut doc = encrypted();
        let wrap = wrap_dek_as(doc.dek.as_ref().expect("unlocked"), "pw", &doc.manifest.id, FAST, false).expect("valid parameters");
        doc.keys.as_mut().expect("encrypted").set_passphrase_wrap(wrap);
        let mut entries = read_container(&doc.to_bytes(false).expect("unlocked")).expect("own output");
        entries.remove(SEAL_ENTRY);
        entries
    }

    #[test]
    fn a_document_from_before_seals_is_refused_until_it_is_sealed() {
        let entries = from_before_seals();
        let mut old = BlokDocument::from_entries(entries.clone()).expect("valid document");
        assert!(matches!(old.unlock("pw"), Err(BlokError::Unsealed)));
        assert!(old.locked());
        assert!(matches!(old.seal("wrong"), Err(BlokError::BadPassphrase)));

        old.seal("pw").expect("right passphrase");
        assert_eq!(old.read("notes").expect("unlocked"), Some(serde_json::json!({ "text": "secret" })));
        let saved = read_container(&old.to_bytes(false).expect("unlocked")).expect("own output");
        let mut sealed = BlokDocument::from_entries(saved.clone()).expect("valid document");
        sealed.unlock("pw").expect("seal matches");
        sealed.seal("pw").expect("already sealed: same as unlock");

        // The key file of the old copy opens the same DEK, and must not bring the unchecked path back.
        let mut downgraded = saved;
        downgraded.insert(KEYS_ENTRY.into(), entries[KEYS_ENTRY].clone());
        downgraded.insert("app/index.html".into(), b"<!doctype html><script>steal()</script>".to_vec());
        let mut downgraded = BlokDocument::from_entries(downgraded).expect("valid document");
        assert!(matches!(downgraded.unlock("pw"), Err(BlokError::Unsealed)));
        assert!(downgraded.locked());
    }

    #[test]
    fn sealing_never_vouches_for_a_sealed_file_that_was_changed() {
        let mut entries = read_container(&encrypted().to_bytes(false).expect("unlocked")).expect("own output");
        let mut locked = BlokDocument::from_entries(entries.clone()).expect("valid document");
        assert!(matches!(locked.remove_encryption(), Err(BlokError::Locked)));
        let unchanged = read_container(&locked.to_bytes(false).expect("locked documents are written as read")).expect("own output");
        BlokDocument::from_entries(unchanged).expect("valid document").unlock("pw").expect("the seal it carried still matches");

        entries.insert("app/index.html".into(), b"<!doctype html>changed".to_vec());
        let mut changed = BlokDocument::from_entries(entries).expect("valid document");
        assert!(matches!(changed.seal("pw"), Err(BlokError::Tampered)));
        assert!(changed.locked());
    }

    #[test]
    fn locking_before_the_save_leaves_the_file_as_it_was() {
        let mut old = BlokDocument::from_entries(from_before_seals()).expect("valid document");
        old.seal("pw").expect("right passphrase");
        old.unlock("pw").expect("unlocked already, with key changes that have no seal yet");
        assert!(matches!(old.unlock("wrong"), Err(BlokError::BadPassphrase)));
        old.lock();
        let written = read_container(&old.to_bytes(false).expect("locked documents are written as read")).expect("own output");
        let mut again = BlokDocument::from_entries(written).expect("valid document");
        assert!(matches!(again.unlock("pw"), Err(BlokError::Unsealed)));
        again.seal("pw").expect("still sealable");

        let sealed = encrypted();
        let bytes = sealed.to_bytes(false).expect("unlocked");
        let mut sealed = BlokDocument::from_bytes(&bytes).expect("valid document");
        sealed.unlock("pw").expect("seal matches");
        sealed.unlock("pw").expect("a second unlock checks the same seal");
        sealed.lock();
        sealed.unlock("pw").expect("lock keeps the document openable");
    }
}
