use std::fs;
use std::path::Path;

use blok_core::{is_slice_name, BlokError, EncryptionPolicy, Entries, FORMAT_VERSION, MANIFEST_ENTRY, MAX_ENTRIES, MAX_ENTRY_BYTES};
use serde_json::{json, Map, Value};

const SCHEMA_PREFIX: &str = "META-INF/schema/";
const DATA_PREFIX: &str = "data/";
/// The slice that Blok Player gives the page as `window.localStorage`. Every packed document declares it.
const STORAGE_SLICE: &str = "storage";

/// Accepts any JSON value: the schema of a slice whose source gives none.
const ANY_SCHEMA: &[u8] = b"{}\n";

/// What the command line adds to the source folder.
pub struct Options<'a> {
    pub id: &'a str,
    pub encrypt: Option<EncryptionPolicy>,
    /// Overrides the name from `blok.json`, the page title and the folder name.
    pub name: Option<&'a str>,
    /// Origins added to `permissions.network`.
    pub network: &'a [String],
}

/// Reads a source folder into container entries.
///
/// A folder with an `app/` directory and no `index.html` beside it is a structured source: `app/**` and
/// `data/*.json` keep their paths and `schema/*.json` moves to `META-INF/schema/`; anything else is an error.
/// Any other folder is the page itself and goes under `app/` as a whole. In both, `blok.json` at the top holds manifest fields and dotfiles are skipped.
/// A slice without a schema file gets one that accepts any value, unless `external` exposes it. The `storage`
/// slice is always declared.
///
/// # Errors
/// `InvalidManifest` or `InvalidContainer` naming the problem in the source folder, `TooLarge` for a folder
/// beyond what a reader accepts, plus `Io`.
pub fn collect(dir: &Path, options: &Options<'_>) -> Result<Entries, BlokError> {
    let mut files = Vec::new();
    walk(dir, "", &mut files)?;
    let structured = dir.join("app").is_dir() && !dir.join("index.html").is_file();
    // Two entries are not files of the folder: `mimetype` and the manifest.
    if files.len() + 2 > MAX_ENTRIES {
        return Err(BlokError::TooLarge(format!("{} holds more than {MAX_ENTRIES} files", dir.display())));
    }

    let mut entries = Entries::new();
    let mut manifest = Value::Object(Map::new());
    for rel in files {
        let bytes = fs::read(dir.join(&rel)).map_err(|e| BlokError::Io(std::io::Error::new(e.kind(), format!("{rel}: {e}"))))?;
        if bytes.len() as u64 > MAX_ENTRY_BYTES {
            return Err(BlokError::TooLarge(format!("{rel} is larger than {} MiB", MAX_ENTRY_BYTES >> 20)));
        }
        if rel == "blok.json" {
            manifest = serde_json::from_slice(&bytes).map_err(|e| BlokError::InvalidManifest(vec![format!("blok.json: {e}")]))?;
            continue;
        }
        let name = match rel.split_once('/') {
            _ if !structured => format!("app/{rel}"),
            Some(("app", _)) | Some(("data", _)) => rel.clone(),
            Some(("schema", file)) => format!("{SCHEMA_PREFIX}{file}"),
            _ => return Err(BlokError::InvalidContainer(format!("unexpected file in source folder: {rel}"))),
        };
        entries.insert(name, bytes);
    }
    let fields = manifest
        .as_object_mut()
        .ok_or_else(|| BlokError::InvalidManifest(vec!["blok.json must be a JSON object".into()]))?;

    let mut entry = fields.get("entry").and_then(Value::as_str).unwrap_or("app/index.html").to_string();
    if !structured {
        // In a page folder `entry` is a path in that folder.
        if !entry.starts_with("app/") {
            entry = format!("app/{entry}");
            fields.insert("entry".into(), json!(entry));
        }
        if !entries.contains_key(&entry) {
            return Err(BlokError::InvalidContainer(format!("{} has neither an app/ folder nor {}", dir.display(), &entry["app/".len()..])));
        }
    }

    if let Some(name) = options.name {
        fields.insert("name".into(), json!(name));
    } else if !fields.contains_key("name") {
        let fallback = || dir.canonicalize().ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()));
        let name = entries.get(&entry).and_then(|html| page_title(html)).or_else(fallback).unwrap_or_else(|| "Document".into());
        fields.insert("name".into(), json!(name));
    }
    fields.insert("formatVersion".into(), json!(FORMAT_VERSION));
    fields.insert("id".into(), json!(options.id));
    if let Some(policy) = options.encrypt {
        fields.insert("encryption".into(), json!(policy));
    }
    if !options.network.is_empty() {
        add_network(fields, options.network)?;
    }

    add_schemas(&mut entries, fields)?;

    let mut bytes = serde_json::to_vec_pretty(&manifest).expect("JSON values always serialize");
    bytes.push(b'\n');
    entries.insert(MANIFEST_ENTRY.into(), bytes);
    Ok(entries)
}

/// Gives the storage slice and every slice holding data a schema that accepts anything, when the source has none.
fn add_schemas(entries: &mut Entries, manifest: &Map<String, Value>) -> Result<(), BlokError> {
    let with_data: Vec<String> = entries.keys().filter_map(|n| n.strip_prefix(DATA_PREFIX)?.strip_suffix(".json")).map(str::to_string).collect();
    if let Some(bad) = with_data.iter().find(|s| !is_slice_name(s)) {
        return Err(BlokError::InvalidContainer(format!("data/{bad}.json: the file name is not a slice name (a lowercase letter, then a-z, 0-9, _ or -)")));
    }
    let missing: Vec<String> = with_data.into_iter().chain([STORAGE_SLICE.to_string()]).filter(|s| !entries.contains_key(&schema_entry(s))).collect();
    let exposed = |slice: &str| {
        ["read", "write"].iter().any(|list| manifest.get("external").and_then(|e| e.get(list)).and_then(Value::as_array).is_some_and(|l| l.iter().any(|s| s == slice)))
    };
    for slice in missing {
        if exposed(&slice) {
            return Err(BlokError::InvalidManifest(vec![format!("slice \"{slice}\" is open to outside clients and needs a schema in schema/{slice}.json")]));
        }
        entries.insert(schema_entry(&slice), ANY_SCHEMA.to_vec());
    }
    Ok(())
}

fn add_network(manifest: &mut Map<String, Value>, origins: &[String]) -> Result<(), BlokError> {
    let invalid = || BlokError::InvalidManifest(vec!["permissions.network in blok.json must be a list".into()]);
    let permissions = manifest.entry("permissions").or_insert_with(|| json!({})).as_object_mut().ok_or_else(invalid)?;
    let list = permissions.entry("network").or_insert_with(|| json!([])).as_array_mut().ok_or_else(invalid)?;
    for origin in origins {
        if !list.iter().any(|o| o == origin) {
            list.push(json!(origin));
        }
    }
    Ok(())
}

fn schema_entry(slice: &str) -> String {
    format!("{SCHEMA_PREFIX}{slice}.json")
}

/// Text of the first `<title>` element, when it is not empty.
fn page_title(html: &[u8]) -> Option<String> {
    let html = String::from_utf8_lossy(html);
    let lower = html.to_ascii_lowercase();
    let open = lower.match_indices("<title").map(|(at, _)| at).find(|at| lower[at + 6..].starts_with(['>', ' ', '\t', '\n', '\r']))?;
    let start = open + lower[open..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let title = decode_entities(&html[start..end]).split_whitespace().collect::<Vec<_>>().join(" ");
    (!title.is_empty()).then_some(title)
}

/// Replaces numeric character references and the five named ones XML shares with HTML; others stay as written.
fn decode_entities(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let decoded = rest[1..].find(';').filter(|len| *len <= 8).and_then(|len| {
            let name = &rest[1..=len];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let code = name.strip_prefix('#')?;
                    let code = match code.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => code.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, len + 2))
        });
        match decoded {
            Some((c, consumed)) => {
                out.push(c);
                rest = &rest[consumed..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// File name for a document called `name`: lowercase letters and digits, other runs as one hyphen.
pub fn file_name(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    format!("{}.blok", if slug.is_empty() { "document" } else { slug })
}

/// The folder a document is packed from must not hold the document: the next pack would take it as a source file.
///
/// # Errors
/// `InvalidContainer` when `output` lies in `dir`.
pub fn outside_source(dir: &Path, output: &Path) -> Result<(), BlokError> {
    let folder = std::path::absolute(output)?.parent().and_then(|p| p.canonicalize().ok());
    if folder.is_some_and(|folder| dir.canonicalize().is_ok_and(|dir| folder.starts_with(dir))) {
        return Err(BlokError::InvalidContainer(format!("{} is inside the source folder; choose another place with -o", output.display())));
    }
    Ok(())
}

/// Relative paths of every file under `root`, dotfiles and dot folders skipped, in name order.
pub fn walk(root: &Path, rel: &str, out: &mut Vec<String>) -> Result<(), BlokError> {
    let mut children: Vec<_> = fs::read_dir(root.join(rel))?.collect::<Result<_, _>>()?;
    children.sort_by_key(|e| e.file_name());
    for child in children {
        let name = child.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        if child.file_type()?.is_dir() {
            walk(root, &path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_and_file_names() {
        assert_eq!(page_title(b"<html><TITLE lang=en>\n  My  Notes </TITLE>").as_deref(), Some("My Notes"));
        assert_eq!(page_title(b"<titlebar>x</titlebar><title>R&amp;D &#39;notes&#x27; &copy; &</title>").as_deref(), Some("R&D 'notes' &copy; &"));
        assert_eq!(page_title(b"<title></title>"), None);
        assert_eq!(page_title(b"<p>no title</p>"), None);
        assert_eq!(file_name("Todos (Vue)"), "todos-vue.blok");
        assert_eq!(file_name("  Bele\u{17e}ke 2 "), "bele\u{17e}ke-2.blok");
        assert_eq!(file_name("***"), "document.blok");
    }
}
