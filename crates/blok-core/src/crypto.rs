use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

use crate::error::{BlokError, Result};

const ENTRY_VERSION: u8 = 1;
const KEY_FILE_VERSION: u32 = 1;
const PASSPHRASE_KIND: &str = "passphrase";
const IV_BYTES: usize = 12;
const TAG_BYTES: usize = 16;
// Bounds on what a keys.json may ask of unlock: memory is 128 * N * r bytes per wrap, so at most 256 MiB.
const MIN_LOG_N: u32 = 14;
const MAX_LOG_N: u32 = 20;
const MAX_N_TIMES_R: u64 = 1 << 21;
const MAX_P: u32 = 4;
const SALT_BYTES: std::ops::RangeInclusive<usize> = 16..=64;
const MAX_PASSPHRASE_WRAPS: usize = 8;

/// Content of `META-INF/keys.json`: every way to recover the one DEK.
///
/// Fields and wrap kinds this version does not know are kept and written back unchanged.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyFile {
    raw: Map<String, Value>,
    passphrase_wraps: Vec<PassphraseWrap>,
}

impl KeyFile {
    pub fn new(wrap: PassphraseWrap) -> Self {
        let mut keys = Self { raw: Map::new(), passphrase_wraps: Vec::new() };
        keys.raw.insert("version".into(), KEY_FILE_VERSION.into());
        keys.set_passphrase_wrap(wrap);
        keys
    }

    /// Replaces every passphrase wrap with `wrap`. Wraps of other kinds stay: they hold the same DEK.
    pub fn set_passphrase_wrap(&mut self, wrap: PassphraseWrap) {
        let mut wraps = vec![serde_json::to_value(&wrap).expect("a wrap always serializes")];
        if let Some(Value::Array(old)) = self.raw.remove("wraps") {
            wraps.extend(old.into_iter().filter(|w| w["kind"] != PASSPHRASE_KIND));
        }
        self.raw.insert("wraps".into(), Value::Array(wraps));
        self.passphrase_wraps = vec![wrap];
    }

    pub fn to_json(&self) -> Vec<u8> {
        let mut json = serde_json::to_vec_pretty(&self.raw).expect("key file always serializes");
        json.push(b'\n');
        json
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PassphraseWrap {
    pub kind: String,
    pub kdf: Kdf,
    /// base64 nonce of the AES-256-GCM key wrap
    pub iv: String,
    /// base64 wrapped DEK followed by the GCM tag
    pub wrapped: String,
    /// The document carries a seal, section 4. Part of what the wrap authenticates, so it cannot be taken off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sealed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kdf {
    pub name: String,
    #[serde(rename = "N")]
    pub n: u64,
    pub r: u32,
    pub p: u32,
    /// base64, 16 bytes
    pub salt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScryptParams {
    pub log_n: u8,
    pub r: u32,
    pub p: u32,
}

/// N = 2^17, r = 8, p = 1: about 128 MiB and a few hundred milliseconds per unlock.
pub const SCRYPT_DEFAULTS: ScryptParams = ScryptParams { log_n: 17, r: 8, p: 1 };

/// The data encryption key. Zeroed on drop.
pub struct Dek(Zeroizing<[u8; 32]>);

impl Dek {
    pub fn generate() -> Self {
        Self(Zeroizing::new(random()))
    }
}

/// Wraps the DEK under a key derived from the passphrase. The wrap says the document is sealed.
pub fn wrap_dek(dek: &Dek, passphrase: &str, doc_id: &str, params: ScryptParams) -> Result<PassphraseWrap> {
    wrap_dek_as(dek, passphrase, doc_id, params, true)
}

/// `sealed: false` gives the wrap of a document from before seals existed.
pub(crate) fn wrap_dek_as(dek: &Dek, passphrase: &str, doc_id: &str, params: ScryptParams, sealed: bool) -> Result<PassphraseWrap> {
    let salt: [u8; 16] = random();
    let kek = derive_kek(passphrase, &salt, params)?;
    let iv: [u8; IV_BYTES] = random();
    let wrapped = cipher(&kek)
        .encrypt(&Nonce::from(iv), Payload { msg: dek.0.as_slice(), aad: wrap_aad(doc_id, sealed).as_bytes() })
        .expect("AES-GCM encryption of 32 bytes cannot fail");
    let kdf = Kdf { name: "scrypt".into(), n: 1u64.checked_shl(params.log_n.into()).unwrap_or(0), r: params.r, p: params.p, salt: B64.encode(salt) };
    kdf_params(&kdf)?;
    Ok(PassphraseWrap { kind: PASSPHRASE_KIND.into(), kdf, iv: B64.encode(iv), wrapped: B64.encode(wrapped), sealed })
}

/// What a passphrase opened.
pub struct Unwrapped {
    pub dek: Dek,
    /// The wrap that opened says the document is sealed.
    pub sealed: bool,
    /// KDF parameters of that wrap.
    pub params: ScryptParams,
}

/// Tries every passphrase wrap.
///
/// # Errors
/// `BadPassphrase` when no wrap opens.
pub fn unwrap_dek(keys: &KeyFile, passphrase: &str, doc_id: &str) -> Result<Unwrapped> {
    for wrap in &keys.passphrase_wraps {
        let (Ok(salt), Ok(iv), Ok(wrapped)) = (B64.decode(&wrap.kdf.salt), B64.decode(&wrap.iv), B64.decode(&wrap.wrapped)) else {
            continue;
        };
        let Ok(nonce) = <[u8; IV_BYTES]>::try_from(iv.as_slice()) else { continue };
        let params = kdf_params(&wrap.kdf)?;
        let kek = derive_kek(passphrase, &salt, params)?;
        let Ok(plain) = cipher(&kek).decrypt(&Nonce::from(nonce), Payload { msg: &wrapped, aad: wrap_aad(doc_id, wrap.sealed).as_bytes() }) else {
            continue;
        };
        let plain = Zeroizing::new(plain);
        if let Ok(key) = <[u8; 32]>::try_from(plain.as_slice()) {
            return Ok(Unwrapped { dek: Dek(Zeroizing::new(key)), sealed: wrap.sealed, params });
        }
    }
    Err(BlokError::BadPassphrase)
}

/// Layout: version byte, 12-byte nonce, ciphertext, 16-byte tag. AAD binds the document id and entry name.
pub fn encrypt_entry(dek: &Dek, doc_id: &str, name: &str, plaintext: &[u8]) -> Vec<u8> {
    let iv: [u8; IV_BYTES] = random();
    let sealed = cipher(&dek.0)
        .encrypt(&Nonce::from(iv), Payload { msg: plaintext, aad: entry_aad(doc_id, name).as_bytes() })
        .expect("entries are far below the AES-GCM message limit");
    let mut out = Vec::with_capacity(1 + IV_BYTES + sealed.len());
    out.push(ENTRY_VERSION);
    out.extend_from_slice(&iv);
    out.extend_from_slice(&sealed);
    out
}

/// # Errors
/// `InvalidData` when the entry was altered, moved to another name, or sealed with another key.
pub fn decrypt_entry(dek: &Dek, doc_id: &str, name: &str, blob: &[u8]) -> Result<Vec<u8>> {
    let invalid = |why: &str| BlokError::InvalidData { message: format!("{name} {why}"), details: vec![] };
    if blob.len() < 1 + IV_BYTES + TAG_BYTES || blob[0] != ENTRY_VERSION {
        return Err(invalid("is not an encrypted entry"));
    }
    let nonce: [u8; IV_BYTES] = blob[1..1 + IV_BYTES].try_into().expect("length checked above");
    cipher(&dek.0)
        .decrypt(&Nonce::from(nonce), Payload { msg: &blob[1 + IV_BYTES..], aad: entry_aad(doc_id, name).as_bytes() })
        .map_err(|_| invalid("failed authentication"))
}

/// # Errors
/// `InvalidContainer` for a malformed key file or KDF parameters outside the accepted bounds.
pub fn parse_key_file(bytes: &[u8]) -> Result<KeyFile> {
    let invalid = || BlokError::InvalidContainer("invalid META-INF/keys.json".into());
    let raw: Map<String, Value> = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if raw.get("version").and_then(Value::as_u64) != Some(KEY_FILE_VERSION.into()) {
        return Err(invalid());
    }
    let wraps = raw.get("wraps").and_then(Value::as_array).filter(|w| !w.is_empty()).ok_or_else(invalid)?;
    let mut passphrase_wraps = Vec::new();
    for wrap in wraps.iter().filter(|w| w["kind"] == PASSPHRASE_KIND) {
        let wrap = PassphraseWrap::deserialize(wrap).map_err(|_| invalid())?;
        kdf_params(&wrap.kdf).map_err(|_| invalid())?;
        passphrase_wraps.push(wrap);
    }
    if passphrase_wraps.len() > MAX_PASSPHRASE_WRAPS {
        return Err(invalid());
    }
    Ok(KeyFile { raw, passphrase_wraps })
}

fn kdf_params(kdf: &Kdf) -> Result<ScryptParams> {
    let ok = kdf.name == "scrypt"
        && kdf.n.is_power_of_two()
        && (MIN_LOG_N..=MAX_LOG_N).contains(&kdf.n.trailing_zeros())
        && kdf.r >= 1
        && kdf.n.saturating_mul(kdf.r.into()) <= MAX_N_TIMES_R
        && (1..=MAX_P).contains(&kdf.p)
        && B64.decode(&kdf.salt).is_ok_and(|salt| SALT_BYTES.contains(&salt.len()));
    if !ok {
        return Err(BlokError::InvalidContainer("unsupported KDF parameters in keys.json".into()));
    }
    Ok(ScryptParams { log_n: kdf.n.trailing_zeros() as u8, r: kdf.r, p: kdf.p })
}

fn derive_kek(passphrase: &str, salt: &[u8], params: ScryptParams) -> Result<Zeroizing<[u8; 32]>> {
    if passphrase.is_empty() {
        return Err(BlokError::BadPassphrase);
    }
    let normalized = Zeroizing::new(passphrase.nfc().collect::<String>());
    let params = scrypt::Params::new(params.log_n, params.r, params.p).map_err(|_| BlokError::InvalidContainer("invalid scrypt parameters".into()))?;
    let mut kek = Zeroizing::new([0u8; 32]);
    scrypt::scrypt(normalized.as_bytes(), salt, &params, kek.as_mut_slice()).expect("32-byte output is valid");
    Ok(kek)
}

fn cipher(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(key).expect("key is 32 bytes")
}

fn random<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("OS random number generator unavailable");
    buf
}

fn wrap_aad(doc_id: &str, sealed: bool) -> String {
    format!("{}\0{doc_id}", if sealed { "blok-keywrap-sealed" } else { "blok-keywrap" })
}

/// MAC over every entry in `entries` (name and content), under a key made from the DEK for this purpose.
pub fn seal<'a>(dek: &Dek, doc_id: &str, entries: impl Iterator<Item = (&'a String, &'a Vec<u8>)>) -> Vec<u8> {
    sealer(dek, doc_id, entries).finalize().into_bytes().to_vec()
}

/// True when `mac` is the seal of `entries`.
pub fn seal_matches<'a>(dek: &Dek, doc_id: &str, entries: impl Iterator<Item = (&'a String, &'a Vec<u8>)>, mac: &[u8]) -> bool {
    sealer(dek, doc_id, entries).verify_slice(mac).is_ok()
}

/// Entries must come in name order. Lengths go in front of names so that no two entry lists give one input.
fn sealer<'a>(dek: &Dek, doc_id: &str, entries: impl Iterator<Item = (&'a String, &'a Vec<u8>)>) -> Hmac<Sha256> {
    let mut key = Hmac::<Sha256>::new_from_slice(dek.0.as_slice()).expect("HMAC takes a key of any length");
    key.update(format!("blok-seal-key\0{doc_id}").as_bytes());
    let key: Zeroizing<[u8; 32]> = Zeroizing::new(key.finalize().into_bytes().into());
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_slice()).expect("HMAC takes a key of any length");
    mac.update(b"blok-seal-v1");
    for (name, content) in entries {
        mac.update(&(name.len() as u64).to_be_bytes());
        mac.update(name.as_bytes());
        mac.update(&Sha256::digest(content));
    }
    mac
}

fn entry_aad(doc_id: &str, name: &str) -> String {
    format!("{doc_id}\0{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_opens_only_under_its_own_name_and_document() {
        let dek = Dek::generate();
        let sealed = encrypt_entry(&dek, "doc-a", "data/todos.json", b"{}");
        assert_eq!(decrypt_entry(&dek, "doc-a", "data/todos.json", &sealed).expect("same name and document"), b"{}");
        assert!(decrypt_entry(&dek, "doc-a", "data/ui.json", &sealed).is_err());
        assert!(decrypt_entry(&dek, "doc-b", "data/todos.json", &sealed).is_err());
        let mut flipped = sealed.clone();
        *flipped.last_mut().expect("not empty") ^= 1;
        assert!(decrypt_entry(&dek, "doc-a", "data/todos.json", &flipped).is_err());
        assert!(decrypt_entry(&Dek::generate(), "doc-a", "data/todos.json", &sealed).is_err());
    }
}
